//! The QueryTap engine without a window: listeners, the store writer, the local CA, auto-EXPLAIN
//! and lock lookups. The desktop app and other front ends build on [`Core`].

pub mod autoexplain;
pub mod ca;
pub mod client_cert;
mod core;
pub mod explain;
pub mod indexes;
pub mod listeners;
pub mod locks;
pub mod mask;
pub mod replay;
pub mod secrets;
pub mod store_key;

pub use crate::core::{Core, EVENT_CAPACITY, Notify, now_ms, store_path};
pub use secrets::Secrets;
