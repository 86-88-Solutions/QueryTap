//! Starts querytapd in-process. The last tests need PostgreSQL (`QUERYTAP_TEST_PG`) and MySQL
//! (`QUERYTAP_TEST_MYSQL`), run with `--ignored`.

use std::path::PathBuf;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use querytap_server::{Config, Server};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("querytapd-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn config(name: &str, listeners: &str) -> Config {
    let dir = data_dir(name);
    Config::parse(&format!(
        "data_dir = {:?}\n[api]\nbind = \"127.0.0.1:0\"\n{listeners}",
        dir.display().to_string()
    ))
    .unwrap()
}

/// The admin token the server wrote on first start.
fn admin(server: &Server) -> String {
    std::fs::read_to_string(server.data_dir().join("initial-admin-token"))
        .unwrap()
        .trim()
        .to_owned()
}

async fn call(server: &Server, command: &str, args: Value) -> (u16, Value) {
    call_as(server, Some(&admin(server)), command, args).await
}

async fn call_as(server: &Server, token: Option<&str>, command: &str, args: Value) -> (u16, Value) {
    let mut req = reqwest::Client::new()
        .post(format!("http://{}/v1/{command}", server.addr))
        .json(&args);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    let res = req.send().await.unwrap();
    (res.status().as_u16(), res.json().await.unwrap())
}

async fn get(server: &Server, path: &str) -> (u16, String) {
    let res = reqwest::get(format!("http://{}{path}", server.addr))
        .await
        .unwrap();
    (res.status().as_u16(), res.text().await.unwrap())
}

