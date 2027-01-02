//! One peer TCP session: Noise XX + channel mux read/write loops.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use bytes::{BufMut, BytesMut};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use super::channel_mux::{
    CHANNEL_CALL_AUDIO, CHANNEL_CALL_VIDEO, CHANNEL_KEEPALIVE, CHANNEL_MSG, MUX_HEADER_LEN,
};
use super::frames::{WireDispatchCtx, dispatch_mux_payload, on_session_ready};
use super::lan_knock::{HandshakeKey, answer_knock, knock};
use super::noise_session::ConnectNoiseSession;
use super::session::{SessionState, chrono_now_ms};
use super::types::{GossipChatEvent, SessionPeer};
use super::worker::{mark_peer_connected, mark_peer_disconnected};
use crate::call_way::CallWay;
use crate::call_video::{Backlog, PathTime, Waiting};
use crate::reachability::{Pace, patience};
use crate::p2p::native_log;

/// Wall-clock guard for half-open TCP before transport mode (peer may stall mid-handshake).
const NOISE_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
/// The same on a bridge to somebody who has just not come in that time: through Tor's slowest entrance
/// it takes longer to get there.
const LATE_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(45);
/// So long it is remembered who came late.
const LATE_FOR: Duration = Duration::from_secs(5 * 60);
static CAME_LATE: std::sync::Mutex<BTreeMap<SessionPeer, Instant>> = std::sync::Mutex::new(BTreeMap::new());

fn handshake_time(peer: &SessionPeer, direct: bool) -> Duration {
    let mut late = CAME_LATE.lock().unwrap_or_else(|e| e.into_inner());
    late.retain(|_, at| at.elapsed() < LATE_FOR);
    let long = !direct && (late.contains_key(peer) || Pace::of_calls() == Pace::Slowest);
    if long { LATE_HANDSHAKE_TIMEOUT } else { NOISE_HANDSHAKE_TIMEOUT }
}

fn note_late(peer: &SessionPeer) {
    if !peer.is_empty() {
        CAME_LATE.lock().unwrap_or_else(|e| e.into_inner()).insert(peer.clone(), Instant::now());
    }
}
/// Two short messages on the local network.
const KNOCK_TIMEOUT: Duration = Duration::from_secs(5);
/// Cap parallel TCP dials so a coord addr list cannot pin unbounded `dial_inflight` entries.
const MAX_DIAL_INFLIGHT: usize = 128;
/// Cap live Noise/mux tasks (writers map mirrors this).
const MAX_PEER_SESSIONS: usize = 512;

fn end_outbound_dial(registry: &PeerSessionRegistry, expected: &SessionPeer, actual: &SessionPeer) {
    registry.end_dial(expected);
    if actual != expected {
        registry.end_dial(actual);
    }
}

pub(crate) type SessionWriters =
    Arc<RwLock<HashMap<SessionPeer, mpsc::UnboundedSender<SessionWireItem>>>>;

#[derive(Debug)]
pub(crate) enum SessionWireItem {
    Channel0(Vec<u8>),
    Mux { channel: u32, payload: Vec<u8> },
    /// A call's picture packet; `waiting` ends when it has been written.
    Video { payload: Vec<u8>, waiting: Waiting },
    /// Find out whether the peer still hears us, see [`ask_still_there`].
    StillThere { in_call: bool },
}

/// What waits for the socket. The stream keeps its order, so a packet that is behind a picture
/// comes as late as the picture: signals go first, then voice, then pictures and files.
#[derive(Default)]
struct Outbox {
    signals: VecDeque<(u32, Vec<u8>)>,
    voice: VecDeque<(Instant, Vec<u8>)>,
    bulk: VecDeque<(u32, Vec<u8>, Option<Waiting>)>,
    still_there: Option<Instant>,
    /// Since when a running call waits for the answer.
    call_waits: Option<Instant>,
}

/// Voice that has waited longer is left out: it would be heard late, or not at all.
const MAX_VOICE_WAIT: Duration = Duration::from_millis(400);

impl Outbox {
    fn push(&mut self, item: SessionWireItem) {
        match item {
            SessionWireItem::StillThere { in_call } => {
                self.still_there = Some(Instant::now());
                // Asked again and again, it still counts from the first time.
                if in_call && self.call_waits.is_none() {
                    self.call_waits = self.still_there;
                }
            }
            SessionWireItem::Channel0(frame) => self.signals.push_back((CHANNEL_MSG, frame)),
            SessionWireItem::Video { payload, waiting } => {
                self.bulk.push_back((CHANNEL_CALL_VIDEO, payload, Some(waiting)));
            }
            SessionWireItem::Mux { channel, payload } => match channel {
                CHANNEL_KEEPALIVE | CHANNEL_MSG => self.signals.push_back((channel, payload)),
                CHANNEL_CALL_AUDIO => self.voice.push_back((Instant::now(), payload)),
                _ => self.bulk.push_back((channel, payload, None)),
            },
        }
    }

    fn pop(&mut self) -> Option<(u32, Vec<u8>, Option<Waiting>)> {
        if let Some((channel, payload)) = self.signals.pop_front() {
            return Some((channel, payload, None));
        }
        while let Some((since, payload)) = self.voice.pop_front() {
            if since.elapsed() <= MAX_VOICE_WAIT {
                return Some((CHANNEL_CALL_AUDIO, payload, None));
            }
        }
        self.bulk.pop_front()
    }
}

/// Unsent bytes the system may hold for one connection. What it holds cannot be overtaken by
/// voice any more, and hides from us that the path is full.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
const MAX_UNSENT_BYTES: u32 = 4 * 1024;

/// A connection on which the peer's system confirms nothing for this long is closed. When a peer
/// changes networks its old connection stays open here, and a call sent into it would be lost.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
const UNCONFIRMED_LIMIT: Duration = Duration::from_secs(4);

/// While pictures go out, ask this often how long the way takes. Every version answers.
const PATH_CHECK: Duration = Duration::from_millis(500);
const PATH_CHECK_FOR: Duration = Duration::from_secs(2);

/// After a call invitation the same question is asked for this long. The peer's system may have
/// confirmed the invitation and left the network before its app read it, and then nothing is left
/// that the system could report as unconfirmed.
const STILL_THERE_FOR: Duration = Duration::from_secs(10);
/// Without an answer for this long, the connection is closed and the invitation takes a new one.
const NO_ANSWER_LIMIT: Duration = Duration::from_secs(3);
/// During a call every second of silence counts. The limit is then between this and
/// [`NO_ANSWER_LIMIT`], depending on how long the answers took before, see [`call_answer_limit`].
const CALL_NO_ANSWER_LIMIT: Duration = Duration::from_secs(1);
/// While we wait for an answer during a call, look this often.
const CALL_ANSWER_CHECK: Duration = Duration::from_millis(100);
/// A larger packet can take longer than [`CALL_NO_ANSWER_LIMIT`] on a slow path that works.
const SMALL_PACKET: usize = 4 * 1024;

/// How long an answer may take during a call. `slowest`: the slowest of the latest answers. A slow
/// connection that works must stay open, also when a packet is lost and has to be sent again.
fn call_answer_limit(slowest: Option<Duration>) -> Duration {
    slowest.map_or(NO_ANSWER_LIMIT, |s| {
        (s * 3 + Duration::from_millis(500)).clamp(CALL_NO_ANSWER_LIMIT, NO_ANSWER_LIMIT)
    })
}

