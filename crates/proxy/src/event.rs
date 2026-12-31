use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    ConnectionOpened(ConnectionInfo),
    ConnectionClosed {
        listener: u64,
        connection: u64,
        at_ms: u64,
    },
    Query(QueryEvent),
    /// The server process that serves the connection, from its `BackendKeyData` message.
    BackendKey {
        listener: u64,
        connection: u64,
        pid: u32,
    },
    /// A query has been running for longer than the listener's waiting threshold and has not
    /// finished. Sent once per query.
    QueryWaiting {
        listener: u64,
        connection: u64,
        started_at_ms: u64,
        waited_ms: u64,
    },
    /// Traffic that is forwarded without being decoded, such as COPY or replication.
    Passthrough {
        listener: u64,
        connection: u64,
        at_ms: u64,
        message: String,
    },
    DecoderError {
        listener: u64,
        connection: u64,
        at_ms: u64,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConnectionInfo {
    pub listener: u64,
    pub connection: u64,
    pub at_ms: u64,
    pub client: String,
    pub user: Option<String>,
    pub database: Option<String>,
    pub application_name: Option<String>,
}

/// The name in an entry of [`QueryEvent::param_names`].
pub fn param_name(declared: &str) -> &str {
    declared.split(' ').next().unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueryEvent {
    pub listener: u64,
    pub connection: u64,
    pub started_at_ms: u64,
    pub duration_us: u64,
    pub sql: Arc<str>,
    pub params: Vec<Option<String>>,
    /// The name of each parameter, such as `@id`, with ` varchar` or ` nvarchar` after it
    /// for text, because SQL Server plans a comparison by the type. Empty for engines that number them.
    pub param_names: Vec<String>,
    pub rows: Option<u64>,
    /// The first rows the server returned. Only set when the listener captures responses.
    pub response: Option<Response>,
    pub command: Option<String>,
    pub error: Option<DbError>,
    pub protocol: Protocol,
    /// Bytes of DataRow messages in the response.
    pub bytes: u64,
    /// Start of the open transaction the query ran in.
    pub txn_started_at_ms: Option<u64>,
    /// Time the connection sat idle inside a transaction before this query was sent.
    pub idle_in_txn_ms: Option<u64>,
    /// Hash of the parameter values before masking. Never leaves the process.
    #[serde(skip)]
    pub params_hash: u64,
    /// The statement was parsed just before this execution, not prepared earlier.
    pub parsed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// More rows came back than were kept.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Simple,
    Extended,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbError {
    pub severity: String,
    pub code: String,
    pub message: String,
}

/// Non-blocking event sender. When the receiver falls behind, events are dropped and counted.
#[derive(Debug, Clone)]
pub struct EventSink {
    tx: mpsc::Sender<Event>,
    dropped: Arc<AtomicU64>,
}

pub fn channel(capacity: usize) -> (EventSink, mpsc::Receiver<Event>) {
    let (tx, rx) = mpsc::channel(capacity);
    let sink = EventSink {
        tx,
        dropped: Arc::default(),
    };
    (sink, rx)
}

impl EventSink {
    pub fn send(&self, event: Event) {
        if self.tx.try_send(event).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

pub(crate) fn now_ms() -> u64 {
    to_ms(SystemTime::now())
}

pub(crate) fn to_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_and_counts_when_full() {
        let (sink, mut rx) = channel(1);
        let closed = |connection| Event::ConnectionClosed {
            listener: 1,
            connection,
            at_ms: 0,
        };
        sink.send(closed(1));
        sink.send(closed(2));
        assert_eq!(sink.dropped(), 1);
        assert_eq!(rx.try_recv().unwrap(), closed(1));
    }
}
