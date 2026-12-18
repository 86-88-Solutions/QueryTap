//! A read-only MCP server over QueryTap's captures. AI assistants read issues, queries, query
//! stats and plans through it. Every value is masked the way a viewer sees it, and no tool
//! changes anything.
//!
//! The server speaks MCP over Streamable HTTP: JSON-RPC in a POST, one JSON reply. It answers
//! clients on protocol 2026-07-28 (version in each request's `_meta`, `server/discover`) and
//! older clients that start with `initialize`. It keeps no session, so every request stands on
//! its own.

mod http;
mod tools;

pub use http::{Host, router, serve};

use querytap_core::Core;
use serde_json::{Map, Value, json};

/// The newest protocol version. Requests on it carry the version in `_meta`.
pub const LATEST: &str = "2026-07-28";
/// Versions that start with `initialize`, newest first.
pub const LEGACY: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const UNSUPPORTED_VERSION: i64 = -32022;

const INSTRUCTIONS: &str = "QueryTap captures the SQL that apps send to PostgreSQL, MySQL and \
MariaDB, and flags problems such as N+1 queries, slow queries and full scans. Start with \
list_issues for what is wrong, or query_stats for what costs the most time. Use search_queries \
and get_query for single statements and get_plan for a query's plan, findings and index \
suggestions. query_trends and compare_ranges show which shapes got slower over time or between \
two ranges, index_suggestions lists indexes per table, and replay_results shows the latest \
replay. Values in SQL, parameters and plans are masked. Every tool is read-only.";

/// Who answers, for `serverInfo`.
#[derive(Debug, Clone, Copy)]
pub struct Info {
    pub name: &'static str,
    pub version: &'static str,
}

/// What a JSON-RPC message gets back.
#[derive(Debug, PartialEq)]
pub enum Reply {
    /// A response to send as JSON.
    Json(Value),
    /// A notification or a response from the client: nothing to send back.
    Accepted,
}

fn error(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Answers one JSON-RPC message, or a batch of them (protocol 2025-03-26).
pub async fn handle(core: &Core, info: Info, message: Value) -> Reply {
    match message {
        Value::Array(batch) if batch.is_empty() => Reply::Json(error(
            Value::Null,
            INVALID_REQUEST,
            "An empty batch is not a request.",
            None,
        )),
        Value::Array(batch) => {
            let mut replies: Vec<Value> = Vec::new();
            for m in batch {
                if let Reply::Json(v) = one(core, info, m).await {
                    replies.push(v);
                }
            }
            if replies.is_empty() {
                Reply::Accepted
            } else {
                Reply::Json(Value::Array(replies))
            }
        }
        message => one(core, info, message).await,
    }
}

async fn one(core: &Core, info: Info, message: Value) -> Reply {
    let Value::Object(message) = message else {
        return Reply::Json(error(
            Value::Null,
            INVALID_REQUEST,
            "A message is a JSON object.",
            None,
        ));
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // A response to a request the server never sent, or something else: nothing to say.
        return Reply::Accepted;
    };
    let Some(id) = message.get("id").cloned() else {
        // Notifications, such as notifications/initialized, need no answer.
        return Reply::Accepted;
    };
    let params = match message.get("params") {
        Some(Value::Object(p)) => p.clone(),
        None | Some(Value::Null) => Map::new(),
        Some(_) => return Reply::Json(error(id, INVALID_PARAMS, "params is an object.", None)),
    };
    let version = params
        .get("_meta")
        .and_then(|m| m.get(META_VERSION))
        .and_then(Value::as_str);
    Reply::Json(match version {
        Some(LATEST) => latest(core, info, id, method, &params).await,
        Some(other) => error(
            id,
            UNSUPPORTED_VERSION,
            "Unsupported protocol version",
            Some(json!({ "supported": supported(), "requested": other })),
        ),
        None => legacy(core, info, id, method, &params).await,
    })
}

/// Every version, newest first.
pub fn supported() -> Vec<&'static str> {
    std::iter::once(LATEST).chain(LEGACY).collect()
}

fn server_info(info: Info) -> Value {
    json!({ "name": info.name, "title": "QueryTap", "version": info.version })
}

fn capabilities() -> Value {
    json!({ "tools": { "listChanged": false } })
}

/// A request on protocol 2026-07-28. Results say they are complete, and lists say how long
/// a client may keep them.
async fn latest(
    core: &Core,
    info: Info,
    id: Value,
    method: &str,
    params: &Map<String, Value>,
) -> Value {
    let mut out = match method {
        "server/discover" => json!({
            "supportedVersions": supported(),
            "capabilities": capabilities(),
            "_meta": { "io.modelcontextprotocol/serverInfo": server_info(info) },
            "instructions": INSTRUCTIONS,
            "ttlMs": 3_600_000,
            "cacheScope": "public",
        }),
        "tools/list" => {
            let mut list = tools::list();
            list["ttlMs"] = 3_600_000.into();
            list["cacheScope"] = "public".into();
            list
        }
        "tools/call" => match tools::call(core, params).await {
            Ok(v) => v,
            Err(e) => return error(id, INVALID_PARAMS, &e, None),
        },
        "ping" => json!({}),
        _ => return not_found(id, method),
    };
    out["resultType"] = "complete".into();
    result(id, out)
}

/// A request from a client that starts with `initialize`.
async fn legacy(
    core: &Core,
    info: Info,
    id: Value,
    method: &str,
    params: &Map<String, Value>,
) -> Value {
    match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            // The client's version when the server speaks it, else the newest the server has.
            let version = LEGACY
                .iter()
                .find(|v| Some(**v) == asked)
                .copied()
                .unwrap_or(LEGACY[0]);
            result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": capabilities(),
                    "serverInfo": server_info(info),
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, tools::list()),
        "tools/call" => match tools::call(core, params).await {
            Ok(v) => result(id, v),
            Err(e) => error(id, INVALID_PARAMS, &e, None),
        },
        _ => not_found(id, method),
    }
}

fn not_found(id: Value, method: &str) -> Value {
    error(
        id,
        METHOD_NOT_FOUND,
        &format!("{method} is not a method of this read-only server."),
        None,
    )
}
