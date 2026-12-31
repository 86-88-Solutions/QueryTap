use std::fs::File;
use std::io::BufWriter;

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
    password: Option<String>,
) -> CmdResult<String> {
    let password = super::export_password(&password);
    let path = super::export_path(&app, &file_name, password)?;
    let locked = if password.is_some() { "encrypted " } else { "" };
    let remote = app.state::<crate::remote::Remote>();
    if remote.is_connected().await {
        let inner = path.with_extension("");
        let inner = inner
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("export");
        let args = serde_json::json!({
            "filter": filter,
            "ids": ids,
            "format": format,
            "password": password,
            "name": inner,
        });
        let reply = crate::remote::call(&app, &state, &remote, "export_text", args).await?;
        // With a password the server sends the ZIP, so the plain export never leaves it.
        if let Some(zip) = reply["zip"].as_str() {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(zip)
                .map_err(err)?;
            std::fs::write(&path, bytes).map_err(err)?;
        } else {
            let text = reply["text"].as_str().unwrap_or_default();
            super::write_export(&path, text.as_bytes(), password)?;
        }
        crate::audit::record(
            &state,
            "export",
            format!(
                "{locked}{} from {}: {}",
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
    let read = |f: &QueryFilter| state.store().queries(f);
    match password {
        Some(password) => {
            let mut out = Vec::new();
            export_queries(&mut out, format, names, &filter, &ids, read).map_err(err)?;
            super::write_export(&path, &out, Some(password))?;
        }
        None => {
            let out = BufWriter::new(File::create(&path).map_err(err)?);
            export_queries(out, format, names, &filter, &ids, read).map_err(err)?;
        }
    }
    let what = if ids.is_empty() {
        "the filtered view".to_owned()
    } else {
        format!("{} selected queries", ids.len())
    };
    crate::audit::record(
        &state,
        "export",
        format!("{locked}{format:?} of {what}: {}", path.display()),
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
pub fn inline_params(sql: String, params: Vec<Option<String>>, names: Vec<String>) -> String {
    querytap_store::inline_params(&sql, &params, &names)
}
