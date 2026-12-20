//! Local MCP: the app serves its own captures to AI assistants on this computer, read-only and
//! masked. Off by default. It listens on 127.0.0.1 only and needs a token, which the app shows
//! once and keeps only as a hash.

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use querytap_core::Core;
use querytap_mcp::{Host, Info};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager, State};

use crate::state::AppState;

const SETTINGS_KEY: &str = "mcp";
pub const DEFAULT_PORT: u16 = 7421;
const TOKEN_PREFIX: &str = "qtm_";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpSettings {
    pub enabled: bool,
    pub port: u16,
    /// SHA-256 of the token, hex. The token itself is shown once and never kept.
    pub token_hash: Option<String>,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            token_hash: None,
        }
    }
}

/// What the Settings page shows.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub enabled: bool,
    pub port: u16,
    pub has_token: bool,
    pub running: bool,
    pub url: String,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct LocalMcp {
    task: Mutex<Option<JoinHandle<()>>>,
    error: Mutex<Option<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct LocalHost {
    app: AppHandle,
    token_hash: String,
}

impl Host for LocalHost {
    fn core(&self) -> &Core {
        self.app.state::<AppState>().inner()
    }

    fn info(&self) -> Info {
        Info {
            name: "querytap",
            version: env!("CARGO_PKG_VERSION"),
        }
    }

    fn authorize(&self, token: &str) -> Option<String> {
        let given = hash(token);
        // Compares every byte, so the time taken says nothing about the hash.
        let same = given.len() == self.token_hash.len()
            && given
                .bytes()
                .zip(self.token_hash.bytes())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                == 0;
        if !same {
            crate::audit::record(self.core(), "mcp.denied", "a call with a wrong token");
        }
        same.then(|| "local".into())
    }

    /// Each tool call sends captured data to an AI assistant, so it goes in the audit log.
    fn called(&self, _caller: &str, tool: &str) {
        crate::audit::record(self.core(), "mcp.call", tool);
    }
}

fn settings(core: &Core) -> Result<McpSettings, String> {
    core.store()
        .setting(SETTINGS_KEY)
        .map_err(|e| e.to_string())
}

fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// Stops the server, then starts it again when it is on and has a token.
async fn restart(app: &AppHandle, settings: &McpSettings) {
    let mcp = app.state::<LocalMcp>();
    if let Some(task) = lock(&mcp.task).take() {
        task.abort();
    }
    *lock(&mcp.error) = None;
    let (true, Some(token_hash)) = (settings.enabled, settings.token_hash.clone()) else {
        return;
    };
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", settings.port)).await {
        Ok(listener) => listener,
        Err(e) => {
            *lock(&mcp.error) = Some(format!("Could not listen on port {}: {e}", settings.port));
            return;
        }
    };
    let host = Arc::new(LocalHost {
        app: app.clone(),
        token_hash,
    });
    let task = tauri::async_runtime::spawn(async move {
        if let Err(e) = querytap_mcp::serve(listener, host).await {
            tracing::warn!("Local MCP stopped: {e}");
        }
    });
    *lock(&mcp.task) = Some(task);
}

/// Starts the server at launch when the user turned it on.
pub async fn start(app: &AppHandle) {
    let settings = settings(app.state::<AppState>().inner()).unwrap_or_default();
    restart(app, &settings).await;
}

fn status(app: &AppHandle, settings: &McpSettings) -> McpStatus {
    let mcp = app.state::<LocalMcp>();
    let running = lock(&mcp.task).is_some();
    McpStatus {
        enabled: settings.enabled,
        port: settings.port,
        has_token: settings.token_hash.is_some(),
        running,
        url: url(settings.port),
        error: lock(&mcp.error).clone(),
    }
}

#[tauri::command]
pub async fn mcp_settings(app: AppHandle, state: State<'_, AppState>) -> Result<McpStatus, String> {
    Ok(status(&app, &settings(&state)?))
}

#[tauri::command]
pub async fn set_mcp_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
    port: u16,
) -> Result<McpStatus, String> {
    if port < 1024 {
        return Err("Pick a port from 1024 to 65535.".into());
    }
    let mut saved = settings(&state)?;
    saved.enabled = enabled;
    saved.port = port;
    state
        .store()
        .set_setting(SETTINGS_KEY, &saved)
        .map_err(|e| e.to_string())?;
    restart(&app, &saved).await;
    Ok(status(&app, &saved))
}

/// Makes a new token and returns it once. The old token stops working.
#[tauri::command]
pub async fn new_mcp_token(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let token = format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes));
    let mut saved = settings(&state)?;
    saved.token_hash = Some(hash(&token));
    state
        .store()
        .set_setting(SETTINGS_KEY, &saved)
        .map_err(|e| e.to_string())?;
    crate::audit::record(&state, "mcp.token_create", "the old token stopped working");
    restart(&app, &saved).await;
    Ok(token)
}
