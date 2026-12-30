//! TLS and sign-in on SQL Server listeners. Tests that need a real server read
//! `QUERYTAP_TEST_SQLSERVER` (see `tests/mssql.rs`). Run with
//! `cargo test -p querytap-proxy --test mssql_tls -- --include-ignored`.

use std::io::Write;

use querytap_ca::Ca;
use querytap_proxy::{
    ClientTls, ClientTlsMode, Engine, Event, Listener, ListenerConfig, TlsConfig, TlsMode, channel,
};
use tiberius::{AuthMethod, Client, Config, EncryptionLevel};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::Receiver;
use tokio_util::compat::TokioAsyncWriteCompatExt;

struct Server {
    user: String,
    password: String,
    addr: String,
}

fn servers() -> Vec<Server> {
    let urls = std::env::var("QUERYTAP_TEST_SQLSERVER")
        .expect("set QUERYTAP_TEST_SQLSERVER to sqlserver://user:password@host:port");
    urls.split(',')
        .map(|url| {
            let rest = url.strip_prefix("sqlserver://").expect("sqlserver:// URL");
            let (login, addr) = rest.rsplit_once('@').expect("user:password@");
            let (user, password) = login.split_once(':').expect("user:password");
            Server {
                user: user.into(),
                password: password.into(),
                addr: addr.into(),
            }
        })
        .collect()
}

fn nobody(addr: String) -> Server {
    Server {
        user: "nobody".into(),
        password: String::new(),
        addr,
    }
}

struct Proxy {
    listener: Listener,
    events: Receiver<Event>,
}

async fn start(upstream: &str, tls: TlsConfig, ca: &Ca, client: ClientTlsMode) -> Proxy {
    // tiberius uses the process default provider.
    #[allow(deprecated)] // only the post-quantum groups are missing, as in src/tls.rs
    let _ = rustls::crypto::ring::default_provider().install_default();
    let leaf = ca.issue_loopback().unwrap();
    let config = ListenerConfig {
        id: 1,
        engine: Engine::SqlServer,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: upstream.into(),
        capture: Default::default(),
        tls,
        client_tls: Some(ClientTls::new(client, leaf.cert, leaf.key).unwrap()),
        waiting_after: None,
    };
    let (sink, events) = channel(256);
    Proxy {
        listener: Listener::start(config, sink).await.unwrap(),
        events,
    }
}

fn mode(mode: TlsMode) -> TlsConfig {
    TlsConfig {
        mode,
        ..TlsConfig::default()
    }
}

impl Proxy {
    fn addr(&self) -> String {
        self.listener.local_addr().to_string()
    }

    /// Signs in and runs a query with a result larger than one packet and one TLS record.
    async fn select(&self, server: &Server, level: EncryptionLevel) -> tiberius::Result<usize> {
        let mut config = Config::new();
        config.host("127.0.0.1");
        config.authentication(AuthMethod::sql_server(&server.user, &server.password));
        config.encryption(level);
        config.trust_cert();
        let tcp = TcpStream::connect(self.addr()).await?;
        let mut client = Client::connect(config, tcp.compat_write()).await?;
        let row = client
            .simple_query("select replicate(cast('x' as varchar(max)), 100000)")
            .await?
            .into_row()
            .await?
            .unwrap();
        Ok(row.get::<&str, _>(0).unwrap().len())
    }

    fn captured(&mut self) -> usize {
        std::iter::from_fn(|| self.events.try_recv().ok())
            .inspect(|e| assert!(!matches!(e, Event::DecoderError { .. }), "{e:?}"))
            .filter(|e| matches!(e, Event::Query(q) if q.sql.contains("replicate")))
            .count()
    }
}