/// Whether a running call gives this connection up. `waits`: since when it waits for an answer;
/// `stuck`: how long the question is unanswered, or a small packet could not be written.
fn call_gives_up(path: &PathTime, pace: Pace, waits: Option<Instant>, stuck: Duration, now: Instant) -> bool {
    let limit = pace.patience(call_answer_limit(path.slowest_recent()));
    waits.is_some_and(|since| stuck >= limit && path.silence(since, now) >= limit)
}

/// The same two limits. `socket2` does not know Apple's names for them.
#[cfg(target_vendor = "apple")]
fn apple_tune(stream: &TcpStream) {
    use std::os::fd::AsRawFd;
    /// `TCP_NOTSENT_LOWAT` in `netinet/tcp.h`, in bytes.
    const NOTSENT_LOWAT: libc::c_int = 0x201;
    /// `TCP_RXT_CONNDROPTIME`, in seconds.
    const CONFIRM_LIMIT: libc::c_int = 0x80;
    for (option, value) in
        [(NOTSENT_LOWAT, MAX_UNSENT_BYTES), (CONFIRM_LIMIT, UNCONFIRMED_LIMIT.as_secs() as u32)]
    {
        // SAFETY: the socket is open as long as `stream`, and the value is a C int of this size.
        unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::IPPROTO_TCP,
                option,
                (&raw const value).cast(),
                size_of::<u32>() as libc::socklen_t,
            );
        }
    }
}

/// For connections that carry calls: send small packets at once, and keep little in the system.
pub(crate) fn tune_for_calls(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let socket = socket2::SockRef::from(stream);
        let _ = socket.set_tcp_notsent_lowat(MAX_UNSENT_BYTES);
        let _ = socket.set_tcp_user_timeout(Some(UNCONFIRMED_LIMIT));
    }
    #[cfg(target_vendor = "apple")]
    apple_tune(stream);
}

/// Direct connections that come up within this time are taken for dialed at the same moment. An
/// older one may be dead without our knowing, and gives way to any new one.
const SAME_MOMENT: Duration = Duration::from_secs(10);

/// Both devices of a call may ask for a new bridge at the same moment. A bridge offered within this
/// time of the session's start may be the other one of the two.
pub(crate) const BRIDGES_CROSS: Duration = Duration::from_secs(4);

/// The signal that ends a stop comes sooner than a session can be this old.
const NEW_SINCE_STOP: Duration = Duration::from_secs(10);

struct ActiveSession {
    since: std::time::Instant,
    is_outbound: bool,
    /// Without the bridge: the peer sees our address.
    direct: bool,
    abort: Arc<AtomicBool>,
}

pub(crate) struct PeerSessionRegistry {
    pub writers: SessionWriters,
    sessions: RwLock<HashMap<SessionPeer, ActiveSession>>,
    dial_inflight: RwLock<HashSet<SessionPeer>>,
    pub local_identity_wire: String,
}

impl PeerSessionRegistry {
    pub fn new(local_identity_wire: String) -> Self {
        Self {
            writers: Arc::new(RwLock::new(HashMap::new())),
            sessions: RwLock::new(HashMap::new()),
            dial_inflight: RwLock::new(HashSet::new()),
            local_identity_wire,
        }
    }

    pub fn writer_open(&self, peer: &SessionPeer) -> bool {
        writer_open_for_peer(&self.writers, peer)
    }

    pub fn try_begin_dial(&self, peer: &SessionPeer) -> bool {
        if self.writer_open(peer) {
            return false;
        }
        let Ok(mut g) = self.dial_inflight.write() else {
            return false;
        };
        if g.contains(peer) {
            return false;
        }
        if g.len() >= MAX_DIAL_INFLIGHT {
            return false;
        }
        g.insert(peer.clone());
        true
    }

    pub fn end_dial(&self, peer: &SessionPeer) {
        if let Ok(mut g) = self.dial_inflight.write() {
            g.remove(peer);
        }
    }

    pub fn has_session(&self, peer: &SessionPeer) -> bool {
        self.sessions
            .read()
            .ok()
            .is_some_and(|g| g.contains_key(peer))
    }

    /// Whether a new session is not to take the place of the one that is there.
    ///
    /// Two devices that find each other on the local network often dial at the same moment. Both
    /// must then keep the same connection: the one dialed by the larger identity. Otherwise each
    /// may close the one that the other keeps. The same holds for two bridges.
    fn is_duplicate(&self, old: &ActiveSession, peer: &SessionPeer, is_outbound: bool, direct: bool) -> bool {
        let we_are_larger = self.local_identity_wire.as_str() > peer.as_str();
        if direct && old.direct {
            old.is_outbound != is_outbound
                && is_outbound != we_are_larger
                && old.since.elapsed() < SAME_MOMENT
        } else if is_outbound {
            !we_are_larger
        } else {
            let both_bridges = !direct && !old.direct;
            both_bridges && old.is_outbound && we_are_larger && old.since.elapsed() < patience(BRIDGES_CROSS)
        }
    }

    /// Give the peer's place to a new session. False: another one keeps it.
    pub fn register_session(
        &self,
        peer: SessionPeer,
        is_outbound: bool,
        direct: bool,
        abort: Arc<AtomicBool>,
    ) -> bool {
        let replaced = if let Ok(mut g) = self.sessions.write() {
            let old = g.get(&peer).filter(|old| !old.abort.load(Ordering::SeqCst));
            if old.is_some_and(|old| self.is_duplicate(old, &peer, is_outbound, direct)) {
                return false;
            }
            match g.insert(
                peer.clone(),
                ActiveSession { since: Instant::now(), is_outbound, direct, abort },
            ) {
                Some(old) => {
                    old.abort.store(true, Ordering::SeqCst);
                    true
                }
                None => false,
            }
        } else {
            return false;
        };
        if replaced {
            // Drop the dying task's sender so outbound cannot race the replacement handshake.
            if let Ok(mut w) = self.writers.write() {
                w.remove(&peer);
            }
        }
        true
    }

    /// How long ago the session with `peer` began.
    pub fn session_age(&self, peer: &SessionPeer) -> Option<std::time::Duration> {
        self.sessions.read().ok()?.get(peer).map(|s| s.since.elapsed())
    }

    pub fn remove_session(&self, peer: &SessionPeer) {
        if let Ok(mut g) = self.sessions.write() {
            if let Some(active) = g.remove(peer) {
                active.abort.store(true, Ordering::SeqCst);
            }
        }
        if let Ok(mut w) = self.writers.write() {
            w.remove(peer);
        }
        self.end_dial(peer);
    }

    /// Session task teardown: drop registry state only if this task still owns the peer slot.
    pub fn finish_session_task(&self, peer: &SessionPeer, abort: &Arc<AtomicBool>) -> bool {
        let still_owner = {
            let Ok(mut g) = self.sessions.write() else {
                return false;
            };
            match g.get(peer) {
                Some(active) if Arc::ptr_eq(&active.abort, abort) => {
                    g.remove(peer);
                    true
                }
                _ => false,
            }
        };
        if still_owner {
            if let Ok(mut w) = self.writers.write() {
                w.remove(peer);
            }
            self.end_dial(peer);
        }
        still_owner
    }

