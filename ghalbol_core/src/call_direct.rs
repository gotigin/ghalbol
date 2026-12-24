//! Direct media path between two devices in a call: UDP hole punching, then QUIC.
//!
//! A call always starts on the connect session (often the coord bridge, which is one ordered TCP
//! stream: one lost packet holds up everything behind it). Once the call is answered, each side
//! sends its own addresses to the other in a sealed `ice` call signal. Both then send probes from
//! one UDP socket, which opens the way through home routers and mobile networks, and the fastest
//! address that answers carries a QUIC connection:
//!   - **video**: one QUIC stream per chunk, so a lost packet is resent without holding up others;
//!   - **voice**: QUIC datagrams (RFC 9221), each repeating the packet before it, so a single
//!     loss is not heard. While the path loses several in a row, an older packet goes along too
//!     ([`LossGroups`]).
//!
//! Who is on the other end: each side makes a certificate for one attempt and sends its fingerprint
//! in the `ice` signal, which is signed with the sender's identity and travels in the encrypted
//! connect session. Both sides of the QUIC connection must then show exactly that certificate; there
//! is no exception for older versions, which stay on the connect session. When there is no direct path, or it breaks, media continues
//! on the connect session and another attempt follows, for as long as the call lasts.
//!
//! Over IPv4 most devices share a public address with others. Our own coord server tells each side
//! what its address looks like from outside ([`crate::call_addr`]); no third party is asked. Order:
//! IPv6, then IPv4, then the connect session. A device with only IPv6 reaches one with only IPv4
//! through its network's translator (464XLAT in the system, or NAT64 here). Two devices without
//! any common protocol or translator, or both behind routers with unpredictable ports, cannot
//! connect directly.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use quinn::{Connection, ConnectionError, Endpoint, EndpointConfig, TokioRuntime, VarInt};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;
use tokio::sync::watch;

use crate::call_addr::{Mapped, Nat64};
use crate::call_media::{MediaCrypto, MediaFrame};
use crate::p2p::native_log;

/// Key of the offer inside the `ice` signal payload.
const OFFER_FIELD: &str = "direct_v1";
const MAX_ADDRS: usize = 8;
const PROBE_INTERVAL: Duration = Duration::from_millis(150);
/// After the first answer, wait this long for a faster address.
const GATHER: Duration = Duration::from_millis(200);
const PUNCH_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const OFFER_RESEND: Duration = Duration::from_secs(3);
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(20);
/// While waiting for the next attempt, look this often whether our network has changed.
const NETWORK_CHECK: Duration = Duration::from_secs(1);
/// During an attempt, look this often whether the peer may still see our address.
const ALLOWED_CHECK: Duration = Duration::from_secs(1);
/// Addresses tried for one peer, including those its probes come from.
const MAX_CANDIDATES: usize = 32;
/// Without any packet for this long, media tries the way through the server. Voice packets and
/// keep-alives normally arrive all the time.
const SILENT_AFTER: Duration = Duration::from_millis(1_500);
const STATS_PERIOD: Duration = Duration::from_secs(10);
/// After a network change QUIC moves the connecting side's path by itself. It cannot when the new
/// network has no address of the kind in use (IPv6 or IPv4): then a new attempt is needed.
const MOVE_LIMIT: Duration = Duration::from_secs(3);
/// How often the path is looked at.
const TICK: Duration = Duration::from_millis(100);
/// How far back the older voice copy may lie, in packets of 20 ms. The listener's sound is delayed
/// by as much while such copies are needed.
const MAX_COPY_BACK: usize = 6;
/// How long a group of lost packets counts.
const LOSS_MEMORY: Duration = Duration::from_secs(30);

const PING: u8 = 1;
const PONG: u8 = 2;
/// The connecting side has chosen this address.
const PICK: u8 = 3;

const STREAM_VIDEO: u8 = 2;
const MAX_STREAM: usize = 1 + crate::call_video::MAX_VIDEO_MEDIA_WIRE;

/// What a direct path is for. Either side refuses a path for something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    Call,
    Files,
}

impl Purpose {
    fn alpn(self) -> &'static [u8] {
        match self {
            Self::Call => b"ghalbol-call/2",
            Self::Files => b"ghalbol-files/1",
        }
    }
}
/// Close code: the call has ended (not just this path).
const CLOSE_CALL_ENDED: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Offer {
    /// Attempt number: both sides work on the higher one.
    pub(crate) attempt: u32,
    addrs: Vec<SocketAddr>,
    cert_sha256: String,
    /// Our public IPv4 address, when the server could tell it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mapped: Option<Mapped>,
}

struct Slot {
    peer: String,
    offer: watch::Sender<Option<Offer>>,
    link: Option<Arc<Link>>,
}

struct Link {
    conn: Connection,
    /// The latest voice packets, newest first.
    recent_voice: Mutex<VecDeque<Vec<u8>>>,
    /// How far back the older copy lies; 0: only the packet before is repeated.
    copy_back: AtomicUsize,
    /// Nothing arrives at the moment, not even keep-alives.
    silent: AtomicBool,
}

fn slots() -> &'static Mutex<HashMap<String, Slot>> {
    static SLOTS: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    SLOTS.get_or_init(Default::default)
}

/// An `ice` signal arrived for this call. Signals for calls we are not in are ignored.
pub fn on_signal(peer: &str, call_id: &str, payload: &serde_json::Value) {
    let Some(offer) = payload
        .get(OFFER_FIELD)
        .and_then(|v| serde_json::from_value::<Offer>(v.clone()).ok())
    else {
        return;
    };
    if let Ok(g) = slots().lock() {
        if let Some(slot) = g.get(call_id) {
            if crate::public_key_util::same_contact_pk(peer, &slot.peer) {
                slot.offer.send_if_modified(|cur| {
                    let changed = cur.as_ref() != Some(&offer);
                    *cur = Some(offer);
                    changed
                });
            }
        }
    }
}

fn link_for(call_id: &str) -> Option<Arc<Link>> {
    slots().lock().ok()?.get(call_id)?.link.clone()
}