const LEVELS: [EncryptionLevel; 4] = [
    EncryptionLevel::NotSupported,
    EncryptionLevel::Off,
    EncryptionLevel::On,
    EncryptionLevel::Strict,
];

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn every_pairing_of_client_and_server_encryption() {
    let ca = Ca::generate().unwrap();
    for server in servers() {
        for upstream in [TlsMode::Off, TlsMode::NoVerify] {
            for client in [
                ClientTlsMode::Off,
                ClientTlsMode::Allow,
                ClientTlsMode::Require,
            ] {
                let mut proxy = start(&server.addr, mode(upstream), &ca, client).await;
                for level in LEVELS {
                    let allowed = match client {
                        // This driver starts TLS even when the server says it has none. Others
                        // sign in without it.
                        ClientTlsMode::Off => level == EncryptionLevel::NotSupported,
                        ClientTlsMode::Allow => true,
                        ClientTlsMode::Require => level != EncryptionLevel::NotSupported,
                    };
                    let what = format!("{} {upstream:?} {client:?} {level:?}", server.addr);
                    match proxy.select(&server, level).await {
                        Ok(len) => assert!(allowed && len == 100_000, "{what}: {len}"),
                        Err(e) => assert!(!allowed, "{what}: {e}"),
                    }
                    assert_eq!(proxy.captured(), usize::from(allowed), "{what}");
                }
            }
        }
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn verifies_the_server_certificate() {
    let ca = Ca::generate().unwrap();
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(ca.cert_pem().as_bytes()).unwrap();
    let trusting = TlsConfig {
        ca_file: Some(file.path().into()),
        ..mode(TlsMode::Verify)
    };
    for server in servers() {
        // The server's own certificate is self-signed. A second proxy stands in for a server
        // with a trusted one.
        let inner = start(
            &server.addr,
            mode(TlsMode::Off),
            &ca,
            ClientTlsMode::Require,
        )
        .await;
        let strict = strict_only(inner.addr()).await;
        for upstream in [inner.addr(), strict] {
            let outer = start(&upstream, trusting.clone(), &ca, ClientTlsMode::Off).await;
            let len = outer.select(&server, EncryptionLevel::NotSupported).await;
            assert_eq!(len.unwrap(), 100_000);

            let outer = start(&upstream, mode(TlsMode::Verify), &ca, ClientTlsMode::Off).await;
            let err = outer.select(&server, EncryptionLevel::NotSupported).await;
            let err = err.unwrap_err().to_string();
            assert!(err.contains("not signed by a trusted CA"), "{err}");
        }
    }
}

/// Forwards connections that start with TLS and hangs up on others, as a server that forces
/// strict encryption does.
async fn strict_only(to: String) -> String {
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = socket.accept().await {
            let mut first = [0];
            if client.peek(&mut first).await.is_ok() && first[0] == 0x16 {
                let mut server = TcpStream::connect(&to).await.unwrap();
                tokio::spawn(async move {
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                });
            }
        }
    });
    addr
}

fn packet(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![kind, 1];
    out.extend_from_slice(&(payload.len() as u16 + 8).to_be_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(payload);
    out
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A prelogin payload with the version and this encryption option.
fn prelogin(encryption: u8) -> Vec<u8> {
    let mut out = vec![0, 0, 11, 0, 6, 1, 0, 17, 0, 1, 255];
    out.extend_from_slice(&[16, 0, 0, 0, 0, 0, encryption]);
    out
}

async fn read_packet(stream: &mut TcpStream) -> Vec<u8> {
    let mut head = [0; 8];
    stream.read_exact(&mut head).await.unwrap();
    let mut payload = vec![0; usize::from(u16::from_be_bytes([head[2], head[3]])) - 8];
    stream.read_exact(&mut payload).await.unwrap();
    payload
}

/// A server without encryption that gives this answer to every login.
async fn answers(reply: Vec<u8>) -> String {
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = socket.accept().await {
            let reply = reply.clone();
            tokio::spawn(async move {
                read_packet(&mut client).await;
                client.write_all(&packet(4, &prelogin(2))).await.unwrap();
                read_packet(&mut client).await;
                client.write_all(&packet(4, &reply)).await.unwrap();
            });
        }
    });
    addr
}

