//! Transparent PostgreSQL, MySQL and MariaDB proxy. Bytes are forwarded unchanged; a read-only decoder watches
//! them and reports queries through a bounded channel that drops events rather than block.

mod capture;
mod event;
mod listener;
pub mod mysql;
pub mod pg;
mod tags;
mod tls;

pub use capture::{Capture, CaptureLevel, MAX_RESPONSE_ROWS, MaskConfig, MaskMode};
pub use event::{
    ConnectionInfo, DbError, Event, EventSink, Protocol, QueryEvent, Response, channel,
};
pub use listener::{Engine, Listener, ListenerConfig};
pub use tags::{Tag, parse_tags};
pub use tls::{ClientTls, ClientTlsMode, TlsConfig, TlsMode, Upstream};
