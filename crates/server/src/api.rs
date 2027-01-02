//! The HTTP API. Each desktop command is `POST /v1/<command>` with the same arguments as a JSON
//! object, so the app's calls map one to one.

//!
//! Every call but `/healthz`, `/readyz`, `/v1/info` and a public `/metrics` needs `Authorization: Bearer <token>`.
//! The WebSocket at `/v1/events` takes its token in its first message. `/v1/mcp` serves the
//! read-only MCP tools to AI assistants, masked for everyone.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use querytap_explain::Engine;
use querytap_store::QueryFilter;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::App;
use crate::auth::{self, Caller, Role};
use crate::tls::Peer;
use querytap_core::mask::{ViewerMask, viewer_queries};

pub const API_VERSION: u32 = 1;

pub fn router(app: Arc<App>) -> Router {
    let mcp = app.mcp;
    let router = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(ready))
        .route("/v1/info", get(info))
        .route("/metrics", get(metrics))
        .route("/v1/events", get(crate::events::upgrade))
        .route("/v1/sso", get(sso_info))
        .route("/v1/sso/start", get(sso_start))
        .route("/v1/sso/callback", get(sso_callback))
        .route("/v1/sso/token", post(sso_token))
        .route("/v1/sso/refresh", post(sso_refresh))
        .route("/v1/{command}", post(call));
    let router = if mcp {
        router.merge(querytap_mcp::router(app.clone(), "/v1/mcp"))
    } else {
        router
    };
    router
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            needs_client_cert,
        ))
        .with_state(app)
}

/// The routes a browser opens during sign-in. A browser has no client certificate.
const BROWSER_ROUTES: [&str; 2] = ["/v1/sso/start", "/v1/sso/callback"];

/// With `client_auth = "required"` and sign-in on, the handshake lets clients without a
/// certificate in for the browser routes. Everything else needs one.
async fn needs_client_cert(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if app.cert_per_route && peer.cert.is_none() && !BROWSER_ROUTES.contains(&request.uri().path())
    {
        return Error(
            StatusCode::FORBIDDEN,
            "This server needs a client certificate.".into(),
        )
        .into_response();
    }
    next.run(request).await
}

pub struct Error(StatusCode, String);

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }
}

fn store_err(e: querytap_store::Error) -> Error {
    Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

type Reply = Result<Json<Value>, Error>;

fn ok(value: impl Serialize) -> Reply {
    serde_json::to_value(value)
        .map(Json)
        .map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn ready(State(app): State<Arc<App>>) -> Response {
    match app.core.store().usage() {
        Ok(_) => "ready".into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    }
}

/// The server version. With a valid token it also says who the caller is.
async fn info(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
) -> Json<Value> {
    let mut info = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "apiVersion": API_VERSION,
        "engines": [Engine::Postgres, Engine::MySql, Engine::SqlServer],
    });
    if let Ok(caller) = authenticate(&app, &headers, peer.addr) {
        info["caller"] = json!({ "name": caller.name, "role": caller.role });
    }
    Json(info)
}

/// Prometheus metrics. Any token may read them, or anyone when `[metrics] public = true`.
async fn metrics(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
) -> Response {
    if !app.metrics_public
        && let Err(e) = authenticate(&app, &headers, peer.addr)
    {
        return e.into_response();
    }
    let core = &app.core;
    let listeners = core
        .statuses()
        .into_iter()
        .map(|s| {
            let engine = serde_json::to_value(s.def.engine)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            let up = s.state == querytap_core::listeners::State::Running;
            (s.def.id, s.def.name, engine, up, s.connections)
        })
        .collect();
    // Apart from the snapshot: a store guard in its fields would live to the end of it.
    let tokens_expiring = auth::expiring(&core.store(), querytap_core::now_ms()).len();
    let snapshot = crate::metrics::Snapshot {
        version: env!("CARGO_PKG_VERSION"),
        listeners,
        dropped_events: core.sink.dropped(),
        store_bytes: core.store().bytes().ok(),
        event_clients: app.hub.clients(),
        event_lagged: app.hub.lagged(),
        tokens_expiring,
    };
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        app.hub.metrics.render(&snapshot),
    )
        .into_response()
}

