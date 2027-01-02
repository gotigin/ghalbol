//! Main connect worker loop — mDNS + TCP + Noise + mux.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::net::TcpListener;
use tokio::select;

use super::lan_discovery::{
    LanDiscovery, LanDiscoveryEvent, own_lan_addrs, spawn_event_forwarder,
};
use super::outbound::process_outbound_cmds;
use super::outbox_acks::run_ack_upkeep;
use super::peer_session::{PeerSessionRegistry, SessionWriters, accept_inbound_tcp, dial_peer_tcp};
use super::session::{SessionState, chrono_now_ms};
use super::types::{
    ConnectConfig, ConnectError, GossipChatEvent, MAX_OUTBOUND_CMDS_PER_TICK, OutboundCmd,
    SessionPeer,
};
use crate::p2p::native_log;
use crate::reachability::patience;

/// A question without an answer after this long is not coming back.
const BRIDGE_QUESTION_LOST_MS: i64 = 60_000;

/// The question for bridge offers. One is open at a time, but one from before a network change or
/// a new sign-in doesn't hold up the next.
struct BridgeQuestion {
    number: u64,
    open: bool,
    /// The last one stayed open to its end, or the network is new: ask again at once.
    follow_up: bool,
    asked_at_ms: i64,
}

static BRIDGE_QUESTION: std::sync::Mutex<BridgeQuestion> = std::sync::Mutex::new(BridgeQuestion {
    number: 0,
    open: false,
    follow_up: false,
    asked_at_ms: 0,
});

impl BridgeQuestion {
    fn with<R>(f: impl FnOnce(&mut Self) -> R) -> R {
        f(&mut BRIDGE_QUESTION.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Don't wait for the open question any longer.
    fn give_up(&mut self) {
        self.number += 1;
        self.open = false;
        self.follow_up = true;
    }

    /// The number of the next question, if it is time for it.
    fn next(&mut self, now_ms: i64, poll_every_ms: i64) -> Option<u64> {
        let early = now_ms.saturating_sub(self.asked_at_ms) < poll_every_ms;
        let open = self.open && now_ms.saturating_sub(self.asked_at_ms) < BRIDGE_QUESTION_LOST_MS;
        if open || (early && !self.follow_up) {
            return None;
        }
        self.number += 1;
        self.open = true;
        self.follow_up = false;
        self.asked_at_ms = now_ms;
        Some(self.number)
    }

    fn answered(&mut self, number: u64, waited: bool) {
        if self.number == number {
            self.open = false;
            self.follow_up = waited;
        }
    }
}

/// After a pause of the app an open question may have lost its connection.
pub(crate) fn ask_for_calls_again() {
    BridgeQuestion::with(BridgeQuestion::give_up);
}

const BRIDGE_PENDING_POLL_MS: i64 = 3_000;
/// The same during a call, on every tick: the peer may have lost its network and offer a new
/// bridge, and every second of silence counts.
const BRIDGE_PENDING_POLL_CALL_MS: i64 = 900;
/// From the offer of a call until it rings, on a processor that was asleep.
const CALL_ARRIVES: std::time::Duration = std::time::Duration::from_secs(20);
/// One attempt at a time to bring back the session of a running call.
static CALL_SESSION_REOPENING: AtomicBool = AtomicBool::new(false);
/// Since when the running call has no session, and when this device last changed networks. 0: never.
static CALL_SESSION_LOST_MS: AtomicI64 = AtomicI64::new(0);
static NETWORK_CHANGED_MS: AtomicI64 = AtomicI64::new(0);
/// After a change of its own network a device asks for the new bridge itself: the peer may not have
/// noticed yet.
const OWN_CHANGE_MS: i64 = 10_000;
/// Otherwise the device with the larger key leaves the peer this long to ask.
const REOPEN_BY_OTHER: std::time::Duration = std::time::Duration::from_secs(2);
/// Bridges for the running call that were offered while another one came up, see
/// [`replaces_session`].
static CROSSED_BRIDGES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
const MAX_CROSSED_BRIDGES: usize = 16;
/// A session this young has just proved that its bridge works.
const JUST_OPENED: std::time::Duration = std::time::Duration::from_secs(2);
/// To whom [`retry_waiting_call_signals`] opens a connection now.
static CALL_SIGNAL_RETRYING: Mutex<Vec<SessionPeer>> = Mutex::new(Vec::new());
const CALL_SIGNAL_RETRY_PAUSE: std::time::Duration = std::time::Duration::from_secs(2);
const CALL_SESSION_REOPEN_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);
/// A connected call in which nothing has arrived for this long gets a new session, also when the
/// old one still looks open: after a network change nothing tells us that its TCP is dead. The
/// direct path is silent by then too, so a working session would have carried the voice.
const CALL_SESSION_SILENT_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);
/// A new session has this long, handshake included, to bring the voice back. The silence it was
/// opened for says nothing about it.
const CALL_SESSION_START_LIMIT: std::time::Duration = std::time::Duration::from_secs(6);
static LAST_COORD_DIAL_SWEEP_MS: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(0);
/// Last observed OS default transport discriminant for handover detection.
static LAST_OS_DEFAULT_TRANSPORT: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(0xff);
/// How soon a command of the app is seen.
const LOOP_PAUSE: std::time::Duration = std::time::Duration::from_millis(50);
/// The same while the app is out of sight and in no call: each round costs battery.
const LOOP_PAUSE_AT_REST: std::time::Duration = std::time::Duration::from_millis(500);
/// How often the system is asked for its network while the app is at rest, instead of each second.
const NETWORK_LOOK_AT_REST_MS: i64 = 5_000;
static LAST_NETWORK_LOOK_MS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static SEEN_DOUBTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The same for [`crate::background::dead`].
static SEEN_DEAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Storm throttle for coord public-TCP sweep (urgent/priority still win inside the pass).
const COORD_DIAL_SWEEP_MS: i64 = 5_000;
/// Outbound dial task uses a 4s connect timeout — wait before trying the next coord address.
pub(crate) const DIAL_ADDR_ATTEMPT_WAIT_ITERS: u32 = 50;
/// Before a contact on the local network is dialed again. Doubles with every failure.
const LAN_DIAL_PAUSE_MS: i64 = 3_000;
const LAN_DIAL_MAX_PAUSE_MS: i64 = 120_000;
/// After a failed accept, wait before retrying the same bridge_id (avoids log storms).
const BRIDGE_ACCEPT_RETRY_MS: i64 = 30_000;
static BRIDGE_ACCEPT_BACKOFF: std::sync::LazyLock<Mutex<HashMap<String, i64>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
/// bridge_ids currently in `accept_bridge_pending` — do not spawn duplicates.
static BRIDGE_ACCEPT_INFLIGHT: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));
/// Hard ceiling on concurrent bridge accepts (DoS / task fan-out).
const MAX_BRIDGE_ACCEPT_INFLIGHT: usize = 32;

