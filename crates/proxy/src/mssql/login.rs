//! The prelogin and login messages that open a connection.

use super::packet::{HEADER, LOGIN7, PRELOGIN, RESPONSE, Reader, encode, utf16};

const VERSION: u8 = 0;
const ENCRYPTION: u8 = 1;
const MARS: u8 = 4;
const TERMINATOR: u8 = 0xFF;

/// Protocol versions, as a login names them.
const TDS74: u32 = 0x7400_0004;
const TDS8: u32 = 0x0800_0000;

/// Encryption values in the prelogin messages.
pub const OFF: u8 = 0;
pub const ON: u8 = 1;
pub const NOT_SUPPORTED: u8 = 2;
pub const REQUIRED: u8 = 3;
/// Added to the values above by clients that hold a certificate.
pub const CLIENT_CERTIFICATE: u8 = 0x80;

/// The options of a prelogin payload: type, offset and length.
fn options(payload: &[u8]) -> impl Iterator<Item = (u8, usize, usize)> + '_ {
    payload
        .chunks(5)
        .take_while(|c| c[0] != TERMINATOR)
        .filter_map(|c| {
            let &[kind, o1, o2, l1, l2] = c else {
                return None;
            };
            let at = |a, b| usize::from(u16::from_be_bytes([a, b]));
            Some((kind, at(o1, o2), at(l1, l2)))
        })
}

fn option(payload: &[u8], wanted: u8) -> Option<usize> {
    options(payload)
        .find(|&(kind, at, len)| kind == wanted && len > 0 && at < payload.len())
        .map(|(_, at, _)| at)
}

/// Replaces the encryption option of a prelogin packet and returns what it was.
pub fn set_encryption(packet: &mut [u8], value: u8) -> Option<u8> {
    let payload = packet.get_mut(HEADER..)?;
    let at = option(payload, ENCRYPTION)?;
    Some(std::mem::replace(&mut payload[at], value))
}

/// Whether a prelogin packet asks for, or grants, multiple active result sets.
pub fn mars(packet: &[u8]) -> bool {
    let payload = packet.get(HEADER..).unwrap_or_default();
    option(payload, MARS).is_some_and(|at| payload[at] == 1)
}

/// Servers before 2022 refuse a login that names protocol 8.0. Only strict encryption sets that
/// version apart from 7.4, and the server side settles its own encryption.
pub fn use_classic_version(login: &mut [u8]) {
    if let Some(version) = login.get_mut(HEADER + 4..HEADER + 8)
        && version == TDS8.to_le_bytes()
    {
        version.copy_from_slice(&TDS74.to_le_bytes());
    }
}

/// The prelogin message of QueryTap's own connections.
pub fn prelogin() -> Vec<u8> {
    let mut payload = vec![VERSION, 0, 11, 0, 6, ENCRYPTION, 0, 17, 0, 1, TERMINATOR];
    payload.extend_from_slice(&[0, 0, 0, 0, 0, 0, OFF]);
    encode(PRELOGIN, &payload)
}

/// A server's prelogin answer without encryption, for when there is no server to ask.
pub fn prelogin_answer() -> Vec<u8> {
    let mut payload = vec![VERSION, 0, 11, 0, 6, ENCRYPTION, 0, 17, 0, 1, TERMINATOR];
    payload.extend_from_slice(&[16, 0, 0, 0, 0, 0, NOT_SUPPORTED]);
    encode(RESPONSE, &payload)
}