/// Whether the server offers sign-in, and the name for the app's button.
async fn sso_info(State(app): State<Arc<App>>) -> Json<Value> {
    Json(match &app.sso {
        Some(sso) => json!({ "enabled": true, "label": sso.label() }),
        None => json!({ "enabled": false }),
    })
}

fn sso(app: &App) -> Result<&crate::sso::Sso, Error> {
    app.sso.as_ref().ok_or_else(|| {
        Error(
            StatusCode::NOT_FOUND,
            "Single sign-on is not set up.".into(),
        )
    })
}

#[derive(Deserialize)]
struct Start {
    redirect: String,
    state: String,
    challenge: String,
}

/// The app opens this in the system browser. It sends the browser on to the provider.
async fn sso_start(State(app): State<Arc<App>>, Query(start): Query<Start>) -> Response {
    let sso = match sso(&app) {
        Ok(sso) => sso,
        Err(e) => return e.into_response(),
    };
    match sso
        .start(&start.redirect, &start.state, &start.challenge)
        .await
    {
        Ok(url) => Redirect::to(url.as_str()).into_response(),
        Err(e) => page(StatusCode::BAD_REQUEST, &e),
    }
}

#[derive(Deserialize)]
struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

/// The provider sends the browser here, and it goes on to the app.
async fn sso_callback(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Query(back): Query<Callback>,
) -> Response {
    let sso = match sso(&app) {
        Ok(sso) => sso,
        Err(e) => return e.into_response(),
    };
    let finished = sso
        .callback(
            &app.core.store,
            back.state.as_deref().unwrap_or_default(),
            back.code.as_deref(),
            back.error.as_deref(),
            querytap_core::now_ms(),
        )
        .await;
    match finished {
        Ok(finished) => {
            if let Some(user) = &finished.user {
                let detail = format!("{} as {}", sso.label(), user.role);
                app.audit(&user.email, "sso.sign_in", &detail, Some(&peer));
            }
            if let Some((who, why)) = &finished.denied {
                app.audit(who, "sso.denied", why, Some(&peer));
            }
            Redirect::to(finished.redirect.as_str()).into_response()
        }
        Err(e) => page(StatusCode::BAD_REQUEST, &e),
    }
}

/// A short plain page for the browser, when the sign-in can't go back to the app.
fn page(status: StatusCode, message: &str) -> Response {
    (status, format!("QueryTap sign-in: {message}\n")).into_response()
}

async fn sso_token(State(app): State<Arc<App>>, Json(args): Json<Map<String, Value>>) -> Reply {
    let sso = sso(&app)?;
    let code: String = arg(&args, "code")?;
    let verifier: String = arg(&args, "verifier")?;
    let issued = sso
        .token(&app.core.store(), &code, &verifier, querytap_core::now_ms())
        .map_err(|e| Error(StatusCode::BAD_REQUEST, e))?;
    ok(issued)
}

async fn sso_refresh(State(app): State<Arc<App>>, Json(args): Json<Map<String, Value>>) -> Reply {
    sso(&app)?;
    let refresh: String = arg(&args, "refreshToken")?;
    let issued = crate::sso::refresh(&app.core.store(), &refresh, querytap_core::now_ms())
        .map_err(|e| unauthorized(&e))?;
    ok(issued)
}

fn unauthorized(message: &str) -> Error {
    Error(StatusCode::UNAUTHORIZED, message.into())
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
}

/// The caller behind the request's bearer token.
fn authenticate(app: &App, headers: &HeaderMap, peer: SocketAddr) -> Result<Caller, Error> {
    let token =
        bearer(headers).ok_or_else(|| unauthorized("Send Authorization: Bearer <token>."))?;
    let address = peer.ip().to_string();
    auth::check(
        &app.core.store(),
        token,
        querytap_core::now_ms(),
        Some(&address),
    )
    .ok_or_else(|| unauthorized("The token is unknown, revoked or expired."))
}