fn set_link(call_id: &str, link: Option<Arc<Link>>) {
    if let Ok(mut g) = slots().lock() {
        if let Some(slot) = g.get_mut(call_id) {
            slot.link = link;
        }
    }
}

/// The call's media goes straight to the other device right now, not through the bridge.
pub fn is_direct(call_id: &str) -> bool {
    link_for(call_id).is_some_and(|link| !link.silent.load(Ordering::Relaxed))
}

/// Send one sealed media packet on the direct path. Gives it back when there is none.
pub async fn send(call_id: &str, video: bool, wire: Vec<u8>) -> Result<(), Vec<u8>> {
    let Some(link) = link_for(call_id) else {
        return Err(wire);
    };
    // It may come back, and then it is used again. Until then try the other way.
    if link.silent.load(Ordering::Relaxed) {
        return Err(wire);
    }
    let sent = if video {
        send_video(&link.conn, &wire).await
    } else {
        let datagram = {
            let mut recent = link.recent_voice.lock().unwrap_or_else(|e| e.into_inner());
            recent.push_front(wire.clone());
            recent.truncate(MAX_COPY_BACK + 1);
            let back = link.copy_back.load(Ordering::Relaxed);
            let copies = [1, back].into_iter().filter_map(|n| recent.get(n));
            let room = link.conn.max_datagram_size().unwrap_or(0);
            pack_voice(&wire, copies.take(if back > 1 { 2 } else { 1 }), room)
        };
        link.conn
            .send_datagram(datagram.into())
            .map_err(|e| e.to_string())
    };
    sent.map_err(|_| wire)
}

async fn send_video(conn: &Connection, wire: &[u8]) -> Result<(), String> {
    let mut s = conn.open_uni().await.map_err(|e| e.to_string())?;
    // The decoder needs frames in order: let older streams finish first.
    let _ = s.set_priority((s.id().index() as i32).wrapping_neg());
    s.write_all(&[STREAM_VIDEO])
        .await
        .map_err(|e| e.to_string())?;
    s.write_all(wire).await.map_err(|e| e.to_string())?;
    s.finish().map_err(|e| e.to_string())
}

/// `(len(2 LE) || packet)*`, newest first. Copies that would not fit in `room` are left out.
fn pack_voice<'a>(
    wire: &[u8],
    copies: impl IntoIterator<Item = &'a Vec<u8>>,
    room: usize,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(3 * (2 + wire.len()));
    let mut add = |packet: &[u8]| {
        out.extend_from_slice(&(packet.len() as u16).to_le_bytes());
        out.extend_from_slice(packet);
        out.len()
    };
    let mut len = add(wire);
    for copy in copies {
        if len + 2 + copy.len() <= room {
            len = add(copy);
        }
    }
    out
}

/// Packets of one datagram, oldest first.
fn unpack_voice(mut datagram: &[u8]) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();
    while let Some((len, rest)) = datagram.split_first_chunk::<2>() {
        let Some((packet, rest)) = rest.split_at_checked(u16::from_le_bytes(*len).into()) else {
            break;
        };
        packets.push(packet.to_vec());
        datagram = rest;
    }
    packets.reverse();
    packets
}

/// Watches how many packets in a row the path loses. Wi-Fi in particular can drop everything for
/// 50 to 100 ms at a time, again and again, and then the packet before is lost as well.
#[derive(Default)]
struct LossGroups {
    sent: u64,
    lost: u64,
    /// Packets sent per tick, smoothed. With video there are many more than voice packets.
    pace: f64,
    /// Lost since the last tick without a loss.
    open: u64,
    /// When each recent group ended, and how many voice packets long it was.
    groups: VecDeque<(Instant, usize)>,
}

impl LossGroups {
    /// Takes the path's totals once per [`TICK`]. Returns how far back the older copy should lie.
    fn tick(&mut self, now: Instant, sent: u64, lost: u64) -> usize {
        let (new_sent, new_lost) = (sent.saturating_sub(self.sent), lost.saturating_sub(self.lost));
        (self.sent, self.lost) = (sent, lost);
        self.pace += (new_sent as f64 - self.pace) * 0.1;
        if new_lost > 0 {
            self.open += new_lost;
        } else if self.open > 0 {
            let voice_per_tick = TICK.as_millis() as f64 / f64::from(crate::call_media::FRAME_MS);
            let per_voice = (self.pace / voice_per_tick).max(1.0);
            let len = (self.open as f64 / per_voice).round() as usize;
            self.groups.push_back((now, len));
            self.open = 0;
        }
        while self.groups.front().is_some_and(|(at, _)| now.duration_since(*at) > LOSS_MEMORY) {
            self.groups.pop_front();
        }
        // The second longest: one bad moment is not a pattern.
        let mut lens: Vec<usize> = self.groups.iter().map(|(_, len)| *len).collect();
        lens.sort_unstable_by(|a, b| b.cmp(a));
        match lens.get(1) {
            Some(&len) if len > 1 => (len + 1).min(MAX_COPY_BACK),
            _ => 0,
        }
    }
}

/// What the call provides to its direct path.
pub struct CallHooks {
    pub call_id: String,
    pub peer: String,
    /// Exactly one of the two sides connects.
    pub connects: bool,
    /// Key for one attempt's probes. Every attempt needs its own: packet counters restart.
    pub key: Box<dyn Fn(u32) -> Result<[u8; 32], String> + Send + Sync>,
    pub signal: Box<dyn Fn(serde_json::Value) + Send + Sync>,
    /// A sealed packet arrived (`true`: video).
    pub deliver: Arc<dyn Fn(bool, Vec<u8>) + Send + Sync>,
    pub ended: Box<dyn Fn() -> bool + Send + Sync>,
    /// The peer may see our address ([`crate::address_privacy`]). Once this is false, the call
    /// stays on the connect session until its end.
    pub allowed: Box<dyn Fn() -> bool + Send + Sync>,
    /// The other side closed the path because the call is over.
    pub peer_ended: Box<dyn Fn() + Send + Sync>,
}