    /// Peers that are connected without the bridge.
    pub fn direct_peers(&self) -> Vec<SessionPeer> {
        self.sessions
            .read()
            .map(|g| {
                g.iter()
                    .filter(|(_, s)| s.direct)
                    .map(|(p, _)| p.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Everybody with an open session, whatever its path.
    pub fn session_peers(&self) -> Vec<SessionPeer> {
        self.sessions.read().map(|g| g.keys().cloned().collect()).unwrap_or_default()
    }

    /// After a long stop of the app: nothing arrives on the sessions that it had. Not on that of a
    /// running call, which finds it out by itself, and one from after the stop stays.
    pub fn close_from_before_a_stop(&self, in_call: Option<&SessionPeer>) -> Vec<SessionPeer> {
        let mut closed = self.session_peers();
        closed.retain(|peer| Some(peer) != in_call && self.session_age(peer).is_some_and(|a| a >= NEW_SINCE_STOP));
        for peer in &closed {
            self.remove_session(peer);
        }
        closed
    }

    /// Stop every live Noise/mux task (log out / worker shutdown).
    pub fn abort_all_sessions(&self) {
        if let Ok(g) = self.sessions.read() {
            for active in g.values() {
                active.abort.store(true, Ordering::SeqCst);
            }
        }
        if let Ok(mut g) = self.sessions.write() {
            g.clear();
        }
        if let Ok(mut w) = self.writers.write() {
            w.clear();
        }
        if let Ok(mut d) = self.dial_inflight.write() {
            d.clear();
        }
    }
}

pub(crate) fn queue_frame_for_peer(
    writers: &SessionWriters,
    peer: &SessionPeer,
    frame: Vec<u8>,
) -> Result<(), String> {
    // Writing it would fail, which ends the session and a call on it.
    if frame.len() > super::channel_mux::MAX_MUX_PAYLOAD {
        return Err("frame too large for a connect session".into());
    }
    let tx = writers
        .read()
        .map_err(|_| "writers lock poisoned".to_string())?
        .get(peer)
        .cloned()
        .ok_or_else(|| "no connect session to peer yet — wait until connected".to_string())?;
    tx.send(SessionWireItem::Channel0(frame))
        .map_err(|_| "connect session closed".to_string())
}

pub(crate) fn queue_mux_for_peer(
    writers: &SessionWriters,
    peer: &SessionPeer,
    channel: u32,
    payload: Vec<u8>,
) -> Result<(), String> {
    queue_item_for_peer(writers, peer, SessionWireItem::Mux { channel, payload })
}

/// Ask a peer whether it is still there, and close the session if it does not answer: after a call
/// invitation, after a change of our network, and when the peer asks for a new connection.
/// `in_call`: a running call needs this session, so don't wait longer than necessary.
pub(crate) fn ask_still_there(writers: &SessionWriters, peer: &SessionPeer, in_call: bool) {
    let _ = queue_item_for_peer(writers, peer, SessionWireItem::StillThere { in_call });
}

/// Queue one picture packet and count it in `backlog` until it is written.
pub(crate) fn queue_video_for_peer(
    writers: &SessionWriters,
    peer: &SessionPeer,
    payload: Vec<u8>,
    backlog: &Backlog,
) -> Result<(), String> {
    let waiting = backlog.add();
    queue_item_for_peer(writers, peer, SessionWireItem::Video { payload, waiting })
}

fn queue_item_for_peer(
    writers: &SessionWriters,
    peer: &SessionPeer,
    item: SessionWireItem,
) -> Result<(), String> {
    let tx = writers
        .read()
        .map_err(|_| "writers lock poisoned".to_string())?
        .get(peer)
        .cloned()
        .ok_or_else(|| "no connect session to peer yet".to_string())?;
    tx.send(item)
        .map_err(|_| "connect session closed".to_string())
}

/// Dial an address of `peer_wire`. `on_lan`: found by LAN discovery, where the device answers only
/// after a knock. Addresses published through coord are those of older apps, which don't know it.
pub(crate) async fn dial_peer_tcp(
    registry: Arc<PeerSessionRegistry>,
    session: Arc<SessionState>,
    identity: crate::DecryptedIdentity,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
    peer_wire: SessionPeer,
    host: String,
    port: u16,
    on_lan: bool,
) {
    if !session.may_show_address_to(&peer_wire) {
        return;
    }
    if !registry.try_begin_dial(&peer_wire) {
        return;
    }
    native_log::info("connect", format!("dial {peer_wire} at {host}:{port}"));
    let mut stream = match tokio::time::timeout(
        Duration::from_secs(4),
        TcpStream::connect((host.as_str(), port)),
    )
    .await
    {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            registry.end_dial(&peer_wire);
            native_log::warn("connect", format!("dial failed {peer_wire}: {e}"));
            let _ = events_tx.send(GossipChatEvent::DialFailed {
                peer: Some(peer_wire),
                error: super::types::truncate_event_error(e.to_string()),
            });
            return;
        }
        Err(_) => {
            registry.end_dial(&peer_wire);
            native_log::warn(
                "connect",
                format!("dial timed out {peer_wire} at {host}:{port}"),
            );
            let _ = events_tx.send(GossipChatEvent::DialFailed {
                peer: Some(peer_wire),
                error: super::types::truncate_event_error("dial timed out"),
            });
            return;
        }
    };
    let mut knock_key = None;
    if on_lan {
        let knocked = async { knock(&identity, &peer_wire, &mut stream).await };
        match tokio::time::timeout(KNOCK_TIMEOUT, knocked).await {
            Ok(Ok(key)) => knock_key = Some(key),
            Ok(Err(e)) => {
                registry.end_dial(&peer_wire);
                native_log::warn("connect", format!("no answer from {peer_wire}: {e}"));
                return;
            }
            Err(_) => {
                registry.end_dial(&peer_wire);
                native_log::warn("connect", format!("no answer from {peer_wire}: timed out"));
                return;
            }
        }
    }
    start_session(
        registry, session, identity, events_tx, peer_wire, true, knock_key, stream,
    )
    .await;
}

pub(crate) async fn accept_inbound_tcp(
    registry: Arc<PeerSessionRegistry>,
    session: Arc<SessionState>,
    identity: crate::DecryptedIdentity,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
    mut stream: TcpStream,
    remote_addr: std::net::SocketAddr,
) {
    if crate::address_privacy::hidden_from_everyone(session.app_namespace.as_deref()) {
        return;
    }
    native_log::info("connect", format!("inbound TCP from {remote_addr}"));
    let knocked = answer_knock(&identity, |who| session.may_show_address_to(who), &mut stream);
    let (knock_key, caller) = match tokio::time::timeout(KNOCK_TIMEOUT, knocked).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            native_log::info("connect", format!("close {remote_addr}: {e}"));
            return;
        }
        Err(_) => {
            native_log::info("connect", format!("close {remote_addr}: no knock"));
            return;
        }
    };
    start_session(
        registry,
        session,
        identity,
        events_tx,
        caller,
        false,
        Some(knock_key),
        stream,
    )
    .await;
}

async fn start_session(
    registry: Arc<PeerSessionRegistry>,
    session: Arc<SessionState>,
    identity: crate::DecryptedIdentity,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
    expected_peer: SessionPeer,
    is_outbound: bool,
    knock_key: Option<HandshakeKey>,
    stream: TcpStream,
) {
    tune_for_calls(&stream);
    let (read, write) = tokio::io::split(stream);
    start_session_io(
        registry,
        session,
        identity,
        events_tx,
        expected_peer,
        is_outbound,
        true,
        knock_key,
        read,
        write,
    )
    .await;
}

/// True if the new session has taken the peer's place.
pub(crate) async fn start_session_io<R, W>(
    registry: Arc<PeerSessionRegistry>,
    session: Arc<SessionState>,
    identity: crate::DecryptedIdentity,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
    expected_peer: SessionPeer,
    is_outbound: bool,
    direct: bool,
    knock_key: Option<HandshakeKey>,
    read: R,
    write: W,
) -> bool
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    if direct {
        crate::call_servers::note_limit(&expected_peer, None);
    }
    let transport_pk = session.transport_pk();
    let knock_key = knock_key.as_ref();
    let hs_fut = async {
        if is_outbound {
            ConnectNoiseSession::initiator(
                &identity, &transport_pk, &expected_peer, knock_key, read, write,
            )
            .await
        } else {
            ConnectNoiseSession::responder(&identity, &transport_pk, knock_key, read, write).await
        }
    };
    let hs = tokio::time::timeout(handshake_time(&expected_peer, direct), hs_fut).await;
    let (noise, remote, read, write) = match hs {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            if is_outbound {
                end_outbound_dial(&registry, &expected_peer, &expected_peer);
            }
            native_log::warn("connect", format!("noise handshake failed: {e}"));
            if is_outbound {
                let _ = events_tx.send(GossipChatEvent::DialFailed {
                    peer: Some(expected_peer),
                    error: super::types::truncate_event_error(e),
                });
            }
            return false;
        }
        Err(_) => {
            if !direct {
                note_late(&expected_peer);
            }
            if is_outbound {
                end_outbound_dial(&registry, &expected_peer, &expected_peer);
            }
            native_log::warn("connect", "noise handshake timed out");
            if is_outbound {
                let _ = events_tx.send(GossipChatEvent::DialFailed {
                    peer: Some(expected_peer),
                    error: super::types::truncate_event_error("noise handshake timed out"),
                });
            }
            return false;
        }
    };
    let peer_wire = match super::types::session_peer_from_identity_wire(&remote.identity_wire) {
        Ok(w) => w,
        Err(e) => {
            if is_outbound {
                end_outbound_dial(&registry, &expected_peer, &expected_peer);
            }
            native_log::warn("connect", format!("remote identity invalid: {e}"));
            return false;
        }
    };
    if is_outbound && !expected_peer.is_empty() && peer_wire != expected_peer {
        end_outbound_dial(&registry, &expected_peer, &peer_wire);
        native_log::warn(
            "connect",
            format!("dial identity mismatch expected={expected_peer} got={peer_wire}"),
        );
        let _ = events_tx.send(GossipChatEvent::DialFailed {
            peer: Some(expected_peer),
            error: super::types::truncate_event_error("dial identity mismatch"),
        });
        return false;
    }
    if session.is_blocked(&peer_wire) || (direct && !session.may_show_address_to(&peer_wire)) {
        if is_outbound {
            end_outbound_dial(&registry, &expected_peer, &peer_wire);
        }
        let path = if direct { "direct " } else { "" };
        native_log::info("connect", format!("no {path}session with {peer_wire}"));
        return false;
    }
    session.register_dm_peer_key(&peer_wire);
    session.store_peer_transport_pk(&peer_wire, remote.transport_pk);
    if !registry.has_session(&peer_wire) {
        let at_cap = registry
            .sessions
            .read()
            .ok()
            .is_some_and(|g| g.len() >= MAX_PEER_SESSIONS);
        if at_cap {
            if is_outbound {
                end_outbound_dial(&registry, &expected_peer, &peer_wire);
                let _ = events_tx.send(GossipChatEvent::DialFailed {
                    peer: Some(expected_peer),
                    error: super::types::truncate_event_error("too many peer sessions"),
                });
            }
            native_log::warn(
                "connect",
                format!("reject session to {peer_wire}: at peer session cap"),
            );
            return false;
        }
    }

    let (wire_tx, mut wire_rx) = mpsc::unbounded_channel::<SessionWireItem>();
    let abort_flag = Arc::new(AtomicBool::new(false));
    if !registry.register_session(peer_wire.clone(), is_outbound, direct, Arc::clone(&abort_flag)) {
        if is_outbound {
            end_outbound_dial(&registry, &expected_peer, &peer_wire);
        }
        native_log::info(
            "connect",
            format!("drop duplicate with {peer_wire} outbound={is_outbound}"),
        );
        return false;
    }
    let writer_registered = if let Ok(mut g) = registry.writers.write() {
        g.insert(peer_wire.clone(), wire_tx);
        true
    } else {
        false
    };
    if !writer_registered {
        registry.remove_session(&peer_wire);
        if is_outbound {
            end_outbound_dial(&registry, &expected_peer, &peer_wire);
            let _ = events_tx.send(GossipChatEvent::DialFailed {
                peer: Some(expected_peer),
                error: super::types::truncate_event_error("session registry lock failed"),
            });
        }
        return false;
    }
    session.set_peer_on_local_lan(&peer_wire, true);
    mark_peer_connected(session.as_ref(), &peer_wire, &events_tx);
    session.call_video_new_session(&peer_wire);
    crate::reachability::note_peer(&peer_wire, if direct { Pace::Usual } else { remote.pace });
    let way = match (direct, remote.pace > Pace::Usual) {
        (true, _) => CallWay::Direct,
        (false, true) => CallWay::HiddenRoute,
        (false, false) => CallWay::Server,
    };
    crate::call_way::note_session(&peer_wire, way);
    end_outbound_dial(&registry, &expected_peer, &peer_wire);

    let reg_c = Arc::clone(&registry);
    let sess_c = Arc::clone(&session);
    let ev_c = events_tx.clone();
    let peer_c = peer_wire.clone();
    let dispatch_ctx = WireDispatchCtx {
        session: Arc::clone(&session),
        events_tx: Some(events_tx.clone()),
        peer: peer_wire.clone(),
        writers: Arc::clone(&registry.writers),
    };

    // Separate read/write tasks: a single biased select starved reads when video
    // flooded the outbound queue (call dropped ~200ms after first video frames).
    let noise = Arc::new(tokio::sync::Mutex::new(noise));
    let abort_w = Arc::clone(&abort_flag);
    let abort_r = Arc::clone(&abort_flag);
    let noise_w = Arc::clone(&noise);
    let noise_r = Arc::clone(&noise);
    let path_w = Arc::new(PathTime::default());
    let path_r = Arc::clone(&path_w);
    #[cfg(test)]
    mux_parse_tests::note_path(&peer_wire, &path_w);
    let (stop_tx, mut stop_rx) = mpsc::channel::<()>(1);
    let pace = if direct { Pace::Usual } else { remote.pace };

    let write_task = tokio::spawn(async move {
        let mut write = write;
        let mut last_write = chrono_now_ms();
        let mut outbox = Outbox::default();
        let mut pictures_at: Option<Instant> = None;
        // Also before the first picture: nothing has filled the path then.
        let mut path_check_at = Instant::now();
        loop {
            if abort_w.load(Ordering::SeqCst) {
                break;
            }
            // Look at everything that has come before choosing what goes next.
            while let Ok(item) = wire_rx.try_recv() {
                outbox.push(item);
            }
            outbox.still_there.take_if(|since| since.elapsed() >= STILL_THERE_FOR);
            let still_there = outbox.still_there.is_some();
            if !still_there {
                outbox.call_waits = None;
            }
            let now = Instant::now();
            let unanswered = path_w.unanswered(now);
            if (still_there && unanswered >= pace.patience(NO_ANSWER_LIMIT))
                || call_gives_up(&path_w, pace, outbox.call_waits, unanswered, now)
            {
                native_log::info("connect", "the peer does not answer".to_string());
                break;
            }
            let pictures = pictures_at.is_none_or(|t| t.elapsed() < PATH_CHECK_FOR);
            if path_check_at <= Instant::now() && (pictures || still_there) {
                path_check_at = Instant::now() + PATH_CHECK;
                outbox.push(SessionWireItem::Mux { channel: CHANNEL_KEEPALIVE, payload: Vec::new() });
            }
            if let Some((channel, payload, waiting)) = outbox.pop() {
                if let Some(waiting) = &waiting {
                    waiting.on_path(&path_w);
                    pictures_at = Some(Instant::now());
                }
                if channel == CHANNEL_KEEPALIVE && payload.is_empty() {
                    path_w.asked(Instant::now());
                }
                let small = payload.len() <= SMALL_PACKET;
                let began = Instant::now();
                let writing = write_noise_mux(&noise_w, &mut write, channel, &payload);
                tokio::pin!(writing);
                // On a dead path the socket is full, and the question itself cannot be written.
                let written = loop {
                    tokio::select! {
                        biased;
                        written = &mut writing => break written,
                        _ = tokio::time::sleep(CALL_ANSWER_CHECK) => {}
                    }
                    // Another session has the peer's place. What waits here must not hold up its pictures.
                    if abort_w.load(Ordering::SeqCst) {
                        break Err("no answer".to_string());
                    }
                    while let Ok(item) = wire_rx.try_recv() {
                        outbox.push(item);
                    }
                    let now = Instant::now();
                    if small && call_gives_up(&path_w, pace, outbox.call_waits, now - began, now) {
                        native_log::info("connect", "the peer does not answer, and nothing goes out".to_string());
                        break Err("no answer".to_string());
                    }
                };
                drop(waiting);
                if written.is_err() {
                    abort_w.store(true, Ordering::SeqCst);
                    break;
                }
                last_write = chrono_now_ms();
                continue;
            }
            let pause = match outbox.call_waits {
                Some(_) => CALL_ANSWER_CHECK,
                None if still_there => PATH_CHECK,
                None => Duration::from_secs(20),
            };
            tokio::select! {
                item = wire_rx.recv() => {
                    let Some(item) = item else { break };
                    outbox.push(item);
                }
                _ = tokio::time::sleep(pause) => {
                    if chrono_now_ms().saturating_sub(last_write) >= 20_000 {
                        path_w.asked(Instant::now());
                        if write_noise_mux(&noise_w, &mut write, CHANNEL_KEEPALIVE, &[])
                            .await
                            .is_err()
                        {
                            abort_w.store(true, Ordering::SeqCst);
                            break;
                        }
                        last_write = chrono_now_ms();
                    }
                }
            }
        }
        abort_w.store(true, Ordering::SeqCst);
        let _ = stop_tx.send(()).await;
    });

    let read_task = tokio::spawn(async move {
        let mut read = read;
        loop {
            if abort_r.load(Ordering::SeqCst) {
                break;
            }
            tokio::select! {
                read_res = read_noise_mux(&noise_r, &mut read) => {
                    match read_res {
                        Ok((channel, payload)) => {
                            path_r.heard(Instant::now());
                            if channel == CHANNEL_KEEPALIVE {
                                if !payload.is_empty() {
                                    path_r.answered(Instant::now());
                                } else {
                                    let _ = queue_mux_for_peer(
                                        &dispatch_ctx.writers,
                                        &dispatch_ctx.peer,
                                        CHANNEL_KEEPALIVE,
                                        vec![0x01],
                                    );
                                }
                                continue;
                            }
                            dispatch_mux_payload(channel, &payload, &dispatch_ctx).await;
                        }
                        Err(_) => {
                            abort_r.store(true, Ordering::SeqCst);
                            break;
                        }
                    }
                }
                _ = stop_rx.recv() => break,
            }
        }
        abort_r.store(true, Ordering::SeqCst);
    });

    let abort_cleanup = Arc::clone(&abort_flag);
    tokio::spawn(async move {
        let _ = tokio::join!(write_task, read_task);
        let owner = reg_c.finish_session_task(&peer_c, &abort_cleanup);
        if owner {
            sess_c.set_peer_on_local_lan(&peer_c, false);
            mark_peer_disconnected(sess_c.as_ref(), &peer_c, &ev_c);
            if crate::p2p::call_active::snapshot().is_some() {
                // A running call needs a new session at once.
                super::notify::notify_relay_refresh();
            }
            native_log::info(
                "connect",
                format!("session closed {peer_c} outbound={is_outbound}"),
            );
        } else {
            native_log::debug(
                "connect",
                format!("stale session task exited for {peer_c} (replaced)"),
            );
        }
    });

    on_session_ready(
        session,
        registry.writers.clone(),
        peer_wire,
        Some(events_tx),
    )
    .await;
    true
}

