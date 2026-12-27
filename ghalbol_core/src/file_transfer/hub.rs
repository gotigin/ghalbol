//! Runs the transfers: reaches the other device, picks the way each piece goes, and starts and
//! stops the exchanges.
//!
//! Order of the ways: a direct path over the internet or the connect session on the same network,
//! then the connect session through our server, up to [`SERVER_MAX_BYTES`] and not during a call.
//! The way may change at any moment; an exchange notices only that pieces are missing.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use tokio::sync::{Notify, mpsc, watch};
use tokio::task::AbortHandle;

use super::server_max_bytes;
use super::exchange::{self, Stopped, Way};
use super::list::{self, Entry, State};
use super::live::{Live, LiveSay, LiveView};
use super::pace::Limits;
use super::wire::{Key, Say};
use crate::call_direct::Offer;
use crate::connect::channel_mux::CHANNEL_ATTACH;
use crate::connect::peer_session::{PeerSessionRegistry, queue_mux_for_peer};
use crate::connect::session::SessionState;
use crate::connect::types::{GossipChatEvent, SessionPeer, session_peer_from_identity_wire};
use crate::local_media::{self, Download};
use crate::p2p::native_log;
use crate::storage::StorageConfig;

/// Pieces under way at most. Through the server it must stay well below the number of messages it
/// holds for a slow receiver, because it closes the way when there are more.
const MOST_DIRECT: usize = 512;
const MOST_SAME_NETWORK: usize = 64;
const MOST_SERVER: usize = 24;
/// Messages that may wait for one exchange. More than can be under way on a connect session.
const LANE: usize = 128;
/// Files received from one person at the same time; the others wait for their turn.
const MOST_AT_ONCE: usize = 2;
/// Small files with one person at the same time, in either direction. They are held in memory.
const MOST_SMALL: usize = 4;
const TICK: Duration = Duration::from_secs(1);
/// Connected devices find a direct path within this time, or not at all.
pub(super) const FIND_WAY: Duration = Duration::from_secs(10);
/// Without any way for this long, an exchange ends and waits for the next one.
const NO_WAY: Duration = Duration::from_secs(5);
/// How often a waiting file is mentioned to the other side.
const READY_AGAIN: Duration = Duration::from_secs(30);
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(300);
/// Reaching the other device may take this long, as it looks for connections every few seconds.
const REACH_LIMIT: Duration = Duration::from_secs(40);
/// The side that does not lead gives the other one this much time, so that two ways do not cross.
const LET_LEAD: Duration = Duration::from_secs(6);

/// A new session gets this long to settle before its opening is given up.
const SETTLE: Duration = Duration::from_secs(1);

/// The device stays awake this long after the last piece, enough to get through again once.
#[cfg(target_os = "android")]
const STAY_AWAKE: Duration = Duration::from_secs(60);

/// How a transfer stands, for the chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    pub(crate) bytes: u64,
    /// The two devices are exchanging it now.
    pub(crate) moving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Direct,
    SameNetwork,
    Server,
}

/// What the app gives the hub to reach other devices.
pub(crate) struct Worker {
    pub(crate) registry: Arc<PeerSessionRegistry>,
    pub(crate) identity: crate::DecryptedIdentity,
    pub(crate) events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
    pub(crate) runtime: tokio::runtime::Handle,
}

pub(crate) struct Hub {
    /// The session holds the hub.
    session: Weak<SessionState>,
    pub(super) worker: Worker,
    pub(super) app_namespace: String,
    peers: Mutex<HashMap<SessionPeer, Arc<Peer>>>,
    progress: Mutex<HashMap<String, Progress>>,
    /// When the chat last showed how far a file is.
    shown_at: Mutex<Option<Instant>>,
}

pub(super) struct Peer {
    pub(super) wire: SessionPeer,
    lanes: Mutex<HashMap<Key, Lane>>,
    direct: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    offered: watch::Sender<Option<Offer>>,
    wake: Notify,
    running: Mutex<bool>,
    /// A file waits or moves between us, as of the last look of [`Hub::keep`].
    has_files: AtomicBool,
    /// A path is looked for until then, for a small file of ours or because the other device asked.
    look_until: Mutex<Option<Instant>>,
    /// When a part of a file last moved.
    moved_at: Mutex<Option<Instant>>,
    live: Mutex<Live>,
}

struct Lane {
    /// Ends by itself when there is no way; the mailbox has the file too.
    small: bool,
    say: mpsc::Sender<Say>,
    task: AbortHandle,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Peer {
    fn new(wire: SessionPeer) -> Self {
        Self {
            wire,
            lanes: Mutex::default(),
            direct: Mutex::default(),
            offered: watch::Sender::new(None),
            wake: Notify::new(),
            running: Mutex::new(false),
            has_files: AtomicBool::new(false),
            look_until: Mutex::default(),
            moved_at: Mutex::default(),
            live: Mutex::default(),
        }
    }

    pub(super) fn moved(&self) {
        *locked(&self.moved_at) = Some(Instant::now());
    }

    /// Whether a file moves, or stopped so recently that it may go on at once.
    #[cfg(target_os = "android")]
    fn moves(&self) -> bool {
        locked(&self.moved_at).is_some_and(|at| at.elapsed() < STAY_AWAKE)
    }

    pub(super) fn set_direct(&self, way: Option<mpsc::Sender<Vec<u8>>>) {
        *locked(&self.direct) = way;
    }

    fn direct(&self) -> Option<mpsc::Sender<Vec<u8>>> {
        locked(&self.direct).clone().filter(|way| !way.is_closed())
    }

    pub(super) fn offered(&self) -> Option<Offer> {
        self.offered.borrow().clone()
    }

    pub(super) fn offered_attempt(&self) -> u32 {
        self.offered.borrow().as_ref().map_or(0, |o| o.attempt)
    }
}

impl Hub {
    pub(crate) fn new(session: &Arc<SessionState>, worker: Worker) -> Option<Arc<Self>> {
        Some(Arc::new(Self {
            session: Arc::downgrade(session),
            worker,
            app_namespace: session.app_namespace.clone()?,
            peers: Mutex::default(),
            progress: Mutex::default(),
            shown_at: Mutex::default(),
        }))
    }

    fn cfg(&self) -> StorageConfig {
        crate::app_paths::storage_config_for_namespace(&self.app_namespace)
    }

    pub(super) fn peer(&self, wire: &str) -> Option<Arc<Peer>> {
        let wire = session_peer_from_identity_wire(wire).ok()?;
        let mut peers = locked(&self.peers);
        Some(Arc::clone(peers.entry(wire.clone()).or_insert_with(|| Arc::new(Peer::new(wire)))))
    }

    pub(crate) fn progress(&self, id: &str) -> Progress {
        locked(&self.progress).get(id).copied().unwrap_or_default()
    }

    fn note(&self, id: &str, change: impl FnOnce(&mut Progress)) {
        change(locked(&self.progress).entry(id.to_string()).or_default());
    }

    // --- what the person or the chat asks for ---

