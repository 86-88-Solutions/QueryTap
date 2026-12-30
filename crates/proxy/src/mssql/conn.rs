use std::io;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::warn;

use super::Session;
use super::login::{
    NOT_SUPPORTED, REQUIRED, error_response, mars, parse_login, prelogin_answer, set_encryption,
};
use super::packet::{HEADER, Header, LOGIN7, PRELOGIN, RESPONSE};
use crate::event::{ConnectionInfo, Event, now_ms};
use crate::listener::{NEXT_CONNECTION, Shared, both, relay, report_waiting};

/// Entra tokens and Windows tickets make some logins large.
const MAX_LOGIN: usize = 1 << 20;

/// Handles one client connection. The proxy turns encryption off on both sides in the prelogin
/// exchange, then relays everything else unchanged.
pub(crate) async fn handle(
    mut client: TcpStream,
    peer: SocketAddr,
    shared: &Shared,
) -> io::Result<()> {
    let (kind, mut prelogin) = read_message(&mut client).await?;
    if kind != PRELOGIN {
        return Err(invalid("the client did not start with a prelogin message"));
    }
    set_encryption(&mut prelogin, NOT_SUPPORTED);
    let mut server = match TcpStream::connect(&shared.config.upstream).await {
        Ok(server) => server,
        Err(err) => {
            let message = format!("QueryTap could not reach {}: {err}", shared.config.upstream);
            warn!(%peer, "{message}");
            refuse(&mut client, &prelogin_answer(), &message).await?;
            return Err(err);
        }
    };
    server.set_nodelay(true)?;
    server.write_all(&prelogin).await?;
    let (kind, mut answer) = read_message(&mut server).await?;
    if kind != RESPONSE {
        return Err(invalid("the server did not answer the prelogin message"));
    }
    if set_encryption(&mut answer, NOT_SUPPORTED) == Some(REQUIRED) {
        let message = "QueryTap could not connect: the server requires encryption";
        refuse(&mut client, &answer, message).await?;
        return Err(io::Error::other("the server requires encryption"));
    }
    client.write_all(&answer).await?;

    let (kind, login_message) = read_message(&mut client).await?;
    if kind != LOGIN7 {
        return Err(invalid("the client did not send a login message"));
    }
    server.write_all(&login_message).await?;

    let listener = shared.config.id;
    let connection = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
    let login = parse_login(&payload(&login_message));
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
        mars(&prelogin) && mars(&answer),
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
    let (client_read, client_write) = tokio::io::split(client);
    let (server_read, server_write) = tokio::io::split(server);
    let up = relay(client_read, server_write, |data| decode(true, data));
    let down = relay(server_read, client_write, |data| decode(false, data));
    let result = tokio::select! {
        r = both(up, down) => r,
        () = report_waiting(in_flight, shared, listener, connection) => unreachable!(),
    };
    shared.sink.send(Event::ConnectionClosed {
        listener,
        connection,
        at_ms: now_ms(),
    });
    result
}

/// Answers the prelogin and fails the login that follows, because a client shows no error that
/// comes before its login.
async fn refuse(client: &mut TcpStream, prelogin: &[u8], message: &str) -> io::Result<()> {
    client.write_all(prelogin).await?;
    read_message(client).await?;
    client.write_all(&error_response(message)).await?;
    client.shutdown().await
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Reads the packets of one message, headers included, and its type.
async fn read_message(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<(u8, Vec<u8>)> {
    let mut out = Vec::new();
    loop {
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
