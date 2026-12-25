//! WebSocket transport that moves large messages in small frames.
//!
//! The WebSocket library keeps its read and write buffers as large as the largest frame a
//! connection has seen, until it ends. Small frames keep an idle device small, whatever it sent
//! or received before.

use crate::ws::Incoming;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures::stream::SplitSink;
use futures::SinkExt;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper_util::rt::TokioIo;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Instant;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpSocket};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::create_response;
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Bytes, Error, Message};

/// Payload of one frame.
pub(crate) const FRAME_BYTES: usize = 8 * 1024;
/// Two bytes, a long length and the mask.
const MAX_HEADER: usize = 2 + 8 + 4;
/// Frames with next to no contents that a client may send at once, and per second after that.
const TINY_FRAMES: u64 = 1000;
const TINY_FRAMES_PER_SEC: u64 = 100;
/// Contents that pay for one frame.
const FRAME_PAID_BY: u64 = 64;

/// Listens with small network buffers, which accepted connections inherit. What waits in them for
/// a slow device looks as if it had arrived, and all connections of a machine share the memory.
pub fn listen(addr: SocketAddr) -> io::Result<TcpListener> {
    const SEND_BUFFER_BYTES: u32 = 64 * 1024;
    const RECEIVE_BUFFER_BYTES: u32 = 128 * 1024;
    let socket = if addr.is_ipv4() { TcpSocket::new_v4()? } else { TcpSocket::new_v6()? };
    // As `TcpListener::bind` does; on Windows it would let another program take the port.
    #[cfg(not(windows))]
    socket.set_reuseaddr(true)?;
    socket.set_send_buffer_size(SEND_BUFFER_BYTES)?;
    socket.set_recv_buffer_size(RECEIVE_BUFFER_BYTES)?;
    socket.bind(addr)?;
    socket.listen(1024)
}

pub(crate) type WebSocket = WebSocketStream<SmallFrames<TokioIo<Upgraded>>>;

/// Answers the handshake and hands the socket to `serve`.
pub(crate) fn upgrade<F>(
    mut request: Request,
    max_message_bytes: usize,
    incoming: Incoming,
    serve: impl FnOnce(WebSocket) -> F + Send + 'static,
) -> Response
where
    F: Future<Output = ()> + Send + 'static,
{
    let Some(on_upgrade) = request.extensions_mut().remove::<OnUpgrade>() else {
        return StatusCode::UPGRADE_REQUIRED.into_response();
    };
    let response = match create_response(&request.map(|_| ())) {
        Ok(response) => response,
        Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    };
    tokio::spawn(async move {
        let Ok(upgraded) = on_upgrade.await else {
            return;
        };
        let config = WebSocketConfig::default()
            .read_buffer_size(FRAME_BYTES)
            .write_buffer_size(0)
            .max_message_size(Some(max_message_bytes))
            .max_frame_size(Some(max_message_bytes));
        let stream = SmallFrames::new(TokioIo::new(upgraded), incoming);
        serve(WebSocketStream::from_raw_socket(stream, Role::Server, Some(config)).await).await;
    });
    response.map(|()| axum::body::Body::empty())
}

/// Sends a piece of a text message in small frames, and calls `progress` after each of them.
/// `starts` and `ends`: it is the first and the last piece.
pub(crate) async fn send_piece(
    ws_tx: &mut SplitSink<WebSocket, Message>,
    mut piece: Bytes,
    starts: bool,
    ends: bool,
    progress: impl Fn(),
) -> Result<(), Error> {
    let mut kind = if starts { Data::Text } else { Data::Continue };
    while !piece.is_empty() {
        let part = piece.split_to(piece.len().min(FRAME_BYTES));
        let frame = Frame::message(part, OpCode::Data(kind), ends && piece.is_empty());
        ws_tx.send(Message::Frame(frame)).await?;
        progress();
        kind = Data::Continue;
    }
    Ok(())
}

/// Ends connections that keep the server busy with frames that carry next to nothing.
struct FrameBudget {
    left: u64,
    refilled: Instant,
}

impl FrameBudget {
    fn new() -> Self {
        Self { left: TINY_FRAMES, refilled: Instant::now() }
    }