/// Keep a direct path up for as long as the call lasts.
pub async fn run(hooks: CallHooks) {
    let (offer_tx, mut offers) = watch::channel(None);
    if let Ok(mut g) = slots().lock() {
        g.insert(
            hooks.call_id.clone(),
            Slot {
                peer: hooks.peer.clone(),
                offer: offer_tx,
                link: None,
            },
        );
    }
    // Addresses go only to someone whose call is answered.
    while crate::call_state::is_dialing(&hooks.call_id) && !(hooks.ended)() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut attempt = 0;
    let mut retry = RETRY_FIRST;
    while !(hooks.ended)() {
        if !(hooks.allowed)() {
            native_log::info(
                "call_direct",
                format!("call_id={} stays on the connect session", hooks.call_id),
            );
            break;
        }
        attempt = peer_attempt(&offers).max(attempt + 1);
        let started = Instant::now();
        // Dropping the attempt closes its socket and connection.
        let outcome = tokio::select! {
            o = run_attempt(&hooks, attempt, &mut offers) => o,
            () = until_not_allowed(&hooks) => {
                set_link(&hooks.call_id, None);
                continue;
            }
        };
        set_link(&hooks.call_id, None);
        match outcome {
            Ok(End::Call) => break,
            Ok(End::PeerCall) => {
                (hooks.peer_ended)();
                break;
            }
            Err(e) => native_log::info(
                "call_direct",
                format!("call_id={} attempt {attempt}: {e}", hooks.call_id),
            ),
        }
        if started.elapsed() > RETRY_MAX {
            retry = RETRY_FIRST;
        }
        // Wait, unless the other side already started the next attempt or our network changed: a
        // new network may allow what the last one did not.
        let until = Instant::now() + retry;
        retry = (retry * 2).min(RETRY_MAX);
        let addrs = local_addrs(1);
        let mut checked = Instant::now();
        while Instant::now() < until && peer_attempt(&offers) <= attempt && !(hooks.ended)() {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if checked.elapsed() > NETWORK_CHECK {
                checked = Instant::now();
                let now = local_addrs(1);
                if !now.is_empty() && now != addrs {
                    retry = RETRY_FIRST;
                    break;
                }
            }
        }
    }
    if let Ok(mut g) = slots().lock() {
        g.remove(&hooks.call_id);
    }
}

async fn until_not_allowed(hooks: &CallHooks) {
    while (hooks.allowed)() {
        tokio::time::sleep(ALLOWED_CHECK).await;
    }
}

fn peer_attempt(offers: &watch::Receiver<Option<Offer>>) -> u32 {
    offers.borrow().as_ref().map_or(0, |o| o.attempt)
}

enum End {
    Call,
    PeerCall,
}

async fn run_attempt(
    hooks: &CallHooks,
    attempt: u32,
    offers: &mut watch::Receiver<Option<Offer>>,
) -> Result<End, String> {
    let own = Prepared::new(attempt).await?;
    let port = own.port;
    let payload = serde_json::json!({ OFFER_FIELD: own.offer });
    let peer = loop {
        (hooks.signal)(payload.clone());
        let resend = Instant::now() + OFFER_RESEND;
        while Instant::now() < resend && peer_attempt(offers) < attempt && !(hooks.ended)() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if (hooks.ended)() {
            return Ok(End::Call);
        }
        let current = offers.borrow_and_update().clone();
        match current {
            Some(o) if o.attempt == attempt => break o,
            Some(o) if o.attempt > attempt => return Err("peer is on a newer attempt".into()),
            _ => {}
        }
    };
    let key_base = (hooks.key)(attempt)?;
    let (endpoint, conn, addr) =
        own.connect(&peer, &key_base, hooks.connects, Purpose::Call, &hooks.call_id).await?;
    native_log::info(
        "call_direct",
        format!(
            "connected call_id={} attempt={attempt} connects={} ipv6={} rtt_ms={}",
            hooks.call_id,
            hooks.connects,
            is_ipv6(addr),
            conn.rtt().as_millis()
        ),
    );
    let link = Arc::new(Link {
        conn: conn.clone(),
        recent_voice: Mutex::new(VecDeque::new()),
        copy_back: AtomicUsize::new(0),
        silent: AtomicBool::new(false),
    });
    set_link(&hooks.call_id, Some(Arc::clone(&link)));
    let end = receive(hooks, &link, attempt, offers, port).await;
    if matches!(end, Ok(End::Call)) {
        conn.close(VarInt::from_u32(CLOSE_CALL_ENDED), b"");
    } else {
        conn.close(VarInt::from_u32(0), b"");
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), endpoint.wait_idle()).await;
    end
}

/// This device's side of one attempt: its socket, certificate and addresses.
pub(crate) struct Prepared {
    pub(crate) offer: Offer,
    socket: UdpSocket,
    port: u16,
    cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
    nat64: Option<Nat64>,
}

impl Prepared {
    pub(crate) async fn new(attempt: u32) -> Result<Self, String> {
        let (cert, key) = make_cert()?;
        let socket = UdpSocket::from_std(bind_socket()?).map_err(|e| e.to_string())?;
        let port = socket.local_addr().map_err(|e| e.to_string())?.port();
        let own = local_addrs(port);
        // Without IPv4 of our own, reach IPv4 through the network's translator.
        let nat64 = if own.iter().any(SocketAddr::is_ipv4) { None } else { Nat64::find().await };
        let mapped = match crate::call_addr::servers().await {
            Some(s) => crate::call_addr::find(&socket, s.map(|a| via(nat64, a))).await,
            None => None,
        };
        let offer = Offer { attempt, addrs: own, cert_sha256: fingerprint(&cert), mapped };
        Ok(Self { offer, socket, port, cert, key, nat64 })
    }

