//! Single sign-on for the desktop app.
//!
//! The app follows RFC 8252: it listens on a loopback port, makes a PKCE pair and opens the
//! system browser at `/v1/sso/start`. querytapd runs the sign-in with the provider as a
//! confidential client, picks a role, and sends the browser back to the app with a one-time
//! code. The app trades the code and its PKCE verifier for a session at `/v1/sso/token`.
//! Sessions last 12 hours and refresh for up to 30 days from the sign-in.

mod github;
mod oidc;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openidconnect::url::Url;
use querytap_store::{Session, Store, User};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::auth::{self, Role};
use crate::config::{self, Preset};

pub const SESSION_PREFIX: &str = "qts_";
const REFRESH_PREFIX: &str = "qtr_";
const CODE_PREFIX: &str = "qtc_";
pub const SESSION_MS: u64 = 12 * 60 * 60 * 1000;
pub const REFRESH_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// How long a person has to finish signing in with the provider.
const PENDING: Duration = Duration::from_secs(10 * 60);
/// How long the app has to trade its one-time code.
const GRANT: Duration = Duration::from_secs(60);
/// Most sign-ins in progress at once.
const MAX_PENDING: usize = 1000;

/// Who the provider says signed in.
#[derive(Debug, Clone, Default)]
pub struct Identity {
    /// Unique across providers: the issuer and the provider's subject.
    pub subject: String,
    pub email: String,
    /// Whether the provider vouches for the email. Only then do email and domain rules apply.
    pub email_verified: bool,
    pub name: String,
    pub groups: Vec<String>,
}

enum Provider {
    Oidc(Box<oidc::Oidc>),
    GitHub(github::GitHub),
}

pub struct Sso {
    provider: Provider,
    label: String,
    redirect: String,
    default_role: Option<Role>,
    roles: Vec<(String, Role)>,
    pending: Mutex<HashMap<String, Pending>>,
    grants: Mutex<HashMap<String, Grant>>,
}

/// A sign-in waiting for the provider.
struct Pending {
    at: Instant,
    /// The app's loopback address and state, to send the browser back to.
    app_redirect: Url,
    app_state: String,
    /// The app's PKCE challenge, checked when it trades the code.
    challenge: String,
    /// Our own PKCE verifier and nonce with the provider.
    verifier: String,
    nonce: String,
}

struct Grant {
    at: Instant,
    user: User,
    challenge: String,
}

/// What the app gets when it trades a code or refreshes.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issued {
    pub token: String,
    pub refresh_token: String,
    pub expires_at_ms: u64,
    pub refresh_expires_at_ms: u64,
    pub user: SignedIn,
}

#[derive(Debug, Serialize)]
pub struct SignedIn {
    pub email: String,
    pub name: String,
    pub role: String,
}

/// Where to send the browser after the provider is done.
pub struct Finished {
    pub redirect: Url,
    /// Set when someone signed in, for the audit log.
    pub user: Option<User>,
    /// Set when someone was turned away, for the audit log.
    pub denied: Option<(String, String)>,
}

impl Sso {
    pub fn new(config: &config::Sso) -> Result<Self, String> {
        if config.client_id.trim().is_empty() {
            return Err("[sso] needs client_id.".into());
        }
        if config.client_secret.trim().is_empty() {
            return Err("[sso] needs client_secret, or set QUERYTAP_SSO_CLIENT_SECRET.".into());
        }
        let public = Url::parse(config.public_url.trim_end_matches('/'))
            .map_err(|e| format!("[sso] public_url: {e}"))?;
        if public.scheme() != "https" && !is_loopback(&public) {
            return Err("[sso] public_url must use https.".into());
        }
        let redirect = format!("{}/v1/sso/callback", public.as_str().trim_end_matches('/'));
        let default_role = match config.default_role.as_str() {
            "none" => None,
            role => Some(
                Role::parse(role).map_err(|e| format!("[sso] default_role: {e} Or use none."))?,
            ),
        };
        let roles = config
            .roles
            .iter()
            .map(|(key, role)| Ok((key.clone(), Role::parse(role)?)))
            .collect::<Result<Vec<_>, String>>()
            .map_err(|e| format!("[sso.roles] {e}"))?;
        let (provider, label) = match config.preset {
            Preset::Github => (
                Provider::GitHub(github::GitHub::new(config, &redirect)?),
                "GitHub".to_owned(),
            ),
            _ => {
                let oidc = Box::new(oidc::Oidc::new(config, &redirect)?);
                let label = oidc.label.clone();
                (Provider::Oidc(oidc), label)
            }
        };
        Ok(Self {
            provider,
            label,
            redirect,
            default_role,
            roles,
            pending: Mutex::default(),
            grants: Mutex::default(),
        })
    }

