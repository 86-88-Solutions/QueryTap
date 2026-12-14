//! Sign-in through the system browser (RFC 8252). The app listens on a loopback port, opens
//! the server's sign-in page, and waits for the browser to come back with a one-time code. It
//! trades the code and its PKCE verifier for a session.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::SessionTokens;

/// How long the person has to finish signing in.
const WAIT: Duration = Duration::from_secs(5 * 60);

fn random() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub async fn sign_in(http: &reqwest::Client, base: &str) -> Result<SessionTokens, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Could not listen for the sign-in: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let (verifier, state) = (random()?, random()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut start =
        reqwest::Url::parse(&format!("{base}/v1/sso/start")).map_err(|e| e.to_string())?;
    start
        .query_pairs_mut()
        .append_pair("redirect", &redirect)
        .append_pair("state", &state)
        .append_pair("challenge", &challenge);
    crate::updates::open_in_browser(start.as_str())?;

    let code = tokio::time::timeout(WAIT, wait_for_code(&listener, &state))
        .await
        .map_err(|_| "The sign-in timed out. Try again.".to_owned())??;
    let res = http
        .post(format!("{base}/v1/sso/token"))
        .json(&json!({ "code": code, "verifier": verifier }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = res.status();
    let body: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(body["error"]
            .as_str()
            .unwrap_or("The server refused the sign-in.")
            .to_owned());
    }
    serde_json::from_value(body).map_err(|e| e.to_string())
}

/// Answers browser requests on the loopback port until one carries our state.
async fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String, String> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 8192];
        let mut len = 0;
        while len < buf.len() {
            let n = stream.read(&mut buf[len..]).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            len += n;
            if buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let head = String::from_utf8_lossy(&buf[..len]);
        let target = head.split_whitespace().nth(1).unwrap_or("/");
        let url = reqwest::Url::parse(&format!("http://127.0.0.1{target}")).ok();
        let get = |key: &str| {
            url.as_ref().and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.into_owned())
            })
        };
        if url.as_ref().map(reqwest::Url::path) != Some("/callback")
            || get("state").as_deref() != Some(state)
        {
            let _ = respond(&mut stream, 404, "Not found.").await;
            continue;
        }
        if let Some(code) = get("code") {
            let _ = respond(&mut stream, 200, "You are signed in. Go back to QueryTap.").await;
            return Ok(code);
        }
        let reason = get("error_description")
            .or_else(|| get("error"))
            .unwrap_or_else(|| "The sign-in failed.".into());
        let _ = respond(&mut stream, 200, &format!("Sign-in failed: {reason}")).await;
        return Err(reason);
    }
}

async fn respond(
    stream: &mut tokio::net::TcpStream,
    status: u16,
    text: &str,
) -> std::io::Result<()> {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>QueryTap</title>\
         <p style=\"font:16px system-ui;margin:3em\">{}</p>",
        text.replace('&', "&amp;").replace('<', "&lt;")
    );
    let reply = format!(
        "HTTP/1.1 {status} OK\r\ncontent-type: text/html; charset=utf-8\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(reply.as_bytes()).await
}
