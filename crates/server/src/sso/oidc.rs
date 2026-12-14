//! OpenID Connect providers, through the presets. Authorization code flow with PKCE, as a
//! confidential client. ID tokens are checked by the openidconnect crate.

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openidconnect::core::{CoreClient, CoreProviderMetadata, CoreResponseType};
use openidconnect::url::Url;
use openidconnect::{
    AuthenticationFlow, AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce,
    OAuth2TokenResponse, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope,
};
use serde_json::Value;
use tokio::sync::Mutex;

use super::Identity;
use crate::config::{self, Preset};

/// How long discovery (and with it the signing keys) is cached.
const DISCOVERY: Duration = Duration::from_secs(60 * 60);

pub struct Oidc {
    pub label: String,
    issuer: String,
    client_id: String,
    client_secret: String,
    redirect: String,
    groups_claim: Option<String>,
    /// Google Workspace: only this hosted domain gets in.
    hosted_domain: Option<String>,
    http: reqwest::Client,
    metadata: Mutex<Option<(CoreProviderMetadata, Instant)>>,
}

fn need<'a>(value: &'a Option<String>, field: &str, preset: &str) -> Result<&'a str, String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("The {preset} preset needs {field} in [sso]."))
}

/// `x.okta.com` or `https://x.okta.com/` as a bare host.
fn host(domain: &str) -> &str {
    domain.trim_start_matches("https://").trim_end_matches('/')
}

impl Oidc {
    pub fn new(config: &config::Sso, redirect: &str) -> Result<Self, String> {
        let groups = |default: &str| {
            Some(
                config
                    .groups_claim
                    .clone()
                    .unwrap_or_else(|| default.to_owned()),
            )
        };
        let (label, issuer, groups_claim, hosted_domain) = match config.preset {
            Preset::Entra => (
                "Microsoft",
                format!(
                    "https://login.microsoftonline.com/{}/v2.0",
                    need(&config.tenant_id, "tenant_id", "entra")?
                ),
                groups("groups"),
                None,
            ),
            Preset::Google => (
                "Google",
                "https://accounts.google.com".to_owned(),
                None,
                Some(need(&config.allowed_domain, "allowed_domain", "google")?.to_owned()),
            ),
            Preset::Okta => (
                "Okta",
                format!("https://{}", host(need(&config.domain, "domain", "okta")?)),
                groups("groups"),
                None,
            ),
            Preset::Auth0 => (
                "Auth0",
                // Auth0 issuers end with a slash.
                format!(
                    "https://{}/",
                    host(need(&config.domain, "domain", "auth0")?)
                ),
                Some(need(&config.groups_claim, "groups_claim", "auth0")?.to_owned()),
                None,
            ),
            Preset::Keycloak => (
                "Keycloak",
                need(&config.url, "url (the realm URL)", "keycloak")?.to_owned(),
                groups("groups"),
                None,
            ),
            Preset::Authentik => (
                "authentik",
                need(&config.url, "url (the provider URL)", "authentik")?.to_owned(),
                groups("groups"),
                None,
            ),
            Preset::Gitlab => (
                "GitLab",
                config
                    .url
                    .clone()
                    .unwrap_or_else(|| "https://gitlab.com".into()),
                groups("groups"),
                None,
            ),
            Preset::Generic => (
                config.label.as_deref().unwrap_or("SSO"),
                need(&config.url, "url (the issuer)", "generic")?.to_owned(),
                groups("groups"),
                None,
            ),
            Preset::Github => unreachable!("GitHub is not OpenID Connect"),
        };
        IssuerUrl::new(issuer.clone()).map_err(|e| format!("[sso] issuer {issuer}: {e}"))?;
        Ok(Self {
            label: label.to_owned(),
            issuer,
            client_id: config.client_id.clone(),
            client_secret: config.client_secret.clone(),
            redirect: redirect.to_owned(),
            groups_claim,
            hosted_domain,
            http: super::github::http_client()?,
            metadata: Mutex::new(None),
        })
    }

