//! Transparent PostgreSQL, MySQL, MariaDB and SQL Server proxy. Bytes are forwarded unchanged; a read-only decoder watches
//! them and reports queries through a bounded channel that drops events rather than block.

mod capture;
mod event;
mod inline;
mod listener;
pub mod mssql;
pub mod mysql;
pub mod pg;
mod tags;
mod tls;

pub use capture::{
    Action as MaskAction, Capture, CaptureLevel, MAX_RESPONSE_ROWS, MaskConfig, MaskMode, MaskRule,
    MaskTrace, Match as MaskMatch, Preset as MaskPreset,
};
pub use event::{
    ConnectionInfo, DbError, Event, EventSink, Protocol, QueryEvent, Response, channel, param_name,
};
pub use inline::{inline_named, literal};
pub use listener::{Engine, Listener, ListenerConfig};
pub use tags::{Tag, parse_tags};
pub use tls::{ClientTls, ClientTlsMode, TlsConfig, TlsMode, Upstream};
