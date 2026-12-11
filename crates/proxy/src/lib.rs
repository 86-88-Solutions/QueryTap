//! Transparent PostgreSQL proxy. Bytes are forwarded unchanged; a read-only decoder watches
//! them and reports queries through a bounded channel that drops events rather than block.

mod event;
mod listener;
pub mod pg;
mod tls;

pub use event::{ConnectionInfo, DbError, Event, EventSink, Protocol, QueryEvent, channel};
pub use listener::{Listener, ListenerConfig};
pub use tls::{ClientTls, ClientTlsMode, TlsConfig, TlsMode};
