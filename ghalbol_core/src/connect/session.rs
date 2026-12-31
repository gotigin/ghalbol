//! Slim session state for native connect (identity-wire keyed).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use crate::call_sig_v1::CallSigKind;
use super::types::{
    DmPeer, PendingCallSignal, PendingDeliveryAck, PendingOutbound, PendingReadAck,
    SEEN_INBOUND_MAX, SessionPeer, session_peer_from_identity_wire,
};

/// Inner-layer secret for a peer whose app does not send a key in the handshake. It follows from the
/// identity wire, so it adds nothing to the Noise session that carries the frames.
fn legacy_transport_sk(identity_wire: &str) -> x25519_dalek::StaticSecret {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"ghalbol_connect_v1/dm_transport_sk");
    h.update(identity_wire.as_bytes());
    let digest: [u8; 32] = h.finalize().into();
    x25519_dalek::StaticSecret::from(digest)
}

/// Both halves of the inner layer (call signals, call media) with one peer.
pub(crate) struct TransportKeys<'a> {
    pub(crate) local_sk: &'a x25519_dalek::StaticSecret,
    pub(crate) peer_pk: [u8; 32],
}

/// Peers whose handshake key is remembered.
const MAX_PEER_TRANSPORT_KEYS: usize = 1_024;

/// Cap in-memory P2P outbox so a long offline window cannot unbounded-grow RAM.
const MAX_PENDING_OUTBOX: usize = 2_048;
/// Cap queued call signals while the peer is offline for a long ring/retry window.
const MAX_PENDING_CALL_SIGNALS: usize = 64;
/// How long a call signal that could not go out is tried again: as long as a call may ring.
const CALL_SIGNAL_RETRY_MS: i64 = crate::call_state::MAX_LIVE_CALL_INVITE_AGE_MS;
/// A dead connection is found within this time after the end of a call was sent on it.
const CALL_END_WATCH: Duration = Duration::from_secs(10);
/// Bound in-memory ack dedupe sets (permanent id strings only).
const MAX_ACK_DEDUPE_SET: usize = 8_192;
/// One live call is normal; refuse adversarial register storms of unique call_ids.
const MAX_CALL_MEDIA_ENTRIES: usize = 8;

pub(crate) struct SessionState {
    pub(crate) identity: crate::DecryptedIdentity,
    peers: RwLock<HashMap<SessionPeer, DmPeer>>,
    connected: RwLock<HashSet<SessionPeer>>,
    stream_ready: RwLock<HashSet<SessionPeer>>,
    chat_ready_emitted: RwLock<HashSet<SessionPeer>>,
    identified_emitted: RwLock<HashSet<SessionPeer>>,
    outbox: RwLock<HashMap<String, PendingOutbound>>,
    outbound_ack_pending_poll: RwLock<HashSet<String>>,
    seen_inbound_ids: RwLock<HashMap<String, i64>>,
    pending_read_acks: RwLock<VecDeque<PendingReadAck>>,
    pending_played_acks: RwLock<VecDeque<PendingReadAck>>,
    pending_delivery_acks: RwLock<VecDeque<PendingDeliveryAck>>,
    pending_call_signals: RwLock<VecDeque<PendingCallSignal>>,
    /// The last invitation or end of a call that went out, and when, see
    /// [`Self::take_lost_call_signal`].
    sent_call_signal: Mutex<Option<(PendingCallSignal, Instant)>>,
    /// Contacts to whom a connection over the internet is being opened, see [`WanOpening`].
    wan_openings: Mutex<HashSet<SessionPeer>>,
    /// When this device last joined a bridge that the contact asked for.
    bridge_joins: Mutex<HashMap<SessionPeer, Instant>>,
    read_ack_confirmed: RwLock<HashSet<String>>,
    played_ack_confirmed: RwLock<HashSet<String>>,
    delivery_ack_sent: RwLock<HashSet<String>>,
    /// Serialize concurrent wire sends for the same inbound id (upkeep + in-room path).
    read_ack_wire_in_flight: RwLock<HashSet<String>>,
    played_ack_wire_in_flight: RwLock<HashSet<String>>,
    /// Throttle failed delivery-ack upkeep retries (same interval as outbox resend).
    delivery_ack_upkeep_attempt_ms: RwLock<HashMap<String, i64>>,
    foreground_peer: RwLock<Option<SessionPeer>>,
    pub(crate) app_namespace: Option<String>,
    /// New for every start of the app, and never stored.
    transport_sk: x25519_dalek::StaticSecret,
    legacy_transport_sk: x25519_dalek::StaticSecret,
    /// What each peer sent in its last handshake: its key, or `None` from an older app.
    peer_transport_pks: RwLock<HashMap<SessionPeer, Option<[u8; 32]>>>,
    dm_transport_hello_sent: RwLock<HashSet<String>>,
    call_media: Mutex<HashMap<String, CallMediaEntry>>,
    /// Held while a video session starts, or its camera is switched. The answer to a call and the
    /// peer's first pictures come on two tasks at the same moment: two sessions for one call would
    /// take the camera from each other.
    pub(crate) call_video_switch: Mutex<()>,
    call_video: Mutex<HashMap<String, CallVideoEntry>>,
    peers_on_local_lan: RwLock<HashSet<SessionPeer>>,
    /// Large files. Set once the connect worker runs.
    files: std::sync::OnceLock<Arc<crate::file_transfer::hub::Hub>>,
}

struct CallMediaEntry {
    peer: SessionPeer,
    controls: crate::call_media::MediaControls,
    wire_in_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
}

struct CallVideoEntry {
    peer: SessionPeer,
    controls: crate::call_video::VideoControls,
    wire_in_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
}

/// Joining a bridge takes up to this long, unless the contact is gone again.
const BRIDGE_JOIN_TIME: Duration = Duration::from_secs(3);

/// Marks that a connection to `peer` over the internet is being opened, until it is dropped.
pub(crate) struct WanOpening {
    session: Arc<SessionState>,
    peer: SessionPeer,
}

impl Drop for WanOpening {
    fn drop(&mut self) {
        if let Ok(mut openings) = self.session.wan_openings.lock() {
            openings.remove(&self.peer);
        }
    }
}