/// Reads one named argument, as the app sends it.
fn arg<T: DeserializeOwned>(args: &Map<String, Value>, name: &str) -> Result<T, Error> {
    let value = args.get(name).cloned().unwrap_or(Value::Null);
    serde_json::from_value(value).map_err(|e| Error::from(format!("{name}: {e}")))
}

async fn call(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    Path(command): Path<String>,
    headers: HeaderMap,
    body: Option<Json<Map<String, Value>>>,
) -> Reply {
    let caller = authenticate(&app, &headers, peer.addr)?;
    if caller.role < auth::needed(&command) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            format!(
                "{command} needs the {} role.",
                auth::needed(&command).as_str()
            ),
        ));
    }
    let args = body.map(|Json(a)| a).unwrap_or_default();
    if crate::write::is_write(&command) {
        let result = crate::write::run(&app, &caller.name, &command, &args).await;
        let detail =
            crate::write::audit_detail(&crate::write::audit_args(&app.core, &command, &args));
        match result {
            Ok(value) => {
                app.audit(&caller.name, &command, &detail, Some(&peer));
                return Ok(Json(value));
            }
            Err(e) => return Err(Error::from(e)),
        }
    }
    // Viewers only ever see masked values.
    let mask = match caller.role {
        Role::Viewer => Some(ViewerMask::new(&app.core)?),
        _ => None,
    };
    let core = &app.core;
    match command.as_str() {
        "listeners" => listeners(&app, &headers),
        "queries" => {
            let filter: QueryFilter = arg(&args, "filter")?;
            match &mask {
                Some(mask) => ok(viewer_queries(&app.core, mask, filter).map_err(store_err)?),
                None => ok(core.store().queries(&filter).map_err(store_err)?),
            }
        }
        "query_stats" => ok(core
            .store()
            .query_stats(&arg(&args, "filter")?)
            .map_err(store_err)?),
        "index_suggestions" => {
            let mut report = core
                .index_suggestions(arg(&args, "listener")?)
                .await
                .map_err(|e| Error(StatusCode::BAD_REQUEST, e))?;
            if let Some(mask) = &mask {
                for a in report
                    .suggestions
                    .iter_mut()
                    .chain(report.covered.iter_mut())
                {
                    for s in &mut a.shapes {
                        s.fingerprint = mask.text(&s.fingerprint);
                    }
                    // Planner errors can quote values from the statement.
                    for s in a.what_if.iter_mut().flat_map(|w| w.shapes.iter_mut()) {
                        s.fingerprint = mask.text(&s.fingerprint);
                        s.error = s
                            .error
                            .as_ref()
                            .map(|_| "The planner returned an error.".into());
                    }
                }
            }
            ok(report)
        }
        "timeline" => {
            let mut timeline = core
                .store()
                .timeline(&arg(&args, "filter")?)
                .map_err(store_err)?;
            if let Some(mask) = &mask {
                for marker in &mut timeline.markers {
                    marker.detail = mask.text(&marker.detail);
                }
            }
            ok(timeline)
        }
        "query_trends" => ok(core
            .store()
            .query_trends(&arg(&args, "filter")?)
            .map_err(store_err)?),
        "compare_stats" => ok(core
            .store()
            .compare_stats(&arg(&args, "before")?, &arg(&args, "after")?)
            .map_err(store_err)?),
        "tag_keys" => ok(core.store().tag_keys().map_err(store_err)?),
        "tag_stats" => {
            let key: String = arg(&args, "key")?;
            let stats = core
                .store()
                .tag_stats(&arg(&args, "filter")?, &key)
                .map_err(store_err)?;
            match &mask {
                Some(mask) => ok(querytap_core::mask::viewer_tag_stats(mask, &key, stats)),
                None => ok(stats),
            }
        }
        "rules" => ok(core.store().rules().map_err(store_err)?),
        "issue_groups" => {
            let mut groups = core.store().issue_groups().map_err(store_err)?;
            if let Some(mask) = &mask {
                for group in &mut groups {
                    group.detail = mask.text(&group.detail);
                }
            }
            ok(groups)
        }
        "tuning" => ok(core.store().tuning().map_err(store_err)?),
        "masking" => ok(core.store().masking().map_err(store_err)?),
        "count_deletable" => {
            let scope: querytap_store::DeleteScope = arg(&args, "scope")?;
            ok(core.count_deletable(scope).await?)
        }
        "test_masking" => {
            let masking: querytap_proxy::MaskConfig = arg(&args, "masking")?;
            let sql: String = arg(&args, "sql")?;
            let params: Vec<Option<String>> = arg(&args, "params")?;
            let listener: Option<u64> = arg(&args, "listener")?;
            ok(
                querytap_core::mask::test(core, &masking, &sql, params, listener)
                    .map_err(|e| Error(StatusCode::BAD_REQUEST, e))?,
            )
        }
        "storage" => {
            let store = core.store();
            ok(json!({
                "path": app.data_dir.display().to_string(),
                "retention": store.retention().map_err(store_err)?,
                "usage": store.usage().map_err(store_err)?,
                "encrypted": store.encrypted(),
            }))
        }
        "plan_history" => ok(core
            .store()
            .plan_history(arg(&args, "query")?)
            .map_err(store_err)?),
        "history_plan" => {
            let plan = core
                .store()
                .history_plan(arg(&args, "id")?)
                .map_err(store_err)?;
            ok(masked_plan(mask.as_ref(), plan))
        }
        "query_plan" => {
            let plan = core.store().plan(arg(&args, "id")?).map_err(store_err)?;
            ok(masked_plan(mask.as_ref(), plan))
        }
        "auto_explain" => {
            let listener: u64 = arg(&args, "listener")?;
            let config = core.store().auto_explain(listener).map_err(store_err)?;
            let mut view = serde_json::to_value(config)
                .map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            view["hasPassword"] = core.explain_password(listener)?.is_some().into();
            view["lockError"] = querytap_core::locks::last_error(listener).into();
            Ok(Json(view))
        }
        "explain_login" => {
            let (user, database) = core
                .store()
                .connection_login(arg(&args, "connection")?)
                .map_err(store_err)?;
            ok(json!({
                "user": user.unwrap_or_default(),
                "database": database.unwrap_or_default(),
            }))
        }
        "explain_writes" => {
            let listener: u64 = arg(&args, "listener")?;
            let sql: String = arg(&args, "sql")?;
            let engine = core
                .defs()
                .into_iter()
                .find(|d| d.id == listener)
                .map_or(Engine::Postgres, |d| d.engine);
            ok(querytap_explain::writes(engine, &sql))
        }
        "ca_status" => ok(core.ca.status()?),
        "replay_preview" => {
            let request: querytap_core::replay::ReplayRequest = arg(&args, "request")?;
            ok(core.replay_preview(&request)?)
        }
        "replay_status" => ok(core.replay_status()),
        "export_text" => {
            // The desktop app writes the file. Viewers get masked rows, like everywhere else.
            let filter: QueryFilter = arg(&args, "filter")?;
            if mask.is_some() && filter.text.as_deref().is_some_and(|t| !t.is_empty()) {
                // A search runs on stored text, so it could find values a viewer can't see.
                return Err(Error::from(
                    "Viewers can't export a text search. Clear the search, then export.".to_owned(),
                ));
            }
            let ids: Vec<i64> = arg::<Option<Vec<i64>>>(&args, "ids")?.unwrap_or_default();
            let format: querytap_store::Format = arg(&args, "format")?;
            // With a password the export leaves the server only inside an AES-256 ZIP.
            let password: Option<String> =
                arg::<Option<String>>(&args, "password")?.filter(|p| !p.is_empty());
            if let Some(password) = &password {
                querytap_store::check_export_password(password)
                    .map_err(|e| Error::from(e.to_string()))?;
            }
            let names = core.defs().into_iter().map(|d| (d.id, d.name)).collect();
            let mut out = Vec::new();
            querytap_store::export_queries(&mut out, format, names, &filter, &ids, |f| {
                let records = core.store().queries(f)?;
                Ok(match &mask {
                    Some(mask) => records.into_iter().map(|r| mask.record(r)).collect(),
                    None => records,
                })
            })
            .map_err(store_err)?;
            match password {
                Some(password) => {
                    let name: Option<String> = arg(&args, "name")?;
                    let name = name.as_deref().unwrap_or("export");
                    let zip =
                        querytap_store::encrypt_zip(name, &out, &password).map_err(store_err)?;
                    use base64::Engine;
                    ok(json!({ "zip": base64::engine::general_purpose::STANDARD.encode(zip) }))
                }
                None => ok(json!({ "text": String::from_utf8_lossy(&out) })),
            }
        }
        "inline_params" => {
            let sql: String = arg(&args, "sql")?;
            let params: Vec<Option<String>> = arg(&args, "params")?;
            let names: Option<Vec<String>> = arg(&args, "names")?;
            ok(querytap_store::inline_params(
                &sql,
                &params,
                &names.unwrap_or_default(),
            ))
        }
        "ask_ai_server" => ok(app
            .ask_ai
            .as_ref()
            .map(|team| team.offer(&caller.name, querytap_core::now_ms()))),
        "ask_ai_preview" | "ask_ai" => {
            let request = crate::askai::request(&args)?;
            let query = request.query_id;
            let topic = request.topic.label();
            // Replay results hold unmasked statements and errors, like replay_status.
            if request.topic == querytap_askai::Topic::Replay && caller.role < Role::Operator {
                return Err(Error(
                    StatusCode::FORBIDDEN,
                    "Asking about replay results needs the operator role.".into(),
                ));
            }
            let prompt = querytap_askai::topic_prompt(
                core,
                request,
                |q| match &mask {
                    Some(mask) => mask.record(q),
                    None => q,
                },
                |p| match &mask {
                    Some(mask) => mask.json(p),
                    None => p,
                },
            )
            .await
            .map_err(Error::from)?;
            if command == "ask_ai_preview" {
                let settings = app.ask_ai.as_ref().map(|team| team.settings());
                return ok(querytap_askai::Preview::new(prompt, settings));
            }
            let team = app.ask_ai.as_ref().ok_or_else(|| {
                Error(
                    StatusCode::NOT_FOUND,
                    "This server has no team key for Ask AI.".into(),
                )
            })?;
            let detail = match query {
                Some(id) if topic == "query" => format!("query {id}"),
                _ => topic.to_owned(),
            };
            app.audit(&caller.name, "ask_ai", &detail, Some(&peer));
            let answer = team
                .ask(&caller.name, &prompt, querytap_core::now_ms())
                .await
                .map_err(|e| {
                    let status = if e.starts_with("You used all") {
                        StatusCode::TOO_MANY_REQUESTS
                    } else {
                        StatusCode::BAD_GATEWAY
                    };
                    Error(status, e)
                })?;
            ok(answer)
        }
        "tokens" => ok(core.store().tokens().map_err(store_err)?),
        "users" => ok(core.store().users().map_err(store_err)?),
        "remove_user" => {
            let id: i64 = arg(&args, "id")?;
            if !core.store().remove_user(id).map_err(store_err)? {
                return Err(Error(
                    StatusCode::NOT_FOUND,
                    format!("No user has id {id}."),
                ));
            }
            app.audit(
                &caller.name,
                "user.remove",
                &format!("user {id}"),
                Some(&peer),
            );
            ok(json!({}))
        }
        "sign_out" => {
            // Ends the session the call came with. A token has no session to end.
            if let Some(token) = bearer(&headers)
                && token.starts_with(crate::sso::SESSION_PREFIX)
            {
                core.store()
                    .end_session(&auth::hash(token))
                    .map_err(store_err)?;
            }
            ok(json!({}))
        }
        "create_token" => {
            let name: String = arg(&args, "name")?;
            let role = Role::parse(&arg::<String>(&args, "role")?)?;
            let expires_days: Option<u32> = arg(&args, "expiresDays")?;
            let (token, record) = auth::create(
                &core.store(),
                &app.tokens,
                &name,
                role,
                expires_days,
                querytap_core::now_ms(),
            )?;
            let detail = format!("{} ({})", record.name, record.role);
            app.audit(&caller.name, "token.create", &detail, Some(&peer));
            ok(json!({ "token": token, "record": record }))
        }
        "rotate_token" => {
            let id: i64 = arg(&args, "id")?;
            let (token, record) =
                auth::rotate(&core.store(), &app.tokens, id, querytap_core::now_ms())?;
            let detail = format!("token {id} ({})", record.name);
            app.audit(&caller.name, "token.rotate", &detail, Some(&peer));
            ok(json!({ "token": token, "record": record }))
        }
        "revoke_token" => {
            let id: i64 = arg(&args, "id")?;
            if !core.store().revoke_token(id).map_err(store_err)? {
                return Err(Error(
                    StatusCode::NOT_FOUND,
                    format!("No token has id {id}."),
                ));
            }
            app.audit(
                &caller.name,
                "token.revoke",
                &format!("token {id}"),
                Some(&peer),
            );
            ok(json!({}))
        }
        "audit_log" => {
            let before: Option<i64> = arg(&args, "before")?;
            let limit: Option<usize> = arg(&args, "limit")?;
            let limit = limit.unwrap_or(200).clamp(1, 1000);
            let action: Option<String> = arg(&args, "action")?;
            ok(core
                .store()
                .audit_log(before, limit, action.as_deref())
                .map_err(store_err)?)
        }
        "audit_actions" => ok(core.store().audit_actions().map_err(store_err)?),
        "verify_audit" => ok(core.store().verify_audit().map_err(store_err)?),
        _ => Err(Error(
            StatusCode::NOT_FOUND,
            format!("{command} is not an API command."),
        )),
    }
}