    /// Open the way to the peer whose offer came for the same attempt. Exactly one side `connects`.
    pub(crate) async fn connect(
        self,
        peer: &Offer,
        key_base: &[u8; 32],
        connects: bool,
        purpose: Purpose,
        id: &str,
    ) -> Result<(Endpoint, Connection, SocketAddr), String> {
        let candidates: Vec<SocketAddr> =
            candidates(peer).into_iter().map(|a| via(self.nat64, a)).collect();
        native_log::info(
            "call_direct",
            format!(
                "{purpose:?} id={id} attempt {}: {} address(es) to try, nat64={}, public ipv4 here={} there={}",
                self.offer.attempt,
                candidates.len(),
                self.nat64.is_some(),
                describe(self.offer.mapped),
                describe(peer.mapped)
            ),
        );
        let mut probes =
            Probes::new(&probe_key(key_base, &self.offer.cert_sha256, &peer.cert_sha256), connects);
        let (socket, addr) = punch(self.socket, &mut probes, &candidates, connects)
            .await?
            .ok_or_else(|| format!("no direct path to {} address(es)", candidates.len()))?;
        let (endpoint, conn) = if connects {
            connect(socket, addr, self.cert, self.key, &peer.cert_sha256, purpose).await?
        } else {
            accept(socket, self.cert, self.key, &peer.cert_sha256, purpose).await?
        };
        Ok((endpoint, conn, addr))
    }
}

async fn receive(
    hooks: &CallHooks,
    link: &Link,
    attempt: u32,
    offers: &watch::Receiver<Option<Offer>>,
    port: u16,
) -> Result<End, String> {
    let conn = &link.conn;
    let mut network = WorkingNetwork::new(local_addrs(port));
    let mut heard = conn.stats().udp_rx.datagrams;
    let mut heard_at = Instant::now();
    let mut tick = tokio::time::interval(TICK);
    let mut stats_at = Instant::now();
    let mut losses = LossGroups::default();
    loop {
        let lost = tokio::select! {
            s = conn.accept_uni() => match s {
                Ok(mut s) => {
                    let deliver = Arc::clone(&hooks.deliver);
                    // Its own task: a stream waiting for a resend must not hold up the others.
                    tokio::spawn(async move {
                        if let Ok(data) = s.read_to_end(MAX_STREAM).await {
                            if let Some((&STREAM_VIDEO, wire)) = data.split_first() {
                                deliver(true, wire.to_vec());
                            }
                        }
                    });
                    continue;
                }
                Err(e) => e,
            },
            d = conn.read_datagram() => match d {
                Ok(d) => {
                    for wire in unpack_voice(&d) {
                        (hooks.deliver)(false, wire);
                    }
                    continue;
                }
                Err(e) => e,
            },
            _ = tick.tick() => {
                if (hooks.ended)() {
                    return Ok(End::Call);
                }
                if peer_attempt(offers) > attempt {
                    return Err("peer lost the path".into());
                }
                let stats = conn.stats();
                let back = losses.tick(Instant::now(), stats.path.sent_packets, stats.path.lost_packets);
                link.copy_back.store(back, Ordering::Relaxed);
                let now_heard = stats.udp_rx.datagrams;
                if now_heard != heard {
                    heard = now_heard;
                    heard_at = Instant::now();
                    if network.seen_at.elapsed() >= NETWORK_CHECK {
                        network.heard(local_addrs(port));
                    }
                }
                let silent = heard_at.elapsed() > SILENT_AFTER;
                if link.silent.swap(silent, Ordering::Relaxed) != silent {
                    native_log::info(
                        "call_direct",
                        format!("path call_id={} silent={silent}", hooks.call_id),
                    );
                }
                // The peer follows the connecting side to a new address by itself (QUIC
                // migration). The other side has to tell its new one.
                let limit = if hooks.connects { MOVE_LIMIT } else { SILENT_AFTER };
                if heard_at.elapsed() > limit && network.changed_to(&local_addrs(port)) {
                    return Err("own network changed".into());
                }
                if stats_at.elapsed() >= STATS_PERIOD {
                    stats_at = Instant::now();
                    let p = stats.path;
                    native_log::info(
                        "call_direct",
                        format!(
                            "path call_id={} rtt_ms={} sent={} lost={} received={} cwnd={} copy_back={back}",
                            hooks.call_id,
                            p.rtt.as_millis(),
                            p.sent_packets,
                            p.lost_packets,
                            stats.udp_rx.datagrams,
                            p.cwnd
                        ),
                    );
                }
                continue;
            }
        };
        return match lost {
            ConnectionError::ApplicationClosed(c)
                if c.error_code == VarInt::from_u32(CLOSE_CALL_ENDED) =>
            {
                Ok(End::PeerCall)
            }
            e => Err(format!("path lost: {e}")),
        };
    }
}

/// The addresses this device had while packets still arrived. A call may have changed networks
/// before without losing its path, so those from its start say nothing.
struct WorkingNetwork {
    worked: Vec<SocketAddr>,
    seen: Vec<SocketAddr>,
    seen_at: Instant,
}

impl WorkingNetwork {
    fn new(now: Vec<SocketAddr>) -> Self {
        Self { worked: now.clone(), seen: now, seen_at: Instant::now() }
    }

    /// Packets have arrived since the last look. The change may have come after the last of them,
    /// so only the addresses of the look before are known to have worked.
    fn heard(&mut self, now: Vec<SocketAddr>) {
        self.worked = std::mem::replace(&mut self.seen, now);
        self.seen_at = Instant::now();
    }

    /// True when this device is on another network now. Without any network it is not: an attempt
    /// needs one.
    fn changed_to(&self, now: &[SocketAddr]) -> bool {
        !now.is_empty() && now != self.worked
    }
}

/// Probes are sealed with something only the two devices know: the certificate fingerprints, which
/// are random and only travel encrypted. `base` alone can be computed from public ids.
fn probe_key(base: &[u8; 32], own_cert: &str, peer_cert: &str) -> [u8; 32] {
    let (first, second) = if own_cert < peer_cert {
        (own_cert, peer_cert)
    } else {
        (peer_cert, own_cert)
    };
    let mut h = Sha256::new();
    h.update(b"ghalbol call probe v2");
    h.update(base);
    h.update(Sha256::digest(first));
    h.update(Sha256::digest(second));
    h.finalize().into()
}