impl SessionState {
    pub fn new(
        identity: crate::DecryptedIdentity,
        dm_peers: &[DmPeer],
        app_namespace: Option<String>,
    ) -> Result<Self, String> {
        let legacy_transport_sk = legacy_transport_sk(&identity.identity_wire());
        let mut peers = HashMap::new();
        for p in dm_peers {
            if let Ok(w) = session_peer_from_identity_wire(&p.identity_wire) {
                peers.insert(w.clone(), DmPeer { identity_wire: w });
            }
        }
        Ok(Self {
            identity,
            peers: RwLock::new(peers),
            connected: RwLock::new(HashSet::new()),
            stream_ready: RwLock::new(HashSet::new()),
            chat_ready_emitted: RwLock::new(HashSet::new()),
            identified_emitted: RwLock::new(HashSet::new()),
            outbox: RwLock::new(HashMap::new()),
            outbound_ack_pending_poll: RwLock::new(HashSet::new()),
            seen_inbound_ids: RwLock::new(HashMap::new()),
            pending_read_acks: RwLock::new(VecDeque::new()),
            pending_played_acks: RwLock::new(VecDeque::new()),
            pending_delivery_acks: RwLock::new(VecDeque::new()),
            pending_call_signals: RwLock::new(VecDeque::new()),
            sent_call_signal: Mutex::new(None),
            wan_openings: Mutex::new(HashSet::new()),
            bridge_joins: Mutex::new(HashMap::new()),
            read_ack_confirmed: RwLock::new(HashSet::new()),
            played_ack_confirmed: RwLock::new(HashSet::new()),
            delivery_ack_sent: RwLock::new(HashSet::new()),
            read_ack_wire_in_flight: RwLock::new(HashSet::new()),
            played_ack_wire_in_flight: RwLock::new(HashSet::new()),
            delivery_ack_upkeep_attempt_ms: RwLock::new(HashMap::new()),
            foreground_peer: RwLock::new(None),
            app_namespace,
            transport_sk: x25519_dalek::StaticSecret::random_from_rng(rand_core::OsRng),
            legacy_transport_sk,
            peer_transport_pks: RwLock::new(HashMap::new()),
            dm_transport_hello_sent: RwLock::new(HashSet::new()),
            call_media: Mutex::new(HashMap::new()),
            call_video_switch: Mutex::default(),
            call_video: Mutex::new(HashMap::new()),
            peers_on_local_lan: RwLock::new(HashSet::new()),
            files: std::sync::OnceLock::new(),
        })
    }

    pub(crate) fn set_files(&self, hub: Arc<crate::file_transfer::hub::Hub>) {
        let _ = self.files.set(hub);
    }

    pub(crate) fn files(&self) -> Option<&Arc<crate::file_transfer::hub::Hub>> {
        self.files.get()
    }

    pub fn register_dm_peer_key(&self, public_key_hex: &str) {
        if let Ok(w) = session_peer_from_identity_wire(public_key_hex) {
            if let Ok(mut g) = self.peers.write() {
                g.entry(w.clone()).or_insert(DmPeer { identity_wire: w });
            }
        }
    }

    /// See [`crate::address_privacy`].
    pub fn may_show_address_to(&self, peer: &str) -> bool {
        crate::address_privacy::may_show_to(self.app_namespace.as_deref(), peer)
    }

    /// No session with them, on any path, and nothing they send gets in.
    pub(crate) fn is_blocked(&self, peer: &str) -> bool {
        self.app_namespace
            .as_deref()
            .is_some_and(|ns| crate::contacts_v1::is_shut_out(ns, peer))
    }

    pub fn resolve_send_peer(&self, pk: &str) -> Option<SessionPeer> {
        session_peer_from_identity_wire(pk).ok()
    }

    pub fn set_peer_connected(&self, peer: &SessionPeer, up: bool) {
        if let Ok(mut g) = self.connected.write() {
            if up {
                g.insert(peer.clone());
            } else {
                g.remove(peer);
            }
        }
    }

    pub fn set_stream_ready(&self, peer: &SessionPeer, ready: bool) {
        if let Ok(mut g) = self.stream_ready.write() {
            if ready {
                g.insert(peer.clone());
            } else {
                g.remove(peer);
            }
        }
    }

    pub fn set_peer_on_local_lan(&self, peer: &SessionPeer, on: bool) {
        if let Ok(mut g) = self.peers_on_local_lan.write() {
            if on {
                g.insert(peer.clone());
            } else {
                g.remove(peer);
            }
        }
    }

    pub fn set_foreground_peer(&self, peer: Option<SessionPeer>) {
        if let Ok(mut g) = self.foreground_peer.write() {
            *g = peer;
        }
    }

    pub fn foreground_peer(&self) -> Option<SessionPeer> {
        self.foreground_peer.read().ok().and_then(|g| g.clone())
    }

