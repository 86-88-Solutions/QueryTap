use querytap_proxy::Upstream;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::Error;

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

const SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 4, 210, 22, 47];

/// Asks the server for TLS and runs the handshake with the listener's trust settings.
pub async fn upgrade(tls: &Upstream, mut tcp: TcpStream) -> Result<Box<dyn Io>, Error> {
    let io = |e: std::io::Error| Error::new(format!("Could not reach the database: {e}"));
    tcp.write_all(&SSL_REQUEST).await.map_err(io)?;
    if tcp.read_u8().await.map_err(io)? != b'S' {
        return Err(Error::new("The server does not accept TLS."));
    }
    let stream = tls
        .connector
        .connect(tls.server_name.clone(), tcp)
        .await
        .map_err(|e| Error::new(format!("TLS handshake failed: {e}")))?;
    Ok(Box::new(stream))
}
