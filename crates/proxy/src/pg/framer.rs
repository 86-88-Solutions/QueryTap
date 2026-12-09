use bytes::{Bytes, BytesMut};

use super::DecodeError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A message whose body was kept.
    Message { tag: u8, body: Bytes },
    /// A message whose body is skipped without buffering. Reported as soon as its header is read.
    Skipped { tag: u8, len: usize },
}

impl Frame {
    pub fn tag(&self) -> u8 {
        match self {
            Frame::Message { tag, .. } | Frame::Skipped { tag, .. } => *tag,
        }
    }
}

const HEADER: usize = 5;

/// Splits a stream of typed protocol messages into frames, buffering only the bodies it keeps.
#[derive(Debug)]
pub struct Framer {
    keep: fn(u8) -> bool,
    max_body: usize,
    buf: BytesMut,
    skip: usize,
}

impl Framer {
    pub fn new(keep: fn(u8) -> bool, max_body: usize) -> Self {
        Self {
            keep,
            max_body,
            buf: BytesMut::new(),
            skip: 0,
        }
    }

    pub fn push(&mut self, mut data: &[u8], out: &mut Vec<Frame>) -> Result<(), DecodeError> {
        while !data.is_empty() {
            if self.skip > 0 {
                let n = self.skip.min(data.len());
                self.skip -= n;
                data = &data[n..];
                continue;
            }

            if self.buf.len() < HEADER {
                let n = (HEADER - self.buf.len()).min(data.len());
                self.buf.extend_from_slice(&data[..n]);
                data = &data[n..];
                if self.buf.len() < HEADER {
                    break;
                }
            }

            let tag = self.buf[0];
            let len = u32::from_be_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]);
            let body_len = (len as usize).checked_sub(4).ok_or_else(|| {
                DecodeError::new(format!("invalid length {len} for '{}'", tag as char))
            })?;

            if !(self.keep)(tag) || body_len > self.max_body {
                self.buf.clear();
                self.skip = body_len;
                out.push(Frame::Skipped { tag, len: body_len });
                continue;
            }

            let need = HEADER + body_len - self.buf.len();
            let n = need.min(data.len());
            self.buf.extend_from_slice(&data[..n]);
            data = &data[n..];
            if n == need {
                let body = self.buf.split().freeze().slice(HEADER..);
                out.push(Frame::Message { tag, body });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut m = vec![tag];
        m.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
        m.extend_from_slice(body);
        m
    }

    fn frames(framer: &mut Framer, chunks: &[&[u8]]) -> Vec<Frame> {
        let mut out = Vec::new();
        for chunk in chunks {
            framer.push(chunk, &mut out).unwrap();
        }
        out
    }

    #[test]
    fn splits_messages_across_chunk_boundaries() {
        let mut data = msg(b'Q', b"select 1\0");
        data.extend(msg(b'S', b""));
        for split in 0..data.len() {
            let mut framer = Framer::new(|_| true, 1024);
            let out = frames(&mut framer, &[&data[..split], &data[split..]]);
            assert_eq!(
                out,
                vec![
                    Frame::Message {
                        tag: b'Q',
                        body: Bytes::from_static(b"select 1\0")
                    },
                    Frame::Message {
                        tag: b'S',
                        body: Bytes::new()
                    },
                ],
                "split at {split}"
            );
        }
    }

    #[test]
    fn skips_unkept_and_oversized_bodies() {
        let mut data = msg(b'D', &[7; 100]);
        data.extend(msg(b'C', &[1; 20]));
        data.extend(msg(b'C', b"SELECT 1\0"));
        let mut framer = Framer::new(|t| t == b'C', 16);
        let chunks: Vec<&[u8]> = data.chunks(7).collect();
        let out = frames(&mut framer, &chunks);
        assert_eq!(
            out,
            vec![
                Frame::Skipped {
                    tag: b'D',
                    len: 100
                },
                Frame::Skipped { tag: b'C', len: 20 },
                Frame::Message {
                    tag: b'C',
                    body: Bytes::from_static(b"SELECT 1\0")
                },
            ]
        );
        assert!(framer.buf.is_empty());
    }

    #[test]
    fn rejects_lengths_below_four() {
        let mut framer = Framer::new(|_| true, 16);
        assert!(framer.push(&[b'Q', 0, 0, 0, 3], &mut Vec::new()).is_err());
    }
}