    /// Go on with everything that waits, after a start of the app.
    pub(crate) fn resume_all(self: &Arc<Self>) {
        let entries = list::all(&self.cfg()).unwrap_or_default();
        for given_up in entries.iter().filter(|e| e.incoming && matches!(e.state, State::Cancelled | State::Gone)) {
            // It was still being written when it was removed.
            local_media::discard_download(&self.cfg(), &given_up.path);
        }
        let waiting: HashSet<String> = entries
            .into_iter()
            .filter(|e| e.state == State::Waiting)
            .map(|e| e.peer)
            .collect();
        for peer in waiting {
            self.wake(&peer);
        }
    }

    /// A transfer with `peer` was added or its state has changed.
    pub(crate) fn wake(self: &Arc<Self>, peer: &str) {
        let Some(peer) = self.peer(peer) else {
            return;
        };
        peer.wake.notify_one();
        let mut running = locked(&peer.running);
        if !*running {
            *running = true;
            let (hub, peer) = (Arc::clone(self), Arc::clone(&peer));
            self.worker.runtime.spawn(async move { hub.keep(peer).await });
        }
    }

    /// Stop a transfer and tell the other side. The new state is already in the list.
    pub(crate) fn stop(self: &Arc<Self>, entry: &Entry, say: Say) {
        let Some(peer) = self.peer(&entry.peer) else {
            return;
        };
        if let Some(lane) = locked(&peer.lanes).remove(&entry.key()) {
            lane.task.abort();
        }
        self.note(&entry.id, |p| p.moving = false);
        let _ = self.send_on_session(&peer, say.pack(entry.key()));
    }

    /// The person continues `entry`. The other side only asks for a file again when it hears of it.
    pub(crate) fn go_on(self: &Arc<Self>, entry: &Entry) {
        if let Some(peer) = self.peer(&entry.peer).filter(|_| !entry.incoming) {
            let _ = self.send_on_session(&peer, Say::Ready.pack(entry.key()));
        }
        self.wake(&entry.peer);
    }

    /// End everything with a person who was just blocked. To them it looks as if we were offline.
    pub(crate) fn cut_off(&self, peer: &str) {
        let Some(peer) = self.peer(peer) else {
            return;
        };
        for (_, lane) in locked(&peer.lanes).drain() {
            lane.task.abort();
        }
        peer.set_direct(None);
        locked(&peer.live).forget();
        super::live::changed();
        for entry in list::all(&self.cfg()).unwrap_or_default().iter().filter(|e| e.is_with(&peer.wire)) {
            self.note(&entry.id, |p| p.moving = false);
            self.show(entry);
        }
    }

    // --- "Live" ---

    /// The person turns it on, or agrees to it.
    pub(crate) fn start_live(self: &Arc<Self>, peer: &str) -> Result<(), String> {
        let peer = self.peer(peer).ok_or("invalid key")?;
        if !self.live_with(&peer) {
            return Err("Live is only for your contacts".into());
        }
        if !self.may_show_address(&peer) && self.route(&peer) != Some(Route::SameNetwork) {
            return Err("Live is not possible while your address is hidden.".into());
        }
        locked(&peer.live).turn_on(Instant::now());
        // They have to hear of it before the path is looked for.
        self.say_live(&peer, &LiveSay::On);
        self.wake(&peer.wire);
        Ok(())
    }

    pub(crate) fn end_live(&self, peer: &str) {
        let Some(peer) = self.peer(peer) else {
            return;
        };
        if locked(&peer.live).turn_off(Instant::now()) {
            self.say_live(&peer, &LiveSay::Off);
        }
    }

    pub(crate) fn live_peers(&self) -> Vec<(SessionPeer, LiveView)> {
        let peers: Vec<_> = locked(&self.peers).values().cloned().collect();
        peers.into_iter().map(|p| (p.wire.clone(), self.live_view_of(&p))).collect()
    }

    pub(crate) fn live_view(&self, peer: &str) -> LiveView {
        self.peer(peer).map(|p| self.live_view_of(&p)).unwrap_or_default()
    }

    fn live_view_of(&self, peer: &Peer) -> LiveView {
        locked(&peer.live).view(Instant::now(), self.private_way(peer))
    }

    /// Words and voice, only while both have it on, and only on a direct way: never through our
    /// server, also not sealed.
    pub(crate) fn send_live(&self, peer: &str, said: &LiveSay) -> bool {
        let Some(peer) = self.peer(peer) else {
            return false;
        };
        if !self.live_view_of(&peer).is_on() || !self.live_with(&peer) {
            return false;
        }
        self.say_private(&peer, said)
    }

    fn live_with(&self, peer: &Peer) -> bool {
        let contact = crate::contacts_v1::find_by_public_key(&self.app_namespace, &peer.wire);
        matches!(contact, Ok(Some(c)) if c.is_known && !c.is_blocked)
    }

    fn private_way(&self, peer: &Peer) -> bool {
        matches!(self.route(peer), Some(Route::Direct | Route::SameNetwork))
    }

    fn say_private(&self, peer: &Peer, said: &LiveSay) -> bool {
        let message = Say::Live(said.pack()).pack(Key::NONE);
        if let Some(way) = peer.direct() {
            // A full way is a slow one: the next words hold these too.
            return way.try_send(message).is_ok();
        }
        self.private_way(peer) && self.send_on_session(peer, message).is_ok()
    }

    /// Whether it is on may also travel sealed through our server, which connects the devices first.
    fn say_live(&self, peer: &Peer, said: &LiveSay) {
        if !self.say_private(peer, said) {
            let _ = self.send_on_session(peer, Say::Live(said.pack()).pack(Key::NONE));
        }
    }

    fn on_live(&self, peer: &Peer, said: &[u8]) {
        let Some(said) = LiveSay::unpack(said) else {
            return;
        };
        if said == LiveSay::On && !self.live_with(peer) {
            return;
        }
        let before = self.live_view_of(peer);
        let voice = locked(&peer.live).heard(said, Instant::now());
        if let Some(packet) = voice {
            // Both pressed at the same moment: one of the two lets the other speak.
            if !self.leads(peer) {
                crate::live_voice::stop_talking();
            }
            crate::live_voice::play(&packet);
        }
        if self.live_view_of(peer) != before {
            super::live::changed();
        }
    }

    /// Called every second while `peer` matters. Whether "Live" needs a way to it.
    fn keep_live(&self, peer: &Peer) -> bool {
        let way = self.private_way(peer);
        let (on, ended) = {
            let mut live = locked(&peer.live);
            let ended = live.tick(Instant::now(), way, self.route(peer).is_some());
            (live.is_mine(), ended)
        };
        if on {
            peer.moved();
            self.say_live(peer, &LiveSay::On);
        }
        if let Some(why) = ended {
            native_log::info("live", format!("ended: {why:?}"));
            self.say_live(peer, &LiveSay::Off);
            super::live::changed();
        }
        on
    }

    // --- ways ---

    pub(super) fn may_show_address(&self, peer: &Peer) -> bool {
        crate::address_privacy::may_show_to(Some(&self.app_namespace), &peer.wire)
    }

    /// Whether there is a reason to exchange addresses: a file, or "Live" that both people have
    /// turned on. An invitation is none.
    pub(super) fn wants_path(&self, peer: &Peer) -> bool {
        let now = Instant::now();
        peer.has_files.load(Ordering::Relaxed)
            || locked(&peer.look_until).is_some_and(|until| now < until)
            || locked(&peer.live).is_agreed(now)
    }