pub struct ConnectWorkerState {
    pub registry: Arc<PeerSessionRegistry>,
    pub session: Arc<SessionState>,
    pub identity: crate::DecryptedIdentity,
    pub events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
}

pub async fn run_connect_node_with_std_io(
    mut config: ConnectConfig,
    identity: crate::DecryptedIdentity,
    outbound_rx: std::sync::mpsc::Receiver<OutboundCmd>,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
    stop: Arc<AtomicBool>,
) -> Result<(), ConnectError> {
    config.cap_dm_peers();
    let ident_wire = identity.identity_wire();
    native_log::info("connect", "starting native connect worker");
    BridgeQuestion::with(BridgeQuestion::give_up);

    let session = Arc::new(
        SessionState::new(
            identity.clone(),
            &config.dm_peers,
            config.app_namespace.clone(),
        )
        .map_err(ConnectError::Other)?,
    );

    let registry = Arc::new(PeerSessionRegistry::new(ident_wire.clone()));

    let mut listener = TcpListener::bind("0.0.0.0:0")
        .await
        .map_err(ConnectError::Io)?;
    let local_addr = listener.local_addr().map_err(ConnectError::Io)?;
    let listen_str = format!("{}:{}", local_addr.ip(), local_addr.port());
    let _ = events_tx.send(GossipChatEvent::Listening(listen_str.clone()));
    native_log::info(
        "connect",
        format!(
            "TCP listen {listen_str} pattern={}",
            super::noise_session::NOISE_PATTERN
        ),
    );

    let mut discovery = LanDiscovery::new();
    for p in &config.dm_peers {
        let _ = discovery.register_contact(&p.identity_wire);
    }
    let mut announced = Vec::new();
    let mut blocked = Vec::new();
    let discovery = Arc::new(std::sync::Mutex::new(discovery));
    let (mdns_tx, mut mdns_rx) = tokio::sync::mpsc::unbounded_channel::<LanDiscoveryEvent>();
    spawn_event_forwarder(Arc::downgrade(&discovery), mdns_tx.clone());
    let mut contacts_seen = None;

    let _ = events_tx.send(GossipChatEvent::NodeReady);

    let worker = Arc::new(ConnectWorkerState {
        registry: Arc::clone(&registry),
        session: Arc::clone(&session),
        identity: identity.clone(),
        events_tx: events_tx.clone(),
    });

    if let Some(files) = crate::file_transfer::hub::Hub::new(
        &session,
        crate::file_transfer::hub::Worker {
            registry: Arc::clone(&registry),
            identity: identity.clone(),
            events_tx: events_tx.clone(),
            runtime: tokio::runtime::Handle::current(),
        },
    ) {
        session.set_files(Arc::clone(&files));
        crate::file_transfer::started(&files);
        files.resume_all();
    }

    let events_opt = Some(events_tx.clone());
    let mut lan_dials = LanDials::default();
    let mut upkeep = tokio::time::interval(std::time::Duration::from_secs(1));
    upkeep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }

        if super::notify::take_connect_upkeep_notify() {
            run_connect_upkeep(
                &identity,
                Arc::clone(&registry),
                Arc::clone(&session),
                events_tx.clone(),
            );
        }

        process_outbound_cmds(
            Arc::clone(&worker),
            &events_opt,
            &outbound_rx,
            MAX_OUTBOUND_CMDS_PER_TICK,
        )
        .await;

        while let Ok(ev) = mdns_rx.try_recv() {
            match ev {
                LanDiscoveryEvent::Discovered { peer, host, port } => {
                    native_log::info(
                        "connect",
                        format!("mdns discovered {host}:{port} peer={peer}"),
                    );
                    dial_lan_contacts(&worker, &discovery, &mut lan_dials);
                }
                LanDiscoveryEvent::Expired { peer } => {
                    native_log::info("connect", format!("mdns expired {peer}"));
                    forget_lan_peer(&registry, &session, &peer);
                }
            }
        }

        select! {
            biased;
            accept = listener.accept() => {
                if let Ok((stream, addr)) = accept {
                    let reg = Arc::clone(&registry);
                    let sess = Arc::clone(&session);
                    let id = identity.clone();
                    let ev = events_tx.clone();
                    tokio::spawn(accept_inbound_tcp(reg, sess, id, ev, stream, addr));
                }
            }
            _ = upkeep.tick() => {
                keep_address_private(
                    &session, &registry, &discovery, &mut listener, &mut announced,
                )
                .await;
                close_blocked_sessions(&session, &registry, &mut blocked);
                for ev in follow_contacts(&session, &discovery, &mut contacts_seen) {
                    let _ = mdns_tx.send(ev);
                }
                dial_lan_contacts(&worker, &discovery, &mut lan_dials);
                // Here and not only when the app asks for the call's state: with the screen off
                // nothing asks, and the microphone must still stop.
                crate::p2p_runtime::end_unanswered_calls(crate::call_state::now_ms());
                run_connect_upkeep(
                    &identity,
                    Arc::clone(&registry),
                    Arc::clone(&session),
                    events_tx.clone(),
                );
                super::chat_room_session::tick_chat_room_session_if_active(session.as_ref());
                let connected: Vec<SessionPeer> = registry
                    .writers
                    .read()
                    .ok()
                    .map(|g| g.keys().cloned().collect())
                    .unwrap_or_default();
                if !connected.is_empty() {
                    let sess = Arc::clone(&session);
                    let writers: SessionWriters = Arc::clone(&registry.writers);
                    let ev = events_tx.clone();
                    let peers = connected.clone();
                    super::outbox_acks::resync_pending_outbox(sess, writers, peers, Some(ev)).await;
                    run_ack_upkeep(
                        Arc::clone(&session),
                        Arc::clone(&registry.writers),
                        &connected,
                    )
                    .await;
                }
            }
            () = super::notify::woken() => {}
            _ = tokio::time::sleep(if crate::background::at_rest() {
                LOOP_PAUSE_AT_REST
            } else {
                LOOP_PAUSE
            }) => {}
        }
    }

    if let Ok(mut d) = discovery.lock() {
        d.disappear();
    }
    registry.abort_all_sessions();
    let _ = events_tx.send(GossipChatEvent::NodeStopped { error: None });
    Ok(())
}

