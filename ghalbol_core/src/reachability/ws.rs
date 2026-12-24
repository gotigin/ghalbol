//! Async WSS over direct TCP or SOCKS5 (Tor).

use std::net::SocketAddr;
use tokio::net::TcpStream;
use tokio_socks::tcp::socks5::Socks5Stream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{
    client_async_tls_with_config, client_async_with_config, MaybeTlsStream, WebSocketStream,
};

use crate::coord_dial::{forget_answers, parse_coord_authority, server_addrs};

pub async fn open_wss_direct(
    url: &str,
    cfg: Option<tokio_tungstenite::tungstenite::protocol::WebSocketConfig>,
) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, String> {
    let http_url = url
        .trim()
        .replacen("wss://", "https://", 1)
        .replacen("ws://", "http://", 1);
    let (host, port) = parse_coord_authority(&http_url)?;
    let dial = format!("{host}:{port}");
    let req = url
        .into_client_request()
        .map_err(|e| format!("ws request: {e}"))?;
    let addrs = tokio::task::spawn_blocking(move || server_addrs(&host, port))
        .await
        .map_err(|e| format!("tcp {dial}: {e}"))?;
    let stream = TcpStream::connect(&addrs[..]).await.map_err(|e| {
        forget_answers();
        format!("tcp {dial}: {e}")
    })?;
    let tls = url.trim().starts_with("wss://");
    if tls {
        let (ws, _) = client_async_tls_with_config(req, stream, cfg, None)
            .await
            .map_err(|e| format!("wss handshake: {e}"))?;
        Ok(ws)
    } else {
        let (ws, _) = client_async_with_config(req, MaybeTlsStream::Plain(stream), cfg)
            .await
            .map_err(|e| format!("ws handshake: {e}"))?;
        Ok(ws)
    }
}

pub async fn open_wss_via_socks(
    url: &str,
    socks: SocketAddr,
    cfg: Option<tokio_tungstenite::tungstenite::protocol::WebSocketConfig>,
) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, String> {
    let http_url = url
        .trim()
        .replacen("wss://", "https://", 1)
        .replacen("ws://", "http://", 1);
    let (host, port) = parse_coord_authority(&http_url)?;
    let target = format!("{host}:{port}");
    let req = url
        .into_client_request()
        .map_err(|e| format!("ws request: {e}"))?;
    let socks_stream = Socks5Stream::connect(socks, target.as_str())
        .await
        .map_err(|e| format!("socks5 {socks} -> {target}: {e}"))?;
    let tcp = socks_stream.into_inner();
    let tls = url.trim().starts_with("wss://");
    if tls {
        let (ws, _) = client_async_tls_with_config(req, tcp, cfg, None)
            .await
            .map_err(|e| format!("wss via socks: {e}"))?;
        Ok(ws)
    } else {
        let (ws, _) = client_async_with_config(req, MaybeTlsStream::Plain(tcp), cfg)
            .await
            .map_err(|e| format!("ws via socks: {e}"))?;
        Ok(ws)
    }
}
