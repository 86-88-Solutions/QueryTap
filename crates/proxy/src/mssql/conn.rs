use std::io;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsStream;
use tracing::warn;

use super::Session;
use super::login::{
    CLIENT_CERTIFICATE, NOT_SUPPORTED, OFF, ON, REQUIRED, error_response, mars, parse_login,
    prelogin_answer, set_encryption, use_classic_version,
};
use super::packet::{HEADER, Header, LOGIN7, PRELOGIN, RESPONSE};
use super::tokens::{Token, Tokens};
use super::tunnel::Tunnel;
use crate::event::{ConnectionInfo, Event, now_ms};
use crate::listener::{
    Io, NEXT_CONNECTION, Shared, accept, both, describe_tls, is_client_hello, relay, report_waiting,
};
use crate::tls::{ClientTls, ClientTlsMode, TDS8, TlsConfig, TlsMode, Upstream};

/// Entra tokens and Windows tickets make some logins large.
const MAX_LOGIN: usize = 1 << 20;
const MAX_REDIRECTS: usize = 5;

/// "The login is from an untrusted domain", also the answer to a failed Extended Protection check.
const UNTRUSTED_DOMAIN: u32 = 18452;
const EXTENDED_PROTECTION: &str = "If the server requires Extended Protection, Windows sign-in does not work through QueryTap. Use a SQL login instead.";

/// One side of the connection, ready for the login message.
pub enum Side {
    /// Plain, or encrypted from start to end.
    Open(Box<dyn Io>),
    /// Only the first packet of the login is encrypted.
    LoginOnly(Box<TlsStream<Tunnel<Box<dyn Io>>>>),
}

impl Side {
    /// After a TLS handshake inside packets.
    fn tunnel(stream: impl Into<TlsStream<Tunnel<Box<dyn Io>>>>, login_only: bool) -> Self {
        let mut stream = stream.into();
        stream.get_mut().0.established(login_only);
        if login_only {
            Self::LoginOnly(Box::new(stream))
        } else {
            Self::Open(Box::new(stream))
        }
    }

    async fn read_login(self) -> io::Result<(Box<dyn Io>, Vec<u8>)> {
        let mut login = Vec::new();
        let (mut stream, last) = match self {
            Self::Open(stream) => (stream, false),
            Self::LoginOnly(mut tls) => {
                let header = read_packet(&mut tls, &mut login).await?;
                (plain(*tls), header.last())
            }
        };
        if !last {
            while !read_packet(&mut stream, &mut login).await?.last() {}
        }
        if login[0] != LOGIN7 {
            return Err(invalid("the client did not send a login message"));
        }
        Ok((stream, login))
    }

    async fn send_login(self, login: &[u8]) -> io::Result<Box<dyn Io>> {
        match self {
            Self::Open(mut stream) => {
                stream.write_all(login).await?;
                stream.flush().await?;
                Ok(stream)
            }
            Self::LoginOnly(mut tls) => {
                let first = usize::from(u16::from_be_bytes([login[2], login[3]]));
                tls.write_all(&login[..first]).await?;
                tls.flush().await?;
                let mut stream = plain(*tls);
                stream.write_all(&login[first..]).await?;
                Ok(stream)
            }
        }
    }
}

/// The connection under a TLS stream that did its job.
fn plain(tls: TlsStream<Tunnel<Box<dyn Io>>>) -> Box<dyn Io> {
    let tunnel = match tls {
        TlsStream::Client(s) => s.into_inner().0,
        TlsStream::Server(s) => s.into_inner().0,
    };
    tunnel.into_inner()
}

