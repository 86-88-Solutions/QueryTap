use super::{DecodeError, Reader};

pub const MAX_LEN: usize = 10_000;

const SSL_REQUEST: i32 = 80_877_103;
const GSSENC_REQUEST: i32 = 80_877_104;
const CANCEL_REQUEST: i32 = 80_877_102;

#[derive(Debug, PartialEq, Eq)]
pub enum Startup {
    /// SSLRequest. Answered with `S` when the listener accepts TLS, `N` otherwise.
    SslRequest,
    /// GSSENCRequest. Always answered with `N`.
    GssRequest,
    Cancel,
    Startup(Vec<(String, String)>),
}

/// Parses the body of an untyped startup-phase packet, after its 4 byte length.
pub fn parse(body: &[u8]) -> Result<Startup, DecodeError> {
    let mut r = Reader::new(body);
    match r.i32()? {
        SSL_REQUEST => Ok(Startup::SslRequest),
        GSSENC_REQUEST => Ok(Startup::GssRequest),
        CANCEL_REQUEST => Ok(Startup::Cancel),
        code if code >> 16 == 3 => {
            let mut params = Vec::new();
            loop {
                let key = r.cstr()?;
                if key.is_empty() {
                    break;
                }
                params.push((key.to_owned(), r.cstr()?.to_owned()));
            }
            Ok(Startup::Startup(params))
        }
        code => Err(DecodeError::new(format!("unsupported startup code {code}"))),
    }
}

/// An ErrorResponse a client shows as a normal connection error.
pub fn error_response(code: &str, message: &str) -> Vec<u8> {
    let mut body = Vec::new();
    for (field, value) in [
        (b'S', "FATAL"),
        (b'V', "FATAL"),
        (b'C', code),
        (b'M', message),
    ] {
        body.push(field);
        body.extend_from_slice(value.as_bytes());
        body.push(0);
    }
    body.push(0);
    let mut msg = vec![b'E'];
    msg.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
    msg.extend(body);
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_startup_parameters() {
        let mut body = 196_608i32.to_be_bytes().to_vec();
        body.extend_from_slice(b"user\0app\0database\0orders\0\0");
        assert_eq!(
            parse(&body).unwrap(),
            Startup::Startup(vec![
                ("user".into(), "app".into()),
                ("database".into(), "orders".into())
            ])
        );
    }

    #[test]
    fn recognises_special_requests() {
        assert_eq!(
            parse(&SSL_REQUEST.to_be_bytes()).unwrap(),
            Startup::SslRequest
        );
        assert_eq!(
            parse(&GSSENC_REQUEST.to_be_bytes()).unwrap(),
            Startup::GssRequest
        );
        let mut cancel = CANCEL_REQUEST.to_be_bytes().to_vec();
        cancel.extend_from_slice(&[0; 8]);
        assert_eq!(parse(&cancel).unwrap(), Startup::Cancel);
        assert!(parse(&1234i32.to_be_bytes()).is_err());
    }
}