#[tokio::test]
async fn serves_listeners_from_the_config_file() {
    let port = free_port();
    let config = config(
        "listeners",
        &format!(
            "[[listener]]\nname = \"orders\"\nbind = \"127.0.0.1:{port}\"\nupstream = \"127.0.0.1:1\"\ntls_mode = \"off\""
        ),
    );
    let dir = config.data_dir.clone();
    let server = Server::start(config.clone()).await.unwrap();

    assert_eq!(get(&server, "/healthz").await, (200, "ok".into()));
    assert_eq!(get(&server, "/readyz").await.0, 200);
    let info: Value = serde_json::from_str(&get(&server, "/v1/info").await.1).unwrap();
    assert_eq!(info["apiVersion"], 1);
    assert_eq!(info["engines"], json!(["postgres", "mysql", "sqlserver"]));

    let (status, listeners) = call(&server, "listeners", json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(listeners[0]["name"], "orders");
    assert_eq!(listeners[0]["state"], "running");
    assert_eq!(listeners[0]["fromConfig"], true);

    let (status, queries) = call(&server, "queries", json!({ "filter": {} })).await;
    assert_eq!((status, queries), (200, json!([])));
    let (status, storage) = call(&server, "storage", json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(storage["path"], dir.display().to_string());
    assert_eq!(storage["encrypted"], true);
    let (status, view) = call(&server, "auto_explain", json!({ "listener": 1 })).await;
    assert_eq!((status, &view["hasPassword"]), (200, &json!(false)));

    let (status, error) = call(&server, "queries", json!({ "filter": 3 })).await;
    assert_eq!(status, 400);
    assert!(error["error"].as_str().unwrap().starts_with("filter:"));
    assert_eq!(call(&server, "drop_everything", json!({})).await.0, 404);

    server.shutdown().await;
    let backup = dir.join("copy.db");
    querytap_server::backup(&config, &backup).unwrap();
    assert_eq!(
        querytap_store::kind(&backup).unwrap(),
        querytap_store::Kind::Encrypted
    );
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn events(server: &Server, hello: Value) -> Socket {
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/v1/events", server.addr))
            .await
            .unwrap();
    socket
        .send(Message::Text(hello.to_string().into()))
        .await
        .unwrap();
    socket
}

async fn next(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next())
            .await
            .expect("an event within 5 s")
            .unwrap()
            .unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

#[tokio::test]
async fn rejects_a_bad_first_event_message() {
    let server = Server::start(config("bad-hello", "")).await.unwrap();
    let mut socket = events(&server, json!("hello")).await;
    assert_eq!(next(&mut socket).await["type"], "error");
    let mut socket = events(&server, json!({ "token": "qtp_nope" })).await;
    let reply = next(&mut socket).await;
    assert!(
        reply["error"].as_str().unwrap().contains("token"),
        "{reply}"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn restarts_keep_config_listener_ids() {
    let port = free_port();
    let listener = format!(
        "[[listener]]\nname = \"orders\"\nbind = \"127.0.0.1:{port}\"\nupstream = \"127.0.0.1:1\"\ntls_mode = \"off\""
    );
    let first = config("restart", &listener);
    let dir = first.data_dir.clone();
    let server = Server::start(first).await.unwrap();
    let id = call(&server, "listeners", json!({})).await.1[0]["id"].clone();
    server.shutdown().await;

    let mut again = config("restart-2", &listener);
    again.data_dir = dir;
    let server = Server::start(again).await.unwrap();
    let listeners = call(&server, "listeners", json!({})).await.1;
    assert_eq!(listeners.as_array().unwrap().len(), 1);
    assert_eq!(listeners[0]["id"], id);
    server.shutdown().await;
}

#[tokio::test]
async fn needs_tls_beyond_loopback() {
    let mut config = config("lan", "");
    config.api.bind = "0.0.0.0:0".parse().unwrap();
    let err = Server::start(config).await.err().unwrap();
    assert!(err.contains("needs TLS"), "{err}");
}

#[tokio::test]
async fn serves_https_with_the_server_ca() {
    let mut config = config("tls", "");
    config.api.tls = Some(querytap_server::config::Tls {
        self_signed: true,
        ..Default::default()
    });
    let server = Server::start(config).await.unwrap();
    assert!(server.tls);
    let ca = std::fs::read(server.data_dir().join("local-ca.pem")).unwrap();
    let client = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(&ca).unwrap())
        .build()
        .unwrap();
    let url = format!("https://127.0.0.1:{}/v1/listeners", server.addr.port());
    let res = client
        .post(&url)
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert!(
        reqwest::Client::new().post(&url).send().await.is_err(),
        "unknown CA"
    );
    server.shutdown().await;
}

/// A client that trusts the server CA and reaches `querytap.internal` at the server.
fn named_client(server: &Server) -> (reqwest::Client, String) {
    let ca = std::fs::read(server.data_dir().join("local-ca.pem")).unwrap();
    let client = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(&ca).unwrap())
        .resolve("querytap.internal", server.addr)
        .no_proxy()
        .build()
        .unwrap();
    let url = format!(
        "https://querytap.internal:{}/v1/listeners",
        server.addr.port()
    );
    (client, url)
}

fn named_tls_config(name: &str) -> Config {
    let mut config = config(name, "");
    config.api.tls = Some(querytap_server::config::Tls {
        self_signed: true,
        names: vec!["querytap.internal".into(), "10.0.0.5".into()],
        ..Default::default()
    });
    config
}

#[tokio::test]
async fn serves_https_for_its_host_names() {
    let server = Server::start(named_tls_config("tls-names")).await.unwrap();
    let (client, url) = named_client(&server);
    let res = client
        .post(&url)
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    server.shutdown().await;
}

#[tokio::test]
async fn replaces_a_loopback_only_server_ca_when_names_need_it() {
    let config = named_tls_config("tls-old-ca");
    // The CA a server made before 0.7.0, limited to loopback like the desktop app's.
    let old = querytap_core::ca::CaStore::new(
        &config.data_dir,
        std::sync::Arc::new(querytap_core::secrets::Files::new(
            config.data_dir.join("secrets"),
        )),
    )
    .regenerate()
    .unwrap();
    assert!(old.is_loopback_only().unwrap());

    let server = Server::start(config).await.unwrap();
    let pem = std::fs::read_to_string(server.data_dir().join("local-ca.pem")).unwrap();
    assert_ne!(pem, old.cert_pem(), "the CA was replaced");
    let (client, url) = named_client(&server);
    let res = client
        .post(&url)
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    server.shutdown().await;
}

#[tokio::test]
async fn keeps_a_loopback_only_server_ca_without_other_names() {
    let mut config = config("tls-keep-ca", "");
    config.api.tls = Some(querytap_server::config::Tls {
        self_signed: true,
        ..Default::default()
    });
    let old = querytap_core::ca::CaStore::new(
        &config.data_dir,
        std::sync::Arc::new(querytap_core::secrets::Files::new(
            config.data_dir.join("secrets"),
        )),
    )
    .regenerate()
    .unwrap();
    let server = Server::start(config).await.unwrap();
    let pem = std::fs::read_to_string(server.data_dir().join("local-ca.pem")).unwrap();
    assert_eq!(pem, old.cert_pem(), "pinned clients keep working");
    server.shutdown().await;
}

/// A client with the server CA as its root and, optionally, a client certificate.
fn mtls_client(ca: &[u8], identity: Option<&querytap_ca::Identity>) -> reqwest::Client {
    let mut builder = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(ca).unwrap());
    if let Some(identity) = identity {
        builder =
            builder.identity(reqwest::Identity::from_pem(identity.to_pem().as_bytes()).unwrap());
    }
    builder.build().unwrap()
}

/// Opens the server's store with its key, as `querytapd` commands do next to a running server.
fn server_store(server: &Server) -> querytap_store::Store {
    let config =
        querytap_server::Config::parse(&format!("data_dir = {:?}", server.data_dir())).unwrap();
    querytap_server::store_key::open(&config).unwrap()
}

fn issue_cert(server: &Server, name: &str) -> (querytap_ca::Identity, String) {
    let store = server_store(server);
    let out = server.data_dir().join(format!("{name}.p12"));
    let issued = querytap_server::certs::issue(
        server.data_dir(),
        &store,
        name,
        30,
        Some(out.clone()),
        Some("a long enough password".into()),
        1,
    )
    .unwrap();
    let identity =
        querytap_ca::read_pkcs12(&std::fs::read(out).unwrap(), "a long enough password").unwrap();
    (identity, issued.serial)
}

fn mtls_config(name: &str, auth: querytap_server::config::ClientAuth) -> Config {
    let mut config = config(name, "");
    config.api.tls = Some(querytap_server::config::Tls {
        self_signed: true,
        client_auth: auth,
        ..Default::default()
    });
    config
}

#[tokio::test]
async fn required_client_certs_need_a_token_too_and_can_be_revoked() {
    use querytap_server::config::ClientAuth;
    let server = Server::start(mtls_config("mtls", ClientAuth::Required))
        .await
        .unwrap();
    let ca = std::fs::read(server.data_dir().join("local-ca.pem")).unwrap();
    let url = format!("https://127.0.0.1:{}/v1/listeners", server.addr.port());
    let (identity, serial) = issue_cert(&server, "alice laptop");

    let no_cert = mtls_client(&ca, None)
        .post(&url)
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await;
    assert!(no_cert.is_err(), "no certificate fails the handshake");

    let client = mtls_client(&ca, Some(&identity));
    let no_token = client.post(&url).json(&json!({})).send().await.unwrap();
    assert_eq!(
        no_token.status().as_u16(),
        401,
        "a certificate is not a token"
    );
    let both = client
        .post(&url)
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(both.status().as_u16(), 200);

    // Writes are audited with the certificate.
    let (_, made) = {
        let res = client
            .post(format!(
                "https://127.0.0.1:{}/v1/create_token",
                server.addr.port()
            ))
            .bearer_auth(admin(&server))
            .json(&json!({ "name": "ci", "role": "viewer" }))
            .send()
            .await
            .unwrap();
        (res.status(), res.json::<Value>().await.unwrap())
    };
    assert!(made["token"].is_string());
    let log: Value = client
        .post(format!(
            "https://127.0.0.1:{}/v1/audit_log",
            server.addr.port()
        ))
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        log[0]["address"],
        format!("127.0.0.1 (cert alice laptop, serial {serial})")
    );

    let store = server_store(&server);
    querytap_server::certs::revoke(&store, &serial, 2).unwrap();
    // A new client, so no pooled connection hides the check.
    let revoked = mtls_client(&ca, Some(&identity))
        .post(&url)
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await;
    assert!(
        revoked.is_err(),
        "a revoked certificate fails the handshake"
    );
    drop(client);
    server.shutdown().await;
}

#[tokio::test]
async fn optional_client_certs_let_clients_without_one_in() {
    use querytap_server::config::ClientAuth;
    let server = Server::start(mtls_config("mtls-optional", ClientAuth::Optional))
        .await
        .unwrap();
    let ca = std::fs::read(server.data_dir().join("local-ca.pem")).unwrap();
    let url = format!("https://127.0.0.1:{}/v1/listeners", server.addr.port());
    let res = mtls_client(&ca, None)
        .post(&url)
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    // A certificate from another CA still fails.
    let other = querytap_ca::Ca::generate().unwrap();
    let cert = other.issue_client("stranger", 30).unwrap();
    let identity = querytap_ca::Identity {
        chain: vec![cert.cert],
        key: cert.key,
    };
    let res = mtls_client(&ca, Some(&identity))
        .post(&url)
        .bearer_auth(admin(&server))
        .json(&json!({}))
        .send()
        .await;
    assert!(res.is_err());
    server.shutdown().await;
}

#[tokio::test]
async fn admins_delete_captures_and_it_is_audited() {
    let server = Server::start(config("delete", "")).await.unwrap();
    let scope = json!({ "kind": "filter", "filter": { "text": "4111", "untilMs": 1000 } });
    let (status, count) = call(&server, "count_deletable", json!({ "scope": scope })).await;
    assert_eq!(status, 200, "{count}");
    assert_eq!(count, 0);
    let (status, deleted) = call(&server, "delete_captures", json!({ "scope": scope })).await;
    assert_eq!(status, 200, "{deleted}");
    assert_eq!(deleted["queries"], 0);
    let (status, _) = call(&server, "compact_store", json!({})).await;
    assert_eq!(status, 200);
    let (_, made) = call(
        &server,
        "create_token",
        json!({ "name": "ops", "role": "operator" }),
    )
    .await;
    let operator = made["token"].as_str().unwrap();
    for command in ["count_deletable", "delete_captures", "compact_store"] {
        let (status, _) =
            call_as(&server, Some(operator), command, json!({ "scope": scope })).await;
        assert_eq!(status, 403, "{command}");
    }
    let (_, log) = call(&server, "audit_log", json!({})).await;
    let entries = log.as_array().unwrap();
    let delete = entries
        .iter()
        .find(|e| e["action"] == "delete_captures")
        .expect("an audit entry");
    let detail = delete["detail"].as_str().unwrap();
    assert!(!detail.contains("4111"), "{detail}");
    assert!(entries.iter().any(|e| e["action"] == "compact_store"));
    server.shutdown().await;
}

#[tokio::test]
async fn tokens_roles_and_audit_log() {
    let server = Server::start(config("tokens", "")).await.unwrap();
    assert_eq!(call_as(&server, None, "listeners", json!({})).await.0, 401);
    assert_eq!(
        call_as(&server, Some("qtp_nope"), "listeners", json!({}))
            .await
            .0,
        401
    );
    let info: Value = serde_json::from_str(&get(&server, "/v1/info").await.1).unwrap();
    assert!(info.get("caller").is_none());

    let (status, made) = call(
        &server,
        "create_token",
        json!({ "name": "dashboards", "role": "viewer", "expiresDays": 30 }),
    )
    .await;
    assert_eq!(status, 200, "{made}");
    let viewer = made["token"].as_str().unwrap().to_owned();
    assert_eq!(made["record"]["role"], "viewer");
    assert!(made["record"]["expiresAtMs"].is_u64());

    assert_eq!(
        call_as(&server, Some(&viewer), "listeners", json!({}))
            .await
            .0,
        200
    );
    let (status, error) = call_as(&server, Some(&viewer), "tokens", json!({})).await;
    assert_eq!(status, 403);
    assert_eq!(error["error"], "tokens needs the admin role.");
    assert_eq!(
        call(
            &server,
            "create_token",
            json!({ "name": "x", "role": "root" })
        )
        .await
        .0,
        400
    );

    let (_, tokens) = call(&server, "tokens", json!({})).await;
    let names: Vec<_> = tokens
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].clone())
        .collect();
    assert_eq!(names, [json!("initial admin"), json!("dashboards")]);
    assert!(
        !tokens.to_string().contains(&viewer),
        "only hashes are kept"
    );

    let id = made["record"]["id"].clone();
    assert_eq!(
        call(&server, "revoke_token", json!({ "id": id })).await.0,
        200
    );
    assert_eq!(
        call(&server, "revoke_token", json!({ "id": id })).await.0,
        404
    );
    assert_eq!(
        call_as(&server, Some(&viewer), "listeners", json!({}))
            .await
            .0,
        401
    );

    let (_, log) = call(&server, "audit_log", json!({})).await;
    let actions: Vec<_> = log
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].clone())
        .collect();
    assert_eq!(actions, [json!("token.revoke"), json!("token.create")]);
    assert_eq!(log[1]["actor"], "initial admin");
    assert_eq!(log[1]["detail"], "dashboards (viewer)");
    assert_eq!(log[1]["address"], "127.0.0.1");
    server.shutdown().await;
}

