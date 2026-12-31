//! TDS packets, the MARS session layer (SMP) that wraps them, and a little-endian reader.

use crate::pg::DecodeError;

pub const HEADER: usize = 8;
const SMP_HEADER: usize = 16;
const SMP_ID: u8 = 0x53;

pub const SQL_BATCH: u8 = 0x01;
pub const RPC: u8 = 0x03;
pub const RESPONSE: u8 = 0x04;
pub const ATTENTION: u8 = 0x06;
pub const BULK_LOAD: u8 = 0x07;
pub const TRANSACTION: u8 = 0x0E;
pub const LOGIN7: u8 = 0x10;
pub const PRELOGIN: u8 = 0x12;

const END_OF_MESSAGE: u8 = 0x01;
const RESET_CONNECTION: u8 = 0x08;
const RESET_KEEP_TRANSACTION: u8 = 0x10;

/// Why a value could not be read.
#[derive(Debug)]
pub enum Stop {
    /// The bytes seen so far end inside the value.
    Short,
    Bad(DecodeError),
}

impl From<DecodeError> for Stop {
    fn from(e: DecodeError) -> Self {
        Self::Bad(e)
    }
}

pub fn bad<T>(message: impl Into<String>) -> Res<T> {
    Err(Stop::Bad(DecodeError::new(message)))
}

pub type Res<T> = Result<T, Stop>;

/// Bounds-checked little-endian reader.
#[derive(Debug, Clone)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn bytes(&mut self, n: usize) -> Res<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(Stop::Short)?;
        self.0 = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Res<[u8; N]> {
        let (head, tail) = self.0.split_first_chunk().ok_or(Stop::Short)?;
        self.0 = tail;
        Ok(*head)
    }

    pub fn u8(&mut self) -> Res<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Res<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Res<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// Text of `n` UTF-16 units.
    fn text(&mut self, n: usize) -> Res<String> {
        Ok(utf16(self.bytes(n * 2)?))
    }

    /// `B_VARCHAR`: text with a one-byte length.
    pub fn short_text(&mut self) -> Res<String> {
        let n = self.u8()?;
        self.text(n.into())
    }

    /// `US_VARCHAR`: text with a two-byte length.
    pub fn long_text(&mut self) -> Res<String> {
        let n = self.u16()?;
        self.text(n.into())
    }
}

pub fn utf16(bytes: &[u8]) -> String {
    char::decode_utf16(bytes.as_chunks().0.iter().map(|&b| u16::from_le_bytes(b)))
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// The fields of a packet header the decoder uses.
#[derive(Debug, Clone, Copy)]
pub struct Header {
    pub kind: u8,
    status: u8,
    /// Payload length.
    pub len: usize,
    /// The server process that serves the session. Zero in packets from the client.
    pub spid: u16,
}

impl Header {
    pub fn parse(b: &[u8; HEADER]) -> Result<Self, DecodeError> {
        let len = usize::from(u16::from_be_bytes([b[2], b[3]]));
        Ok(Self {
            kind: b[0],
            status: b[1],
            len: len
                .checked_sub(HEADER)
                .ok_or_else(|| DecodeError::new("invalid packet length"))?,
            spid: u16::from_be_bytes([b[4], b[5]]),
        })
    }

    pub fn last(&self) -> bool {
        self.status & END_OF_MESSAGE != 0
    }
}

/// Finds packet boundaries in a byte stream.
#[derive(Debug, Default)]
pub struct Packets {
    head: [u8; HEADER],
    have: usize,
    current: Option<(Header, usize)>,
}

/// Part of a packet's payload.
pub struct Piece<'a> {
    pub header: Header,
    pub data: &'a [u8],
    /// These are the packet's last bytes.
    pub end: bool,
}

