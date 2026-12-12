//! A small MySQL and MariaDB client: log in, run text queries, read the rows as strings. Enough
//! for `EXPLAIN`; the proxy's packet helpers do the framing.

use querytap_proxy::mysql::handshake::{
    CLIENT_CONNECT_ATTRS, CLIENT_CONNECT_WITH_DB, CLIENT_LONG_PASSWORD, CLIENT_MULTI_RESULTS,
    CLIENT_PLUGIN_AUTH, CLIENT_PLUGIN_AUTH_LENENC_DATA, CLIENT_PROTOCOL_41,
    CLIENT_SECURE_CONNECTION, CLIENT_SSL, edit_greeting, encrypt_password,
};
use querytap_proxy::mysql::{MAX_PAYLOAD, Reader, encode};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::tls::Io;
use crate::{Error, Target};

const CLIENT_TRANSACTIONS: u32 = 1 << 13;
const COM_QUERY: u8 = 0x03;
/// utf8mb4_general_ci, known to MySQL and MariaDB alike.
const CHARSET: u8 = 45;
const NATIVE: &str = "mysql_native_password";
const CACHING_SHA2: &str = "caching_sha2_password";
const SHA256: &str = "sha256_password";
const CLEAR: &str = "mysql_clear_password";

fn io(e: std::io::Error) -> Error {
    Error::new(format!("Could not reach the database: {e}"))
}

fn malformed() -> Error {
    Error::new("The server sent a reply QueryTap cannot read.")
}

/// The message of an error packet, without the code and SQLSTATE.
fn server_error(payload: &[u8]) -> Error {
    let mut r = Reader(payload.get(1..).unwrap_or_default());
    let _code = r.u16();
    let mut rest = r.rest();
    if rest.first() == Some(&b'#') && rest.len() >= 6 {
        rest = &rest[6..];
    }
    Error::new(String::from_utf8_lossy(rest).into_owned())
}

pub struct Client {
    stream: Box<dyn Io>,
    seq: u8,
    pub server_version: String,
}

impl Client {
    pub fn mariadb(&self) -> bool {
        self.server_version.contains("MariaDB")
    }

    async fn read(&mut self) -> Result<Vec<u8>, Error> {
        read_packet(&mut *self.stream, &mut self.seq).await
    }

    async fn write(&mut self, payload: &[u8]) -> Result<(), Error> {
        write_packet(&mut *self.stream, &mut self.seq, payload).await
    }

    pub async fn connect(target: &Target) -> Result<Self, Error> {
        let tcp = TcpStream::connect((target.host.as_str(), target.port))
            .await
            .map_err(io)?;
        tcp.set_nodelay(true).ok();
        let mut tcp = tcp;
        let mut seq = 0;
        let mut greeting = read_packet(&mut tcp, &mut seq).await?;
        let Some(hello) = edit_greeting(&mut greeting, 0, 0).map_err(|_| malformed())? else {
            return Err(server_error(&greeting));
        };
        let offered = hello.server_capabilities;
        if offered & CLIENT_PROTOCOL_41 == 0 {
            return Err(Error::new("The server is too old for QueryTap."));
        }
        let mut caps = CLIENT_LONG_PASSWORD
            | CLIENT_PROTOCOL_41
            | CLIENT_SECURE_CONNECTION
            | CLIENT_TRANSACTIONS
            | CLIENT_MULTI_RESULTS
            | CLIENT_PLUGIN_AUTH
            | CLIENT_PLUGIN_AUTH_LENENC_DATA
            | CLIENT_CONNECT_ATTRS;
        if !target.database.is_empty() {
            caps |= CLIENT_CONNECT_WITH_DB;
        }
        caps &= offered;

        let tls = target.tls.is_some();
        let stream: Box<dyn Io> = match &target.tls {
            None => Box::new(tcp),
            Some(upstream) => {
                if offered & CLIENT_SSL == 0 {
                    return Err(Error::new("The server does not accept TLS."));
                }
                caps |= CLIENT_SSL;
                write_packet(&mut tcp, &mut seq, &prefix(caps)).await?;
                let stream = upstream
                    .connector
                    .connect(upstream.server_name.clone(), tcp)
                    .await
                    .map_err(|e| Error::new(format!("TLS handshake failed: {e}")))?;
                Box::new(stream)
            }
        };
        let mut client = Self {
            stream,
            seq,
            server_version: hello.server_version.clone(),
        };

        let plugin = if client.mariadb() {
            NATIVE
        } else {
            CACHING_SHA2
        };
        let password = target.password.as_bytes();
        let mut login = prefix(caps);
        login.extend_from_slice(target.user.as_bytes());
        login.push(0);
        let response = scramble(plugin, password, &hello.nonce, tls);
        lenenc(&mut login, response.len());
        login.extend_from_slice(&response);
        if caps & CLIENT_CONNECT_WITH_DB != 0 {
            login.extend_from_slice(target.database.as_bytes());
            login.push(0);
        }
        login.extend_from_slice(plugin.as_bytes());
        login.push(0);
        if caps & CLIENT_CONNECT_ATTRS != 0 {
            let mut attrs = Vec::new();
            for part in ["program_name", "QueryTap EXPLAIN"] {
                lenenc(&mut attrs, part.len());
                attrs.extend_from_slice(part.as_bytes());
            }
            lenenc(&mut login, attrs.len());
            login.extend_from_slice(&attrs);
        }
        client.write(&login).await?;
        client
            .authenticate(plugin, password, hello.nonce, tls)
            .await
            .map_err(|e| Error::new(format!("Could not log in: {e}")))?;
        Ok(client)
    }

