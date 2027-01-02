use querytap_store::AutoExplain;
use serde::Serialize;
use tauri::State;

use super::{CmdResult, err};
use crate::state::AppState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoExplainView {
    #[serde(flatten)]
    config: AutoExplain,
    has_password: bool,
    lock_error: Option<String>,
}

#[tauri::command]
pub fn auto_explain(state: State<'_, AppState>, listener: u64) -> CmdResult<AutoExplainView> {
    let config = state.store().auto_explain(listener).map_err(err)?;
    Ok(AutoExplainView {
        config,
        has_password: state.explain_password(listener)?.is_some(),
        lock_error: querytap_core::locks::last_error(listener),
    })
}

/// Saves the settings. A password is saved to the OS keychain; leave it out to keep the one
/// already there.
#[tauri::command]
pub fn set_auto_explain(
    state: State<'_, AppState>,
    listener: u64,
    config: AutoExplain,
    password: Option<String>,
) -> CmdResult<()> {
    if let Some(password) = password.filter(|p| !p.is_empty()) {
        state.set_explain_password(listener, &password)?;
    }
    if config.enabled {
        if config.user.is_empty() || config.database.is_empty() {
            return Err("Enter the user and the database to log in with.".into());
        }
        if state.explain_password(listener)?.is_none() {
            return Err("Enter the password for this login.".into());
        }
    }
    state
        .store()
        .set_auto_explain(listener, config)
        .map_err(err)
}

#[tauri::command]
pub fn query_plan(state: State<'_, AppState>, id: i64) -> CmdResult<Option<serde_json::Value>> {
    state.store().plan(id).map_err(err)
}
