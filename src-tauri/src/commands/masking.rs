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

/// The mode and list sizes. The words and patterns themselves can name sensitive columns.
fn masking_detail(masking: &MaskConfig) -> String {
    serde_json::to_value(masking).map_or_else(
        |_| String::new(),
        |v| {
            let count = |key: &str| v[key].as_array().map_or(0, Vec::len);
            format!(
                "mode {}, {} column words, {} value patterns",
                v["mode"].as_str().unwrap_or("?"),
                count("columns"),
                count("patterns")
            )
        },
    )
}