    /// What the app shows on its sign-in button.
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn redirect_uri(&self) -> &str {
        &self.redirect
    }

    /// Starts a sign-in and returns the provider URL to send the browser to.
    pub async fn start(
        &self,
        app_redirect: &str,
        app_state: &str,
        challenge: &str,
    ) -> Result<Url, String> {
        let app_redirect = Url::parse(app_redirect).map_err(|e| format!("redirect: {e}"))?;
        if app_redirect.scheme() != "http" || !is_loopback(&app_redirect) {
            return Err("redirect must be an http address on this computer's loopback.".into());
        }
        if challenge.len() != 43 || URL_SAFE_NO_PAD.decode(challenge).is_err() {
            return Err("challenge must be a PKCE S256 challenge.".into());
        }
        let (state, verifier, nonce) = (secret()?, secret()?, secret()?);
        let url = match &self.provider {
            Provider::Oidc(oidc) => oidc.authorize_url(&state, &verifier, &nonce).await?,
            Provider::GitHub(github) => github.authorize_url(&state, &verifier),
        };
        let mut pending = self.pending.lock().expect("pending lock");
        pending.retain(|_, p| p.at.elapsed() < PENDING);
        if pending.len() >= MAX_PENDING {
            return Err("Too many sign-ins are in progress. Try again in a few minutes.".into());
        }
        pending.insert(
            state,
            Pending {
                at: Instant::now(),
                app_redirect,
                app_state: app_state.to_owned(),
                challenge: challenge.to_owned(),
                verifier,
                nonce,
            },
        );
        Ok(url)
    }

    /// Finishes a sign-in when the provider sends the browser back. Errors mean the sign-in
    /// can't be traced back to the app, so the browser gets a plain message.
    pub async fn callback(
        &self,
        store: &Mutex<Store>,
        state: &str,
        code: Option<&str>,
        error: Option<&str>,
        now_ms: u64,
    ) -> Result<Finished, String> {
        let pending = self
            .pending
            .lock()
            .expect("pending lock")
            .remove(state)
            .filter(|p| p.at.elapsed() < PENDING)
            .ok_or("This sign-in expired or was already used. Start again from QueryTap.")?;
        let back = |pairs: &[(&str, &str)]| {
            let mut url = pending.app_redirect.clone();
            url.query_pairs_mut()
                .extend_pairs(pairs)
                .append_pair("state", &pending.app_state);
            url
        };
        let deny = |message: String, who: String| Finished {
            redirect: back(&[("error", "access_denied"), ("error_description", &message)]),
            user: None,
            denied: Some((who, message)),
        };
        let code = match (code, error) {
            (Some(code), None) => code,
            (_, error) => {
                let message = format!(
                    "The provider did not sign you in ({}).",
                    error.unwrap_or("no code")
                );
                return Ok(deny(message, "unknown".into()));
            }
        };
        let identity = match &self.provider {
            Provider::Oidc(oidc) => oidc.identity(code, &pending.verifier, &pending.nonce).await,
            Provider::GitHub(github) => github.identity(code, &pending.verifier).await,
        };
        let identity = match identity {
            Ok(identity) => identity,
            Err(message) => return Ok(deny(message, "unknown".into())),
        };
        let who = if identity.email.is_empty() {
            identity.subject.clone()
        } else {
            identity.email.clone()
        };
        let Some(role) = self.role_for(&identity) else {
            return Ok(deny(
                "Your account has no access to this QueryTap server. Ask its admin to add you."
                    .into(),
                who,
            ));
        };
        let name = if identity.name.is_empty() {
            who.clone()
        } else {
            identity.name.clone()
        };
        let user = store
            .lock()
            .expect("store lock")
            .sign_in(&identity.subject, &who, &name, role.as_str(), now_ms)
            .map_err(|e| e.to_string())?;
        let code = auth::random(CODE_PREFIX)?;
        let mut grants = self.grants.lock().expect("grants lock");
        grants.retain(|_, g| g.at.elapsed() < GRANT);
        grants.insert(
            auth::hash(&code),
            Grant {
                at: Instant::now(),
                user: user.clone(),
                challenge: pending.challenge.clone(),
            },
        );
        Ok(Finished {
            redirect: back(&[("code", &code)]),
            user: Some(user),
            denied: None,
        })
    }

