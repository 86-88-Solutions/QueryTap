use std::io;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::warn;

use super::Session;
use super::handshake::{self, CLIENT_SSL, Login, STRIPPED};
use super::packet::{MAX_PAYLOAD, encode};
use crate::event::{ConnectionInfo, Event, now_ms};
use crate::listener::{
    Io, NEXT_CONNECTION, Shared, accept, both, describe_tls, relay, report_waiting,
};
use crate::tls::ClientTlsMode;

/// Handles one client connection. MySQL servers speak first, so the proxy connects upstream
/// before it reads anything from the client. TLS starts inside the handshake, separately on
/// each side, so the proxy renumbers packets until the login finishes.
pub(crate) async fn handle(client: TcpStream, peer: SocketAddr, shared: &Shared) -> io::Result<()> {
    let mut client: Box<dyn Io> = Box::new(client);
    let tcp = match TcpStream::connect(&shared.config.upstream).await {
        Ok(tcp) => tcp,
        Err(err) => {
            let message = format!("QueryTap could not reach {}: {err}", shared.config.upstream);
            warn!(%peer, "{message}");
            client
                .write_all(&handshake::error_packet(0, 2003, "HY000", &message))
                .await?;
            return Err(err);
        }
    };
    tcp.set_nodelay(true)?;
    let mut server: Box<dyn Io> = Box::new(tcp);
    let client_tls = shared
        .config
        .client_tls
        .as_ref()
        .filter(|t| t.mode != ClientTlsMode::Off);

    // Greeting: offer TLS to the client only when the listener accepts it.
    let (seq, mut greeting) = read_packet(&mut server).await?;
    let (strip, add) = match client_tls {
        Some(_) => (STRIPPED, CLIENT_SSL),
        None => (STRIPPED | CLIENT_SSL, 0),
    };
    let edited = handshake::edit_greeting(&mut greeting, strip, add)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let Some(info) = edited else {
        client.write_all(&encode(seq, &greeting)).await?;
        return Ok(());
    };
    if shared.tls.is_some() && info.server_capabilities & CLIENT_SSL == 0 {
        let message = "QueryTap could not use TLS: the server does not accept TLS. Turn TLS off for this listener or enable TLS on the server";
        client
            .write_all(&handshake::error_packet(0, 2026, "HY000", message))
            .await?;
        return Err(io::Error::other("the server does not accept TLS"));
    }
    client.write_all(&encode(seq, &greeting)).await?;

    // Login: the client may first ask for TLS with a short packet.
    let (mut client_seq, mut login_packet) = read_packet(&mut client).await?;
    let mut login = handshake::parse_login(&login_packet).unwrap_or_default();
    let mut secure = false;
    if login.ssl_request {
        let Some(tls) = client_tls else {
            return Err(io::Error::other(
                "client asked for TLS the greeting did not offer",
            ));
        };
        client = Box::new(accept(&tls.acceptor, client).await?);
        secure = true;
        (client_seq, login_packet) = read_packet(&mut client).await?;
        login = handshake::parse_login(&login_packet).unwrap_or_default();
    }
    if client_tls.is_some_and(|t| t.mode == ClientTlsMode::Require) && !secure {
        let message = "QueryTap requires TLS on this listener. Connect with ssl-mode=REQUIRED";
        client
            .write_all(&handshake::error_packet(
                client_seq.wrapping_add(1),
                3159,
                "HY000",
                message,
            ))
            .await?;
        return Err(io::Error::other("client did not use TLS"));
    }

    // Upstream: start TLS with the server when the listener uses it.
    let mut server_seq = 1u8;
    if let Some(tls) = &shared.tls {
        let request = handshake::ssl_request(&login_packet, login.capabilities & !STRIPPED);
        server.write_all(&encode(server_seq, &request)).await?;
        match tls.connector.connect(tls.server_name.clone(), server).await {
            Ok(stream) => server = Box::new(stream),
            Err(err) => {
                // Tell the client why, instead of dropping it with "lost connection".
                let reason = describe_tls(&err);
                let message = format!("QueryTap could not start TLS with the server: {reason}");
                warn!(%peer, "{message}");
                client
                    .write_all(&handshake::error_packet(
                        client_seq.wrapping_add(1),
                        2026,
                        "HY000",
                        &message,
                    ))
                    .await?;
                return Err(io::Error::other(format!("TLS handshake failed: {reason}")));
            }
        }
        server_seq = 2;
        handshake::edit_login(&mut login_packet, STRIPPED, CLIENT_SSL);
    } else {
        handshake::edit_login(&mut login_packet, STRIPPED | CLIENT_SSL, 0);
    }
    server.write_all(&encode(server_seq, &login_packet)).await?;

    let rsa = match (secure, shared.tls.is_some()) {
        (true, false) => Rsa::ForServer,
        (false, true) => Rsa::ForClient,
        _ => Rsa::None,
    };
    let authenticated = authenticate(
        &mut client,
        &mut server,
        client_seq,
        rsa,
        info.nonce.clone(),
    )
    .await?;

    let listener = shared.config.id;
    let connection = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
    opened(
        shared,
        peer,
        listener,
        connection,
        &login,
        info.connection_id,
    );
    if !authenticated {
        closed(shared, listener, connection);
        return Ok(());
    }

    let mut session = Session::new(
        listener,
        connection,
        shared.config.capture.clone(),
        info.capabilities & login.capabilities,
    );
    session.skip_auth();
    let session = Mutex::new(session);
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

    let (client_read, client_write) = tokio::io::split(client);
    let (server_read, server_write) = tokio::io::split(server);
    let up = relay(client_read, server_write, |data| decode(true, data));
    let down = relay(server_read, client_write, |data| decode(false, data));
    let result = tokio::select! {
        r = both(up, down) => r,
        () = report_waiting(in_flight, shared, listener, connection) => unreachable!(),
    };
    closed(shared, listener, connection);
    result
}