pub fn mark_peer_connected(
    session: &SessionState,
    peer: &SessionPeer,
    events_tx: &std::sync::mpsc::Sender<GossipChatEvent>,
) {
    session.set_peer_connected(peer, true);
    session.set_stream_ready(peer, true);
    if session.emit_identified_once(peer) {
        let _ = events_tx.send(GossipChatEvent::PeerIdentified {
            peer_id: peer.clone(),
            public_key_hex: peer.clone(),
        });
    }
    if session.emit_chat_ready_once(peer) {
        let _ = events_tx.send(GossipChatEvent::ChatReady {
            peer_id: peer.clone(),
        });
    }
    let _ = events_tx.send(GossipChatEvent::PeerConnected(peer.clone()));
}

pub fn mark_peer_disconnected(
    session: &SessionState,
    peer: &SessionPeer,
    events_tx: &std::sync::mpsc::Sender<GossipChatEvent>,
) {
    session.set_peer_connected(peer, false);
    session.set_stream_ready(peer, false);
    session.clear_transport_hello_for_peer(peer);
    crate::coord_runtime::note_peer_disconnect_urgent(peer);
    let _ = events_tx.send(GossipChatEvent::PeerDisconnected(peer.clone()));
}

fn os_default_transport_disc(
    t: crate::p2p::network_transport::OsDefaultTransport,
) -> u8 {
    use crate::p2p::network_transport::OsDefaultTransport;
    match t {
        OsDefaultTransport::None => 0,
        OsDefaultTransport::Wifi => 1,
        OsDefaultTransport::Cellular => 2,
        OsDefaultTransport::Ethernet => 3,
    }
}

/// The contact left the local network. A connection through the bridge stays.
fn forget_lan_peer(registry: &PeerSessionRegistry, session: &SessionState, peer: &SessionPeer) {
    if registry.direct_peers().contains(peer) {
        registry.remove_session(peer);
    }
    session.set_peer_on_local_lan(peer, false);
}

/// Close the sessions of contacts that got blocked. `blocked`: those seen at the last look. They get
/// one more round, so that the end of a call still goes out on the open session.
pub(crate) fn close_blocked_sessions(
    session: &SessionState,
    registry: &PeerSessionRegistry,
    blocked: &mut Vec<SessionPeer>,
) {
    let now: Vec<SessionPeer> =
        registry.session_peers().into_iter().filter(|p| session.is_blocked(p)).collect();
    for peer in now.iter().filter(|p| blocked.contains(p)) {
        native_log::info("connect", format!("close session with blocked {peer}"));
        registry.remove_session(peer);
    }
    *blocked = now;
}

/// Search the local network for whoever is a contact now, also if they were added, imported,
/// unblocked or removed while the app runs. `seen`: the state of the contacts at the last look.
fn follow_contacts(
    session: &SessionState,
    discovery: &std::sync::Mutex<LanDiscovery>,
    seen: &mut Option<u64>,
) -> Vec<LanDiscoveryEvent> {
    let Some(ns) = session.app_namespace.as_deref() else {
        return Vec::new();
    };
    // Taken before reading: a change in between only means reading once more.
    let now = crate::contacts_v1::contacts_change_version();
    if *seen == Some(now) {
        return Vec::new();
    }
    let Ok(contacts) = crate::contacts_v1::list_contacts(ns) else {
        return Vec::new();
    };
    let contacts = contacts
        .iter()
        .filter(|c| c.is_known && !c.is_blocked)
        .filter_map(|c| {
            crate::public_key_util::normalize_contact_identity_wire(&c.public_key_hex).ok()
        })
        .collect();
    let Ok(mut discovery) = discovery.lock() else {
        return Vec::new();
    };
    *seen = Some(now);
    discovery.set_contacts(contacts)
}

