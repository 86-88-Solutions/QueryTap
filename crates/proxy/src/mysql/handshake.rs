//! The connection phase: the server greeting, which the proxy edits, and the client's login.

use super::packet::{Reader, encode};
use crate::pg::DecodeError;

pub const CLIENT_LONG_PASSWORD: u32 = 1;
pub const CLIENT_CONNECT_WITH_DB: u32 = 1 << 3;
pub const CLIENT_COMPRESS: u32 = 1 << 5;
pub const CLIENT_PROTOCOL_41: u32 = 1 << 9;
pub const CLIENT_SSL: u32 = 1 << 11;
pub const CLIENT_SECURE_CONNECTION: u32 = 1 << 15;
pub const CLIENT_MULTI_RESULTS: u32 = 1 << 17;
pub const CLIENT_PLUGIN_AUTH: u32 = 1 << 19;
pub const CLIENT_CONNECT_ATTRS: u32 = 1 << 20;
pub const CLIENT_PLUGIN_AUTH_LENENC_DATA: u32 = 1 << 21;
pub const CLIENT_DEPRECATE_EOF: u32 = 1 << 24;
pub const CLIENT_OPTIONAL_RESULTSET_METADATA: u32 = 1 << 25;
pub const CLIENT_ZSTD_COMPRESSION: u32 = 1 << 26;
pub const CLIENT_QUERY_ATTRIBUTES: u32 = 1 << 27;

/// Capabilities the proxy removes from the greeting so it can read every packet: compression,
/// result sets without metadata and query attributes.
pub const STRIPPED: u32 = CLIENT_COMPRESS
    | CLIENT_OPTIONAL_RESULTSET_METADATA
    | CLIENT_ZSTD_COMPRESSION
    | CLIENT_QUERY_ATTRIBUTES;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Greeting {
    pub server_version: String,
    pub connection_id: u32,
    /// Capabilities the server offered.
    pub server_capabilities: u32,
    /// Capabilities after the edit.
    pub capabilities: u32,
    /// The scramble the server sent for password authentication.
    pub nonce: Vec<u8>,
}

/// Parses the server greeting, removes `strip` from its capabilities and adds `add`, in place.
/// MariaDB's extended capabilities are cleared too. `Ok(None)` when the server sent an error.
pub fn edit_greeting(
    payload: &mut [u8],
    strip: u32,
    add: u32,
) -> Result<Option<Greeting>, DecodeError> {
    if payload.first() == Some(&0xFF) {
        return Ok(None);
    }
    let mut r = Reader(payload);
    if r.u8()? != 10 {
        return Err(DecodeError::new("unsupported MySQL protocol version"));
    }
    let server_version = r.cstr();
    let connection_id = r.u32()?;
    let mut nonce = r.bytes(8)?.to_vec();
    r.bytes(1)?;
    let lower_at = payload.len() - r.0.len();
    let mut r = Reader(&payload[lower_at..]);
    let lower = r.u16()?;
    let mut capabilities = u32::from(lower);
    let mut upper_at = None;
    if !r.is_empty() {
        r.bytes(1 + 2)?;
        upper_at = Some(payload.len() - r.0.len());
        capabilities |= u32::from(r.u16()?) << 16;
    }
    let server_capabilities = capabilities;
    let capabilities = (capabilities & !strip) | add;
    payload[lower_at..lower_at + 2].copy_from_slice(&(capabilities as u16).to_le_bytes());
    if let Some(at) = upper_at {
        payload[at..at + 2].copy_from_slice(&((capabilities >> 16) as u16).to_le_bytes());
        // Auth data length, then 6 reserved bytes and 4 bytes of MariaDB capabilities.
        let ext = at + 2 + 1 + 6;
        if capabilities & CLIENT_LONG_PASSWORD == 0 && payload.len() >= ext + 4 {
            payload[ext..ext + 4].fill(0);
        }
        // The rest of the scramble follows, NUL terminated.
        if let Some(rest) = payload.get(ext + 4..) {
            let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
            nonce.extend_from_slice(&rest[..end.min(12)]);
        }
    }
    Ok(Some(Greeting {
        server_version,
        connection_id,
        server_capabilities,
        capabilities,
        nonce,
    }))
}

