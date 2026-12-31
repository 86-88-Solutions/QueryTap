//! Remote mode: the app shows a QueryTap server instead of its own captures. One server at a
//! time, from saved profiles. Calls go through Rust, so TLS pinning and credentials stay out
//! of the web view. Tokens and sign-in sessions live in the OS keychain.

mod events;
mod sso;
pub mod tls;

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;

use crate::state::AppState;

const SETTINGS_KEY: &str = "servers";
/// The API major version this app speaks.
const API_VERSION: u64 = 1;
/// The database engines this app shows, for the server.
const ENGINES: &str = "postgres,mysql,sqlserver";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Tells the window that the mode, the server or the caller changed.
pub const SERVER_EVENT: &str = "server-changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthKind {
    Token,
    Sso,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: u64,
    pub name: String,
    /// Such as `https://querytap.example.com:7420`.
    pub url: String,
    pub auth: AuthKind,
    /// The pinned server CA, base64 DER, when the server's certificate isn't publicly trusted.
    #[serde(default)]
    pub ca: Option<String>,
    #[serde(default)]
    pub ca_fingerprint: Option<String>,
    /// The client certificate shown to the server. Its key and chain live in the keychain.
    #[serde(default)]
    pub client_cert: Option<ClientCertInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCertInfo {
    pub name: String,
    pub serial: String,
    pub expires_at_ms: i64,
}

/// A PKCS#12 file the person picked, with its password.
#[derive(Debug, Clone, Deserialize)]
pub struct CertificateFile {
    pub path: String,
    pub password: String,
}

/// Reads a PKCS#12 file into the PEM text kept in the keychain.
fn import_certificate(file: &CertificateFile) -> Result<(String, ClientCertInfo), String> {
    let path = file.path.trim();
    let data = std::fs::read(path).map_err(|e| format!("Could not read {path}: {e}"))?;
    let identity = querytap_ca::read_pkcs12(&data, &file.password).map_err(|e| e.to_string())?;
    let id = querytap_ca::client_id(&identity.chain[0]).map_err(|e| e.to_string())?;
    let pem = identity.to_pem();
    tls::ClientIdentity::from_pem(&pem)?;
    Ok((
        pem,
        ClientCertInfo {
            name: id.name,
            serial: id.serial,
            expires_at_ms: id.expires * 1000,
        },
    ))
}

/// The client certificate saved for a server, if it has one.
fn identity(core: &AppState, profile: &Profile) -> Result<Option<tls::ClientIdentity>, String> {
    if profile.client_cert.is_none() {
        return Ok(None);
    }
    let pem = core
        .secrets
        .get(&cert_account(profile.id))?
        .filter(|p| !p.is_empty())
        .ok_or(
            "The client certificate for this server is missing from the keychain. Add it again.",
        )?;
    tls::ClientIdentity::from_pem(&pem).map(Some)
}

/// A client for a saved server: its pinned CA and its client certificate.
fn profile_client(core: &AppState, profile: &Profile) -> Result<reqwest::Client, String> {
    client(profile.ca.as_deref(), identity(core, profile)?.as_ref())
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    profiles: Vec<Profile>,
    /// The server to reconnect to at start.
    active: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caller {
    pub name: String,
    pub role: String,
}

/// A sign-in session, as the server issued it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTokens {
    pub token: String,
    pub refresh_token: String,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone)]
enum Credential {
    Token(String),
    Session(SessionTokens),
}

pub struct Connection {
    profile: Profile,
    http: reqwest::Client,
    credential: Arc<Mutex<Credential>>,
    caller: Caller,
    version: String,
    /// The database engines the server accepts.
    engines: Vec<String>,
    events: tauri::async_runtime::JoinHandle<()>,
}

/// The app's remote mode. `None` means Local mode.
#[derive(Default)]
pub struct Remote(Mutex<Option<Connection>>);

fn token_account(id: u64) -> String {
    format!("QueryTap server {id} token")
}

fn session_account(id: u64) -> String {
    format!("QueryTap server {id} session")
}

fn cert_account(id: u64) -> String {
    format!("QueryTap server {id} client certificate")
}

