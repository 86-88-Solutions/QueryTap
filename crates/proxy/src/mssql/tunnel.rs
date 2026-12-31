//! TLS the classic way: the handshake travels inside prelogin packets, and the records that
//! follow go straight on the connection.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use super::packet::{HEADER, Header, PRELOGIN, encode};

const RECORD_HEADER: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Handshake messages, wrapped in packets.
    Handshake,
    /// Reads stop at the end of each TLS record, because plain packets may follow it.
    Records,
    Raw,
}

/// The connection under a TLS stream.
#[derive(Debug)]
pub struct Tunnel<S> {
    io: S,
    mode: Mode,
    head: [u8; HEADER],
    have: usize,
    /// Bytes left in the packet or record being read.
    left: usize,
    out: Vec<u8>,
    /// Packets ready to send, and how much of them went out.
    sending: Vec<u8>,
    sent: usize,
}

impl<S> Tunnel<S> {
    pub fn new(io: S) -> Self {
        Self {
            io,
            mode: Mode::Handshake,
            head: [0; HEADER],
            have: 0,
            left: 0,
            out: Vec::new(),
            sending: Vec::new(),
            sent: 0,
        }
    }

    /// Ends the handshake. With `login_only`, plain packets follow the first encrypted one.
    pub fn established(&mut self, login_only: bool) {
        self.mode = if login_only { Mode::Records } else { Mode::Raw };
        self.have = 0;
        self.left = 0;
    }

    pub fn into_inner(self) -> S {
        self.io
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Tunnel<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.mode == Mode::Raw || buf.remaining() == 0 {
            return Pin::new(&mut this.io).poll_read(cx, buf);
        }
        while this.left == 0 {
            let size = match this.mode {
                Mode::Handshake => HEADER,
                _ => RECORD_HEADER.min(this.have + buf.remaining()),
            };
            let mut head = ReadBuf::new(&mut this.head[this.have..size]);
            ready!(Pin::new(&mut this.io).poll_read(cx, &mut head))?;
            let read = head.filled();
            let n = read.len();
            if n == 0 {
                return Poll::Ready(Ok(()));
            }
            this.have += n;
            if this.mode == Mode::Records {
                buf.put_slice(read);
                if this.have == RECORD_HEADER {
                    this.left = u16::from_be_bytes([this.head[3], this.head[4]]).into();
                    this.have = 0;
                }
                return Poll::Ready(Ok(()));
            }
            if this.have == HEADER {
                this.have = 0;
                this.left = Header::parse(&this.head)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
                    .len;
            }
        }
        let room = this.left.min(buf.remaining());
        let mut part = ReadBuf::new(buf.initialize_unfilled_to(room));
        ready!(Pin::new(&mut this.io).poll_read(cx, &mut part))?;
        let n = part.filled().len();
        buf.advance(n);
        this.left -= n;
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Tunnel<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if this.mode == Mode::Handshake {
            // Sent as one message by the flush that ends each handshake step.
            this.out.extend_from_slice(buf);
            return Poll::Ready(Ok(buf.len()));
        }
        Pin::new(&mut this.io).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.out.is_empty() {
            this.sending.extend(encode(PRELOGIN, &this.out));
            this.out.clear();
        }
        while this.sent < this.sending.len() {
            let n = ready!(Pin::new(&mut this.io).poll_write(cx, &this.sending[this.sent..]))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            this.sent += n;
        }
        this.sending.clear();
        this.sent = 0;
        Pin::new(&mut this.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(self.as_mut().poll_flush(cx))?;
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[tokio::test]
    async fn wraps_the_handshake_only() {
        let (a, mut b) = tokio::io::duplex(1 << 16);
        let mut tunnel = Tunnel::new(a);
        let hello = vec![7; 5000];
        tunnel.write_all(&hello[..10]).await.unwrap();
        tunnel.write_all(&hello[10..]).await.unwrap();
        tunnel.flush().await.unwrap();
        let expected = encode(PRELOGIN, &hello);
        let mut sent = vec![0; expected.len()];
        b.read_exact(&mut sent).await.unwrap();
        assert_eq!(sent, expected);

        b.write_all(&expected).await.unwrap();
        let mut read = vec![0; hello.len()];
        tunnel.read_exact(&mut read).await.unwrap();
        assert_eq!(read, hello);

        tunnel.established(false);
        tunnel.write_all(b"raw").await.unwrap();
        let mut raw = [0; 3];
        b.read_exact(&mut raw).await.unwrap();
        assert_eq!(&raw, b"raw");
    }

    #[tokio::test]
    async fn login_only_reads_stop_at_the_record() {
        let (a, mut b) = tokio::io::duplex(1 << 10);
        let mut tunnel = Tunnel::new(a);
        tunnel.established(true);
        b.write_all(&[23, 3, 3, 0, 2, 8, 9, 0xAA, 0xBB])
            .await
            .unwrap();
        let mut seen = Vec::new();
        while seen.len() < 7 {
            tunnel.read_buf(&mut seen).await.unwrap();
        }
        assert_eq!(seen, [23, 3, 3, 0, 2, 8, 9]);
        let mut rest = [0; 2];
        tunnel.into_inner().read_exact(&mut rest).await.unwrap();
        assert_eq!(rest, [0xAA, 0xBB]);
    }
}