    async fn metadata(&self, fresh: bool) -> Result<CoreProviderMetadata, String> {
        let mut cached = self.metadata.lock().await;
        if let Some((metadata, at)) = cached.as_ref()
            && !fresh
            && at.elapsed() < DISCOVERY
        {
            return Ok(metadata.clone());
        }
        let issuer = IssuerUrl::new(self.issuer.clone()).map_err(|e| e.to_string())?;
        let http = self.http.clone();
        let metadata =
            CoreProviderMetadata::discover_async(issuer, &move |req| send(http.clone(), req))
                .await
                .map_err(|e| {
                    format!(
                        "Could not read the provider's OpenID configuration: {}",
                        chain(&e)
                    )
                })?;
        *cached = Some((metadata.clone(), Instant::now()));
        Ok(metadata)
    }

    async fn client(&self, fresh: bool) -> Result<OidcClient, String> {
        let metadata = self.metadata(fresh).await?;
        Ok(CoreClient::from_provider_metadata(
            metadata,
            ClientId::new(self.client_id.clone()),
            Some(ClientSecret::new(self.client_secret.clone())),
        )
        .set_redirect_uri(RedirectUrl::new(self.redirect.clone()).map_err(|e| e.to_string())?))
    }

    pub async fn authorize_url(
        &self,
        state: &str,
        verifier: &str,
        nonce: &str,
    ) -> Result<Url, String> {
        let client = self.client(false).await?;
        let (state, nonce) = (state.to_owned(), nonce.to_owned());
        let challenge = PkceCodeChallenge::from_code_verifier_sha256(&PkceCodeVerifier::new(
            verifier.to_owned(),
        ));
        let mut request = client
            .authorize_url(
                AuthenticationFlow::<CoreResponseType>::AuthorizationCode,
                move || CsrfToken::new(state),
                move || Nonce::new(nonce),
            )
            .add_scope(Scope::new("email".into()))
            .add_scope(Scope::new("profile".into()))
            .set_pkce_challenge(challenge);
        if let Some(domain) = &self.hosted_domain {
            request = request.add_extra_param("hd", domain.clone());
        }
        Ok(request.url().0)
    }

    pub async fn identity(
        &self,
        code: &str,
        verifier: &str,
        nonce: &str,
    ) -> Result<Identity, String> {
        let client = self.client(false).await?;
        let http = self.http.clone();
        let http = move |req| send(http.clone(), req);
        let response = client
            .exchange_code(AuthorizationCode::new(code.to_owned()))
            .map_err(|e| e.to_string())?
            .set_pkce_verifier(PkceCodeVerifier::new(verifier.to_owned()))
            .request_async(&http)
            .await
            .map_err(|e| format!("The provider refused the sign-in code: {}", chain(&e)))?;
        let id_token = response
            .extra_fields()
            .id_token()
            .ok_or("The provider sent no ID token.")?;
        let nonce = Nonce::new(nonce.to_owned());
        let claims = match id_token.claims(&client.id_token_verifier(), &nonce) {
            Ok(claims) => claims.clone(),
            // The provider may have rotated its keys since discovery.
            Err(_) => {
                let client = self.client(true).await?;
                id_token
                    .claims(&client.id_token_verifier(), &nonce)
                    .map_err(|e| format!("The ID token is not valid: {e}"))?
                    .clone()
            }
        };
        // The signature is checked, so the payload can be read for claims the crate doesn't type.
        let raw = payload(&id_token.to_string())?;
        if let Some(domain) = &self.hosted_domain
            && raw.get("hd").and_then(Value::as_str) != Some(domain.as_str())
        {
            return Err(format!("Only {domain} accounts can sign in."));
        }
        let mut groups = self
            .groups_claim
            .as_deref()
            .and_then(|c| strings(raw.get(c)));
        let mut email = claims.email().map(|e| e.as_str().to_owned());
        if groups.is_none() && self.groups_claim.is_some() || email.is_none() {
            // Some providers (GitLab, for one) list groups only in userinfo.
            if let Some(info) = self
                .userinfo(&client, response.access_token().secret())
                .await
            {
                if groups.is_none() {
                    groups = self
                        .groups_claim
                        .as_deref()
                        .and_then(|c| strings(info.get(c)));
                }
                if email.is_none() {
                    email = info.get("email").and_then(Value::as_str).map(str::to_owned);
                }
            }
        }
        let name = claims
            .name()
            .and_then(|n| n.get(None))
            .map(|n| n.as_str().to_owned())
            .or_else(|| claims.preferred_username().map(|u| u.as_str().to_owned()))
            .unwrap_or_default();
        Ok(Identity {
            subject: format!("{}|{}", self.issuer, claims.subject().as_str()),
            email_verified: email.is_some() && claims.email_verified() == Some(true),
            email: email
                .or_else(|| claims.preferred_username().map(|u| u.as_str().to_owned()))
                .unwrap_or_default(),
            name,
            groups: groups.unwrap_or_default(),
        })
    }