#[tokio::test]
async fn rotated_tokens_keep_working_for_the_grace_period() {
    let server = Server::start(config("rotate", "")).await.unwrap();
    let (_, made) = call(
        &server,
        "create_token",
        json!({ "name": "ci", "role": "viewer" }),
    )
    .await;
    let old = made["record"]["id"].clone();
    let old_secret = made["token"].as_str().unwrap().to_owned();
    // No expiry given: the 90 day default applies.
    let expires = made["record"]["expiresAtMs"].as_u64().unwrap();
    let created = made["record"]["createdAtMs"].as_u64().unwrap();
    assert_eq!(expires - created, 90 * 86_400_000);

    let (status, rotated) = call(&server, "rotate_token", json!({ "id": old })).await;
    assert_eq!(status, 200, "{rotated}");
    let new_secret = rotated["token"].as_str().unwrap();
    assert_ne!(new_secret, old_secret);
    assert!(rotated["record"]["oldSecretUntilMs"].is_u64());
    for secret in [old_secret.as_str(), new_secret] {
        let (status, _) = call_as(&server, Some(secret), "listeners", json!({})).await;
        assert_eq!(status, 200);
    }
    let (_, tokens) = call(&server, "tokens", json!({})).await;
    assert_eq!(tokens[1]["lastUsedFrom"], "127.0.0.1");
    assert_eq!(
        call(&server, "rotate_token", json!({ "id": 99 })).await.0,
        400
    );
    let (_, log) = call(&server, "audit_log", json!({})).await;
    assert_eq!(log[0]["action"], "token.rotate");
    assert_eq!(log[0]["detail"], format!("token {old} (ci)"));
    server.shutdown().await;

    // With no grace period the old secret stops at once.
    let server = Server::start(config("rotate-now", "[api.tokens]\nrotate_grace_hours = 0"))
        .await
        .unwrap();
    let (_, made) = call(
        &server,
        "create_token",
        json!({ "name": "ci", "role": "viewer", "expiresDays": 0 }),
    )
    .await;
    assert!(made["record"]["expiresAtMs"].is_null(), "0 means never");
    let old_secret = made["token"].as_str().unwrap().to_owned();
    call(
        &server,
        "rotate_token",
        json!({ "id": made["record"]["id"] }),
    )
    .await;
    let (status, _) = call_as(&server, Some(&old_secret), "listeners", json!({})).await;
    assert_eq!(status, 401);
    server.shutdown().await;
}

