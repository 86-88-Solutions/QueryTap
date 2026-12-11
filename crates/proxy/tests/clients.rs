//! Real client libraries talking to PostgreSQL through the proxy. Needs psql, Node.js with
//! `npm ci` run in tests/clients, Python with psycopg, and Java with the pgJDBC jar in
//! `QUERYTAP_PGJDBC_JAR`.

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use querytap_proxy::{ClientTls, ClientTlsMode, QueryEvent};

/// Starts a proxy that requires TLS and writes its CA certificate to a file. Returns the path.
async fn tls_proxy() -> (common::Proxy, String) {
    let ca = querytap_ca::Ca::generate().unwrap();
    let leaf = ca.issue_loopback().unwrap();
    let tls = ClientTls::new(ClientTlsMode::Require, leaf.cert, leaf.key).unwrap();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = format!(
        "querytap-test-ca-{}-{}.pem",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, ca.cert_pem()).unwrap();
    (
        common::start_with(1024, Default::default(), Some(tls)).await,
        path.display().to_string(),
    )
}

async fn run(program: &str, args: &[&str], sql: &str) -> QueryEvent {
    run_with(program, args, sql, false).await
}

/// With `tls`, the client must verify QueryTap's certificate against the local CA.
async fn run_with(program: &str, args: &[&str], sql: &str, tls: bool) -> QueryEvent {
    let (mut proxy, ca) = if tls {
        tls_proxy().await
    } else {
        (common::start(1024).await, String::new())
    };
    let u = proxy.upstream.clone();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clients");
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(&dir)
        .env("QT_URL", proxy.url())
        .env("QT_CA", &ca)
        .env("QT_PORT", proxy.port().to_string())
        .env("QT_USER", &u.user)
        .env("QT_PASSWORD", &u.password)
        .env("QT_DB", &u.database);
    let output = tokio::task::spawn_blocking(move || command.output())
        .await
        .unwrap()
        .unwrap_or_else(|e| panic!("could not run {program}: {e}"));
    assert!(
        output.status.success(),
        "{program} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    proxy.query(sql).await
}

fn assert_answer(q: &QueryEvent) {
    assert_eq!(q.rows, Some(1));
    assert!(q.error.is_none());
    assert!(
        matches!(q.params.as_slice(), [Some(p)] if p == "41"),
        "{:?}",
        q.params
    );
}

#[tokio::test]
#[ignore = "needs PostgreSQL and psql"]
async fn psql() {
    let mut proxy = common::start(1024).await;
    let url = proxy.url();
    let output = tokio::task::spawn_blocking(move || {
        Command::new("psql")
            .args([url.as_str(), "-Atc", "select 40 + 2"])
            .output()
    })
    .await
    .unwrap()
    .expect("could not run psql");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "42");
    assert_eq!(proxy.query("select 40 + 2").await.rows, Some(1));
}

#[tokio::test]
#[ignore = "needs PostgreSQL and Node.js"]
async fn node_postgres() {
    let q = run("node", &["node.mjs"], "select $1::int + 1 as answer").await;
    assert_answer(&q);
}

#[tokio::test]
#[ignore = "needs PostgreSQL and Python"]
async fn psycopg() {
    let q = run(
        "python3",
        &["psycopg_client.py"],
        "select $1::int + 1 as answer",
    )
    .await;
    assert_answer(&q);
}

#[tokio::test]
#[ignore = "needs PostgreSQL and Java"]
async fn jdbc() {
    let jar = std::env::var("QUERYTAP_PGJDBC_JAR").expect("set QUERYTAP_PGJDBC_JAR");
    let q = run(
        "java",
        &["-cp", &jar, "Jdbc.java"],
        "select $1::int + 1 as answer",
    )
    .await;
    assert_answer(&q);
}

#[tokio::test]
#[ignore = "needs PostgreSQL and psql"]
async fn psql_over_tls() {
    let (mut proxy, ca) = tls_proxy().await;
    let url = proxy.url();
    for mode in [
        "sslmode=require".to_string(),
        format!("sslmode=verify-full&sslrootcert={ca}"),
    ] {
        let url = format!("{url}?{mode}");
        let output = tokio::task::spawn_blocking(move || {
            Command::new("psql")
                .args([url.as_str(), "-Atc", "select 40 + 2"])
                .output()
        })
        .await
        .unwrap()
        .expect("could not run psql");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "42",
            "{mode}: {stderr}"
        );
    }
    assert_eq!(proxy.query("select 40 + 2").await.rows, Some(1));
}

#[tokio::test]
#[ignore = "needs PostgreSQL and Node.js"]
async fn node_postgres_over_tls() {
    let q = run_with("node", &["node.mjs"], "select $1::int + 1 as answer", true).await;
    assert_answer(&q);
}

#[tokio::test]
#[ignore = "needs PostgreSQL and Python"]
async fn psycopg_over_tls() {
    let q = run_with(
        "python3",
        &["psycopg_client.py"],
        "select $1::int + 1 as answer",
        true,
    )
    .await;
    assert_answer(&q);
}

#[tokio::test]
#[ignore = "needs PostgreSQL and Java"]
async fn jdbc_over_tls() {
    let jar = std::env::var("QUERYTAP_PGJDBC_JAR").expect("set QUERYTAP_PGJDBC_JAR");
    let q = run_with(
        "java",
        &["-cp", &jar, "Jdbc.java"],
        "select $1::int + 1 as answer",
        true,
    )
    .await;
    assert_answer(&q);
}