/// Follow changes of the "Hide my address" switches, of the contacts and of the local network
/// while the app runs. `announced`: our addresses on the networks where we announced ourselves.
async fn keep_address_private(
    session: &SessionState,
    registry: &PeerSessionRegistry,
    discovery: &std::sync::Mutex<LanDiscovery>,
    listener: &mut TcpListener,
    announced: &mut Vec<std::net::Ipv4Addr>,
) {
    let hidden = crate::address_privacy::hidden_from_everyone(session.app_namespace.as_deref());
    let addrs = if hidden { Vec::new() } else { own_lan_addrs() };
    if *announced != addrs {
        // A new port too: the same one on two networks would show that it is the same device.
        let port = match TcpListener::bind("0.0.0.0:0").await {
            Ok(l) => {
                *listener = l;
                listener.local_addr().map(|a| a.port())
            }
            Err(e) => Err(e),
        };
        if let Ok(mut d) = discovery.lock() {
            if hidden {
                d.disappear();
            } else {
                let still_there = announced.iter().all(|a| addrs.contains(a));
                for peer in d.leave_network() {
                    if !still_there {
                        forget_lan_peer(registry, session, &peer);
                    }
                }
            }
            announced.clear();
            if !addrs.is_empty() {
                let done = port
                    .map_err(|e| e.to_string())
                    .and_then(|p| d.appear(&registry.local_identity_wire, &addrs, p));
                match done {
                    Ok(()) => *announced = addrs,
                    Err(e) => native_log::warn("connect", format!("lan announcement: {e}")),
                }
            }
        }
    }
    for peer in registry.direct_peers() {
        if !session.may_show_address_to(&peer) {
            native_log::info("connect", format!("close direct session with {peer}"));
            registry.remove_session(&peer);
        }
    }
}

/// Notice a new network.
fn look_at_network() {
    let now = chrono_now_ms();
    let last = LAST_NETWORK_LOOK_MS.load(Ordering::Relaxed);
    if crate::background::at_rest() && (0..NETWORK_LOOK_AT_REST_MS).contains(&(now - last)) {
        return;
    }
    LAST_NETWORK_LOOK_MS.store(now, Ordering::Relaxed);
    crate::p2p::network_transport::refresh_os_network_truth();
    let mut net = crate::p2p::network_transport::detect_local_network_profile();
    crate::p2p::network_transport::merge_os_network_truth(&mut net);
    let disc = os_default_transport_disc(net.os.default_transport);
    let prev = LAST_OS_DEFAULT_TRANSPORT.swap(disc, Ordering::SeqCst);
    if prev != 0xff && prev != disc {
        native_log::info(
            "connect",
            format!(
                "OS default route changed disc {prev}→{disc} iface={:?}",
                net.os.default_route_iface
            ),
        );
        NETWORK_CHANGED_MS.store(chrono_now_ms(), Ordering::Relaxed);
        crate::reachability::network_changed();
        crate::coord_runtime::coord_invalidate_presence_on_network_change();
        crate::background::doubt_connections();
        BridgeQuestion::with(BridgeQuestion::give_up);
        super::outbound::note_network_change();
        crate::call_servers::network_changed();
    }
}