async fn write_noise_mux<W: AsyncWrite + Unpin>(
    noise: &tokio::sync::Mutex<ConnectNoiseSession>,
    write: &mut W,
    channel: u32,
    payload: &[u8],
) -> Result<(), String> {
    if payload.len() > super::channel_mux::MAX_MUX_PAYLOAD {
        return Err("mux payload too large".into());
    }
    let mut buf = BytesMut::with_capacity(MUX_HEADER_LEN + payload.len());
    buf.put_u32(channel);
    buf.put_u32(payload.len() as u32);
    buf.extend_from_slice(payload);
    let sealed = {
        let mut g = noise.lock().await;
        g.seal(&buf)?
    };
    super::noise_session::write_sealed_frame(write, &sealed).await
}

fn parse_noise_mux_plaintext(plaintext: &[u8]) -> Result<(u32, Vec<u8>), String> {
    if plaintext.len() < MUX_HEADER_LEN {
        return Err("mux frame too short".into());
    }
    let channel = u32::from_be_bytes(
        plaintext[0..4]
            .try_into()
            .map_err(|_| "mux channel bytes")?,
    );
    let len = u32::from_be_bytes(
        plaintext[4..8]
            .try_into()
            .map_err(|_| "mux length bytes")?,
    ) as usize;
    if len > super::channel_mux::MAX_MUX_PAYLOAD {
        return Err("mux payload too large".into());
    }
    if plaintext.len() < MUX_HEADER_LEN + len {
        return Err("mux frame truncated".into());
    }
    if plaintext.len() > MUX_HEADER_LEN + len {
        // Reject trailing junk so a peer cannot smuggle a second header.
        return Err("mux frame has trailing bytes".into());
    }
    Ok((
        channel,
        plaintext[MUX_HEADER_LEN..MUX_HEADER_LEN + len].to_vec(),
    ))
}