impl Packets {
    /// The next piece of `data`, or `None` once it is used up.
    pub fn next<'a>(&mut self, data: &mut &'a [u8]) -> Result<Option<Piece<'a>>, DecodeError> {
        let (header, left) = match self.current {
            Some(current) => current,
            None => {
                let n = (HEADER - self.have).min(data.len());
                self.head[self.have..self.have + n].copy_from_slice(&data[..n]);
                self.have += n;
                *data = &data[n..];
                if self.have < HEADER {
                    return Ok(None);
                }
                self.have = 0;
                let header = Header::parse(&self.head)?;
                (header, header.len)
            }
        };
        let (piece, rest) = data.split_at(left.min(data.len()));
        *data = rest;
        let left = left - piece.len();
        self.current = (left > 0).then_some((header, left));
        if left > 0 && piece.is_empty() {
            return Ok(None);
        }
        Ok(Some(Piece {
            header,
            data: piece,
            end: left == 0,
        }))
    }
}

/// A whole request from the client.
#[derive(Debug)]
pub struct Message {
    pub kind: u8,
    /// The payload, or its first bytes when it is longer than the framer keeps.
    pub data: Vec<u8>,
    pub complete: bool,
    /// The client took the connection from a pool and asks the server to reset it first.
    pub reset: bool,
    pub keep_transaction: bool,
}

/// Joins the packets of client requests, keeping at most `keep` bytes of each.
#[derive(Debug)]
pub struct Requests {
    keep: usize,
    packets: Packets,
    current: Option<Message>,
}

impl Requests {
    pub fn new(keep: usize) -> Self {
        Self {
            keep,
            packets: Packets::default(),
            current: None,
        }
    }