    /// Look for a direct path although no transfer is under way yet.
    pub(super) fn look_for_path(self: &Arc<Self>, peer: &Peer) {
        *locked(&peer.look_until) = Some(Instant::now() + FIND_WAY);
        self.wake(&peer.wire);
    }

    pub(super) fn has_session(&self, peer: &Peer) -> bool {
        self.worker.registry.writer_open(&peer.wire)
    }

    /// Exactly one of the two devices leads where only one may.
    pub(super) fn leads(&self, peer: &Peer) -> bool {
        crate::call_media::local_is_a(&self.worker.identity.identity_wire(), &peer.wire)
    }

    pub(super) fn send_on_session(&self, peer: &Peer, message: Vec<u8>) -> Result<(), String> {
        queue_mux_for_peer(&self.worker.registry.writers, &peer.wire, CHANNEL_ATTACH, message)
    }

    pub(super) fn route(&self, peer: &Peer) -> Option<Route> {
        if peer.direct().is_some() {
            return Some(Route::Direct);
        }
        if !self.has_session(peer) {
            return None;
        }
        let same_network = self.worker.registry.direct_peers().contains(&peer.wire);
        Some(if same_network { Route::SameNetwork } else { Route::Server })
    }

    /// The devices are connected, but only through our server, which is not for a file this large.
    pub(crate) fn needs_direct_way(&self, entry: &Entry) -> bool {
        entry.size > server_max_bytes(&entry.peer)
            && self.peer(&entry.peer).is_some_and(|peer| self.route(&peer) == Some(Route::Server))
    }

    /// How much of a file of `size` bytes may be under way now; `None`: nothing.
    pub(super) fn limits(&self, peer: &Peer, size: u64) -> Option<Limits> {
        if self.is_shut_out(peer) {
            return None;
        }
        let in_call = crate::p2p::call_active::snapshot().is_some();
        let most = match self.route(peer)? {
            Route::Direct => MOST_DIRECT,
            Route::SameNetwork => MOST_SAME_NETWORK,
            Route::Server if in_call || size > server_max_bytes(&peer.wire) => return None,
            Route::Server => MOST_SERVER,
        };
        Some(Limits { most, in_call })
    }

    /// Carry what one exchange says, each message on the best way at that moment.
    async fn carry(self: Arc<Self>, peer: Arc<Peer>, size: u64, mut messages: mpsc::Receiver<Vec<u8>>) {
        while let Some(mut message) = messages.recv().await {
            if self.is_shut_out(&peer) {
                continue;
            }
            if let Some(way) = peer.direct() {
                match way.send(message).await {
                    Ok(()) => continue,
                    Err(back) => message = back.0,
                }
            }
            // The direct path has just gone. A piece that may not go through the server is left
            // out; the other side asks for it again.
            let piece = matches!(Say::unpack(&message), Some((_, Say::Piece { .. })));
            if !piece || self.limits(&peer, size).is_some() {
                let _ = self.send_on_session(&peer, message);
            }
        }
    }

