//! The HTTP API. Each desktop command is `POST /v1/<command>` with the same arguments as a JSON
//! object, so the app's calls map one to one.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use querytap_explain::Engine;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::App;

pub const API_VERSION: u32 = 1;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(ready))
        .route("/v1/info", get(info))
        .route("/v1/events", get(crate::events::upgrade))
        .route("/v1/{command}", post(call))
        .with_state(app)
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

async fn info() -> Json<Value> {
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "apiVersion": API_VERSION,
        "engines": [Engine::Postgres, Engine::MySql],
    }))
}

/// Reads one named argument, as the app sends it.
fn arg<T: DeserializeOwned>(args: &Map<String, Value>, name: &str) -> Result<T, Error> {
    let value = args.get(name).cloned().unwrap_or(Value::Null);
    serde_json::from_value(value).map_err(|e| Error::from(format!("{name}: {e}")))
}

async fn call(
    State(app): State<Arc<App>>,
    Path(command): Path<String>,
    body: Option<Json<Map<String, Value>>>,
) -> Reply {
    let args = body.map(|Json(a)| a).unwrap_or_default();
    let core = &app.core;
    match command.as_str() {
        "listeners" => listeners(&app),
        "queries" => ok(core
            .store()
            .queries(&arg(&args, "filter")?)
            .map_err(store_err)?),
        "query_stats" => ok(core
            .store()
            .query_stats(&arg(&args, "filter")?)
            .map_err(store_err)?),
        "rules" => ok(core.store().rules().map_err(store_err)?),
        "issue_groups" => ok(core.store().issue_groups().map_err(store_err)?),
        "tuning" => ok(core.store().tuning().map_err(store_err)?),
        "masking" => ok(core.store().masking().map_err(store_err)?),
        "storage" => {
            let store = core.store();
            ok(json!({
                "path": app.data_dir.display().to_string(),
                "retention": store.retention().map_err(store_err)?,
                "usage": store.usage().map_err(store_err)?,
            }))
        }
        "plan_history" => ok(core
            .store()
            .plan_history(arg(&args, "query")?)
            .map_err(store_err)?),
        "history_plan" => ok(core
            .store()
            .history_plan(arg(&args, "id")?)
            .map_err(store_err)?),
        "query_plan" => ok(core.store().plan(arg(&args, "id")?).map_err(store_err)?),
        "auto_explain" => {
            let listener: u64 = arg(&args, "listener")?;
            let config = core.store().auto_explain(listener).map_err(store_err)?;
            let mut view = serde_json::to_value(config)
                .map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            view["hasPassword"] = core.explain_password(listener)?.is_some().into();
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
        "inline_params" => {
            let sql: String = arg(&args, "sql")?;
            let params: Vec<Option<String>> = arg(&args, "params")?;
            ok(querytap_store::inline_params(&sql, &params))
        }
        _ => Err(Error(
            StatusCode::NOT_FOUND,
            format!("{command} is not an API command."),
        )),
    }
}

/// The listener statuses, each marked with whether the config file owns it.
fn listeners(app: &App) -> Reply {
    let statuses = app
        .core
        .statuses()
        .into_iter()
        .map(|status| {
            let from_config = app.from_config.contains(&status.def.name);
            let mut value = serde_json::to_value(status)?;
            value["fromConfig"] = from_config.into();
            Ok(value)
        })
        .collect::<Result<Vec<_>, serde_json::Error>>()
        .map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(Value::Array(statuses)))
}