/// Sealed probe packets: only the other side of this call can make or answer them.
struct Probes {
    crypto: MediaCrypto,
    seq: u64,
    epoch: Instant,
}

impl Probes {
    fn new(key: &[u8; 32], connects: bool) -> Self {
        Self {
            crypto: MediaCrypto::new(key, connects),
            seq: 0,
            epoch: Instant::now(),
        }
    }

    fn seal(&mut self, kind: u8, ts: u32) -> Vec<u8> {
        let frame = MediaFrame {
            seq: self.seq,
            ts,
            flags: kind,
            payload: Vec::new(),
        };
        self.seq += 1;
        self.crypto.seal(&frame).unwrap_or_default()
    }

    fn open(&self, wire: &[u8]) -> Option<(u8, u32)> {
        self.crypto.open(wire).ok().map(|f| (f.flags, f.ts))
    }

    fn now_ms(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32
    }
}

/// Probe until both sides agree on an address. `None`: nothing got through.
async fn punch(
    socket: UdpSocket,
    probes: &mut Probes,
    candidates: &[SocketAddr],
    connects: bool,
) -> Result<Option<(StdUdpSocket, SocketAddr)>, String> {
    let mut candidates: Vec<SocketAddr> =
        candidates.iter().map(|c| crate::call_addr::sendable(&socket, *c)).collect();
    let started = Instant::now();
    let mut tick = tokio::time::interval(PROBE_INTERVAL);
    let mut buf = [0u8; 2048];
    let mut best: Option<((bool, u32), SocketAddr)> = None;
    let mut decide_at: Option<Instant> = None;
    let picked = loop {
        tokio::select! {
            _ = tick.tick() => {
                if started.elapsed() > PUNCH_TIMEOUT {
                    return Ok(None);
                }
                let ping = probes.seal(PING, probes.now_ms());
                for c in &candidates {
                    let _ = socket.send_to(&ping, c).await;
                }
            }
            r = socket.recv_from(&mut buf) => {
                // Errors here are earlier probes bouncing back; the timeout ends the attempt.
                let Ok((n, from)) = r else { continue };
                match probes.open(&buf[..n]) {
                    Some((PING, ts)) => {
                        let pong = probes.seal(PONG, ts);
                        let _ = socket.send_to(&pong, from).await;
                        // It came through from an address that was not in the offer: go back the
                        // same way.
                        if candidates.len() < MAX_CANDIDATES && !candidates.contains(&from) {
                            candidates.push(from);
                            let ping = probes.seal(PING, probes.now_ms());
                            let _ = socket.send_to(&ping, from).await;
                        }
                    }
                    Some((PONG, ts)) if connects => {
                        // IPv6 first: it has no router table entry that can run out. Then the
                        // fastest.
                        let rank = (!is_ipv6(from), probes.now_ms().saturating_sub(ts));
                        if best.is_none_or(|(b, _)| rank < b) {
                            best = Some((rank, from));
                        }
                        decide_at.get_or_insert_with(|| Instant::now() + GATHER);
                    }
                    Some((PICK, _)) if !connects => break from,
                    _ => {}
                }
            }
            _ = tokio::time::sleep_until(decide_at.unwrap_or(started + PUNCH_TIMEOUT * 2).into()) => {
                if let Some((_, addr)) = best {
                    break addr;
                }
            }
        }
    };
    if connects {
        for _ in 0..5 {
            let pick = probes.seal(PICK, 0);
            let _ = socket.send_to(&pick, picked).await;
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
    let socket = socket.into_std().map_err(|e| e.to_string())?;
    Ok(Some((socket, picked)))
}

fn transport_config(purpose: Purpose) -> quinn::TransportConfig {
    let mut t = quinn::TransportConfig::default();
    t.keep_alive_interval(Some(Duration::from_secs(1)));
    // Long enough for a mobile network change; see also [`SILENT_AFTER`].
    t.max_idle_timeout(Some(VarInt::from_u32(10_000).into()));
    // Probes just measured the way: the 333 ms default only delays the first resends.
    t.initial_rtt(Duration::from_millis(100));
    t.max_concurrent_uni_streams(VarInt::from_u32(1024));
    // Files use one stream with both directions; calls none.
    t.max_concurrent_bidi_streams(VarInt::from_u32(u32::from(purpose == Purpose::Files)));
    // Mobile links lose packets without being full; BBR does not slow down for that alone.
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    t
}

async fn connect(
    socket: StdUdpSocket,
    addr: SocketAddr,
    cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
    peer_sha256: &str,
    purpose: Purpose,
) -> Result<(Endpoint, Connection), String> {
    let mut tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCert::new(peer_sha256)))
        .with_client_auth_cert(vec![cert], key.into())
        .map_err(|e| e.to_string())?;
    tls.alpn_protocols = vec![purpose.alpn().to_vec()];
    let tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|e| e.to_string())?;
    let mut config = quinn::ClientConfig::new(Arc::new(tls));
    config.transport_config(Arc::new(transport_config(purpose)));
    let endpoint = Endpoint::new(
        EndpointConfig::default(),
        None,
        socket,
        Arc::new(TokioRuntime),
    )
    .map_err(|e| e.to_string())?;
    let connecting = endpoint
        .connect_with(config, addr, "ghalbol")
        .map_err(|e| e.to_string())?;
    let conn = tokio::time::timeout(CONNECT_TIMEOUT, connecting)
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|e| format!("connect: {e}"))?;
    Ok((endpoint, conn))
}

