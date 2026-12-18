//! MCP over Streamable HTTP: JSON-RPC in a POST, one JSON reply, no event stream and no session.

use std::sync::Arc;

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use querytap_core::Core;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::{Info, PARSE_ERROR, Reply, handle, supported};

/// Where the MCP server runs: querytapd, or the desktop app in Local mode.
pub trait Host: Send + Sync + 'static {
    fn core(&self) -> &Core;
    fn info(&self) -> Info;
    /// Who the bearer token belongs to, or `None` to refuse the call.
    fn authorize(&self, token: &str) -> Option<String>;
    /// A tool call, for an audit log.
    fn called(&self, _caller: &str, _tool: &str) {}
}

/// `POST <path>` answers MCP. Other methods get 405, since the server offers no event stream.
pub fn router<H: Host, S: Clone + Send + Sync + 'static>(host: Arc<H>, path: &str) -> Router<S> {
    Router::new()
        .route(path, post(call::<H>).fallback(not_allowed))
        .with_state(host)
}

/// Serves MCP at `/mcp` until the future is dropped.
pub async fn serve<H: Host>(listener: TcpListener, host: Arc<H>) -> std::io::Result<()> {
    axum::serve(listener, router::<H, ()>(host, "/mcp")).await
}

async fn not_allowed() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, "POST")],
        "This MCP server answers POST only.\n",
    )
        .into_response()
}

fn refuse(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// Browsers send an Origin. Only pages on this computer may call, so a web page can't reach
/// the server through DNS rebinding. MCP clients send no Origin.
fn origin_allowed(origin: &str) -> bool {
    let Some(rest) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return false;
    };
    let host = match rest.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => rest.split(':').next().unwrap_or_default(),
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

async fn call<H: Host>(
    State(host): State<Arc<H>>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    if let Some(origin) = headers.get(header::ORIGIN)
        && !origin.to_str().is_ok_and(origin_allowed)
    {
        return refuse(
            StatusCode::FORBIDDEN,
            "Requests from this origin are refused.",
        );
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    let Some(caller) = token.and_then(|t| host.authorize(t)) else {
        let mut response = refuse(
            StatusCode::UNAUTHORIZED,
            "Send Authorization: Bearer <token> with a valid token.",
        );
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return response;
    };
    if let Some(version) = headers.get("mcp-protocol-version")
        && !version.to_str().is_ok_and(|v| supported().contains(&v))
    {
        return refuse(
            StatusCode::BAD_REQUEST,
            &format!(
                "Unsupported MCP-Protocol-Version. Supported: {}.",
                supported().join(", ")
            ),
        );
    }
    // Checked only after the token, so a caller without one learns nothing from the body.
    let message = match body {
        Ok(Json(message)) => message,
        Err(e) => {
            let error = json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": PARSE_ERROR, "message": format!("Parse error: {}", e.body_text()) },
            });
            return (e.status(), Json(error)).into_response();
        }
    };
    for tool in tool_calls(&message) {
        host.called(&caller, &tool);
    }
    match handle(host.core(), host.info(), message).await {
        Reply::Json(reply) => Json(reply).into_response(),
        Reply::Accepted => StatusCode::ACCEPTED.into_response(),
    }
}

/// The tools a message calls, for the audit log.
fn tool_calls(message: &Value) -> Vec<String> {
    let one = |m: &Value| {
        (m.get("method")? == "tools/call")
            .then(|| m.get("params")?.get("name")?.as_str().map(str::to_owned))
            .flatten()
    };
    match message {
        Value::Array(batch) => batch.iter().filter_map(one).collect(),
        m => one(m).into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::origin_allowed;

    #[test]
    fn only_local_origins() {
        assert!(origin_allowed("http://localhost:5173"));
        assert!(origin_allowed("http://127.0.0.1"));
        assert!(origin_allowed("https://[::1]:8080"));
        assert!(!origin_allowed("https://example.com"));
        assert!(!origin_allowed("http://localhost.example.com"));
        assert!(!origin_allowed("null"));
    }
}
