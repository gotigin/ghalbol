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
//!
//! The same connection can also run through the coord server ([`Way::Relay`], [`crate::call_relay`]),
//! for calls that have no direct path or may not use one. Its offer names no address, and its packets
//! are only taken from, and only go to, the server. A direct path is always preferred.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use quinn::{
    AsyncUdpSocket, Connection, ConnectionError, Endpoint, EndpointConfig, Runtime, TokioRuntime, VarInt,
};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;
use tokio::sync::watch;

use crate::call_addr::{Mapped, Nat64};
use crate::call_media::{MediaCrypto, MediaFrame};
use crate::call_pace::{Pace, PaceConfig};
use crate::call_relay::{Joiner, RelaySocket, Ticket};
use crate::call_video::Path;
use crate::p2p::native_log;

/// How the connection reaches the peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Way {
    Direct,
    /// Through the coord server, which passes the packets on.
    Relay,
}

impl Way {
    /// Key of the offer inside the `ice` signal payload.
    fn offer_field(self) -> &'static str {
        match self {
            Self::Direct => "direct_v1",
            Self::Relay => "relay_v1",
        }
    }

    /// Attempts of the two ways are counted separately, but never share a key.
    fn key_number(self, attempt: u32) -> u32 {
        match self {
            Self::Direct => attempt,
            Self::Relay => attempt | 1 << 31,
        }
    }
}

/// Where a direct path is allowed, it gets this long before the relay is asked for.
const DIRECT_FIRST: Duration = Duration::from_secs(3);
/// Tell the relay this often where we are, and more often while nothing arrives.
const REJOIN: Duration = Duration::from_secs(3);
const REJOIN_SILENT: Duration = Duration::from_millis(500);
/// Joining again did not help for this long: start over.
const RELAY_LOST: Duration = Duration::from_secs(6);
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
/// Without any confirmation for this long, media tries the way through the server. Voice packets and
/// keep-alives normally go out, and are confirmed, all the time.
const SILENT_AFTER: Duration = Duration::from_millis(1_500);
/// Voice packets go out every 20 ms: without any confirmation for this long, there is an outage.
const PAUSE: Duration = Duration::from_millis(500);
const STATS_PERIOD: Duration = Duration::from_secs(10);
/// After a network change QUIC moves the connecting side's path by itself. It cannot when the new
/// network has no address of the kind in use (IPv6 or IPv4): then a new attempt is needed.
const MOVE_LIMIT: Duration = Duration::from_secs(3);
/// An attempt that ends with this is followed by the next one at once.
const OWN_NETWORK_CHANGED: &str = "own network changed";
/// How often the path is looked at.
const TICK: Duration = Duration::from_millis(100);
/// How far back the older voice copy may lie, in packets of 20 ms. The listener's sound is delayed
/// by as much while such copies are needed.
const MAX_COPY_BACK: usize = 6;
/// Loss ratio from which an older voice copy is sent, whatever the groups, and how far back.
const BACK_FROM_LOSS: [(f64, usize); 2] = [(0.1, MAX_COPY_BACK), (0.03, 4)];
/// What is left of the counts for that ratio after each [`TICK`]: about five seconds.
const LOSS_FADES: f64 = 0.98;
/// Fewer losses than this say nothing about a ratio.
const LOSSES_FOR_RATIO: f64 = 4.5;
/// Losses in more ticks than this in a row are no group.
const LONGEST_GROUP: u32 = 5;
/// Where a lost packet is only replaced after a long round trip, every picture is sent again this
/// much later: long enough for a short outage to be over, short enough to come in time.
pub(crate) const NEXT_COPY_AFTER: Duration = Duration::from_millis(70);
/// How many earlier video packets a copy is compared with.
const COPY_MEMORY: usize = 4_096;
/// Video packets remembered while they are on the way: several seconds of the best picture.
const MAX_VIDEO_UNDER_WAY: usize = 4_096;
/// How long a group of lost packets counts.
const LOSS_MEMORY: Duration = Duration::from_secs(30);

const PING: u8 = 1;
const PONG: u8 = 2;
/// The connecting side has chosen this address.
const PICK: u8 = 3;

const STREAM_VIDEO: u8 = 2;
/// Pictures have 0 and less.
const ACK_PRIORITY: i32 = 1;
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
    /// This side leaves out pictures that come twice ([`NEXT_COPY_AFTER`]).
    #[serde(default)]
    takes_copies: bool,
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
    /// When packets were last confirmed.
    heard_at: Mutex<Instant>,
    /// Since when packets have been arriving without an outage.
    steady_since: Mutex<Option<Instant>>,
    /// How often every picture is sent.
    copies: AtomicU32,
    /// Packets per thousand that go out once more, and how much of the next one is due.
    extra: AtomicU32,
    extra_due: AtomicU32,
    pace: Option<Arc<Pace>>,
    peer_takes_copies: bool,
    /// Video packets that may still be on the way, oldest first.
    video: Mutex<VecDeque<SentVideo>>,
    next_packet: AtomicU64,
    /// Counts [`Link::abandon_video`].
    abandoned: AtomicU32,
}

struct SentVideo {
    /// The same for all copies of a packet.
    packet: u64,
    at: Instant,
    bytes: usize,
    stream: quinn::SendStream,
}

impl SentVideo {
    /// The peer has not confirmed all of it.
    fn is_under_way(&self) -> bool {
        self.stream.priority().is_ok()
    }
}

impl Link {
    fn new(conn: Connection, peer_takes_copies: bool) -> Self {
        Self {
            pace: Pace::of(&conn),
            conn,
            recent_voice: Mutex::default(),
            copy_back: AtomicUsize::new(0),
            silent: AtomicBool::new(false),
            heard_at: Mutex::new(Instant::now()),
            steady_since: Mutex::new(Some(Instant::now())),
            copies: AtomicU32::new(1),
            extra: AtomicU32::new(0),
            extra_due: AtomicU32::new(0),
            peer_takes_copies,
            video: Mutex::default(),
            next_packet: AtomicU64::new(0),
            abandoned: AtomicU32::new(0),
        }
    }

    async fn send_video(&self, wire: &[u8]) -> Result<u64, String> {
        let packet = self.next_packet.fetch_add(1, Ordering::Relaxed);
        self.send_copy(packet, wire).await?;
        Ok(packet)
    }

