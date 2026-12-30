//! MySQL and MariaDB client/server protocol. The proxy edits only the server greeting, to turn
//! off compression and other features it cannot read, and forwards every other byte unchanged.

pub(crate) mod conn;
pub mod handshake;
mod packet;
mod session;
mod value;

pub use packet::{Framer, MAX_PAYLOAD, Packet, Reader, encode};
pub use session::Session;
pub(crate) use session::{command_tag, hash_params};
