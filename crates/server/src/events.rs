//! Live events at `/v1/events`, over WebSocket. A client sends one JSON message first:
//! `{"token": "qtp_...", "after": <query id>}` (`after` is optional). The server replays stored queries after that id, then
//! streams new ones as they are stored. Messages:
//!
//! - `{"type": "queries", "records": [...], "last": <id>}`
//! - `{"type": "listeners-changed"}`
//! - `{"type": "lagged", "missed": <batches>}`: the client fell behind and should refetch
//!
//! Each client reads from its own bounded queue, so a slow client never holds up the proxy.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use querytap_core::Notify;
use querytap_store::{QueryFilter, QueryRecord};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::broadcast;

use crate::App;
use crate::auth::Role;
use querytap_core::mask::ViewerMask;

/// Batches a client may fall behind before it is told it lagged.
pub const QUEUE: usize = 256;
/// Most queries replayed on connect. A client further behind is told it lagged.
pub const REPLAY: usize = 1000;
/// How long a client has to send its first message.
const HELLO: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub enum Event {
    Queries(Arc<Vec<QueryRecord>>),
    ListenersChanged,
}

/// Fans events out to every connected client, and counts them for `/metrics`.
pub struct Hub {
    sender: broadcast::Sender<Event>,
    pub metrics: crate::metrics::Metrics,
}

impl Hub {
    pub fn new() -> Self {
        Self {
            sender: broadcast::channel(QUEUE).0,
            metrics: Default::default(),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.sender.subscribe()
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
            let _ = self.sender.send(Event::Queries(Arc::new(records)));
        }
    }

    fn listeners_changed(&self) {
        let _ = self.sender.send(Event::ListenersChanged);
    }
}

#[derive(Default, Deserialize)]
struct Hello {
    token: String,
    after: Option<i64>,
}

pub async fn upgrade(State(app): State<Arc<App>>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| serve(app, socket))
}

async fn serve(app: Arc<App>, mut socket: WebSocket) {
    let hello = match tokio::time::timeout(HELLO, socket.recv()).await {
        Ok(Some(Ok(Message::Text(text)))) => match serde_json::from_str::<Hello>(&text) {
            Ok(hello) => hello,
            Err(e) => return close(socket, &format!("The first message is not valid: {e}")).await,
        },
        _ => return,
    };
    let Some(caller) = crate::auth::check(&app.core.store(), &hello.token, querytap_core::now_ms())
    else {
        return close(socket, "The token is unknown, revoked or expired.").await;
    };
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
            if send(&mut socket, queries(&records, last)).await.is_err() {
                return;
            }
        }
    }
    loop {
        tokio::select! {
            event = events.recv() => {
                let message = match event {
                    Ok(Event::Queries(records)) => {
                        // Skip what the replay already sent.
                        let fresh: Vec<_> = records.iter().filter(|r| r.id > last).cloned().collect();
                        let Some(newest) = fresh.iter().map(|r| r.id).max() else { continue };
                        last = newest;
                        queries(&view(&mask, fresh), last)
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
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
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

fn queries(records: &[QueryRecord], last: i64) -> serde_json::Value {
    json!({ "type": "queries", "records": records, "last": last })
}

async fn send(socket: &mut WebSocket, message: serde_json::Value) -> Result<(), axum::Error> {
    socket.send(Message::Text(message.to_string().into())).await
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