    pub(super) async fn until_no_way(&self, peer: &Peer) {
        let mut last = Instant::now();
        while last.elapsed() < NO_WAY {
            if self.route(peer).is_some() {
                last = Instant::now();
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    // --- messages from the other side ---

    /// A message came on the connect session, which must not wait.
    pub(crate) fn on_session_message(self: &Arc<Self>, from: &str, message: &[u8]) {
        let Some(peer) = self.peer(from) else {
            return;
        };
        if let Some((lane, say)) = self.sort(&peer, message) {
            // Too many only if the other side ignores the limits; it is asked again then.
            let _ = lane.try_send(say);
        }
    }

    /// Where a message belongs. `None` when nothing is left to do with it.
    pub(super) fn sort(self: &Arc<Self>, peer: &Arc<Peer>, message: &[u8]) -> Option<(mpsc::Sender<Say>, Say)> {
        if self.is_shut_out(peer) {
            return None;
        }
        let (key, say) = Say::unpack(message)?;
        if let Say::Path(offer) = &say {
            // Someone who looks for a path has something to send or to ask for. Not answered while
            // "Live" is only an invitation: its person has not agreed to show an address.
            if locked(&peer.live).is_invitation(Instant::now()) && !self.wants_path(peer) {
                return None;
            }
            if let Ok(offer) = serde_json::from_slice::<Offer>(offer) {
                peer.offered.send_replace(Some(offer));
                self.look_for_path(peer);
            }
            return None;
        }
        if let Say::Small { size, head } = say {
            super::small::offered(self, peer, key, size, head);
            return None;
        }
        if let Say::Live(said) = &say {
            self.on_live(peer, said);
            return None;
        }
        if let Some(lane) = locked(&peer.lanes).get(&key).map(|lane| lane.say.clone()) {
            if !lane.is_closed() {
                return Some((lane, say));
            }
        }
        self.answer(peer, key, say)
    }

    /// Something about a file that is not being exchanged right now.
    fn answer(self: &Arc<Self>, peer: &Arc<Peer>, key: Key, say: Say) -> Option<(mpsc::Sender<Say>, Say)> {
        // While the app is locked nothing can be said about it.
        let entries = list::all(&self.cfg()).ok()?;
        let entry = entries.into_iter().find(|e| e.key() == key && e.is_with(&peer.wire));
        let reply = |say: Say| {
            let _ = self.send_on_session(peer, say.pack(key));
        };
        match (say, entry) {
            (Say::Want { from }, Some(e)) if !e.incoming => match e.state {
                State::Paused => reply(Say::Pause),
                State::Cancelled => reply(Say::Gone),
                // Asking for it says that the other side wants it, whatever it said before.
                _ => {
                    self.set_state(&e, State::Waiting);
                    return Some((self.start(peer, e), Say::Want { from }));
                }
            },
            (Say::Want { .. }, _) => reply(Say::Gone),
            (Say::Ready, Some(e)) if e.incoming => match e.state {
                State::Waiting => self.wake(&peer.wire),
                State::PausedThere => {
                    self.set_state(&e, State::Waiting);
                    self.wake(&peer.wire);
                }
                State::Paused => reply(Say::Pause),
                State::Cancelled => reply(Say::Gone),
                State::Gone | State::Failed => {}
            },
            (Say::Ready, None) => {
                if let Some(say) = self.said_by_chat(peer, key) {
                    reply(say);
                }
            }
            (Say::Done, Some(e)) if !e.incoming => self.finished(&e),
            (Say::Pause, Some(e)) if e.state == State::Waiting => self.set_state(&e, State::PausedThere),
            (Say::Gone, Some(e)) if e.state != State::Cancelled => self.set_state(&e, State::Gone),
            _ => {}
        }
        None
    }

    /// What the chat knows about an incoming file that is not in the list: it has arrived, or its
    /// message is deleted or came back from a copy of the account, which holds no files. `None`
    /// when the message itself has not arrived yet.
    fn said_by_chat(&self, peer: &Peer, key: Key) -> Option<Say> {
        let chat = [peer.wire.clone()];
        let lines = crate::dm_transcript_store::load_merged(&self.app_namespace, &chat, None).ok()?;
        let line = lines.into_iter().find(|l| !l.outgoing && l.message_id.as_deref().is_some_and(|id| Key::of(id) == key))?;
        let arrived = line.local_path.is_some_and(|path| !path.is_empty());
        Some(if arrived { Say::Done } else { Say::Gone })
    }

    // --- exchanges ---

    fn set_state(&self, entry: &Entry, state: State) {
        match list::set_state(&self.cfg(), &entry.id, state) {
            Ok(true) => {
                if state == State::Gone && entry.incoming {
                    // It does not go on, so what has arrived of it is of no use.
                    local_media::discard_download(&self.cfg(), &entry.path);
                }
                self.show(entry);
            }
            Ok(false) => {}
            Err(e) => native_log::warn("files", format!("state not saved: {e}")),
        }
    }

    fn finished(&self, entry: &Entry) {
        if let Err(e) = list::remove(&self.cfg(), &entry.id) {
            native_log::warn("files", format!("finished transfer stays in the list: {e}"));
        }
        super::remove_small_copy(&self.app_namespace, &entry.id);
        self.tell(entry);
    }

    /// The chat shows something else for this file now.
    fn show(&self, entry: &Entry) {
        crate::dm_transcript_store::bump_transcript_revision(&self.app_namespace, &entry.peer);
    }

    /// The file has arrived. An outgoing one gets its mark in the chat from this.
    fn tell(&self, entry: &Entry) {
        let _ = self.worker.events_tx.send(GossipChatEvent::DmMessage {
            from: entry.peer.clone(),
            id: format!("attachment_complete:{}", entry.id),
            msg_kind: "attachment_complete".to_string(),
            text: None,
            ref_id: Some(entry.id.clone()),
            sender_public_key_hex: entry.peer.clone(),
            created_at_ms: crate::attach_v1::now_ms(),
            received_at_ms: None,
            duration_ms: None,
        });
    }

    /// Start sending or receiving. Returns where the other side's messages go.
    fn start(self: &Arc<Self>, peer: &Arc<Peer>, entry: Entry) -> mpsc::Sender<Say> {
        let mut lanes = locked(&peer.lanes);
        if let Some(lane) = lanes.get(&entry.key()).filter(|lane| !lane.say.is_closed()) {
            return lane.say.clone();
        }
        let (say, incoming) = mpsc::channel(LANE);
        // Asked under the lock: `cut_off` comes after the block is saved, and takes the lock too.
        if self.is_shut_out(peer) {
            return say;
        }
        let (out, messages) = mpsc::channel(4);
        tokio::spawn(Arc::clone(self).carry(Arc::clone(peer), entry.size, messages));
        let way = Way { out, incoming };
        let (hub, to, key) = (Arc::clone(self), Arc::clone(peer), entry.key());
        // The task cannot end before its lane is there: it needs this lock to remove it.
        let task = tokio::spawn(async move {
            hub.note(&entry.id, |p| p.moving = true);
            let result = hub.exchange(&to, &entry, way).await;
            hub.note(&entry.id, |p| p.moving = false);
            hub.show(&entry);
            locked(&to.lanes).remove(&entry.key());
            hub.ended(&to, &entry, result);
        });
        lanes.insert(key, Lane { small: false, say: say.clone(), task: task.abort_handle() });
        drop(lanes);
        peer.moved();
        // `keep` also keeps the device awake.
        self.wake(&peer.wire);
        say
    }

    /// Run `work` for a small file on its own lane. `false`: there is one, or too many.
    pub(super) fn start_small<F: Future<Output = ()> + Send + 'static>(
        self: &Arc<Self>,
        peer: &Arc<Peer>,
        key: Key,
        size: u64,
        work: impl FnOnce(Way) -> F,
    ) -> bool {
        let mut lanes = locked(&peer.lanes);
        if lanes.contains_key(&key) || lanes.values().filter(|l| l.small).count() >= MOST_SMALL || self.is_shut_out(peer) {
            return false;
        }
        let (say, incoming) = mpsc::channel(LANE);
        let (out, messages) = mpsc::channel(4);
        let runtime = &self.worker.runtime;
        runtime.spawn(Arc::clone(self).carry(Arc::clone(peer), size, messages));
        let (work, to) = (work(Way { out, incoming }), Arc::clone(peer));
        // As in `start`: it cannot end before its lane is there.
        let task = runtime.spawn(async move {
            work.await;
            locked(&to.lanes).remove(&key);
        });
        lanes.insert(key, Lane { small: true, say, task: task.abort_handle() });
        drop(lanes);
        peer.moved();
        self.wake(&peer.wire);
        true
    }

    async fn exchange(self: &Arc<Self>, peer: &Arc<Peer>, entry: &Entry, mut way: Way) -> Result<(), Stopped> {
        let progress = |bytes| {
            self.note(&entry.id, |p| p.bytes = bytes);
            peer.moved();
            let mut shown = locked(&self.shown_at);
            if shown.is_none_or(|at| at.elapsed() >= TICK) {
                *shown = Some(Instant::now());
                self.show(entry);
            }
        };
        let limits = || self.limits(peer, entry.size);
        let (cfg, path, size) = (self.cfg(), entry.path.clone(), entry.size);
        if !entry.incoming {
            let source = tokio::task::spawn_blocking(move || local_media::source(&cfg, &path))
                .await
                .map_err(|e| Stopped::Storage(e.to_string()))?
                .map_err(Stopped::Storage)?;
            if source.len() != size {
                let _ = way.out.send(Say::Gone.pack(entry.key())).await;
                return Err(Stopped::WrongFile);
            }
            return tokio::select! {
                sent = exchange::send(&mut way, entry.key(), Arc::new(source), limits, progress) => sent,
                () = self.until_no_way(peer) => Err(Stopped::Lost),
            };
        }
        let download = tokio::task::spawn_blocking(move || Download::open(&cfg, &path, size))
            .await
            .map_err(|e| Stopped::Storage(e.to_string()))?
            .map_err(Stopped::Storage)?;
        let held = || limits().is_none();
        let file = Arc::clone(&download.file);
        let got = tokio::select! {
            got = exchange::receive(&mut way, entry.key(), file, &entry.sha256, held, progress) => got,
            () = self.until_no_way(peer) => Err(Stopped::Lost),
        };
        match got {
            Ok(()) => download.finish().map_err(Stopped::Storage),
            Err(Stopped::WrongFile) => {
                download.discard();
                Err(Stopped::WrongFile)
            }
            Err(e) => Err(e),
        }
    }

    fn ended(self: &Arc<Self>, peer: &Arc<Peer>, entry: &Entry, result: Result<(), Stopped>) {
        native_log::info("files", format!("transfer id={} incoming={} ended: {result:?}", entry.id, entry.incoming));
        match result {
            Ok(()) => {
                if entry.incoming {
                    let _ = crate::dm_transcript_store::patch_attachment_local_path(
                        &self.app_namespace,
                        &entry.peer,
                        &entry.id,
                        &entry.path,
                    );
                }
                self.finished(entry);
            }
            Err(Stopped::Lost) => {}
            // The person may have cancelled it before the pause was noticed here.
            Err(Stopped::Paused) => {
                if list::get(&self.cfg(), &entry.id).is_some_and(|e| e.state == State::Waiting) {
                    self.set_state(entry, State::PausedThere);
                }
            }
            Err(Stopped::Gone | Stopped::WrongFile) => self.set_state(entry, State::Gone),
            Err(Stopped::Storage(e)) => {
                native_log::warn("files", format!("transfer id={}: {e}", entry.id));
                self.set_state(entry, State::Failed);
            }
        }
        peer.wake.notify_one();
    }

    // --- reaching the other device ---

    /// Nothing comes from them or goes to them.
    pub(super) fn is_shut_out(&self, peer: &Peer) -> bool {
        crate::contacts_v1::is_shut_out(&self.app_namespace, &peer.wire)
    }

    fn waiting_with(&self, peer: &Peer) -> Vec<Entry> {
        if self.is_shut_out(peer) {
            return Vec::new();
        }
        let mut entries = list::all(&self.cfg()).unwrap_or_default();
        entries.retain(|e| e.state == State::Waiting && e.is_with(&peer.wire));
        entries
    }

    /// Until there is a reason to look again: a sign of `peer`, or a session that it opened.
    async fn until_reached(&self, peer: &Peer) {
        while self.route(peer).is_none() {
            if tokio::time::timeout(TICK, peer.wake.notified()).await.is_ok() {
                return;
            }
        }
    }

    /// Works for as long as something waits between us and `peer`.
    async fn keep(self: Arc<Self>, peer: Arc<Peer>) {
        let path = tokio::spawn(super::path::keep(Arc::clone(&self), Arc::clone(&peer)));
        let mut retry = RETRY_FIRST;
        let mut said_ready: Option<Instant> = None;
        // Only a way that was opened for files is closed after them.
        let mut opened = false;
        let mut idle_since: Option<Instant> = None;
        // Files that the chat shows as waiting for a direct way.
        let mut shown_without = HashSet::new();
        #[cfg(target_os = "android")]
        let mut awake = None;
        while self.session.strong_count() > 0 {
            #[cfg(target_os = "android")]
            if !peer.moves() {
                awake = None;
            } else if awake.is_none() {
                awake = Some(crate::android_network::Awake::for_files());
            }
            let waiting = self.waiting_with(&peer);
            let without: HashSet<String> =
                waiting.iter().filter(|e| self.needs_direct_way(e)).map(|e| e.id.clone()).collect();
            if without != shown_without {
                crate::dm_transcript_store::bump_transcript_revision(&self.app_namespace, &peer.wire);
                shown_without = without;
            }
            peer.has_files.store(!waiting.is_empty() || !locked(&peer.lanes).is_empty(), Ordering::Relaxed);
            // A small file does not open a way, and stops when its own is gone.
            let way = self.route(&peer).is_some();
            let busy = locked(&peer.lanes).values().any(|lane| way || !lane.small) | self.keep_live(&peer);
            if waiting.is_empty() && !busy {
                // The other side may still have something, and a next file may follow.
                if idle_since.get_or_insert_with(Instant::now).elapsed() > READY_AGAIN {
                    break;
                }
            } else {
                idle_since = None;
                if self.route(&peer).is_none() {
                    said_ready = None;
                    if self.reach(&peer).await {
                        opened = true;
                        retry = RETRY_FIRST;
                    } else {
                        let _ = tokio::time::timeout(retry, self.until_reached(&peer)).await;
                        retry = (retry * 2).min(RETRY_MAX);
                    }
                    continue;
                }
                let remind = said_ready.is_none_or(|at| at.elapsed() > READY_AGAIN);
                for entry in waiting {
                    let running = locked(&peer.lanes).contains_key(&entry.key());
                    if running {
                        continue;
                    }
                    if !entry.incoming {
                        if remind {
                            said_ready = Some(Instant::now());
                            let _ = self.send_on_session(&peer, Say::Ready.pack(entry.key()));
                        }
                    } else if self.limits(&peer, entry.size).is_some()
                        && locked(&peer.lanes).values().filter(|l| !l.small).count() < MOST_AT_ONCE
                    {
                        self.start(&peer, entry);
                    }
                }
            }
            let _ = tokio::time::timeout(TICK, peer.wake.notified()).await;
        }
        path.abort();
        peer.has_files.store(false, Ordering::Relaxed);
        peer.set_direct(None);
        peer.offered.send_replace(None);
        *locked(&peer.running) = false;
        let in_call = crate::p2p::call_active::snapshot().is_some();
        if opened && !in_call && self.route(&peer) == Some(Route::Server) {
            self.worker.registry.remove_session(&peer.wire);
        }
        // Something may have been added after the last look.
        if self.session.strong_count() > 0 && !self.waiting_with(&peer).is_empty() {
            self.wake(&peer.wire);
        }
    }

    /// Open a connect session. Whether there is one now.
    async fn reach(self: &Arc<Self>, peer: &Peer) -> bool {
        if !crate::coord_runtime::coord_is_configured() {
            return false;
        }
        if !self.leads(peer) {
            let _ = tokio::time::timeout(LET_LEAD, self.until_session(peer)).await;
        }
        let Some(session) = self.session.upgrade().filter(|_| !self.has_session(peer)) else {
            return self.has_session(peer);
        };
        let open = crate::connect::outbound::open_wan_session(
            Arc::clone(&self.worker.registry),
            session,
            self.worker.identity.clone(),
            self.worker.events_tx.clone(),
            peer.wire.clone(),
            peer.wire.clone(),
            format!("files-{}", crate::attach_v1::now_ms()),
        );
        // The other device may get through to us while ours is still waiting for it.
        tokio::select! {
            _ = tokio::time::timeout(REACH_LIMIT, open) => {}
            () = async {
                self.until_session(peer).await;
                // If it is ours, it has a few things left to do.
                tokio::time::sleep(SETTLE).await;
            } => {}
        }
        self.has_session(peer)
    }

    async fn until_session(&self, peer: &Peer) {
        while !self.has_session(peer) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};
    use tempfile::TempDir;

    use super::*;
    use crate::connect::peer_session::start_session_io;
    use crate::keystore_v1::create_keystore_v1;

    const LEN: usize = 5 * 1024 * 1024 + 123;

    struct Isolate {
        dir: TempDir,
        _lock: MutexGuard<'static, ()>,
    }

    impl Isolate {
        fn new() -> Self {
            let lock = locked(crate::app_paths::test_storage_isolation_lock());
            let dir = TempDir::new().unwrap();
            crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
            Self { dir, _lock: lock }
        }
    }

    impl Drop for Isolate {
        fn drop(&mut self) {
            crate::app_paths::clear_test_data_directory();
        }
    }

    struct Device {
        session: Arc<SessionState>,
        registry: Arc<PeerSessionRegistry>,
        id: crate::DecryptedIdentity,
        hub: Arc<Hub>,
        cfg: StorageConfig,
    }

    fn device(ns: &str) -> Device {
        let id = create_keystore_v1("pw", None).unwrap().1;
        let session = Arc::new(SessionState::new(id.clone(), &[], Some(ns.into())).unwrap());
        let registry = Arc::new(PeerSessionRegistry::new(id.identity_wire()));
        let events_tx = std::sync::mpsc::channel().0;
        let worker = Worker { registry: Arc::clone(&registry), identity: id.clone(), events_tx, runtime: tokio::runtime::Handle::current() };
        let hub = Hub::new(&session, worker).unwrap();
        session.set_files(Arc::clone(&hub));
        Device { session, registry, id, hub, cfg: crate::app_paths::storage_config_for_namespace(ns) }
    }

    /// A connect session as through the server.
    async fn connect(a: &Device, b: &Device) {
        let (x, y) = tokio::io::duplex(1 << 18);
        let ((xr, xw), (yr, yw)) = (tokio::io::split(x), tokio::io::split(y));
        let side = |d: &Device| (Arc::clone(&d.registry), Arc::clone(&d.session), d.id.clone());
        let ((ra, sa, ia), (rb, sb, ib)) = (side(a), side(b));
        let tx = std::sync::mpsc::channel().0;
        tokio::join!(
            start_session_io(ra, sa, ia, tx.clone(), b.id.identity_wire(), true, false, None, xr, xw),
            start_session_io(rb, sb, ib, tx, a.id.identity_wire(), false, false, None, yr, yw),
        );
        assert!(a.registry.writer_open(&b.id.identity_wire()) && b.registry.writer_open(&a.id.identity_wire()));
    }

    fn content() -> Vec<u8> {
        (0..LEN).map(|i| (i / 3 % 253) as u8).collect()
    }

    /// `a` offers a file of `size` bytes to `b`. Returns where `b` will keep it.
    fn offer(iso: &Isolate, a: &Device, b: &Device, id: &str) -> String {
        let from = iso.dir.path().join("holiday.mov");
        std::fs::write(&from, content()).unwrap();
        let to = crate::app_paths::ui_data_dir(&b.cfg).unwrap().join("attach/downloads").join(id);
        let to = to.to_str().unwrap().to_string();
        let entry = |peer: &Device, incoming, path: String| Entry {
            id: id.into(),
            peer: peer.id.identity_wire(),
            incoming,
            path,
            size: LEN as u64,
            sha256: hex::encode(Sha256::digest(content())),
            state: State::Waiting,
        };
        list::add(&a.cfg, entry(b, false, from.to_str().unwrap().into())).unwrap();
        list::add(&b.cfg, entry(a, true, to.clone())).unwrap();
        a.hub.wake(&b.id.identity_wire());
        b.hub.wake(&a.id.identity_wire());
        to
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(40), "{what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn friends(a: &Device, b: &Device) {
        for (from, to) in [(a, b), (b, a)] {
            crate::host::add_contact(&from.hub.app_namespace, &to.id.identity_wire(), None).unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_arrives_through_the_server_and_both_lists_are_empty_after_it() {
        let iso = Isolate::new();
        let (a, b) = (device("dev.files.a"), device("dev.files.b"));
        connect(&a, &b).await;
        let to = offer(&iso, &a, &b, "m1");
        until("finished", || list::get(&a.cfg, "m1").is_none() && list::get(&b.cfg, "m1").is_none()).await;
        assert!(local_media::read(&b.cfg, &to).unwrap() == content());
        assert_eq!(a.hub.progress("m1").bytes, LEN as u64);
        // They are strangers: no address was shown.
        assert!(a.hub.peer(&b.id.identity_wire()).unwrap().offered().is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn contacts_find_a_direct_path_and_a_lost_session_does_not_stop_it() {
        let iso = Isolate::new();
        let (a, b) = (device("dev.files.a"), device("dev.files.b"));
        friends(&a, &b);
        connect(&a, &b).await;
        for (from, to) in [(&a, &b), (&b, &a)] {
            from.hub.look_for_path(&from.hub.peer(&to.id.identity_wire()).unwrap());
        }
        let direct = |d: &Device, to: &Device| d.hub.peer(&to.id.identity_wire()).unwrap().direct().is_some();
        until("direct path", || direct(&a, &b) && direct(&b, &a)).await;
        a.registry.abort_all_sessions();
        b.registry.abort_all_sessions();
        let to = offer(&iso, &a, &b, "m2");
        until("finished", || list::get(&b.cfg, "m2").is_none()).await;
        assert!(local_media::read(&b.cfg, &to).unwrap() == content());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_small_file_comes_directly_and_once_and_never_through_the_server() {
        for hidden in [false, true] {
            let iso = Isolate::new();
            let (a, b) = (device("dev.files.a"), device("dev.files.b"));
            friends(&a, &b);
            crate::host::set_hide_address(&a.hub.app_namespace, hidden).unwrap();
            connect(&a, &b).await;
            let ns = &b.hub.app_namespace;
            crate::dm_event_handler::set_p2p_handler_context(ns);
            let from = iso.dir.path().join("note.txt");
            let text = vec![b'x'; 700_001];
            std::fs::write(&from, &text).unwrap();
            let file = crate::attach_v1::pack_attachment_for_mailbox(&from, "note.txt", "text/plain").unwrap();
            let (a_wire, b_wire) = (a.id.identity_wire(), b.id.identity_wire());
            let rows = || crate::dm_transcript_store::load_merged(ns, &[a_wire.clone()], None).unwrap();
            let id = crate::connect::types::new_msg_id_for_ffi();
            let ahead = super::super::small::send(Arc::clone(&a.hub), b_wire.clone(), id.clone(), file.clone(), 5).unwrap();
            let there = tokio::task::spawn_blocking(move || ahead.is_there()).await.unwrap();
            assert_eq!(there, !hidden);
            if hidden {
                assert!(rows().is_empty());
                crate::dm_event_handler::clear_p2p_handler_context();
                continue;
            }
            until("over for both", || {
                [(&a, &b_wire), (&b, &a_wire)].iter().all(|(d, peer)| locked(&d.hub.peer(peer).unwrap().lanes).is_empty())
            })
            .await;
            let kept = rows()[0].local_path.clone().unwrap();
            assert!(local_media::read(&b.cfg, &kept).unwrap() == text);
            assert!(rows()[0].proof.is_some());
            // Then the mailbox brings the message, with the file or without, also after it was
            // deleted here.
            let again = || {
                crate::delivery_runtime::keep_attachment(&id, &a_wire, &file, Some(&text), None, None).unwrap();
                crate::delivery_runtime::keep_attachment(&id, &a_wire, &file.without_content(), None, None, None).unwrap();
                assert!(list::all(&b.cfg).unwrap().is_empty());
            };
            again();
            assert_eq!(rows().len(), 1);
            crate::dm_transcript_store::hide_message(ns, &a_wire, &id).unwrap();
            again();
            assert!(local_media::len(&b.cfg, &kept).is_none());
            crate::dm_event_handler::clear_p2p_handler_context();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn live_is_only_between_contacts_who_both_want_it_and_reach_each_other_directly() {
        use crate::file_transfer::live::{LiveStanding, Why};
        let _iso = Isolate::new();
        let (a, b) = (device("dev.files.a"), device("dev.files.b"));
        let (a_wire, b_wire) = (a.id.identity_wire(), b.id.identity_wire());
        let hide = |on| crate::host::set_hide_address(&a.hub.app_namespace, on).unwrap();
        let words = |number, text: &str| LiveSay::Words { number, text: text.into() };
        connect(&a, &b).await;
        assert!(a.hub.start_live(&b_wire).is_err(), "not a contact");
        friends(&a, &b);
        hide(true);
        assert!(a.hub.start_live(&b_wire).is_err(), "the address is hidden");
        hide(false);

        a.hub.start_live(&b_wire).unwrap();
        until("invited", || b.hub.live_view(&a_wire).standing == LiveStanding::Invited).await;
        assert!(!a.hub.send_live(&b_wire, &words(1, "nobody agreed yet")));
        b.hub.start_live(&a_wire).unwrap();
        until("on", || a.hub.live_view(&b_wire).is_on() && b.hub.live_view(&a_wire).is_on()).await;
        assert!(a.hub.send_live(&b_wire, &words(2, "hel")));
        until("words", || b.hub.live_view(&a_wire).words == "hel").await;

        // Without a direct way nothing more is said, although the devices are still connected.
        for (d, other) in [(&a, &b_wire), (&b, &a_wire)] {
            d.hub.peer(other).unwrap().set_direct(None);
        }
        hide(true);
        until("no way", || a.hub.route(&a.hub.peer(&b_wire).unwrap()) == Some(Route::Server)).await;
        assert!(!a.hub.send_live(&b_wire, &words(3, "through the server")));
        assert_eq!(b.hub.live_view(&a_wire).words, "hel");

        a.hub.end_live(&b_wire);
        assert_eq!(a.hub.live_view(&b_wire), LiveView::default());
        until("ended there", || matches!(b.hub.live_view(&a_wire).standing, LiveStanding::Ended(Why::OtherSide))).await;
        assert_eq!(b.hub.live_view(&a_wire).words, "");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_invitation_to_live_gives_no_address_to_either_side() {
        use crate::file_transfer::live::{LiveStanding, Why};
        let _iso = Isolate::new();
        let (a, b) = (device("dev.files.a"), device("dev.files.b"));
        let (a_wire, b_wire) = (a.id.identity_wire(), b.id.identity_wire());
        connect(&a, &b).await;
        friends(&a, &b);
        let (to_b, to_a) = (a.hub.peer(&b_wire).unwrap(), b.hub.peer(&a_wire).unwrap());
        for d in [&a, &b] {
            crate::host::set_hide_address(&d.hub.app_namespace, false).unwrap();
        }
        let nothing_given = |what: &'static str| {
            let (to_a, to_b) = (Arc::clone(&to_a), Arc::clone(&to_b));
            async move {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(4) {
                    assert!(to_a.offered().is_none() && to_b.offered().is_none(), "{what}");
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        };
        let invited = || b.hub.live_view(&a_wire).standing == LiveStanding::Invited;

        a.hub.start_live(&b_wire).unwrap();
        until("invited", invited).await;
        nothing_given("ignored").await;
        assert!(invited());
        // Nor to a device that asks for it with an offer of its own.
        let own = crate::call_direct::Prepared::new(1, crate::call_direct::Way::Direct).await.unwrap();
        let asks = Say::Path(serde_json::to_vec(&own.offer).unwrap()).pack(Key::NONE);
        assert!(b.hub.sort(&to_a, &asks).is_none());
        nothing_given("asked for").await;

        b.hub.end_live(&a_wire);
        until("declined", || a.hub.live_view(&b_wire).standing == LiveStanding::Ended(Why::Declined)).await;
        nothing_given("declined").await;

        a.hub.start_live(&b_wire).unwrap();
        until("invited again", invited).await;
        locked(&to_b.live).asked_earlier(Duration::from_secs(61));
        until("ran out", || a.hub.live_view(&b_wire).standing == LiveStanding::Ended(Why::NoAnswer)).await;
        nothing_given("ran out").await;

        a.hub.start_live(&b_wire).unwrap();
        until("invited once more", invited).await;
        b.hub.start_live(&a_wire).unwrap();
        until("on", || a.hub.live_view(&b_wire).is_on() && b.hub.live_view(&a_wire).is_on()).await;
        assert!(to_a.offered().is_some() && to_b.offered().is_some());
    }

    /// On a session, and on a direct path, that are older than the block.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_stops_when_its_sender_is_blocked_and_goes_on_after_that() {
        for direct in [false, true] {
            let iso = Isolate::new();
            let (a, b) = (device("dev.files.a"), device("dev.files.b"));
            friends(&a, &b);
            for d in [&a, &b] {
                crate::host::set_hide_address(&d.hub.app_namespace, !direct).unwrap();
            }
            connect(&a, &b).await;
            let (a_wire, b_wire) = (a.id.identity_wire(), b.id.identity_wire());
            let block = |blocked| {
                crate::host::set_blocked(&b.hub.app_namespace, &a_wire, blocked).unwrap();
                // As `file_transfer::blocked` does for the hub of the app.
                if blocked { b.hub.cut_off(&a_wire) } else { b.hub.wake(&a_wire) }
            };
            if direct {
                a.hub.look_for_path(&a.hub.peer(&b_wire).unwrap());
                until("direct path", || b.hub.peer(&a_wire).unwrap().direct().is_some()).await;
            }
            let to = offer(&iso, &a, &b, "m4");
            until("started", || b.hub.progress("m4").bytes > 0).await;
            block(true);
            // A piece that is being written at this moment is still kept.
            tokio::time::sleep(Duration::from_millis(300)).await;
            let arrived = b.hub.progress("m4").bytes;
            assert!(arrived < LEN as u64, "stopped before its end");
            a.hub.wake(&b_wire);
            let later = offer(&iso, &a, &b, "m5");
            tokio::time::sleep(Duration::from_secs(3)).await;
            assert_eq!(b.hub.progress("m4").bytes, arrived, "direct={direct}");
            assert_eq!(b.hub.progress("m5").bytes, 0, "direct={direct}");
            assert!(b.hub.peer(&a_wire).unwrap().direct().is_none());
            block(false);
            until("both finished", || list::all(&b.cfg).unwrap().is_empty()).await;
            for file in [&to, &later] {
                assert!(local_media::read(&b.cfg, file).unwrap() == content());
            }
        }
    }

    /// A small file, as on the same network.
    #[tokio::test]
    async fn a_blocked_contact_can_not_leave_a_file_on_an_open_session() {
        use crate::connect::channel_mux::CHANNEL_MSG;
        use crate::connect::frames::{WireDispatchCtx, build_pending_outbound_frame, dispatch_mux_payload};
        let iso = Isolate::new();
        let (a, b) = (device("dev.files.a"), device("dev.files.b"));
        friends(&a, &b);
        let (a_wire, b_wire) = (a.id.identity_wire(), b.id.identity_wire());
        a.session.store_peer_transport_pk(&b_wire, Some(b.session.transport_pk()));
        b.session.store_peer_transport_pk(&a_wire, Some(a.session.transport_pk()));
        let from = iso.dir.path().join("note.txt");
        std::fs::write(&from, b"hello").unwrap();
        let file = crate::attach_v1::pack_attachment_for_mailbox(&from, "note.txt", "text/plain").unwrap();
        let ctx = WireDispatchCtx {
            session: Arc::clone(&b.session),
            events_tx: None,
            peer: a_wire.clone(),
            writers: b.registry.writers.clone(),
        };
        for blocked in [true, false] {
            crate::host::set_blocked(&b.hub.app_namespace, &a_wire, blocked).unwrap();
            let id = crate::connect::types::new_msg_id_for_ffi();
            let sent = crate::connect::types::PendingOutbound {
                message_id: id.clone(),
                peer: b_wire.clone(),
                recipient_public_key_hex: b_wire.clone(),
                text: String::new(),
                msg_kind: "attachment_offer".into(),
                attachment_offer: Some(file.to_json_value().unwrap()),
                voice_opus: None,
                duration_ms: None,
                created_at_ms: crate::attach_v1::now_ms(),
                last_send_ms: 0,
                first_on_wire_ms: 0,
                on_wire: false,
            };
            let frame = build_pending_outbound_frame(&a.session, &sent).unwrap();
            dispatch_mux_payload(CHANNEL_MSG, &frame, &ctx).await;
            let kept = crate::attach_v1::download_path(&b.hub.app_namespace, &id, "note.txt").unwrap();
            assert_eq!(local_media::len(&b.cfg, kept.to_str().unwrap()).is_none(), blocked);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_paused_file_waits_and_a_cancelled_one_is_gone_for_both() {
        let iso = Isolate::new();
        let (a, b) = (device("dev.files.a"), device("dev.files.b"));
        list::set_state(&a.cfg, "none", State::Paused).unwrap();
        connect(&a, &b).await;
        let state = |d: &Device| list::get(&d.cfg, "m3").map(|e| e.state);
        let set = |d: &Device, state: State, say: Say| {
            list::set_state(&d.cfg, "m3", state).unwrap();
            let entry = list::get(&d.cfg, "m3").unwrap();
            d.hub.stop(&entry, say);
        };
        let _ = offer(&iso, &a, &b, "m3");
        set(&a, State::Paused, Say::Pause);
        until("held there", || state(&b) == Some(State::PausedThere)).await;
        assert_eq!(state(&a), Some(State::Paused));
        list::set_state(&a.cfg, "m3", State::Waiting).unwrap();
        a.hub.go_on(&list::get(&a.cfg, "m3").unwrap());
        let asked = Instant::now();
        until("goes on", || state(&b) == Some(State::Waiting)).await;
        assert!(asked.elapsed() < READY_AGAIN / 3, "at once, not with the next reminder");
        set(&b, State::Cancelled, Say::Gone);
        until("gone there", || state(&a) == Some(State::Gone)).await;
        assert_eq!(state(&b), Some(State::Cancelled));

        // Nothing stays of what had arrived when the sender gives a file up.
        let parts = || {
            let dir = crate::app_paths::ui_data_dir(&b.cfg).unwrap().join(local_media::MEDIA_DIR);
            std::fs::read_dir(dir).map_or(0, |all| {
                all.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "part")).count()
            })
        };
        b.hub.resume_all();
        assert_eq!(parts(), 0);
        let _ = offer(&iso, &a, &b, "m7");
        until("started", || b.hub.progress("m7").bytes > 0).await;
        assert_eq!(parts(), 1);
        list::set_state(&a.cfg, "m7", State::Cancelled).unwrap();
        a.hub.stop(&list::get(&a.cfg, "m7").unwrap(), Say::Gone);
        until("given up", || list::get(&b.cfg, "m7").map(|e| e.state) == Some(State::Gone) && parts() == 0).await;
    }

    /// The sender's list still has a file that this device has, or never gets: the chat came back
    /// from a copy of the account, or the last word of the exchange was lost.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sender_hears_what_became_of_a_file_that_is_not_in_the_list() {
        use crate::dm_transcript_store::{StoredChatLine, append_if_new};
        let _iso = Isolate::new();
        let (a, b) = (device("dev.files.a"), device("dev.files.b"));
        let (a_wire, b_wire) = (a.id.identity_wire(), b.id.identity_wire());
        connect(&a, &b).await;
        let state = |id: &str| list::get(&a.cfg, id).map(|e| e.state);
        for (id, path) in [("kept", "/kept/holiday.mov"), ("restored", ""), ("unknown", "")] {
            let entry = Entry {
                id: id.into(),
                peer: b_wire.clone(),
                incoming: false,
                path: String::new(),
                size: LEN as u64,
                sha256: String::new(),
                state: State::Waiting,
            };
            list::add(&a.cfg, entry).unwrap();
            if id != "unknown" {
                let line = serde_json::json!({
                    "local_id": id, "message_id": id, "text": "", "outgoing": false, "delivery": "not_here",
                    "msg_kind": "attachment_offer", "file_name": "holiday.mov", "local_path": path,
                });
                append_if_new(&b.hub.app_namespace, &a_wire, StoredChatLine::from_json(&line).unwrap()).unwrap();
            }
            let peer = b.hub.peer(&a_wire).unwrap();
            assert!(b.hub.answer(&peer, Key::of(id), Say::Ready).is_none());
        }
        until("arrived", || state("kept").is_none()).await;
        until("gone", || state("restored") == Some(State::Gone)).await;
        assert_eq!(state("unknown"), Some(State::Waiting));

        // The other way round: the sender is the one who lost its list.
        let entry = Entry {
            id: "lost".into(),
            peer: a_wire.clone(),
            incoming: true,
            path: crate::attach_v1::download_path(&b.hub.app_namespace, "lost", "holiday.mov").unwrap().to_string_lossy().into(),
            size: LEN as u64,
            sha256: String::new(),
            state: State::Waiting,
        };
        list::add(&b.cfg, entry).unwrap();
        b.hub.wake(&a_wire);
        until("not there any more", || list::get(&b.cfg, "lost").map(|e| e.state) == Some(State::Gone)).await;
    }

    /// The chat reads its lines again only when it is told that something changed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_open_chat_hears_that_a_file_needs_a_direct_way() {
        let _iso = Isolate::new();
        let (a, b) = (device("dev.files.a"), device("dev.files.b"));
        let (a_wire, b_wire) = (a.id.identity_wire(), b.id.identity_wire());
        for (d, peer, incoming) in [(&a, &b_wire, false), (&b, &a_wire, true)] {
            let entry = Entry {
                id: "huge".into(),
                peer: peer.clone(),
                incoming,
                path: String::new(),
                size: super::super::SERVER_MAX_BYTES + 1,
                sha256: String::new(),
                state: State::Waiting,
            };
            list::add(&d.cfg, entry).unwrap();
        }
        let revision = |d: &Device, peer: &str| crate::dm_transcript_store::thread_revision_for_view(&d.hub.app_namespace, peer);
        let before = (revision(&a, &b_wire), revision(&b, &a_wire));
        connect(&a, &b).await;
        a.hub.wake(&b_wire);
        b.hub.wake(&a_wire);
        until("told", || revision(&a, &b_wire) > before.0 && revision(&b, &a_wire) > before.1).await;
        let huge = list::get(&a.cfg, "huge").unwrap();
        assert!(a.hub.needs_direct_way(&huge));
        let connected = revision(&a, &b_wire);
        a.registry.abort_all_sessions();
        b.registry.abort_all_sessions();
        until("told again", || revision(&a, &b_wire) > connected && !a.hub.needs_direct_way(&huge)).await;
    }
}
