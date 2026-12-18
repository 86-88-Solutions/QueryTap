use querytap_store::{Timeline, TimelineFilter};
use tauri::State;

use super::{CmdResult, err};
use crate::state::AppState;

#[tauri::command]
pub async fn timeline(state: State<'_, AppState>, filter: TimelineFilter) -> CmdResult<Timeline> {
    state.store().timeline(&filter).map_err(err)
}
