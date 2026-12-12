//! Run with `--ignored`. Needs a Postgres that only accepts TLS connections. Set `QUERYTAP_TEST_PG_TLS` to
//! `postgres://user:password@localhost:port/db` and `QUERYTAP_TEST_PG_CA` to the CA file that
//! signed its certificate, which must be valid for `localhost` only.

use std::path::PathBuf;

use querytap_proxy::{Listener, ListenerConfig, TlsConfig, TlsMode, channel};

fn target() -> (String, u16, String, PathBuf) {
    let url = std::env::var("QUERYTAP_TEST_PG_TLS").expect("QUERYTAP_TEST_PG_TLS");
    let ca = std::env::var("QUERYTAP_TEST_PG_CA").expect("QUERYTAP_TEST_PG_CA");
    let rest = url.strip_prefix("postgres://").unwrap();
    let (auth, rest) = rest.split_once('@').unwrap();
    let (host, port) = rest.split_once('/').unwrap().0.rsplit_once(':').unwrap();
    (
        host.into(),
        port.parse().unwrap(),
        auth.replace(':', " password="),
        ca.into(),
    )
}

/// Connects through a listener and returns the error message, or `None` when it worked.
async fn connect(host: Option<&str>, tls: TlsConfig) -> Option<String> {
    let (upstream_host, port, auth, _) = target();
    let (sink, _events) = channel(16);
    let config = ListenerConfig {
        id: 1,
        engine: querytap_proxy::Engine::Postgres,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: format!("{}:{port}", host.unwrap_or(&upstream_host)),
        tls,
        client_tls: None,
        waiting_after: None,
        capture: Default::default(),
    };
    let listener = Listener::start(config, sink).await.unwrap();
    let conf = format!(
        "host=127.0.0.1 port={} user={auth} dbname=postgres",
        listener.local_addr().port()
    );
    let result = tokio_postgres::connect(&conf, tokio_postgres::NoTls).await;
    match result {
        Ok((client, conn)) => {
            tokio::spawn(conn);
            let row = client.query_one("select 1::int4", &[]).await.unwrap();
            assert_eq!(row.get::<_, i32>(0), 1);
            None
        }
        Err(e) => Some(
            e.as_db_error()
                .map_or(e.to_string(), |d| d.message().into()),
        ),
    }
}

fn mode(mode: TlsMode) -> TlsConfig {
    TlsConfig {
        mode,
        ..Default::default()
    }
}

fn with_ca() -> TlsConfig {
    TlsConfig {
        ca_file: Some(target().3),
        ..Default::default()
    }
}

#[tokio::test]
#[ignore]
async fn verifies_the_certificate_with_a_ca_bundle() {
    assert_eq!(connect(None, with_ca()).await, None);
}

#[tokio::test]
#[ignore]
async fn rejects_an_untrusted_certificate() {
    let err = connect(None, mode(TlsMode::Verify)).await.unwrap();
    assert!(err.contains("not signed by a trusted CA"), "{err}");
}

#[tokio::test]
#[ignore]
async fn rejects_a_host_name_mismatch() {
    let err = connect(Some("127.0.0.1"), with_ca()).await.unwrap();
    assert!(
        err.contains("does not match the upstream host name"),
        "{err}"
    );
}

#[tokio::test]
#[ignore]
async fn no_verify_accepts_any_certificate() {
    assert_eq!(connect(None, mode(TlsMode::NoVerify)).await, None);
    assert_eq!(
        connect(Some("127.0.0.1"), mode(TlsMode::NoVerify)).await,
        None
    );
}

#[tokio::test]
#[ignore]
async fn plain_connections_are_refused_by_a_tls_only_server() {
    assert!(connect(None, mode(TlsMode::Off)).await.is_some());
}

#[tokio::test]
async fn reports_a_missing_ca_file_when_the_listener_starts() {
    let (sink, _events) = channel(1);
    let config = ListenerConfig {
        id: 1,
        engine: querytap_proxy::Engine::Postgres,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: "localhost:5432".into(),
        capture: Default::default(),
        tls: TlsConfig {
            ca_file: Some("/nonexistent/ca.pem".into()),
            ..Default::default()
        },
        client_tls: None,
        waiting_after: None,
    };
    let err = Listener::start(config, sink).await.unwrap_err();
    assert!(err.to_string().contains("/nonexistent/ca.pem"), "{err}");
}
