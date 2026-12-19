//! The app's audit log: sensitive actions taken on this computer. The store keeps the entries
//! hash chained, the same table a server uses for its own log.

use crate::state::{AppState, now_ms};

/// Who the app's own entries name. A server names the token or the signed-in person.
pub const ACTOR: &str = "app";

/// Writes one entry. A failure to write never stops the action itself.
pub fn record(state: &AppState, action: &str, detail: impl AsRef<str>) {
    if let Err(e) = state
        .store()
        .audit(now_ms(), ACTOR, action, detail.as_ref(), None)
    {
        tracing::warn!("Could not write the audit entry for {action}: {e}");
    }
}
