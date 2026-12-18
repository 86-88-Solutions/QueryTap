use querytap_store::{QueryStats, StatsChange, StatsFilter, TagStats, TrendFilter, Trends};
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

#[tauri::command]
pub async fn query_trends(state: State<'_, AppState>, filter: TrendFilter) -> CmdResult<Trends> {
    state.store().query_trends(&filter).map_err(err)
}

#[tauri::command]
pub async fn compare_stats(
    state: State<'_, AppState>,
    before: StatsFilter,
    after: StatsFilter,
) -> CmdResult<Vec<StatsChange>> {
    state.store().compare_stats(&before, &after).map_err(err)
}

#[tauri::command]
pub async fn tag_keys(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    state.store().tag_keys().map_err(err)
}

#[tauri::command]
pub async fn tag_stats(
    state: State<'_, AppState>,
    filter: StatsFilter,
    key: String,
) -> CmdResult<Vec<TagStats>> {
    state.store().tag_stats(&filter, &key).map_err(err)
}
