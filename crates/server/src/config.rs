//! `querytapd.toml`. Every top-level key can also be set through a `QUERYTAP_*` environment
//! variable, which wins over the file.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use querytap_proxy::{CaptureLevel, Engine};
use querytap_store::ListenerDef;
use serde::Deserialize;

pub const DEFAULT_API: &str = "127.0.0.1:7420";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Where the store, the local CA and the secrets live.
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default)]
    pub api: Api,
    /// Single sign-on for people. Machines keep using tokens.
    pub sso: Option<Sso>,
    /// A team key for Ask AI. People can still use their own key in the app.
    pub ask_ai: Option<AskAi>,
    #[serde(default)]
    pub metrics: Metrics,
    #[serde(default)]
    pub store: StoreConfig,
    /// Masking rules kept in this file. They replace the saved rules on start and can't be
    /// changed through the API.
    pub masking: Option<querytap_proxy::MaskConfig>,
    /// Listeners kept in this file. They start with the server and can't be edited through the API.
    #[serde(default, rename = "listener")]
    pub listeners: Vec<ConfigListener>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Api {
    #[serde(default = "default_api")]
    pub bind: SocketAddr,
    /// HTTPS for the API. Needed for any address other than loopback.
    pub tls: Option<Tls>,
    /// The read-only MCP server at `/v1/mcp`. On by default. It needs a token like the rest.
    #[serde(default = "yes")]
    pub mcp: bool,
    /// `[api.tokens]`: how long API tokens last.
    #[serde(default)]
    pub tokens: TokenPolicy,
}

/// `[api.tokens]`: expiry and rotation for API tokens.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenPolicy {
    /// Days a new token lasts when no expiry is given. 0 means tokens never expire by default.
    /// Capped at `max_days`.
    #[serde(default = "default_token_days")]
    pub default_days: u32,
    /// The longest expiry anyone may set, in days. Unset means no limit and allows tokens that
    /// never expire.
    pub max_days: Option<u32>,
    /// Hours the old secret keeps working after a rotation.
    #[serde(default = "default_rotate_grace")]
    pub rotate_grace_hours: u32,
}

fn default_token_days() -> u32 {
    90
}

fn default_rotate_grace() -> u32 {
    24
}

impl Default for TokenPolicy {
    fn default() -> Self {
        Self {
            default_days: default_token_days(),
            max_days: None,
            rotate_grace_hours: default_rotate_grace(),
        }
    }
}

/// `[store]`: the encrypted capture store.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreConfig {
    /// The file that holds the store key as 64 hex digits. `store.key` in the data folder if left
    /// out. `QUERYTAP_STORE_KEY` wins over it.
    pub key_file: Option<PathBuf>,
}

/// `[metrics]`: Prometheus metrics at `/metrics`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    /// Serve `/metrics` without a token. Off by default.
    #[serde(default)]
    pub public: bool,
}

fn yes() -> bool {
    true
}

impl Default for Api {
    fn default() -> Self {
        Self {
            bind: default_api(),
            tls: None,
            mcp: true,
            tokens: TokenPolicy::default(),
        }
    }
}

/// `[api.tls]`: a PEM certificate and key, or `self_signed = true` for a certificate signed by
/// the server's own CA.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tls {
    pub cert: Option<PathBuf>,
    pub key: Option<PathBuf>,
    #[serde(default)]
    pub self_signed: bool,
    /// Host names and addresses the self-signed certificate covers, such as
    /// `["querytap.internal", "10.0.0.5"]`. Loopback is always covered.
    #[serde(default)]
    pub names: Vec<String>,
    /// Ask clients for a certificate: `off` (default), `optional` or `required`. A certificate
    /// never replaces the token.
    #[serde(default)]
    pub client_auth: ClientAuth,
    /// PEM file of the CA that signs client certificates. Unset means the server's own CA,
    /// which `querytapd cert issue` signs with.
    pub client_ca: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientAuth {
    #[default]
    Off,
    Optional,
    Required,
}

/// `[ask_ai]`: the provider and key the server uses when someone asks with the team key.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskAi {
    /// `anthropic`, `openai` (any OpenAI-compatible host) or `local`.
    pub kind: querytap_askai::Kind,
    #[serde(default)]
    pub base_url: String,
    pub model: String,
    /// Also read from `QUERYTAP_ASK_AI_KEY`, which wins.
    #[serde(default)]
    pub api_key: String,
    /// Questions each person may ask per day (UTC).
    #[serde(default = "default_daily_limit")]
    pub daily_limit: u32,
}

fn default_daily_limit() -> u32 {
    50
}