/// What the client sent in its handshake response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Login {
    pub capabilities: u32,
    /// A short `SSLRequest`: the client wants TLS before it sends the rest.
    pub ssl_request: bool,
    pub user: Option<String>,
    pub database: Option<String>,
    pub attributes: Vec<(String, String)>,
}

impl Login {
    pub fn attribute(&self, key: &str) -> Option<String> {
        self.attributes
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }
}

/// Removes `strip` from the capabilities in the client's login packet and adds `add`, in place. Clients may
/// ask for features the greeting no longer offers, and the server would then expect them.
pub fn edit_login(payload: &mut [u8], strip: u32, add: u32) {
    if payload.len() >= 4 {
        let caps = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
        payload[..4].copy_from_slice(&((caps & !strip) | add).to_le_bytes());
    } else if payload.len() >= 2 {
        let caps = u16::from_le_bytes([payload[0], payload[1]]) & !(strip as u16);
        payload[..2].copy_from_slice(&caps.to_le_bytes());
    }
}

pub fn parse_login(payload: &[u8]) -> Result<Login, DecodeError> {
    let mut r = Reader(payload);
    let capabilities = if payload.len() >= 4 {
        r.u32()?
    } else {
        u32::from(r.u16()?)
    };
    let mut login = Login {
        capabilities,
        ..Login::default()
    };
    if capabilities & CLIENT_PROTOCOL_41 == 0 {
        return Ok(login);
    }
    r.bytes(4 + 1 + 23)?;
    if r.is_empty() {
        login.ssl_request = capabilities & CLIENT_SSL != 0;
        return Ok(login);
    }
    login.user = Some(r.cstr());
    if capabilities & CLIENT_PLUGIN_AUTH_LENENC_DATA != 0 {
        r.lenenc_bytes()?;
    } else if capabilities & CLIENT_SECURE_CONNECTION != 0 {
        let n = r.u8()?;
        r.bytes(n.into())?;
    } else {
        r.cstr();
    }
    if capabilities & CLIENT_CONNECT_WITH_DB != 0 && !r.is_empty() {
        login.database = Some(r.cstr()).filter(|d| !d.is_empty());
    }
    if capabilities & CLIENT_PLUGIN_AUTH != 0 && !r.is_empty() {
        r.cstr();
    }
    if capabilities & CLIENT_CONNECT_ATTRS != 0 && !r.is_empty() {
        let len = r.lenenc_int()? as usize;
        let mut attrs = Reader(r.bytes(len.min(r.0.len()))?);
        while !attrs.is_empty() {
            let key = attrs.lenenc_str()?;
            let value = attrs.lenenc_str()?;
            login.attributes.push((key, value));
        }
    }
    Ok(login)
}

/// The short packet a client sends to start TLS: the login packet's first 32 bytes, with
/// `CLIENT_SSL` set.
pub fn ssl_request(login: &[u8], capabilities: u32) -> Vec<u8> {
    let mut p = (capabilities | CLIENT_SSL).to_le_bytes().to_vec();
    p.extend_from_slice(login.get(4..9).unwrap_or(&[0, 0, 0, 1, 33]));
    p.resize(32, 0);
    p
}

/// The password a client sent in clear text, encrypted the way `caching_sha2_password` expects
/// on a connection without TLS: XOR with the scramble, then RSA-OAEP with the server's key.
pub fn encrypt_password(password: &[u8], nonce: &[u8], pem: &[u8]) -> Result<Vec<u8>, String> {
    use rsa::pkcs1::DecodeRsaPublicKey;
    use rsa::pkcs8::DecodePublicKey;
    let pem = std::str::from_utf8(pem).map_err(|_| "the server key is not text")?;
    let pem = pem.trim_end_matches('\0');
    let key = rsa::PublicKey::from_public_key_pem(pem)
        .or_else(|_| rsa::PublicKey::from_pkcs1_pem(pem))
        .map_err(|e| format!("the server key cannot be read: {e}"))?;
    let mut plain = password.to_vec();
    if plain.last() != Some(&0) {
        plain.push(0);
    }
    if !nonce.is_empty() {
        for (i, b) in plain.iter_mut().enumerate() {
            *b ^= nonce[i % nonce.len()];
        }
    }
    key.oaep_encrypt::<sha1::Sha1>(&plain)
        .map_err(|e| format!("could not encrypt the password: {e}"))
}