#[tokio::test]
async fn max_days_limits_token_expiry() {
    let server = Server::start(config("max-days", "[api.tokens]\nmax_days = 30"))
        .await
        .unwrap();
    for days in [json!(0), json!(31)] {
        let (status, error) = call(
            &server,
            "create_token",
            json!({ "name": "ci", "role": "viewer", "expiresDays": days }),
        )
        .await;
        assert_eq!(status, 400);
        assert_eq!(
            error["error"],
            "Tokens must expire within 30 days on this server."
        );
    }
    let (status, _) = call(
        &server,
        "create_token",
        json!({ "name": "ci", "role": "viewer", "expiresDays": 3 }),
    )
    .await;
    assert_eq!(status, 200);
    let metrics = reqwest::Client::new()
        .get(format!("http://{}/metrics", server.addr))
        .bearer_auth(admin(&server))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(metrics.contains("querytap_token_expiring 1"), "{metrics}");
    let mut socket = events(&server, json!({ "token": admin(&server) })).await;
    let event = next(&mut socket).await;
    assert_eq!(event["type"], "tokens-expiring");
    assert_eq!(event["tokens"][0]["name"], "ci");
    drop(socket);
    server.shutdown().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL in QUERYTAP_TEST_PG"]
async fn captures_postgres_queries() {
    let url = std::env::var("QUERYTAP_TEST_PG").expect("set QUERYTAP_TEST_PG");
    let (server, pg) = postgres_server("postgres", &url, true).await;
    pg.simple_query("select 'querytapd' as marker")
        .await
        .unwrap();
    pg.simple_query("select '4111 1111 1111 1111' as card")
        .await
        .unwrap();

    let found = wait_for(&server, "querytapd").await;
    assert_eq!(found["sql"], "select 'querytapd' as marker");
    let raw = wait_for(&server, "4111 1111").await;
    assert!(raw["sql"].as_str().unwrap().contains("4111 1111 1111 1111"));

    // Metrics count what was stored, and never carry SQL.
    let metrics = reqwest::Client::new()
        .get(format!("http://{}/metrics", server.addr))
        .bearer_auth(admin(&server))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let total = metrics
        .lines()
        .find(|l| l.starts_with("querytap_queries_total{"))
        .unwrap_or_else(|| panic!("{metrics}"));
    let count: u64 = total.rsplit(' ').next().unwrap().parse().unwrap();
    assert!(count >= 2, "{total}");
    assert!(metrics.contains("querytap_query_duration_seconds_bucket{"));
    assert!(!metrics.contains("4111"));

    // Captures keep raw values with masking off. A viewer still sees the card number masked, and can't find it by searching for it.
    let (_, made) = call(
        &server,
        "create_token",
        json!({ "name": "v", "role": "viewer" }),
    )
    .await;
    let viewer = made["token"].as_str().unwrap();
    let search = |text: &str| json!({ "filter": { "text": text } });
    let (_, seen) = call_as(&server, Some(viewer), "queries", search("as card")).await;
    let sql = seen[0]["sql"].as_str().unwrap();
    assert!(!sql.contains("4111 1111 1111 1111"), "{sql}");
    let (_, probe) = call_as(&server, Some(viewer), "queries", search("4111 1111")).await;
    assert_eq!(probe, json!([]));
    // Exports are masked for viewers too, and can't search stored text.
    let export = |text: &str| json!({ "filter": { "text": text }, "format": "csv" });
    let (status, csv) = call_as(&server, Some(viewer), "export_text", export("")).await;
    assert_eq!(status, 200, "{csv}");
    assert!(
        !csv["text"]
            .as_str()
            .unwrap()
            .contains("4111 1111 1111 1111")
    );
    assert_eq!(
        call_as(&server, Some(viewer), "export_text", export("4111"))
            .await
            .0,
        400
    );
    let (_, raw) = call(&server, "export_text", export("4111")).await;
    assert!(
        raw["text"]
            .as_str()
            .unwrap()
            .contains("4111 1111 1111 1111")
    );
    // With a password the export comes back as an AES-256 ZIP, never as text.
    let zipped = json!({
        "filter": { "text": "4111" },
        "format": "csv",
        "password": "correct horse battery",
        "name": "log.csv",
    });
    let (status, reply) = call(&server, "export_text", zipped.clone()).await;
    assert_eq!(status, 200, "{reply}");
    assert!(reply.get("text").is_none(), "{reply}");
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(reply["zip"].as_str().unwrap())
        .unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert!(zip.by_index_decrypt(0, b"not the password").is_err());
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut zip.by_index_decrypt(0, b"correct horse battery").unwrap(),
        &mut text,
    )
    .unwrap();
    assert!(text.contains("4111 1111 1111 1111"));
    let mut short = zipped;
    short["password"] = json!("too short");
    assert_eq!(call(&server, "export_text", short).await.0, 400);

    // Operators run EXPLAIN with a typed login. The audit log never keeps the password.
    let upstream: tokio_postgres::Config = url.parse().unwrap();
    let password = String::from_utf8(upstream.get_password().unwrap_or_default().to_vec()).unwrap();
    let (_, made) = call(
        &server,
        "create_token",
        json!({ "name": "op", "role": "operator" }),
    )
    .await;
    let operator = made["token"].as_str().unwrap();
    let explain = json!({
        "listener": found["listener"], "user": upstream.get_user().unwrap_or("postgres"),
        "database": upstream.get_dbname().unwrap_or("postgres"), "password": password,
        "sql": "select 1", "analyze": false, "confirmWrites": false,
    });
    assert_eq!(
        call_as(&server, Some(viewer), "explain_query", explain.clone())
            .await
            .0,
        403
    );
    let (status, plan) = call_as(&server, Some(operator), "explain_query", explain).await;
    assert_eq!(status, 200, "{plan}");
    assert_eq!(plan["engine"], "postgres");
    let (_, log) = call(&server, "audit_log", json!({})).await;
    assert_eq!(log[0]["action"], "explain_query");
    let detail = log[0]["detail"].as_str().unwrap();
    assert!(
        detail.contains("(hidden)") && !detail.contains(&format!("\"password\":\"{password}\""))
    );

    let mut live = events(&server, json!({ "token": viewer, "after": 0 })).await;
    let replay = next(&mut live).await;
    assert!(
        !replay.to_string().contains("4111 1111 1111 1111"),
        "{replay}"
    );
    server.shutdown().await;
}