/// `[sso]`: one sign-in provider. A preset fills in the issuer, scopes and groups claim, so
/// each needs only a few fields.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sso {
    pub preset: Preset,
    /// How browsers reach this server, such as `https://querytap.example.com:7420`. The
    /// provider sends people back to `<public_url>/v1/sso/callback`.
    pub public_url: String,
    pub client_id: String,
    /// Also read from `QUERYTAP_SSO_CLIENT_SECRET`, which wins.
    #[serde(default)]
    pub client_secret: String,
    /// What people get when no `[sso.roles]` entry matches them: a role, or `none` for no access.
    pub default_role: String,
    /// Entra ID tenant.
    pub tenant_id: Option<String>,
    /// Okta or Auth0 domain.
    pub domain: Option<String>,
    /// Keycloak realm URL, authentik provider URL, GitLab or GitHub Enterprise URL, or the
    /// issuer for the generic preset.
    pub url: Option<String>,
    /// Google Workspace domain. Only accounts from it get in.
    pub allowed_domain: Option<String>,
    /// GitHub organization. Only its members get in.
    pub org: Option<String>,
    /// The claim that lists groups, for Auth0 and the generic preset.
    pub groups_claim: Option<String>,
    /// The name on the desktop sign-in button, for the generic preset.
    pub label: Option<String>,
    /// Group, team (`org/team-slug`), email or `@domain` to role.
    #[serde(default)]
    pub roles: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    Entra,
    Google,
    Okta,
    Auth0,
    Keycloak,
    Authentik,
    Gitlab,
    Github,
    Generic,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigListener {
    pub name: String,
    #[serde(default)]
    pub engine: Engine,
    /// Local address, such as `0.0.0.0:6432`.
    pub bind: SocketAddr,
    /// The database, such as `db.internal:5432`.
    pub upstream: String,
    #[serde(default = "verify")]
    pub tls_mode: String,
    #[serde(default)]
    pub tls_ca_file: String,
    #[serde(default)]
    pub capture: CaptureLevel,
}

fn default_data_dir() -> PathBuf {
    PathBuf::from("data")
}

fn default_api() -> SocketAddr {
    DEFAULT_API.parse().expect("default API address")
}

fn verify() -> String {
    "verify".into()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            data_dir: default_data_dir(),
            api: Api::default(),
            sso: None,
            ask_ai: None,
            metrics: Metrics::default(),
            store: StoreConfig::default(),
            masking: None,
            listeners: Vec::new(),
        }
    }
}

impl Config {
    /// Reads the file if there is one, then applies the environment.
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let mut config = match path {
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
                Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?
            }
            None => Self::default(),
        };
        config.apply_env(|name| std::env::var(name).ok())?;
        Ok(config)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    fn apply_env(&mut self, var: impl Fn(&str) -> Option<String>) -> Result<(), String> {
        if let Some(dir) = var("QUERYTAP_DATA_DIR") {
            self.data_dir = dir.into();
        }
        if let Some(file) = var("QUERYTAP_STORE_KEY_FILE") {
            self.store.key_file = Some(file.into());
        }
        if let Some(bind) = var("QUERYTAP_API_BIND") {
            self.api.bind = bind
                .parse()
                .map_err(|_| format!("QUERYTAP_API_BIND: {bind} is not an address and port."))?;
        }
        if let Some(public) = var("QUERYTAP_METRICS_PUBLIC") {
            self.metrics.public = match public.as_str() {
                "on" | "true" => true,
                "off" | "false" => false,
                _ => {
                    return Err(format!(
                        "QUERYTAP_METRICS_PUBLIC: use on or off, not {public}."
                    ));
                }
            };
        }
        if let Some(mcp) = var("QUERYTAP_API_MCP") {
            self.api.mcp = match mcp.as_str() {
                "on" | "true" => true,
                "off" | "false" => false,
                _ => return Err(format!("QUERYTAP_API_MCP: use on or off, not {mcp}.")),
            };
        }
        if let (Some(ask), Some(key)) = (&mut self.ask_ai, var("QUERYTAP_ASK_AI_KEY")) {
            ask.api_key = key;
        }
        if let (Some(sso), Some(secret)) = (&mut self.sso, var("QUERYTAP_SSO_CLIENT_SECRET")) {
            sso.client_secret = secret;
        }
        if let Some(tls) = var("QUERYTAP_API_TLS") {
            self.api.tls = match tls.as_str() {
                "self-signed" => Some(Tls {
                    self_signed: true,
                    ..Tls::default()
                }),
                "off" => None,
                _ => {
                    return Err(format!(
                        "QUERYTAP_API_TLS: use self-signed or off, not {tls}."
                    ));
                }
            };
        }
        if let (Some(tls), Some(names)) = (&mut self.api.tls, var("QUERYTAP_API_TLS_NAMES")) {
            tls.names = names
                .split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .collect();
        }
        Ok(())
    }
}