async fn accept(
    socket: StdUdpSocket,
    cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
    peer_sha256: &str,
    purpose: Purpose,
) -> Result<(Endpoint, Connection), String> {
    let mut tls = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_client_cert_verifier(Arc::new(PinnedCert::new(peer_sha256)))
        .with_single_cert(vec![cert], key.into())
        .map_err(|e| e.to_string())?;
    tls.alpn_protocols = vec![purpose.alpn().to_vec()];
    let tls = quinn::crypto::rustls::QuicServerConfig::try_from(tls).map_err(|e| e.to_string())?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(tls));
    config.transport_config(Arc::new(transport_config(purpose)));
    let endpoint = Endpoint::new(
        EndpointConfig::default(),
        Some(config),
        socket,
        Arc::new(TokioRuntime),
    )
    .map_err(|e| e.to_string())?;
    let conn = tokio::time::timeout(CONNECT_TIMEOUT, async {
        // A handshake without the peer's certificate fails, and the wait goes on.
        while let Some(incoming) = endpoint.accept().await {
            if let Ok(conn) = incoming.await {
                return Ok(conn);
            }
        }
        Err("endpoint closed".to_string())
    })
    .await
    .map_err(|_| "peer did not connect".to_string())??;
    Ok((endpoint, conn))
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

fn make_cert() -> Result<(CertificateDer<'static>, PrivatePkcs8KeyDer<'static>), String> {
    let c = rcgen::generate_simple_self_signed(vec!["ghalbol".to_string()])
        .map_err(|e| format!("call certificate: {e}"))?;
    let key = PrivatePkcs8KeyDer::from(c.signing_key.serialize_der());
    Ok((c.cert.der().clone(), key))
}

fn fingerprint(cert: &CertificateDer<'_>) -> String {
    hex::encode(Sha256::digest(cert))
}

/// Accepts exactly the certificate whose fingerprint came in the sealed signal.
#[derive(Debug)]
struct PinnedCert {
    sha256: String,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl PinnedCert {
    fn new(sha256: &str) -> Self {
        Self {
            sha256: sha256.to_string(),
            provider: provider(),
        }
    }

    fn check(&self, cert: &CertificateDer<'_>) -> Result<(), rustls::Error> {
        if fingerprint(cert) == self.sha256 {
            Ok(())
        } else {
            Err(rustls::Error::General("not the peer's certificate".into()))
        }
    }

    fn check_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }
}

impl rustls::client::danger::ServerCertVerifier for PinnedCert {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        self.check(end_entity)?;
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.check_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Showing a certificate is mandatory: that is the trait's default.
impl rustls::server::danger::ClientCertVerifier for PinnedCert {
    fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<rustls::server::danger::ClientCertVerified, rustls::Error> {
        self.check(end_entity)?;
        Ok(rustls::server::danger::ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.check_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// One socket for IPv4 and IPv6; IPv4 only where the system has no IPv6.
fn bind_socket() -> Result<StdUdpSocket, String> {
    use socket2::{Domain, Protocol, Socket, Type};
    let dual = || -> std::io::Result<StdUdpSocket> {
        let s = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
        s.set_only_v6(false)?;
        s.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)).into())?;
        Ok(s.into())
    };
    let socket = dual()
        .or_else(|_| StdUdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)))
        .map_err(|e| format!("udp bind: {e}"))?;
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(socket)
}

/// Our own addresses, the ones the system uses for the internet first. Nothing is sent.
fn local_addrs(port: u16) -> Vec<SocketAddr> {
    let mut ips: Vec<IpAddr> = Vec::new();
    for (bind, target) in [("[::]:0", "[2001:db8::1]:9"), ("0.0.0.0:0", "192.0.2.1:9")] {
        if let Ok(s) = StdUdpSocket::bind(bind) {
            if s.connect(target).is_ok() {
                ips.extend(s.local_addr().map(|a| a.ip()));
            }
        }
    }
    ips.extend(
        if_addrs::get_if_addrs()
            .unwrap_or_default()
            .iter()
            .map(|i| i.ip()),
    );
    let mut out: Vec<SocketAddr> = Vec::new();
    for ip in ips {
        let addr = SocketAddr::new(ip, port);
        if usable_ip(ip) && !out.contains(&addr) && out.len() < MAX_ADDRS {
            out.push(addr);
        }
    }
    out
}

fn usable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_link_local())
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unicast_link_local()
                || v6.to_ipv4_mapped().is_some())
        }
    }
}