fn run_connect_upkeep(
    identity: &crate::DecryptedIdentity,
    registry: Arc<PeerSessionRegistry>,
    session: Arc<SessionState>,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
) {
    look_at_network();
    let dead = crate::background::dead();
    if SEEN_DEAD.swap(dead, Ordering::SeqCst) != dead {
        // To ask them takes three seconds, and until then the offer of a call is not taken up.
        let in_call = running_call(&session).map(|(_, peer)| peer);
        for peer in registry.close_from_before_a_stop(in_call.as_ref()) {
            native_log::info("connect", format!("session from before the stop closed {peer}"));
        }
    }
    let doubts = crate::background::doubts();
    if SEEN_DOUBTS.swap(doubts, Ordering::SeqCst) != doubts {
        // A session of the old network, or of before a pause, looks open for a long time, and
        // nothing arrives on it.
        let in_call = running_call(&session).map(|(_, peer)| peer);
        for peer in registry.session_peers() {
            let in_call = in_call.as_ref() == Some(&peer);
            super::peer_session::ask_still_there(&registry.writers, &peer, in_call);
        }
    }
    crate::coord_runtime::coord_register_tick(&[]);
    crate::call_servers::tick(identity);

    // TRANSPORT.md scale invariant: urgent → priority → capped background public-TCP dials.
    let sweep_now = chrono_now_ms();
    let last_sweep = LAST_COORD_DIAL_SWEEP_MS.load(std::sync::atomic::Ordering::Relaxed);
    if crate::coord_runtime::coord_is_configured()
        && sweep_now.saturating_sub(last_sweep) >= COORD_DIAL_SWEEP_MS
    {
        LAST_COORD_DIAL_SWEEP_MS.store(sweep_now, std::sync::atomic::Ordering::Relaxed);
        spawn_scheduled_coord_dials(
            Arc::clone(&registry),
            Arc::clone(&session),
            identity.clone(),
            events_tx.clone(),
        );
    }

    resend_lost_call_signal(&registry, &session, &events_tx);
    retry_waiting_call_signals(identity, &registry, &session, &events_tx);
    let lost = reopen_call_session(identity, &registry, &session, &events_tx);
    let in_call = lost || running_call(&session).is_some();
    let poll_every = if in_call { BRIDGE_PENDING_POLL_CALL_MS } else { BRIDGE_PENDING_POLL_MS };
    if !crate::coord_runtime::coord_is_configured() {
        return;
    }
    let Some(number) = BridgeQuestion::with(|q| q.next(chrono_now_ms(), poll_every)) else {
        return;
    };
    let poll_id = identity.clone();
    let reg = Arc::clone(&registry);
    let sess = Arc::clone(&session);
    let id = identity.clone();
    let ev = events_tx;
    // A thread of its own: the runtime waits for its blocking tasks when it stops, and a question
    // can be open for a long time.
    let (tell, answer) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        // Without a session the network is in doubt, and an open question would not show that it
        // is dead.
        let answer = super::bridge_ws::poll_bridge_pending_blocking(&poll_id, !lost);
        let waited = answer.as_ref().is_ok_and(|(_, waited)| *waited);
        BridgeQuestion::with(|q| q.answered(number, waited));
        let _ = tell.send(answer);
    });
    tokio::spawn(async move {
        let pending = match answer.await {
            Ok(Ok((pending, _))) => pending,
            Ok(Err(e)) => {
                native_log::debug("bridge", format!("pending poll: {e}"));
                return;
            }
            Err(e) => {
                native_log::debug("bridge", format!("pending poll task: {e}"));
                return;
            }
        };
        if pending.iter().any(|item| !sess.is_blocked(&item.caller_identity_wire)) {
            crate::background::keep_awake(CALL_ARRIVES);
        }
        for item in pending {
            let caller = item.caller_identity_wire.clone();
            // Not even an answer: to them it looks as if this device were offline.
            if sess.is_blocked(&caller) {
                continue;
            }
            let call = running_call(&sess).filter(|(_, peer)| *peer == caller);
            let in_call = call.is_some();
            let for_this_call = call.is_some_and(|(call, _)| call.call_id == item.call_id);
            // Both ask at the same moment: the one of the larger key stays, see `is_duplicate`.
            let ours_stays = for_this_call && reg.local_identity_wire > caller;
            if ours_stays && sess.is_wan_opening(&caller) {
                note_crossed(&item.bridge_id);
                continue;
            }
            // Skip only when a live writer exists — a stale registry entry must not
            // block WAN bridge accept (cell↔Wi‑Fi calls).
            if super::peer_session::writer_open_for_peer(&reg.writers, &caller) {
                // They ask because they have none: ours may be dead without our knowing.
                let age = reg.session_age(&caller);
                if !(for_this_call && replaces_session(has_crossed(&item.bridge_id), age)) {
                    if ours_stays && age.is_some_and(|a| a < patience(JUST_OPENED)) {
                        // Older apps look for the relay on the bridge that they asked for last,
                        // for as long as it waits for us.
                        native_log::info("bridge", "declining the peer's bridge".to_string());
                        super::bridge_ws::decline_bridge_pending(item).await;
                        continue;
                    }
                    if for_this_call {
                        note_crossed(&item.bridge_id);
                    }
                    super::peer_session::ask_still_there(&reg.writers, &caller, in_call);
                    continue;
                }
            }
            let now_ms = chrono_now_ms();
            if let Ok(g) = BRIDGE_ACCEPT_BACKOFF.lock() {
                if g.get(&item.bridge_id).is_some_and(|until| *until > now_ms) {
                    continue;
                }
            }
            {
                let Ok(mut inflight) = BRIDGE_ACCEPT_INFLIGHT.lock() else {
                    continue;
                };
                if inflight.contains(&item.bridge_id) {
                    continue; // already accepting this bridge_id
                }
                if inflight.len() >= MAX_BRIDGE_ACCEPT_INFLIGHT {
                    continue; // global fan-out ceiling
                }
                inflight.insert(item.bridge_id.clone());
            }
            native_log::info(
                "bridge",
                format!("accepting pending bridge call_id={}", item.call_id),
            );
            let bridge_id = item.bridge_id.clone();
            sess.note_bridge_join(&caller);
            let accept_result = super::bridge_ws::accept_bridge_pending(
                Arc::clone(&reg),
                Arc::clone(&sess),
                id.clone(),
                ev.clone(),
                caller,
                item,
            )
            .await;
            if let Ok(mut inflight) = BRIDGE_ACCEPT_INFLIGHT.lock() {
                inflight.remove(&bridge_id);
            }
            if let Err(e) = accept_result {
                native_log::warn("bridge", format!("accept pending bridge failed: {e}"));
                if let Ok(mut g) = BRIDGE_ACCEPT_BACKOFF.lock() {
                    g.insert(bridge_id, now_ms + BRIDGE_ACCEPT_RETRY_MS);
                    if g.len() > 64 {
                        g.retain(|_, until| *until > now_ms);
                    }
                    while g.len() > 64 {
                        let Some(oldest) = g.keys().next().cloned() else {
                            break;
                        };
                        g.remove(&oldest);
                    }
                }
            }
        }
    });
}

/// Whether a bridge that the peer asked for takes the place of a session that still looks open.
/// The peer of a running call asks only when it has lost its own end. But when both have asked at
/// the same moment (`crossed`, or the session is only just there), the offer may be the other one.
fn replaces_session(crossed: bool, age: Option<std::time::Duration>) -> bool {
    !crossed && age.is_none_or(|a| a >= patience(super::peer_session::BRIDGES_CROSS))
}

fn note_crossed(bridge_id: &str) {
    if has_crossed(bridge_id) {
        return;
    }
    let mut crossed = CROSSED_BRIDGES.lock().unwrap_or_else(|e| e.into_inner());
    if crossed.len() == MAX_CROSSED_BRIDGES {
        crossed.pop_front();
    }
    crossed.push_back(bridge_id.to_string());
}

