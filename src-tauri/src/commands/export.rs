use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use querytap_store::{Format, QueryFilter, export_queries};
use tauri::{AppHandle, Manager, State};

use super::{CmdResult, err};
use crate::state::AppState;

/// Writes the matching queries to a file in the Downloads folder (or the home folder when there is none) and returns its path. An empty
/// `ids` exports the whole filtered view.
#[tauri::command]
pub async fn export_log(
    app: AppHandle,
    state: State<'_, AppState>,
    filter: serde_json::Value,
    ids: Vec<i64>,
    format: serde_json::Value,
    file_name: String,
) -> CmdResult<String> {
    let name = Path::new(&file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "..")
        .ok_or("Enter a file name without folders.")?;
    let path = {
        let paths = app.path();
        paths
            .download_dir()
            .or_else(|_| paths.home_dir())
            .map_err(err)?
            .join(name)
    };
    let remote = app.state::<crate::remote::Remote>();
    if remote.is_connected().await {
        let args = serde_json::json!({ "filter": filter, "ids": ids, "format": format });
        let reply = crate::remote::call(&app, &state, &remote, "export_text", args).await?;
        let text = reply["text"].as_str().unwrap_or_default();
        std::fs::write(&path, text).map_err(err)?;
        crate::audit::record(
            &state,
            "export",
            format!(
                "{} from {}: {}",
                format.as_str().unwrap_or("?"),
                remote_name(&remote).await,
                path.display()
            ),
        );
        return Ok(path.display().to_string());
    }
    let filter: QueryFilter = serde_json::from_value(filter).map_err(err)?;
    let format: Format = serde_json::from_value(format).map_err(err)?;
    let names = state.defs().into_iter().map(|d| (d.id, d.name)).collect();
    let out = BufWriter::new(File::create(&path).map_err(err)?);
    export_queries(out, format, names, &filter, &ids, |f| {
        state.store().queries(f)
    })
    .map_err(err)?;
    let what = if ids.is_empty() {
        "the filtered view".to_owned()
    } else {
        format!("{} selected queries", ids.len())
    };
    crate::audit::record(
        &state,
        "export",
        format!("{format:?} of {what}: {}", path.display()),
    );
    Ok(path.display().to_string())
}

async fn remote_name(remote: &crate::remote::Remote) -> String {
    remote
        .connected_url()
        .await
        .unwrap_or_else(|| "the server".into())
}

#[tauri::command]
pub fn inline_params(sql: String, params: Vec<Option<String>>) -> String {
    querytap_store::inline_params(&sql, &params)
}
