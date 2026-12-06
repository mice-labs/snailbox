//! A connection the service accepted, which a call arriving on it can cut, so a test can make
//! the service drop a connection on cue rather than answer.

use std::io;
use std::net::Shutdown;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tonic::transport::server::Connected;

/// An accepted connection served as tonic serves a `TcpStream`, handing each call on it a
/// `Cutter` in its request extensions.
pub struct Cuttable {
    stream: TcpStream,
    cutter: Cutter,
}

/// Cuts the connection a call arrived on: both directions of its socket are shut down, so the
/// client sees the connection close with no answer.
#[derive(Clone)]
pub struct Cutter(Arc<std::net::TcpStream>);

impl Cutter {
    pub fn cut(&self) {
        // A socket the client closed first cannot be shut down again; it is cut either way.
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

impl Cuttable {
    /// `stream`, with a second handle on its socket kept to cut it by.
    pub fn new(stream: TcpStream) -> io::Result<Self> {
        let stream = stream.into_std()?;
        let handle = stream.try_clone()?;
        Ok(Self {
            stream: TcpStream::from_std(stream)?,
            cutter: Cutter(Arc::new(handle)),
        })
    }
}

impl Connected for Cuttable {
    type ConnectInfo = Cutter;

    fn connect_info(&self) -> Cutter {
        self.cutter.clone()
    }
}

impl AsyncRead for Cuttable {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Cuttable {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
