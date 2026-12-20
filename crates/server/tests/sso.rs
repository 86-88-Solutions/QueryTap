//! Sign-in against a small OpenID Connect provider that runs inside the test.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Query, State};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use querytap_server::{Config, Server};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const CLIENT: &str = "querytap";

struct Provider {
    issuer: String,
    key: EcdsaKeyPair,
    /// The nonce and PKCE challenge of the last authorize request.
    last: Mutex<HashMap<String, String>>,
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

impl Provider {
    fn jwt(&self, claims: &Value) -> String {
        let header = b64(json!({ "alg": "ES256", "typ": "JWT", "kid": "k1" })
            .to_string()
            .as_bytes());
        let body = b64(claims.to_string().as_bytes());
        let input = format!("{header}.{body}");
        let sig = self
            .key
            .sign(&SystemRandom::new(), input.as_bytes())
            .unwrap();
        format!("{input}.{}", b64(sig.as_ref()))
    }
}

async fn start_provider() -> Arc<Provider> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let key =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = Arc::new(Provider {
        issuer: format!("http://{}", socket.local_addr().unwrap()),
        key,
        last: Mutex::default(),
    });
    let router = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/jwks", get(jwks))
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .route("/userinfo", get(userinfo))
        .with_state(provider.clone());
    tokio::spawn(async move { axum::serve(socket, router).await });
    provider
}

