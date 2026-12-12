use querytap_store::{MaskMode, QueryFilter};
use serde::Serialize;
use tauri::State;

use super::{CmdResult, err};
use crate::askai::{self, Context, Prompt, Request, Settings};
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
    /// A provider is saved and ready: Ask AI buttons are on.
    configured: bool,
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
    }
}

#[tauri::command]
pub fn ask_ai_settings(state: State<'_, AppState>) -> CmdResult<SettingsView> {
    let mut settings: Settings = state.store().setting(KEY).map_err(err)?;
    // A keychain that is down is worth a message even before a provider is saved.
    let mut v = view(std::mem::take(&mut settings));
    if v.keychain_error.is_none()
        && let Err(e) = askai::api_key()
    {
        v.keychain_error = Some(e);
    }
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

fn context(state: &AppState, request: Request) -> CmdResult<Context> {
    let store = state.store();
    let mut ctx = Context {
        plan: request.plan,
        findings: request.findings,
        ..Default::default()
    };
    let Some(id) = request.query_id else {
        return Err("There is no query to ask about.".into());
    };
    let found = store
        .queries(&QueryFilter {
            before: Some(id + 1),
            after: Some(id - 1),
            limit: 1,
            ..Default::default()
        })
        .map_err(err)?;
    let q = found
        .into_iter()
        .next()
        .ok_or("This query is no longer stored.")?;
    // The stored SQL and values are already masked. With masking off, values are not sent.
    let masking = store.masking().map_err(err)?;
    ctx.params = (masking.mode != MaskMode::Off).then(|| q.params.clone());
    ctx.sql = q.sql.to_string();
    ctx.duration_us = Some(q.duration_us);
    ctx.rows = q.rows;
    ctx.engine = state
        .defs()
        .into_iter()
        .find(|d| d.id == q.listener)
        .map_or_else(Default::default, |d| d.engine);
    if ctx.plan.is_none() {
        ctx.plan = store.plan(id).map_err(err)?;
    }
    if ctx.findings.is_empty() {
        ctx.findings = q
            .issues
            .iter()
            .map(|i| askai::Finding {
                rule: i.rule.as_str().to_owned(),
                detail: i.detail.clone(),
            })
            .collect();
    }
    Ok(ctx)
}

/// The exact prompt that `ask_ai` would send, for the confirmation dialog.
#[tauri::command]
pub fn ask_ai_preview(state: State<'_, AppState>, request: Request) -> CmdResult<Prompt> {
    Ok(askai::build_prompt(&context(&state, request)?))
}

#[tauri::command]
pub async fn ask_ai(state: State<'_, AppState>, request: Request) -> CmdResult<String> {
    let settings: Settings = state.store().setting(KEY).map_err(err)?;
    if !settings.complete() {
        return Err("Set up a provider in Settings > Ask AI first.".into());
    }
    let key = if settings.needs_key() {
        Some(askai::api_key()?.ok_or("No API key is saved. Add one in Settings > Ask AI.")?)
    } else {
        None
    };
    let prompt = askai::build_prompt(&context(&state, request)?);
    askai::ask(&settings, key.as_deref(), &prompt).await
}
