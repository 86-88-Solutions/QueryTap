use querytap_core::replay::{ReplayPreview, ReplayRequest, ReplayStatus};
use tauri::State;

use super::CmdResult;
use crate::state::AppState;

/// How many statements a replay would send and skip.
#[tauri::command]
pub async fn replay_preview(
    state: State<'_, AppState>,
    request: ReplayRequest,
) -> CmdResult<ReplayPreview> {
    state.replay_preview(&request)
}

#[tauri::command]
pub fn replay_start(
    state: State<'_, AppState>,
    request: ReplayRequest,
    password: String,
) -> CmdResult<()> {
    state.replay_start(request, password, None)
}

#[tauri::command]
pub fn replay_status(state: State<'_, AppState>) -> ReplayStatus {
    state.replay_status()
}

#[tauri::command]
pub fn replay_cancel(state: State<'_, AppState>) {
    state.replay_cancel();
}