    /// Trades a one-time code and the app's PKCE verifier for a session.
    pub fn token(
        &self,
        store: &Store,
        code: &str,
        verifier: &str,
        now_ms: u64,
    ) -> Result<Issued, String> {
        let grant = self
            .grants
            .lock()
            .expect("grants lock")
            .remove(&auth::hash(code))
            .filter(|g| g.at.elapsed() < GRANT)
            .ok_or("The sign-in code expired or was already used.")?;
        if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != grant.challenge {
            return Err("The PKCE verifier does not match.".into());
        }
        let _ = store.prune_sessions(now_ms);
        issue(store, grant.user, now_ms + REFRESH_MS, now_ms)
    }

    /// The role for an identity: the highest matching `[sso.roles]` entry, else the default.
    pub fn role_for(&self, identity: &Identity) -> Option<Role> {
        let email = identity.email.to_ascii_lowercase();
        self.roles
            .iter()
            .filter(|(key, _)| {
                identity.groups.iter().any(|g| g == key)
                    || (identity.email_verified
                        && !email.is_empty()
                        && match key.strip_prefix('@') {
                            Some(domain) => email
                                .rsplit_once('@')
                                .is_some_and(|(_, d)| d.eq_ignore_ascii_case(domain)),
                            None => key.eq_ignore_ascii_case(&email),
                        })
            })
            .map(|(_, role)| *role)
            .max()
            .or(self.default_role)
    }
}

/// Makes a new session for `user`.
fn issue(
    store: &Store,
    user: User,
    refresh_expires_at_ms: u64,
    now_ms: u64,
) -> Result<Issued, String> {
    let token = auth::random(SESSION_PREFIX)?;
    let refresh = auth::random(REFRESH_PREFIX)?;
    let session = Session {
        hash: auth::hash(&token),
        refresh_hash: auth::hash(&refresh),
        expires_at_ms: (now_ms + SESSION_MS).min(refresh_expires_at_ms),
        refresh_expires_at_ms,
    };
    store
        .add_session(user.id, &session)
        .map_err(|e| e.to_string())?;
    Ok(issued(token, refresh, &session, user))
}

fn issued(token: String, refresh: String, session: &Session, user: User) -> Issued {
    Issued {
        token,
        refresh_token: refresh,
        expires_at_ms: session.expires_at_ms,
        refresh_expires_at_ms: session.refresh_expires_at_ms,
        user: SignedIn {
            email: user.email,
            name: user.name,
            role: user.role,
        },
    }
}

/// Swaps a refresh token for a new session. The old pair stops working.
pub fn refresh(store: &Store, refresh_token: &str, now_ms: u64) -> Result<Issued, String> {
    let token = auth::random(SESSION_PREFIX)?;
    let refresh = auth::random(REFRESH_PREFIX)?;
    let expires = now_ms + SESSION_MS;
    let (user, deadline) = store
        .refresh_session(
            &auth::hash(refresh_token),
            &auth::hash(&token),
            &auth::hash(&refresh),
            expires,
            now_ms,
        )
        .map_err(|e| e.to_string())?
        .ok_or("The session ended. Sign in again.")?;
    let session = Session {
        hash: String::new(),
        refresh_hash: String::new(),
        expires_at_ms: expires.min(deadline),
        refresh_expires_at_ms: deadline,
    };
    Ok(issued(token, refresh, &session, user))
}

