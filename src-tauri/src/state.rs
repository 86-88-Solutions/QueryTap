use querytap_core::{Core, Notify};
use querytap_store::QueryRecord;
use tauri::{AppHandle, Emitter};

pub use querytap_core::now_ms;

pub const QUERIES_EVENT: &str = "queries";
pub const LISTENERS_EVENT: &str = "listeners-changed";
/// A replay started, made progress or finished. The payload is its status.
pub const REPLAY_EVENT: &str = "replay";
/// API tokens on the connected server that expire within a week. Sent to admins.
pub const TOKENS_EXPIRING_EVENT: &str = "tokens-expiring";

pub type AppState = Core;

/// Tells the window about new queries, listener changes and replays.
pub struct Window(pub AppHandle);

impl Notify for Window {
    fn queries(&self, records: Vec<QueryRecord>) {
        // A locked window gets no captures. It reloads them after the unlock.
        if crate::lock::is_locked(&self.0) {
            return;
        }
        let _ = self.0.emit(QUERIES_EVENT, records);
    }

    fn listeners_changed(&self) {
        listeners_changed(&self.0);
    }

    fn replay(&self, status: &querytap_core::replay::ReplayStatus) {
        if crate::lock::is_locked(&self.0) {
            return;
        }
        // A server's status names who started it, so the window can tell the two apart.
        let _ = self.0.emit(REPLAY_EVENT, status);
    }
}

/// Tells the window and the tray that listeners changed.
pub fn listeners_changed(app: &AppHandle) {
    crate::tray::refresh(app);
    let _ = app.emit(LISTENERS_EVENT, ());
}