    async fn userinfo(&self, client: &OidcClient, access_token: &str) -> Option<Value> {
        let url = client.user_info_url()?.url().clone();
        let res = self
            .http
            .get(url)
            .bearer_auth(access_token)
            .send()
            .await
            .ok()?;
        res.error_for_status().ok()?.json().await.ok()
    }
}

type OidcClient = CoreClient<
    openidconnect::EndpointSet,
    openidconnect::EndpointNotSet,
    openidconnect::EndpointNotSet,
    openidconnect::EndpointNotSet,
    openidconnect::EndpointMaybeSet,
    openidconnect::EndpointMaybeSet,
>;

/// The JSON payload of a JWT.
fn payload(jwt: &str) -> Result<Value, String> {
    let part = jwt.split('.').nth(1).ok_or("The ID token is not a JWT.")?;
    let bytes = URL_SAFE_NO_PAD
        .decode(part.trim_end_matches('='))
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

/// A claim that is a list of strings, or one string.
fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    match value? {
        Value::Array(items) => Some(
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
        ),
        Value::String(s) => Some(vec![s.clone()]),
        _ => None,
    }
}

/// Sends an openidconnect request with reqwest. Redirects are not followed.
async fn send(
    client: reqwest::Client,
    request: openidconnect::HttpRequest,
) -> Result<openidconnect::HttpResponse, reqwest::Error> {
    let response = client.execute(reqwest::Request::try_from(request)?).await?;
    let mut builder = openidconnect::http::Response::builder().status(response.status());
    for (name, value) in response.headers() {
        builder = builder.header(name, value);
    }
    let body = response.bytes().await?.to_vec();
    Ok(builder
        .body(body)
        .expect("a response built from a valid one"))
}

fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(e) = source {
        text.push_str(": ");
        text.push_str(&e.to_string());
        source = e.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_group_claims() {
        assert_eq!(
            strings(Some(&serde_json::json!(["a", 1, "b"]))),
            Some(vec!["a".into(), "b".into()])
        );
        assert_eq!(
            strings(Some(&serde_json::json!("a"))),
            Some(vec!["a".into()])
        );
        assert_eq!(strings(Some(&serde_json::json!(3))), None);
        let jwt = format!("x.{}.y", URL_SAFE_NO_PAD.encode(br#"{"hd":"corp.io"}"#));
        assert_eq!(payload(&jwt).unwrap()["hd"], "corp.io");
    }

    #[test]
    fn presets_build_issuers() {
        let make = |preset: &str, extra: &str| {
            let config: config::Config = toml::from_str(&format!(
                "[sso]\npreset = \"{preset}\"\npublic_url = \"https://qt.io\"\nclient_id = \"c\"\n\
                 client_secret = \"s\"\ndefault_role = \"viewer\"\n{extra}"
            ))
            .unwrap();
            Oidc::new(
                config.sso.as_ref().unwrap(),
                "https://qt.io/v1/sso/callback",
            )
        };
        let entra = make("entra", "tenant_id = \"t1\"").unwrap();
        assert_eq!(entra.issuer, "https://login.microsoftonline.com/t1/v2.0");
        assert_eq!(
            make("okta", "domain = \"https://x.okta.com/\"")
                .unwrap()
                .issuer,
            "https://x.okta.com"
        );
        assert_eq!(
            make(
                "auth0",
                "domain = \"x.auth0.com\"\ngroups_claim = \"https://qt/groups\""
            )
            .unwrap()
            .issuer,
            "https://x.auth0.com/"
        );
        assert!(
            make("auth0", "domain = \"x.auth0.com\"")
                .err()
                .unwrap()
                .contains("groups_claim")
        );
        assert!(make("google", "").err().unwrap().contains("allowed_domain"));
        assert_eq!(make("gitlab", "").unwrap().issuer, "https://gitlab.com");
        assert_eq!(
            make("generic", "url = \"https://id.io\"\nlabel = \"Corp\"")
                .unwrap()
                .label,
            "Corp"
        );
    }
}
