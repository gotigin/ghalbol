//! A bridged call's way to the coord server over UDP (`ghalbol_coord/src/relay.rs`).
//!
//! The server passes packets between the two sides of a bridge as they are.
//! [`crate::call_direct`] runs its encrypted connection through it, as it does on a direct path. The
//! peer sees only the server's address, so this is also used while our own address is hidden.

use std::io::{self, IoSliceMut};
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::Duration;

use hkdf::hmac::{Hmac, KeyInit, Mac};
use quinn::udp::{RecvMeta, Transmit};
use quinn::{AsyncUdpSocket, UdpPoller};
use sha2::Sha256;
use tokio::net::UdpSocket;

const JOIN_MAGIC: &[u8; 8] = b"GBRELAY1";
const ANSWER_MAGIC: &[u8; 8] = b"GBRELAYR";
const ANSWER_LEN: usize = 8 + 1 + 8 + 16 + 16;
/// The first part of what a tag is made over: the two directions and the id cannot be mixed up.
const ID_LABEL: &[u8] = b"ghalbol relay id v1";
const JOIN_LABEL: &[u8] = b"ghalbol relay join v1";
const ANSWER_LABEL: &[u8] = b"ghalbol relay answer v1";
const TRIES: u32 = 8;
const WAIT: Duration = Duration::from_millis(600);

/// The right to use the relay for as long as a bridge session lasts.
#[derive(Clone)]
pub struct Ticket {
    peer: String,
    server: SocketAddr,
    bridge_id: String,
    token: String,
    /// The last request's number. The server takes only higher ones, so that a recorded request
    /// cannot move our place back to an earlier address.
    counter: Arc<AtomicU64>,
}

fn tickets() -> MutexGuard<'static, Vec<Ticket>> {
    static TICKETS: Mutex<Vec<Ticket>> = Mutex::new(Vec::new());
    TICKETS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes the ticket back when the bridge session ends.
pub struct Held(String);

impl Drop for Held {
    fn drop(&mut self) {
        tickets().retain(|t| t.bridge_id != self.0);
    }
}

/// `server`: the address the bridge itself is connected to. No other server is ever used: a peer
/// that could name one would learn our address.
pub fn hold(peer: &str, server: SocketAddr, bridge_id: &str, token: &str) -> Held {
    let ip = match server.ip() {
        IpAddr::V4(v4) => v4.to_ipv6_mapped().into(),
        v6 => v6,
    };
    tickets().push(Ticket {
        peer: peer.to_string(),
        server: SocketAddr::new(ip, server.port()),
        bridge_id: bridge_id.to_string(),
        token: token.to_string(),
        counter: Arc::default(),
    });
    Held(bridge_id.to_string())
}

/// For the latest bridge to this peer.
pub fn ticket_for(peer: &str) -> Option<Ticket> {
    tickets()
        .iter()
        .rfind(|t| crate::public_key_util::same_contact_pk(&t.peer, peer))
        .cloned()
}

/// The bridge that [`ticket_for`] this peer belongs to.
pub fn bridge_for(peer: &str) -> Option<String> {
    ticket_for(peer).map(|t| t.bridge_id)
}

fn mac(token: &str, parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut m = Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("HMAC takes any key length");
    for p in parts {
        m.update(p);
    }
    m
}

/// Joins the relay and stays joined.
pub struct Joiner {
    ticket: Ticket,
    server: SocketAddr,
    /// Shows the server that we receive what it sends to our address. With the number of the
    /// answer that brought it: an older one does not count any more.
    cookie: Mutex<(u64, [u8; 16])>,
}

impl Joiner {
    pub fn new(ticket: Ticket, socket: &UdpSocket) -> Self {
        let server = crate::call_addr::sendable(socket, ticket.server);
        Self { ticket, server, cookie: Mutex::default() }
    }

    /// The address through which the peer is reached.
    pub fn server(&self) -> SocketAddr {
        self.server
    }

    fn request(&self) -> Vec<u8> {
        let counter = self.ticket.counter.fetch_add(1, Ordering::Relaxed) + 1;
        let cookie = self.cookie.lock().unwrap_or_else(|e| e.into_inner()).1;
        request(&self.ticket.token, counter, &cookie)
    }

