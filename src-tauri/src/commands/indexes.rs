use querytap_core::indexes::IndexReport;
use tauri::State;

use super::CmdResult;
use crate::state::AppState;

/// Index suggestions for a listener's query shapes, checked against the existing indexes when
/// auto-EXPLAIN has a login.
#[tauri::command]
pub async fn index_suggestions(
    state: State<'_, AppState>,
    listener: u64,
) -> CmdResult<IndexReport> {
    state.index_suggestions(listener).await
}