/// The proxy's own RSA key, made on first use. A client without TLS asks for the server's key
/// to encrypt its password; when the server connection uses TLS the proxy hands out this key
/// instead, decrypts the password and sends it to the server over TLS.
pub fn proxy_key() -> Result<&'static (rsa::PrivateKey, Vec<u8>), String> {
    use rsa::Generate;
    use rsa::pkcs8::{EncodePublicKey, LineEnding};
    static KEY: std::sync::OnceLock<(rsa::PrivateKey, Vec<u8>)> = std::sync::OnceLock::new();
    if let Some(key) = KEY.get() {
        return Ok(key);
    }
    let key =
        rsa::PrivateKey::try_generate().map_err(|e| format!("could not make an RSA key: {e}"))?;
    let pem = key
        .to_public_key()
        .to_public_key_pem(LineEnding::LF)
        .map_err(|e| format!("could not encode the RSA key: {e}"))?;
    Ok(KEY.get_or_init(|| (key, pem.into_bytes())))
}

/// Decrypts a password a client encrypted with [`proxy_key`] and returns it in clear, NUL
/// terminated, the way a client on TLS sends it.
pub fn decrypt_password(encrypted: &[u8], nonce: &[u8]) -> Result<Vec<u8>, String> {
    let (key, _) = proxy_key()?;
    let mut plain = key
        .oaep_decrypt::<sha1::Sha1>(encrypted)
        .map_err(|e| format!("could not decrypt the password: {e}"))?;
    if !nonce.is_empty() {
        for (i, b) in plain.iter_mut().enumerate() {
            *b ^= nonce[i % nonce.len()];
        }
    }
    Ok(plain)
}