/// An error that ends the login.
pub fn error_response(number: u32, message: &str) -> Vec<u8> {
    let text: Vec<u16> = message.encode_utf16().take(2000).collect();
    let server = "QueryTap";
    let mut body = Vec::new();
    body.extend_from_slice(&number.to_le_bytes());
    body.extend_from_slice(&[1, 16]);
    body.extend_from_slice(&(text.len() as u16).to_le_bytes());
    body.extend(text.iter().flat_map(|u| u.to_le_bytes()));
    body.push(server.len() as u8);
    body.extend(server.encode_utf16().flat_map(u16::to_le_bytes));
    body.push(0);
    body.extend_from_slice(&0u32.to_le_bytes());
    let mut payload = vec![0xAA];
    payload.extend_from_slice(&(body.len() as u16).to_le_bytes());
    payload.extend(body);
    // DONE with the error flag.
    payload.extend_from_slice(&[0xFD, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    encode(RESPONSE, &payload)
}

/// A SQL login, and the name the session shows on the server.
#[derive(Clone, Copy)]
pub struct Credentials<'a> {
    pub user: &'a str,
    pub password: &'a str,
    pub database: &'a str,
    pub application: &'a str,
}

const LOGIN_SIZE: usize = 94;
/// Report the database, and fail the login when it does not exist.
const USE_DATABASE: u8 = 0x20 | 0x40;
/// Start with the ANSI settings that database drivers use, so plans match theirs.
const ODBC: u8 = 0x02;

pub fn login_message(server: &str, login: Credentials) -> Vec<u8> {
    let mut b = vec![0; LOGIN_SIZE];
    b[4..8].copy_from_slice(&TDS74.to_le_bytes());
    b[8..12].copy_from_slice(&4096u32.to_le_bytes());
    b[24] = USE_DATABASE;
    b[25] = ODBC;
    // The server hangs up on an offset outside the message, even of an empty field.
    for (at, text) in [
        (36, ""),
        (40, login.user),
        (44, login.password),
        (48, login.application),
        (52, server),
        (56, ""),
        (60, ""),
        (64, ""),
        (68, login.database),
        (78, ""),
        (82, ""),
        (86, ""),
    ] {
        let start = b.len() as u16;
        let mut bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        if at == 44 {
            for byte in &mut bytes {
                *byte = byte.rotate_left(4) ^ 0xA5;
            }
        }
        b[at..at + 2].copy_from_slice(&start.to_le_bytes());
        b[at + 2..at + 4].copy_from_slice(&((bytes.len() / 2) as u16).to_le_bytes());
        b.extend(bytes);
    }
    let len = b.len() as u32;
    b[..4].copy_from_slice(&len.to_le_bytes());
    encode(LOGIN7, &b)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Login {
    /// `None` when the client signs in with a Windows or Entra account.
    pub user: Option<String>,
    /// The client signs in with its Windows account.
    pub windows: bool,
    pub database: Option<String>,
    pub application: Option<String>,
}

/// Reads a login payload. Missing or malformed fields are `None`.
pub fn parse_login(payload: &[u8]) -> Login {
    let field = |at: usize| {
        let mut r = Reader(payload.get(at..)?);
        let start = usize::from(r.u16().ok()?);
        let len = usize::from(r.u16().ok()?) * 2;
        let text = utf16(payload.get(start..start + len)?);
        (!text.is_empty()).then_some(text)
    };
    Login {
        user: field(40),
        windows: payload.get(25).is_some_and(|flags| flags & 0x80 != 0),
        application: field(48),
        database: field(68),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_the_encryption_option() {
        let mut packet = prelogin_answer();
        assert_eq!(set_encryption(&mut packet, 1), Some(NOT_SUPPORTED));
        assert_eq!(set_encryption(&mut packet, 0), Some(1));
        assert!(!mars(&packet));
        let mars_on = encode(PRELOGIN, &[MARS, 0, 6, 0, 1, TERMINATOR, 1]);
        assert!(mars(&mars_on));
    }

    #[test]
    fn survives_malformed_prelogin() {
        for payload in [&[][..], &[1], &[1, 0, 200, 0, 1, 255], &[1, 0, 6, 0]] {
            let mut packet = encode(PRELOGIN, payload);
            assert_eq!(set_encryption(&mut packet, 0), None);
        }
    }

    #[test]
    fn replaces_protocol_8_only() {
        for (version, expected) in [(TDS8, TDS74), (0x7300_000B, 0x7300_000B)] {
            let mut login = vec![0; HEADER + 4];
            login.extend_from_slice(&u32::to_le_bytes(version));
            use_classic_version(&mut login);
            assert_eq!(login[HEADER + 4..], u32::to_le_bytes(expected));
        }
    }

    #[test]
    fn writes_a_login() {
        let message = login_message(
            "db",
            Credentials {
                user: "app",
                password: "a",
                database: "shop",
                application: "QueryTap",
            },
        );
        let payload = &message[HEADER..];
        assert_eq!(payload[..4], (payload.len() as u32).to_le_bytes());
        let login = parse_login(payload);
        assert_eq!(login.user.as_deref(), Some("app"));
        assert_eq!(login.database.as_deref(), Some("shop"));
        assert_eq!(login.application.as_deref(), Some("QueryTap"));
        let at = usize::from(payload[44]);
        assert_eq!(payload[at..at + 2], [0xB3, 0xA5]);
    }

    #[test]
    fn reads_the_login() {
        let mut payload = vec![0; 94];
        payload[25] = 0x80;
        for (at, text) in [(40, "app"), (48, "shop api"), (68, "")] {
            let start = payload.len() as u16;
            payload[at..at + 2].copy_from_slice(&start.to_le_bytes());
            payload[at + 2..at + 4].copy_from_slice(&(text.len() as u16).to_le_bytes());
            payload.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        }
        assert_eq!(
            parse_login(&payload),
            Login {
                user: Some("app".into()),
                windows: true,
                application: Some("shop api".into()),
                database: None,
            }
        );
        assert_eq!(parse_login(&[1, 2, 3]), Login::default());
    }
}