    async fn send_copy(&self, packet: u64, wire: &[u8]) -> Result<(), String> {
        let at = Instant::now();
        let stream = send_video(&self.conn, wire).await?;
        let mut video = self.video.lock().unwrap_or_else(|e| e.into_inner());
        while video.len() >= MAX_VIDEO_UNDER_WAY || video.front().is_some_and(|v| !v.is_under_way()) {
            video.pop_front();
        }
        video.push_back(SentVideo { packet, at, bytes: wire.len(), stream });
        Ok(())
    }

    /// How often the next packet is sent. The extra copies are counted in bytes: packets differ much.
    fn copies_now(&self, bytes: usize) -> u32 {
        let copies = self.copies.load(Ordering::Relaxed);
        let extra = self.extra.load(Ordering::Relaxed);
        if extra == 0 {
            self.extra_due.store(0, Ordering::Relaxed);
            return copies;
        }
        let bytes = bytes as u32;
        let due = self.extra_due.load(Ordering::Relaxed) + bytes * extra / 1_000;
        let more = due / bytes.max(1);
        self.extra_due.store(due - more * bytes, Ordering::Relaxed);
        copies + more
    }

    /// One copy is enough: the others are not sent again when they get lost.
    fn forget_arrived(video: &mut VecDeque<SentVideo>) {
        let arrived: HashSet<u64> = video.iter().filter(|v| !v.is_under_way()).map(|v| v.packet).collect();
        if arrived.is_empty() {
            return;
        }
        video.retain_mut(|v| {
            let done = arrived.contains(&v.packet);
            if done {
                // An error: this copy has arrived.
                let _ = v.stream.reset(VarInt::from_u32(0));
            }
            !done
        });
    }

    /// Bytes of video that have been on the way for at least `long`.
    fn late_video(&self, long: Duration) -> usize {
        let mut video = self.video.lock().unwrap_or_else(|e| e.into_inner());
        Self::forget_arrived(&mut video);
        let mut seen = HashSet::new();
        video
            .iter()
            .take_while(|v| v.at.elapsed() >= long)
            .filter(|v| seen.insert(v.packet))
            .map(|v| v.bytes)
            .sum()
    }

    /// Stop sending the video that has not arrived. Returns how many bytes that were.
    fn abandon_video(&self) -> usize {
        self.abandoned.fetch_add(1, Ordering::Relaxed);
        let mut video = self.video.lock().unwrap_or_else(|e| e.into_inner());
        video
            .drain(..)
            .filter_map(|mut v| v.stream.reset(VarInt::from_u32(0)).is_ok().then_some(v.bytes))
            .sum()
    }
}

/// Finds packets that came before, by the tag that seals them.
#[derive(Default)]
struct SeenPackets {
    order: VecDeque<[u8; 16]>,
    known: HashSet<[u8; 16]>,
}

impl SeenPackets {
    fn is_new(&mut self, wire: &[u8]) -> bool {
        let Some(tag) = wire.last_chunk::<16>().copied() else { return true };
        if !self.known.insert(tag) {
            return false;
        }
        self.order.push_back(tag);
        if self.order.len() > COPY_MEMORY {
            if let Some(old) = self.order.pop_front() {
                self.known.remove(&old);
            }
        }
        true
    }
}

type Slots = HashMap<(String, Way), Slot>;

fn slots() -> &'static Mutex<Slots> {
    static SLOTS: OnceLock<Mutex<Slots>> = OnceLock::new();
    SLOTS.get_or_init(Default::default)
}

/// An `ice` signal arrived for this call. Signals for calls we are not in are ignored.
pub fn on_signal(peer: &str, call_id: &str, payload: &serde_json::Value) {
    for way in [Way::Direct, Way::Relay] {
        let offer = payload
            .get(way.offer_field())
            .and_then(|v| serde_json::from_value::<Offer>(v.clone()).ok());
        if let Some(offer) = offer {
            on_offer(peer, call_id, way, offer);
        }
    }
}

