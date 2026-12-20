//! Live events from the server, passed on to the window as the same events Local mode emits.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex;
use tokio_tungstenite::Connector;
use tokio_tungstenite::tungstenite::Message;

use super::Credential;
use crate::state::{LISTENERS_EVENT, QUERIES_EVENT, REPLAY_EVENT, TOKENS_EXPIRING_EVENT};

/// `wss://host/v1/events` for `https://host`.
pub fn url(base: &str) -> Result<String, String> {
    if let Some(rest) = base.strip_prefix("https://") {
        Ok(format!("wss://{rest}/v1/events"))
    } else if let Some(rest) = base.strip_prefix("http://") {
        Ok(format!("ws://{rest}/v1/events"))
    } else {
        Err(format!("{base} is not an http or https address."))
    }
}

/// Keeps a stream open, reconnecting with a growing delay, until the task is aborted.
pub async fn run(
    app: AppHandle,
    url: String,
    tls: Arc<rustls::ClientConfig>,
    credential: Arc<Mutex<Credential>>,
) {
    let mut after: Option<i64> = None;
    let mut delay = Duration::from_secs(1);
    loop {
        let token = credential.lock().await.bearer().to_owned();
        match stream(&app, &url, tls.clone(), &token, &mut after).await {
            Ok(()) => delay = Duration::from_secs(1),
            Err(e) => tracing::debug!("server events: {e}"),
        }
        // Whatever was missed while away, the views refetch.
        let _ = app.emit(QUERIES_EVENT, Vec::<Value>::new());
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(30));
    }
}

async fn stream(
    app: &AppHandle,
    url: &str,
    tls: Arc<rustls::ClientConfig>,
    token: &str,
    after: &mut Option<i64>,
) -> Result<(), String> {
    let (mut socket, _) = tokio_tungstenite::connect_async_tls_with_config(
        url,
        None,
        false,
        Some(Connector::Rustls(tls)),
    )
    .await
    .map_err(|e| e.to_string())?;
    let hello = json!({ "token": token, "after": *after });
    socket
        .send(Message::Text(hello.to_string().into()))
        .await
        .map_err(|e| e.to_string())?;
    while let Some(message) = socket.next().await {
        let Message::Text(text) = message.map_err(|e| e.to_string())? else {
            continue;
        };
        let event: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if let Some(last) = event["last"].as_i64() {
            *after = Some(last);
        }
        // A locked window gets no data. It refetches after the unlock.
        if crate::lock::is_locked(app) && event["type"] != "error" {
            continue;
        }
        match event["type"].as_str() {
            Some("queries") => {
                let _ = app.emit(QUERIES_EVENT, &event["records"]);
            }
            Some("listeners-changed") => {
                let _ = app.emit(LISTENERS_EVENT, ());
            }
            Some("replay") => {
                let _ = app.emit(REPLAY_EVENT, &event["status"]);
            }
            Some("tokens-expiring") => {
                let _ = app.emit(TOKENS_EXPIRING_EVENT, &event["tokens"]);
            }
            Some("lagged") => {
                let _ = app.emit(QUERIES_EVENT, Vec::<Value>::new());
            }
            Some("error") => return Err(event["error"].as_str().unwrap_or("error").to_owned()),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn websocket_url_follows_the_scheme() {
        assert_eq!(
            super::url("https://qt.io:7420").unwrap(),
            "wss://qt.io:7420/v1/events"
        );
        assert_eq!(
            super::url("http://127.0.0.1:7420").unwrap(),
            "ws://127.0.0.1:7420/v1/events"
        );
    }
}