    async fn authenticate(
        &mut self,
        plugin: &str,
        password: &[u8],
        mut nonce: Vec<u8>,
        tls: bool,
    ) -> Result<(), Error> {
        let mut plugin = plugin.to_owned();
        loop {
            let packet = self.read().await?;
            match packet.first() {
                Some(0x00) => return Ok(()),
                Some(0xFF) => return Err(server_error(&packet)),
                Some(0xFE) => {
                    let mut r = Reader(&packet[1..]);
                    plugin = r.cstr();
                    let rest = r.rest();
                    nonce = rest.strip_suffix(&[0]).unwrap_or(rest).to_vec();
                    if plugin == CLEAR && !tls {
                        return Err(Error::new(
                            "The server wants the password in clear text. Turn on TLS for this listener.",
                        ));
                    }
                    if !matches!(plugin.as_str(), NATIVE | CACHING_SHA2 | SHA256 | CLEAR) {
                        return Err(Error::new(format!(
                            "QueryTap cannot log in with {plugin}. Use a user with mysql_native_password or caching_sha2_password."
                        )));
                    }
                    let response = scramble(&plugin, password, &nonce, tls);
                    self.write(&response).await?;
                }
                Some(0x01) if plugin == CACHING_SHA2 && packet.get(1) == Some(&3) => {}
                Some(0x01) if plugin == CACHING_SHA2 && packet.get(1) == Some(&4) => {
                    self.full_auth(password, &nonce, tls).await?;
                }
                Some(0x01) if plugin == SHA256 => {
                    // The server's public key, sent in answer to an empty response.
                    let encrypted =
                        encrypt_password(password, &nonce, &packet[1..]).map_err(Error::new)?;
                    self.write(&encrypted).await?;
                }
                _ => return Err(malformed()),
            }
        }
    }

    async fn full_auth(&mut self, password: &[u8], nonce: &[u8], tls: bool) -> Result<(), Error> {
        if tls {
            let mut clear = password.to_vec();
            clear.push(0);
            return self.write(&clear).await;
        }
        self.write(&[0x02]).await?;
        let key = self.read().await?;
        if key.first() != Some(&0x01) {
            return Err(if key.first() == Some(&0xFF) {
                server_error(&key)
            } else {
                malformed()
            });
        }
        let encrypted = encrypt_password(password, nonce, &key[1..]).map_err(Error::new)?;
        self.write(&encrypted).await
    }

