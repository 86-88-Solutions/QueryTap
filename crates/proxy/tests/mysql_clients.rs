//! Real client libraries talking to MySQL and MariaDB through the proxy, with and without TLS
//! between the client and QueryTap. Needs `QUERYTAP_TEST_MYSQL` and/or `QUERYTAP_TEST_MARIADB`
//! (see `tests/mysql.rs`), the mysql command-line client, Node.js with `npm ci` run in
//! tests/clients, Python with PyMySQL (`pip install "PyMySQL[rsa]"`), and Java with the
//! Connector/J jar in `QUERYTAP_CONNECTORJ_JAR`.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use mysql_async::Opts;
use querytap_ca::Ca;
use querytap_proxy::{
    ClientTls, ClientTlsMode, Engine, Event, Listener, ListenerConfig, QueryEvent, TlsConfig,
    TlsMode, channel,
};
use tokio::sync::mpsc::Receiver;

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
    events: Receiver<Event>,
    /// The local CA's certificate file when the listener requires TLS, else empty.
    ca: String,
}

/// A MySQL listener in front of `upstream`. With `tls`, clients must use TLS and can verify
/// QueryTap's certificate against the CA file in `Proxy::ca`.
async fn start(upstream: &Opts, tls: bool) -> Proxy {
    let (client_tls, ca) = if tls {
        let ca = Ca::generate().unwrap();
        let leaf = ca.issue_loopback().unwrap();
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "querytap-mysql-ca-{}-{}.pem",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, ca.cert_pem()).unwrap();
        (
            Some(ClientTls::new(ClientTlsMode::Require, leaf.cert, leaf.key).unwrap()),
            path.display().to_string(),
        )
    } else {
        (None, String::new())
    };
    let config = ListenerConfig {
        id: 1,
        engine: Engine::MySql,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: format!("{}:{}", upstream.ip_or_hostname(), upstream.tcp_port()),
        capture: Default::default(),
        tls: TlsConfig {
            mode: TlsMode::Off,
            ..TlsConfig::default()
        },
        client_tls,
        waiting_after: None,
    };
    let (sink, events) = channel(1024);
    Proxy {
        listener: Listener::start(config, sink).await.unwrap(),
        events,
        ca,
    }
}

impl Proxy {
    fn port(&self) -> u16 {
        self.listener.local_addr().port()
    }

    /// The first captured query that `matches`, within five seconds.
    async fn query(&mut self, matches: impl Fn(&QueryEvent) -> bool) -> Option<QueryEvent> {
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                Some(event) = self.events.recv() => {
                    if let Event::Query(q) = event
                        && matches(&q)
                    {
                        return Some(q);
                    }
                }
                () = &mut deadline => return None,
            }
        }
    }
}

/// Runs `program` in tests/clients against the proxy and fails with its output if it fails.
async fn run(proxy: &Proxy, upstream: &Opts, program: &str, args: &[String]) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clients");
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(&dir)
        .env("QT_PORT", proxy.port().to_string())
        .env("QT_USER", upstream.user().unwrap_or("root"))
        .env("QT_PASSWORD", upstream.pass().unwrap_or_default())
        .env("MYSQL_PWD", upstream.pass().unwrap_or_default())
        .env("QT_CA", &proxy.ca);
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
}

/// A prepared `select ? + 1` with 41 bound, as mysql2 and Connector/J send it.
fn prepared_answer(q: &QueryEvent) -> bool {
    &*q.sql == "select ? + 1 as answer" && q.error.is_none()
}

fn assert_prepared(name: &str, q: Option<QueryEvent>) {
    let q = q.unwrap_or_else(|| panic!("{name}: the prepared query was not captured"));
    assert_eq!(q.rows, Some(1), "{name}");
    assert_eq!(q.params, [Some("41".to_owned())], "{name}");
}

#[tokio::test]
#[ignore = "needs MySQL or MariaDB and the mysql client"]
async fn mysql_cli() {
    for (name, upstream) in servers() {
        for tls in [false, true] {
            let mut proxy = start(&upstream, tls).await;
            let mut args = vec![
                "-h127.0.0.1".to_owned(),
                format!("-P{}", proxy.port()),
                format!("-u{}", upstream.user().unwrap_or("root")),
                // Plain connections fetch the server's RSA key for caching_sha2_password.
                "--get-server-public-key".to_owned(),
                "-Ne".to_owned(),
                "select 40 + 2 as answer".to_owned(),
            ];
            if tls {
                args.extend([
                    "--ssl-mode=VERIFY_CA".to_owned(),
                    format!("--ssl-ca={}", proxy.ca),
                ]);
            } else {
                args.push("--ssl-mode=DISABLED".to_owned());
            }
            run(&proxy, &upstream, "mysql", &args).await;
            let q = proxy
                .query(|q| q.sql.starts_with("select 40 + 2"))
                .await
                .unwrap_or_else(|| panic!("{name} tls={tls}: not captured"));
            assert_eq!(q.rows, Some(1), "{name} tls={tls}");
        }
    }
}

#[tokio::test]
#[ignore = "needs MySQL or MariaDB and Node.js"]
async fn mysql2() {
    for (name, upstream) in servers() {
        for tls in [false, true] {
            let mut proxy = start(&upstream, tls).await;
            run(&proxy, &upstream, "node", &["mysql2.mjs".to_owned()]).await;
            let label = format!("{name} tls={tls}");
            assert_prepared(&label, proxy.query(prepared_answer).await);
        }
    }
}

#[tokio::test]
#[ignore = "needs MySQL or MariaDB and Python"]
async fn pymysql() {
    for (name, upstream) in servers() {
        for tls in [false, true] {
            let mut proxy = start(&upstream, tls).await;
            run(
                &proxy,
                &upstream,
                "python3",
                &["pymysql_client.py".to_owned()],
            )
            .await;
            // The value arrives inside the text; the capture layer masks literals by default.
            let q = proxy
                .query(|q| q.sql.starts_with("select ") && q.sql.ends_with(" + 1 as answer"))
                .await
                .unwrap_or_else(|| panic!("{name} tls={tls}: not captured"));
            assert_eq!(q.rows, Some(1), "{name} tls={tls}");
        }
    }
}

#[tokio::test]
#[ignore = "needs MySQL or MariaDB and Java"]
async fn connector_j() {
    let jar = std::env::var("QUERYTAP_CONNECTORJ_JAR").expect("set QUERYTAP_CONNECTORJ_JAR");
    for (name, upstream) in servers() {
        for tls in [false, true] {
            let mut proxy = start(&upstream, tls).await;
            let args = ["-cp".to_owned(), jar.clone(), "ConnectorJ.java".to_owned()];
            run(&proxy, &upstream, "java", &args).await;
            let label = format!("{name} tls={tls}");
            assert_prepared(&label, proxy.query(prepared_answer).await);
        }
    }
}