#[tokio::test]
#[ignore = "needs MySQL in QUERYTAP_TEST_MYSQL"]
async fn captures_mysql_queries() {
    use mysql_async::prelude::Queryable;
    let url = std::env::var("QUERYTAP_TEST_MYSQL").expect("set QUERYTAP_TEST_MYSQL");
    let upstream = mysql_async::Opts::from_url(&url).unwrap();
    let port = free_port();
    let server = Server::start(config(
        "mysql",
        &format!(
            "[[listener]]\nname = \"my\"\nengine = \"mysql\"\nbind = \"127.0.0.1:{port}\"\nupstream = \"{}:{}\"\ntls_mode = \"off\"",
            upstream.ip_or_hostname(),
            upstream.tcp_port()
        ),
    ))
    .await
    .unwrap();

    let opts = mysql_async::OptsBuilder::from_opts(upstream)
        .ip_or_hostname("127.0.0.1")
        .tcp_port(port)
        .prefer_socket(false);
    let mut conn = mysql_async::Conn::new(opts).await.unwrap();
    conn.query_drop("select 'querytapd' as marker")
        .await
        .unwrap();
    conn.disconnect().await.unwrap();

    let found = wait_for(&server, "querytapd").await;
    assert_eq!(found["sql"], "select 'querytapd' as marker");
    server.shutdown().await;
}