fn saved(core: &AppState) -> Result<Saved, String> {
    core.store()
        .setting(SETTINGS_KEY)
        .map_err(|e| e.to_string())
}

fn save(core: &AppState, saved: &Saved) -> Result<(), String> {
    core.store()
        .set_setting(SETTINGS_KEY, saved)
        .map_err(|e| e.to_string())
}

fn profile(core: &AppState, id: u64) -> Result<Profile, String> {
    saved(core)?
        .profiles
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "That server is no longer saved.".into())
}

/// `https://host:port` with no trailing slash. Plain http only for this computer.
pub fn normalize(url: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(url.trim().trim_end_matches('/'))
        .map_err(|e| format!("{url} is not a server address: {e}"))?;
    let host = url.host_str().unwrap_or_default();
    let loopback = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    match url.scheme() {
        "https" => Ok(url),
        "http" if loopback => Ok(url),
        "http" => Err("Use https:// for a server on another computer.".into()),
        other => Err(format!("{other}:// is not supported. Use https://.")),
    }
}

fn base(url: &reqwest::Url) -> String {
    url.as_str().trim_end_matches('/').to_owned()
}

fn client(
    ca: Option<&str>,
    identity: Option<&tls::ClientIdentity>,
) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .tls_backend_preconfigured((*tls::client_config(ca, identity)?).clone())
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("QueryTap/", env!("CARGO_PKG_VERSION")))
        .default_headers(HeaderMap::from_iter([(
            HeaderName::from_static("querytap-engines"),
            HeaderValue::from_static(ENGINES),
        )]))
        .build()
        .map_err(|e| e.to_string())
}

/// What the person sees when adding a server.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub url: String,
    pub version: String,
    pub api_version: u64,
    pub sso: Option<String>,
    /// Set when the certificate isn't publicly trusted: the CA to confirm and pin.
    pub ca: Option<tls::PresentedCa>,
}

async fn get_json(http: &reqwest::Client, url: &str) -> Result<Value, reqwest::Error> {
    http.get(url).send().await?.error_for_status()?.json().await
}

/// Reads a server's version, sign-in option and certificate, before anything is saved.
/// `certificate` is the client certificate to show, for a server that requires one.
#[tauri::command]
pub async fn probe_server(
    url: String,
    certificate: Option<CertificateFile>,
) -> Result<Probe, String> {
    let url = normalize(&url)?;
    let base = base(&url);
    let identity = match &certificate {
        Some(file) => Some(tls::ClientIdentity::from_pem(&import_certificate(file)?.0)?),
        None => None,
    };
    let identity = identity.as_ref();
    let mut ca = None;
    let info = match get_json(&client(None, identity)?, &format!("{base}/v1/info")).await {
        Ok(info) => info,
        Err(e) if url.scheme() == "https" && e.is_connect() => {
            let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
            let presented = tls::presented_ca(host, url.port_or_known_default().unwrap_or(443))
                .await
                .map_err(|_| unreachable_message(&base, &e))?;
            let http = client(Some(&presented.der), identity)?;
            let info = get_json(&http, &format!("{base}/v1/info"))
                .await
                .map_err(|e| unreachable_message(&base, &e))
                .map_err(|e| needs_certificate(e, identity.is_none()))?;
            ca = Some(presented);
            info
        }
        Err(e) => {
            return Err(needs_certificate(
                unreachable_message(&base, &e),
                identity.is_none(),
            ));
        }
    };
    let api_version = info["apiVersion"].as_u64().unwrap_or_default();
    if api_version != API_VERSION {
        return Err(format!(
            "This server speaks API version {api_version}. This app needs version {API_VERSION}."
        ));
    }
    let http = client(ca.as_ref().map(|c| c.der.as_str()), identity)?;
    let sso = get_json(&http, &format!("{base}/v1/sso"))
        .await
        .ok()
        .filter(|s| s["enabled"] == true)
        .and_then(|s| s["label"].as_str().map(str::to_owned));
    Ok(Probe {
        url: base,
        version: info["version"].as_str().unwrap_or_default().to_owned(),
        api_version,
        sso,
        ca,
    })
}

