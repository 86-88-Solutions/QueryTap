//! Commands that change something. Operators run EXPLAIN, tune and mute rules, recheck and
//! start or stop listeners. Admins also change listeners, masking, retention, auto-EXPLAIN
//! and the CA. Every change goes to the audit log.

use querytap_core::Core;
use querytap_store::{AutoExplain, ListenerDef, MaskConfig, Retention, Rules, Tuning};
use serde_json::{Map, Value, json};

use crate::App;

/// Most characters of a command's arguments kept in the audit log.
const AUDIT_DETAIL: usize = 500;

/// Whether `command` is one of these.
pub fn is_write(command: &str) -> bool {
    OPERATOR.contains(&command) || ADMIN.contains(&command)
}

pub const OPERATOR: &[&str] = &[
    "explain_query",
    "mute_query",
    "unmute_query",
    "set_tuning",
    "set_rules",
    "recheck",
    "start_listener",
    "stop_listener",
    "start_all",
    "stop_all",
    "replay_start",
    "replay_cancel",
];

pub const ADMIN: &[&str] = &[
    "save_listener",
    "delete_listener",
    "set_masking",
    "apply_masking",
    "set_retention",
    "prune_captures",
    "clear_captures",
    "delete_captures",
    "compact_store",
    "set_auto_explain",
    "regenerate_ca",
];

type Args = Map<String, Value>;

fn arg<T: serde::de::DeserializeOwned>(args: &Args, name: &str) -> Result<T, String> {
    let value = args.get(name).cloned().unwrap_or(Value::Null);
    serde_json::from_value(value).map_err(|e| format!("{name}: {e}"))
}

fn store_err(e: querytap_store::Error) -> String {
    e.to_string()
}

fn to_value(value: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// A call's arguments for the audit log. A replay also names its target's upstream, as the
/// listener may change later.
pub fn audit_args(core: &Core, command: &str, args: &Args) -> Args {
    let mut args = args.clone();
    if command == "replay_start"
        && let Some(request) = args.get("request")
    {
        let id = request["target"]
            .as_u64()
            .or_else(|| request["listener"].as_u64());
        if let Some(def) = core.defs().into_iter().find(|d| Some(d.id) == id) {
            args.insert(
                "target".into(),
                json!(format!(
                    "{} ({}:{})",
                    def.name, def.upstream_host, def.upstream_port
                )),
            );
        }
    }
    args
}

/// What the audit log keeps of a call: its arguments without passwords, cut short.
pub fn audit_detail(args: &Args) -> String {
    let mut args = args.clone();
    if args.contains_key("password") {
        args.insert("password".into(), json!("(hidden)"));
    }
    // A delete's search text may be the very value being deleted.
    if let Some(text) = args
        .get_mut("scope")
        .and_then(|s| s.pointer_mut("/filter/text"))
        && !text.is_null()
    {
        *text = json!("(hidden)");
    }
    let text = Value::Object(args).to_string();
    match text.char_indices().nth(AUDIT_DETAIL) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text,
    }
}

