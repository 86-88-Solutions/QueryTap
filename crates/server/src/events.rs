//! Live events at `/v1/events`, over WebSocket. A client sends one JSON message first:
//! `{"token": "qtp_...", "after": <query id>}` (`after` is optional). The server replays stored queries after that id, then
//! streams new ones as they are stored. Messages:
//!
//! - `{"type": "queries", "records": [...], "last": <id>}`
//! - `{"type": "listeners-changed"}`
//! - `{"type": "lagged", "missed": <batches>}`: the client fell behind and should refetch
//!
//! Each client reads from its own bounded queue, so a slow client never holds up the proxy.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::response::Response;
use querytap_core::Notify;
use querytap_store::{QueryFilter, QueryRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::broadcast;

use crate::App;
use crate::auth::Role;
use crate::tls::Peer;
use querytap_core::mask::ViewerMask;

/// Batches a client may fall behind before it is told it lagged. Each batch holds up to 1,000
/// queries, and a slow client keeps the whole queue in memory, so this stays small.
pub const QUEUE: usize = 64;
/// Most queries replayed on connect. A client further behind is told it lagged.
pub const REPLAY: usize = 1000;
/// How long a client has to send its first message.
const HELLO: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub enum Event {
    Queries(Arc<Batch>),
    ListenersChanged,
    /// A replay's status, for operators and admins.
    Replay(Utf8Bytes),
    /// API tokens that expire within a week, for admins.
    TokensExpiring(Utf8Bytes),
}

/// Queries stored together. The message every unmasked client gets is built once, by the
/// first client that needs it, and shared.
pub struct Batch {
    records: Vec<QueryRecord>,
    text: OnceLock<Utf8Bytes>,
}

impl Batch {
    fn new(records: Vec<QueryRecord>) -> Self {
        Self {
            records,
            text: OnceLock::new(),
        }
    }

    fn newest(&self) -> i64 {
        self.records.iter().map(|r| r.id).max().unwrap_or(0)
    }

    fn oldest(&self) -> i64 {
        self.records.iter().map(|r| r.id).min().unwrap_or(0)
    }

    fn text(&self) -> Utf8Bytes {
        self.text
            .get_or_init(|| queries_text(&self.records, self.newest()))
            .clone()
    }
}

/// Fans events out to every connected client, and counts them for `/metrics`.
pub struct Hub {
    sender: broadcast::Sender<Event>,
    pub metrics: crate::metrics::Metrics,
    /// Times a client fell behind and was told it lagged.
    lagged: std::sync::atomic::AtomicU64,
}

impl Hub {
    pub fn new() -> Self {
        Self {
            sender: broadcast::channel(QUEUE).0,
            metrics: Default::default(),
            lagged: Default::default(),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.sender.subscribe()
    }

    pub fn lagged(&self) -> u64 {
        self.lagged.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Tells admins which API tokens expire soon.
    pub fn tokens_expiring(&self, tokens: &[querytap_store::Token]) {
        let _ = self
            .sender
            .send(Event::TokensExpiring(tokens_expiring_text(tokens)));
    }

    /// Clients on the event stream now.
    pub fn clients(&self) -> usize {
        self.sender.receiver_count()
    }
}

impl Notify for Hub {
    fn queries(&self, records: Vec<QueryRecord>) {
        if !records.is_empty() {
            self.metrics.record(&records);
            let _ = self
                .sender
                .send(Event::Queries(Arc::new(Batch::new(records))));
        }
    }

    fn listeners_changed(&self) {
        let _ = self.sender.send(Event::ListenersChanged);
    }

    fn replay(&self, status: &querytap_core::replay::ReplayStatus) {
        let message = json!({ "type": "replay", "status": status }).to_string();
        let _ = self.sender.send(Event::Replay(message.into()));
    }
}

#[derive(Default, Deserialize)]
struct Hello {
    token: String,
    after: Option<i64>,
}

pub async fn upgrade(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    ws: WebSocketUpgrade,
) -> Response {
    ws.on_upgrade(move |socket| serve(app, socket, peer.ip().to_string()))
}

fn tokens_expiring_text(tokens: &[querytap_store::Token]) -> Utf8Bytes {
    json!({ "type": "tokens-expiring", "tokens": tokens })
        .to_string()
        .into()
}

async fn serve(app: Arc<App>, mut socket: WebSocket, address: String) {
    let hello = match tokio::time::timeout(HELLO, socket.recv()).await {
        Ok(Some(Ok(Message::Text(text)))) => match serde_json::from_str::<Hello>(&text) {
            Ok(hello) => hello,
            Err(e) => return close(socket, &format!("The first message is not valid: {e}")).await,
        },
        _ => return,
    };
    let now = querytap_core::now_ms();
    let Some(caller) = crate::auth::check(&app.core.store(), &hello.token, now, Some(&address))
    else {
        return close(socket, "The token is unknown, revoked or expired.").await;
    };
    // Admins hear about expiring tokens when they connect, then hourly.
    if caller.role == Role::Admin {
        let expiring = crate::auth::expiring(&app.core.store(), now);
        if !expiring.is_empty()
            && send_text(&mut socket, tokens_expiring_text(&expiring))
                .await
                .is_err()
        {
            return;
        }
    }
    // Viewers only ever see masked values.
    let mut mask = match caller.role {
        Role::Viewer => match ViewerMask::new(&app.core) {
            Ok(mask) => Some(mask),
            Err(e) => return close(socket, &e).await,
        },
        _ => None,
    };
    let view = |mask: &Option<ViewerMask>, records: Vec<QueryRecord>| match mask {
        Some(mask) => records.into_iter().map(|r| mask.record(r)).collect(),
        None => records,
    };
    // Subscribe before the replay, so nothing stored in between is missed.
    let mut events = app.hub.subscribe();
    let mut last = 0;
    if let Some(after) = hello.after {
        let replay = app.core.store().queries(&QueryFilter {
            after: Some(after),
            limit: REPLAY,
            ..Default::default()
        });
        let Ok(mut records) = replay else {
            return close(socket, "Could not read the stored queries.").await;
        };
        if records.len() == REPLAY {
            let missed = json!({ "type": "lagged", "missed": records.len() });
            if send(&mut socket, missed).await.is_err() {
                return;
            }
        } else if !records.is_empty() {
            records.reverse();
            last = records.last().map_or(0, |r| r.id);
            let records = view(&mask, records);
            if send_text(&mut socket, queries_text(&records, last))
                .await
                .is_err()
            {
                return;
            }
        }
    }
    loop {
        tokio::select! {
            event = events.recv() => {
                let message = match event {
                    Ok(Event::Queries(batch)) => {
                        if batch.records.is_empty() || batch.newest() <= last {
                            continue;
                        }
                        let text = if mask.is_none() && batch.oldest() > last {
                            batch.text()
                        } else {
                            // Skip what the replay already sent, and mask for viewers.
                            let fresh: Vec<_> =
                                batch.records.iter().filter(|r| r.id > last).cloned().collect();
                            queries_text(&view(&mask, fresh), batch.newest())
                        };
                        last = batch.newest();
                        if send_text(&mut socket, text).await.is_err() {
                            return;
                        }
                        continue;
                    }
                    Ok(Event::ListenersChanged) => {
                        // A new listener may have another engine.
                        if mask.is_some() {
                            mask = ViewerMask::new(&app.core).ok();
                            if mask.is_none() {
                                return close(socket, "Could not read the masking rules.").await;
                            }
                        }
                        json!({ "type": "listeners-changed" })
                    }
                    Ok(Event::Replay(text)) => {
                        // Replay results hold unmasked statements and errors.
                        if caller.role >= Role::Operator
                            && send_text(&mut socket, text).await.is_err()
                        {
                            return;
                        }
                        continue;
                    }
                    Ok(Event::TokensExpiring(text)) => {
                        if caller.role == Role::Admin
                            && send_text(&mut socket, text).await.is_err()
                        {
                            return;
                        }
                        continue;
                    }
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        app.hub.lagged.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        json!({ "type": "lagged", "missed": missed })
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                if send(&mut socket, message).await.is_err() {
                    return;
                }
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

#[derive(Serialize)]
struct Queries<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    records: &'a [QueryRecord],
    last: i64,
}

fn queries_text(records: &[QueryRecord], last: i64) -> Utf8Bytes {
    let message = Queries {
        kind: "queries",
        records,
        last,
    };
    serde_json::to_string(&message)
        .unwrap_or_else(|_| r#"{"type":"lagged","missed":1}"#.into())
        .into()
}

async fn send_text(socket: &mut WebSocket, text: Utf8Bytes) -> Result<(), axum::Error> {
    socket.send(Message::Text(text)).await
}

async fn send(socket: &mut WebSocket, message: serde_json::Value) -> Result<(), axum::Error> {
    send_text(socket, message.to_string().into()).await
}

async fn close(mut socket: WebSocket, reason: &str) {
    let _ = send(&mut socket, json!({ "type": "error", "error": reason })).await;
    let _ = socket.send(Message::Close(None)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_slow_client_lags_without_blocking_the_sender() {
        let hub = Hub::new();
        let mut slow = hub.subscribe();
        for _ in 0..QUEUE + 10 {
            hub.listeners_changed();
        }
        assert!(matches!(
            slow.recv().await,
            Err(broadcast::error::RecvError::Lagged(10))
        ));
        assert!(matches!(slow.recv().await, Ok(Event::ListenersChanged)));
        hub.queries(Vec::new());
        assert_eq!(slow.len(), QUEUE - 1, "empty batches are not sent");
    }
}