fn redirect(to: &str) -> Vec<u8> {
    let (host, port) = to.rsplit_once(':').unwrap();
    let mut value = vec![0];
    value.extend_from_slice(&port.parse::<u16>().unwrap().to_le_bytes());
    value.extend_from_slice(&(host.len() as u16).to_le_bytes());
    value.extend(wide(host));
    let mut body = vec![20];
    body.extend_from_slice(&(value.len() as u16).to_le_bytes());
    body.extend(value);
    body.extend_from_slice(&[0, 0]);
    let mut out = vec![0xE3];
    out.extend_from_slice(&(body.len() as u16).to_le_bytes());
    out.extend(body);
    out.push(0xFD);
    out.extend_from_slice(&[0; 12]);
    out
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn follows_a_redirect() {
    let ca = Ca::generate().unwrap();
    for server in servers() {
        let gateway = answers(redirect(&server.addr)).await;
        let mut proxy = start(&gateway, mode(TlsMode::Off), &ca, ClientTlsMode::Allow).await;
        let len = proxy.select(&server, EncryptionLevel::On).await.unwrap();
        assert_eq!(len, 100_000);
        assert_eq!(proxy.captured(), 1);
    }
}

#[tokio::test]
async fn gives_up_on_a_redirect_loop() {
    let ca = Ca::generate().unwrap();
    let last = answers(redirect("127.0.0.1:1")).await;
    let first = answers(redirect(&last)).await;
    let proxy = start(&first, mode(TlsMode::Off), &ca, ClientTlsMode::Allow).await;
    let server = nobody(first);
    let err = proxy.select(&server, EncryptionLevel::On).await;
    let err = err.unwrap_err().to_string();
    assert!(err.contains("could not reach 127.0.0.1:1"), "{err}");
}

#[tokio::test]
async fn a_server_without_encryption_is_reported() {
    let ca = Ca::generate().unwrap();
    let upstream = answers(Vec::new()).await;
    let proxy = start(
        &upstream,
        mode(TlsMode::NoVerify),
        &ca,
        ClientTlsMode::Allow,
    )
    .await;
    let server = nobody(upstream);
    // The error reaches the client in every kind of connection.
    for level in LEVELS {
        let err = proxy.select(&server, level).await.unwrap_err().to_string();
        assert!(err.contains("the server does not accept TLS"), "{err}");
    }
}

#[tokio::test]
async fn windows_sign_in_passes_through_and_explains_a_refusal() {
    let text = "Login failed. The login is from an untrusted domain.";
    let mut body = 18452u32.to_le_bytes().to_vec();
    body.extend_from_slice(&[1, 14]);
    body.extend_from_slice(&(text.len() as u16).to_le_bytes());
    body.extend(wide(text));
    body.extend_from_slice(&[0; 6]);
    let mut refusal = vec![0xAA];
    refusal.extend_from_slice(&(body.len() as u16).to_le_bytes());
    refusal.extend(body);

    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = socket.local_addr().unwrap().to_string();
    let server = tokio::spawn(async move {
        let (mut client, _) = socket.accept().await.unwrap();
        read_packet(&mut client).await;
        client.write_all(&packet(4, &prelogin(2))).await.unwrap();
        read_packet(&mut client).await;
        // An SSPI challenge, then the refusal once the client answered.
        client
            .write_all(&packet(4, &[0xED, 2, 0, 7, 7]))
            .await
            .unwrap();
        let ticket = read_packet(&mut client).await;
        client.write_all(&packet(4, &refusal)).await.unwrap();
        ticket
    });

    let ca = Ca::generate().unwrap();
    let proxy = start(&upstream, mode(TlsMode::Off), &ca, ClientTlsMode::Off).await;
    let mut client = TcpStream::connect(proxy.addr()).await.unwrap();
    client.write_all(&packet(0x12, &prelogin(2))).await.unwrap();
    read_packet(&mut client).await;
    let mut login = vec![0; 94];
    login[25] = 0x80;
    client.write_all(&packet(0x10, &login)).await.unwrap();
    assert_eq!(read_packet(&mut client).await, [0xED, 2, 0, 7, 7]);
    client.write_all(&packet(0x11, b"ticket")).await.unwrap();
    let answer = read_packet(&mut client).await;
    let has = |text: &str| answer.windows(text.len() * 2).any(|w| w == wide(text));
    assert!(has(text) && has("Extended Protection"));
    assert_eq!(answer[3..7], 18452u32.to_le_bytes());
    assert_eq!(server.await.unwrap(), b"ticket");
}