fn on_offer(peer: &str, call_id: &str, way: Way, offer: Offer) {
    if let Ok(g) = slots().lock() {
        if let Some(slot) = g.get(&(call_id.to_string(), way)) {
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

/// The link, unless nothing arrives on it at the moment. It may come back, and then it is used
/// again.
fn link_for(call_id: &str, way: Way) -> Option<Arc<Link>> {
    let link = slots().lock().ok()?.get(&(call_id.to_string(), way))?.link.clone()?;
    (!link.silent.load(Ordering::Relaxed)).then_some(link)
}

fn set_link(call_id: &str, way: Way, link: Option<Arc<Link>>) {
    if let Ok(mut g) = slots().lock() {
        if let Some(slot) = g.get_mut(&(call_id.to_string(), way)) {
            slot.link = link;
        }
    }
}

/// The call's media goes straight to the other device right now, not through the server.
pub fn is_direct(call_id: &str) -> bool {
    link_for(call_id, Way::Direct).is_some()
}

/// The call in progress has a path straight to the other device, even if nothing arrives on it for
/// the moment.
pub fn call_in_progress_is_direct() -> bool {
    let Some(call) = crate::p2p::call_active::snapshot() else { return false };
    slots().lock().is_ok_and(|g| g.get(&(call.call_id, Way::Direct)).is_some_and(|slot| slot.link.is_some()))
}

/// The call's media goes over UDP right now, directly or through the server.
pub fn has_link(call_id: &str) -> bool {
    is_direct(call_id) || link_for(call_id, Way::Relay).is_some()
}

/// What the way over UDP has sent and lost. `None`: the media takes the connect session.
pub fn path(call_id: &str) -> Option<Path> {
    let link = link_in_use(call_id)?;
    let path = link.conn.stats().path;
    Some(Path {
        id: link.conn.stable_id(),
        sent: path.sent_packets,
        lost: path.lost_packets,
        rtt: path.rtt,
        takes_copies: link.peer_takes_copies,
    })
}

/// How the pictures are sent from now on: bits per second before copies, how often each one, and
/// packets per thousand that go out once more. `losing`, `full_at`: see [`Pace::set`].
pub fn set_sending(
    call_id: &str,
    bps: u32,
    copies: u32,
    extra: u32,
    losing: bool,
    full_at: Option<u32>,
) {
    let Some(link) = link_in_use(call_id) else { return };
    link.copies.store(copies, Ordering::Relaxed);
    link.extra.store(extra, Ordering::Relaxed);
    if let Some(pace) = &link.pace {
        pace.set(bps / 1_000 * (copies * 1_000 + extra), losing, full_at);
    }
}

fn link_in_use(call_id: &str) -> Option<Arc<Link>> {
    link_for(call_id, Way::Direct).or_else(|| link_for(call_id, Way::Relay))
}

/// Which connection carries the media right now. `None`: the connect session.
pub fn link_id(call_id: &str) -> Option<usize> {
    link_in_use(call_id).map(|link| link.conn.stable_id())
}

/// The media goes directly to a device in our own network, such as the same Wi-Fi.
pub fn is_same_network(call_id: &str) -> bool {
    link_for(call_id, Way::Direct).is_some_and(|link| {
        let own: Vec<IpAddr> = local_addrs(0).iter().map(SocketAddr::ip).collect();
        shares_network(link.conn.remote_address().ip(), &own)
    })
}

fn shares_network(peer: IpAddr, own: &[IpAddr]) -> bool {
    match peer.to_canonical() {
        // Such an address can be reached only from inside.
        IpAddr::V4(v4) => v4.is_private(),
        IpAddr::V6(v6) => own.iter().any(|ip| match ip {
            IpAddr::V6(mine) => mine.octets()[..8] == v6.octets()[..8],
            IpAddr::V4(_) => false,
        }),
    }
}

/// What the way over UDP takes there and back at the moment, with its queue.
pub fn rtt(call_id: &str) -> Duration {
    link_in_use(call_id).map_or(Duration::ZERO, |link| link.conn.rtt())
}

/// How long packets have been arriving over UDP without an outage. Zero during one.
pub fn steady_for(call_id: &str) -> Duration {
    link_in_use(call_id)
        .and_then(|link| *link.steady_since.lock().unwrap_or_else(|e| e.into_inner()))
        .map_or(Duration::ZERO, |since| since.elapsed())
}

/// How long nothing has been confirmed over UDP. Usually that happens many times a second, also on a
/// slow or full way.
pub fn quiet_for(call_id: &str) -> Duration {
    link_in_use(call_id)
        .map_or(Duration::ZERO, |link| link.heard_at.lock().unwrap_or_else(|e| e.into_inner()).elapsed())
}

/// Bytes of video that have been on their way over UDP for at least `long` without arriving.
pub fn late_video(call_id: &str, long: Duration) -> usize {
    link_in_use(call_id).map_or(0, |link| link.late_video(long))
}

/// Give up all video that is on its way over UDP: it is too old to be shown, and newer pictures
/// would wait behind it. Returns how many bytes had not arrived.
pub fn abandon_video(call_id: &str) -> usize {
    [Way::Direct, Way::Relay]
        .into_iter()
        .filter_map(|way| slots().lock().ok()?.get(&(call_id.to_string(), way))?.link.clone())
        .map(|link| link.abandon_video())
        .sum()
}

/// Send one sealed media packet over UDP. Gives it back when there is no such way.
pub async fn send(call_id: &str, video: bool, wire: Vec<u8>) -> Result<(), Vec<u8>> {
    let Some(link) = link_in_use(call_id) else {
        return Err(wire);
    };
    let sent = if video {
        let abandoned = link.abandoned.load(Ordering::Relaxed);
        let sent = link.send_video(&wire).await;
        let copies = link.copies_now(wire.len());
        if let Some(packet) = sent.as_ref().ok().filter(|_| copies > 1).copied() {
            let link = Arc::clone(&link);
            tokio::spawn(async move {
                for _ in 1..copies {
                    tokio::time::sleep(NEXT_COPY_AFTER).await;
                    if link.abandoned.load(Ordering::Relaxed) != abandoned
                        || link.send_copy(packet, &wire).await.is_err()
                    {
                        break;
                    }
                }
            });
            return Ok(());
        }
        sent.map(|_| ())
    } else {
        let datagram = {
            let mut recent = link.recent_voice.lock().unwrap_or_else(|e| e.into_inner());
            recent.push_front(wire.clone());
            recent.truncate(MAX_COPY_BACK + 1);
            let back = link.copy_back.load(Ordering::Relaxed);
            let copies = voice_copies(back).iter().filter_map(|n| recent.get(*n));
            let room = link.conn.max_datagram_size().unwrap_or(0);
            pack_voice(&wire, copies, room)
        };
        link.conn
            .send_datagram(datagram.into())
            .map_err(|e| e.to_string())
    };
    sent.map_err(|_| wire)
}

/// Send an acknowledgement: the other side waits for it before its next picture. It goes ahead of our own
/// pictures and is not given up with them, or a slow way out would also stop the picture coming in.
/// Gives it back when there is no such way.
pub fn send_ack(call_id: &str, wire: Vec<u8>) -> Result<(), Vec<u8>> {
    let Some(link) = link_in_use(call_id) else {
        return Err(wire);
    };
    // An error: the connection has ended, and the next one starts anew.
    tokio::spawn(async move { send_on_stream(&link.conn, &wire, |_| ACK_PRIORITY).await });
    Ok(())
}

async fn send_video(conn: &Connection, wire: &[u8]) -> Result<quinn::SendStream, String> {
    // The decoder needs frames in order: let older streams finish first.
    send_on_stream(conn, wire, |index| (index as i32).wrapping_neg()).await
}

async fn send_on_stream(
    conn: &Connection,
    wire: &[u8],
    priority: impl Fn(u64) -> i32,
) -> Result<quinn::SendStream, String> {
    let mut s = conn.open_uni().await.map_err(|e| e.to_string())?;
    let _ = s.set_priority(priority(s.id().index()));
    s.write_all(&[STREAM_VIDEO])
        .await
        .map_err(|e| e.to_string())?;
    s.write_all(wire).await.map_err(|e| e.to_string())?;
    s.finish().map_err(|e| e.to_string())?;
    Ok(s)
}

/// Which earlier packets go along with a voice packet. Two that leave together also get lost
/// together, so where much gets lost the copies are spread out.
fn voice_copies(back: usize) -> &'static [usize] {
    match back {
        0 | 1 => &[1],
        2 => &[1, 2],
        3 => &[1, 3],
        4 => &[2, 4],
        5 => &[2, 5],
        _ => &[1, 3, 6],
    }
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
    /// Lost since the last tick without a loss, and for how many ticks.
    open: u64,
    open_ticks: u32,
    /// Sent, lost, and ticks with a loss lately, all fading.
    recent: (f64, f64, f64),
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
            self.open_ticks += 1;
        } else if self.open > 0 && self.open_ticks > LONGEST_GROUP {
            // Single packets again and again. The loss ratio covers that.
            (self.open, self.open_ticks) = (0, 0);
        } else if self.open > 0 {
            let voice_per_tick = TICK.as_millis() as f64 / f64::from(crate::call_media::FRAME_MS);
            let per_voice = (self.pace / voice_per_tick).max(1.0);
            let len = (self.open as f64 / per_voice).round() as usize;
            self.groups.push_back((now, len));
            (self.open, self.open_ticks) = (0, 0);
        }
        while self.groups.front().is_some_and(|(at, _)| now.duration_since(*at) > LOSS_MEMORY) {
            self.groups.pop_front();
        }
        // The second longest: one bad moment is not a pattern.
        let mut lens: Vec<usize> = self.groups.iter().map(|(_, len)| *len).collect();
        lens.sort_unstable_by(|a, b| b.cmp(a));
        let for_groups = match lens.get(1) {
            Some(&len) if len > 1 => (len + 1).min(MAX_COPY_BACK),
            _ => 0,
        };
        for_groups.max(self.back_for_ratio(new_sent, new_lost))
    }

    /// Where many single packets get lost, the one after a lost packet often is, too.
    fn back_for_ratio(&mut self, sent: u64, lost: u64) -> usize {
        self.recent.0 = self.recent.0 * LOSS_FADES + sent as f64;
        self.recent.1 = self.recent.1 * LOSS_FADES + lost as f64;
        self.recent.2 = self.recent.2 * LOSS_FADES + f64::from(u8::from(lost > 0));
        let is_pattern = self.recent.0 >= 100.0 && self.recent.2 >= LOSSES_FOR_RATIO;
        let ratio = if is_pattern { self.recent.1 / self.recent.0 } else { 0.0 };
        BACK_FROM_LOSS.iter().find(|(from, _)| ratio >= *from).map_or(0, |(_, back)| *back)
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

/// Keep a path over UDP up for as long as the call lasts, a direct one whenever possible.
pub async fn run(hooks: CallHooks) {
    tokio::join!(run_way(&hooks, Way::Direct), run_way(&hooks, Way::Relay));
}

/// Wait until the relay is of use: not while a direct path carries the call or may still come up,
/// unless the peer asks for the relay.
async fn relay_wanted(hooks: &CallHooks, offers: &watch::Receiver<Option<Offer>>, attempt: u32) {
    let direct_until = Instant::now() + DIRECT_FIRST;
    while !(hooks.ended)() {
        let wanted = peer_attempt(offers) > attempt
            || !(hooks.allowed)()
            || (Instant::now() > direct_until && !is_direct(&hooks.call_id));
        if wanted && crate::call_relay::ticket_for(&hooks.peer).is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The place on the relay ends with its bridge, so joining again helps only on the new one.
fn has_new_bridge(peer: &str, used: &Option<String>) -> bool {
    let now = crate::call_relay::bridge_for(peer);
    now.is_some() && now != *used
}

async fn run_way(hooks: &CallHooks, way: Way) {
    let (offer_tx, mut offers) = watch::channel(None);
    if let Ok(mut g) = slots().lock() {
        g.insert(
            (hooks.call_id.clone(), way),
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
        if way == Way::Relay {
            relay_wanted(hooks, &offers, attempt).await;
        } else if !(hooks.allowed)() {
            native_log::info(
                "call_direct",
                format!("call_id={} stays off the direct path", hooks.call_id),
            );
            break;
        }
        attempt = peer_attempt(&offers).max(attempt + 1);
        let started = Instant::now();
        let bridge = crate::call_relay::bridge_for(&hooks.peer);
        // Dropping the attempt closes its socket and connection.
        let outcome = tokio::select! {
            o = run_attempt(hooks, way, attempt, &mut offers) => o,
            () = until_not_allowed(hooks), if way == Way::Direct => {
                set_link(&hooks.call_id, way, None);
                continue;
            }
        };
        set_link(&hooks.call_id, way, None);
        match outcome {
            Ok(End::Call) => break,
            Ok(End::PeerCall) => {
                (hooks.peer_ended)();
                break;
            }
            Err(e) => {
                native_log::info(
                    "call_direct",
                    format!("call_id={} {way:?} attempt {attempt}: {e}", hooks.call_id),
                );
                if e == OWN_NETWORK_CHANGED {
                    retry = RETRY_FIRST;
                    continue;
                }
            }
        }
        if started.elapsed() > RETRY_MAX {
            retry = RETRY_FIRST;
        }
        // Wait, unless the other side already started the next attempt, or our network or bridge
        // changed: a new one may allow what the last one did not.
        let until = Instant::now() + retry;
        retry = (retry * 2).min(RETRY_MAX);
        let addrs = local_addrs(1);
        let mut checked = Instant::now();
        while Instant::now() < until && peer_attempt(&offers) <= attempt && !(hooks.ended)() {
            if way == Way::Relay && has_new_bridge(&hooks.peer, &bridge) {
                retry = RETRY_FIRST;
                break;
            }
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
        g.remove(&(hooks.call_id.clone(), way));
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
    way: Way,
    attempt: u32,
    offers: &mut watch::Receiver<Option<Offer>>,
) -> Result<End, String> {
    let own = Prepared::new(attempt, way).await?;
    let port = own.port;
    let payload = serde_json::json!({ way.offer_field(): own.offer });
    let peer = loop {
        let peer_ready = peer_attempt(offers) >= attempt;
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
            Some(o) if o.attempt == attempt => {
                // Ours may have come before the peer was ready to take it.
                if !peer_ready {
                    (hooks.signal)(payload);
                }
                break o;
            }
            Some(o) if o.attempt > attempt => return Err("peer is on a newer attempt".into()),
            _ => {}
        }
    };
    let ticket = match way {
        Way::Direct => None,
        Way::Relay => Some(crate::call_relay::ticket_for(&hooks.peer).ok_or("the bridge has ended")?),
    };
    let key_base = (hooks.key)(way.key_number(attempt))?;
    let Opened { endpoint, conn, addr, relay } =
        own.connect(&peer, &key_base, hooks.connects, Purpose::Call, ticket, &hooks.call_id).await?;
    native_log::info(
        "call_direct",
        format!(
            "connected {way:?} call_id={} attempt={attempt} connects={} ipv6={} rtt_ms={}",
            hooks.call_id,
            hooks.connects,
            is_ipv6(addr),
            conn.rtt().as_millis()
        ),
    );
    let link = Arc::new(Link::new(conn.clone(), peer.takes_copies));
    set_link(&hooks.call_id, way, Some(Arc::clone(&link)));
    let end = receive(hooks, relay.as_deref(), &link, attempt, offers, port).await;
    if matches!(end, Ok(End::Call)) {
        conn.close(VarInt::from_u32(CLOSE_CALL_ENDED), b"");
    } else {
        conn.close(VarInt::from_u32(0), b"");
    }
    // Nobody answers on a path that ended with its network.
    if !matches!(&end, Err(e) if e == OWN_NETWORK_CHANGED) {
        let _ = tokio::time::timeout(Duration::from_secs(1), endpoint.wait_idle()).await;
    }
    end
}

/// This device's side of one attempt: its socket, certificate and addresses.
pub(crate) struct Prepared {
    pub(crate) offer: Offer,
    way: Way,
    socket: UdpSocket,
    port: u16,
    cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
    nat64: Option<Nat64>,
}

/// An open way to the peer.
pub(crate) struct Opened {
    pub(crate) endpoint: Endpoint,
    pub(crate) conn: Connection,
    pub(crate) addr: SocketAddr,
    relay: Option<Arc<RelaySocket>>,
}

impl Prepared {
    pub(crate) async fn new(attempt: u32, way: Way) -> Result<Self, String> {
        let (cert, key) = make_cert()?;
        let socket = UdpSocket::from_std(bind_socket()?).map_err(|e| e.to_string())?;
        let port = socket.local_addr().map_err(|e| e.to_string())?.port();
        let relay = way == Way::Relay;
        let own = if relay { Vec::new() } else { local_addrs(port) };
        // Without IPv4 of our own, reach IPv4 through the network's translator.
        let nat64 = if relay || own.iter().any(SocketAddr::is_ipv4) { None } else { Nat64::find().await };
        let servers = if relay { None } else { crate::call_addr::servers().await };
        let mapped = match servers {
            Some(s) => crate::call_addr::find(&socket, s.map(|a| via(nat64, a))).await,
            None => None,
        };
        let offer = Offer {
            attempt,
            addrs: own,
            cert_sha256: fingerprint(&cert),
            mapped,
            takes_copies: true,
        };
        Ok(Self { offer, way, socket, port, cert, key, nat64 })
    }

    /// Open the way to the peer whose offer came for the same attempt. Exactly one side `connects`.
    /// `ticket`: only for [`Way::Relay`].
    pub(crate) async fn connect(
        self,
        peer: &Offer,
        key_base: &[u8; 32],
        connects: bool,
        purpose: Purpose,
        ticket: Option<Ticket>,
        id: &str,
    ) -> Result<Opened, String> {
        let way = self.way;
        let joiner = match ticket {
            None if way == Way::Relay => return Err("no ticket for the bridge".into()),
            Some(ticket) => {
                let joiner = Joiner::new(ticket, &self.socket);
                joiner.join(&self.socket).await?;
                Some(joiner)
            }
            None => None,
        };
        // Whatever addresses a peer names, a relayed call only talks to our own server.
        let candidates: Vec<SocketAddr> = match &joiner {
            Some(j) => vec![j.server()],
            None => candidates(peer).into_iter().map(|a| via(self.nat64, a)).collect(),
        };
        native_log::info(
            "call_direct",
            format!(
                "{purpose:?} id={id} {way:?} attempt {}: {} address(es) to try, nat64={}, public ipv4 here={} there={}",
                self.offer.attempt,
                candidates.len(),
                self.nat64.is_some(),
                describe(self.offer.mapped),
                describe(peer.mapped)
            ),
        );
        let mut probes =
            Probes::new(&probe_key(key_base, &self.offer.cert_sha256, &peer.cert_sha256), connects);
        let (socket, addr) = punch(self.socket, &mut probes, &candidates, connects, way)
            .await?
            .ok_or_else(|| format!("no way to {} address(es)", candidates.len()))?;
        let socket = TokioRuntime.wrap_udp_socket(socket).map_err(|e| e.to_string())?;
        let relay = joiner.map(|j| Arc::new(RelaySocket::new(Arc::clone(&socket), j)));
        let socket = relay.clone().map_or(socket, |s| s as Arc<dyn AsyncUdpSocket>);
        let (endpoint, conn) = if connects {
            connect(socket, addr, self.cert, self.key, &peer.cert_sha256, purpose).await?
        } else {
            accept(socket, self.cert, self.key, &peer.cert_sha256, purpose, way).await?
        };
        Ok(Opened { endpoint, conn, addr, relay })
    }
}

async fn receive(
    hooks: &CallHooks,
    relay: Option<&RelaySocket>,
    link: &Link,
    attempt: u32,
    offers: &watch::Receiver<Option<Offer>>,
    port: u16,
) -> Result<End, String> {
    let conn = &link.conn;
    let way = if relay.is_some() { Way::Relay } else { Way::Direct };
    let mut joined_at = Instant::now();
    let mut joined_on = crate::connect::outbound::network_changes();
    let bridge = relay.map(|r| r.bridge_id().to_string());
    let mut network = WorkingNetwork::new(local_addrs(port));
    // Confirmations of what we send, not just any packet: back in the Wi-Fi of a peer, theirs still
    // come over the mobile network for a while, and ours get lost at the router.
    let confirmed = || link.pace.as_ref().map_or(0, |p| p.confirmed());
    let mut heard = confirmed();
    let mut heard_at = Instant::now();
    let mut tick = tokio::time::interval(TICK);
    let mut stats_at = Instant::now();
    let mut losses = LossGroups::default();
    let seen = Arc::new(Mutex::new(SeenPackets::default()));
    loop {
        let lost = tokio::select! {
            s = conn.accept_uni() => match s {
                Ok(mut s) => {
                    let (deliver, seen) = (Arc::clone(&hooks.deliver), Arc::clone(&seen));
                    // Its own task: a stream waiting for a resend must not hold up the others.
                    tokio::spawn(async move {
                        if let Ok(data) = s.read_to_end(MAX_STREAM).await {
                            if let Some((&STREAM_VIDEO, wire)) = data.split_first() {
                                if seen.lock().unwrap_or_else(|e| e.into_inner()).is_new(wire) {
                                    deliver(true, wire.to_vec());
                                }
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
                let now_heard = confirmed();
                let pause = heard_at.elapsed() > PAUSE;
                if pause || now_heard != heard {
                    let mut since = link.steady_since.lock().unwrap_or_else(|e| e.into_inner());
                    *since = if pause { None } else { since.or(Some(Instant::now())) };
                }
                if now_heard != heard {
                    heard = now_heard;
                    heard_at = Instant::now();
                    *link.heard_at.lock().unwrap_or_else(|e| e.into_inner()) = heard_at;
                    if network.seen_at.elapsed() >= NETWORK_CHECK {
                        network.heard(local_addrs(port));
                    }
                }
                let silent = heard_at.elapsed() > SILENT_AFTER;
                if link.silent.swap(silent, Ordering::Relaxed) != silent {
                    native_log::info(
                        "call_direct",
                        format!("path {way:?} call_id={} silent={silent}", hooks.call_id),
                    );
                }
                if let Some(relay) = relay {
                    // The old one has ended with its place here, or is about to.
                    if has_new_bridge(&hooks.peer, &bridge) {
                        return Err("the bridge was replaced".into());
                    }
                    if heard_at.elapsed() > RELAY_LOST {
                        return Err("the bridge passes nothing on over UDP".into());
                    }
                    let network = crate::connect::outbound::network_changes();
                    let every = if silent { REJOIN_SILENT } else { REJOIN };
                    if joined_at.elapsed() > every || network != joined_on {
                        joined_on = network;
                        joined_at = Instant::now();
                        relay.rejoin();
                    }
                }
                // The peer follows the connecting side to a new address by itself (QUIC
                // migration). The other side has to tell its new one.
                let limit = if hooks.connects { MOVE_LIMIT } else { SILENT_AFTER };
                if way == Way::Direct
                    && heard_at.elapsed() > limit
                    && network.changed_to(&local_addrs(port))
                {
                    return Err(OWN_NETWORK_CHANGED.into());
                }
                if stats_at.elapsed() >= STATS_PERIOD {
                    stats_at = Instant::now();
                    let p = stats.path;
                    native_log::info(
                        "call_direct",
                        format!(
                            "path {way:?} call_id={} rtt_ms={} sent={} lost={} received={} cwnd={} copy_back={back}",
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
    way: Way,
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
                if way == Way::Relay && !candidates.contains(&from) {
                    continue;
                }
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
    t.max_concurrent_uni_streams(VarInt::from_u32(4_096));
    // Files use one stream with both directions; calls none.
    t.max_concurrent_bidi_streams(VarInt::from_u32(u32::from(purpose == Purpose::Files)));
    match purpose {
        Purpose::Call => t.congestion_controller_factory(Arc::new(PaceConfig::default())),
        // Mobile links lose packets without being full; BBR does not slow down for that alone.
        Purpose::Files => {
            t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()))
        }
    };
    t
}

async fn connect(
    socket: Arc<dyn AsyncUdpSocket>,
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
    let endpoint = Endpoint::new_with_abstract_socket(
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
    socket: Arc<dyn AsyncUdpSocket>,
    cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
    peer_sha256: &str,
    purpose: Purpose,
    way: Way,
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
    // The server's address stays the same: packets from elsewhere are not the peer's.
    config.migration(way == Way::Direct);
    let endpoint = Endpoint::new_with_abstract_socket(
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
    fn copies_are_left_out() {
        let mut seen = SeenPackets::default();
        let packet = |n: usize| [vec![1; 40], n.to_be_bytes().repeat(2)].concat();
        assert!(seen.is_new(&packet(0)));
        assert!(!seen.is_new(&packet(0)));
        for n in 1..3 * COPY_MEMORY {
            assert!(seen.is_new(&packet(n)));
        }
        assert_eq!(seen.known.len(), COPY_MEMORY);
    }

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
    fn single_losses_without_an_end_also_need_an_older_copy() {
        let back = |every: u64| {
            let mut losses = LossGroups::default();
            let (now, mut back) = (Instant::now(), 0);
            for tick in 1..200u32 {
                // 20 packets a tick, one in `every` lost.
                let sent = u64::from(tick) * 20;
                back = losses.tick(now + TICK * tick, sent, sent / every);
            }
            back
        };
        assert_eq!(back(5), MAX_COPY_BACK);
        assert_eq!(back(20), 4);
        assert_eq!(back(100), 0);
    }

    #[test]
    fn voice_copies_reach_as_far_back_as_asked() {
        assert_eq!(voice_copies(0), [1]);
        for back in 2..=MAX_COPY_BACK {
            assert_eq!(voice_copies(back).last(), Some(&back));
        }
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
        let hooks = quiet_hooks("hidden-1", allowed, Arc::clone(&signals));
        let run = run_way(&hooks, Way::Direct);
        tokio::time::timeout(Duration::from_secs(5), run).await.expect("does not wait for the call to end");
        assert!(signals.lock().unwrap().is_empty());
        assert!(slots().lock().unwrap().get(&("hidden-1".into(), Way::Direct)).is_none(), "the peer's offers are ignored");
    }

    #[tokio::test]
    async fn hiding_the_address_during_a_call_ends_the_attempt() {
        let (allowed, signals) = (Arc::new(AtomicBool::new(true)), Arc::default());
        let task = tokio::spawn({
            let hooks = quiet_hooks("hidden-2", Arc::clone(&allowed), Arc::clone(&signals));
            async move { run_way(&hooks, Way::Direct).await }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!task.is_finished());
        allowed.store(false, Ordering::Relaxed);
        tokio::time::timeout(Duration::from_secs(5), task).await.expect("stops").unwrap();
        allowed.store(true, Ordering::Relaxed);
        assert!(slots().lock().unwrap().get(&("hidden-2".into(), Way::Direct)).is_none());
    }

    #[test]
    fn a_device_in_the_same_network_is_recognized() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let own = [ip("192.168.1.5"), ip("2001:db8:1:2::5")];
        for (peer, same) in [
            ("192.168.1.9", true),
            ("::ffff:192.168.1.9", true),
            ("2001:db8:1:2:aaaa::9", true),
            ("2001:db8:1:3::9", false),
            ("203.0.113.9", false),
            ("::ffff:203.0.113.9", false),
        ] {
            assert_eq!(shares_network(ip(peer), &own), same, "{peer}");
        }
    }

    fn loopback(port: u16) -> Vec<SocketAddr> {
        vec![SocketAddr::new(Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(), port)]
    }

    fn wrap(s: StdUdpSocket) -> Arc<dyn AsyncUdpSocket> {
        TokioRuntime.wrap_udp_socket(s).unwrap()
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
            let (s, addr) = punch(a, &mut probes, &loopback(pb), true, Way::Direct).await?.ok_or("client punch")?;
            connect(wrap(s), addr, ca, ka, &pin_b, Purpose::Call).await
        };
        let server = async {
            let mut probes = Probes::new(&key, false);
            let (s, _) = punch(b, &mut probes, &loopback(pa), false, Way::Direct).await?.ok_or("server punch")?;
            accept(wrap(s), cb, kb, &pin_a, Purpose::Call, Way::Direct).await
        };
        tokio::join!(client, server)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn extra_copies_are_a_part_of_the_bytes() {
        let (a, _b) = pair(None, None).await;
        let link = Link::new(a.unwrap().1, true);
        let copies = |link: &Link| (0..100).map(|_| link.copies_now(1_000)).sum::<u32>();
        assert_eq!(copies(&link), 100);
        link.extra.store(300, Ordering::Relaxed);
        assert_eq!(copies(&link), 130);
        link.copies.store(3, Ordering::Relaxed);
        link.extra.store(0, Ordering::Relaxed);
        assert_eq!(copies(&link), 300);
    }

    #[tokio::test]
    async fn an_acknowledgement_does_not_wait_for_pictures() {
        let (a, b) = pair(None, None).await;
        let ((_ea, a), (_eb, b)) = (a.unwrap(), b.unwrap());
        let link = Link::new(a, false);
        for _ in 0..8 {
            link.send_video(&vec![7; 500_000]).await.unwrap();
        }
        send_on_stream(&link.conn, b"ack", |_| ACK_PRIORITY).await.unwrap();
        // Also when the pictures are given up.
        link.abandon_video();
        let arrived = async {
            loop {
                let data = b.accept_uni().await.unwrap().read_to_end(1_000_000).await;
                if data.is_ok_and(|data| data == b"\x02ack") {
                    break;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(5), arrived).await.expect("the acknowledgement arrives");
    }

    #[tokio::test]
    async fn old_video_is_given_up_and_new_video_arrives() {
        let (a, b) = pair(None, None).await;
        let ((_ea, a), (_eb, b)) = (a.unwrap(), b.unwrap());
        let link = Link::new(a, false);
        link.send_video(b"first").await.unwrap();
        let read = || async {
            b.accept_uni().await.unwrap().read_to_end(2_000_000).await.map_err(|e| e.to_string())
        };
        assert_eq!(read().await.unwrap(), b"\x02first");
        within(5, "the first one is confirmed", || link.late_video(Duration::ZERO) == 0).await;
        assert_eq!(link.abandon_video(), 0);
        // Of several copies only the bytes of one count, and one that arrives is enough.
        let packet = link.send_video(b"copy").await.unwrap();
        link.send_copy(packet, b"copy").await.unwrap();
        assert!(link.late_video(Duration::ZERO) <= 5);
        assert_eq!(read().await.unwrap(), b"\x02copy");
        within(5, "one copy is confirmed", || link.late_video(Duration::ZERO) == 0).await;
        assert_eq!(link.abandon_video(), 0);
        let _ = read().await;
        // Far more than goes out at once.
        link.send_video(&vec![7; 1_000_000]).await.unwrap();
        assert_eq!(link.late_video(Duration::from_secs(5)), 0);
        assert_eq!(link.late_video(Duration::ZERO), 1_000_000);
        assert_eq!(link.abandon_video(), 1_000_000);
        link.send_video(b"next").await.unwrap();
        assert!(read().await.is_err());
        assert_eq!(read().await.unwrap(), b"\x02next");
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
        let (_, server) = tokio::join!(client, accept(wrap(b), cb, kb, &pin, Purpose::Call, Way::Direct));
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
            tokio::join!(punch(a, &mut ka, &[], true, Way::Direct), punch(b, &mut kb, &to_a, false, Way::Direct));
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

    /// A bridged call's two sides in this process, with the real server between them.
    struct Relayed {
        relay: Arc<ghalbol_coord::relay::Relay>,
        peers: [String; 2],
        calls: [String; 2],
        signals: Arc<Mutex<Vec<serde_json::Value>>>,
        got: Arc<Mutex<Vec<(usize, bool, Vec<u8>)>>>,
        ended: Arc<AtomicBool>,
        sides: Vec<tokio::task::JoinHandle<()>>,
        place: Option<ghalbol_coord::relay::RelayPlace>,
        _tickets: [crate::call_relay::Held; 2],
    }

    fn free_port() -> u16 {
        StdUdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    /// `near`: what the first side takes for the server. The second side starts `late`.
    fn relayed(name: &str, port: u16, near: u16, late: Duration) -> Relayed {
        let relay = Arc::default();
        ghalbol_coord::addr::spawn(&[port], &relay);
        let tokens = [format!("{name}-a"), format!("{name}-b")];
        let place = relay.open([&tokens[0], &tokens[1]], 0);
        let peers = [0, 1].map(|i| {
            let secret: [u8; 32] = Sha256::digest(format!("{name}{i}")).into();
            let secret = secp256k1::SecretKey::from_byte_array(secret).unwrap();
            hex::encode(secret.public_key(&secp256k1::Secp256k1::new()).serialize())
        });
        let calls = [0, 1].map(|i| format!("{name}-{i}"));
        let held = [0, 1].map(|i| {
            let server = ([127, 0, 0, 1], [near, port][i]).into();
            crate::call_relay::hold(&peers[i], server, &tokens[i], &tokens[i])
        });
        let signals: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
        let got: Arc<Mutex<Vec<(usize, bool, Vec<u8>)>>> = Arc::default();
        let ended = Arc::new(AtomicBool::new(false));
        let sides = [0, 1].map(|i| {
            let (sent, to, from) = (Arc::clone(&signals), calls[1 - i].clone(), peers[1 - i].clone());
            let (sink, over) = (Arc::clone(&got), Arc::clone(&ended));
            let hooks = CallHooks {
                call_id: calls[i].clone(),
                peer: peers[i].clone(),
                connects: i == 0,
                key: Box::new(|_| Ok([7u8; 32])),
                signal: Box::new(move |v| {
                    on_signal(&from, &to, &v);
                    sent.lock().unwrap().push(v);
                }),
                deliver: Arc::new(move |video, wire| sink.lock().unwrap().push((i, video, wire))),
                ended: Box::new(move || over.load(Ordering::Relaxed)),
                allowed: Box::new(|| false),
                peer_ended: Box::new(|| {}),
            };
            tokio::spawn(async move {
                tokio::time::sleep(late * i as u32).await;
                run(hooks).await;
            })
        });
        Relayed { relay, peers, calls, signals, got, ended, sides: sides.into(), place, _tickets: held }
    }

    async fn within(secs: u64, what: &str, mut done: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(secs);
        while !done() {
            assert!(Instant::now() < until, "{what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    impl Relayed {
        /// Sent again until one arrives, as the call's own voice would be.
        async fn voice_arrives(&self, from: usize, secs: u64) {
            self.got.lock().unwrap().clear();
            let until = Instant::now() + Duration::from_secs(secs);
            while !self.got.lock().unwrap().iter().any(|(to, ..)| *to != from) {
                assert!(Instant::now() < until, "nothing arrived from side {from}");
                let _ = send(&self.calls[from], false, b"voice".to_vec()).await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        async fn finish(self) {
            self.ended.store(true, Ordering::Relaxed);
            for side in self.sides {
                tokio::time::timeout(Duration::from_secs(5), side).await.expect("ends").unwrap();
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hidden_call_runs_through_the_server_and_names_no_address() {
        let port = free_port();
        // The first side's offer comes before the second is there.
        let mut call = relayed("relay-1", port, port, Duration::from_millis(500));
        within(8, "both linked", || call.calls.iter().all(|c| has_link(c))).await;
        assert!(!is_direct(&call.calls[0]), "the screen must not say that it is direct");
        call.voice_arrives(0, 3).await;
        call.voice_arrives(1, 3).await;
        send(&call.calls[0], true, vec![5; 40_000]).await.unwrap();
        within(3, "the picture", || {
            call.got.lock().unwrap().iter().any(|(to, video, w)| *to == 1 && *video && w.len() == 40_000)
        })
        .await;
        for signal in call.signals.lock().unwrap().iter() {
            let fields = signal.as_object().unwrap();
            assert_eq!(fields.keys().collect::<Vec<_>>(), ["relay_v1"]);
            let offer = fields["relay_v1"].as_object().unwrap();
            assert_eq!(offer["addrs"], serde_json::json!([]));
            assert!(!offer.contains_key("mapped"));
        }
        // The end of the bridge ends it.
        drop(call.place.take());
        within(5, "silent after the bridge", || call.calls.iter().all(|c| !has_link(c))).await;
        // A new bridge carries it on at once.
        let tokens = ["relay-1-c", "relay-1-d"];
        let _place = call.relay.open(tokens, 0);
        let server = ([127, 0, 0, 1], port).into();
        let _held = [0, 1].map(|i| crate::call_relay::hold(&call.peers[i], server, tokens[i], tokens[i]));
        within(3, "linked on the new bridge", || call.calls.iter().all(|c| has_link(c))).await;
        call.voice_arrives(0, 3).await;
        call.finish().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_address_during_a_relayed_call_is_followed() {
        let (port, near) = (free_port(), free_port());
        // A router in front of the first side, which later gives it another address.
        let inside = Arc::new(UdpSocket::bind(("127.0.0.1", near)).await.unwrap());
        let outside = || async { Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap()) };
        let (now, mut current) = watch::channel(outside().await);
        let router = tokio::spawn(async move {
            let mut client = None;
            let (mut a, mut b) = ([0u8; 2048], [0u8; 2048]);
            loop {
                let out = current.borrow_and_update().clone();
                tokio::select! {
                    r = inside.recv_from(&mut a) => if let Ok((n, from)) = r {
                        client = Some(from);
                        let _ = out.send_to(&a[..n], ("127.0.0.1", port)).await;
                    },
                    r = out.recv_from(&mut b) => if let (Ok((n, _)), Some(to)) = (r, client) {
                        let _ = inside.send_to(&b[..n], to).await;
                    },
                    _ = current.changed() => {}
                }
            }
        });
        let call = relayed("relay-2", port, near, Duration::ZERO);
        within(8, "both linked", || call.calls.iter().all(|c| has_link(c))).await;
        call.voice_arrives(1, 3).await;
        let offers = call.signals.lock().unwrap().len();
        now.send(outside().await).unwrap();
        call.voice_arrives(1, 5).await;
        call.voice_arrives(0, 3).await;
        assert_eq!(call.signals.lock().unwrap().len(), offers, "the same connection goes on");
        call.finish().await;
        router.abort();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_path_that_only_brings_packets_counts_as_silent() {
        let (port, near) = (free_port(), free_port());
        let inside = UdpSocket::bind(("127.0.0.1", near)).await.unwrap();
        let out = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (blocked, came) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let router = tokio::spawn({
            let (blocked, came) = (Arc::clone(&blocked), Arc::clone(&came));
            async move {
                let mut client = None;
                let (mut a, mut b) = ([0u8; 2048], [0u8; 2048]);
                loop {
                    tokio::select! {
                        r = inside.recv_from(&mut a) => if let Ok((n, from)) = r {
                            client = Some(from);
                            if !blocked.load(Ordering::Relaxed) {
                                let _ = out.send_to(&a[..n], ("127.0.0.1", port)).await;
                            }
                        },
                        r = out.recv_from(&mut b) => if let (Ok((n, _)), Some(to)) = (r, client) {
                            came.fetch_add(1, Ordering::Relaxed);
                            let _ = inside.send_to(&b[..n], to).await;
                        },
                    }
                }
            }
        });
        let call = relayed("relay-3", port, near, Duration::ZERO);
        within(8, "both linked", || call.calls.iter().all(|c| has_link(c))).await;
        call.voice_arrives(0, 3).await;
        blocked.store(true, Ordering::Relaxed);
        let before = came.load(Ordering::Relaxed);
        // The second side goes on talking, and the first one hears it.
        within(3, "the first side notices that nobody hears it", || {
            let (to, voice) = (call.calls[1].clone(), b"voice".to_vec());
            tokio::spawn(async move { send(&to, false, voice).await });
            !has_link(&call.calls[0])
        })
        .await;
        assert!(came.load(Ordering::Relaxed) > before + 20, "the other direction worked all the time");
        blocked.store(false, Ordering::Relaxed);
        within(5, "both hear each other again", || call.calls.iter().all(|c| has_link(c))).await;
        call.finish().await;
        router.abort();
    }

    /// The accepting side does not follow a relayed connection to another address, and probes from
    /// elsewhere are not answered.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_relayed_call_talks_to_the_server_only() {
        let key = [7u8; 32];
        let a = UdpSocket::from_std(bind_socket().unwrap()).unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let to_a = ("127.0.0.1", a.local_addr().unwrap().port());
        let mut keys = Probes::new(&key, true);
        let server = loopback(free_port());
        let punching = punch(a, &mut keys, &server, true, Way::Relay);
        let probing = async {
            let mut probes = Probes::new(&key, false);
            let mut buf = [0u8; 256];
            for _ in 0..5 {
                b.send_to(&probes.seal(PING, 0), to_a).await.unwrap();
                let got = tokio::time::timeout(Duration::from_millis(100), b.recv_from(&mut buf));
                assert!(got.await.is_err(), "answered a direct probe");
            }
        };
        tokio::select! {
            _ = punching => panic!("nobody was there"),
            () = probing => {}
        }
    }
}
