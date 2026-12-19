use std::sync::Arc;

use querytap_core::{Core, Notify};
use querytap_store::QueryRecord;
use tauri::{AppHandle, Emitter, Manager};

use crate::keychain::Keychain;

pub use querytap_core::now_ms;

pub const QUERIES_EVENT: &str = "queries";
pub const LISTENERS_EVENT: &str = "listeners-changed";
/// A replay started, made progress or finished. The payload is its status.
pub const REPLAY_EVENT: &str = "replay";
/// API tokens on the connected server that expire within a week. Sent to admins.
pub const TOKENS_EXPIRING_EVENT: &str = "tokens-expiring";

pub type AppState = Core;

/// Opens the engine in the app data folder, with secrets in the OS keychain.
pub fn create(app: &AppHandle) -> Result<AppState, Box<dyn std::error::Error>> {
    let dir = app.path().app_data_dir()?;
    let notify = Arc::new(Window(app.clone()));
    let rt = tauri::async_runtime::handle().inner().clone();
    Core::new(&dir, Arc::new(Keychain), notify, rt)
}

struct Window(AppHandle);

impl Notify for Window {
    fn queries(&self, records: Vec<QueryRecord>) {
        let _ = self.0.emit(QUERIES_EVENT, records);
    }

    fn listeners_changed(&self) {
        listeners_changed(&self.0);
    }

    fn replay(&self, status: &querytap_core::replay::ReplayStatus) {
        // A server's status names who started it, so the window can tell the two apart.
        let _ = self.0.emit(REPLAY_EVENT, status);
    }
}

/// Tells the window and the tray that listeners changed.
pub fn listeners_changed(app: &AppHandle) {
    crate::tray::refresh(app);
    let _ = app.emit(LISTENERS_EVENT, ());
}
