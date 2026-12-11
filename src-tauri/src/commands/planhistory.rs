use querytap_store::PlanEntry;
use tauri::State;

use super::{CmdResult, err};
use crate::state::AppState;

/// The plans kept for the shape of a query, newest first.
#[tauri::command]
pub fn plan_history(state: State<'_, AppState>, query: i64) -> CmdResult<Vec<PlanEntry>> {
    state.store().plan_history(query).map_err(err)
}

#[tauri::command]
pub fn history_plan(state: State<'_, AppState>, id: i64) -> CmdResult<Option<serde_json::Value>> {
    state.store().history_plan(id).map_err(err)
}