    /// `false` when the client has sent too many.
    fn spend(&mut self, payload: u64) -> bool {
        self.left = self.left.saturating_add(payload / FRAME_PAID_BY).min(TINY_FRAMES);
        if self.left == 0 {
            let earned = self.refilled.elapsed().as_millis() as u64 * TINY_FRAMES_PER_SEC / 1000;
            if earned == 0 {
                return false;
            }
            self.left = earned.min(TINY_FRAMES);
            self.refilled = Instant::now();
        }
        self.left -= 1;
        true
    }
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// Passes a client's bytes on, with every long frame divided into short ones. The WebSocket
/// library behind it checks the rest of the protocol.
pub(crate) struct SmallFrames<S> {
    inner: S,
    header: [u8; MAX_HEADER],
    /// Bytes of `header` that were read (`reading_header`), or are there to pass on.
    header_len: usize,
    header_passed: usize,
    reading_header: bool,
    /// Payload that is still to come: of the short frame, and of the client's frame after it.
    part_left: usize,
    frame_left: u64,
    /// First byte and mask of the client's frame.
    first: u8,
    mask: [u8; 4],
    incoming: Incoming,
    budget: FrameBudget,
}

impl<S> SmallFrames<S> {
    fn new(inner: S, incoming: Incoming) -> Self {
        Self {
            inner,
            header: [0; MAX_HEADER],
            header_len: 0,
            header_passed: 0,
            reading_header: true,
            part_left: 0,
            frame_left: 0,
            first: 0,
            mask: [0; 4],
            incoming,
            budget: FrameBudget::new(),
        }
    }