/// Runs a write command for `who`. The caller has already checked the role.
pub async fn run(app: &App, who: &str, command: &str, args: &Args) -> Result<Value, String> {
    let core = &app.core;
    match command {
        "explain_query" => {
            let listener: u64 = arg(args, "listener")?;
            let def = find(core, listener)?;
            let engine = def.engine;
            let target = querytap_core::explain::target(
                def,
                arg(args, "user")?,
                arg(args, "database")?,
                arg(args, "password")?,
            )?;
            let sql: String = arg(args, "sql")?;
            let options = querytap_explain::Options {
                analyze: arg(args, "analyze")?,
                buffers: arg::<Option<bool>>(args, "buffers")?.unwrap_or(false),
                confirm_writes: arg(args, "confirmWrites")?,
            };
            let plan = querytap_explain::explain(engine, &target, &sql, options)
                .await
                .map_err(|e| e.to_string())?;
            to_value(plan)
        }
        "mute_query" => {
            let fingerprint: String = arg(args, "fingerprint")?;
            core.store().mute(&fingerprint).map_err(store_err)?;
            Ok(json!(null))
        }
        "unmute_query" => {
            let fingerprint: String = arg(args, "fingerprint")?;
            core.store().unmute(&fingerprint).map_err(store_err)?;
            Ok(json!(null))
        }
        "set_tuning" => {
            let tuning: Tuning = arg(args, "tuning")?;
            core.store().set_tuning(&tuning).map_err(store_err)?;
            Ok(json!(null))
        }
        "set_rules" => {
            let rules: Rules = arg(args, "rules")?;
            core.store().set_rules(&rules).map_err(store_err)?;
            Ok(json!(null))
        }
        "recheck" => {
            let (from, to): (u64, u64) = (arg(args, "fromMs")?, arg(args, "toMs")?);
            to_value(core.store().recheck(from, to).map_err(store_err)?)
        }
        "start_listener" => {
            let def = find(core, arg(args, "id")?)?;
            let started = core.start(&def).await;
            core.listeners_changed();
            started.map(|()| json!(null))
        }
        "stop_listener" => {
            core.listeners.stop(arg(args, "id")?).await;
            core.listeners_changed();
            Ok(json!(null))
        }
        "start_all" => {
            core.start_all(false).await;
            core.listeners_changed();
            Ok(json!(null))
        }
        "stop_all" => {
            core.stop_all().await;
            core.listeners_changed();
            Ok(json!(null))
        }
        "save_listener" => {
            let def: ListenerDef = arg(args, "def")?;
            let owned = |name: &str| app.from_config.contains(name);
            let current = core
                .defs()
                .into_iter()
                .find(|d| d.id == def.id && def.id != 0);
            if owned(&def.name) || current.as_ref().is_some_and(|d| owned(&d.name)) {
                return Err(format!(
                    "{} comes from the server's config file. Change it there.",
                    current.map_or(def.name.clone(), |d| d.name)
                ));
            }
            querytap_core::listeners::validate(&def)?;
            let restart = def.id == 0 || core.listeners.is_running(def.id);
            let saved = core.store().save_listener(&def).map_err(store_err)?;
            if restart {
                let _ = core.start(&saved).await;
            }
            core.listeners_changed();
            let status = core
                .statuses()
                .into_iter()
                .find(|s| s.def.id == saved.id)
                .ok_or("The listener was not saved.")?;
            to_value(status)
        }
        "delete_listener" => {
            let id: u64 = arg(args, "id")?;
            if let Some(def) = core.defs().into_iter().find(|d| d.id == id)
                && app.from_config.contains(&def.name)
            {
                return Err(format!(
                    "{} comes from the server's config file. Remove it there.",
                    def.name
                ));
            }
            core.listeners.stop(id).await;
            core.store().delete_listener(id).map_err(store_err)?;
            core.listeners_changed();
            Ok(json!(null))
        }
        "set_masking" => {
            if app.masking_from_config {
                return Err("Masking comes from the server's config file. Change it there.".into());
            }
            let masking: MaskConfig = arg(args, "masking")?;
            masking.validate()?;
            core.store().set_masking(&masking).map_err(store_err)?;
            restart_running(core, |_| true).await;
            Ok(json!(null))
        }
        "apply_masking" => to_value(querytap_core::mask::apply_to_stored(core)?),
        "set_retention" => {
            let retention: Retention = arg(args, "retention")?;
            let store = core.store();
            store.set_retention(&retention).map_err(store_err)?;
            to_value(store.prune(querytap_core::now_ms()).map_err(store_err)?)
        }
        "prune_captures" => to_value(
            core.store()
                .prune(querytap_core::now_ms())
                .map_err(store_err)?,
        ),
        "clear_captures" => {
            core.delete_captures(&querytap_store::DeleteScope::All)?;
            core.store().compact().map_err(store_err)?;
            Ok(json!(null))
        }
        "delete_captures" => {
            let scope: querytap_store::DeleteScope = arg(args, "scope")?;
            to_value(core.delete_captures(&scope)?)
        }
        "compact_store" => {
            core.store().compact().map_err(store_err)?;
            Ok(json!(null))
        }
        "set_auto_explain" => {
            let listener: u64 = arg(args, "listener")?;
            let config: AutoExplain = arg(args, "config")?;
            let password: Option<String> = arg(args, "password")?;
            if let Some(password) = password.filter(|p| !p.is_empty()) {
                core.set_explain_password(listener, &password)?;
            }
            if config.enabled {
                if config.user.is_empty() || config.database.is_empty() {
                    return Err("Enter the user and the database to log in with.".into());
                }
                if core.explain_password(listener)?.is_none() {
                    return Err("Enter the password for this login.".into());
                }
            }
            core.store()
                .set_auto_explain(listener, config)
                .map_err(store_err)?;
            Ok(json!(null))
        }
        "regenerate_ca" => {
            core.ca.regenerate()?;
            restart_running(core, |d| d.client_tls != "off").await;
            tracing::warn!(
                "The server CA was regenerated. Restart querytapd if its API uses a self-signed \
                 certificate, then trust the new fingerprint in the desktop app."
            );
            to_value(core.ca.status()?.ok_or("The CA was not created.")?)
        }
        "replay_start" => {
            let request: querytap_core::replay::ReplayRequest = arg(args, "request")?;
            let password: String = arg(args, "password")?;
            core.replay_start(request, password, Some(who.to_owned()))?;
            Ok(json!(null))
        }
        "replay_cancel" => {
            core.replay_cancel();
            Ok(json!(null))
        }
        _ => Err(format!("{command} is not a write command.")),
    }
}

fn find(core: &Core, id: u64) -> Result<ListenerDef, String> {
    core.defs()
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| "That listener no longer exists.".into())
}

/// Restarts the running listeners that `pick` chooses, so they pick up new settings.
async fn restart_running(core: &Core, pick: impl Fn(&ListenerDef) -> bool) {
    for def in core.defs() {
        if pick(&def) && core.listeners.is_running(def.id) {
            let _ = core.start(&def).await;
        }
    }
    core.listeners_changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_detail_hides_delete_search_text() {
        let args =
            json!({ "scope": { "kind": "filter", "filter": { "text": "4111", "listener": 1 } } });
        let detail = audit_detail(args.as_object().unwrap());
        assert!(!detail.contains("4111"), "{detail}");
        assert!(detail.contains("(hidden)") && detail.contains("listener"));
    }

    #[test]
    fn audit_detail_hides_passwords_and_stays_short() {
        let mut args = Args::new();
        args.insert("listener".into(), json!(1));
        args.insert("password".into(), json!("hunter2"));
        let detail = audit_detail(&args);
        assert!(
            !detail.contains("hunter2") && detail.contains("(hidden)"),
            "{detail}"
        );
        args.insert("sql".into(), json!("x".repeat(2000)));
        assert_eq!(audit_detail(&args).chars().count(), AUDIT_DETAIL + 3);
    }

    #[test]
    fn every_write_command_has_a_role() {
        for command in OPERATOR {
            assert_eq!(
                crate::auth::needed(command),
                crate::auth::Role::Operator,
                "{command}"
            );
        }
        for command in ADMIN {
            assert_eq!(
                crate::auth::needed(command),
                crate::auth::Role::Admin,
                "{command}"
            );
        }
    }
}