    pub fn list_dm_peer_wires(&self) -> Vec<SessionPeer> {
        self.peers
            .read()
            .ok()
            .map(|g| g.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn peers_with_pending_outbox(&self) -> Vec<SessionPeer> {
        self.outbox
            .read()
            .ok()
            .map(|g| {
                let mut out = Vec::new();
                for row in g.values() {
                    if !out.iter().any(|p: &SessionPeer| p == &row.peer) {
                        out.push(row.peer.clone());
                    }
                }
                out
            })
            .unwrap_or_default()
    }

    pub fn track_outbound(&self, row: PendingOutbound) {
        crate::coord_runtime::note_peer_lookup_intent(&row.peer);
        if let Ok(mut g) = self.outbox.write() {
            if !g.contains_key(&row.message_id) && g.len() >= MAX_PENDING_OUTBOX {
                // Drop oldest-by-created_at so a long offline window cannot unbounded-grow RAM.
                if let Some(oldest_id) = g
                    .values()
                    .min_by_key(|r| r.created_at_ms)
                    .map(|r| r.message_id.clone())
                {
                    g.remove(&oldest_id);
                }
            }
            g.insert(row.message_id.clone(), row);
        }
    }

    pub fn pending_outbox_for_peer(&self, peer: &SessionPeer) -> Vec<PendingOutbound> {
        self.outbox
            .read()
            .ok()
            .map(|g| g.values().filter(|r| &r.peer == peer).cloned().collect())
            .unwrap_or_default()
    }

    pub fn enqueue_pending_call_signal(&self, sig: PendingCallSignal) {
        if let Ok(mut g) = self.pending_call_signals.write() {
            // Bound memory if the peer is offline for a long ring/retry window.
            while g.len() >= MAX_PENDING_CALL_SIGNALS {
                g.pop_front();
            }
            g.push_back(sig);
        }
    }

    pub(crate) fn note_call_signal_sent(&self, signal: PendingCallSignal) {
        if let Ok(mut sent) = self.sent_call_signal.lock() {
            *sent = Some((signal, Instant::now()));
        }
    }

    /// An invitation of a call that still rings, or the end of a call, whose connection is gone:
    /// it may never have arrived. A peer that has it ignores a second one. `age`: how long the
    /// peer's open session exists. One that is younger than the signal replaced the session on
    /// which the signal went out.
    pub(crate) fn take_lost_call_signal(
        &self,
        age: impl Fn(&SessionPeer) -> Option<Duration>,
    ) -> Option<PendingCallSignal> {
        let mut sent = self.sent_call_signal.lock().ok()?;
        sent.take_if(|(signal, at)| match signal.signal_kind {
            CallSigKind::Invite => !crate::call_state::is_dialing(&signal.call_id),
            _ => at.elapsed() >= CALL_END_WATCH,
        });
        let (signal, _) =
            sent.take_if(|(signal, at)| age(&signal.peer).is_none_or(|age| age < at.elapsed()))?;
        if signal.signal_kind == CallSigKind::Invite {
            crate::call_dial::lost(&signal.call_id);
        }
        Some(signal)
    }

    /// `None` while another task opens a connection to this contact over the internet. Two at the
    /// same time would replace each other's session.
    pub(crate) fn begin_wan_opening(self: &Arc<Self>, peer: &SessionPeer) -> Option<WanOpening> {
        let free = self.wan_openings.lock().ok()?.insert(peer.clone());
        free.then(|| WanOpening { session: Arc::clone(self), peer: peer.clone() })
    }

    pub(crate) fn is_wan_opening(&self, peer: &SessionPeer) -> bool {
        self.wan_openings.lock().is_ok_and(|g| g.contains(peer))
    }

    pub(crate) fn note_bridge_join(&self, peer: &SessionPeer) {
        if let Ok(mut joins) = self.bridge_joins.lock() {
            let time = crate::reachability::patience(BRIDGE_JOIN_TIME);
            joins.retain(|_, at| at.elapsed() < time);
            joins.insert(peer.clone(), Instant::now());
        }
    }

    /// Whether a bridge that the contact asked for is just coming up.
    pub(crate) fn is_joining_bridge(&self, peer: &SessionPeer) -> bool {
        self.bridge_joins
            .lock()
            .is_ok_and(|g| g.get(peer).is_some_and(|at| at.elapsed() < crate::reachability::patience(BRIDGE_JOIN_TIME)))
    }

    /// The call signals that still matter to the other side and have no connection to go out on,
    /// oldest first: without the end of a call, the peer's device rings on.
    pub(crate) fn waiting_call_signals(
        &self,
        now_ms: i64,
        connected: impl Fn(&SessionPeer) -> bool,
    ) -> Vec<PendingCallSignal> {
        let Ok(waiting) = self.pending_call_signals.read() else {
            return Vec::new();
        };
        waiting
            .iter()
            .filter(|s| now_ms.saturating_sub(s.created_at_ms) < CALL_SIGNAL_RETRY_MS.max(crate::call_state::longest_ring_ms()))
            .filter(|s| match s.signal_kind {
                CallSigKind::Hangup | CallSigKind::Reject => true,
                CallSigKind::Invite => crate::call_state::is_dialing(&s.call_id),
                _ => false,
            })
            .filter(|s| !connected(&s.peer) && !self.is_blocked(&s.peer))
            .cloned()
            .collect()
    }

    pub fn call_media_stop(&self, call_id: &str) -> bool {
        let Ok(mut g) = self.call_media.lock() else {
            return false;
        };
        let Some(entry) = g.remove(call_id) else {
            return false;
        };
        entry.controls.request_stop();
        true
    }

    pub fn call_video_stop(&self, call_id: &str) -> bool {
        let Ok(mut g) = self.call_video.lock() else {
            return false;
        };
        let Some(entry) = g.remove(call_id) else {
            return false;
        };
        entry.controls.request_stop();
        true
    }

    pub fn call_media_set_mic_muted(&self, call_id: &str, muted: bool) -> bool {
        self.call_media
            .lock()
            .ok()
            .and_then(|g| {
                g.get(call_id).map(|e| {
                    e.controls.set_mic_muted(muted);
                    true
                })
            })
            .unwrap_or(false)
    }

    pub fn call_video_set_camera_off(&self, call_id: &str, off: bool) -> bool {
        self.call_video
            .lock()
            .ok()
            .and_then(|g| {
                g.get(call_id).map(|e| {
                    e.controls.set_camera_off(off);
                    true
                })
            })
            .unwrap_or(false)
    }

    /// Apply peer `video_on` encode cap (min of both sides).
    pub fn call_video_set_remote_max_edge(&self, call_id: &str, max_edge: u32) -> bool {
        self.call_video
            .lock()
            .ok()
            .and_then(|g| {
                g.get(call_id).map(|e| {
                    e.controls.set_remote_max_edge(max_edge);
                    true
                })
            })
            .unwrap_or(false)
    }

    /// The peer said on `video_on` whether its way to our server is a slow one.
    pub fn call_video_set_peer_slow(&self, call_id: &str, slow: bool) {
        if let Some(e) = self.call_video.lock().ok().as_ref().and_then(|g| g.get(call_id)) {
            e.controls.peer_slow.store(slow, Ordering::Relaxed);
        }
    }

    /// True when this call's camera is currently off (receive-only or muted).
    pub fn call_video_camera_is_off(&self, call_id: &str) -> bool {
        self.call_video
            .lock()
            .ok()
            .and_then(|g| g.get(call_id).map(|e| e.controls.camera_off.load(Ordering::Relaxed)))
            .unwrap_or(true)
    }

    /// Peer sent `key_request` — force the next local encoded frame to be an IDR.
    pub fn call_video_force_keyframe(&self, call_id: &str) -> bool {
        self.call_video
            .lock()
            .ok()
            .and_then(|g| {
                g.get(call_id).map(|e| {
                    e.controls.peer_key_request.store(true, Ordering::Relaxed);
                    true
                })
            })
            .unwrap_or(false)
    }

    pub fn call_media_active(&self, call_id: &str) -> bool {
        self.call_media
            .lock()
            .ok()
            .is_some_and(|g| g.contains_key(call_id))
    }

    /// Public key to send in handshakes.
    pub(crate) fn transport_pk(&self) -> [u8; 32] {
        crate::transport_kem_v1::transport_public_key_bytes(&self.transport_sk)
    }

    /// Remember what `peer` sent in a completed handshake. It is kept when the session ends, so
    /// that a call which goes on over a new session keeps its keys.
    pub(crate) fn store_peer_transport_pk(&self, peer: &SessionPeer, pk: Option<[u8; 32]>) {
        let Ok(mut g) = self.peer_transport_pks.write() else {
            return;
        };
        if !g.contains_key(peer) && g.len() >= MAX_PEER_TRANSPORT_KEYS {
            let connected = self.connected.read().ok();
            let idle = g
                .keys()
                .find(|p| !connected.as_ref().is_some_and(|c| c.contains(*p)))
                .cloned();
            if let Some(idle) = idle {
                g.remove(&idle);
            }
        }
        g.insert(peer.clone(), pk);
    }

    /// Keys to use with a peer; `None` before the first handshake with it.
    ///
    /// The handshake is authenticated, so only the peer itself can choose the older form.
    pub(crate) fn transport_keys(&self, peer_identity_wire: &str) -> Option<TransportKeys<'_>> {
        let wire = session_peer_from_identity_wire(peer_identity_wire).ok()?;
        let sent = *self.peer_transport_pks.read().ok()?.get(&wire)?;
        Some(match sent {
            Some(peer_pk) => TransportKeys {
                local_sk: &self.transport_sk,
                peer_pk,
            },
            None => TransportKeys {
                local_sk: &self.legacy_transport_sk,
                peer_pk: crate::transport_kem_v1::transport_public_key_bytes(
                    &legacy_transport_sk(&wire),
                ),
            },
        })
    }

    pub(crate) fn clear_transport_hello_for_peer(&self, peer: &SessionPeer) {
        if let Ok(mut g) = self.dm_transport_hello_sent.write() {
            g.remove(peer);
        }
    }

    pub fn mark_seen_inbound(&self, id: &str, now_ms: i64) -> bool {
        if let Ok(mut g) = self.seen_inbound_ids.write() {
            if g.contains_key(id) {
                return false;
            }
            g.insert(id.to_string(), now_ms);
            if g.len() > SEEN_INBOUND_MAX {
                if let Some((old, _)) = g
                    .iter()
                    .min_by_key(|(_, t)| *t)
                    .map(|(k, v)| (k.clone(), *v))
                {
                    g.remove(&old);
                }
            }
            return true;
        }
        false
    }

    /// It could not be saved, so it counts as new when it is sent again.
    pub fn forget_seen_inbound(&self, id: &str) {
        if let Ok(mut g) = self.seen_inbound_ids.write() {
            g.remove(id);
        }
    }

    pub fn emit_chat_ready_once(&self, peer: &SessionPeer) -> bool {
        self.chat_ready_emitted
            .write()
            .ok()
            .is_some_and(|mut g| g.insert(peer.clone()))
    }

    pub fn emit_identified_once(&self, peer: &SessionPeer) -> bool {
        self.identified_emitted
            .write()
            .ok()
            .is_some_and(|mut g| g.insert(peer.clone()))
    }

    pub(crate) fn transport_hello_already_sent(&self, peer: &SessionPeer) -> bool {
        self.dm_transport_hello_sent
            .read()
            .ok()
            .is_some_and(|g| g.contains(peer))
    }

    pub(crate) fn mark_transport_hello_sent(&self, peer: &SessionPeer) {
        if let Ok(mut g) = self.dm_transport_hello_sent.write() {
            g.insert(peer.clone());
        }
    }

    pub(crate) fn finalize_outbound_ack(&self, message_id: &str) {
        let id = message_id.trim();
        if id.is_empty() {
            return;
        }
        if let Ok(mut g) = self.outbox.write() {
            g.remove(id);
        }
        if let Ok(mut g) = self.outbound_ack_pending_poll.write() {
            g.insert(id.to_string());
        }
    }

    pub(crate) fn mark_outbox_sent(&self, message_id: &str, now_ms: i64) -> bool {
        let Ok(mut g) = self.outbox.write() else {
            return false;
        };
        if let Some(p) = g.get_mut(message_id) {
            let first = !p.on_wire;
            p.on_wire = true;
            if first {
                p.first_on_wire_ms = now_ms;
            }
            p.last_send_ms = now_ms;
            return first;
        }
        false
    }

    pub(crate) fn mark_outbox_send_failed(&self, message_id: &str, now_ms: i64) {
        if let Ok(mut g) = self.outbox.write() {
            if let Some(p) = g.get_mut(message_id) {
                p.on_wire = false;
                p.first_on_wire_ms = 0;
                p.last_send_ms = now_ms;
            }
        }
    }

    pub(crate) fn outbox_due_for_resend(&self, now_ms: i64) -> Vec<PendingOutbound> {
        self.outbox
            .read()
            .ok()
            .map(|g| {
                g.values()
                    .filter(|p| {
                        !p.on_wire
                            || now_ms.saturating_sub(p.last_send_ms)
                                >= super::types::OUTBOX_RESEND_INTERVAL_MS
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn is_delivery_ack_sent(&self, inbound_id: &str) -> bool {
        self.delivery_ack_sent
            .read()
            .ok()
            .is_some_and(|g| g.contains(inbound_id))
    }

    pub(crate) fn mark_delivery_ack_sent(&self, inbound_id: &str) {
        if let Ok(mut g) = self.delivery_ack_sent.write() {
            if g.len() >= MAX_ACK_DEDUPE_SET && !g.contains(inbound_id) {
                if let Some(old) = g.iter().next().cloned() {
                    g.remove(&old);
                }
            }
            g.insert(inbound_id.to_string());
        }
        self.clear_delivery_ack_upkeep_attempt(inbound_id);
    }

    pub(crate) fn clear_delivery_ack_sent(&self, inbound_id: &str) {
        if let Ok(mut g) = self.delivery_ack_sent.write() {
            g.remove(inbound_id);
        }
    }

    pub(crate) fn enqueue_delivery_ack(
        &self,
        peer: &SessionPeer,
        inbound_id: &str,
        recipient_signing: &str,
        received_at_ms: i64,
    ) {
        let id = inbound_id.trim().to_string();
        if id.is_empty() {
            return;
        }
        if let Ok(mut q) = self.pending_delivery_acks.write() {
            if q.iter().any(|p| p.inbound_id == id) {
                return;
            }
            if q.len() >= 512 {
                q.pop_front();
            }
            q.push_back(PendingDeliveryAck {
                peer: peer.clone(),
                inbound_id: id,
                recipient_public_key_hex: recipient_signing.trim().to_string(),
                received_at_ms,
            });
        }
    }

    pub(crate) fn dequeue_delivery_ack(&self, inbound_id: &str) {
        if let Ok(mut q) = self.pending_delivery_acks.write() {
            q.retain(|p| p.inbound_id != inbound_id);
        }
    }

    pub(crate) fn delivery_acks_due_for_upkeep(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> Vec<PendingDeliveryAck> {
        let attempts = self
            .delivery_ack_upkeep_attempt_ms
            .read()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        self.pending_delivery_acks
            .read()
            .ok()
            .map(|q| {
                q.iter()
                    .filter(|p| {
                        attempts
                            .get(&p.inbound_id)
                            .map(|t| {
                                now_ms.saturating_sub(*t)
                                    >= super::types::OUTBOX_RESEND_INTERVAL_MS
                            })
                            .unwrap_or(true)
                    })
                    .take(limit)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn note_delivery_ack_upkeep_attempt(&self, inbound_id: &str, now_ms: i64) {
        let id = inbound_id.trim();
        if id.is_empty() {
            return;
        }
        if let Ok(mut g) = self.delivery_ack_upkeep_attempt_ms.write() {
            if g.len() >= MAX_ACK_DEDUPE_SET && !g.contains_key(id) {
                if let Some(old) = g.keys().next().cloned() {
                    g.remove(&old);
                }
            }
            g.insert(id.to_string(), now_ms);
        }
    }

    pub(crate) fn clear_delivery_ack_upkeep_attempt(&self, inbound_id: &str) {
        let id = inbound_id.trim();
        if id.is_empty() {
            return;
        }
        if let Ok(mut g) = self.delivery_ack_upkeep_attempt_ms.write() {
            g.remove(id);
        }
    }

    pub(crate) fn has_pending_read_ack(&self, inbound_id: &str) -> bool {
        self.pending_read_acks
            .read()
            .ok()
            .is_some_and(|q| q.iter().any(|p| p.inbound_id == inbound_id))
    }

    pub(crate) fn is_read_ack_confirmed(&self, inbound_id: &str) -> bool {
        self.read_ack_confirmed
            .read()
            .ok()
            .is_some_and(|g| g.contains(inbound_id))
    }

    pub(crate) fn mark_read_ack_confirmed(&self, inbound_id: &str) {
        if let Ok(mut g) = self.read_ack_confirmed.write() {
            if g.len() >= MAX_ACK_DEDUPE_SET && !g.contains(inbound_id) {
                if let Some(old) = g.iter().next().cloned() {
                    g.remove(&old);
                }
            }
            g.insert(inbound_id.to_string());
        }
        self.release_read_ack_wire_claim(inbound_id);
        if let Ok(mut q) = self.pending_read_acks.write() {
            q.retain(|p| p.inbound_id != inbound_id);
        }
    }

    pub(crate) fn try_claim_read_ack_wire_send(
        &self,
        peer: &SessionPeer,
        inbound_id: &str,
    ) -> bool {
        let id = inbound_id.trim();
        if id.is_empty() {
            return false;
        }
        if self.is_read_ack_confirmed(id) {
            return false;
        }
        if let Ok(g) = self.read_ack_wire_in_flight.read() {
            if g.contains(id) {
                return false;
            }
        }
        let Ok(mut inflight) = self.read_ack_wire_in_flight.write() else {
            return false;
        };
        if inflight.len() >= MAX_ACK_DEDUPE_SET && !inflight.contains(id) {
            if let Some(old) = inflight.iter().next().cloned() {
                inflight.remove(&old);
            }
        }
        if !inflight.insert(id.to_string()) {
            return false;
        }
        let Ok(mut q) = self.pending_read_acks.write() else {
            inflight.remove(id);
            return false;
        };
        if !q.iter().any(|p| p.inbound_id == id) {
            if q.len() >= 512 {
                q.pop_front();
            }
            q.push_back(PendingReadAck {
                peer: peer.clone(),
                inbound_id: id.to_string(),
                recipient_public_key_hex: peer.clone(),
                last_send_ms: 0,
            });
        }
        true
    }

    pub(crate) fn release_read_ack_wire_claim(&self, inbound_id: &str) {
        let id = inbound_id.trim();
        if id.is_empty() {
            return;
        }
        if let Ok(mut g) = self.read_ack_wire_in_flight.write() {
            g.remove(id);
        }
    }

    pub(crate) fn mark_read_ack_wire_sent(&self, inbound_id: &str) {
        self.release_read_ack_wire_claim(inbound_id);
        if let Ok(mut q) = self.pending_read_acks.write() {
            let now = chrono_now_ms();
            for item in q.iter_mut() {
                if item.inbound_id == inbound_id {
                    item.last_send_ms = now;
                }
            }
        }
    }

    pub(crate) fn enqueue_read_ack_backlog(&self, peer: &SessionPeer, inbound_id: &str) -> bool {
        let id = inbound_id.trim().to_string();
        if id.is_empty() {
            return false;
        }
        if let Ok(mut s) = self.read_ack_confirmed.write() {
            s.remove(&id);
        }
        let Ok(mut q) = self.pending_read_acks.write() else {
            return false;
        };
        if q.iter().any(|p| p.inbound_id == id) {
            return false;
        }
        if q.len() >= 512 {
            q.pop_front();
        }
        q.push_back(PendingReadAck {
            peer: peer.clone(),
            inbound_id: id,
            recipient_public_key_hex: peer.clone(),
            last_send_ms: 0,
        });
        true
    }

    pub(crate) fn has_pending_read_acks_for(&self, peer: &SessionPeer) -> bool {
        self.pending_read_acks
            .read()
            .ok()
            .is_some_and(|q| q.iter().any(|p| &p.peer == peer))
    }

    pub(crate) fn pending_read_ack_len(&self) -> usize {
        self.pending_read_acks
            .read()
            .ok()
            .map(|q| q.len())
            .unwrap_or(0)
    }

    pub(crate) fn read_acks_due_for_upkeep(&self, now_ms: i64, limit: usize) -> Vec<PendingReadAck> {
        self.pending_read_acks
            .read()
            .ok()
            .map(|q| {
                q.iter()
                    .filter(|p| {
                        p.last_send_ms == 0
                            || now_ms.saturating_sub(p.last_send_ms)
                                >= super::types::OUTBOX_RESEND_INTERVAL_MS
                    })
                    .take(limit)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn has_pending_played_ack(&self, inbound_id: &str) -> bool {
        self.pending_played_acks
            .read()
            .ok()
            .is_some_and(|q| q.iter().any(|p| p.inbound_id == inbound_id))
    }

    pub(crate) fn is_played_ack_confirmed(&self, inbound_id: &str) -> bool {
        self.played_ack_confirmed
            .read()
            .ok()
            .is_some_and(|g| g.contains(inbound_id))
    }

    pub(crate) fn mark_played_ack_confirmed(&self, inbound_id: &str) {
        if let Ok(mut g) = self.played_ack_confirmed.write() {
            if g.len() >= MAX_ACK_DEDUPE_SET && !g.contains(inbound_id) {
                if let Some(old) = g.iter().next().cloned() {
                    g.remove(&old);
                }
            }
            g.insert(inbound_id.to_string());
        }
        self.release_played_ack_wire_claim(inbound_id);
        if let Ok(mut q) = self.pending_played_acks.write() {
            q.retain(|p| p.inbound_id != inbound_id);
        }
    }

    pub(crate) fn try_claim_played_ack_wire_send(
        &self,
        peer: &SessionPeer,
        inbound_id: &str,
    ) -> bool {
        let id = inbound_id.trim();
        if id.is_empty() {
            return false;
        }
        if self.is_played_ack_confirmed(id) {
            return false;
        }
        if let Ok(g) = self.played_ack_wire_in_flight.read() {
            if g.contains(id) {
                return false;
            }
        }
        let Ok(mut inflight) = self.played_ack_wire_in_flight.write() else {
            return false;
        };
        if inflight.len() >= MAX_ACK_DEDUPE_SET && !inflight.contains(id) {
            if let Some(old) = inflight.iter().next().cloned() {
                inflight.remove(&old);
            }
        }
        if !inflight.insert(id.to_string()) {
            return false;
        }
        let Ok(mut q) = self.pending_played_acks.write() else {
            inflight.remove(id);
            return false;
        };
        if !q.iter().any(|p| p.inbound_id == id) {
            if q.len() >= 512 {
                q.pop_front();
            }
            q.push_back(PendingReadAck {
                peer: peer.clone(),
                inbound_id: id.to_string(),
                recipient_public_key_hex: peer.clone(),
                last_send_ms: 0,
            });
        }
        true
    }

    pub(crate) fn release_played_ack_wire_claim(&self, inbound_id: &str) {
        let id = inbound_id.trim();
        if id.is_empty() {
            return;
        }
        if let Ok(mut g) = self.played_ack_wire_in_flight.write() {
            g.remove(id);
        }
    }

    pub(crate) fn mark_played_ack_wire_sent(&self, inbound_id: &str) {
        self.release_played_ack_wire_claim(inbound_id);
        if let Ok(mut q) = self.pending_played_acks.write() {
            let now = chrono_now_ms();
            for item in q.iter_mut() {
                if item.inbound_id == inbound_id {
                    item.last_send_ms = now;
                }
            }
        }
    }

    pub(crate) fn played_acks_due_for_upkeep(&self, now_ms: i64, limit: usize) -> Vec<PendingReadAck> {
        self.pending_played_acks
            .read()
            .ok()
            .map(|q| {
                q.iter()
                    .filter(|p| {
                        p.last_send_ms == 0
                            || now_ms.saturating_sub(p.last_send_ms)
                                >= super::types::OUTBOX_RESEND_INTERVAL_MS
                    })
                    .take(limit)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn drain_pending_call_signals(&self, limit: usize) -> Vec<PendingCallSignal> {
        self.pending_call_signals
            .write()
            .ok()
            .map(|mut q| {
                let n = limit.min(q.len());
                q.drain(0..n).collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn requeue_pending_call_signal_front(&self, item: PendingCallSignal) {
        if let Ok(mut q) = self.pending_call_signals.write() {
            while q.len() >= MAX_PENDING_CALL_SIGNALS {
                q.pop_back();
            }
            q.push_front(item);
        }
    }

    pub(crate) fn call_media_register(
        &self,
        call_id: String,
        peer: SessionPeer,
        controls: crate::call_media::MediaControls,
        wire_in_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    ) {
        if let Ok(mut m) = self.call_media.lock() {
            if !m.contains_key(&call_id) && m.len() >= MAX_CALL_MEDIA_ENTRIES {
                // Evict an arbitrary stale entry so a real call can still register.
                if let Some(old) = m.keys().next().cloned() {
                    m.remove(&old);
                }
            }
            m.insert(
                call_id,
                CallMediaEntry {
                    peer,
                    controls,
                    wire_in_tx,
                },
            );
        }
    }

    pub(crate) fn call_media_wire_in_any(
        &self,
        peer: &SessionPeer,
    ) -> Option<tokio::sync::mpsc::Sender<Vec<u8>>> {
        self.call_media.lock().ok().and_then(|g| {
            g.values()
                .find(|e| &e.peer == peer)
                .map(|e| e.wire_in_tx.clone())
        })
    }

    pub(crate) fn call_video_register(
        &self,
        call_id: String,
        peer: SessionPeer,
        controls: crate::call_video::VideoControls,
        wire_in_tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    ) {
        if let Ok(mut m) = self.call_video.lock() {
            if !m.contains_key(&call_id) && m.len() >= MAX_CALL_MEDIA_ENTRIES {
                if let Some(old) = m.keys().next().cloned() {
                    m.remove(&old);
                }
            }
            m.insert(
                call_id,
                CallVideoEntry {
                    peer,
                    controls,
                    wire_in_tx,
                },
            );
        }
    }

    /// The peer has a new session: the pictures of its call go on over that.
    pub(crate) fn call_video_new_session(&self, peer: &SessionPeer) {
        if let Ok(m) = self.call_video.lock() {
            for call in m.values().filter(|c| c.peer == *peer) {
                call.controls.new_session.store(true, Ordering::Relaxed);
            }
        }
    }

    pub(crate) fn call_video_active(&self, call_id: &str) -> bool {
        self.call_video
            .lock()
            .ok()
            .is_some_and(|g| g.get(call_id).is_some_and(|e| !e.controls.is_stopped()))
    }

    pub(crate) fn call_video_wire_in_any(
        &self,
        peer: &SessionPeer,
    ) -> Option<tokio::sync::mpsc::Sender<Vec<u8>>> {
        self.call_video.lock().ok().and_then(|g| {
            g.values()
                .find(|e| &e.peer == peer)
                .map(|e| e.wire_in_tx.clone())
        })
    }
}

pub(crate) fn chrono_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod bound_tests {
    use super::*;
    use crate::create_keystore_v1;
    use serde_json::json;

    fn test_session() -> SessionState {
        let (_ks, id) = create_keystore_v1("pw", None).unwrap();
        SessionState::new(id, &[], None).unwrap()
    }

    fn outbound(id: &str, created_at_ms: i64) -> PendingOutbound {
        PendingOutbound {
            message_id: id.to_string(),
            peer: "aa".repeat(32),
            recipient_public_key_hex: "aa".repeat(32),
            text: "x".into(),
            msg_kind: "text".into(),
            attachment_offer: None,
            voice_opus: None,
            duration_ms: None,
            created_at_ms,
            last_send_ms: 0,
            first_on_wire_ms: 0,
            on_wire: false,
        }
    }

    fn call_key(from: &SessionState, to: &SessionState) -> [u8; 32] {
        let (local, peer) = (from.identity.identity_wire(), to.identity.identity_wire());
        let keys = from.transport_keys(&peer).expect("handshake done");
        crate::call_media_key::derive_call_media_keys_from_transport(
            keys.local_sk,
            &keys.peer_pk,
            &local,
            &peer,
            "call-1",
        )
        .unwrap()
        .frame_key
    }

    fn handshake(a: &SessionState, b: &SessionState, new_app: bool) {
        for (me, other) in [(a, b), (b, a)] {
            let wire = session_peer_from_identity_wire(&other.identity.identity_wire()).unwrap();
            me.store_peer_transport_pk(&wire, new_app.then(|| other.transport_pk()));
        }
    }

    #[test]
    fn call_keys_agree_and_change_with_every_start() {
        let (a, b) = (test_session(), test_session());
        assert!(a.transport_keys(&b.identity.identity_wire()).is_none());
        handshake(&a, &b, true);
        let key = call_key(&a, &b);
        assert_eq!(key, call_key(&b, &a));

        let restarted = SessionState::new(b.identity.clone(), &[], None).unwrap();
        handshake(&a, &restarted, true);
        assert_ne!(key, call_key(&a, &restarted));

        // An older app still gets matching keys.
        handshake(&a, &b, false);
        assert_eq!(call_key(&a, &b), call_key(&b, &a));
        assert_ne!(key, call_key(&a, &b));
    }

    #[test]
    fn outbox_evicts_oldest_when_full() {
        let s = test_session();
        for i in 0..MAX_PENDING_OUTBOX {
            s.track_outbound(outbound(&format!("m{i}"), i as i64));
        }
        assert_eq!(s.outbox.read().unwrap().len(), MAX_PENDING_OUTBOX);
        s.track_outbound(outbound("newest", 9_999_999));
        let g = s.outbox.read().unwrap();
        assert_eq!(g.len(), MAX_PENDING_OUTBOX);
        assert!(!g.contains_key("m0"));
        assert!(g.contains_key("newest"));
    }

    fn call_signal(kind: CallSigKind, call_id: &str, peer: &str, at: i64) -> PendingCallSignal {
        PendingCallSignal {
            call_id: call_id.into(),
            signal_id: "s".into(),
            signal_kind: kind,
            payload: json!({}),
            peer: peer.into(),
            recipient_public_key_hex: peer.into(),
            created_at_ms: at,
        }
    }

    #[test]
    fn hangup_without_a_connection_is_tried_again_while_the_peer_may_ring() {
        let _lock = crate::call_state::lock_call_state_tests();
        let (s, peer) = (test_session(), "ce".repeat(32));
        s.enqueue_pending_call_signal(call_signal(CallSigKind::Invite, "over", &peer, 1_000));
        s.enqueue_pending_call_signal(call_signal(CallSigKind::VideoOff, "over", &peer, 1_000));
        assert!(s.waiting_call_signals(1_000, |_| false).is_empty(), "nobody dials that call");
        s.enqueue_pending_call_signal(call_signal(CallSigKind::Hangup, "over", &peer, 1_000));
        let found = s.waiting_call_signals(2_000, |_| false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].signal_kind, CallSigKind::Hangup);
        let other = "cd".repeat(32);
        crate::call_state::apply_outbound_ex(&other, "next", CallSigKind::Invite, false).unwrap();
        s.enqueue_pending_call_signal(call_signal(CallSigKind::Invite, "next", &other, 2_000));
        let found = s.waiting_call_signals(2_000, |_| false);
        assert_eq!(found.len(), 2, "the call to somebody else doesn't wait behind the old one");
        crate::call_state::apply_outbound_ex(&other, "next", CallSigKind::Hangup, false).unwrap();
        assert!(s.waiting_call_signals(2_000, |_| true).is_empty(), "the session sends it");
        assert!(s.waiting_call_signals(2_000 + CALL_SIGNAL_RETRY_MS, |_| false).is_empty());
    }

    #[test]
    fn one_opening_at_a_time_for_each_contact() {
        let s = Arc::new(test_session());
        let (a, b) = ("aa".repeat(32), "bb".repeat(32));
        let first = s.begin_wan_opening(&a);
        assert!(first.is_some());
        assert!(s.begin_wan_opening(&a).is_none());
        assert!(s.begin_wan_opening(&b).is_some());
        assert!(s.is_wan_opening(&a) && !s.is_wan_opening(&b));
        drop(first);
        assert!(!s.is_wan_opening(&a));
        assert!(s.begin_wan_opening(&a).is_some());
    }

    #[tokio::test]
    async fn waiting_call_signals_keep_their_order() {
        let s = Arc::new(test_session());
        let peer = "cf".repeat(32);
        for kind in [CallSigKind::Invite, CallSigKind::Hangup] {
            s.enqueue_pending_call_signal(call_signal(kind, "c", &peer, 1));
        }
        super::super::outbox_acks::flush_pending_call_signals(
            Arc::clone(&s),
            Default::default(),
            vec![],
            None,
        )
        .await;
        let kinds: Vec<_> =
            s.drain_pending_call_signals(9).into_iter().map(|c| c.signal_kind).collect();
        assert_eq!(kinds, [CallSigKind::Invite, CallSigKind::Hangup]);
    }

    #[test]
    fn invitation_goes_out_again_while_it_rings_and_its_connection_is_gone() {
        let _lock = crate::call_state::lock_call_state_tests();
        let (s, peer) = (test_session(), "cd".repeat(32));
        let invite = |call_id: &str| PendingCallSignal {
            call_id: call_id.into(),
            signal_id: "s".into(),
            signal_kind: CallSigKind::Invite,
            payload: json!({}),
            peer: peer.clone(),
            recipient_public_key_hex: peer.clone(),
            created_at_ms: 1,
        };
        let dial = |kind| crate::call_state::apply_outbound_ex(&peer, "lost-1", kind, false).unwrap();
        dial(CallSigKind::Invite);
        let old = |_: &SessionPeer| Some(Duration::from_secs(60));
        let new = |_: &SessionPeer| Some(Duration::ZERO);
        s.note_call_signal_sent(invite("lost-1"));
        assert!(s.take_lost_call_signal(old).is_none());
        assert_eq!(s.take_lost_call_signal(|_| None).unwrap().call_id, "lost-1");
        assert!(s.take_lost_call_signal(|_| None).is_none(), "once for each connection");
        s.note_call_signal_sent(invite("lost-1"));
        std::thread::sleep(Duration::from_millis(2));
        assert!(s.take_lost_call_signal(new).is_some(), "another session took its place");
        s.note_call_signal_sent(invite("lost-1"));
        dial(CallSigKind::Hangup);
        assert!(s.take_lost_call_signal(|_| None).is_none(), "the call is over");
        s.note_call_signal_sent(call_signal(CallSigKind::Hangup, "lost-1", &peer, 1));
        assert!(s.take_lost_call_signal(old).is_none());
        assert!(s.take_lost_call_signal(|_| None).is_some(), "the peer may still ring");
    }

    #[test]
    fn pending_call_signals_drop_oldest_when_full() {
        let s = test_session();
        for i in 0..(MAX_PENDING_CALL_SIGNALS + 3) {
            s.enqueue_pending_call_signal(PendingCallSignal {
                call_id: format!("c{i}"),
                signal_id: format!("s{i}"),
                signal_kind: CallSigKind::Invite,
                payload: json!({}),
                peer: "bb".repeat(32),
                recipient_public_key_hex: "bb".repeat(32),
                created_at_ms: i as i64,
            });
        }
        let g = s.pending_call_signals.read().unwrap();
        assert_eq!(g.len(), MAX_PENDING_CALL_SIGNALS);
        assert_eq!(g.front().unwrap().call_id, "c3");
    }

    #[test]
    fn read_acks_due_respects_resend_interval() {
        let s = test_session();
        let peer = "cc".repeat(32);
        assert!(s.enqueue_read_ack_backlog(&peer, "msg-1"));
        // Pin last_send_ms so the due check is not racing the wall clock.
        if let Ok(mut q) = s.pending_read_acks.write() {
            q[0].last_send_ms = 1_000;
        }
        assert!(s.read_acks_due_for_upkeep(1_000, 8).is_empty());
        assert_eq!(
            s.read_acks_due_for_upkeep(
                1_000 + crate::connect::types::OUTBOX_RESEND_INTERVAL_MS,
                8
            )
            .len(),
            1
        );
    }

    #[test]
    fn read_ack_wire_claim_blocks_concurrent_send() {
        let s = test_session();
        let peer = "dd".repeat(32);
        assert!(s.try_claim_read_ack_wire_send(&peer, "msg-x"));
        assert!(!s.try_claim_read_ack_wire_send(&peer, "msg-x"));
        s.release_read_ack_wire_claim("msg-x");
        assert!(s.try_claim_read_ack_wire_send(&peer, "msg-x"));
        s.mark_read_ack_wire_sent("msg-x");
        assert!(s.try_claim_read_ack_wire_send(&peer, "msg-x"));
    }

    #[test]
    fn delivery_ack_upkeep_respects_resend_interval() {
        let s = test_session();
        let peer = "ee".repeat(32);
        s.enqueue_delivery_ack(&peer, "in-1", &peer, 100);
        let t0 = 50_000i64;
        assert_eq!(s.delivery_acks_due_for_upkeep(t0, 8).len(), 1);
        s.note_delivery_ack_upkeep_attempt("in-1", t0);
        assert!(s.delivery_acks_due_for_upkeep(t0, 8).is_empty());
        assert_eq!(
            s.delivery_acks_due_for_upkeep(
                t0 + crate::connect::types::OUTBOX_RESEND_INTERVAL_MS,
                8,
            )
            .len(),
            1
        );
    }

    #[test]
    fn seen_inbound_ids_bounded_under_flood() {
        let s = test_session();
        for i in 0..(SEEN_INBOUND_MAX + 500) {
            s.mark_seen_inbound(&format!("id-{i}"), i as i64);
        }
        assert!(s.seen_inbound_ids.read().unwrap().len() <= SEEN_INBOUND_MAX);
    }

    #[test]
    fn delivery_ack_upkeep_attempt_map_bounded() {
        let s = test_session();
        for i in 0..(MAX_ACK_DEDUPE_SET + 200) {
            s.note_delivery_ack_upkeep_attempt(&format!("up-{i}"), i as i64);
        }
        assert!(s
            .delivery_ack_upkeep_attempt_ms
            .read()
            .unwrap()
            .len()
            <= MAX_ACK_DEDUPE_SET);
    }

    #[test]
    fn requeue_call_signal_respects_cap() {
        let s = test_session();
        for i in 0..MAX_PENDING_CALL_SIGNALS {
            s.enqueue_pending_call_signal(PendingCallSignal {
                call_id: format!("c{i}"),
                signal_id: format!("s{i}"),
                signal_kind: CallSigKind::Invite,
                payload: json!({}),
                peer: "bb".repeat(32),
                recipient_public_key_hex: "bb".repeat(32),
                created_at_ms: i as i64,
            });
        }
        s.requeue_pending_call_signal_front(PendingCallSignal {
            call_id: "retry".into(),
            signal_id: "rs".into(),
            signal_kind: CallSigKind::Hangup,
            payload: json!({}),
            peer: "bb".repeat(32),
            recipient_public_key_hex: "bb".repeat(32),
            created_at_ms: 99,
        });
        let g = s.pending_call_signals.read().unwrap();
        assert_eq!(g.len(), MAX_PENDING_CALL_SIGNALS);
        assert_eq!(g.front().unwrap().call_id, "retry");
    }
}
