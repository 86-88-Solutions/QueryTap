use querytap_store::MaskConfig;
use tauri::{AppHandle, State};

use super::{CmdResult, err};
use crate::state::{AppState, listeners_changed};

#[tauri::command]
pub async fn masking(state: State<'_, AppState>) -> CmdResult<MaskConfig> {
    state.store().masking().map_err(err)
}

/// Saves the masking rules and restarts the running listeners so they apply at once.
#[tauri::command]
pub async fn set_masking(
    app: AppHandle,
    state: State<'_, AppState>,
    masking: MaskConfig,
) -> CmdResult<()> {
    masking.validate()?;
    state.store().set_masking(&masking).map_err(err)?;
    crate::audit::record(&state, "masking.change", masking_detail(&masking));
    for def in state.defs() {
        if state.listeners.is_running(def.id) {
            let _ = state.start(&def).await;
        }
    }
    listeners_changed(&app);
    Ok(())
}

/// The test box: what the rules on screen, saved or not, would store for a statement.
#[tauri::command]
pub async fn test_masking(
    state: State<'_, AppState>,
    masking: MaskConfig,
    sql: String,
    params: Vec<Option<String>>,
    listener: Option<u64>,
) -> CmdResult<querytap_proxy::MaskTrace> {
    querytap_core::mask::test(&state, &masking, &sql, params, listener)
}

/// Masks stored captures again with the saved rules, once, and records it in the audit log.
#[tauri::command]
pub async fn apply_masking(state: State<'_, AppState>) -> CmdResult<querytap_store::Rewritten> {
    let done = querytap_core::mask::apply_to_stored(&state)?;
    let detail = format!(
        "checked {}, changed {}, dropped {}",
        done.checked, done.changed, done.dropped
    );
    crate::audit::record(&state, "masking.apply", detail);
    Ok(done)
}

/// The mode and how many rules. The rules themselves can name sensitive columns.
fn masking_detail(masking: &MaskConfig) -> String {
    let mode = serde_json::to_value(masking.mode)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    format!("mode {mode}, {} rules", masking.rules.len())
}