fn has_crossed(bridge_id: &str) -> bool {
    CROSSED_BRIDGES.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|id| id == bridge_id)
}

/// Whether this device asks for the new bridge now. The device with the smaller key always does.
/// `lost_ms`: how long the session has been missing; `changed_ms`: how long ago this device
/// changed networks.
fn asks_for_bridge(local_is_a: bool, lost_ms: i64, changed_ms: i64) -> bool {
    local_is_a || changed_ms < OWN_CHANGE_MS || lost_ms >= patience(REOPEN_BY_OTHER).as_millis() as i64
}

/// The connected call and its peer, if there is one.
fn running_call(
    session: &SessionState,
) -> Option<(crate::p2p::call_active::ActiveCallSnapshot, SessionPeer)> {
    let call = crate::p2p::call_active::snapshot()?;
    let phase = crate::call_state::peer_call_phase(&call.peer_public_key_hex);
    if phase != crate::call_state::CallPhase::Connected {
        return None;
    }
    let peer = session.resolve_send_peer(&call.peer_public_key_hex)?;
    Some((call, peer))
}

/// A running call whose session is gone gets a new one. It carries the signals that set up the
/// next direct path, and the media until that path is there. Either side may ask for the bridge,
/// see [`asks_for_bridge`]; the other finds it as pending. Returns true while the session is
/// missing.
fn reopen_call_session(
    identity: &crate::DecryptedIdentity,
    registry: &Arc<PeerSessionRegistry>,
    session: &Arc<SessionState>,
    events_tx: &std::sync::mpsc::Sender<GossipChatEvent>,
) -> bool {
    let Some((call, peer)) = running_call(session) else {
        CALL_SESSION_LOST_MS.store(0, Ordering::Relaxed);
        return false;
    };
    let pk = call.peer_public_key_hex;
    super::peer_session::prune_closed_writers(&registry.writers);
    if super::peer_session::writer_open_for_peer(&registry.writers, &peer) {
        let silence = call.quiet_since.map(|t| t.elapsed());
        if !call_session_is_dead(silence, registry.session_age(&peer)) {
            CALL_SESSION_LOST_MS.store(0, Ordering::Relaxed);
            return false;
        }
        native_log::info("connect", format!("silent session closed call_id={}", call.call_id));
        registry.remove_session(&peer);
    }
    let now = chrono_now_ms();
    let since = CALL_SESSION_LOST_MS.compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed);
    if since.is_ok() {
        // The open question may hang on the same dead network.
        BridgeQuestion::with(BridgeQuestion::give_up);
    }
    let asks = asks_for_bridge(
        crate::call_media::local_is_a(&identity.identity_wire(), &pk),
        now.saturating_sub(CALL_SESSION_LOST_MS.load(Ordering::Relaxed)),
        now.saturating_sub(NETWORK_CHANGED_MS.load(Ordering::Relaxed)),
    );
    if crate::coord_runtime::coord_is_configured()
        && asks
        && !session.is_joining_bridge(&peer)
        && !CALL_SESSION_REOPENING.swap(true, Ordering::SeqCst)
    {
        native_log::info("connect", format!("reopen session call_id={}", call.call_id));
        let open = super::outbound::open_wan_session(
            Arc::clone(registry),
            Arc::clone(session),
            identity.clone(),
            events_tx.clone(),
            peer,
            pk,
            call.call_id,
        );
        tokio::spawn(async move {
            let _ = tokio::time::timeout(patience(CALL_SESSION_REOPEN_LIMIT), open).await;
            CALL_SESSION_REOPENING.store(false, Ordering::SeqCst);
        });
    }
    true
}

/// Send the invitation or the end of a call again when the connection it went out on is gone.
/// What has no connection goes out in [`retry_waiting_call_signals`].
fn resend_lost_call_signal(
    registry: &Arc<PeerSessionRegistry>,
    session: &Arc<SessionState>,
    events_tx: &std::sync::mpsc::Sender<GossipChatEvent>,
) {
    super::peer_session::prune_closed_writers(&registry.writers);
    let age = |p: &SessionPeer| registry.writer_open(p).then(|| registry.session_age(p)).flatten();
    let Some(signal) = session.take_lost_call_signal(age) else {
        return;
    };
    let kind = signal.signal_kind.wire_name();
    native_log::info("connect", format!("{kind} again call_id={}", signal.call_id));
    let peer = signal.peer.clone();
    session.enqueue_pending_call_signal(signal);
    if registry.writer_open(&peer) {
        tokio::spawn(super::outbox_acks::flush_pending_call_signals(
            Arc::clone(session),
            Arc::clone(&registry.writers),
            vec![peer],
            Some(events_tx.clone()),
        ));
    }
}

