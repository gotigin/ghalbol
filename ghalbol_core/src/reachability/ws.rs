//! Async WSS on each way to a server.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_socks::tcp::socks5::Socks5Stream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{
    client_async_tls_with_config, client_async_with_config, MaybeTlsStream, WebSocketStream,
};

use crate::coord_dial::{forget_answers, parse_coord_authority, server_addrs};

/// A connection to the host of `url`, without what `ws` or `wss` adds.
pub async fn dial_direct(url: &str) -> Result<TcpStream, String> {
    let (host, port) = authority(url)?;
    let dial = format!("{host}:{port}");
    let addrs = tokio::task::spawn_blocking(move || server_addrs(&host, port))
        .await
        .map_err(|e| format!("tcp {dial}: {e}"))?;
    TcpStream::connect(&addrs[..]).await.map_err(|e| {
        forget_answers();
        format!("tcp {dial}: {e}")
    })
}

pub async fn dial_unnamed(addr: SocketAddr) -> Result<TcpStream, String> {
    TcpStream::connect(addr).await.map_err(|e| format!("tcp {addr}: {e}"))
}

pub async fn dial_tor(url: &str, socks: SocketAddr) -> Result<TcpStream, String> {
    let (host, port) = authority(url)?;
    let target = (host.as_str(), port);
    let stream = match super::key_for(socks) {
        Some((user, password)) => Socks5Stream::connect_with_password(socks, target, user, password).await,
        None => Socks5Stream::connect(socks, target).await,
    }
    .map_err(|e| format!("Tor to {host}:{port}: {e}"))?;
    Ok(stream.into_inner())
}

fn authority(url: &str) -> Result<(String, u16), String> {
    let http_url = url
        .trim()
        .replacen("wss://", "https://", 1)
        .replacen("ws://", "http://", 1);
    parse_coord_authority(&http_url)
}

/// The WebSocket of `url` over a connection that is there already.
pub async fn upgrade<S>(
    url: &str,
    stream: S,
    cfg: Option<WebSocketConfig>,
) -> Result<WebSocketStream<MaybeTlsStream<S>>, String>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    MaybeTlsStream<S>: Unpin,
{
    let req = url
        .into_client_request()
        .map_err(|e| format!("ws request: {e}"))?;
    let upgraded = if url.trim().starts_with("wss://") {
        client_async_tls_with_config(req, stream, cfg, None).await
    } else {
        client_async_with_config(req, MaybeTlsStream::Plain(stream), cfg).await
    };
    upgraded.map(|(ws, _)| ws).map_err(|e| format!("ws handshake: {e}"))
}

/// [`upgrade`] for a `wss` address, without the server's name in the open part.
pub async fn upgrade_unnamed<S>(
    url: &str,
    stream: S,
    cfg: Option<WebSocketConfig>,
) -> Result<WebSocketStream<MaybeTlsStream<S>>, String>
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    MaybeTlsStream<S>: Unpin,
{
    let tls = tokio_tungstenite::Connector::Rustls(Arc::new(super::tls_without_name()));
    client_async_tls_with_config(url, stream, cfg, Some(tls))
        .await
        .map(|(ws, _)| ws)
        .map_err(|e| format!("ws handshake without a name: {e}"))
}

/// Counts what arrives. A large message is handed over only when it is complete: until then this
/// is the only sign that the connection lives.
pub struct Counted {
    inner: TcpStream,
    arrived: Arc<AtomicU64>,
}

impl Counted {
    pub fn new(inner: TcpStream, arrived: Arc<AtomicU64>) -> Self {
        Self { inner, arrived }
    }
}

impl AsyncRead for Counted {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let done = Pin::new(&mut self.inner).poll_read(cx, buf);
        self.arrived.fetch_add((buf.filled().len() - before) as u64, Ordering::Relaxed);
        done
    }
}

impl AsyncWrite for Counted {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
