//! Tabular Data Stream (TDS), the SQL Server protocol, versions 7.2 to 7.4. The proxy edits only
//! the encryption option of the prelogin exchange and forwards every other byte unchanged.

mod client;
pub(crate) mod conn;
mod login;
mod packet;
mod rpc;
mod session;
mod tokens;
mod tunnel;
mod types;

pub use client::{Client, ResultSet};
pub use login::Credentials;
pub use session::Session;