/// Adds a hint when a server likely wants a client certificate the app did not show.
fn needs_certificate(message: String, none_given: bool) -> String {
    let squashed = message.to_lowercase().replace(' ', "");
    if none_given && squashed.contains("certificaterequired") {
        format!("{message}. This server may need a client certificate. Add one below.")
    } else {
        message
    }
}

fn unreachable_message(base: &str, e: &reqwest::Error) -> String {
    let mut text = format!("Could not reach {base}");
    let mut source: Option<&dyn std::error::Error> = Some(e);
    while let Some(err) = source {
        text = format!("{text}: {err}");
        source = err.source();
    }
    text
}

/// The saved servers and the one this app shows now, if any.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Servers {
    profiles: Vec<Profile>,
    active: Option<u64>,
    connected: Option<Connected>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connected {
    id: u64,
    name: String,
    url: String,
    version: String,
    /// The database engines the server accepts.
    engines: Vec<String>,
    caller: Caller,
}

impl Connection {
    fn view(&self) -> Connected {
        Connected {
            id: self.profile.id,
            name: self.profile.name.clone(),
            url: self.profile.url.clone(),
            version: self.version.clone(),
            engines: self.engines.clone(),
            caller: self.caller.clone(),
        }
    }
}

#[tauri::command]
pub async fn servers(
    core: State<'_, AppState>,
    remote: State<'_, Remote>,
) -> Result<Servers, String> {
    let saved = saved(&core)?;
    let connected = remote.0.lock().await.as_ref().map(Connection::view);
    Ok(Servers {
        profiles: saved.profiles,
        active: saved.active,
        connected,
    })
}

/// Adds or updates a server. A token, when given, goes to the OS keychain, and so does a
/// client certificate. A profile saved without `clientCert` drops its certificate.
#[tauri::command]
pub async fn save_server(
    core: State<'_, AppState>,
    mut profile: Profile,
    token: Option<String>,
    certificate: Option<CertificateFile>,
) -> Result<Profile, String> {
    profile.url = base(&normalize(&profile.url)?);
    if profile.name.trim().is_empty() {
        return Err("Give the server a name.".into());
    }
    let mut saved = saved(&core)?;
    if profile.id == 0 {
        profile.id = saved.profiles.iter().map(|p| p.id).max().unwrap_or(0) + 1;
    }
    if let Some(token) = token.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
        if !token.starts_with("qtp_") {
            return Err("That is not a QueryTap API token. Tokens start with qtp_.".into());
        }
        core.secrets.set(&token_account(profile.id), &token)?;
    }
    match &certificate {
        Some(file) => {
            let (pem, info) = import_certificate(file)?;
            core.secrets.set(&cert_account(profile.id), &pem)?;
            profile.client_cert = Some(info);
        }
        None if profile.client_cert.is_none() => {
            let _ = core.secrets.set(&cert_account(profile.id), "");
        }
        None => {}
    }
    match saved.profiles.iter_mut().find(|p| p.id == profile.id) {
        Some(existing) => *existing = profile.clone(),
        None => saved.profiles.push(profile.clone()),
    }
    save(&core, &saved)?;
    Ok(profile)
}

#[tauri::command]
pub async fn delete_server(
    app: AppHandle,
    core: State<'_, AppState>,
    remote: State<'_, Remote>,
    id: u64,
) -> Result<(), String> {
    disconnect_if(&app, &remote, Some(id)).await;
    let mut saved = saved(&core)?;
    saved.profiles.retain(|p| p.id != id);
    if saved.active == Some(id) {
        saved.active = None;
    }
    save(&core, &saved)?;
    // The keychain has no delete through this trait, so the secrets are blanked.
    let _ = core.secrets.set(&token_account(id), "");
    let _ = core.secrets.set(&session_account(id), "");
    let _ = core.secrets.set(&cert_account(id), "");
    Ok(())
}

/// Ends the connection if it is to `id`, or any connection when `id` is `None`.
async fn disconnect_if(app: &AppHandle, remote: &Remote, id: Option<u64>) {
    let mut current = remote.0.lock().await;
    if current
        .as_ref()
        .is_some_and(|c| id.is_none_or(|id| c.profile.id == id))
    {
        if let Some(conn) = current.take() {
            conn.events.abort();
        }
        let _ = app.emit(SERVER_EVENT, ());
    }
}