async fn discovery(State(p): State<Arc<Provider>>) -> Json<Value> {
    let i = &p.issuer;
    Json(json!({
        "issuer": i,
        "authorization_endpoint": format!("{i}/authorize"),
        "token_endpoint": format!("{i}/token"),
        "jwks_uri": format!("{i}/jwks"),
        "userinfo_endpoint": format!("{i}/userinfo"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["ES256"],
    }))
}

async fn jwks(State(p): State<Arc<Provider>>) -> Json<Value> {
    // An uncompressed P-256 point: 0x04, then x and y.
    let point = p.key.public_key().as_ref();
    Json(json!({ "keys": [{
        "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig", "kid": "k1",
        "x": b64(&point[1..33]), "y": b64(&point[33..]),
    }]}))
}

async fn authorize(
    State(p): State<Arc<Provider>>,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    assert_eq!(q["client_id"], CLIENT);
    assert_eq!(q["code_challenge_method"], "S256");
    assert!(q["scope"].contains("openid"));
    p.last.lock().unwrap().clone_from(&q);
    Redirect::to(&format!(
        "{}?code=provider-code&state={}",
        q["redirect_uri"], q["state"]
    ))
}

async fn token(
    State(p): State<Arc<Provider>>,
    Form(form): Form<HashMap<String, String>>,
) -> Json<Value> {
    let last = p.last.lock().unwrap().clone();
    assert_eq!(form["code"], "provider-code");
    let challenge = b64(&Sha256::digest(form["code_verifier"].as_bytes()));
    assert_eq!(challenge, last["code_challenge"], "PKCE with the provider");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // No groups in the ID token: they come from userinfo, as with GitLab.
    let id_token = p.jwt(&json!({
        "iss": p.issuer, "sub": "u-1", "aud": CLIENT, "iat": now, "exp": now + 300,
        "nonce": last["nonce"], "email": "ann@corp.io", "email_verified": true, "name": "Ann",
    }));
    Json(json!({
        "access_token": "provider-access", "token_type": "Bearer", "expires_in": 300,
        "id_token": id_token,
    }))
}

async fn userinfo() -> Json<Value> {
    Json(json!({ "sub": "u-1", "groups": ["dbas"] }))
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn no_redirects() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

async fn location(client: &reqwest::Client, url: &str) -> String {
    let res = client.get(url).send().await.unwrap();
    assert_eq!(res.status().as_u16(), 303, "{}", res.text().await.unwrap());
    res.headers()["location"].to_str().unwrap().to_owned()
}

fn query(url: &str) -> HashMap<String, String> {
    reqwest::Url::parse(url)
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

#[tokio::test]
async fn signs_in_with_openid_connect() {
    let provider = start_provider().await;
    let port = free_port();
    let dir = std::env::temp_dir().join(format!("querytapd-sso-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let config = Config::parse(&format!(
        r#"
        data_dir = {dir:?}
        [api]
        bind = "127.0.0.1:{port}"
        [sso]
        preset = "generic"
        label = "Corp"
        url = "{issuer}"
        public_url = "http://127.0.0.1:{port}"
        client_id = "{CLIENT}"
        client_secret = "{secret}"
        default_role = "none"
        [sso.roles]
        dbas = "operator"
        "#,
        dir = dir.display().to_string(),
        issuer = provider.issuer,
        secret = b64(&Sha256::digest(dir.display().to_string().as_bytes())),
    ))
    .unwrap();
    let server = Server::start(config).await.unwrap();
    let base = format!("http://{}", server.addr);
    let http = no_redirects();
    let info: Value = http
        .get(format!("{base}/v1/sso"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info, json!({ "enabled": true, "label": "Corp" }));

    // The app's side of RFC 8252: a loopback redirect and its own PKCE pair.
    let verifier = b64(&Sha256::digest(b"app verifier"));
    let challenge = b64(&Sha256::digest(verifier.as_bytes()));
    let start = format!(
        "{base}/v1/sso/start?redirect=http://127.0.0.1:9/done&state=app-state&challenge={challenge}"
    );
    let sign_in = || async {
        let at_provider = location(&http, &start).await;
        assert!(at_provider.starts_with(&format!("{}/authorize?", provider.issuer)));
        let callback = location(&http, &at_provider).await;
        let back = location(&http, &callback).await;
        assert!(back.starts_with("http://127.0.0.1:9/done?"), "{back}");
        let back = query(&back);
        assert_eq!(back["state"], "app-state");
        back["code"].clone()
    };

    let trade = |code: &str, verifier: &str| {
        http.post(format!("{base}/v1/sso/token"))
            .json(&json!({ "code": code, "verifier": verifier }))
            .send()
    };
    let status = |res: reqwest::Result<reqwest::Response>| res.unwrap().status().as_u16();
    // A wrong verifier spends the code.
    let code = sign_in().await;
    assert_eq!(status(trade(&code, "wrong").await), 400);
    assert_eq!(status(trade(&code, &verifier).await), 400);

    let code = sign_in().await;
    let issued: Value = trade(&code, &verifier).await.unwrap().json().await.unwrap();
    let session = issued["token"]
        .as_str()
        .expect("a session token")
        .to_owned();
    assert!(session.starts_with("qts_"));
    assert_eq!(
        issued["user"],
        json!({ "email": "ann@corp.io", "name": "Ann", "role": "operator" })
    );
    assert_eq!(
        trade(&code, &verifier).await.unwrap().status().as_u16(),
        400,
        "used once"
    );

    let me = |token: String| {
        let http = http.clone();
        let base = base.clone();
        async move {
            let info: Value = http
                .get(format!("{base}/v1/info"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            info["caller"].clone()
        }
    };
    assert_eq!(
        me(session.clone()).await,
        json!({ "name": "ann@corp.io", "role": "operator" })
    );

    let refreshed: Value = http
        .post(format!("{base}/v1/sso/refresh"))
        .json(&json!({ "refreshToken": issued["refreshToken"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let fresh = refreshed["token"].as_str().unwrap().to_owned();
    assert_eq!(me(session).await, Value::Null, "the old session ended");
    assert_eq!(me(fresh.clone()).await["role"], "operator");
    assert_eq!(
        refreshed["refreshExpiresAtMs"],
        issued["refreshExpiresAtMs"]
    );

    let admin = std::fs::read_to_string(dir.join("initial-admin-token")).unwrap();
    let call = |token: &str, command: &str| {
        http.post(format!("{base}/v1/{command}"))
            .bearer_auth(token.trim())
            .json(&json!({}))
            .send()
    };
    let users: Value = call(&admin, "users").await.unwrap().json().await.unwrap();
    assert_eq!(users[0]["email"], "ann@corp.io");
    assert!(users[0]["subject"].as_str().unwrap().ends_with("|u-1"));
    let log: Value = call(&admin, "audit_log")
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(log[0]["action"], "sso.sign_in");
    assert_eq!(log[0]["detail"], "Corp as operator");
    assert_eq!(call(&fresh, "users").await.unwrap().status().as_u16(), 403);

    assert_eq!(
        call(&fresh, "sign_out").await.unwrap().status().as_u16(),
        200
    );
    assert_eq!(me(fresh).await, Value::Null, "signed out");
    server.shutdown().await;
}

#[tokio::test]
async fn refuses_a_redirect_off_this_computer() {
    let port = free_port();
    let dir = std::env::temp_dir().join(format!("querytapd-sso-lan-{}", std::process::id()));
    let config = Config::parse(&format!(
        "data_dir = {:?}\n[api]\nbind = \"127.0.0.1:{port}\"\n[sso]\npreset = \"keycloak\"\n\
         url = \"https://id.example.com/realms/x\"\npublic_url = \"http://127.0.0.1:{port}\"\n\
         client_id = \"qt\"\nclient_secret = \"{}\"\ndefault_role = \"viewer\"",
        dir.display().to_string(),
        b64(&Sha256::digest(dir.display().to_string().as_bytes())),
    ))
    .unwrap();
    let server = Server::start(config).await.unwrap();
    let challenge = b64(&Sha256::digest(b"v"));
    let res = no_redirects()
        .get(format!(
            "http://{}/v1/sso/start?redirect=http://evil.example/cb&state=s&challenge={challenge}",
            server.addr
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    assert!(res.text().await.unwrap().contains("loopback"));
    server.shutdown().await;
}

#[tokio::test]
async fn browser_routes_skip_a_required_client_certificate() {
    let port = free_port();
    let dir = std::env::temp_dir().join(format!("querytapd-sso-mtls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let config = Config::parse(&format!(
        "data_dir = {:?}\n[api]\nbind = \"127.0.0.1:{port}\"\n\
         [api.tls]\nself_signed = true\nclient_auth = \"required\"\n[sso]\npreset = \"keycloak\"\n\
         url = \"https://id.example.com/realms/x\"\npublic_url = \"https://127.0.0.1:{port}\"\n\
         client_id = \"qt\"\nclient_secret = \"{}\"\ndefault_role = \"viewer\"",
        dir.display().to_string(),
        b64(&Sha256::digest(dir.display().to_string().as_bytes())),
    ))
    .unwrap();
    let server = Server::start(config).await.unwrap();
    let ca = std::fs::read(server.data_dir().join("local-ca.pem")).unwrap();
    // A browser: the server CA, no client certificate.
    let browser = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(&ca).unwrap())
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let res = browser
        .post(format!("https://127.0.0.1:{port}/v1/listeners"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);
    assert!(res.text().await.unwrap().contains("client certificate"));
    let challenge = b64(&Sha256::digest(b"v"));
    let res = browser
        .get(format!(
            "https://127.0.0.1:{port}/v1/sso/start?redirect=http://evil.example/cb&state=s&challenge={challenge}"
        ))
        .send()
        .await
        .unwrap();
    // The sign-in route answers itself: here it refuses the redirect, not the missing cert.
    assert_eq!(res.status().as_u16(), 400);
    assert!(res.text().await.unwrap().contains("loopback"));
    server.shutdown().await;
}