async fn read_noise_mux<R: AsyncRead + Unpin>(
    noise: &tokio::sync::Mutex<ConnectNoiseSession>,
    read: &mut R,
) -> Result<(u32, Vec<u8>), String> {
    let wire = super::noise_session::read_sealed_frame(read).await?;
    let plaintext = {
        let mut g = noise.lock().await;
        g.open(&wire)?
    };
    parse_noise_mux_plaintext(&plaintext)
}

pub(crate) fn writer_open_for_peer(writers: &SessionWriters, peer: &SessionPeer) -> bool {
    let Ok(g) = writers.read() else {
        return false;
    };
    match g.get(peer) {
        Some(tx) if !tx.is_closed() => true,
        Some(_) => false, // receiver gone — stale map entry
        None => false,
    }
}

/// Drop closed writers so call invite falls through to the WAN bridge path.
pub(crate) fn prune_closed_writers(writers: &SessionWriters) {
    let Ok(mut g) = writers.write() else {
        return;
    };
    g.retain(|_, tx| !tx.is_closed());
}

#[cfg(test)]
mod outbox_tests {
    use super::*;

    #[test]
    fn a_frame_that_would_end_the_session_is_not_queued() {
        let writers = SessionWriters::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        writers.write().unwrap().insert("p".into(), tx);
        let most = super::super::channel_mux::MAX_MUX_PAYLOAD;
        assert!(queue_frame_for_peer(&writers, &"p".into(), vec![0; most + 1]).is_err());
        assert!(rx.try_recv().is_err());
        queue_frame_for_peer(&writers, &"p".into(), vec![0; most]).unwrap();
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn signals_then_voice_then_pictures() {
        let backlog = Backlog::default();
        let mut out = Outbox::default();
        let mux = |channel, payload: &[u8]| SessionWireItem::Mux { channel, payload: payload.to_vec() };
        for p in [b"p1", b"p2"] {
            out.push(SessionWireItem::Video { payload: p.to_vec(), waiting: backlog.add() });
        }
        out.push(mux(CHANNEL_CALL_AUDIO, b"v1"));
        out.push(mux(CHANNEL_CALL_AUDIO, b"v2"));
        out.push(SessionWireItem::Channel0(b"s".to_vec()));
        let order: Vec<Vec<u8>> = std::iter::from_fn(|| out.pop().map(|(_, p, _)| p)).collect();
        assert_eq!(order, [&b"s"[..], b"v1", b"v2", b"p1", b"p2"]);
        assert_eq!(backlog.oldest(), Duration::ZERO);

        out.push(mux(CHANNEL_CALL_AUDIO, b"old"));
        out.voice[0].0 = Instant::now() - MAX_VOICE_WAIT * 2;
        out.push(mux(CHANNEL_CALL_AUDIO, b"new"));
        assert_eq!(out.pop().unwrap().1, b"new");
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    #[test]
    fn abort_all_clears_inflight_dials() {
        let reg = PeerSessionRegistry::new("local".into());
        let peer: SessionPeer = "aa".repeat(32);
        assert!(reg.try_begin_dial(&peer));
        reg.abort_all_sessions();
        assert!(reg.try_begin_dial(&peer));
    }

    #[test]
    fn abort_all_clears_session_registry() {
        let reg = PeerSessionRegistry::new("local".into());
        let peer: SessionPeer = "ff".repeat(32);
        let abort = Arc::new(AtomicBool::new(false));
        reg.register_session(peer.clone(), true, false, Arc::clone(&abort));
        assert!(reg.has_session(&peer));
        reg.abort_all_sessions();
        assert!(abort.load(Ordering::SeqCst));
        assert!(!reg.has_session(&peer));
    }

    #[test]
    fn register_session_replace_drops_stale_writer() {
        let reg = PeerSessionRegistry::new("00".repeat(32));
        let peer: SessionPeer = "gg".repeat(32);
        let (tx, _rx) = mpsc::unbounded_channel();
        reg.register_session(peer.clone(), true, false, Arc::new(AtomicBool::new(false)));
        {
            let mut w = reg.writers.write().unwrap();
            w.insert(peer.clone(), tx);
        }
        assert!(reg.writer_open(&peer));
        reg.register_session(peer.clone(), false, false, Arc::new(AtomicBool::new(false)));
        assert!(!reg.writer_open(&peer));
    }

    #[test]
    fn register_session_aborts_replaced_peer() {
        let reg = PeerSessionRegistry::new("00".repeat(32));
        let peer: SessionPeer = "bb".repeat(32);
        let abort_old = Arc::new(AtomicBool::new(false));
        let abort_new = Arc::new(AtomicBool::new(false));
        reg.register_session(peer.clone(), true, false, Arc::clone(&abort_old));
        reg.register_session(peer, false, false, Arc::clone(&abort_new));
        assert!(abort_old.load(Ordering::SeqCst));
        assert!(!abort_new.load(Ordering::SeqCst));
    }

    #[test]
    fn both_sides_keep_the_same_of_two_simultaneous_connections() {
        let (small, large) = ("aa".repeat(32), "bb".repeat(32));
        // Which connection each side completes first: the one that `small` or `large` dialed.
        for (first_at_small, first_at_large) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let kept = |us: &String, peer: &String, first: usize| {
                let reg = PeerSessionRegistry::new(us.clone());
                let dialed_by = [&small, &large];
                for i in [first, 1 - first] {
                    let outbound = dialed_by[i] == us;
                    reg.register_session(peer.clone(), outbound, true, Arc::default());
                }
                let outbound = reg.sessions.read().unwrap()[peer].is_outbound;
                if outbound { us.clone() } else { peer.clone() }
            };
            assert_eq!(kept(&small, &large, first_at_small), large);
            assert_eq!(kept(&large, &small, first_at_large), large);
        }
    }

    #[test]
    fn both_sides_keep_the_bridge_of_the_larger_one() {
        let (small, large) = ("aa".repeat(32), "bb".repeat(32));
        for (first_at_small, first_at_large) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let kept = |us: &String, peer: &String, first: usize| {
                let reg = PeerSessionRegistry::new(us.clone());
                let asked_by = [&small, &large];
                for i in [first, 1 - first] {
                    reg.register_session(peer.clone(), asked_by[i] == us, false, Arc::default());
                }
                let outbound = reg.sessions.read().unwrap()[peer].is_outbound;
                if outbound { us.clone() } else { peer.clone() }
            };
            assert_eq!(kept(&small, &large, first_at_small), large);
            assert_eq!(kept(&large, &small, first_at_large), large);
        }
        // Later the contact asks because it has lost the first one.
        let reg = PeerSessionRegistry::new(large);
        assert!(reg.register_session(small.clone(), true, false, Arc::default()));
        reg.sessions.write().unwrap().get_mut(&small).unwrap().since -= BRIDGES_CROSS;
        assert!(reg.register_session(small, false, false, Arc::default()));
    }

