use querytap_store::{QueryStats, StatsFilter};
use tauri::State;

use super::{CmdResult, err};
use crate::state::AppState;

#[tauri::command]
pub async fn query_stats(
    state: State<'_, AppState>,
    filter: StatsFilter,
) -> CmdResult<Vec<QueryStats>> {
    state.store().query_stats(&filter).map_err(err)
}
