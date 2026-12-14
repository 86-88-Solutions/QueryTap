//! Starts querytapd in-process. The last tests need PostgreSQL (`QUERYTAP_TEST_PG`) and MySQL
//! (`QUERYTAP_TEST_MYSQL`), run with `--ignored`.

use std::path::PathBuf;
use std::time::Duration;

use querytap_server::{Config, Server};
use serde_json::{Value, json};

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

async fn call(server: &Server, command: &str, args: Value) -> (u16, Value) {
    let res = reqwest::Client::new()
        .post(format!("http://{}/v1/{command}", server.addr))
        .json(&args)
        .send()
        .await
        .unwrap();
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
    let server = Server::start(config).await.unwrap();

    assert_eq!(get(&server, "/healthz").await, (200, "ok".into()));
    assert_eq!(get(&server, "/readyz").await.0, 200);
    let info: Value = serde_json::from_str(&get(&server, "/v1/info").await.1).unwrap();
    assert_eq!(info["apiVersion"], 1);
    assert_eq!(info["engines"], json!(["postgres", "mysql"]));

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
    let (status, view) = call(&server, "auto_explain", json!({ "listener": 1 })).await;
    assert_eq!((status, &view["hasPassword"]), (200, &json!(false)));

    let (status, error) = call(&server, "queries", json!({ "filter": 3 })).await;
    assert_eq!(status, 400);
    assert!(error["error"].as_str().unwrap().starts_with("filter:"));
    assert_eq!(call(&server, "drop_everything", json!({})).await.0, 404);

    server.shutdown().await;
    let backup = dir.join("copy.db");
    querytap_server::backup(&dir, &backup).unwrap();
    assert!(backup.exists());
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
async fn refuses_an_api_beyond_loopback() {
    let mut config = config("lan", "");
    config.api.bind = "0.0.0.0:0".parse().unwrap();
    let err = Server::start(config).await.err().unwrap();
    assert!(err.contains("loopback"), "{err}");
}

#[tokio::test]
#[ignore = "needs PostgreSQL in QUERYTAP_TEST_PG"]
async fn captures_postgres_queries() {
    let url = std::env::var("QUERYTAP_TEST_PG").expect("set QUERYTAP_TEST_PG");
    let upstream: tokio_postgres::Config = url.parse().unwrap();
    let host = match &upstream.get_hosts()[0] {
        tokio_postgres::config::Host::Tcp(h) => h.clone(),
        #[cfg(unix)]
        tokio_postgres::config::Host::Unix(_) => panic!("use a TCP host"),
    };
    let up_port = upstream.get_ports().first().copied().unwrap_or(5432);
    let port = free_port();
    let server = Server::start(config(
        "postgres",
        &format!(
            "[[listener]]\nname = \"pg\"\nbind = \"127.0.0.1:{port}\"\nupstream = \"{host}:{up_port}\"\ntls_mode = \"off\""
        ),
    ))
    .await
    .unwrap();

    // Same login, through the listener.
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
    pg.simple_query("select 'querytapd' as marker")
        .await
        .unwrap();

    let mut found = Value::Null;
    for _ in 0..50 {
        let (_, queries) = call(
            &server,
            "queries",
            json!({ "filter": { "text": "querytapd" } }),
        )
        .await;
        if queries.as_array().is_some_and(|q| !q.is_empty()) {
            found = queries[0].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(found["sql"], "select 'querytapd' as marker");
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

    let mut found = Value::Null;
    for _ in 0..50 {
        let (_, queries) = call(
            &server,
            "queries",
            json!({ "filter": { "text": "querytapd" } }),
        )
        .await;
        if queries.as_array().is_some_and(|q| !q.is_empty()) {
            found = queries[0].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(found["sql"], "select 'querytapd' as marker");
    server.shutdown().await;
}