    pub fn push(&mut self, mut data: &[u8], out: &mut Vec<Message>) -> Result<(), DecodeError> {
        while let Some(piece) = self.packets.next(&mut data)? {
            let h = piece.header;
            let message = self.current.get_or_insert_with(|| Message {
                kind: h.kind,
                data: Vec::new(),
                complete: true,
                reset: h.status & (RESET_CONNECTION | RESET_KEEP_TRANSACTION) != 0,
                keep_transaction: h.status & RESET_KEEP_TRANSACTION != 0,
            });
            let keep = if matches!(message.kind, SQL_BATCH | RPC | TRANSACTION) {
                self.keep
            } else {
                0
            };
            let room = keep
                .saturating_sub(message.data.len())
                .min(piece.data.len());
            message.data.extend_from_slice(&piece.data[..room]);
            message.complete &= room == piece.data.len();
            if piece.end && h.last() {
                out.extend(self.current.take());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Smp {
    /// A new session, which replaces an older one with the same id.
    Open,
    Data,
    Close,
    Ack,
}

/// What a piece of a MARS connection is, its session and its bytes.
pub type SessionPiece<'a> = (Smp, u16, &'a [u8]);

/// Splits a MARS connection into its sessions.
#[derive(Debug, Default)]
pub struct Mux {
    head: [u8; SMP_HEADER],
    have: usize,
    current: Option<(u16, usize)>,
}

impl Mux {
    /// The next piece of `data`, or `None` once it is used up.
    pub fn next<'a>(
        &mut self,
        data: &mut &'a [u8],
    ) -> Result<Option<SessionPiece<'a>>, DecodeError> {
        if data.is_empty() {
            return Ok(None);
        }
        if let Some((session, left)) = self.current {
            let (piece, rest) = data.split_at(left.min(data.len()));
            *data = rest;
            let left = left - piece.len();
            self.current = (left > 0).then_some((session, left));
            return Ok(Some((Smp::Data, session, piece)));
        }
        let n = (SMP_HEADER - self.have).min(data.len());
        self.head[self.have..self.have + n].copy_from_slice(&data[..n]);
        self.have += n;
        *data = &data[n..];
        if self.have < SMP_HEADER {
            return Ok(None);
        }
        self.have = 0;
        let h = &self.head;
        let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        if h[0] != SMP_ID || len < SMP_HEADER {
            return Err(DecodeError::new("invalid MARS session header"));
        }
        let session = u16::from_le_bytes([h[2], h[3]]);
        let kind = match h[1] {
            0x01 => Smp::Open,
            0x04 => Smp::Close,
            0x08 => {
                self.current = (len > SMP_HEADER).then_some((session, len - SMP_HEADER));
                Smp::Data
            }
            _ => Smp::Ack,
        };
        Ok(Some((kind, session, &[])))
    }
}

/// Builds one packet that is a whole message.
/// A whole message, in packets of the size used before the login sets another one.
pub fn encode(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + HEADER);
    let mut rest = payload;
    let mut id = 1u8;
    loop {
        let (data, next) = rest.split_at(rest.len().min(4096 - HEADER));
        out.extend_from_slice(&[kind, u8::from(next.is_empty())]);
        out.extend_from_slice(&((data.len() + HEADER) as u16).to_be_bytes());
        out.extend_from_slice(&[0, 0, id, 0]);
        out.extend_from_slice(data);
        if next.is_empty() {
            return out;
        }
        rest = next;
        id = id.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requests(chunks: &[&[u8]], keep: usize) -> Vec<Message> {
        let mut framer = Requests::new(keep);
        let mut out = Vec::new();
        for chunk in chunks {
            framer.push(chunk, &mut out).unwrap();
        }
        out
    }

    #[test]
    fn joins_packets_in_any_chunking() {
        let mut first = encode(SQL_BATCH, b"abc");
        first[1] = RESET_CONNECTION;
        let stream = [first, encode(SQL_BATCH, b"de"), encode(ATTENTION, b"")].concat();
        for size in 1..stream.len() {
            let chunks: Vec<&[u8]> = stream.chunks(size).collect();
            let got = requests(&chunks, 100);
            assert_eq!(got.len(), 2, "chunks of {size}");
            assert_eq!(got[0].data, b"abcde");
            assert!(got[0].complete && got[0].reset && !got[0].keep_transaction);
            assert_eq!(got[1].kind, ATTENTION);
        }
    }

    #[test]
    fn keeps_the_start_of_a_long_request() {
        let got = requests(&[&encode(SQL_BATCH, b"abcdef")], 4);
        assert_eq!(got[0].data, b"abcd");
        assert!(!got[0].complete);
    }

    #[test]
    fn refuses_impossible_lengths() {
        let mut framer = Requests::new(10);
        assert!(
            framer
                .push(&[1, 1, 0, 4, 0, 0, 0, 0], &mut Vec::new())
                .is_err()
        );
    }

    #[test]
    fn splits_sessions_in_any_chunking() {
        let smp = |flags: u8, session: u16, data: &[u8]| {
            let mut out = vec![SMP_ID, flags];
            out.extend_from_slice(&session.to_le_bytes());
            out.extend_from_slice(&((data.len() + SMP_HEADER) as u32).to_le_bytes());
            out.extend_from_slice(&[0; 8]);
            out.extend_from_slice(data);
            out
        };
        let stream = [
            smp(1, 0, b""),
            smp(1, 1, b""),
            smp(8, 0, b"ab"),
            smp(8, 1, b"xyz"),
            smp(2, 1, b""),
            smp(8, 0, b"c"),
            smp(4, 0, b""),
        ]
        .concat();
        for size in 1..stream.len() {
            let mut mux = Mux::default();
            let mut data = [Vec::new(), Vec::new()];
            let mut kinds = Vec::new();
            for mut chunk in stream.chunks(size) {
                while !chunk.is_empty() {
                    if let Some((kind, session, bytes)) = mux.next(&mut chunk).unwrap() {
                        data[usize::from(session)].extend_from_slice(bytes);
                        if kind != Smp::Data {
                            kinds.push(kind);
                        }
                    }
                }
            }
            assert_eq!(data[0], b"abc", "chunks of {size}");
            assert_eq!(data[1], b"xyz", "chunks of {size}");
            assert_eq!(kinds, [Smp::Open, Smp::Open, Smp::Ack, Smp::Close]);
        }
    }
}