fn credential(core: &AppState, profile: &Profile) -> Result<Credential, String> {
    match profile.auth {
        AuthKind::Token => core
            .secrets
            .get(&token_account(profile.id))?
            .filter(|t| !t.is_empty())
            .map(Credential::Token)
            .ok_or_else(|| "Paste a token for this server first.".into()),
        AuthKind::Sso => core
            .secrets
            .get(&session_account(profile.id))?
            .and_then(|s| serde_json::from_str(&s).ok())
            .map(Credential::Session)
            .ok_or_else(|| "Sign in to this server first.".into()),
    }
}

impl Credential {
    fn bearer(&self) -> &str {
        match self {
            Self::Token(token) => token,
            Self::Session(session) => &session.token,
        }
    }
}

/// Swaps a session's refresh token for a new session and keeps it in the keychain.
async fn refresh(
    core: &AppState,
    http: &reqwest::Client,
    profile: &Profile,
    credential: &Mutex<Credential>,
) -> Result<(), String> {
    let mut current = credential.lock().await;
    let Credential::Session(session) = &*current else {
        return Err("The server refused the token. Check that it is still valid.".into());
    };
    let res = http
        .post(format!("{}/v1/sso/refresh", profile.url))
        .json(&json!({ "refreshToken": session.refresh_token }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        let _ = core.secrets.set(&session_account(profile.id), "");
        return Err("Your sign-in ended. Sign in to the server again.".into());
    }
    let fresh: SessionTokens = res.json().await.map_err(|e| e.to_string())?;
    core.secrets.set(
        &session_account(profile.id),
        &serde_json::to_string(&fresh).map_err(|e| e.to_string())?,
    )?;
    *current = Credential::Session(fresh);
    Ok(())
}

/// Connects to a saved server and switches the app to Remote mode.
#[tauri::command]
pub async fn connect_server(
    app: AppHandle,
    core: State<'_, AppState>,
    remote: State<'_, Remote>,
    id: u64,
) -> Result<Connected, String> {
    let profile = profile(&core, id)?;
    let identity = identity(&core, &profile)?;
    let http = client(profile.ca.as_deref(), identity.as_ref())?;
    let credential = Arc::new(Mutex::new(credential(&core, &profile)?));
    let mut info = Value::Null;
    for attempt in 0..2 {
        let bearer = credential.lock().await.bearer().to_owned();
        info = get_json_auth(&http, &format!("{}/v1/info", profile.url), &bearer)
            .await
            .map_err(|e| unreachable_message(&profile.url, &e))?;
        if info.get("caller").is_some() || attempt == 1 {
            break;
        }
        refresh(&core, &http, &profile, &credential).await?;
    }
    let caller: Caller = serde_json::from_value(info["caller"].clone())
        .map_err(|_| "The server refused the token. Check that it is still valid.")?;
    if info["apiVersion"].as_u64() != Some(API_VERSION) {
        return Err("This server speaks another API version. Update the app or the server.".into());
    }
    let ws = events::url(&profile.url)?;
    let events = tauri::async_runtime::spawn(events::run(
        app.clone(),
        ws,
        tls::client_config(profile.ca.as_deref(), identity.as_ref())?,
        credential.clone(),
    ));
    let conn = Connection {
        profile,
        http,
        credential,
        caller,
        version: info["version"].as_str().unwrap_or_default().to_owned(),
        engines: serde_json::from_value(info["engines"].take()).unwrap_or_default(),
        events,
    };
    let view = conn.view();
    crate::audit::record(
        &core,
        "remote.connect",
        format!(
            "{} as {} ({})",
            conn.profile.url, conn.caller.name, conn.caller.role
        ),
    );
    if let Some(old) = remote.0.lock().await.replace(conn) {
        old.events.abort();
    }
    let mut saved = saved(&core)?;
    saved.active = Some(id);
    save(&core, &saved)?;
    let _ = app.emit(SERVER_EVENT, ());
    Ok(view)
}

async fn get_json_auth(
    http: &reqwest::Client,
    url: &str,
    bearer: &str,
) -> Result<Value, reqwest::Error> {
    http.get(url)
        .bearer_auth(bearer)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
}

/// Back to Local mode. The saved servers stay.
#[tauri::command]
pub async fn disconnect_server(
    app: AppHandle,
    core: State<'_, AppState>,
    remote: State<'_, Remote>,
) -> Result<(), String> {
    if let Some(url) = remote.connected_url().await {
        crate::audit::record(&core, "remote.disconnect", url);
    }
    disconnect_if(&app, &remote, None).await;
    let mut saved = saved(&core)?;
    saved.active = None;
    save(&core, &saved)
}

/// Signs in through the system browser, keeps the session, and connects.
#[tauri::command]
pub async fn sign_in_server(
    app: AppHandle,
    core: State<'_, AppState>,
    remote: State<'_, Remote>,
    id: u64,
) -> Result<Connected, String> {
    let profile = profile(&core, id)?;
    let http = profile_client(&core, &profile)?;
    let session = sso::sign_in(&http, &profile.url).await?;
    crate::audit::record(&core, "remote.sign_in", &profile.url);
    core.secrets.set(
        &session_account(id),
        &serde_json::to_string(&session).map_err(|e| e.to_string())?,
    )?;
    connect_server(app, core, remote, id).await
}

/// Ends the sign-in session on the server and goes back to Local mode.
#[tauri::command]
pub async fn sign_out_server(
    app: AppHandle,
    core: State<'_, AppState>,
    remote: State<'_, Remote>,
) -> Result<(), String> {
    let id = {
        let current = remote.0.lock().await;
        let Some(conn) = current.as_ref() else {
            return Ok(());
        };
        let bearer = conn.credential.lock().await.bearer().to_owned();
        let _ = conn
            .http
            .post(format!("{}/v1/sign_out", conn.profile.url))
            .bearer_auth(bearer)
            .json(&json!({}))
            .send()
            .await;
        conn.profile.id
    };
    let _ = core.secrets.set(&session_account(id), "");
    if let Some(url) = remote.connected_url().await {
        crate::audit::record(&core, "remote.sign_out", url);
    }
    disconnect_server(app, core, remote).await
}

/// Runs a command on the connected server, with the same arguments as the local command.
#[tauri::command]
pub async fn remote(
    app: AppHandle,
    core: State<'_, AppState>,
    remote: State<'_, Remote>,
    command: String,
    args: Option<Value>,
) -> Result<Value, String> {
    call(
        &app,
        &core,
        &remote,
        &command,
        args.unwrap_or_else(|| json!({})),
    )
    .await
}

impl Remote {
    pub async fn is_connected(&self) -> bool {
        self.0.lock().await.is_some()
    }

    /// The address of the connected server.
    pub async fn connected_url(&self) -> Option<String> {
        self.0.lock().await.as_ref().map(|c| c.profile.url.clone())
    }
}

/// Runs `command` on the connected server.
pub async fn call(
    app: &AppHandle,
    core: &AppState,
    remote: &Remote,
    command: &str,
    args: Value,
) -> Result<Value, String> {
    let (http, profile, credential) = {
        let current = remote.0.lock().await;
        let conn = current
            .as_ref()
            .ok_or("Not connected to a server. Pick one in Settings > Server.")?;
        (
            conn.http.clone(),
            conn.profile.clone(),
            conn.credential.clone(),
        )
    };
    for attempt in 0..2 {
        let bearer = credential.lock().await.bearer().to_owned();
        let res = http
            .post(format!("{}/v1/{command}", profile.url))
            .bearer_auth(bearer)
            .json(&args)
            .send()
            .await
            .map_err(|e| unreachable_message(&profile.url, &e))?;
        let status = res.status();
        if status == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
            if let Err(e) = refresh(core, &http, &profile, &credential).await {
                disconnect_if(app, remote, Some(profile.id)).await;
                return Err(e);
            }
            continue;
        }
        let body: Value = res.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(body);
        }
        return Err(body["error"]
            .as_str()
            .map_or_else(|| format!("The server answered {status}."), str::to_owned));
    }
    Err("The server refused the sign-in.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_may_use_plain_http() {
        assert_eq!(
            base(&normalize("https://qt.example.com:7420/").unwrap()),
            "https://qt.example.com:7420"
        );
        assert!(normalize("http://127.0.0.1:7420").is_ok());
        assert!(normalize("http://localhost:7420").is_ok());
        assert!(
            normalize("http://10.0.0.5:7420")
                .unwrap_err()
                .contains("https")
        );
        assert!(normalize("ftp://qt").is_err());
        assert!(normalize("not a url").is_err());
    }

    /// A querytapd with a self-signed API certificate: the probe finds its CA, and a client
    /// that pins it reaches the API.
    #[tokio::test]
    async fn probes_and_pins_a_self_signed_server() {
        let dir = std::env::temp_dir().join(format!("querytap-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut config = querytap_server::Config::parse(&format!(
            "data_dir = {:?}\n[api]\nbind = \"127.0.0.1:0\"\n[api.tls]\nself_signed = true",
            dir.display().to_string()
        ))
        .unwrap();
        config.api.tls.as_mut().unwrap().names = vec!["127.0.0.1".into()];
        let server = querytap_server::Server::start(config).await.unwrap();
        let url = format!("https://127.0.0.1:{}", server.addr.port());

        let probe = probe_server(url.clone(), None).await.unwrap();
        let ca = probe.ca.expect("a CA to confirm");
        let pem = std::fs::read_to_string(dir.join("local-ca.pem")).unwrap();
        let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        let der = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(body)
                .unwrap()
        };
        assert_eq!(ca.fingerprint, tls::fingerprint(&der));
        assert_eq!(probe.api_version, API_VERSION);
        assert_eq!(probe.sso, None);

        let token = std::fs::read_to_string(dir.join("initial-admin-token")).unwrap();
        let info = get_json_auth(
            &client(Some(&ca.der), None).unwrap(),
            &format!("{url}/v1/info"),
            token.trim(),
        )
        .await
        .unwrap();
        assert_eq!(info["caller"]["role"], "admin");
        assert!(
            get_json(&client(None, None).unwrap(), &format!("{url}/v1/info"))
                .await
                .is_err()
        );
        server.shutdown().await;
    }

    /// A querytapd that requires a client certificate: the probe still finds its CA, says a
    /// certificate may be needed, and gets through with one from `querytapd cert issue`.
    #[tokio::test]
    async fn probes_a_server_that_requires_a_client_certificate() {
        let dir = std::env::temp_dir().join(format!("querytap-mtls-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let toml = format!(
            "data_dir = {:?}\n[api]\nbind = \"127.0.0.1:0\"\n[api.tls]\nself_signed = true\n\
             client_auth = \"required\"",
            dir.display().to_string()
        );
        let config = querytap_server::Config::parse(&toml).unwrap();
        let server = querytap_server::Server::start(config).await.unwrap();
        let url = format!("https://127.0.0.1:{}", server.addr.port());

        let error = probe_server(url.clone(), None).await.unwrap_err();
        assert!(error.contains("client certificate"), "{error}");

        let config = querytap_server::Config::parse(&toml).unwrap();
        let store = querytap_server::store_key::open(&config).unwrap();
        let file = dir.join("laptop.p12");
        querytap_server::certs::issue(
            &dir,
            &store,
            "laptop",
            30,
            Some(file.clone()),
            Some("twelve chars or more".into()),
            1,
        )
        .unwrap();
        let certificate = CertificateFile {
            path: file.display().to_string(),
            password: "twelve chars or more".into(),
        };
        let probe = probe_server(url.clone(), Some(certificate.clone()))
            .await
            .unwrap();
        let ca = probe.ca.expect("a CA to confirm");
        let (pem, info) = import_certificate(&certificate).unwrap();
        assert_eq!(info.name, "laptop");
        let identity = tls::ClientIdentity::from_pem(&pem).unwrap();
        let token = std::fs::read_to_string(dir.join("initial-admin-token")).unwrap();
        let info = get_json_auth(
            &client(Some(&ca.der), Some(&identity)).unwrap(),
            &format!("{url}/v1/info"),
            token.trim(),
        )
        .await
        .unwrap();
        assert_eq!(info["caller"]["role"], "admin");
        let wrong = CertificateFile {
            password: "wrong".into(),
            ..certificate
        };
        assert!(import_certificate(&wrong).unwrap_err().contains("password"));
        server.shutdown().await;
    }
}