    /// An answer that only the server can have made for one of our requests. `Some(true)`: we
    /// are in; `Some(false)`: ask again, now with the cookie it sent.
    fn on_answer(&self, packet: &[u8]) -> Option<bool> {
        if !is_answer(packet) {
            return None;
        }
        let (signed, tag) = packet.split_at(ANSWER_LEN - 16);
        mac(&self.ticket.token, &[ANSWER_LABEL, signed]).verify_truncated_left(tag).ok()?;
        let counter = u64::from_be_bytes(signed[9..17].try_into().ok()?);
        if counter > self.ticket.counter.load(Ordering::Relaxed) {
            return None;
        }
        let mut cookie = self.cookie.lock().unwrap_or_else(|e| e.into_inner());
        if counter < cookie.0 {
            return None;
        }
        let new = cookie.1[..] != signed[17..];
        cookie.0 = counter;
        cookie.1.copy_from_slice(&signed[17..]);
        match signed[8] {
            1 => Some(true),
            _ => new.then_some(false),
        }
    }

    /// Take our place, from `socket`.
    pub async fn join(&self, socket: &UdpSocket) -> Result<(), String> {
        let mut buf = [0u8; 256];
        for _ in 0..TRIES {
            let _ = socket.send_to(&self.request(), self.server).await;
            let until = tokio::time::Instant::now() + WAIT;
            while let Ok(got) = tokio::time::timeout_at(until, socket.recv_from(&mut buf)).await {
                let Ok((n, from)) = got else { continue };
                if from != self.server {
                    continue;
                }
                match self.on_answer(&buf[..n]) {
                    Some(true) => return Ok(()),
                    Some(false) => break,
                    None => {}
                }
            }
        }
        Err("no answer from the server over UDP".into())
    }
}

fn request(token: &str, counter: u64, cookie: &[u8; 16]) -> Vec<u8> {
    let mut out = JOIN_MAGIC.to_vec();
    out.extend_from_slice(&mac(token, &[ID_LABEL]).finalize().into_bytes()[..16]);
    out.extend_from_slice(&counter.to_be_bytes());
    out.extend_from_slice(cookie);
    let tag = mac(token, &[JOIN_LABEL, &out]).finalize().into_bytes();
    out.extend_from_slice(&tag[..16]);
    out
}

/// The server never passes on a packet from the peer that starts like this.
fn is_answer(packet: &[u8]) -> bool {
    packet.len() == ANSWER_LEN && packet.starts_with(ANSWER_MAGIC)
}

/// The socket under a relayed connection. Our requests to the server go out between its packets,
/// from the same port, and the answers are taken out of what it receives.
pub struct RelaySocket {
    inner: Arc<dyn AsyncUdpSocket>,
    joiner: Joiner,
}

impl RelaySocket {
    pub fn new(inner: Arc<dyn AsyncUdpSocket>, joiner: Joiner) -> Self {
        Self { inner, joiner }
    }

    pub fn bridge_id(&self) -> &str {
        &self.joiner.ticket.bridge_id
    }

    /// Say again where we are. Our address may have changed, and routers forget quiet ones.
    pub fn rejoin(&self) {
        let _ = self.inner.try_send(&Transmit {
            destination: self.joiner.server,
            ecn: None,
            contents: &self.joiner.request(),
            segment_size: None,
            src_ip: None,
        });
    }

    /// Remove the server's answers from one received buffer, which may hold several packets.
    fn take_answers(&self, buf: &mut [u8], meta: &mut RecvMeta) {
        let (len, stride) = (meta.len, meta.stride.max(1));
        let mut kept = 0;
        for start in (0..len).step_by(stride) {
            let end = (start + stride).min(len);
            if is_answer(&buf[start..end]) {
                if self.joiner.on_answer(&buf[start..end]) == Some(false) {
                    self.rejoin();
                }
            } else {
                buf.copy_within(start..end, kept);
                kept += end - start;
            }
        }
        meta.len = kept;
    }
}

impl std::fmt::Debug for RelaySocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelaySocket").finish_non_exhaustive()
    }
}

