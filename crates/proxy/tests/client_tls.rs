//! Clients connect to QueryTap over TLS using a certificate signed by the local CA. Only the
//! last test needs PostgreSQL (`QUERYTAP_TEST_PG`, run with `--ignored`).

mod common;

use std::sync::Arc;

use querytap_ca::Ca;
use querytap_proxy::{ClientTls, ClientTlsMode, Listener, ListenerConfig, channel};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

const SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 4, 210, 22, 47];

/// A listener whose upstream is a closed port, so a connection that gets past the TLS checks fails
/// with "could not reach".
async fn start(mode: ClientTlsMode, upstream: &str) -> (Listener, Ca) {
    let ca = Ca::generate().unwrap();
    let leaf = ca.issue_loopback().unwrap();
    let config = ListenerConfig {
        id: 1,
        engine: querytap_proxy::Engine::Postgres,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: upstream.into(),
        capture: Default::default(),
        tls: common::off(),
        client_tls: Some(ClientTls::new(mode, leaf.cert, leaf.key).unwrap()),
        waiting_after: None,
    };
    let (sink, _events) = channel(16);
    (Listener::start(config, sink).await.unwrap(), ca)
}

fn connector(ca: &Ca, alpn: bool) -> TlsConnector {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(ca.cert_der().unwrap()))
        .unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    if alpn {
        config.alpn_protocols = vec![b"postgresql".to_vec()];
    }
    TlsConnector::from(Arc::new(config))
}

fn startup() -> Vec<u8> {
    let mut body = 196_608u32.to_be_bytes().to_vec();
    body.extend_from_slice(b"user\0app\0\0");
    let mut packet = (body.len() as u32 + 4).to_be_bytes().to_vec();
    packet.extend(body);
    packet
}

/// Sends a startup packet and returns the message of the ErrorResponse that comes back.
async fn error_message(stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin)) -> String {
    stream.write_all(&startup()).await.unwrap();
    let mut reply = vec![0; 512];
    let n = stream.read(&mut reply).await.unwrap();
    assert_eq!(reply[0], b'E');
    String::from_utf8_lossy(&reply[..n]).into_owned()
}

async fn closed_port() -> String {
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    socket.local_addr().unwrap().to_string()
}

#[tokio::test]
async fn upgrades_after_ssl_request_and_trusts_the_ca() {
    let (listener, ca) = start(ClientTlsMode::Allow, &closed_port().await).await;
    for name in ["localhost", "127.0.0.1", "::1"] {
        let mut tcp = TcpStream::connect(listener.local_addr()).await.unwrap();
        tcp.write_all(&SSL_REQUEST).await.unwrap();
        assert_eq!(tcp.read_u8().await.unwrap(), b'S');
        let name = ServerName::try_from(name.to_owned()).unwrap();
        let mut tls = connector(&ca, false).connect(name, tcp).await.unwrap();
        assert!(error_message(&mut tls).await.contains("could not reach"));
    }
}

#[tokio::test]
async fn accepts_direct_tls_with_alpn() {
    let (listener, ca) = start(ClientTlsMode::Require, &closed_port().await).await;
    let tcp = TcpStream::connect(listener.local_addr()).await.unwrap();
    let name = ServerName::try_from("localhost").unwrap();
    let mut tls = connector(&ca, true).connect(name, tcp).await.unwrap();
    assert_eq!(tls.get_ref().1.alpn_protocol(), Some(&b"postgresql"[..]));
    assert!(error_message(&mut tls).await.contains("could not reach"));
}

#[tokio::test]
async fn rejects_a_client_that_trusts_another_ca() {
    let (listener, _) = start(ClientTlsMode::Allow, &closed_port().await).await;
    let other = Ca::generate().unwrap();
    let mut tcp = TcpStream::connect(listener.local_addr()).await.unwrap();
    tcp.write_all(&SSL_REQUEST).await.unwrap();
    assert_eq!(tcp.read_u8().await.unwrap(), b'S');
    let name = ServerName::try_from("localhost").unwrap();
    assert!(connector(&other, false).connect(name, tcp).await.is_err());
}

#[tokio::test]
async fn allow_keeps_plain_clients_and_require_refuses_them() {
    let upstream = closed_port().await;
    let (allow, _) = start(ClientTlsMode::Allow, &upstream).await;
    let mut tcp = TcpStream::connect(allow.local_addr()).await.unwrap();
    tcp.write_all(&SSL_REQUEST).await.unwrap();
    assert_eq!(tcp.read_u8().await.unwrap(), b'S');
    drop(tcp);
    let mut plain = TcpStream::connect(allow.local_addr()).await.unwrap();
    assert!(error_message(&mut plain).await.contains("could not reach"));

    let (require, _) = start(ClientTlsMode::Require, &upstream).await;
    let mut plain = TcpStream::connect(require.local_addr()).await.unwrap();
    assert!(error_message(&mut plain).await.contains("requires TLS"));
}

#[tokio::test]
async fn off_answers_n_and_rejects_nothing() {
    let (listener, _) = start(ClientTlsMode::Off, &closed_port().await).await;
    let mut tcp = TcpStream::connect(listener.local_addr()).await.unwrap();
    tcp.write_all(&SSL_REQUEST).await.unwrap();
    assert_eq!(tcp.read_u8().await.unwrap(), b'N');
    assert!(error_message(&mut tcp).await.contains("could not reach"));
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn captures_queries_over_tls() {
    let u = common::upstream();
    let ca = Ca::generate().unwrap();
    let leaf = ca.issue_loopback().unwrap();
    let (sink, mut events) = channel(64);
    let config = ListenerConfig {
        id: 1,
        engine: querytap_proxy::Engine::Postgres,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: format!("{}:{}", u.host, u.port),
        capture: Default::default(),
        tls: common::off(),
        client_tls: Some(ClientTls::new(ClientTlsMode::Require, leaf.cert, leaf.key).unwrap()),
        waiting_after: None,
    };
    let listener = Listener::start(config, sink).await.unwrap();
    let tcp = TcpStream::connect(listener.local_addr()).await.unwrap();
    let name = ServerName::try_from("localhost").unwrap();
    let tls = connector(&ca, true).connect(name, tcp).await.unwrap();
    let mut pg = tokio_postgres::Config::new();
    pg.user(&u.user).password(&u.password).dbname(&u.database);
    let (client, conn) = pg.connect_raw(tls, tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let row = client.query_one("select 41 + 1", &[]).await.unwrap();
    assert_eq!(row.get::<_, i32>(0), 42);
    while let Some(event) = events.recv().await {
        if matches!(event, querytap_proxy::Event::Query(q) if &*q.sql == "select 41 + 1") {
            return;
        }
    }
    panic!("query not captured");
}