/// Everything to try for the peer. Both sides use the same order: where both routers count their
/// ports up, the n-th address here then meets the n-th port there.
fn candidates(peer: &Offer) -> Vec<SocketAddr> {
    let mut out = usable_addrs(&peer.addrs);
    for a in peer.mapped.map(|m| m.candidates()).unwrap_or_default() {
        for a in usable_addrs(&[a]) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    out
}

fn is_ipv6(addr: SocketAddr) -> bool {
    addr.ip().to_canonical().is_ipv6()
}

fn via(nat64: Option<Nat64>, addr: SocketAddr) -> SocketAddr {
    nat64.map_or(addr, |n| n.reach(addr))
}

/// For the log: how the router behaves, without the address.
fn describe(mapped: Option<Mapped>) -> String {
    mapped.map_or_else(|| "unknown".into(), |m| format!("port step {}", m.step))
}

/// The peer's addresses, IPv4 in its IPv6 form ([`crate::call_addr::sendable`]).
fn usable_addrs(addrs: &[SocketAddr]) -> Vec<SocketAddr> {
    addrs
        .iter()
        .filter(|a| usable_ip(a.ip()) && a.port() != 0)
        .take(MAX_ADDRS)
        .map(|a| match a.ip() {
            IpAddr::V4(v4) => SocketAddr::new(v4.to_ipv6_mapped().into(), a.port()),
            IpAddr::V6(_) => *a,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_change_is_measured_from_the_last_one_that_worked() {
        let wifi: Vec<SocketAddr> = vec!["192.0.2.7:4000".parse().unwrap()];
        let mobile: Vec<SocketAddr> = vec!["198.51.100.9:4000".parse().unwrap()];
        let mut network = WorkingNetwork::new(mobile.clone());
        // Moved to Wi-Fi and the path came along.
        network.heard(wifi.clone());
        network.heard(wifi.clone());
        assert!(!network.changed_to(&wifi));
        // Wi-Fi goes: back on the network of the call's start, which is a change all the same.
        assert!(!network.changed_to(&[]));
        assert!(network.changed_to(&mobile));
        // The last packets arrived just before the change, and the look came just after it.
        network.heard(mobile.clone());
        assert!(network.changed_to(&mobile));
    }

    #[test]
    fn voice_datagram_carries_copies_that_fit() {
        let copies = [b"two".to_vec(), b"one".to_vec()];
        let all = [b"one".to_vec(), b"two".to_vec(), b"three".to_vec()];
        assert_eq!(unpack_voice(&pack_voice(b"three", &copies, 1200)), all);
        assert_eq!(unpack_voice(&pack_voice(b"three", &copies, 12)), all[1..]);
        assert_eq!(unpack_voice(&pack_voice(b"three", &copies, 0)), all[2..]);
        assert!(unpack_voice(&[9]).is_empty());
        assert!(unpack_voice(&[9, 0, 1]).is_empty());
    }

    /// `per_tick` packets every tick; each entry of `lost` is lost one second after the last.
    fn copy_back_after(per_tick: u64, lost: &[u64], quiet_secs: u64) -> usize {
        let mut losses = LossGroups::default();
        let (mut now, mut sent, mut all_lost, mut back) = (Instant::now(), 0, 0, 0);
        let mut second = |lost: u64| {
            for tick in 0..10 {
                now += TICK;
                sent += per_tick;
                all_lost += if tick == 5 { lost } else { 0 };
                back = losses.tick(now, sent, all_lost);
            }
            back
        };
        for _ in 0..5 {
            second(0);
        }
        let mut last = 0;
        for lost in lost {
            last = second(*lost);
        }
        for _ in 0..quiet_secs {
            last = second(0);
        }
        last
    }

    #[test]
    fn older_copy_follows_the_length_of_the_losses() {
        assert_eq!(copy_back_after(5, &[], 0), 0);
        assert_eq!(copy_back_after(5, &[1, 1, 1, 1], 0), 0, "the packet before covers these");
        assert_eq!(copy_back_after(5, &[9], 0), 0, "once is not a pattern");
        assert_eq!(copy_back_after(5, &[4, 3, 4], 0), 5);
        assert_eq!(copy_back_after(5, &[30, 30], 0), MAX_COPY_BACK);
        assert_eq!(copy_back_after(100, &[40, 40], 0), 3, "most of these are video");
        assert_eq!(copy_back_after(5, &[4, 4], 32), 0, "forgotten when the path is good again");
    }

    #[test]
    fn only_routable_peer_addresses_are_probed() {
        let addrs: Vec<SocketAddr> = [
            "127.0.0.1:5",
            "[::1]:5",
            "224.0.0.1:5",
            "169.254.1.1:5",
            "192.168.1.4:0",
            "192.168.1.4:5",
            "[2001:db8::7]:5",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let got = usable_addrs(&addrs);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], "[::ffff:192.168.1.4]:5".parse().unwrap());
    }

    /// Hooks that only record what would go to the peer.
    fn quiet_hooks(
        call_id: &str,
        allowed: Arc<AtomicBool>,
        signals: Arc<Mutex<Vec<serde_json::Value>>>,
    ) -> CallHooks {
        CallHooks {
            call_id: call_id.into(),
            peer: "02".repeat(33),
            connects: true,
            key: Box::new(|_| Ok([7u8; 32])),
            signal: Box::new(move |v| signals.lock().unwrap().push(v)),
            deliver: Arc::new(|_, _| {}),
            ended: Box::new(|| false),
            allowed: Box::new(move || allowed.load(Ordering::Relaxed)),
            peer_ended: Box::new(|| {}),
        }
    }

    #[tokio::test]
    async fn no_address_leaves_when_it_is_hidden() {
        let (allowed, signals) = (Arc::new(AtomicBool::new(false)), Arc::default());
        let run = run(quiet_hooks("hidden-1", allowed, Arc::clone(&signals)));
        tokio::time::timeout(Duration::from_secs(5), run).await.expect("does not wait for the call to end");
        assert!(signals.lock().unwrap().is_empty());
        assert!(slots().lock().unwrap().get("hidden-1").is_none(), "the peer's offers are ignored");
    }

    #[tokio::test]
    async fn hiding_the_address_during_a_call_ends_the_attempt() {
        let (allowed, signals) = (Arc::new(AtomicBool::new(true)), Arc::default());
        let task = tokio::spawn(run(quiet_hooks("hidden-2", Arc::clone(&allowed), Arc::clone(&signals))));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!task.is_finished());
        allowed.store(false, Ordering::Relaxed);
        tokio::time::timeout(Duration::from_secs(5), task).await.expect("stops").unwrap();
        allowed.store(true, Ordering::Relaxed);
        assert!(slots().lock().unwrap().get("hidden-2").is_none());
    }

    fn loopback(port: u16) -> Vec<SocketAddr> {
        vec![SocketAddr::new(Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(), port)]
    }

    /// `client_pin` / `server_pin`: what each side was told about the other; `None`: the truth.
    async fn pair(
        client_pin: Option<&str>,
        server_pin: Option<&str>,
    ) -> (Result<(Endpoint, Connection), String>, Result<(Endpoint, Connection), String>) {
        pair_on([bind_socket().unwrap(), bind_socket().unwrap()], client_pin, server_pin).await
    }

    async fn pair_on(
        sockets: [StdUdpSocket; 2],
        client_pin: Option<&str>,
        server_pin: Option<&str>,
    ) -> (Result<(Endpoint, Connection), String>, Result<(Endpoint, Connection), String>) {
        let key = [7u8; 32];
        let [a, b] = sockets.map(|s| UdpSocket::from_std(s).unwrap());
        let (pa, pb) = (a.local_addr().unwrap().port(), b.local_addr().unwrap().port());
        let ((ca, ka), (cb, kb)) = (make_cert().unwrap(), make_cert().unwrap());
        let pin_b = client_pin.map_or_else(|| fingerprint(&cb), str::to_string);
        let pin_a = server_pin.map_or_else(|| fingerprint(&ca), str::to_string);
        let client = async {
            let mut probes = Probes::new(&key, true);
            let (s, addr) = punch(a, &mut probes, &loopback(pb), true).await?.ok_or("client punch")?;
            connect(s, addr, ca, ka, &pin_b, Purpose::Call).await
        };
        let server = async {
            let mut probes = Probes::new(&key, false);
            let (s, _) = punch(b, &mut probes, &loopback(pa), false).await?.ok_or("server punch")?;
            accept(s, cb, kb, &pin_a, Purpose::Call).await
        };
        tokio::join!(client, server)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn punch_connect_and_carry_media() {
        let (a, b) = pair(None, None).await;
        let ((_ea, a), (_eb, b)) = (a.unwrap(), b.unwrap());
        send_video(&a, b"frame").await.unwrap();
        let got = b.accept_uni().await.unwrap().read_to_end(MAX_STREAM).await.unwrap();
        assert_eq!(got, b"\x02frame");
        b.send_datagram(pack_voice(b"voice", &[], 0).into()).unwrap();
        assert_eq!(unpack_voice(&a.read_datagram().await.unwrap()), vec![b"voice".to_vec()]);
    }

    /// The socket [`bind_socket`] falls back to where the system has no IPv6.
    #[tokio::test(flavor = "multi_thread")]
    async fn connects_where_the_system_has_no_ipv6() {
        let ipv4 = || {
            let s = StdUdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
            s.set_nonblocking(true).unwrap();
            s
        };
        let (a, b) = pair_on([ipv4(), ipv4()], None, None).await;
        let ((_ea, a), (_eb, b)) = (a.unwrap(), b.unwrap());
        send_video(&a, b"frame").await.unwrap();
        let got = b.accept_uni().await.unwrap().read_to_end(MAX_STREAM).await.unwrap();
        assert_eq!(got, b"\x02frame");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn wrong_certificate_is_refused() {
        assert!(pair(Some("00"), None).await.0.is_err());
    }

    /// Someone who knows both ids, the call id and the port, and so passes every probe, but does
    /// not have the certificate named in the peer's signed offer.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_impostor_who_connects_is_refused() {
        let (client, server) = pair(None, Some("00")).await;
        assert!(server.is_err());
        // The connecting side may think it is connected for a moment, then it is turned away.
        if let Ok((_endpoint, conn)) = client {
            let closed = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
            assert!(closed.is_ok());
        }
    }

    /// As before certificates were required on both sides: no fallback for it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_connection_without_a_certificate_is_refused() {
        let ((ca, _), (cb, kb)) = (make_cert().unwrap(), make_cert().unwrap());
        let (a, b) = (bind_socket().unwrap(), bind_socket().unwrap());
        let a = UdpSocket::from_std(a).unwrap();
        let addr = crate::call_addr::sendable(&a, loopback(b.local_addr().unwrap().port())[0]);
        let a = a.into_std().unwrap();
        let mut tls = rustls::ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedCert::new(&fingerprint(&cb))))
            .with_no_client_auth();
        tls.alpn_protocols = vec![Purpose::Call.alpn().to_vec()];
        let tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
        let endpoint =
            Endpoint::new(EndpointConfig::default(), None, a, Arc::new(TokioRuntime)).unwrap();
        let config = quinn::ClientConfig::new(Arc::new(tls));
        let client = async {
            if let Ok(conn) = endpoint.connect_with(config, addr, "ghalbol").unwrap().await {
                conn.closed().await;
            }
        };
        let pin = fingerprint(&ca);
        let (_, server) = tokio::join!(client, accept(b, cb, kb, &pin, Purpose::Call));
        assert!(server.is_err());
    }

    #[test]
    fn probe_keys_need_both_certificates() {
        let base = [7u8; 32];
        assert_eq!(probe_key(&base, "a", "b"), probe_key(&base, "b", "a"));
        assert_ne!(probe_key(&base, "a", "b"), probe_key(&base, "a", "c"));
        assert_ne!(probe_key(&base, "a", "b"), base);
    }

    #[test]
    fn every_attempt_has_its_own_probe_key() {
        let base = [7u8; 32];
        let own = || fingerprint(&make_cert().unwrap().0);
        // Even with the same attempt number and the same offer from the other side.
        assert_ne!(probe_key(&base, &own(), "peer"), probe_key(&base, &own(), "peer"));
    }

    /// One side learns the other's address only from its probes, as behind a router that uses
    /// an unexpected port.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_probe_from_an_unknown_address_is_followed() {
        let key = [7u8; 32];
        let a = UdpSocket::from_std(bind_socket().unwrap()).unwrap();
        let b = UdpSocket::from_std(bind_socket().unwrap()).unwrap();
        let (pa, pb) = (a.local_addr().unwrap().port(), b.local_addr().unwrap().port());
        let (mut ka, mut kb) = (Probes::new(&key, true), Probes::new(&key, false));
        let to_a = loopback(pa);
        let (got_a, got_b) =
            tokio::join!(punch(a, &mut ka, &[], true), punch(b, &mut kb, &to_a, false));
        assert_eq!(got_a.unwrap().unwrap().1.port(), pb);
        assert_eq!(got_b.unwrap().unwrap().1.port(), pa);
    }

    #[test]
    fn offers_without_a_public_address_are_still_read() {
        let old = r#"{"attempt":1,"addrs":["192.168.1.4:5"],"cert_sha256":"x"}"#;
        let mut offer: Offer = serde_json::from_str(old).unwrap();
        assert_eq!(candidates(&offer).len(), 1);
        offer.mapped = Some(Mapped { addr: "203.0.113.7:500".parse().unwrap(), step: 1 });
        let all = candidates(&offer);
        assert_eq!((all.len(), all[1]), (17, "[::ffff:203.0.113.7]:501".parse().unwrap()));
    }
}
