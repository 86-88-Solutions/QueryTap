use querytap_store::{QueryFilter, QueryRecord};
use tauri::State;

use super::{CmdResult, err};
use crate::state::AppState;

#[tauri::command]
pub async fn queries(
    state: State<'_, AppState>,
    filter: QueryFilter,
) -> CmdResult<Vec<QueryRecord>> {
    state.store().queries(&filter).map_err(err)
}
