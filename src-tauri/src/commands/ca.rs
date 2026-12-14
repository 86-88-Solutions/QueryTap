use tauri::{AppHandle, Manager, State};

use super::{CmdResult, err};
use crate::state::{AppState, listeners_changed};
use querytap_core::ca::{CaStatus, Elevation, Export};

#[tauri::command]
pub async fn ca_status(state: State<'_, AppState>) -> CmdResult<Option<CaStatus>> {
    state.ca.status()
}

/// Creates the CA, or replaces it. Running listeners that accept TLS restart with the new CA.
#[tauri::command]
pub async fn regenerate_ca(app: AppHandle, state: State<'_, AppState>) -> CmdResult<CaStatus> {
    state.ca.regenerate()?;
    for def in state.defs() {
        if def.client_tls != "off" && state.listeners.is_running(def.id) {
            let _ = state.start(&def).await;
        }
    }
    listeners_changed(&app);
    state
        .ca
        .status()?
        .ok_or_else(|| "The CA was not created.".into())
}

/// Writes the CA to the Downloads folder as `pem` or `jks`. A truststore comes with its password.
#[tauri::command]
pub async fn export_ca(
    app: AppHandle,
    state: State<'_, AppState>,
    format: String,
) -> CmdResult<Export> {
    let dir = app.path().download_dir().map_err(err)?;
    state.ca.export(&format, &dir)
}

#[tauri::command]
pub async fn trust_ca(state: State<'_, AppState>) -> CmdResult<()> {
    let ca = state.ca.clone();
    tauri::async_runtime::spawn_blocking(move || ca.trust(Elevation::Prompt))
        .await
        .map_err(err)?
}

#[tauri::command]
pub async fn untrust_ca(state: State<'_, AppState>) -> CmdResult<()> {
    let ca = state.ca.clone();
    tauri::async_runtime::spawn_blocking(move || ca.untrust(Elevation::Prompt))
        .await
        .map_err(err)?
}