fn masked_plan(mask: Option<&ViewerMask>, plan: Option<Value>) -> Option<Value> {
    match mask {
        Some(mask) => plan.map(|p| mask.json(p)),
        None => plan,
    }
}

/// Whether the QueryTap app behind a request knows an engine. Apps before 0.8.0 don't say which
/// they know, and show any other engine as PostgreSQL.
fn shows(headers: &HeaderMap, engine: &str) -> bool {
    let header = |name| headers.get(name).and_then(|v| v.to_str().ok());
    if !header("user-agent").is_some_and(|a| a.starts_with("QueryTap/")) {
        return true;
    }
    header("querytap-engines")
        .unwrap_or("postgres,mysql")
        .split(',')
        .any(|e| e == engine)
}

/// The listener statuses, each marked with whether the config file owns it.
fn listeners(app: &App, headers: &HeaderMap) -> Reply {
    let statuses = app
        .core
        .statuses()
        .into_iter()
        .map(|status| {
            let from_config = app.from_config.contains(&status.def.name);
            let mut value = serde_json::to_value(status)?;
            let engine = value["engine"].as_str().unwrap_or_default();
            if value["error"].is_null() && !shows(headers, engine) {
                value["error"] = format!(
                    "This app is too old for {engine} listeners. Update QueryTap on this computer."
                )
                .into();
            }
            value["fromConfig"] = from_config.into();
            Ok(value)
        })
        .collect::<Result<Vec<_>, serde_json::Error>>()
        .map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(Value::Array(statuses)))
}