/// The newest stored query whose text contains `text`, once it is stored.
async fn wait_for(server: &Server, text: &str) -> Value {
    for _ in 0..50 {
        let (_, queries) = call(server, "queries", json!({ "filter": { "text": text } })).await;
        if queries.as_array().is_some_and(|q| !q.is_empty()) {
            return queries[0].clone();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no query with {text} was stored");
}

#[tokio::test]
#[ignore = "needs PostgreSQL in QUERYTAP_TEST_PG"]
async fn streams_and_replays_events() {
    let url = std::env::var("QUERYTAP_TEST_PG").expect("set QUERYTAP_TEST_PG");
    let (server, pg) = postgres_server("events", &url, false).await;

    let mut live = events(&server, json!({ "token": admin(&server) })).await;
    pg.simple_query("select 'first event'").await.unwrap();
    let first = next(&mut live).await;
    assert_eq!(first["type"], "queries");
    assert_eq!(first["records"][0]["sql"], "select 'first event'");
    let first_id = first["last"].as_i64().unwrap();

    pg.simple_query("select 'second event'").await.unwrap();
    let second = wait_for(&server, "second event").await;

    // A client that saw only the first query catches up on the second, then gets new ones live.
    let mut late = events(
        &server,
        json!({ "token": admin(&server), "after": first_id }),
    )
    .await;
    let replay = next(&mut late).await;
    assert_eq!(replay["records"].as_array().unwrap().len(), 1);
    assert_eq!(replay["records"][0]["id"], second["id"]);
    pg.simple_query("select 'third event'").await.unwrap();
    let third = next(&mut late).await;
    assert_eq!(third["records"][0]["sql"], "select 'third event'");
    assert!(third["last"].as_i64() > second["id"].as_i64());
    server.shutdown().await;
}

/// A server with one listener in front of the PostgreSQL at `url`, and a client connected
/// through it with the same login.
async fn postgres_server(
    name: &str,
    url: &str,
    masking_off: bool,
) -> (Server, tokio_postgres::Client) {
    postgres_server_with(name, url, masking_off, "").await
}

/// [`postgres_server`] with more config text, such as an `[ask_ai]` table.
async fn postgres_server_with(
    name: &str,
    url: &str,
    masking_off: bool,
    extra: &str,
) -> (Server, tokio_postgres::Client) {
    let upstream: tokio_postgres::Config = url.parse().unwrap();
    let host = match &upstream.get_hosts()[0] {
        tokio_postgres::config::Host::Tcp(h) => h.clone(),
        #[cfg(unix)]
        tokio_postgres::config::Host::Unix(_) => panic!("use a TCP host"),
    };
    let up_port = upstream.get_ports().first().copied().unwrap_or(5432);
    let port = free_port();
    let config = config(
        name,
        &format!(
            "[[listener]]\nname = \"pg\"\nbind = \"127.0.0.1:{port}\"\nupstream = \"{host}:{up_port}\"\ntls_mode = \"off\"\n{extra}"
        ),
    );
    if masking_off {
        std::fs::create_dir_all(&config.data_dir).unwrap();
        let store = querytap_server::store_key::open(&config).unwrap();
        let off = querytap_proxy::MaskConfig {
            mode: querytap_proxy::MaskMode::Off,
            ..Default::default()
        };
        store.set_masking(&off).unwrap();
    }
    let server = Server::start(config).await.unwrap();
    let mut client = tokio_postgres::Config::new();
    client
        .host("127.0.0.1")
        .port(port)
        .user(upstream.get_user().unwrap_or("postgres"))
        .dbname(upstream.get_dbname().unwrap_or("postgres"));
    if let Some(password) = upstream.get_password() {
        client.password(password);
    }
    let (pg, conn) = client.connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    (server, pg)
}

#[tokio::test]
async fn write_commands_follow_roles() {
    let config_port = free_port();
    let server = Server::start(config(
        "writes",
        &format!(
            "[[listener]]\nname = \"orders\"\nbind = \"127.0.0.1:{config_port}\"\nupstream = \"127.0.0.1:1\"\ntls_mode = \"off\""
        ),
    ))
    .await
    .unwrap();
    let token = |role: &'static str| {
        let server = &server;
        async move {
            let (_, made) = call(
                server,
                "create_token",
                json!({ "name": role, "role": role }),
            )
            .await;
            made["token"].as_str().unwrap().to_owned()
        }
    };
    let (operator, viewer) = (token("operator").await, token("viewer").await);

    // Admins add listeners. Operators can't, but they start and stop them.
    let port = free_port();
    let def = json!({
        "id": 0, "name": "api", "engine": "postgres", "bindHost": "127.0.0.1", "bindPort": port,
        "upstreamHost": "127.0.0.1", "upstreamPort": 1, "autoStart": true, "tlsMode": "off",
        "tlsCaFile": "", "tlsClientCert": "", "tlsClientKey": "", "clientTls": "off",
        "clientTlsSource": "local", "clientTlsCert": "", "clientTlsKey": "", "capture": "responses",
    });
    let save = json!({ "def": def });
    assert_eq!(
        call_as(&server, Some(&operator), "save_listener", save.clone())
            .await
            .0,
        403
    );
    let (status, saved) = call(&server, "save_listener", save).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["state"], "running");
    let id = saved["id"].clone();
    let stop = json!({ "id": id });
    assert_eq!(
        call_as(&server, Some(&viewer), "stop_listener", stop.clone())
            .await
            .0,
        403
    );
    assert_eq!(
        call_as(&server, Some(&operator), "stop_listener", stop.clone())
            .await
            .0,
        200
    );
    let (_, listeners) = call(&server, "listeners", json!({})).await;
    let api = listeners
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "api")
        .unwrap();
    assert_eq!(api["state"], "stopped");
    assert_eq!(
        call_as(&server, Some(&operator), "start_listener", stop)
            .await
            .0,
        200
    );

    // The config file owns its listeners.
    let (_, listeners) = call(&server, "listeners", json!({})).await;
    let orders = listeners
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "orders")
        .unwrap();
    let (status, error) = call(&server, "delete_listener", json!({ "id": orders["id"] })).await;
    assert_eq!(status, 400);
    assert!(
        error["error"].as_str().unwrap().contains("config file"),
        "{error}"
    );

    // Operators mute queries. Viewers can't.
    let mute = json!({ "fingerprint": "select $1" });
    assert_eq!(
        call_as(&server, Some(&viewer), "mute_query", mute.clone())
            .await
            .0,
        403
    );
    assert_eq!(
        call_as(&server, Some(&operator), "mute_query", mute)
            .await
            .0,
        200
    );
    let (_, tuning) = call(&server, "tuning", json!({})).await;
    assert_eq!(tuning["muted"], json!(["select $1"]));

    let masking = json!({ "masking": { "mode": "all", "columns": [], "patterns": [] } });
    assert_eq!(
        call_as(&server, Some(&operator), "set_masking", masking.clone())
            .await
            .0,
        403
    );
    assert_eq!(call(&server, "set_masking", masking).await.0, 200);
    let (_, masking) = call(&server, "masking", json!({})).await;
    assert_eq!(masking["mode"], "all");
    assert_eq!(
        call(&server, "delete_listener", json!({ "id": id }))
            .await
            .0,
        200
    );

    let (_, log) = call(&server, "audit_log", json!({})).await;
    let actions: Vec<_> = log
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["actor"].as_str().unwrap().to_owned(),
                e["action"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let has = |actor: &str, action: &str| actions.iter().any(|(a, b)| a == actor && b == action);
    assert!(
        has("initial admin", "save_listener") && has("operator", "stop_listener"),
        "{actions:?}"
    );
    assert!(has("operator", "mute_query") && has("initial admin", "set_masking"));
    assert!(!has("viewer", "mute_query"), "refused calls change nothing");
    server.shutdown().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL in QUERYTAP_TEST_PG"]
async fn asks_ai_with_the_team_key() {
    use axum::routing::post;
    // A stand-in for a local model runner, answering in the OpenAI-compatible shape.
    let prompts = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let seen = prompts.clone();
    let runner = axum::Router::new().route(
        "/v1/chat/completions",
        post(move |axum::Json(body): axum::Json<Value>| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push(body);
                axum::Json(json!({ "choices": [{ "message": { "content": "Add an index." } }] }))
            }
        }),
    );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let runner_url = format!("http://{}/v1", socket.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(socket, runner).await });

    let url = std::env::var("QUERYTAP_TEST_PG").expect("set QUERYTAP_TEST_PG");
    let extra = format!(
        "[ask_ai]\nkind = \"local\"\nbase_url = \"{runner_url}\"\nmodel = \"m\"\ndaily_limit = 1"
    );
    let (server, pg) = postgres_server_with("askai", &url, true, &extra).await;
    pg.simple_query("select '4111 1111 1111 1111' as card")
        .await
        .unwrap();
    let found = wait_for(&server, "as card").await;
    let (_, made) = call(
        &server,
        "create_token",
        json!({ "name": "v", "role": "viewer" }),
    )
    .await;
    let viewer = made["token"].as_str().unwrap();

    let (_, offer) = call_as(&server, Some(viewer), "ask_ai_server", json!({})).await;
    assert_eq!(
        offer,
        json!({ "model": "m", "dailyLimit": 1, "usedToday": 0 })
    );
    let request = json!({ "request": { "queryId": found["id"] } });
    let (status, prompt) = call_as(&server, Some(viewer), "ask_ai_preview", request.clone()).await;
    assert_eq!(status, 200, "{prompt}");
    assert!(
        !prompt["user"]
            .as_str()
            .unwrap()
            .contains("4111 1111 1111 1111"),
        "masked for viewers"
    );
    // A window of the timeline is masked for viewers too. Replay results need an operator.
    let now = found["startedAtMs"].as_u64().unwrap();
    let window = json!({ "request": { "topic": {
        "kind": "timeline", "fromMs": now - 60_000, "untilMs": now + 60_000
    } } });
    let (status, about) = call_as(&server, Some(viewer), "ask_ai_preview", window).await;
    assert_eq!(status, 200, "{about}");
    let text = about["user"].as_str().unwrap();
    assert!(
        text.contains("as card") && !text.contains("4111 1111 1111 1111"),
        "{text}"
    );
    let replay = json!({ "request": { "topic": { "kind": "replay" } } });
    assert_eq!(
        call_as(&server, Some(viewer), "ask_ai_preview", replay)
            .await
            .0,
        403
    );

    let (status, answer) = call_as(&server, Some(viewer), "ask_ai", request.clone()).await;
    assert_eq!((status, answer), (200, json!("Add an index.")));
    let sent = prompts.lock().unwrap()[0].clone();
    assert!(!sent.to_string().contains("4111 1111 1111 1111"));
    // The preview showed the body the provider got.
    assert_eq!(sent.to_string(), prompt["body"].as_str().unwrap());
    let (status, limit) = call_as(&server, Some(viewer), "ask_ai", request).await;
    assert_eq!(status, 429, "{limit}");
    server.shutdown().await;
}