/// Handles one client connection. Each side negotiates its own encryption, then everything is
/// relayed unchanged.
pub(crate) async fn handle(client: TcpStream, peer: SocketAddr, shared: &Shared) -> io::Result<()> {
    let client_tls = shared
        .config
        .client_tls
        .as_ref()
        .filter(|t| t.mode != ClientTlsMode::Off);
    let strict = is_client_hello(&client).await?;
    let mut client: Box<dyn Io> = match client_tls {
        Some(tls) if strict => Box::new(accept(&tls.acceptor, client).await?),
        None if strict => {
            return Err(invalid(
                "the client uses strict encryption, and client TLS is off for this listener",
            ));
        }
        _ => Box::new(client),
    };
    let (kind, mut prelogin) = read_message(&mut client).await?;
    if kind != PRELOGIN {
        return Err(invalid("the client did not start with a prelogin message"));
    }
    let asked = set_encryption(&mut prelogin, NOT_SUPPORTED).unwrap_or(NOT_SUPPORTED);

    // A client shows no error that comes before its login, so a failure here waits for that.
    let upstream = &shared.config.upstream;
    let host = upstream.rsplit_once(':').map_or("", |(h, _)| h);
    let host = host.trim_matches(['[', ']']);
    let server = connect(upstream, host, shared.tls.as_ref(), &mut prelogin).await;
    let mut answer = match &server {
        Ok((_, answer)) => answer.clone(),
        Err(_) => prelogin_answer(),
    };
    let mars = mars(&prelogin) && mars(&answer);

    let client = match client_tls {
        Some(tls) if !strict => negotiate(tls, client, asked, &mut answer).await?,
        _ => {
            set_encryption(&mut answer, NOT_SUPPORTED);
            client.write_all(&answer).await?;
            client.flush().await?;
            Side::Open(client)
        }
    };
    let (mut client, mut login_message) = client.read_login().await?;
    use_classic_version(&mut login_message);
    let login = parse_login(&payload(&login_message));

    let signed_in = match server {
        Ok((server, _)) => {
            sign_in(server, &login_message, shared.tls.as_ref(), &mut prelogin).await?
        }
        Err(message) => Err(message),
    };
    let (mut server, mut reply) = match signed_in {
        Ok(server) => server,
        Err(message) => {
            let message = format!("QueryTap could not connect to the server: {message}");
            warn!(%peer, "{message}");
            client.write_all(&error_response(50_000, &message)).await?;
            client.shutdown().await?;
            return Err(io::Error::other(message));
        }
    };

    let listener = shared.config.id;
    let connection = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
    shared.sink.send(Event::ConnectionOpened(ConnectionInfo {
        listener,
        connection,
        at_ms: now_ms(),
        client: peer.to_string(),
        user: login.user,
        database: login.database,
        application_name: login.application,
    }));

    let session = Mutex::new(Session::new(
        listener,
        connection,
        shared.config.capture.clone(),
        mars,
    ));
    let decode = |from_client: bool, data: &[u8]| {
        let mut emit = |event| shared.sink.send(event);
        let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
        if from_client {
            session.frontend(data, &mut emit);
        } else {
            session.backend(data, &mut emit);
        }
    };
    let in_flight = || {
        session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight()
    };
    let traffic = async {
        // Windows sign-in takes a few rounds.
        loop {
            let answer = read_answer(&reply);
            decode(false, &reply);
            if let Answer::Refused(message) = &answer
                && login.windows
            {
                let message = format!("{message} {EXTENDED_PROTECTION}");
                reply = error_response(UNTRUSTED_DOMAIN, &message);
            }
            client.write_all(&reply).await?;
            client.flush().await?;
            if !matches!(answer, Answer::More) {
                break;
            }
            let (_, message) = read_message(&mut client).await?;
            server.write_all(&message).await?;
            server.flush().await?;
            (_, reply) = read_message(&mut server).await?;
        }
        let (client_read, client_write) = tokio::io::split(client);
        let (server_read, server_write) = tokio::io::split(server);
        let up = relay(client_read, server_write, |data| decode(true, data));
        let down = relay(server_read, client_write, |data| decode(false, data));
        both(up, down).await
    };
    let result = tokio::select! {
        r = traffic => r,
        () = report_waiting(in_flight, shared, listener, connection) => unreachable!(),
    };
    shared.sink.send(Event::ConnectionClosed {
        listener,
        connection,
        at_ms: now_ms(),
    });
    result
}

/// Connects to the server and settles the encryption there. Returns the server's prelogin
/// answer, or what to tell the user.
pub async fn connect(
    address: &str,
    host: &str,
    tls: Option<&Upstream>,
    prelogin: &mut [u8],
) -> Result<(Side, Vec<u8>), String> {
    let tcp = async || {
        let tcp = TcpStream::connect(address).await?;
        tcp.set_nodelay(true)?;
        io::Result::Ok(tcp)
    };
    let failed = |e: &io::Error| format!("could not start TLS: {}", describe_tls(e));
    let mut stream: Box<dyn Io> = Box::new(
        tcp()
            .await
            .map_err(|e| format!("could not reach {address}: {e}"))?,
    );
    set_encryption(prelogin, if tls.is_some() { ON } else { OFF });
    let mut answer = match exchange(&mut stream, prelogin).await {
        Ok(answer) => answer,
        // A server that insists on strict encryption hangs up on a plain prelogin.
        Err(e) => {
            let Some(tls) = tls else {
                return Err(format!("{address} closed the connection: {e}"));
            };
            let tcp = tcp().await.map_err(|e| e.to_string())?;
            let mut stream = tls
                .connector
                .with_alpn(vec![TDS8.to_vec()])
                .connect(tls.server_name.clone(), tcp)
                .await
                .map_err(|e| failed(&e))?;
            set_encryption(prelogin, NOT_SUPPORTED);
            let answer = exchange(&mut stream, prelogin)
                .await
                .map_err(|e| e.to_string())?;
            return Ok((Side::Open(Box::new(stream)), answer));
        }
    };
    let granted = set_encryption(&mut answer, NOT_SUPPORTED).unwrap_or(NOT_SUPPORTED);
    let (tls, login_only) = match (tls, granted) {
        (Some(tls), ON | REQUIRED) => (tls.clone(), false),
        (Some(_), _) => {
            return Err("the server does not accept TLS. Turn TLS off for this listener or enable encryption on the server".into());
        }
        (None, NOT_SUPPORTED) => return Ok((Side::Open(stream), answer)),
        // With TLS off, the login is still encrypted, as clients do on their own.
        (None, OFF) => {
            let config = TlsConfig {
                mode: TlsMode::NoVerify,
                ..TlsConfig::default()
            };
            match Upstream::new(host, &config).map_err(|e| e.to_string())? {
                Some(tls) => (tls, true),
                None => return Ok((Side::Open(stream), answer)),
            }
        }
        (None, _) => {
            return Err("the server requires encryption. Turn TLS on for this listener".into());
        }
    };
    let stream = tls
        .tls12
        .connect(tls.server_name, Tunnel::new(stream))
        .await
        .map_err(|e| failed(&e))?;
    Ok((Side::tunnel(stream, login_only), answer))
}