fn is_loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

/// 256 random bits, base64url: a state, PKCE verifier or nonce for the provider.
fn secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sso(default_role: &str, roles: &[(&str, &str)]) -> Sso {
        let config: config::Config = toml::from_str(&format!(
            "[sso]\npreset = \"keycloak\"\nurl = \"https://id.example.com/realms/x\"\n\
             public_url = \"https://qt.example.com\"\nclient_id = \"qt\"\n\
             client_secret = \"s\"\ndefault_role = \"{default_role}\"\n[sso.roles]\n{}",
            roles
                .iter()
                .map(|(k, v)| format!("{k:?} = {v:?}\n"))
                .collect::<String>()
        ))
        .unwrap();
        Sso::new(config.sso.as_ref().unwrap()).unwrap()
    }

    fn person(email: &str, verified: bool, groups: &[&str]) -> Identity {
        Identity {
            subject: "s".into(),
            email: email.into(),
            email_verified: verified,
            name: String::new(),
            groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        }
    }

    #[test]
    fn roles_take_the_highest_match() {
        let sso = sso(
            "viewer",
            &[
                ("dba", "admin"),
                ("devs", "operator"),
                ("@corp.io", "operator"),
                ("Ann@x.io", "admin"),
            ],
        );
        assert_eq!(
            sso.role_for(&person("b@x.io", true, &["devs", "dba"])),
            Some(Role::Admin)
        );
        assert_eq!(
            sso.role_for(&person("b@corp.io", true, &[])),
            Some(Role::Operator)
        );
        assert_eq!(
            sso.role_for(&person("ann@X.io", true, &[])),
            Some(Role::Admin)
        );
        assert_eq!(
            sso.role_for(&person("ann@x.io", false, &[])),
            Some(Role::Viewer),
            "unverified email gets only the default"
        );
        assert_eq!(
            sso.role_for(&person("b@evilcorp.io", true, &[])),
            Some(Role::Viewer)
        );
        let closed = self::sso("none", &[("devs", "viewer")]);
        assert_eq!(closed.role_for(&person("b@x.io", true, &[])), None);
        assert_eq!(
            closed.role_for(&person("", false, &["devs"])),
            Some(Role::Viewer)
        );
    }

    #[test]
    fn only_loopback_redirects() {
        let loopback = |u: &str| is_loopback(&Url::parse(u).unwrap());
        assert!(loopback("http://127.0.0.1:5123/cb"));
        assert!(loopback("http://[::1]:5123/cb"));
        assert!(loopback("http://localhost:5123/cb"));
        assert!(!loopback("http://10.0.0.5:5123/cb"));
        assert!(!loopback("http://127.0.0.1.evil.io/cb"));
    }

    #[test]
    fn rejects_bad_settings() {
        let parse = |extra: &str| {
            let config: config::Config = toml::from_str(&format!(
                "[sso]\npreset = \"okta\"\ndomain = \"x.okta.com\"\nclient_id = \"qt\"\n\
                 client_secret = \"s\"\n{extra}"
            ))
            .unwrap();
            Sso::new(config.sso.as_ref().unwrap())
                .err()
                .unwrap_or_default()
        };
        assert!(
            parse("public_url = \"http://qt.example.com\"\ndefault_role = \"viewer\"")
                .contains("https")
        );
        assert!(
            parse("public_url = \"https://qt.io\"\ndefault_role = \"root\"")
                .contains("default_role")
        );
        assert_eq!(
            parse("public_url = \"https://qt.io\"\ndefault_role = \"none\""),
            ""
        );
    }
}