    #[test]
    fn a_new_connection_replaces_one_that_may_be_dead() {
        let (us, peer) = ("bb".repeat(32), "aa".repeat(32));
        let reg = PeerSessionRegistry::new(us);
        let old = Arc::new(AtomicBool::new(false));
        assert!(reg.register_session(peer.clone(), true, true, Arc::clone(&old)));
        assert!(!reg.register_session(peer.clone(), false, true, Arc::default()));
        assert!(!old.load(Ordering::SeqCst));
        // Through the bridge: the direct one no longer works for the peer.
        assert!(reg.register_session(peer.clone(), false, false, Arc::default()));
        assert!(old.load(Ordering::SeqCst));

        assert!(reg.register_session(peer.clone(), true, true, Arc::default()));
        reg.sessions.write().unwrap().get_mut(&peer).unwrap().since -= SAME_MOMENT;
        assert!(reg.register_session(peer.clone(), false, true, Arc::default()));
        // One that is being closed does not count.
        let closing = Arc::new(AtomicBool::new(true));
        assert!(reg.register_session(peer.clone(), true, true, closing));
        assert!(reg.register_session(peer, false, true, Arc::default()));
    }

    #[test]
    fn remove_session_aborts_active() {
        let reg = PeerSessionRegistry::new("local".into());
        let peer: SessionPeer = "cc".repeat(32);
        let abort = Arc::new(AtomicBool::new(false));
        reg.register_session(peer.clone(), true, false, Arc::clone(&abort));
        reg.remove_session(&peer);
        assert!(abort.load(Ordering::SeqCst));
        assert!(!reg.has_session(&peer));
    }

