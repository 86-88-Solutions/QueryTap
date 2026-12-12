//! TLS on MySQL listeners, against real MySQL and MariaDB servers that accept TLS. Run with
//! `QUERYTAP_TEST_MYSQL` and/or `QUERYTAP_TEST_MARIADB` set (see `tests/mysql.rs`), then
//! `cargo test -p querytap-proxy --test mysql_tls -- --ignored`.

use std::time::Duration;

use mysql_async::prelude::*;
use mysql_async::{Opts, OptsBuilder, SslOpts};
use querytap_ca::Ca;
use querytap_proxy::{
    ClientTls, ClientTlsMode, Engine, Event, Listener, ListenerConfig, TlsConfig, TlsMode, channel,
};

fn servers() -> Vec<(&'static str, Opts)> {
    let found: Vec<_> = ["QUERYTAP_TEST_MYSQL", "QUERYTAP_TEST_MARIADB"]
        .into_iter()
        .filter_map(|var| {
            let url = std::env::var(var).ok()?;
            Some((var, Opts::from_url(&url).expect("mysql:// URL")))
        })
        .collect();
    assert!(
        !found.is_empty(),
        "set QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB to mysql://user:password@host:port/"
    );
    found
}

struct Proxy {
    listener: Listener,
    events: tokio::sync::mpsc::Receiver<Event>,
}

async fn start(upstream: &Opts, tls: TlsMode, client: ClientTlsMode) -> Proxy {
    // mysql_async's TLS uses the process default provider. A workspace build turns on more than
    // one rustls provider, so pick one here.
    #[allow(deprecated)] // only the post-quantum groups are missing, as in src/tls.rs
    let _ = rustls::crypto::ring::default_provider().install_default();
    let leaf = Ca::generate().unwrap().issue_loopback().unwrap();
    let config = ListenerConfig {
        id: 1,
        engine: Engine::MySql,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: format!("{}:{}", upstream.ip_or_hostname(), upstream.tcp_port()),
        capture: Default::default(),
        tls: TlsConfig {
            mode: tls,
            ..TlsConfig::default()
        },
        client_tls: Some(ClientTls::new(client, leaf.cert, leaf.key).unwrap()),
        waiting_after: None,
    };
    let (sink, events) = channel(256);
    Proxy {
        listener: Listener::start(config, sink).await.unwrap(),
        events,
    }
}

impl Proxy {
    fn opts(&self, base: &Opts, tls: bool, user: Option<(&str, &str)>) -> Opts {
        let mut b = OptsBuilder::from_opts(base.clone())
            .ip_or_hostname("127.0.0.1")
            .tcp_port(self.listener.local_addr().port())
            .prefer_socket(false);
        if let Some((user, password)) = user {
            b = b.user(Some(user)).pass(Some(password));
        }
        if tls {
            b = b.ssl_opts(
                SslOpts::default()
                    .with_danger_accept_invalid_certs(true)
                    .with_danger_skip_domain_validation(true),
            );
        }
        b.into()
    }

    async fn select(&self, opts: Opts) -> Result<i64, mysql_async::Error> {
        let mut conn = mysql_async::Conn::new(opts).await?;
        let n: Option<i64> = conn.query_first("select 40 + 2").await?;
        conn.disconnect().await?;
        Ok(n.unwrap_or_default())
    }

    async fn captured(&mut self, sql: &str) -> bool {
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                Some(event) = self.events.recv() => {
                    if matches!(&event, Event::Query(q) if &*q.sql == sql) {
                        return true;
                    }
                }
                () = &mut deadline => return false,
            }
        }
    }
}

/// A user that logs in with `caching_sha2_password` on MySQL, with its password cache cleared
/// so the next login needs full authentication. `None` on MariaDB, which lacks the plugin.
/// Each test passes its own `name`, since the tests run at the same time.
async fn sha2_user(upstream: &Opts, name: &'static str) -> Option<(&'static str, &'static str)> {
    let mut conn = mysql_async::Conn::new(upstream.clone()).await.unwrap();
    let version: String = conn.query_first("select version()").await.unwrap().unwrap();
    if version.contains("MariaDB") {
        conn.disconnect().await.unwrap();
        return None;
    }
    conn.query_drop(format!("drop user if exists {name}"))
        .await
        .unwrap();
    conn.query_drop(format!(
        "create user {name} identified with caching_sha2_password by 'Secret-123'"
    ))
    .await
    .unwrap();
    conn.query_drop("flush privileges").await.unwrap();
    conn.disconnect().await.unwrap();
    Some((name, "Secret-123"))
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn upstream_tls_with_a_plain_client() {
    for (name, upstream) in servers() {
        let mut proxy = start(&upstream, TlsMode::NoVerify, ClientTlsMode::Off).await;
        let user = sha2_user(&upstream, "qt_sha2_upstream").await;
        let n = proxy.select(proxy.opts(&upstream, false, user)).await;
        assert_eq!(n.unwrap(), 42, "{name}");
        assert!(proxy.captured("select 40 + 2").await, "{name}");
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn client_tls_with_a_plain_upstream() {
    for (name, upstream) in servers() {
        let mut proxy = start(&upstream, TlsMode::Off, ClientTlsMode::Allow).await;
        // Full caching_sha2_password authentication: the client sends its password in clear
        // over TLS and the proxy encrypts it for the plain server connection.
        let user = sha2_user(&upstream, "qt_sha2_client").await;
        let n = proxy.select(proxy.opts(&upstream, true, user)).await;
        assert_eq!(n.unwrap(), 42, "{name}");
        assert!(proxy.captured("select 40 + 2").await, "{name}");
        // A plain client still works on an "allow" listener.
        assert_eq!(
            proxy
                .select(proxy.opts(&upstream, false, None))
                .await
                .unwrap(),
            42
        );
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn tls_on_both_sides() {
    for (name, upstream) in servers() {
        let mut proxy = start(&upstream, TlsMode::NoVerify, ClientTlsMode::Require).await;
        let user = sha2_user(&upstream, "qt_sha2_both").await;
        let n = proxy.select(proxy.opts(&upstream, true, user)).await;
        assert_eq!(n.unwrap(), 42, "{name}");
        assert!(proxy.captured("select 40 + 2").await, "{name}");
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn require_refuses_plain_clients() {
    for (name, upstream) in servers() {
        let proxy = start(&upstream, TlsMode::Off, ClientTlsMode::Require).await;
        let err = proxy
            .select(proxy.opts(&upstream, false, None))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("requires TLS"), "{name}: {err}");
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB"]
async fn untrusted_server_certificate_is_reported_to_the_client() {
    for (name, upstream) in servers() {
        // The test servers use self-signed certificates, which full verification refuses.
        let proxy = start(&upstream, TlsMode::Verify, ClientTlsMode::Off).await;
        let err = proxy
            .select(proxy.opts(&upstream, false, None))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("QueryTap could not start TLS with the server"),
            "{name}: {err}"
        );
    }
}
