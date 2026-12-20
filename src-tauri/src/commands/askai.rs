use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::{CmdResult, err};
use crate::askai::{self, Preview, Prompt, Request, Settings};
use crate::state::AppState;

const KEY: &str = "ask_ai";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    #[serde(flatten)]
    settings: Settings,
    has_key: bool,
    /// Set when the OS keychain cannot be reached; the message says what to install.
    keychain_error: Option<String>,
    /// A provider is saved and ready, or the connected server offers its team key: Ask AI
    /// buttons are on.
    configured: bool,
    /// The connected server's team key, when it has one.
    server: Option<serde_json::Value>,
}

fn view(settings: Settings) -> SettingsView {
    let (has_key, keychain_error) = if settings.needs_key() {
        match askai::api_key() {
            Ok(key) => (key.is_some(), None),
            Err(e) => (false, Some(e)),
        }
    } else {
        // A local runner needs no key; only report a down keychain for hosted providers.
        (false, None)
    };
    let configured = settings.complete() && (!settings.needs_key() || has_key);
    SettingsView {
        settings,
        has_key,
        keychain_error,
        configured,
        server: None,
    }
}

/// The connected server's team key offer, in Remote mode.
async fn server_offer(app: &AppHandle, state: &AppState) -> Option<serde_json::Value> {
    let remote = app.state::<crate::remote::Remote>();
    if !remote.is_connected().await {
        return None;
    }
    crate::remote::call(app, state, &remote, "ask_ai_server", serde_json::json!({}))
        .await
        .ok()
        .filter(|offer| !offer.is_null())
}

#[tauri::command]
pub async fn ask_ai_settings(
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<SettingsView> {
    let mut settings: Settings = state.store().setting(KEY).map_err(err)?;
    // A keychain that is down is worth a message even before a provider is saved.
    let mut v = view(std::mem::take(&mut settings));
    if v.keychain_error.is_none()
        && let Err(e) = askai::api_key()
    {
        v.keychain_error = Some(e);
    }
    v.server = server_offer(&app, &state).await;
    v.configured |= v.server.is_some();
    Ok(v)
}

/// Saves the provider. The key goes to the OS keychain; leave it out to keep the saved one. If
/// the keychain is not available nothing is saved.
#[tauri::command]
pub fn set_ask_ai_settings(
    state: State<'_, AppState>,
    settings: Settings,
    api_key: Option<String>,
) -> CmdResult<SettingsView> {
    if settings.kind.is_none() {
        return Err("Choose a provider.".into());
    }
    if !settings.complete() {
        return Err("Enter the base URL and the model.".into());
    }
    if settings.needs_key() {
        match api_key.as_deref().filter(|k| !k.is_empty()) {
            Some(key) => askai::set_api_key(key)?,
            None if askai::api_key()?.is_none() => return Err("Enter the API key.".into()),
            None => {}
        }
    }
    state.store().set_setting(KEY, &settings).map_err(err)?;
    Ok(view(settings))
}

/// The models a runner lists, for the model picker.
#[tauri::command]
pub async fn ask_ai_models(base_url: String, with_key: bool) -> CmdResult<Vec<String>> {
    let key = if with_key { askai::api_key()? } else { None };
    askai::models(&base_url, key.as_deref()).await
}

/// Tries the settings in the form. A key typed but not yet saved is used as is.
#[tauri::command]
pub async fn test_ask_ai(settings: Settings, api_key: Option<String>) -> CmdResult<()> {
    let key = match api_key.filter(|k| !k.is_empty()) {
        Some(k) => Some(k),
        None if settings.needs_key() => askai::api_key()?,
        None => None,
    };
    if settings.needs_key() && key.is_none() {
        return Err("Enter the API key.".into());
    }
    askai::test(&settings, key.as_deref()).await
}

/// The prompt for a request. In Remote mode the server builds it from its own store.
async fn prompt(app: &AppHandle, state: &AppState, request: Request) -> CmdResult<Prompt> {
    let remote = app.state::<crate::remote::Remote>();
    if remote.is_connected().await {
        let args = serde_json::json!({ "request": request });
        let preview = crate::remote::call(app, state, &remote, "ask_ai_preview", args).await?;
        let preview: Preview = serde_json::from_value(preview).map_err(err)?;
        return Ok(Prompt {
            system: preview.system,
            user: preview.user,
        });
    }
    askai::topic_prompt(state, request, |q| q, |p| p).await
}

/// The exact prompt and request body that `ask_ai` would send, for the confirmation dialog.
/// With the server's team key, the server's preview names its own provider.
#[tauri::command]
pub async fn ask_ai_preview(
    app: AppHandle,
    state: State<'_, AppState>,
    request: Request,
) -> CmdResult<Preview> {
    let settings: Settings = state.store().setting(KEY).map_err(err)?;
    let remote = app.state::<crate::remote::Remote>();
    if !settings.complete() && remote.is_connected().await {
        let args = serde_json::json!({ "request": request });
        let preview = crate::remote::call(&app, &state, &remote, "ask_ai_preview", args).await?;
        return serde_json::from_value(preview).map_err(err);
    }
    let prompt = prompt(&app, &state, request).await?;
    Ok(Preview::new(prompt, Some(&settings)))
}

/// Asks with the person's own provider, or in Remote mode with the server's team key when the
/// person has none.
#[tauri::command]
pub async fn ask_ai(
    app: AppHandle,
    state: State<'_, AppState>,
    request: Request,
) -> CmdResult<String> {
    let settings: Settings = state.store().setting(KEY).map_err(err)?;
    let remote = app.state::<crate::remote::Remote>();
    let topic = request.topic.label();
    if !settings.complete() && remote.is_connected().await {
        let args = serde_json::json!({ "request": request });
        let answer = crate::remote::call(&app, &state, &remote, "ask_ai", args).await?;
        let server = remote.connected_url().await.unwrap_or_default();
        crate::audit::record(
            &state,
            "ask_ai.send",
            format!("{topic}, team key on {server}"),
        );
        return Ok(answer.as_str().unwrap_or_default().to_owned());
    }
    if !settings.complete() {
        return Err("Set up a provider in Settings > Ask AI first.".into());
    }
    let key = if settings.needs_key() {
        Some(askai::api_key()?.ok_or("No API key is saved. Add one in Settings > Ask AI.")?)
    } else {
        None
    };
    let prompt = prompt(&app, &state, request).await?;
    crate::audit::record(
        &state,
        "ask_ai.send",
        format!(
            "{topic}, {} at {}, model {}, {} bytes",
            settings
                .kind
                .map_or_else(|| "?".into(), |k| format!("{k:?}")),
            settings.base_url,
            settings.model,
            prompt.system.len() + prompt.user.len()
        ),
    );
    askai::ask(&settings, key.as_deref(), &prompt).await
}