    #[test]
    fn a_long_stop_closes_the_sessions_from_before_it() {
        let reg = PeerSessionRegistry::new("local".into());
        let [old, new, call] = ["aa", "bb", "cc"].map(|p| p.repeat(32));
        for peer in [&old, &new, &call] {
            reg.register_session(peer.clone(), true, false, Arc::default());
        }
        for peer in [&old, &call] {
            reg.sessions.write().unwrap().get_mut(peer).unwrap().since -= NEW_SINCE_STOP;
        }
        assert_eq!(reg.close_from_before_a_stop(Some(&call)), [old]);
        assert!(reg.has_session(&new) && reg.has_session(&call));
    }

    #[test]
    fn finish_session_task_skips_when_peer_replaced() {
        let reg = PeerSessionRegistry::new("00".repeat(32));
        let peer: SessionPeer = "dd".repeat(32);
        let (tx_old, _rx_old) = mpsc::unbounded_channel();
        let (tx_new, _rx_new) = mpsc::unbounded_channel();
        let abort_old = Arc::new(AtomicBool::new(false));
        let abort_new = Arc::new(AtomicBool::new(false));
        reg.register_session(peer.clone(), true, false, Arc::clone(&abort_old));
        {
            let mut w = reg.writers.write().unwrap();
            w.insert(peer.clone(), tx_old);
        }
        reg.register_session(peer.clone(), false, false, Arc::clone(&abort_new));
        {
            let mut w = reg.writers.write().unwrap();
            w.insert(peer.clone(), tx_new);
        }
        reg.finish_session_task(&peer, &abort_old);
        assert!(reg.has_session(&peer));
        assert!(reg.writer_open(&peer));
        reg.finish_session_task(&peer, &abort_new);
        assert!(!reg.has_session(&peer));
        assert!(!reg.writer_open(&peer));
    }

    #[test]
    fn dial_inflight_capped_at_max_parallel() {
        let reg = PeerSessionRegistry::new("local".into());
        for i in 0..MAX_DIAL_INFLIGHT {
            let peer = format!("{:064x}", i);
            assert!(reg.try_begin_dial(&peer), "dial {i}");
        }
        let extra: SessionPeer = "zz".repeat(32);
        assert!(!reg.try_begin_dial(&extra));
        reg.end_dial(&format!("{:064x}", 0));
        assert!(reg.try_begin_dial(&extra));
    }

    #[test]
    fn end_dial_clears_both_expected_and_actual_inflight_keys() {
        let reg = PeerSessionRegistry::new("local".into());
        let expected: SessionPeer = "11".repeat(32);
        let actual: SessionPeer = "22".repeat(32);
        assert!(reg.try_begin_dial(&expected));
        end_outbound_dial(&reg, &expected, &actual);
        assert!(reg.try_begin_dial(&expected));
    }

    #[test]
    fn writer_open_false_when_sender_dropped() {
        let reg = PeerSessionRegistry::new("local".into());
        let peer: SessionPeer = "ee".repeat(32);
        let (tx, rx) = mpsc::unbounded_channel();
        drop(rx);
        {
            let mut w = reg.writers.write().unwrap();
            w.insert(peer.clone(), tx);
        }
        assert!(!reg.writer_open(&peer));
    }
}

#[cfg(test)]
mod mux_parse_tests {
    use super::*;
    use super::super::channel_mux::{CHANNEL_MSG, MAX_MUX_PAYLOAD, MUX_HEADER_LEN};

    #[test]
    fn parse_mux_ok_and_rejects_junk() {
        let mut good = vec![0u8; MUX_HEADER_LEN + 3];
        good[0..4].copy_from_slice(&CHANNEL_MSG.to_be_bytes());
        good[4..8].copy_from_slice(&3u32.to_be_bytes());
        good[8..].copy_from_slice(b"abc");
        let (ch, payload) = parse_noise_mux_plaintext(&good).unwrap();
        assert_eq!(ch, CHANNEL_MSG);
        assert_eq!(payload, b"abc");

        let mut trailing = good.clone();
        trailing.push(0xff);
        assert!(parse_noise_mux_plaintext(&trailing).is_err());

        let mut oversize_hdr = vec![0u8; MUX_HEADER_LEN];
        oversize_hdr[4..8].copy_from_slice(&((MAX_MUX_PAYLOAD as u32) + 1).to_be_bytes());
        assert!(parse_noise_mux_plaintext(&oversize_hdr).is_err());

        let mut truncated = vec![0u8; MUX_HEADER_LEN + 1];
        truncated[0..4].copy_from_slice(&CHANNEL_MSG.to_be_bytes());
        truncated[4..8].copy_from_slice(&8u32.to_be_bytes());
        assert!(parse_noise_mux_plaintext(&truncated).is_err());
    }

    #[test]
    fn prune_closed_writers_drops_stale_senders() {
        let writers: SessionWriters = Arc::new(RwLock::new(HashMap::new()));
        let peer: SessionPeer = "hh".repeat(32);
        let (tx, rx) = mpsc::unbounded_channel();
        drop(rx);
        writers.write().unwrap().insert(peer.clone(), tx);
        assert!(!writer_open_for_peer(&writers, &peer));
        prune_closed_writers(&writers);
        assert!(writers.read().unwrap().is_empty());
    }

    /// The times of each session's path, by the peer's name.
    static PATHS: std::sync::Mutex<Vec<(SessionPeer, Arc<PathTime>)>> = std::sync::Mutex::new(Vec::new());