/// Connect again for call signals that found no way out, such as a hangup right after the peer
/// changed networks. An attempt may take over 20 seconds, so nobody waits for that of another
/// contact, and the signals that wake a phone don't wait for any.
fn retry_waiting_call_signals(
    identity: &crate::DecryptedIdentity,
    registry: &Arc<PeerSessionRegistry>,
    session: &Arc<SessionState>,
    events_tx: &std::sync::mpsc::Sender<GossipChatEvent>,
) {
    for signal in session.waiting_call_signals(chrono_now_ms(), |p| registry.writer_open(p)) {
        if signal.signal_kind == crate::call_sig_v1::CallSigKind::Invite {
            crate::wake::still_dials(&signal.recipient_public_key_hex);
        }
        if !crate::coord_runtime::coord_is_configured() {
            continue;
        }
        {
            let mut retrying = CALL_SIGNAL_RETRYING.lock().unwrap_or_else(|e| e.into_inner());
            if retrying.contains(&signal.peer) {
                continue;
            }
            retrying.push(signal.peer.clone());
        }
        let peer = signal.peer.clone();
        let open = super::outbound::open_wan_session(
            Arc::clone(registry),
            Arc::clone(session),
            identity.clone(),
            events_tx.clone(),
            signal.peer,
            signal.recipient_public_key_hex,
            signal.call_id,
        );
        tokio::spawn(async move {
            open.await;
            tokio::time::sleep(CALL_SIGNAL_RETRY_PAUSE).await;
            let mut retrying = CALL_SIGNAL_RETRYING.lock().unwrap_or_else(|e| e.into_inner());
            retrying.retain(|p| *p != peer);
        });
    }
}

/// Whether an open session of a running call is to be replaced. `silence`: how long nothing has
/// arrived from the peer; `age`: how long ago the session began.
fn call_session_is_dead(
    silence: Option<std::time::Duration>,
    age: Option<std::time::Duration>,
) -> bool {
    silence.is_some_and(|s| s >= patience(CALL_SESSION_SILENT_LIMIT))
        && age.is_none_or(|a| a >= patience(CALL_SESSION_START_LIMIT))
}