/// Settles the encryption with a client that did not start with TLS.
async fn negotiate(
    tls: &ClientTls,
    mut client: Box<dyn Io>,
    asked: u8,
    answer: &mut [u8],
) -> io::Result<Side> {
    let require = tls.mode == ClientTlsMode::Require;
    let grant = match asked & !CLIENT_CERTIFICATE {
        ON | REQUIRED => ON,
        _ if require => REQUIRED,
        other => other,
    };
    set_encryption(answer, grant);
    client.write_all(answer).await?;
    client.flush().await?;
    if asked == NOT_SUPPORTED {
        return if require {
            // The client reports that the server requires encryption.
            client.shutdown().await?;
            Err(io::Error::other("client did not use TLS"))
        } else {
            Ok(Side::Open(client))
        };
    }
    let stream = tls
        .tls12
        .accept(Tunnel::new(client))
        .await
        .map_err(|e| io::Error::other(format!("client TLS handshake failed: {e}")))?;
    Ok(Side::tunnel(stream, grant == OFF))
}

/// Sends the login and reads the first answer. Follows a redirect to another server, or the
/// client would go there without QueryTap.
pub async fn sign_in(
    mut server: Side,
    login: &[u8],
    tls: Option<&Upstream>,
    prelogin: &mut [u8],
) -> io::Result<Result<(Box<dyn Io>, Vec<u8>), String>> {
    let mut redirects = 0;
    loop {
        let mut stream = server.send_login(login).await?;
        let (_, reply) = read_message(&mut stream).await?;
        let Answer::Redirect(host, port) = read_answer(&reply) else {
            return Ok(Ok((stream, reply)));
        };
        redirects += 1;
        if redirects > MAX_REDIRECTS {
            return Ok(Err("the servers redirect to each other".into()));
        }
        let tls = match tls.map(|t| t.for_host(&host)).transpose() {
            Ok(tls) => tls,
            Err(e) => return Ok(Err(e.to_string())),
        };
        let address = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        server = match connect(&address, &host, tls.as_ref(), prelogin).await {
            Ok((server, _)) => server,
            Err(message) => return Ok(Err(message)),
        };
    }
}

/// How the server answers a login message.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    /// The client has to send more.
    More,
    Redirect(String, u16),
    /// Refused in a way Extended Protection also causes.
    Refused(String),
    /// Signed in, or refused.
    Done,
}

fn read_answer(reply: &[u8]) -> Answer {
    let mut tokens = Vec::new();
    if Tokens::new(Default::default(), 0)
        .push(reply, &mut tokens)
        .is_err()
    {
        return Answer::Done;
    }
    let mut answer = Answer::More;
    for token in tokens {
        match token {
            Token::Redirect(host, port) => return Answer::Redirect(host, port),
            Token::Error(e) if e.code == UNTRUSTED_DOMAIN.to_string() => {
                return Answer::Refused(e.message);
            }
            Token::LoggedIn(_) | Token::Error(_) => answer = Answer::Done,
            _ => {}
        }
    }
    answer
}

async fn exchange(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    prelogin: &[u8],
) -> io::Result<Vec<u8>> {
    stream.write_all(prelogin).await?;
    stream.flush().await?;
    let (kind, answer) = read_message(stream).await?;
    if kind != RESPONSE {
        return Err(invalid("the server did not answer the prelogin message"));
    }
    Ok(answer)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Appends one packet to `out`, header included.
async fn read_packet(
    stream: &mut (impl AsyncRead + Unpin),
    out: &mut Vec<u8>,
) -> io::Result<Header> {
    let mut head = [0; HEADER];
    stream.read_exact(&mut head).await?;
    let header = Header::parse(&head).map_err(|e| invalid(&e.to_string()))?;
    let start = out.len() + HEADER;
    if start + header.len > MAX_LOGIN {
        return Err(invalid("login message too large"));
    }
    out.extend_from_slice(&head);
    out.resize(start + header.len, 0);
    stream.read_exact(&mut out[start..]).await?;
    Ok(header)
}

/// Reads the packets of one message, headers included, and its type.
async fn read_message(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<(u8, Vec<u8>)> {
    let mut out = Vec::new();
    loop {
        let header = read_packet(stream, &mut out).await?;
        if header.last() {
            return Ok((header.kind, out));
        }
    }
}

/// The payload of a message, without its packet headers.
fn payload(mut message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(message.len());
    while let Some((head, rest)) = message.split_first_chunk()
        && let Ok(header) = Header::parse(head)
    {
        let (data, rest) = rest.split_at(header.len.min(rest.len()));
        out.extend_from_slice(data);
        message = rest;
    }
    out
}