    pub(super) fn note_path(peer: &SessionPeer, path: &Arc<PathTime>) {
        PATHS.lock().unwrap().push((peer.clone(), Arc::clone(path)));
    }

    /// Wait until the first answer has measured the way to `peer`. That takes long when many tests
    /// run at once.
    async fn measured_path(peer: &SessionPeer) -> Arc<PathTime> {
        let path = PATHS.lock().unwrap().iter().find(|(p, _)| p == peer).unwrap().1.clone();
        let answered = async {
            while path.slowest_recent().is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), answered).await.expect("no answer");
        path
    }

    /// A network between two devices, which can stop working without an error.
    #[derive(Default)]
    struct Net {
        delay: Duration,
        /// Everything is taken and lost.
        swallows: AtomicBool,
        /// Nothing is taken any more, so the senders' sockets fill up.
        stuck: AtomicBool,
    }

    /// Two devices connected through `net`: the first one's sessions, and the second one's name.
    async fn two_devices(net: &Arc<Net>) -> (Arc<PeerSessionRegistry>, SessionPeer) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let side = || {
            let id = crate::create_keystore_v1("pw", None).unwrap().1;
            let session = Arc::new(SessionState::new(id.clone(), &[], None).unwrap());
            (Arc::new(PeerSessionRegistry::new(id.identity_wire())), session, id)
        };
        let ((ours, our_session, our_id), (theirs, their_session, their_id)) = (side(), side());
        let (us, friend) = (our_id.identity_wire(), their_id.identity_wire());
        let (a, near) = tokio::io::duplex(1 << 16);
        let (far, b) = tokio::io::duplex(1 << 16);
        let (near_r, near_w) = tokio::io::split(near);
        let (far_r, far_w) = tokio::io::split(far);
        for (mut from, mut to) in [(near_r, far_w), (far_r, near_w)] {
            let (on_way, mut arriving) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
            let net = Arc::clone(net);
            tokio::spawn(async move {
                while let Some((at, bytes)) = arriving.recv().await {
                    tokio::time::sleep_until(at.into()).await;
                    if to.write_all(&bytes).await.is_err() {
                        break;
                    }
                }
            });
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n @ 1..) = from.read(&mut buf).await {
                    while net.stuck.load(Ordering::SeqCst) {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    if !net.swallows.load(Ordering::SeqCst) {
                        let _ = on_way.send((Instant::now() + net.delay, buf[..n].to_vec()));
                    }
                }
            });
        }
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let (tx, _rx) = std::sync::mpsc::channel();
        tokio::join!(
            start_session_io(
                Arc::clone(&ours), our_session, our_id, tx.clone(), friend.clone(), true, false, None, ar, aw,
            ),
            start_session_io(theirs, their_session, their_id, tx, us, false, false, None, br, bw),
        );
        assert!(ours.writer_open(&friend));
        (ours, friend)
    }

    /// How long the session with `peer` stays open, up to `limit`.
    async fn open_for(reg: &PeerSessionRegistry, peer: &SessionPeer, limit: Duration) -> Option<Duration> {
        let began = Instant::now();
        while reg.has_session(peer) {
            if began.elapsed() > limit {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Some(began.elapsed())
    }

    #[tokio::test]
    async fn a_call_invitation_finds_a_silent_connection() {
        let net = Arc::new(Net::default());
        let (ours, friend) = two_devices(&net).await;
        ask_still_there(&ours.writers, &friend, false);
        let limit = NO_ANSWER_LIMIT + Duration::from_secs(1);
        assert_eq!(open_for(&ours, &friend, limit).await, None, "the friend answers");

        net.swallows.store(true, Ordering::SeqCst);
        ask_still_there(&ours.writers, &friend, false);
        let limit = NO_ANSWER_LIMIT + Duration::from_secs(5);
        assert!(open_for(&ours, &friend, limit).await.is_some(), "nobody answers");
    }

    // Several threads: a closed session waits for a lock that another test may hold for seconds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_running_call_gives_up_a_dead_connection_sooner() {
        for stuck in [false, true] {
            let net = Arc::new(Net { delay: Duration::from_millis(50), ..Net::default() });
            let (ours, friend) = two_devices(&net).await;
            let path = measured_path(&friend).await;
            let began = Instant::now();
            if stuck {
                net.stuck.store(true, Ordering::SeqCst);
                for _ in 0..200 {
                    let picture = vec![0; 1200];
                    queue_mux_for_peer(&ours.writers, &friend, CHANNEL_CALL_VIDEO, picture).unwrap();
                }
            } else {
                net.swallows.store(true, Ordering::SeqCst);
            }
            // Asked again meanwhile, as for a peer that wants a new connection.
            for _ in 0..3 {
                ask_still_there(&ours.writers, &friend, true);
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            open_for(&ours, &friend, Duration::from_secs(8)).await.expect("closed");
            // On a busy machine the answers were slow, and the limit is longer.
            let limit = call_answer_limit(path.slowest_recent());
            let took = began.elapsed();
            assert!(took < limit + Duration::from_millis(1_200), "stuck={stuck} {took:?} {limit:?}");
        }
    }

    #[test]
    fn who_came_late_gets_more_time_on_the_next_bridge() {
        let peer = "came-late-test".to_string();
        assert_eq!(handshake_time(&peer, false), NOISE_HANDSHAKE_TIMEOUT);
        note_late(&peer);
        assert_eq!(handshake_time(&peer, false), LATE_HANDSHAKE_TIMEOUT);
        assert_eq!(handshake_time(&peer, true), NOISE_HANDSHAKE_TIMEOUT);
    }

    #[tokio::test]
    async fn a_running_call_keeps_a_slow_connection_that_works() {
        let net = Arc::new(Net { delay: Duration::from_millis(650), ..Net::default() });
        let (ours, friend) = two_devices(&net).await;
        measured_path(&friend).await;
        ask_still_there(&ours.writers, &friend, true);
        assert_eq!(open_for(&ours, &friend, Duration::from_secs(4)).await, None);
    }

    #[test]
    fn the_wait_for_an_answer_follows_the_delay_of_the_path() {
        let ms = Duration::from_millis;
        assert_eq!(call_answer_limit(None), NO_ANSWER_LIMIT);
        assert_eq!(call_answer_limit(Some(ms(40))), CALL_NO_ANSWER_LIMIT);
        assert_eq!(call_answer_limit(Some(ms(400))), ms(1_700));
        assert_eq!(call_answer_limit(Some(ms(2_000))), NO_ANSWER_LIMIT);

        let (path, t) = (PathTime::default(), Instant::now());
        path.asked(t);
        path.answered(t + ms(40));
        let (later, stuck) = (t + ms(5_000), ms(1_500));
        assert!(call_gives_up(&path, Pace::Usual, Some(t), stuck, later));
        assert!(!call_gives_up(&path, Pace::Usual, None, stuck, later), "no call");
        // The answer is late, but something else arrives.
        path.heard(t + ms(4_500));
        assert!(!call_gives_up(&path, Pace::Slowest, Some(t), stuck, later), "through meek");
        assert!(!call_gives_up(&path, Pace::Usual, Some(t), stuck, later));
    }
}