#[tokio::test]
async fn serves_read_only_mcp_with_a_token() {
    let server = Server::start(config("mcp", "")).await.unwrap();
    let url = format!("http://{}/v1/mcp", server.addr);
    let http = reqwest::Client::new();
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    assert_eq!(
        http.post(&url).json(&list).send().await.unwrap().status(),
        401
    );

    let (_, made) = call(
        &server,
        "create_token",
        json!({ "name": "assistant", "role": "viewer" }),
    )
    .await;
    let viewer = made["token"].as_str().unwrap().to_owned();
    let reply: Value = http
        .post(&url)
        .bearer_auth(&viewer)
        .json(&list)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        reply["result"]["tools"].as_array().unwrap().len(),
        10,
        "{reply}"
    );

    let discover = json!({
        "jsonrpc": "2.0", "id": 2, "method": "server/discover",
        "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } },
    });
    let reply: Value = http
        .post(&url)
        .bearer_auth(&viewer)
        .json(&discover)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        reply["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "querytapd"
    );

    let tool = json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "list_listeners", "arguments": {} },
    });
    let reply: Value = http
        .post(&url)
        .bearer_auth(&viewer)
        .json(&tool)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");

    // Tool calls go in the audit log, under the caller's name.
    let (_, log) = call(&server, "audit_log", json!({})).await;
    let entry = log
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "mcp.call")
        .unwrap_or_else(|| panic!("{log}"));
    assert_eq!(entry["actor"], "assistant");
    assert_eq!(entry["detail"], "list_listeners");
    server.shutdown().await;

    // An admin can turn it off.
    let mut off = config("mcp-off", "");
    off.api.mcp = false;
    let server = Server::start(off).await.unwrap();
    let admin = admin(&server);
    let url = format!("http://{}/v1/mcp", server.addr);
    let status = http
        .post(&url)
        .bearer_auth(&admin)
        .json(&list)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 404);
    server.shutdown().await;
}