/// An error packet a client shows as a normal connection error.
/// With `seq` 0 the packet stands in for the greeting; clients read it before they agree on
/// the protocol, so it carries no SQLSTATE.
pub fn error_packet(seq: u8, code: u16, sqlstate: &str, message: &str) -> Vec<u8> {
    let mut payload = vec![0xFF];
    payload.extend_from_slice(&code.to_le_bytes());
    if seq != 0 {
        payload.push(b'#');
        payload.extend_from_slice(sqlstate.as_bytes());
    }
    payload.extend_from_slice(message.as_bytes());
    encode(seq, &payload)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A MySQL 8 style greeting with every capability the proxy might strip.
    pub fn greeting(capabilities: u32) -> Vec<u8> {
        let mut p = vec![10];
        p.extend_from_slice(b"8.4.3\0");
        p.extend_from_slice(&42u32.to_le_bytes());
        p.extend_from_slice(b"abcdefgh\0");
        p.extend_from_slice(&(capabilities as u16).to_le_bytes());
        p.push(255);
        p.extend_from_slice(&2u16.to_le_bytes());
        p.extend_from_slice(&((capabilities >> 16) as u16).to_le_bytes());
        p.push(21);
        p.extend_from_slice(&[0; 6]);
        p.extend_from_slice(&[0xAA; 4]);
        p.extend_from_slice(b"ijklmnopqrst\0caching_sha2_password\0");
        p
    }

    pub fn login(user: &str, database: Option<&str>, attrs: &[(&str, &str)]) -> Vec<u8> {
        let mut caps = CLIENT_PROTOCOL_41
            | CLIENT_SECURE_CONNECTION
            | CLIENT_PLUGIN_AUTH
            | CLIENT_PLUGIN_AUTH_LENENC_DATA
            | CLIENT_DEPRECATE_EOF
            | CLIENT_MULTI_RESULTS;
        if database.is_some() {
            caps |= CLIENT_CONNECT_WITH_DB;
        }
        if !attrs.is_empty() {
            caps |= CLIENT_CONNECT_ATTRS;
        }
        let mut p = caps.to_le_bytes().to_vec();
        p.extend_from_slice(&(1u32 << 24).to_le_bytes());
        p.push(255);
        p.extend_from_slice(&[0; 23]);
        p.extend_from_slice(user.as_bytes());
        p.push(0);
        p.extend_from_slice(&[3, 1, 2, 3]);
        if let Some(db) = database {
            p.extend_from_slice(db.as_bytes());
            p.push(0);
        }
        p.extend_from_slice(b"caching_sha2_password\0");
        if !attrs.is_empty() {
            let mut a = Vec::new();
            for (k, v) in attrs {
                a.push(k.len() as u8);
                a.extend_from_slice(k.as_bytes());
                a.push(v.len() as u8);
                a.extend_from_slice(v.as_bytes());
            }
            p.push(a.len() as u8);
            p.extend(a);
        }
        p
    }

    #[test]
    fn strips_capabilities_from_the_greeting() {
        let all = CLIENT_PROTOCOL_41 | CLIENT_SSL | STRIPPED | CLIENT_DEPRECATE_EOF;
        let mut payload = greeting(all);
        let g = edit_greeting(&mut payload, STRIPPED, 0).unwrap().unwrap();
        assert_eq!(g.nonce, b"abcdefghijklmnopqrst");
        assert_eq!(g.server_version, "8.4.3");
        assert_eq!(g.connection_id, 42);
        assert_eq!(
            g.capabilities,
            CLIENT_PROTOCOL_41 | CLIENT_SSL | CLIENT_DEPRECATE_EOF
        );
        let again = edit_greeting(&mut payload.clone(), 0, 0).unwrap().unwrap();
        assert_eq!(again.capabilities, g.capabilities);
        // MariaDB capabilities are cleared because CLIENT_LONG_PASSWORD is not set.
        assert!(!payload.windows(4).any(|w| w == [0xAA; 4]));
    }

    #[test]
    fn passes_greeting_errors_through() {
        let mut payload = b"\xFF\x10\x04Too many connections".to_vec();
        assert_eq!(edit_greeting(&mut payload, STRIPPED, 0).unwrap(), None);
    }

    #[test]
    fn reads_user_database_and_attributes() {
        let payload = login("app", Some("shop"), &[("program_name", "mysql")]);
        let login = parse_login(&payload).unwrap();
        assert_eq!(login.user.as_deref(), Some("app"));
        assert_eq!(login.database.as_deref(), Some("shop"));
        assert_eq!(login.attribute("program_name").as_deref(), Some("mysql"));
        assert!(!login.ssl_request);
    }

    #[test]
    fn strips_capabilities_from_the_login() {
        let mut payload = login("app", None, &[]);
        let caps = parse_login(&payload).unwrap().capabilities;
        payload[3] |= (CLIENT_QUERY_ATTRIBUTES >> 24) as u8;
        edit_login(&mut payload, STRIPPED, 0);
        assert_eq!(parse_login(&payload).unwrap().capabilities, caps);
    }

    #[test]
    fn round_trips_passwords_through_the_proxy_key() {
        use std::hash::{BuildHasher, Hasher};
        // A fresh nonce and password per run, the way a server and a client would pick them.
        let random = || {
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish()
        };
        let nonce: Vec<u8> = (0..20).map(|i| (random() >> (i % 8 * 8)) as u8).collect();
        let password = format!("{:x}", random()).into_bytes();
        let (_, pem) = proxy_key().unwrap();
        let encrypted = encrypt_password(&password, &nonce, pem).unwrap();
        let mut expected = password.clone();
        expected.push(0);
        assert_eq!(decrypt_password(&encrypted, &nonce).unwrap(), expected);
    }

    #[test]
    fn recognises_ssl_requests() {
        let mut payload = (CLIENT_PROTOCOL_41 | CLIENT_SSL).to_le_bytes().to_vec();
        payload.extend_from_slice(&[0; 28]);
        assert!(parse_login(&payload).unwrap().ssl_request);
    }
}