impl ConfigListener {
    /// The listener as the store keeps it. `id` is 0 for a new one.
    pub fn def(&self, id: u64) -> Result<ListenerDef, String> {
        let (host, port) = self
            .upstream
            .rsplit_once(':')
            .and_then(|(h, p)| Some((h.trim_matches(['[', ']']), p.parse().ok()?)))
            .ok_or_else(|| format!("{}: upstream must be host:port.", self.name))?;
        Ok(ListenerDef {
            id,
            name: self.name.clone(),
            engine: self.engine,
            bind_host: self.bind.ip().to_string(),
            bind_port: self.bind.port(),
            upstream_host: host.into(),
            upstream_port: port,
            auto_start: true,
            tls_mode: self.tls_mode.clone(),
            tls_ca_file: self.tls_ca_file.clone(),
            tls_client_cert: String::new(),
            tls_client_key: String::new(),
            // SQL Server drivers encrypt unless told not to.
            client_tls: match self.engine {
                Engine::SqlServer => "allow",
                Engine::Postgres | Engine::MySql => "off",
            }
            .into(),
            client_tls_source: "local".into(),
            client_tls_cert: String::new(),
            client_tls_key: String::new(),
            capture: self.capture,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_file_with_listeners() {
        let config = Config::parse(
            r#"
            data_dir = "/var/lib/querytapd"
            [api]
            bind = "127.0.0.1:7500"
            [api.tls]
            cert = "/etc/querytapd/cert.pem"
            key = "/etc/querytapd/key.pem"
            [[listener]]
            name = "orders"
            engine = "mysql"
            bind = "0.0.0.0:3307"
            upstream = "[::1]:3306"
            "#,
        )
        .unwrap();
        assert_eq!(config.data_dir, PathBuf::from("/var/lib/querytapd"));
        assert_eq!(config.api.bind.port(), 7500);
        let tls = config.api.tls.as_ref().unwrap();
        assert_eq!(
            tls.cert.as_deref(),
            Some(Path::new("/etc/querytapd/cert.pem"))
        );
        assert!(!tls.self_signed);
        let def = config.listeners[0].def(0).unwrap();
        assert_eq!(
            (def.engine, def.bind_host.as_str(), def.bind_port),
            (Engine::MySql, "0.0.0.0", 3307)
        );
        assert_eq!(
            (def.upstream_host.as_str(), def.upstream_port),
            ("::1", 3306)
        );
        assert_eq!(def.tls_mode, "verify");
        assert_eq!(def.client_tls, "off");

        let config = Config::parse(
            r#"
            [[listener]]
            name = "shop"
            engine = "sqlserver"
            bind = "127.0.0.1:14330"
            upstream = "db:1433"
            "#,
        )
        .unwrap();
        let def = config.listeners[0].def(0).unwrap();
        assert_eq!(def.engine, Engine::SqlServer);
        assert_eq!(def.client_tls, "allow");
        assert!(Config::parse("bogus = 1").is_err());
    }

    #[test]
    fn masking_rules_parse_from_the_file() {
        let config = Config::parse(
            r#"
            [masking]
            mode = "rules"
            [[masking.rules]]
            name = "Emails"
            match = { kind = "preset", value = "email" }
            action = "hash"
            [[masking.rules]]
            match = { kind = "comment", value = "no-capture" }
            action = "drop"
            listeners = [2]
            "#,
        )
        .unwrap();
        let masking = config.masking.unwrap();
        assert_eq!(masking.rules.len(), 2);
        assert_eq!(masking.rules[0].action, querytap_proxy::MaskAction::Hash);
        assert_eq!(masking.rules[1].listeners, [2]);
        assert!(masking.rules[1].enabled);
        masking.validate().unwrap();
    }

    #[test]
    fn packaged_config_files_parse() {
        for text in [
            include_str!("../../../packaging/querytapd/querytapd.toml"),
            include_str!("../../../packaging/querytapd/docker.toml"),
        ] {
            let config = Config::parse(text).unwrap();
            assert_eq!(config.data_dir, PathBuf::from("/var/lib/querytap"));
        }
    }

    #[test]
    fn environment_wins_over_the_file() {
        let mut config = Config::default();
        config
            .apply_env(|name| match name {
                "QUERYTAP_DATA_DIR" => Some("/data".into()),
                "QUERYTAP_API_BIND" => Some("127.0.0.1:9000".into()),
                "QUERYTAP_API_TLS" => Some("self-signed".into()),
                "QUERYTAP_API_TLS_NAMES" => Some("qt.internal, 10.0.0.5".into()),
                _ => None,
            })
            .unwrap();
        assert_eq!(config.data_dir, PathBuf::from("/data"));
        assert_eq!(config.api.bind.port(), 9000);
        assert!(config.api.tls.as_ref().unwrap().self_signed);
        assert_eq!(
            config.api.tls.as_ref().unwrap().names,
            ["qt.internal", "10.0.0.5"]
        );
        assert!(config.apply_env(|_| Some("nope".into())).is_err());
    }

    #[test]
    fn store_key_file_comes_from_the_file_or_the_environment() {
        let mut config = Config::parse("[store]\nkey_file = \"/etc/querytap/store.key\"").unwrap();
        assert_eq!(
            config.store.key_file,
            Some(PathBuf::from("/etc/querytap/store.key"))
        );
        config
            .apply_env(|name| (name == "QUERYTAP_STORE_KEY_FILE").then(|| "/run/key".into()))
            .unwrap();
        assert_eq!(config.store.key_file, Some(PathBuf::from("/run/key")));
    }
}