    /// Length of the header, as far as the bytes read so far tell.
    fn header_needs(&self) -> usize {
        if self.header_len < 2 {
            return 2;
        }
        let length = match self.header[1] & 0x7f {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        let mask = if self.header[1] & 0x80 != 0 { 4 } else { 0 };
        2 + length + mask
    }

    /// The header is complete: pass it on, or the first short one in its place.
    fn header_read(&mut self) -> io::Result<()> {
        self.reading_header = false;
        self.header_passed = 0;
        let h = &self.header;
        let (length, mask_at) = match h[1] & 0x7f {
            126 => (u64::from(u16::from_be_bytes([h[2], h[3]])), 4),
            127 => (u64::from_be_bytes([h[2], h[3], h[4], h[5], h[6], h[7], h[8], h[9]]), 10),
            n => (u64::from(n), 2),
        };
        let masked = h[1] & 0x80 != 0;
        let is_data = h[0] & 0x08 == 0;
        if !masked || (!is_data && length > 125) {
            return Err(invalid("invalid websocket frame"));
        }
        if !self.budget.spend(if is_data { length } else { 0 }) {
            return Err(invalid("too many websocket frames without contents"));
        }
        self.first = h[0];
        if length <= FRAME_BYTES as u64 {
            self.part_left = length as usize;
            self.frame_left = 0;
        } else {
            self.mask.copy_from_slice(&self.header[mask_at..mask_at + 4]);
            self.frame_left = length;
            self.next_part(true);
        }
        if is_data {
            self.incoming.add(self.part_left)?;
        }
        Ok(())
    }

    /// `FRAME_BYTES` is a multiple of four, so each part starts at the same place in the mask.
    fn next_part(&mut self, is_start: bool) {
        const FIN: u8 = 0x80;
        const OPCODE: u8 = 0x0f;
        let part = self.frame_left.min(FRAME_BYTES as u64);
        self.frame_left -= part;
        self.part_left = part as usize;
        let fin = if self.frame_left == 0 { self.first & FIN } else { 0 };
        let kind = if is_start { self.first & !FIN } else { self.first & !FIN & !OPCODE };
        self.header[0] = fin | kind;
        self.header[1] = 0x80 | 126;
        self.header[2..4].copy_from_slice(&(part as u16).to_be_bytes());
        self.header[4..8].copy_from_slice(&self.mask);
        self.header_len = 8;
        self.header_passed = 0;
    }

    /// Everything of the client's frame was passed on.
    fn frame_done(&mut self) {
        const FIN: u8 = 0x80;
        if self.first & FIN != 0 && self.first & 0x08 == 0 {
            self.incoming.done();
        }
        self.reading_header = true;
        self.header_len = 0;
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for SmallFrames<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, out: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if out.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        while this.reading_header {
            let needs = this.header_needs();
            if this.header_len == needs {
                this.header_read()?;
                break;
            }
            let mut buf = ReadBuf::new(&mut this.header[this.header_len..needs]);
            ready!(Pin::new(&mut this.inner).poll_read(cx, &mut buf))?;
            let read = buf.filled().len();
            if read == 0 {
                return Poll::Ready(Ok(()));
            }
            this.header_len += read;
        }
        if this.header_passed < this.header_len {
            let rest = &this.header[this.header_passed..this.header_len];
            let n = rest.len().min(out.remaining());
            out.put_slice(&rest[..n]);
            this.header_passed += n;
        } else {
            let room = out.remaining().min(this.part_left);
            let mut part = ReadBuf::new(out.initialize_unfilled_to(room));
            ready!(Pin::new(&mut this.inner).poll_read(cx, &mut part))?;
            let read = part.filled().len();
            if read == 0 {
                return Poll::Ready(Ok(()));
            }
            out.advance(read);
            this.part_left -= read;
        }
        if this.header_passed == this.header_len && this.part_left == 0 {
            if this.frame_left > 0 {
                this.next_part(false);
                this.incoming.add(this.part_left)?;
            } else {
                this.frame_done();
            }
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for SmallFrames<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// What `SmallFrames` makes of `sent`, arriving `step` bytes at a time.
    async fn pass(sent: Vec<u8>, step: usize) -> (Vec<u8>, SmallFrames<tokio::io::DuplexStream>) {
        let (mut client, server) = tokio::io::duplex(step);
        tokio::spawn(async move { client.write_all(&sent).await });
        let mut stream = SmallFrames::new(server, Incoming::for_test());
        let mut got = Vec::new();
        stream.read_to_end(&mut got).await.unwrap();
        (got, stream)
    }

    async fn client_bytes(messages: Vec<Message>) -> Vec<u8> {
        let (client, mut server) = tokio::io::duplex(1024);
        let writer = tokio::spawn(async move {
            let mut ws = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
            for message in messages {
                ws.send(message).await.unwrap();
            }
        });
        let mut sent = Vec::new();
        server.read_to_end(&mut sent).await.unwrap();
        writer.await.unwrap();
        sent
    }

    fn text(len: usize) -> String {
        (0..len).map(|i| char::from(b'a' + (i % 23) as u8)).collect()
    }

    #[tokio::test]
    async fn every_message_arrives_as_sent() {
        let part = |s: String, kind, fin| Message::Frame(Frame::message(s, OpCode::Data(kind), fin));
        for step in [1, 7, 64 * 1024] {
            let sent = client_bytes(vec![
                Message::Text("".into()),
                Message::Text(text(125).into()),
                Message::Text(text(126).into()),
                Message::Text(text(FRAME_BYTES).into()),
                Message::Text(text(FRAME_BYTES + 1).into()),
                Message::Text(text(70_000).into()),
                // Sent in parts, with a ping between them.
                part(text(20_000), Data::Text, false),
                Message::Ping("p".into()),
                part(text(30_000), Data::Continue, true),
            ])
            .await;
            let (got, stream) = pass(sent, step).await;
            assert_eq!(stream.incoming.bytes(), 0);

            let config = WebSocketConfig::default().max_frame_size(Some(FRAME_BYTES));
            let (mut feed, server) = tokio::io::duplex(1 << 20);
            feed.write_all(&got).await.unwrap();
            let mut ws = WebSocketStream::from_raw_socket(server, Role::Server, Some(config)).await;
            for len in [0, 125, 126, FRAME_BYTES, FRAME_BYTES + 1, 70_000] {
                assert_eq!(ws.next().await.unwrap().unwrap(), Message::Text(text(len).into()));
            }
            assert_eq!(ws.next().await.unwrap().unwrap(), Message::Ping("p".into()));
            let joined = text(20_000) + &text(30_000);
            assert_eq!(ws.next().await.unwrap().unwrap(), Message::Text(joined.into()));
        }
    }

    #[tokio::test]
    async fn an_unfinished_message_is_counted() {
        let mut sent = client_bytes(vec![Message::Text(text(50_000).into())]).await;
        sent.truncate(20_000);
        let (_, stream) = pass(sent, 1024).await;
        assert_eq!(stream.incoming.bytes(), 3 * FRAME_BYTES);
    }

    #[tokio::test]
    async fn frames_without_contents_end_the_connection() {
        const EMPTY_PART: [u8; 6] = [0x00, 0x80, 0, 0, 0, 0];
        const PING: [u8; 6] = [0x89, 0x80, 0, 0, 0, 0];
        for frame in [EMPTY_PART, PING] {
            let few = frame.repeat(TINY_FRAMES as usize / 2);
            let mut stream = SmallFrames::new(&few[..], Incoming::for_test());
            assert!(stream.read_to_end(&mut Vec::new()).await.is_ok());
            // Far more than the server's clock allows while they are read.
            let many = frame.repeat(200_000);
            let mut stream = SmallFrames::new(&many[..], Incoming::for_test());
            assert!(stream.read_to_end(&mut Vec::new()).await.is_err());
        }
    }

    #[tokio::test]
    async fn short_messages_are_no_flood() {
        let sent = client_bytes(vec![Message::Text(text(FRAME_PAID_BY as usize).into()); 20_000]).await;
        let mut stream = SmallFrames::new(&sent[..], Incoming::for_test());
        assert!(stream.read_to_end(&mut Vec::new()).await.is_ok());
    }

    #[tokio::test]
    async fn invalid_frames_end_the_connection() {
        // Without a mask, and a ping that is too long.
        for bad in [&[0x81, 0x01, b'a'][..], &[0x89, 0xfe, 0x00, 0x7e, 0, 0, 0, 0][..]] {
            let mut stream = SmallFrames::new(bad, Incoming::for_test());
            assert!(stream.read_to_end(&mut Vec::new()).await.is_err());
        }
    }
}