fn spawn_scheduled_coord_dials(
    registry: Arc<PeerSessionRegistry>,
    session: Arc<SessionState>,
    identity: crate::DecryptedIdentity,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
) {
    let mut priority = session.peers_with_pending_outbox();
    if let Some(fg) = session.foreground_peer() {
        if !priority.iter().any(|p| p == &fg) {
            priority.push(fg);
        }
    }
    let mut all = session.list_dm_peer_wires();
    if let Some(ns) = session.app_namespace.as_deref() {
        if let Ok(contacts) = crate::contacts_v1::list_contacts(ns) {
            let known: HashSet<String> = all.iter().map(|p| p.to_ascii_lowercase()).collect();
            all.extend(
                contacts
                    .into_iter()
                    .filter(|c| c.has_public_key() && !known.contains(&c.public_key_hex.to_ascii_lowercase()))
                    .map(|c| c.public_key_hex),
            );
        }
    }
    let connected: Vec<String> = all
        .iter()
        .filter(|p| super::peer_session::writer_open_for_peer(&registry.writers, p))
        .cloned()
        .collect();
    let targets =
        crate::coord_runtime::peers_for_lookup_tick(&[], &priority, &all, &connected);
    if targets.is_empty() {
        return;
    }
    tokio::spawn(async move {
        for pk in targets {
            if super::peer_session::writer_open_for_peer(&registry.writers, &pk)
                || !session.may_show_address_to(&pk)
            {
                continue;
            }
            let addrs =
                match crate::coord_runtime::lookup_dial_addrs_for_public_key_async(&pk).await {
                    Ok(a) if !a.is_empty() => a,
                    Ok(_) => continue,
                    Err(_) => continue,
                };
            for addr in addrs.into_iter().take(2) {
                if super::peer_session::writer_open_for_peer(&registry.writers, &pk) {
                    break;
                }
                let reg = Arc::clone(&registry);
                let sess = Arc::clone(&session);
                let id = identity.clone();
                let ev = events_tx.clone();
                let peer = pk.clone();
                tokio::spawn(dial_peer_tcp(
                    reg, sess, id, ev, peer, addr.host, addr.port, false,
                ));
                for _ in 0..DIAL_ADDR_ATTEMPT_WAIT_ITERS {
                    if super::peer_session::writer_open_for_peer(&registry.writers, &pk) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
        }
    });
}

/// When to dial a contact on the local network next. Being found is one event, but the dial may
/// fail or the connection may end while the contact stays there.
struct LanDial {
    host: String,
    port: u16,
    next_ms: i64,
    pause_ms: i64,
}

#[derive(Default)]
struct LanDials(HashMap<SessionPeer, LanDial>);

impl LanDials {
    fn connected(&mut self, peer: &SessionPeer, now_ms: i64) {
        if let Some(d) = self.0.get_mut(peer) {
            d.next_ms = now_ms + LAN_DIAL_PAUSE_MS;
            d.pause_ms = LAN_DIAL_PAUSE_MS;
        }
    }

    /// Whether to dial now. A new address is dialed at once, one that does not answer less and
    /// less often.
    fn take_turn(&mut self, peer: &SessionPeer, host: &str, port: u16, now_ms: i64) -> bool {
        let known = self.0.get(peer).filter(|d| d.host == host && d.port == port);
        if known.is_some_and(|d| now_ms < d.next_ms) {
            return false;
        }
        let pause = known.map_or(LAN_DIAL_PAUSE_MS, |d| d.pause_ms);
        let next = LanDial {
            host: host.to_string(),
            port,
            next_ms: now_ms + pause,
            pause_ms: (2 * pause).min(LAN_DIAL_MAX_PAUSE_MS),
        };
        self.0.insert(peer.clone(), next);
        true
    }
}

/// Dial the contacts on the local network who are not connected.
fn dial_lan_contacts(
    worker: &ConnectWorkerState,
    discovery: &std::sync::Mutex<LanDiscovery>,
    dials: &mut LanDials,
) {
    let around = discovery.lock().map(|d| d.around()).unwrap_or_default();
    dials.0.retain(|peer, _| around.iter().any(|(p, ..)| p == peer));
    let now = chrono_now_ms();
    for (peer, host, port) in around {
        if worker.registry.writer_open(&peer) {
            dials.connected(&peer, now);
        } else if worker.session.may_show_address_to(&peer)
            && dials.take_turn(&peer, &host, port, now)
        {
            tokio::spawn(dial_peer_tcp(
                Arc::clone(&worker.registry),
                Arc::clone(&worker.session),
                worker.identity.clone(),
                worker.events_tx.clone(),
                peer,
                host,
                port,
                true,
            ));
        }
    }
}

#[cfg(test)]
mod dial_policy_tests {
    use super::*;

    #[test]
    fn lan_contacts_are_dialed_again_with_growing_pauses() {
        let (mut dials, peer) = (LanDials::default(), "aa".repeat(32));
        let mut turns = |from: i64, to: i64, port| -> Vec<i64> {
            (from..to).filter(|s| dials.take_turn(&peer, "10.0.0.2", port, s * 1_000)).collect()
        };
        assert_eq!(turns(0, 50, 9000), [0, 3, 9, 21, 45]);
        assert!(turns(50, 3_000, 9000).len() <= 3_000 / 120 + 1);
        assert_eq!(turns(3_000, 3_005, 9001), [3_000, 3_003], "new address");
        dials.connected(&peer, 4_000_000);
        assert!(!dials.take_turn(&peer, "10.0.0.2", 9001, 4_002_000));
        assert!(dials.take_turn(&peer, "10.0.0.2", 9001, 4_003_000), "connection ended");
        assert!(dials.take_turn(&peer, "10.0.0.2", 9001, 4_006_000), "pauses start over");
    }

    #[test]
    fn bridge_accept_inflight_respects_global_ceiling() {
        let Ok(mut inflight) = BRIDGE_ACCEPT_INFLIGHT.lock() else {
            return;
        };
        inflight.clear();
        for i in 0..MAX_BRIDGE_ACCEPT_INFLIGHT {
            assert!(
                inflight.len() < MAX_BRIDGE_ACCEPT_INFLIGHT,
                "precondition"
            );
            inflight.insert(format!("b{i}"));
        }
        assert_eq!(inflight.len(), MAX_BRIDGE_ACCEPT_INFLIGHT);
        // Admission gate used by the accept loop.
        let next = "b-overflow".to_string();
        assert!(!inflight.contains(&next));
        assert!(inflight.len() >= MAX_BRIDGE_ACCEPT_INFLIGHT);
        inflight.clear();
    }
}

#[cfg(test)]
mod call_session_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_a_silent_call_gets_a_new_session_and_a_new_one_may_start() {
        let secs = |s| Some(Duration::from_secs(s));
        assert!(!call_session_is_dead(None, secs(60)), "the peer is heard");
        assert!(!call_session_is_dead(secs(2), secs(60)), "a short gap");
        assert!(call_session_is_dead(secs(3), secs(60)));
        assert!(!call_session_is_dead(secs(10), secs(1)), "opened during the silence");
        assert!(call_session_is_dead(secs(15), secs(6)));
    }

    #[test]
    fn either_side_asks_for_a_bridge_but_not_both_at_once() {
        const LONG_AGO: i64 = 3_600_000;
        assert!(asks_for_bridge(true, 0, LONG_AGO));
        assert!(!asks_for_bridge(false, 0, LONG_AGO), "the peer asks");
        assert!(asks_for_bridge(false, REOPEN_BY_OTHER.as_millis() as i64, LONG_AGO), "the peer has not noticed");
        assert!(asks_for_bridge(false, 0, 1_000), "our own network changed");
    }

    #[test]
    fn an_offered_bridge_replaces_a_session_but_not_one_that_came_up_with_it() {
        let secs = |s| Some(std::time::Duration::from_secs(s));
        assert!(replaces_session(false, secs(60)));
        assert!(!replaces_session(false, secs(1)));
        assert!(!has_crossed("one"));
        note_crossed("one");
        assert!(!replaces_session(has_crossed("one"), secs(60)));
        for i in 0..MAX_CROSSED_BRIDGES {
            note_crossed(&format!("later {i}"));
        }
        assert!(!has_crossed("one"));
        CROSSED_BRIDGES.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{BRIDGE_PENDING_POLL_MS, BRIDGE_QUESTION_LOST_MS, BridgeQuestion};

    #[test]
    fn one_bridge_question_at_a_time() {
        let mut q = BridgeQuestion { number: 0, open: false, follow_up: false, asked_at_ms: 0 };
        let mut now = 1_000_000;
        let first = q.next(now, BRIDGE_PENDING_POLL_MS).unwrap();
        now += BRIDGE_PENDING_POLL_MS * 2;
        assert_eq!(q.next(now, BRIDGE_PENDING_POLL_MS), None, "still open");

        q.answered(first, true);
        let second = q.next(now, BRIDGE_PENDING_POLL_MS).expect("follows an open one at once");
        q.answered(second, false);
        assert_eq!(q.next(now + 1, BRIDGE_PENDING_POLL_MS), None, "a coord that never waits");
        now += BRIDGE_PENDING_POLL_MS;
        let third = q.next(now, BRIDGE_PENDING_POLL_MS).unwrap();

        q.give_up();
        let fourth = q.next(now, BRIDGE_PENDING_POLL_MS).expect("a new network");
        q.answered(third, true);
        assert_eq!(q.next(now, BRIDGE_PENDING_POLL_MS), None, "an old answer changes nothing");
        assert!(q.next(now + BRIDGE_QUESTION_LOST_MS, BRIDGE_PENDING_POLL_MS) > Some(fourth));
    }
}
