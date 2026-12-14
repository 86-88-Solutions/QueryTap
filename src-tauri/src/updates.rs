//! Check-only update notice. Asks GitHub for the latest release and reports it.
//! Nothing is downloaded or installed.

use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

use crate::state::AppState;

const HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/86-88-Solutions/QueryTap/releases/latest";
const RELEASES_URL: &str = "https://github.com/86-88-Solutions/QueryTap/releases/";
const SETTINGS_KEY: &str = "updates";
const MAX_RESPONSE: usize = 1 << 20;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdateSettings {
    pub check_on_launch: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check_on_launch: true,
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Available {
    pub version: String,
    pub url: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    pub current: String,
    /// Set only when a newer release exists.
    pub available: Option<Available>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// Parses `1.2.3` or `v1.2.3`. Pre-release and build suffixes make the version
/// ineligible, since the check only offers stable releases.
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// Returns the release to announce when `body` describes a stable release newer than `current`.
pub fn newer_release(body: &str, current: &str) -> Option<Available> {
    let release: Release = serde_json::from_str(body).ok()?;
    if release.draft || release.prerelease || !release.html_url.starts_with(RELEASES_URL) {
        return None;
    }
    let latest = parse_version(&release.tag_name)?;
    (latest > parse_version(current)?).then(|| Available {
        version: release.tag_name.trim_start_matches('v').to_string(),
        url: release.html_url,
    })
}

/// Splits an HTTP response into status and body.
fn parse_response(raw: &[u8]) -> Result<String, String> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("Malformed response")?;
    let status = head.lines().next().unwrap_or_default();
    if status.split_whitespace().nth(1) != Some("200") {
        return Err(format!("GitHub answered: {status}"));
    }
    Ok(body.to_string())
}

async fn fetch_latest() -> Result<String, String> {
    let mut roots = RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    roots.add_parsable_certificates(native.certs);
    #[allow(deprecated)]
    let provider = tokio_rustls::rustls::crypto::ring::default_provider();
    let config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();

    let io = async {
        let tcp = TcpStream::connect((HOST, 443)).await?;
        let name = ServerName::try_from(HOST).map_err(std::io::Error::other)?;
        let mut tls = TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await?;
        // HTTP/1.0 keeps the answer free of chunked encoding.
        let request = format!(
            "GET {API_PATH} HTTP/1.0\r\nHost: {HOST}\r\nUser-Agent: QueryTap/{}\r\n\
             Accept: application/vnd.github+json\r\nConnection: close\r\n\r\n",
            env!("CARGO_PKG_VERSION")
        );
        tls.write_all(request.as_bytes()).await?;
        let mut raw = Vec::new();
        (&mut tls)
            .take(MAX_RESPONSE as u64)
            .read_to_end(&mut raw)
            .await?;
        Ok::<_, std::io::Error>(raw)
    };
    let raw = tokio::time::timeout(TIMEOUT, io)
        .await
        .map_err(|_| "The check timed out".to_string())?
        .map_err(|e| e.to_string())?;
    parse_response(&raw)
}

#[tauri::command]
pub async fn update_settings(state: State<'_, AppState>) -> Result<UpdateSettings, String> {
    state
        .store()
        .setting(SETTINGS_KEY)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_update_settings(
    state: State<'_, AppState>,
    settings: UpdateSettings,
) -> Result<(), String> {
    state
        .store()
        .set_setting(SETTINGS_KEY, &settings)
        .map_err(|e| e.to_string())
}

/// Looks for a newer release. The launch check passes `manual: false` and does
/// nothing when the user turned it off.
#[tauri::command]
pub async fn check_for_updates(
    state: State<'_, AppState>,
    manual: bool,
) -> Result<Option<UpdateCheck>, String> {
    if !manual {
        let settings: UpdateSettings = state
            .store()
            .setting(SETTINGS_KEY)
            .map_err(|e| e.to_string())?;
        if !settings.check_on_launch {
            return Ok(None);
        }
    }
    let current = env!("CARGO_PKG_VERSION");
    let body = fetch_latest().await?;
    Ok(Some(UpdateCheck {
        current: current.to_string(),
        available: newer_release(&body, current),
    }))
}

/// Opens a QueryTap release page in the default browser.
#[tauri::command]
pub async fn open_release(url: String) -> Result<(), String> {
    let safe = url.starts_with(RELEASES_URL)
        && url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-._~".contains(&b) || b == b':');
    if !safe {
        return Err("Not a QueryTap release link".into());
    }
    open_in_browser(&url)
}

/// Opens a URL in the default browser. Callers check the URL first.
pub fn open_in_browser(url: &str) -> Result<(), String> {
    let mut command = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else if cfg!(target_os = "windows") {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    command.spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, draft: bool, prerelease: bool) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":{prerelease},
            "html_url":"https://github.com/86-88-Solutions/QueryTap/releases/tag/{tag}"}}"#
        )
    }

    #[test]
    fn parses_stable_versions_only() {
        assert_eq!(parse_version("v0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_version("1.10.3"), Some((1, 10, 3)));
        assert_eq!(parse_version("0.2.0-rc.1"), None);
        assert_eq!(parse_version("0.2"), None);
        assert_eq!(parse_version("nightly"), None);
    }

    #[test]
    fn announces_a_newer_release() {
        let found = newer_release(&release("v0.2.0", false, false), "0.1.0").unwrap();
        assert_eq!(found.version, "0.2.0");
        assert!(found.url.ends_with("/releases/tag/v0.2.0"));
        assert!(newer_release(&release("v0.10.0", false, false), "0.9.9").is_some());
    }

    #[test]
    fn ignores_same_older_draft_and_prerelease() {
        assert!(newer_release(&release("v0.1.0", false, false), "0.1.0").is_none());
        assert!(newer_release(&release("v0.1.0", false, false), "0.2.0").is_none());
        assert!(newer_release(&release("v0.3.0", true, false), "0.1.0").is_none());
        assert!(newer_release(&release("v0.3.0", false, true), "0.1.0").is_none());
        assert!(newer_release(&release("v0.3.0-rc.1", false, false), "0.1.0").is_none());
    }

    #[test]
    fn ignores_foreign_links_and_junk() {
        let foreign = r#"{"tag_name":"v9.0.0","html_url":"https://evil.example/x"}"#;
        assert!(newer_release(foreign, "0.1.0").is_none());
        assert!(newer_release("not json", "0.1.0").is_none());
        assert!(newer_release(r#"{"message":"rate limited"}"#, "0.1.0").is_none());
    }

    #[test]
    fn reads_http_responses() {
        assert_eq!(
            parse_response(b"HTTP/1.0 200 OK\r\nA: b\r\n\r\n{}").unwrap(),
            "{}"
        );
        assert!(parse_response(b"HTTP/1.0 403 Forbidden\r\n\r\n{}").is_err());
        assert!(parse_response(b"garbage").is_err());
    }

    #[test]
    fn launch_check_defaults_on() {
        let settings: UpdateSettings = serde_json::from_str("{}").unwrap();
        assert!(settings.check_on_launch);
    }
}