fn opened(
    shared: &Shared,
    peer: SocketAddr,
    listener: u64,
    connection: u64,
    login: &Login,
    id: u32,
) {
    shared.sink.send(Event::ConnectionOpened(ConnectionInfo {
        listener,
        connection,
        at_ms: now_ms(),
        client: peer.to_string(),
        user: login.user.clone(),
        database: login.database.clone(),
        application_name: login.attribute("program_name"),
    }));
    shared.sink.send(Event::BackendKey {
        listener,
        connection,
        pid: id,
    });
}

fn closed(shared: &Shared, listener: u64, connection: u64) {
    shared.sink.send(Event::ConnectionClosed {
        listener,
        connection,
        at_ms: now_ms(),
    });
}

/// Who needs help with `caching_sha2_password` full authentication when only one side of the
/// proxy uses TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rsa {
    /// Both sides alike: forward everything.
    None,
    /// The client is on TLS and sends its password in clear, which the server refuses on a
    /// plain connection. The proxy encrypts it with the server's key.
    ForServer,
    /// The client is on a plain connection and asks for a key to encrypt its password, which
    /// the server on TLS does not hand out. The proxy gives its own key and decrypts.
    ForClient,
}

fn fail(seq: u8, message: &str) -> Vec<u8> {
    handshake::error_packet(
        seq,
        2061,
        "HY000",
        &format!("QueryTap could not log in: {message}"),
    )
}

/// Relays the authentication exchange packet by packet, renumbering each side's sequence ids,
/// until the server answers with OK or an error. Returns whether the login succeeded.
async fn authenticate(
    client: &mut (impl AsyncRead + AsyncWrite + Unpin),
    server: &mut (impl AsyncRead + AsyncWrite + Unpin),
    mut client_seq: u8,
    rsa: Rsa,
    mut nonce: Vec<u8>,
) -> io::Result<bool> {
    let mut server_seq;
    loop {
        let (seq, packet) = read_packet(server).await?;
        server_seq = seq;
        client_seq = client_seq.wrapping_add(1);
        client.write_all(&encode(client_seq, &packet)).await?;
        match packet.first() {
            Some(0x00) => return Ok(true),
            Some(0xFF) | None => return Ok(false),
            // Auth switch: a new plugin and a new scramble.
            Some(0xFE) => {
                let data = &packet[1..];
                let start = data
                    .iter()
                    .position(|&b| b == 0)
                    .map_or(data.len(), |n| n + 1);
                let scramble = &data[start..];
                let end = scramble
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(scramble.len());
                nonce = scramble[..end].to_vec();
            }
            _ => {}
        }
        // Fast authentication succeeded: the server sends OK next without a reply.
        if packet == [0x01, 0x03] {
            continue;
        }
        let full_auth = packet == [0x01, 0x04];
        let (seq, mut reply) = read_packet(client).await?;
        client_seq = seq;
        if full_auth && rsa == Rsa::ForServer && reply != [0x02] {
            server_seq = server_seq.wrapping_add(1);
            server.write_all(&encode(server_seq, &[0x02])).await?;
            let (seq, key) = read_packet(server).await?;
            server_seq = seq;
            let encrypted = match key.split_first() {
                Some((0x01, pem)) => handshake::encrypt_password(&reply, &nonce, pem),
                _ => Err("the server did not send its RSA key".into()),
            };
            reply = match encrypted {
                Ok(e) => e,
                Err(message) => {
                    client
                        .write_all(&fail(client_seq.wrapping_add(1), &message))
                        .await?;
                    return Ok(false);
                }
            };
        } else if full_auth && rsa == Rsa::ForClient && reply == [0x02] {
            let key = tokio::task::spawn_blocking(|| handshake::proxy_key().map(|(_, pem)| pem))
                .await
                .map_err(io::Error::other)?;
            let pem = match key {
                Ok(pem) => pem,
                Err(message) => {
                    client
                        .write_all(&fail(client_seq.wrapping_add(1), &message))
                        .await?;
                    return Ok(false);
                }
            };
            let mut packet = vec![0x01];
            packet.extend_from_slice(pem);
            client_seq = client_seq.wrapping_add(1);
            client.write_all(&encode(client_seq, &packet)).await?;
            let (seq, encrypted) = read_packet(client).await?;
            client_seq = seq;
            reply = match handshake::decrypt_password(&encrypted, &nonce) {
                Ok(plain) => plain,
                Err(message) => {
                    client
                        .write_all(&fail(client_seq.wrapping_add(1), &message))
                        .await?;
                    return Ok(false);
                }
            };
        }
        server_seq = server_seq.wrapping_add(1);
        server.write_all(&encode(server_seq, &reply)).await?;
    }
}

/// Reads one physical packet of the connection phase.
async fn read_packet(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<(u8, Vec<u8>)> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await?;
    let len = u32::from_le_bytes([header[0], header[1], header[2], 0]) as usize;
    if len >= MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "connection packet too large",
        ));
    }
    let mut payload = vec![0; len];
    stream.read_exact(&mut payload).await?;
    Ok((header[3], payload))
}