#[tokio::test]
async fn serves_metrics_with_a_token_or_in_public() {
    let port = free_port();
    let listener = format!(
        "[[listener]]\nname = \"orders\"\nbind = \"127.0.0.1:{port}\"\nupstream = \"127.0.0.1:1\"\ntls_mode = \"off\""
    );
    let server = Server::start(config("metrics", &listener)).await.unwrap();
    assert_eq!(get(&server, "/metrics").await.0, 401);
    let (_, made) = call(
        &server,
        "create_token",
        json!({ "name": "prometheus", "role": "viewer" }),
    )
    .await;
    let res = reqwest::Client::new()
        .get(format!("http://{}/metrics", server.addr))
        .bearer_auth(made["token"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(
        res.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/plain; version=0.0.4")
    );
    let text = res.text().await.unwrap();
    assert!(
        text.contains(&format!(
            "querytap_build_info{{version=\"{}\"}} 1",
            env!("CARGO_PKG_VERSION")
        )),
        "{text}"
    );
    assert!(
        text.contains("querytap_listener_up{listener=\"orders\",engine=\"postgres\"} 1"),
        "{text}"
    );
    assert!(text.contains("querytap_dropped_events_total 0"), "{text}");
    server.shutdown().await;

    let mut public = config("metrics-public", "");
    public.metrics.public = true;
    let server = Server::start(public).await.unwrap();
    let (status, text) = get(&server, "/metrics").await;
    assert_eq!(status, 200);
    assert!(text.contains("querytap_event_clients 0"), "{text}");
    server.shutdown().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL in QUERYTAP_TEST_PG"]
async fn operators_replay_captures_and_each_run_is_audited() {
    let url = std::env::var("QUERYTAP_TEST_PG").expect("set QUERYTAP_TEST_PG");
    let upstream: tokio_postgres::Config = url.parse().unwrap();
    let (server, pg) = postgres_server("replay", &url, true).await;
    for i in 0..5 {
        pg.query("select $1::int + 1 as replayed", &[&i])
            .await
            .unwrap();
    }
    let captured = wait_for(&server, "as replayed").await;
    let listener = captured["listener"].clone();
    let token = |role: &'static str| {
        let server = &server;
        async move {
            let (_, made) = call(
                server,
                "create_token",
                json!({ "name": role, "role": role }),
            )
            .await;
            made["token"].as_str().unwrap().to_owned()
        }
    };
    let (operator, viewer) = (token("operator").await, token("viewer").await);
    let request = json!({
        "listener": listener,
        "text": "as replayed",
        "user": upstream.get_user().unwrap(),
        "database": upstream.get_dbname().unwrap_or("postgres"),
        "pace": "fast",
    });
    let password = String::from_utf8(upstream.get_password().unwrap_or_default().to_vec()).unwrap();
    let start = json!({ "request": request, "password": password });

    // Viewers can't start, preview or watch a replay.
    for (command, args) in [
        ("replay_start", start.clone()),
        ("replay_preview", json!({ "request": request })),
        ("replay_status", json!({})),
        ("replay_cancel", json!({})),
    ] {
        assert_eq!(
            call_as(&server, Some(&viewer), command, args).await.0,
            403,
            "{command}"
        );
    }

    let (status, preview) = call_as(
        &server,
        Some(&operator),
        "replay_preview",
        json!({ "request": request }),
    )
    .await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["statements"], 5);

    let mut live = events(&server, json!({ "token": operator })).await;
    let (status, body) = call_as(&server, Some(&operator), "replay_start", start).await;
    assert_eq!(status, 200, "{body}");
    let done = loop {
        let event = next(&mut live).await;
        if event["type"] == "replay" && event["status"]["running"] == false {
            break event["status"].clone();
        }
    };
    assert_eq!(done["error"], Value::Null, "{done}");
    assert_eq!(done["report"]["replayed"], 5, "{done}");
    assert_eq!(done["startedBy"], "operator");
    assert!(
        done["target"].as_str().unwrap().starts_with("pg ("),
        "{done}"
    );
    let (_, status) = call_as(&server, Some(&operator), "replay_status", json!({})).await;
    assert_eq!(status["report"]["replayed"], 5);

    let (_, log) = call(&server, "audit_log", json!({})).await;
    let entry = log
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "replay_start")
        .expect("the replay is in the audit log");
    assert_eq!(entry["actor"], "operator");
    let detail = entry["detail"].as_str().unwrap();
    assert!(detail.contains("\"target\":\"pg ("), "{detail}");
    assert!(detail.contains("(hidden)"), "{detail}");
    server.shutdown().await;
}

#[tokio::test]
async fn tells_older_apps_to_update_for_sql_server_listeners() {
    let port = free_port();
    let server = Server::start(config(
        "older-app",
        &format!(
            "[[listener]]\nname = \"shop\"\nengine = \"sqlserver\"\nbind = \"127.0.0.1:{port}\"\nupstream = \"127.0.0.1:1\""
        ),
    ))
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let listener = async |headers: &[(&str, &str)]| -> Value {
        let mut req = http
            .post(format!("http://{}/v1/listeners", server.addr))
            .bearer_auth(admin(&server))
            .json(&json!({}));
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let list: Value = req.send().await.unwrap().json().await.unwrap();
        list[0].clone()
    };

    let app = ("user-agent", "QueryTap/0.7.0");
    let old = listener(&[app]).await;
    assert_eq!(old["engine"], "sqlserver");
    assert_eq!(old["state"], "running");
    assert_eq!(old["clientTls"], "allow");
    assert_eq!(
        old["error"],
        "This app is too old for sqlserver listeners. Update QueryTap on this computer."
    );
    let new = listener(&[app, ("querytap-engines", "postgres,mysql,sqlserver")]).await;
    assert_eq!(new["error"], Value::Null);
    assert_eq!(listener(&[]).await["error"], Value::Null);
    server.shutdown().await;
}
