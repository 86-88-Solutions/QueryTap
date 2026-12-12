//! MySQL packet framing and little-endian readers.

use crate::pg::DecodeError;

/// Payload length of a packet that continues in the next one.
pub const MAX_PAYLOAD: usize = 0xFF_FFFF;

/// One logical packet. Payloads split over several physical packets are joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// Sequence id of the first physical packet.
    pub seq: u8,
    /// Full payload length.
    pub len: usize,
    /// The payload, or its first bytes when it is longer than the framer keeps.
    pub data: Vec<u8>,
}

impl Packet {
    pub fn complete(&self) -> bool {
        self.data.len() == self.len
    }

    pub fn first(&self) -> Option<u8> {
        self.data.first().copied()
    }
}

/// Splits a byte stream into packets, keeping at most `keep` bytes of each payload.
#[derive(Debug)]
pub struct Framer {
    keep: usize,
    header: [u8; 4],
    have: usize,
    physical: usize,
    remaining: usize,
    current: Option<Packet>,
}

impl Framer {
    pub fn new(keep: usize) -> Self {
        Self {
            keep,
            header: [0; 4],
            have: 0,
            physical: 0,
            remaining: 0,
            current: None,
        }
    }

    pub fn push(&mut self, mut data: &[u8], out: &mut Vec<Packet>) {
        loop {
            if self.have < 4 {
                if data.is_empty() {
                    return;
                }
                let n = (4 - self.have).min(data.len());
                self.header[self.have..self.have + n].copy_from_slice(&data[..n]);
                self.have += n;
                data = &data[n..];
                if self.have < 4 {
                    return;
                }
                self.physical = u24(&self.header);
                self.remaining = self.physical;
                let seq = self.header[3];
                self.current.get_or_insert_with(|| Packet {
                    seq,
                    len: 0,
                    data: Vec::new(),
                });
            }
            if self.remaining > 0 {
                if data.is_empty() {
                    return;
                }
                let n = self.remaining.min(data.len());
                if let Some(p) = self.current.as_mut() {
                    let room = self.keep.saturating_sub(p.data.len()).min(n);
                    p.data.extend_from_slice(&data[..room]);
                    p.len += n;
                }
                self.remaining -= n;
                data = &data[n..];
                if self.remaining > 0 {
                    return;
                }
            }
            self.have = 0;
            if self.physical != MAX_PAYLOAD
                && let Some(packet) = self.current.take()
            {
                out.push(packet);
            }
        }
    }
}

fn u24(b: &[u8]) -> usize {
    usize::from(b[0]) | usize::from(b[1]) << 8 | usize::from(b[2]) << 16
}

/// Builds one physical packet. `payload` must be shorter than [`MAX_PAYLOAD`].
pub fn encode(seq: u8, payload: &[u8]) -> Vec<u8> {
    let len = payload.len() as u32;
    let mut out = len.to_le_bytes()[..3].to_vec();
    out.push(seq);
    out.extend_from_slice(payload);
    out
}

/// Bounds-checked little-endian reader over a payload.
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        if n > self.0.len() {
            return Err(DecodeError::new("packet ends early"));
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    pub fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.bytes(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16, DecodeError> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Result<u32, DecodeError> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u64(&mut self) -> Result<u64, DecodeError> {
        let b = self.bytes(8)?;
        Ok(u64::from_le_bytes(b.try_into().unwrap_or_default()))
    }

    /// A length-encoded integer. `None` is the NULL marker `0xFB`.
    pub fn lenenc(&mut self) -> Result<Option<u64>, DecodeError> {
        Ok(Some(match self.u8()? {
            0xFB => return Ok(None),
            0xFC => u64::from(self.u16()?),
            0xFD => {
                let b = self.bytes(3)?;
                u24(b) as u64
            }
            0xFE => self.u64()?,
            n => u64::from(n),
        }))
    }

    pub fn lenenc_int(&mut self) -> Result<u64, DecodeError> {
        self.lenenc()?
            .ok_or_else(|| DecodeError::new("unexpected NULL length"))
    }

    /// A length-encoded string. `None` is NULL.
    pub fn lenenc_bytes(&mut self) -> Result<Option<&'a [u8]>, DecodeError> {
        match self.lenenc()? {
            None => Ok(None),
            Some(n) => self
                .bytes(usize::try_from(n).unwrap_or(usize::MAX))
                .map(Some),
        }
    }

    pub fn lenenc_str(&mut self) -> Result<String, DecodeError> {
        Ok(String::from_utf8_lossy(self.lenenc_bytes()?.unwrap_or_default()).into_owned())
    }

    /// A NUL-terminated string, or the rest of the payload when there is no NUL.
    pub fn cstr(&mut self) -> String {
        let end = self.0.iter().position(|&b| b == 0).unwrap_or(self.0.len());
        let s = String::from_utf8_lossy(&self.0[..end]).into_owned();
        self.0 = self.0.get(end + 1..).unwrap_or_default();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(keep: usize, chunks: &[&[u8]]) -> Vec<Packet> {
        let mut framer = Framer::new(keep);
        let mut out = Vec::new();
        for chunk in chunks {
            framer.push(chunk, &mut out);
        }
        out
    }

    #[test]
    fn splits_packets_across_chunks() {
        let mut stream = encode(0, b"\x03select 1");
        stream.extend(encode(1, b""));
        stream.extend(encode(2, b"abc"));
        let one = frames(64, &[&stream]);
        let bytewise: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(one, frames(64, &bytewise));
        assert_eq!(one.len(), 3);
        assert_eq!(one[0].data, b"\x03select 1");
        assert_eq!((one[1].seq, one[1].len), (1, 0));
        assert_eq!(one[2].data, b"abc");
    }

    #[test]
    fn keeps_only_the_head_of_long_payloads() {
        let out = frames(2, &[&encode(5, b"abcdef")]);
        assert_eq!(out[0].data, b"ab");
        assert_eq!(out[0].len, 6);
        assert!(!out[0].complete());
    }

    #[test]
    fn joins_continued_payloads() {
        let mut stream = vec![0xFF, 0xFF, 0xFF, 0];
        stream.extend(std::iter::repeat_n(b'x', MAX_PAYLOAD));
        stream.extend([1, 0, 0, 1, b'y']);
        let out = frames(4, &[&stream]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].len, MAX_PAYLOAD + 1);
        assert_eq!(out[0].seq, 0);
    }

    #[test]
    fn reads_length_encoded_values() {
        let mut r = Reader(&[0x05, 0xFC, 0x01, 0x02, 0xFB, 0x02, b'h', b'i']);
        assert_eq!(r.lenenc().unwrap(), Some(5));
        assert_eq!(r.lenenc().unwrap(), Some(0x0201));
        assert_eq!(r.lenenc().unwrap(), None);
        assert_eq!(r.lenenc_str().unwrap(), "hi");
        assert!(r.is_empty());
    }
}
