use querytap_store::{IssueGroup, Rechecked, Rules};
use tauri::State;

use super::{CmdResult, err};
use crate::state::AppState;

#[tauri::command]
pub async fn rules(state: State<'_, AppState>) -> CmdResult<Rules> {
    state.store().rules().map_err(err)
}

#[tauri::command]
pub async fn set_rules(state: State<'_, AppState>, rules: Rules) -> CmdResult<()> {
    state.store().set_rules(&rules).map_err(err)
}

#[tauri::command]
pub async fn recheck(state: State<'_, AppState>, from_ms: u64, to_ms: u64) -> CmdResult<Rechecked> {
    state.store().recheck(from_ms, to_ms).map_err(err)
}

#[tauri::command]
pub async fn issue_groups(state: State<'_, AppState>) -> CmdResult<Vec<IssueGroup>> {
    state.store().issue_groups().map_err(err)
}