impl AsyncUdpSocket for RelaySocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Arc::clone(&self.inner).create_io_poller()
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        // The accepting side of the connection wants to answer from the address where it was first
        // asked. After a change of networks that one is gone, and [`Self::rejoin`] has told the
        // server the new one.
        self.inner.try_send(&Transmit {
            destination: transmit.destination,
            ecn: transmit.ecn,
            contents: transmit.contents,
            segment_size: transmit.segment_size,
            src_ip: None,
        })
    }

    fn poll_recv(
        &self,
        cx: &mut Context,
        bufs: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        let got = self.inner.poll_recv(cx, bufs, meta);
        if let Poll::Ready(Ok(n)) = got {
            for (buf, meta) in bufs.iter_mut().zip(meta.iter_mut()).take(n) {
                self.take_answers(buf, meta);
            }
        }
        got
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }

    fn max_transmit_segments(&self) -> usize {
        self.inner.max_transmit_segments()
    }

    fn max_receive_segments(&self) -> usize {
        self.inner.max_receive_segments()
    }

    fn may_fragment(&self) -> bool {
        self.inner.may_fragment()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joiner() -> Joiner {
        let server = "[::1]:1".parse().unwrap();
        Joiner {
            ticket: Ticket {
                peer: String::new(),
                server,
                bridge_id: String::new(),
                token: "aa".into(),
                counter: Arc::default(),
            },
            server,
            cookie: Mutex::default(),
        }
    }

    fn answer(token: &str, joined: u8, counter: u64) -> Vec<u8> {
        let mut out = ANSWER_MAGIC.to_vec();
        out.push(joined);
        out.extend(counter.to_be_bytes());
        out.extend([9; 16]);
        let tag = mac(token, &[ANSWER_LABEL, &out]).finalize().into_bytes();
        out.extend(&tag[..16]);
        out
    }

    /// The same bytes are checked in `ghalbol_coord::relay`.
    #[test]
    fn packet_format() {
        assert_eq!(hex::encode(request("aa", 5, &[7; 16])), "474252454c415931fe3ca64cb6b14f490061e93ac90ac18a00000000000000050707070707070707070707070707070745ae750fa292cd192f18c2cba693340c");
        assert_eq!(hex::encode(answer("aa", 1, 5)), "474252454c41595201000000000000000509090909090909090909090909090909a1df442bc66dbade86196080fd38b2e2");
    }

    #[test]
    fn only_the_servers_answers_count() {
        let j = joiner();
        assert_eq!(j.on_answer(&answer("aa", 0, 1)), None, "we have not asked yet");
        j.request();
        assert_eq!(j.on_answer(&answer("bb", 0, 1)), None);
        assert_eq!(j.on_answer(&answer("aa", 0, 1)), Some(false));
        assert_eq!(j.on_answer(&answer("aa", 0, 1)), None, "nothing new to answer with");
        assert_eq!(j.request()[32..48], [9; 16]);
        assert_eq!(j.on_answer(&answer("aa", 1, 2)), Some(true));
        assert_eq!(j.on_answer(&answer("aa", 0, 1)), None, "older than the last one");
    }

    #[tokio::test]
    async fn answers_are_taken_out_of_the_connections_packets() {
        let std = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let inner = quinn::Runtime::wrap_udp_socket(&quinn::TokioRuntime, std).unwrap();
        let socket = RelaySocket::new(inner, joiner());
        let stride = 60;
        let mut buf = [vec![1; stride], vec![2; stride], answer("aa", 1, 0)].concat();
        let mut meta = RecvMeta { len: buf.len(), stride, ..RecvMeta::default() };
        socket.take_answers(&mut buf, &mut meta);
        assert_eq!((meta.len, buf[0], buf[stride]), (2 * stride, 1, 2));
        let mut buf = answer("aa", 1, 0);
        let mut meta = RecvMeta { len: buf.len(), stride: buf.len(), ..RecvMeta::default() };
        socket.take_answers(&mut buf, &mut meta);
        assert_eq!(meta.len, 0);
    }

    #[tokio::test]
    async fn packets_leave_after_the_own_address_has_changed() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let std = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        let inner = quinn::Runtime::wrap_udp_socket(&quinn::TokioRuntime, std).unwrap();
        let socket = RelaySocket::new(inner, joiner());
        let packet = Transmit {
            destination: server.local_addr().unwrap(),
            ecn: None,
            contents: b"picture",
            segment_size: None,
            src_ip: Some("192.0.2.1".parse().unwrap()),
        };
        // The first try may only find out that the socket is not known to be writable yet.
        for _ in 0..50 {
            if socket.try_send(&packet).is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut buf = [0; 16];
        let got = tokio::time::timeout(Duration::from_secs(5), server.recv_from(&mut buf)).await;
        let (n, _) = got.expect("the packet never left").unwrap();
        assert_eq!(&buf[..n], b"picture");
    }

    #[test]
    fn a_ticket_lasts_as_long_as_its_bridge() {
        let peer = "02".repeat(32) + "77";
        let server = "192.0.2.1:3478".parse().unwrap();
        let first = hold(&peer, server, "1", "aa");
        let second = hold(&peer, server, "2", "bb");
        assert_eq!(ticket_for(&peer).unwrap().token, "bb");
        drop(second);
        assert_eq!(ticket_for(&peer).unwrap().token, "aa");
        drop(first);
        assert!(ticket_for(&peer).is_none());
    }
}