    /// Runs a statement with the text protocol. The rows of a result set, each value as text;
    /// no rows for a statement that only answers OK.
    pub async fn query(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, Error> {
        self.seq = 0;
        let mut payload = vec![COM_QUERY];
        payload.extend_from_slice(sql.as_bytes());
        self.write(&payload).await?;
        let first = self.read().await?;
        match first.first() {
            Some(0x00) => return Ok(Vec::new()),
            Some(0xFF) => return Err(server_error(&first)),
            Some(0xFB) => return Err(Error::new("The server asked for a local file.")),
            _ => {}
        }
        let columns = Reader(&first).lenenc_int().map_err(|_| malformed())?;
        for _ in 0..columns {
            self.read().await?;
        }
        // The EOF packet after the column definitions.
        self.read().await?;
        let mut rows = Vec::new();
        loop {
            let packet = self.read().await?;
            match packet.first() {
                Some(0xFE) if packet.len() < 9 => return Ok(rows),
                Some(0xFF) => return Err(server_error(&packet)),
                _ => {}
            }
            let mut r = Reader(&packet);
            let mut row = Vec::new();
            for _ in 0..columns {
                let value = r.lenenc_bytes().map_err(|_| malformed())?;
                row.push(value.map(|v| String::from_utf8_lossy(v).into_owned()));
            }
            rows.push(row);
        }
    }
}

async fn read_packet<S>(stream: &mut S, seq: &mut u8) -> Result<Vec<u8>, Error>
where
    S: tokio::io::AsyncRead + Unpin + ?Sized,
{
    let mut payload = Vec::new();
    loop {
        let mut header = [0u8; 4];
        stream.read_exact(&mut header).await.map_err(io)?;
        let len =
            usize::from(header[0]) | usize::from(header[1]) << 8 | usize::from(header[2]) << 16;
        *seq = header[3].wrapping_add(1);
        let start = payload.len();
        payload.resize(start + len, 0);
        stream.read_exact(&mut payload[start..]).await.map_err(io)?;
        if len < MAX_PAYLOAD {
            return Ok(payload);
        }
    }
}

async fn write_packet<S>(stream: &mut S, seq: &mut u8, payload: &[u8]) -> Result<(), Error>
where
    S: tokio::io::AsyncWrite + Unpin + ?Sized,
{
    let mut out = Vec::with_capacity(payload.len() + 8);
    let mut rest = payload;
    loop {
        let (chunk, tail) = rest.split_at(rest.len().min(MAX_PAYLOAD));
        out.extend_from_slice(&encode(*seq, chunk));
        *seq = seq.wrapping_add(1);
        rest = tail;
        // A payload that fills the last packet exactly ends with an empty one.
        if chunk.len() < MAX_PAYLOAD {
            break;
        }
    }
    stream.write_all(&out).await.map_err(io)?;
    stream.flush().await.map_err(io)
}

/// Capabilities, maximum packet size, character set and 23 reserved bytes: the start of the
/// login packet and the whole of an SSL request.
fn prefix(caps: u32) -> Vec<u8> {
    let mut p = caps.to_le_bytes().to_vec();
    p.extend_from_slice(&(16u32 << 20).to_le_bytes());
    p.push(CHARSET);
    p.extend_from_slice(&[0; 23]);
    p
}

fn lenenc(out: &mut Vec<u8>, n: usize) {
    match n {
        0..=250 => out.push(n as u8),
        251..=0xFFFF => {
            out.push(0xFC);
            out.extend_from_slice(&(n as u16).to_le_bytes());
        }
        0x1_0000..=0xFF_FFFF => {
            out.push(0xFD);
            out.extend_from_slice(&(n as u32).to_le_bytes()[..3]);
        }
        _ => {
            out.push(0xFE);
            out.extend_from_slice(&(n as u64).to_le_bytes());
        }
    }
}

fn xor(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.iter().zip(b).map(|(x, y)| x ^ y).collect()
}

/// The auth response `plugin` expects for `password` and the server's scramble.
pub fn scramble(plugin: &str, password: &[u8], nonce: &[u8], tls: bool) -> Vec<u8> {
    let nonce = &nonce[..nonce.len().min(20)];
    match plugin {
        _ if password.is_empty() => Vec::new(),
        NATIVE => {
            let one = Sha1::digest(password);
            let two = Sha1::digest(one);
            let mut h = Sha1::new();
            h.update(nonce);
            h.update(two);
            xor(&one, &h.finalize())
        }
        CACHING_SHA2 => {
            let one = Sha256::digest(password);
            let two = Sha256::digest(one);
            let mut h = Sha256::new();
            h.update(two);
            h.update(nonce);
            xor(&one, &h.finalize())
        }
        // Over TLS the password goes as it is; otherwise ask for the server's key first.
        SHA256 | CLEAR if tls => [password, &[0]].concat(),
        SHA256 => vec![0x01],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::hash::{BuildHasher, Hasher};

    use sha1::{Digest, Sha1};

    use super::{CACHING_SHA2, NATIVE, scramble, xor};

    /// Fresh bytes per run, the way a server and a client pick a scramble and a password.
    fn random_bytes(n: usize) -> Vec<u8> {
        (0..n)
            .map(|_| {
                std::collections::hash_map::RandomState::new()
                    .build_hasher()
                    .finish() as u8
            })
            .collect()
    }

    #[test]
    fn empty_passwords_send_nothing() {
        assert!(scramble(NATIVE, &random_bytes(0), &random_bytes(20), false).is_empty());
    }

    #[test]
    fn native_scramble_passes_the_server_check() {
        let (password, nonce) = (random_bytes(12), random_bytes(20));
        let response = scramble(NATIVE, &password, &nonce, false);
        // The server stores SHA1(SHA1(password)) and checks SHA1(response XOR
        // SHA1(nonce + stored)) == stored.
        let stored = Sha1::digest(Sha1::digest(&password));
        let mut h = Sha1::new();
        h.update(&nonce);
        h.update(stored);
        let candidate = xor(&response, &h.finalize());
        assert_eq!(Sha1::digest(candidate).as_slice(), stored.as_slice());
        assert_eq!(scramble(CACHING_SHA2, &password, &nonce, false).len(), 32);
    }
}
