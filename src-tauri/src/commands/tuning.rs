use querytap_store::Tuning;
use tauri::State;

use super::{CmdResult, err};
use crate::state::AppState;

#[tauri::command]
pub async fn tuning(state: State<'_, AppState>) -> CmdResult<Tuning> {
    state.store().tuning().map_err(err)
}

#[tauri::command]
pub async fn set_tuning(state: State<'_, AppState>, tuning: Tuning) -> CmdResult<()> {
    state.store().set_tuning(&tuning).map_err(err)
}

#[tauri::command]
pub async fn mute_query(state: State<'_, AppState>, fingerprint: String) -> CmdResult<()> {
    state.store().mute(&fingerprint).map_err(err)
}

#[tauri::command]
pub async fn unmute_query(state: State<'_, AppState>, fingerprint: String) -> CmdResult<()> {
    state.store().unmute(&fingerprint).map_err(err)
}
