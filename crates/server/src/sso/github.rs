//! GitHub sign-in. GitHub uses OAuth, not OpenID Connect, so this adapter asks its API who
//! signed in, checks they belong to the organization, and lists their teams as `org/team-slug`.

use openidconnect::url::Url;
use serde::Deserialize;
use serde_json::Value;

use super::Identity;
use crate::config;

pub struct GitHub {
    web: String,
    api: String,
    org: String,
    client_id: String,
    client_secret: String,
    redirect: String,
    http: reqwest::Client,
}

/// An HTTP client for providers: no redirects, a timeout and a user agent.
pub fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("querytapd/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct User {
    id: u64,
    login: String,
    name: Option<String>,
}

#[derive(Deserialize)]
struct Email {
    email: String,
    primary: bool,
    verified: bool,
}

#[derive(Deserialize)]
struct Team {
    slug: String,
    organization: Org,
}

#[derive(Deserialize)]
struct Org {
    login: String,
}

impl GitHub {
    pub fn new(config: &config::Sso, redirect: &str) -> Result<Self, String> {
        let org = config
            .org
            .as_deref()
            .map(str::trim)
            .filter(|o| !o.is_empty())
            .ok_or("The github preset needs org in [sso].")?;
        let web = config
            .url
            .as_deref()
            .unwrap_or("https://github.com")
            .trim_end_matches('/')
            .to_owned();
        Url::parse(&web).map_err(|e| format!("[sso] url: {e}"))?;
        let api = if web == "https://github.com" {
            "https://api.github.com".to_owned()
        } else {
            format!("{web}/api/v3")
        };
        Ok(Self {
            web,
            api,
            org: org.to_owned(),
            client_id: config.client_id.clone(),
            client_secret: config.client_secret.clone(),
            redirect: redirect.to_owned(),
            http: http_client()?,
        })
    }

    pub fn authorize_url(&self, state: &str, verifier: &str) -> Url {
        let challenge = openidconnect::PkceCodeChallenge::from_code_verifier_sha256(
            &openidconnect::PkceCodeVerifier::new(verifier.to_owned()),
        );
        let mut url =
            Url::parse(&format!("{}/login/oauth/authorize", self.web)).expect("checked in new");
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &self.redirect)
            .append_pair("scope", "read:user user:email read:org")
            .append_pair("state", state)
            .append_pair("code_challenge", challenge.as_str())
            .append_pair("code_challenge_method", "S256")
            .append_pair("allow_signup", "false");
        url
    }

    pub async fn identity(&self, code: &str, verifier: &str) -> Result<Identity, String> {
        let token: Value = self
            .http
            .post(format!("{}/login/oauth/access_token", self.web))
            .header("Accept", "application/json")
            .form(&[
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("code", code),
                ("redirect_uri", self.redirect.as_str()),
                ("code_verifier", verifier),
            ])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| format!("Could not reach GitHub: {e}"))?
            .json()
            .await
            .map_err(|e| format!("GitHub sent an unexpected reply: {e}"))?;
        let Some(token) = token.get("access_token").and_then(Value::as_str) else {
            let reason = token
                .get("error_description")
                .and_then(Value::as_str)
                .unwrap_or("no access token");
            return Err(format!("GitHub refused the sign-in code: {reason}"));
        };

        let user: User = self.get(token, "/user").await?;
        let membership: Value = self
            .get(token, &format!("/user/memberships/orgs/{}", self.org))
            .await
            .map_err(|_| {
                format!(
                    "Only members of the {} GitHub organization can sign in.",
                    self.org
                )
            })?;
        if membership.get("state").and_then(Value::as_str) != Some("active") {
            return Err(format!(
                "Only members of the {} GitHub organization can sign in.",
                self.org
            ));
        }
        let emails: Vec<Email> = self.get(token, "/user/emails").await.unwrap_or_default();
        let email = emails.iter().find(|e| e.primary && e.verified);
        let mut groups = Vec::new();
        for page in 1..=10 {
            let teams: Vec<Team> = self
                .get(token, &format!("/user/teams?per_page=100&page={page}"))
                .await?;
            let last = teams.len() < 100;
            groups.extend(
                teams
                    .into_iter()
                    .filter(|t| t.organization.login.eq_ignore_ascii_case(&self.org))
                    .map(|t| format!("{}/{}", self.org, t.slug)),
            );
            if last {
                break;
            }
        }
        Ok(Identity {
            subject: format!("{}|{}", self.web, user.id),
            email_verified: email.is_some(),
            email: email.map_or_else(|| user.login.clone(), |e| e.email.clone()),
            name: user.name.unwrap_or(user.login),
            groups,
        })
    }

    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        token: &str,
        path: &str,
    ) -> Result<T, String> {
        self.http
            .get(format!("{}{path}", self.api))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| format!("GitHub API {path}: {e}"))?
            .json()
            .await
            .map_err(|e| format!("GitHub API {path}: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enterprise_server_uses_its_own_api() {
        let make = |url: &str| {
            let config: config::Config = toml::from_str(&format!(
                "[sso]\npreset = \"github\"\norg = \"acme\"\npublic_url = \"https://qt.io\"\n\
                 client_id = \"c\"\nclient_secret = \"s\"\ndefault_role = \"none\"\n{url}"
            ))
            .unwrap();
            GitHub::new(
                config.sso.as_ref().unwrap(),
                "https://qt.io/v1/sso/callback",
            )
            .unwrap()
        };
        assert_eq!(make("").api, "https://api.github.com");
        let ghes = make("url = \"https://git.acme.io/\"");
        assert_eq!(ghes.api, "https://git.acme.io/api/v3");
        let url = ghes.authorize_url("st", &"v".repeat(43));
        assert!(
            url.as_str()
                .starts_with("https://git.acme.io/login/oauth/authorize?")
        );
        assert!(
            url.query_pairs()
                .any(|(k, v)| k == "scope" && v.contains("read:org"))
        );
        assert!(
            url.query_pairs()
                .any(|(k, v)| k == "code_challenge_method" && v == "S256")
        );
    }
}
