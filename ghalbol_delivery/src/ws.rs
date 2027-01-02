//! WebSocket session handler.

use crate::blocks::AccountBlock;
use crate::auth::{
    ChallengeStore, extend_challenge_bytes, parse_nonce_hex, parse_signature_hex,
    session_challenge_bytes, upload_challenge_bytes, verify_signature,
};
use crate::config::DeliveryConfig;
use crate::envelope::{parse_wire_message_id, validate_envelope};
use crate::error::DeliveryError;
use crate::policy::PolicyLimits;
use crate::store::{MailboxStore, PendingRef, QuotaStatus, Receipt};
use crate::wake::{Wake, check_address};
use crate::OpsCounters;
use crate::socket::{FRAME_BYTES, WebSocket, send_piece, upgrade};
use axum::extract::Request;
use axum::response::Response;
use futures::stream::{SplitSink, SplitStream};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{RwLock, mpsc, watch};
use tokio_tungstenite::tungstenite::{Bytes, Error, Message};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;

/// New messages stop waiting in memory for a slow device above this; they stay in the mailbox.
const MAX_HELD_PER_SOCKET: usize = 4 * 1024 * 1024;
/// Waiting messages looked up at a time (without their contents).
const REPLAY_PAGE: i64 = 256;
/// A larger message is read from the mailbox and sent in pieces of this size, so that a slow
/// device never has a whole one in memory.
const PIECE_BYTES: usize = 128 * 1024;
/// Before sign-in, a client has only an identity and a signature to send.
const MAX_BYTES_BEFORE_SIGN_IN: usize = 16 * 1024;
/// A socket that has moved nothing for this long is closed, although something waits for it.
/// Long, because a slow device first takes what is in the network's buffers: 80 of them together
/// went up to two minutes without visible progress.
const MAX_STALL: Duration = Duration::from_secs(180);
const STALL_CHECK_EVERY: Duration = Duration::from_secs(5);
/// For the goodbye to a device that may not be reading.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// `SocketLoad::left_behind` when nothing was.
const NOTHING_LEFT: i64 = i64::MAX;

enum Push {
    Frame(HeldFrame),
    /// Something was left in the mailbox (`SocketLoad::left_behind`): send it from there.
    CheckMailbox,
    /// The account was blocked: the connection ends.
    Blocked,
}

/// Frames on their way to all devices, and what clients have sent. Above `max` bytes, sockets are closed, first the ones that have gone longest
/// without progress; their messages stay in the mailbox.
pub(crate) struct HeldMemory {
    total: AtomicUsize,
    max: usize,
    sockets: Mutex<Vec<Arc<SocketLoad>>>,
    closed_slow: AtomicU64,
}

impl HeldMemory {
    fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            total: AtomicUsize::new(0),
            max,
            sockets: Mutex::new(Vec::new()),
            closed_slow: AtomicU64::new(0),
        })
    }

    fn sockets(&self) -> MutexGuard<'_, Vec<Arc<SocketLoad>>> {
        self.sockets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Closes sockets that move nothing, and those that did not sign in in time.
    fn close_stalled(&self, sign_in_within: Duration) {
        for socket in self.sockets().iter().filter(|s| !s.is_closing()) {
            let held = socket.held.load(Ordering::Relaxed);
            if held > 0 && socket.waiting_since().elapsed() > MAX_STALL {
                tracing::warn!(held_bytes = held, "ws closed: no progress");
                self.closed_slow.fetch_add(1, Ordering::Relaxed);
            } else if socket.signed_in() || socket.opened.elapsed() <= sign_in_within {
                continue;
            }
            socket.closing.send_replace(true);
        }
    }

    fn close_slowest(&self) {
        let sockets = self.sockets();
        let mut open: Vec<_> = sockets
            .iter()
            .filter(|s| !s.is_closing())
            .map(|s| (s.waiting_since(), s.held.load(Ordering::Relaxed), s))
            .filter(|(_, held, _)| *held > 0)
            .collect();
        let mut held: usize = open.iter().map(|(_, held, _)| held).sum();
        open.sort_by_key(|(since, _, _)| *since);
        for (_, bytes, socket) in open {
            if held <= self.max {
                break;
            }
            tracing::warn!(held_bytes = bytes, "ws closed: too slow, and memory for waiting frames is full");
            socket.closing.send_replace(true);
            self.closed_slow.fetch_add(1, Ordering::Relaxed);
            held -= bytes;
        }
    }
}

/// What one socket has not taken yet.
struct SocketLoad {
    memory: Arc<HeldMemory>,
    held: AtomicUsize,
    opened: Instant,
    signed_in: AtomicBool,
    /// When it last took or sent a part of a message, or began to wait for one.
    waiting_since: Mutex<Instant>,
    /// Upload time of the first message left in the mailbox.
    left_behind: AtomicI64,
    /// New messages come after the waiting ones, from the mailbox.
    replaying: AtomicBool,
    closing: watch::Sender<bool>,
}

impl SocketLoad {
    fn hold(self: &Arc<Self>, bytes: usize) -> Hold {
        self.count(bytes);
        Hold { load: Arc::clone(self), bytes }
    }

    fn count(&self, bytes: usize) {
        if self.held.fetch_add(bytes, Ordering::Relaxed) == 0 {
            self.touch();
        }
        let total = self.memory.total.fetch_add(bytes, Ordering::Relaxed) + bytes;
        if total > self.memory.max {
            self.memory.close_slowest();
        }
    }

    fn frame(self: &Arc<Self>, text: String) -> HeldFrame {
        HeldFrame { hold: self.hold(text.len()), text }
    }

    fn touch(&self) {
        *self.waiting_since.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    fn waiting_since(&self) -> Instant {
        *self.waiting_since.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn signed_in(&self) -> bool {
        self.signed_in.load(Ordering::Relaxed)
    }

    fn is_closing(&self) -> bool {
        *self.closing.borrow()
    }

    async fn closed(&self) {
        let _ = self.closing.subscribe().wait_for(|closing| *closing).await;
    }
}

/// Counts bytes as held until dropped.
struct Hold {
    load: Arc<SocketLoad>,
    bytes: usize,
}

/// The part of a message that a client has sent so far.
pub(crate) struct Incoming {
    hold: Hold,
    /// Bytes since the last time they counted as progress.
    moved: usize,
    finished: mpsc::UnboundedSender<Hold>,
}

impl Incoming {
    /// The receiver gets the hold of every message that has arrived whole, in their order.
    fn new(load: &Arc<SocketLoad>) -> (Self, mpsc::UnboundedReceiver<Hold>) {
        let (finished, holds) = mpsc::unbounded_channel();
        (Self { hold: load.hold(0), moved: 0, finished }, holds)
    }

    pub(crate) fn add(&mut self, bytes: usize) -> io::Result<()> {
        let load = &self.hold.load;
        if !load.signed_in() && self.hold.bytes + bytes > MAX_BYTES_BEFORE_SIGN_IN {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large before sign-in"));
        }
        self.moved += bytes;
        if self.moved >= FRAME_BYTES {
            self.moved = 0;
            load.touch();
        }
        self.hold.bytes += bytes;
        load.count(bytes);
        Ok(())
    }

    pub(crate) fn done(&mut self) {
        let next = self.hold.load.hold(0);
        let _ = self.finished.send(std::mem::replace(&mut self.hold, next));
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        let load = push_channel(&HeldMemory::new(usize::MAX)).0.load;
        load.signed_in.store(true, Ordering::Relaxed);
        Self::new(&load).0
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.hold.bytes
    }
}

impl Hold {
    fn release(&mut self) {
        let bytes = std::mem::take(&mut self.bytes);
        self.load.touch();
        self.load.held.fetch_sub(bytes, Ordering::Relaxed);
        self.load.memory.total.fetch_sub(bytes, Ordering::Relaxed);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.release();
    }
}

struct HeldFrame {
    text: String,
    hold: Hold,
}

/// Puts frames on their way to one socket.
#[derive(Clone)]
struct WsSender {
    tx: mpsc::UnboundedSender<Push>,
    load: Arc<SocketLoad>,
}

/// Takes the socket out of the count when it ends.
struct LoadGuard(Arc<SocketLoad>);

impl Drop for LoadGuard {
    fn drop(&mut self) {
        self.0.memory.sockets().retain(|s| !Arc::ptr_eq(s, &self.0));
    }
}

type PushChannel = (WsSender, mpsc::UnboundedReceiver<Push>, LoadGuard);

fn push_channel(memory: &Arc<HeldMemory>) -> PushChannel {
    let (tx, rx) = mpsc::unbounded_channel();
    let load = Arc::new(SocketLoad {
        memory: Arc::clone(memory),
        held: AtomicUsize::new(0),
        opened: Instant::now(),
        signed_in: AtomicBool::new(false),
        waiting_since: Mutex::new(Instant::now()),
        left_behind: AtomicI64::new(NOTHING_LEFT),
        replaying: AtomicBool::new(false),
        closing: watch::Sender::new(false),
    });
    memory.sockets().push(Arc::clone(&load));
    (WsSender { tx, load: Arc::clone(&load) }, rx, LoadGuard(load))
}

impl WsSender {
    /// `stored_at_ms`: the message is in the mailbox since then. A large one, and one for a device
    /// that is behind, comes from there. `false` when the socket is gone.
    fn send(&self, msg: &str, stored_at_ms: Option<i64>) -> bool {
        let load = &self.load;
        if load.is_closing() {
            return false;
        }
        if let Some(at_ms) = stored_at_ms {
            let behind = load.replaying.load(Ordering::SeqCst)
                || load.left_behind.load(Ordering::SeqCst) != NOTHING_LEFT
                || load.held.load(Ordering::Relaxed) > MAX_HELD_PER_SOCKET;
            if behind || msg.len() > PIECE_BYTES {
                return load.left_behind.fetch_min(at_ms, Ordering::SeqCst) != NOTHING_LEFT
                    || self.tx.send(Push::CheckMailbox).is_ok();
            }
        }
        self.tx.send(Push::Frame(load.frame(msg.to_string()))).is_ok()
    }

    fn same_channel(&self, other: &Self) -> bool {
        self.tx.same_channel(&other.tx)
    }
}

/// A message from the client, or how the connection ended. It counts as held while `_hold` lives.
struct Received {
    message: Option<Result<Message, Error>>,
    _hold: Option<Hold>,
}

struct WsReader {
    ws_rx: SplitStream<WebSocket>,
    finished: mpsc::UnboundedReceiver<Hold>,
    /// Arrived while the server was writing.
    early: Option<Received>,
}

impl WsReader {
    async fn next(&mut self) -> Received {
        match self.early.take() {
            Some(received) => received,
            None => self.read().await,
        }
    }

    async fn read(&mut self) -> Received {
        loop {
            let message = self.ws_rx.next().await;
            let _hold = match &message {
                Some(Ok(Message::Text(_) | Message::Binary(_))) => self.finished.try_recv().ok(),
                Some(Ok(Message::Close(_)) | Err(_)) | None => None,
                Some(Ok(_)) => continue,
            };
            return Received { message, _hold };
        }
    }

    async fn read_early(&mut self) {
        self.early = Some(self.read().await);
    }
}

/// Writes to one socket, and stops waiting for it when it is to be closed.
struct WsWriter {
    ws_tx: SplitSink<WebSocket, Message>,
    load: Arc<SocketLoad>,
}

impl WsWriter {
    async fn close(&mut self, code: u16, reason: &'static str) {
        let frame = CloseFrame { code: code.into(), reason: reason.into() };
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, self.ws_tx.send(Message::Close(Some(frame)))).await;
    }

    /// `false` when the socket is gone.
    async fn frame(&mut self, reader: &mut WsReader, frame: HeldFrame) -> bool {
        let HeldFrame { text, hold } = frame;
        self.piece(reader, text.into(), hold, true, true).await
    }

    /// Like [`send_piece`]; `false` when the socket is gone. Reads one message meanwhile: a client
    /// that sends a large one may take nothing until that has left.
    async fn piece(&mut self, reader: &mut WsReader, bytes: Bytes, hold: Hold, starts: bool, ends: bool) -> bool {
        let load = &self.load;
        let send = send_piece(&mut self.ws_tx, bytes, starts, ends, || load.touch());
        tokio::pin!(send);
        let sent = loop {
            tokio::select! {
                biased;
                _ = load.closed() => break false,
                sent = &mut send => break sent.is_ok(),
                _ = reader.read_early(), if reader.early.is_none() => {}
            }
        };
        drop(hold);
        sent
    }

    /// Sends a waiting message. `Ok(false)` when the socket is gone, or the message is, so that
    /// the rest of it can't follow.
    async fn waiting(
        &mut self,
        reader: &mut WsReader,
        store: &MailboxStore,
        message: Waiting,
    ) -> Result<bool, DeliveryError> {
        let (row, start) = match message {
            Waiting::Small(text) => return Ok(self.frame(reader, self.load.frame(text)).await),
            Waiting::Large { row, start } => (row, start),
        };
        let mut piece = start.into_bytes();
        let mut offset = 0;
        loop {
            let Some(read) = store.envelope_piece(&row, offset, PIECE_BYTES)? else {
                return Ok(false);
            };
            offset += read.len();
            piece.extend(read);
            let ends = offset as i64 >= row.bytes;
            if ends {
                piece.push(b'}');
            }
            let starts = offset <= PIECE_BYTES;
            let hold = self.load.hold(piece.len());
            if !self.piece(reader, std::mem::take(&mut piece).into(), hold, starts, ends).await {
                return Ok(false);
            }
            if ends {
                return Ok(true);
            }
        }
    }

    async fn json(&mut self, reader: &mut WsReader, frame: Value) -> bool {
        let held = self.load.frame(frame.to_string());
        drop(frame);
        self.frame(reader, held).await
    }
}

/// Sends a device its waiting messages one after the other, each read from the mailbox only when
/// the one before has left. So a full mailbox never sits in memory.
struct Replay {
    recipient_wire: String,
    /// The last message that was sent.
    sent: (i64, String),
    /// The last message that was looked up.
    after: (i64, String),
    page: VecDeque<PendingRef>,
}

impl Replay {
    fn new(recipient_wire: String) -> Self {
        Self::from(recipient_wire, 0)
    }

    /// Starts with the messages uploaded at `at_ms`.
    fn from(recipient_wire: String, at_ms: i64) -> Self {
        let before = (at_ms, String::new());
        Self { recipient_wire, sent: before.clone(), after: before, page: VecDeque::new() }
    }

    /// Looks again for messages uploaded since `at_ms` that were not sent yet.
    fn look_again(&mut self, at_ms: i64) {
        self.sent = std::mem::take(&mut self.sent).min((at_ms, String::new()));
        self.after = self.sent.clone();
        self.page.clear();
    }

    /// The next waiting message, or `None` at the end.
    fn next(&mut self, store: &MailboxStore) -> Result<Option<Waiting>, DeliveryError> {
        loop {
            let Some(row) = self.page.pop_front() else {
                let page =
                    store.pending_refs(&self.recipient_wire, self.after.0, &self.after.1, REPLAY_PAGE)?;
                let Some(last) = page.last() else {
                    return Ok(None);
                };
                self.after = (last.uploaded_at_ms, last.message_id.clone());
                self.page = page.into();
                continue;
            };
            self.sent = (row.uploaded_at_ms, row.message_id.clone());
            // Gone when the device confirmed it in the meantime.
            let Some((blob, expires_at_ms)) = store.queued_envelope(&row.sender_wire, &row.message_id)? else {
                continue;
            };
            let Some(envelope) = envelope_for_pending_replay(&blob) else {
                tracing::warn!("skipped pending replay: corrupt or invalid stored envelope");
                continue;
            };
            if blob.len() <= PIECE_BYTES {
                let frame = inbound_frame(&row.message_id, envelope, expires_at_ms);
                return Ok(Some(Waiting::Small(frame.to_string())));
            }
            // The same frame without its envelope, which is JSON already.
            let mut start = json!({
                "type": "message.inbound",
                "message_id": row.message_id,
                "expires_at_ms": expires_at_ms,
            })
            .to_string();
            start.pop();
            start.push_str(r#","envelope":"#);
            return Ok(Some(Waiting::Large { row, start }));
        }
    }
}

/// A message from the mailbox on its way to a device.
enum Waiting {
    Small(String),
    /// `start` and the stored envelope make the frame, with a `}` at the end.
    Large { row: PendingRef, start: String },
}

fn inbound_frame(message_id: &str, envelope: Value, expires_at_ms: i64) -> Value {
    json!({
        "type": "message.inbound",
        "message_id": message_id,
        "envelope": envelope,
        "expires_at_ms": expires_at_ms,
    })
}

/// Per-socket limits copied from [`DeliveryConfig`].
#[derive(Clone, Debug)]
pub struct ConnLimits {
    pub max_ws_message_bytes: usize,
    pub max_frames_per_sec: u32,
    pub auth_timeout: Duration,
}

impl ConnLimits {
    pub fn from_config(cfg: &DeliveryConfig) -> Self {
        Self {
            max_ws_message_bytes: cfg.max_ws_message_bytes,
            max_frames_per_sec: cfg.max_frames_per_sec,
            auth_timeout: Duration::from_secs(cfg.auth_timeout_secs.max(1)),
        }
    }
}

#[derive(Clone)]
pub struct SessionRegistry {
    inner: Arc<RwLock<HashMap<String, Vec<WsSender>>>>,
    connected_count: Arc<AtomicUsize>,
    live_sockets: Arc<AtomicUsize>,
    max_connections: usize,
    memory: Arc<HeldMemory>,
}

impl SessionRegistry {
    /// Cap concurrent sockets per identity (multi-device / reconnect storms).
    const MAX_SESSIONS_PER_IDENTITY: usize = 8;

    pub fn with_limits(max_connections: usize, max_held_bytes: usize) -> Self {
        Self {
            inner: Arc::new(RwLock::new(HashMap::new())),
            connected_count: Arc::new(AtomicUsize::new(0)),
            live_sockets: Arc::new(AtomicUsize::new(0)),
            max_connections: max_connections.max(1),
            memory: HeldMemory::new(max_held_bytes),
        }
    }

    /// Bytes on their way to all devices.
    pub fn held_bytes(&self) -> usize {
        self.memory.total.load(Ordering::Relaxed)
    }

    /// Sockets closed because they were too slow while memory for waiting frames was full.
    pub fn closed_slow_sockets(&self) -> u64 {
        self.memory.closed_slow.load(Ordering::Relaxed)
    }

    pub fn live_sockets(&self) -> usize {
        self.live_sockets.load(Ordering::Relaxed)
    }

    pub fn try_admit(&self) -> bool {
        let mut current = self.live_sockets.load(Ordering::Relaxed);
        loop {
            if current >= self.max_connections {
                return false;
            }
            match self.live_sockets.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }

    pub fn release_admit(&self) {
        // Saturating: never wrap if a guard is dropped twice under a bug.
        let mut current = self.live_sockets.load(Ordering::Relaxed);
        loop {
            if current == 0 {
                return;
            }
            match self.live_sockets.compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(observed) => current = observed,
            }
        }
    }

    async fn register(&self, identity_wire: &str, tx: WsSender) {
        let mut g = self.inner.write().await;
        let already = g
            .get(identity_wire)
            .is_some_and(|v| v.iter().any(|s| s.same_channel(&tx)));
        if !already {
            let entry = g.entry(identity_wire.to_string()).or_default();
            while entry.len() >= Self::MAX_SESSIONS_PER_IDENTITY {
                entry.remove(0);
            }
            entry.push(tx);
        }
        Self::refresh_connected_count(&self.connected_count, &g);
    }

    async fn unregister(&self, identity_wire: &str, tx: &WsSender) {
        let mut g = self.inner.write().await;
        if let Some(v) = g.get_mut(identity_wire) {
            v.retain(|s| !s.same_channel(tx));
            if v.is_empty() {
                g.remove(identity_wire);
            }
        }
        Self::refresh_connected_count(&self.connected_count, &g);
    }

    fn refresh_connected_count(counter: &AtomicUsize, sessions: &HashMap<String, Vec<WsSender>>) {
        counter.store(
            sessions.values().map(|v| v.len()).sum(),
            Ordering::Relaxed,
        );
    }

    pub async fn connected_count(&self) -> usize {
        self.connected_count.load(Ordering::Relaxed)
    }

    pub async fn push(&self, identity_wire: &str, frame: Value) {
        self.push_frame(identity_wire, frame, None).await;
    }

    /// Every connection of an account that was blocked just now hears `frame` and ends.
    async fn end_blocked(&self, identity_wire: &str, frame: Value) {
        let senders = {
            let mut g = self.inner.write().await;
            let senders = g.remove(identity_wire).unwrap_or_default();
            Self::refresh_connected_count(&self.connected_count, &g);
            senders
        };
        let msg = frame.to_string();
        for tx in senders {
            tx.send(&msg, None);
            let _ = tx.tx.send(Push::Blocked);
        }
    }

    /// `stored_at_ms`: see [`WsSender::send`].
    async fn push_frame(&self, identity_wire: &str, frame: Value, stored_at_ms: Option<i64>) {
        let msg = frame.to_string();
        let mut dead: Vec<WsSender> = Vec::new();
        {
            let g = self.inner.read().await;
            if let Some(senders) = g.get(identity_wire) {
                for tx in senders {
                    if !tx.send(&msg, stored_at_ms) {
                        dead.push(tx.clone());
                    }
                }
            }
        }
        if dead.is_empty() {
            return;
        }
        let mut g = self.inner.write().await;
        if let Some(senders) = g.get_mut(identity_wire) {
            senders.retain(|live| !dead.iter().any(|d| d.same_channel(live)));
            if senders.is_empty() {
                g.remove(identity_wire);
            }
        }
        Self::refresh_connected_count(&self.connected_count, &g);
    }
}

pub struct WsState {
    pub store: Arc<MailboxStore>,
    pub policy: PolicyLimits,
    pub registry: SessionRegistry,
    pub shutdown: tokio::sync::watch::Receiver<bool>,
    pub ops: Arc<OpsCounters>,
    pub(crate) wake: Option<Arc<Wake>>,
    pub limits: ConnLimits,
}

/// Releases a `try_admit` slot even if the socket task panics.
struct AdmitGuard<'a>(&'a SessionRegistry);

impl Drop for AdmitGuard<'_> {
    fn drop(&mut self) {
        self.0.release_admit();
    }
}

pub fn accept(request: Request, state: Arc<WsState>) -> Response {
    let channel = push_channel(&state.registry.memory);
    let (incoming, finished) = Incoming::new(&channel.0.load);
    let max_bytes = state.limits.max_ws_message_bytes;
    upgrade(request, max_bytes, incoming, move |socket| handle_socket(socket, state, channel, finished))
}

async fn handle_socket(
    socket: WebSocket,
    state: Arc<WsState>,
    channel: PushChannel,
    finished: mpsc::UnboundedReceiver<Hold>,
) {
    if !state.registry.try_admit() {
        state
            .ops
            .rejected_connections
            .fetch_add(1, Ordering::Relaxed);
        tracing::warn!("ws connection rejected: max_connections");
        let mut socket = socket;
        let _ = socket
            .close(Some(CloseFrame { code: 1013.into(), reason: "server busy".into() }))
            .await;
        return;
    }
    let _admit = AdmitGuard(&state.registry);

    let outcome = handle_socket_inner(socket, state.clone(), channel, finished).await;
    if let Err(err) = outcome {
        tracing::debug!(error = %err, "ws socket ended with error");
    }
}

async fn handle_socket_inner(
    socket: WebSocket,
    state: Arc<WsState>,
    (push_tx, mut push_rx, load): PushChannel,
    finished: mpsc::UnboundedReceiver<Hold>,
) -> Result<(), DeliveryError> {
    let (ws_tx, ws_rx) = socket.split();
    let mut reader = WsReader { ws_rx, finished, early: None };
    let load = &load.0;
    let mut writer = WsWriter { ws_tx, load: Arc::clone(load) };
    let mut replay: Option<Replay> = None;
    let mut authenticated: Option<String> = None;
    let mut op_nonce_hex: Option<String> = None;
    // Per-connection challenge store: parallel sockets must not clobber each other.
    let mut challenges = ChallengeStore::default();
    let mut shutdown_rx = state.shutdown.clone();
    let auth_deadline = tokio::time::sleep(state.limits.auth_timeout);
    tokio::pin!(auth_deadline);
    let mut auth_deadline_armed = true;
    let mut frame_window_start = Instant::now();
    let mut frames_in_window: u32 = 0;

    if *shutdown_rx.borrow() {
        return Ok(());
    }

    loop {
        if *shutdown_rx.borrow() || load.is_closing() {
            break;
        }
        load.replaying.store(replay.is_some(), Ordering::SeqCst);
        tokio::select! {
            result = shutdown_rx.changed() => {
                if result.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = load.closed() => break,
            _ = &mut auth_deadline, if auth_deadline_armed && authenticated.is_none() => {
                tracing::warn!("ws closed: auth timeout");
                state.ops.auth_failures.fetch_add(1, Ordering::Relaxed);
                writer.close(1008, "auth timeout").await;
                break;
            }
            Some(push) = push_rx.recv() => {
                match push {
                    Push::Frame(frame) => {
                        if !writer.frame(&mut reader, frame).await {
                            break;
                        }
                    }
                    Push::CheckMailbox => {
                        let at_ms = load.left_behind.swap(NOTHING_LEFT, Ordering::SeqCst);
                        match replay.as_mut() {
                            Some(r) => r.look_again(at_ms),
                            None => replay = authenticated.clone().map(|id| Replay::from(id, at_ms)),
                        }
                    }
                    Push::Blocked => {
                        writer.close(1008, "account blocked").await;
                        break;
                    }
                }
            }
            _ = std::future::ready(()), if replay.is_some() && push_rx.is_empty() => {
                let next = match replay.as_mut() {
                    Some(r) => r.next(&state.store),
                    None => Ok(None),
                };
                let sent = match next {
                    Ok(Some(message)) => writer.waiting(&mut reader, &state.store, message).await,
                    Ok(None) => {
                        replay = None;
                        Ok(true)
                    }
                    Err(e) => Err(e),
                };
                match sent {
                    Ok(true) => {}
                    Ok(false) => break,
                    // The device connects again and starts over; else the rest would wait until then.
                    Err(e) => {
                        tracing::warn!(error = %e, "ws closed: reading waiting messages failed");
                        writer.close(1011, "mailbox unavailable").await;
                        break;
                    }
                }
            }
            Received { message, _hold } = reader.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        if text.len() > state.limits.max_ws_message_bytes {
                            state.ops.rejected_frames.fetch_add(1, Ordering::Relaxed);
                            tracing::warn!(
                                frame_bytes = text.len(),
                                max = state.limits.max_ws_message_bytes,
                                "ws text frame rejected: too large"
                            );
                            let err = error_frame("bad_request", "frame too large", None);
                            let _ = writer.json(&mut reader, err).await;
                            writer.close(1009, "frame too large").await;
                            break;
                        }
                        if !allow_frame(
                            &mut frame_window_start,
                            &mut frames_in_window,
                            state.limits.max_frames_per_sec,
                        ) {
                            state.ops.rejected_frames.fetch_add(1, Ordering::Relaxed);
                            let err = error_frame("rate_limited", "too many frames", None);
                            let _ = writer.json(&mut reader, err).await;
                            continue;
                        }
                        let response = process_frame(
                            &text,
                            &state,
                            &mut authenticated,
                            &mut op_nonce_hex,
                            &mut challenges,
                            &push_tx,
                        )
                        .await;
                        // The answer may take long to leave.
                        drop((text, _hold));
                        if authenticated.is_some() {
                            auth_deadline_armed = false;
                        }
                        if let Some(resp) = response {
                            let ready = resp.get("type").and_then(|v| v.as_str()) == Some("session.ready");
                            if !writer.json(&mut reader, resp).await {
                                break;
                            }
                            if ready {
                                replay = authenticated.clone().map(Replay::new);
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    Some(Ok(Message::Binary(data))) => {
                        state.ops.rejected_frames.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(
                            frame_bytes = data.len(),
                            "ws binary frame rejected"
                        );
                        let err = error_frame("bad_request", "binary frames not supported", None);
                        let _ = writer.json(&mut reader, err).await;
                        writer.close(1003, "unsupported data").await;
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    if let Some(id) = authenticated.as_ref() {
        state.registry.unregister(id, &push_tx).await;
    }
    Ok(())
}

fn allow_frame(window_start: &mut Instant, count: &mut u32, max_per_sec: u32) -> bool {
    if max_per_sec == 0 {
        return true;
    }
    let now = Instant::now();
    if now.duration_since(*window_start) >= Duration::from_secs(1) {
        *window_start = now;
        *count = 0;
    }
    if *count >= max_per_sec {
        return false;
    }
    *count += 1;
    true
}

async fn process_frame(
    text: &str,
    state: &Arc<WsState>,
    authenticated: &mut Option<String>,
    op_nonce_hex: &mut Option<String>,
    challenges: &mut ChallengeStore,
    push_tx: &WsSender,
) -> Option<Value> {
    let frame: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => {
            state.ops.rejected_frames.fetch_add(1, Ordering::Relaxed);
            return Some(error_frame("bad_request", "invalid json", None));
        }
    };
    let frame_type = frame
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if frame_type.len() > 64 {
        state.ops.rejected_frames.fetch_add(1, Ordering::Relaxed);
        return Some(error_frame("bad_request", "type too long", None));
    }
    let request_id = match frame.get("request_id") {
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 128 => Some(Value::String(s.clone())),
        Some(Value::Number(n)) => Some(Value::Number(n.clone())),
        _ => None,
    };

    let result = match frame_type.as_str() {
        "session.open" => {
            handle_session_open(
                frame,
                state,
                authenticated,
                op_nonce_hex,
                challenges,
                push_tx,
            )
            .await
        }
        "session.auth" => {
            handle_session_auth(
                frame,
                state,
                authenticated,
                op_nonce_hex,
                challenges,
                push_tx,
            )
            .await
        }
        "message.upload" => {
            handle_upload(frame, state, authenticated, op_nonce_hex, challenges).await
        }
        "inbox.ack" | "inbox.read" | "inbox.played" => {
            handle_inbox_receipt(frame, state, authenticated).await
        }
        "inbox.drop" => handle_inbox_drop(frame, state, authenticated),
        "mailbox.outbox.list" => handle_outbox_list(frame, state, authenticated).await,
        "mailbox.ttl.extend" => {
            handle_extend(frame, state, authenticated, op_nonce_hex, challenges).await
        }
        "wake.set" | "wake.refuse" | "wake.call" => handle_wake(&frame_type, &frame, state, authenticated),
        "account.block" => handle_block(&frame, state).await,
        "account.find" if authenticated.is_some() => crate::blocks::find(&state.store, &frame).map(Some),
        "quota.status" => handle_quota(state, authenticated).await,
        "ping" => Ok(Some(json!({ "type": "pong" }))),
        _ => Err(DeliveryError::BadRequest(format!(
            "unknown type: {frame_type}"
        ))),
    };

    match result {
        Ok(opt) => opt,
        Err(e) => {
            if e.ws_code() == "unauthorized" {
                state.ops.auth_failures.fetch_add(1, Ordering::Relaxed);
            } else {
                state.ops.rejected_frames.fetch_add(1, Ordering::Relaxed);
            }
            tracing::warn!(
                frame_type = %frame_type,
                code = e.ws_code(),
                reject_reason = %e,
                "ws frame rejected"
            );
            let mut answer = error_frame(e.ws_code(), &e.client_message(), request_id);
            if let DeliveryError::AccountBlocked(block) = &e {
                answer["block"] = json!(block);
            }
            Some(answer)
        }
    }
}

async fn handle_session_open(
    frame: Value,
    state: &Arc<WsState>,
    authenticated: &mut Option<String>,
    op_nonce_hex: &mut Option<String>,
    challenges: &mut ChallengeStore,
    push_tx: &WsSender,
) -> Result<Option<Value>, DeliveryError> {
    let identity_wire = frame
        .get("identity_wire")
        .and_then(|v| v.as_str())
        .ok_or_else(|| DeliveryError::BadRequest("missing identity_wire".into()))?;
    if let Some(prev) = authenticated.take() {
        state.registry.unregister(&prev, push_tx).await;
    }
    *op_nonce_hex = None;
    *challenges = ChallengeStore::default();
    let challenge = challenges.issue_session(identity_wire, Duration::from_secs(120))?;
    Ok(Some(json!({
        "type": "session.challenge",
        "nonce_hex": hex::encode(challenge.nonce),
    })))
}

async fn handle_session_auth(
    frame: Value,
    state: &Arc<WsState>,
    authenticated: &mut Option<String>,
    op_nonce_hex: &mut Option<String>,
    challenges: &mut ChallengeStore,
    push_tx: &WsSender,
) -> Result<Option<Value>, DeliveryError> {
    let identity_wire = frame
        .get("identity_wire")
        .and_then(|v| v.as_str())
        .ok_or_else(|| DeliveryError::BadRequest("missing identity_wire".into()))?;
    let nonce = parse_nonce_hex(
        frame
            .get("nonce_hex")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest("missing nonce_hex".into()))?,
    )?;
    let sig = parse_signature_hex(
        frame
            .get("signature_hex")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest("missing signature_hex".into()))?,
    )?;
    let msg = session_challenge_bytes(&nonce, identity_wire);
    verify_signature(identity_wire, &msg, &sig)?;
    challenges.take_session_valid(identity_wire, &nonce)?;

    let norm = crate::identity::normalize_identity_wire(identity_wire)?;
    // What arrives from now on comes after the messages that are waiting already.
    push_tx.load.replaying.store(true, Ordering::SeqCst);
    // After this, a block that comes meanwhile ends the connection (`end_blocked`).
    state.registry.register(&norm, push_tx.clone()).await;
    if let Some(block) = state.store.account_block(&norm)? {
        state.registry.unregister(&norm, push_tx).await;
        return Err(DeliveryError::AccountBlocked(Box::new(block)));
    }
    *authenticated = Some(norm.clone());
    push_tx.load.signed_in.store(true, Ordering::Relaxed);

    let op_nonce = challenges.issue_op_nonce(&norm, Duration::from_secs(60))?;
    let op_nonce_hex_val = hex::encode(op_nonce);
    *op_nonce_hex = Some(op_nonce_hex_val.clone());

    let quota = state.store.quota_status(&norm)?;
    push_quota_warning(state, &norm, &quota).await;

    let mut ready = json!({
        "type": "session.ready",
        "identity_wire": norm,
        "op_nonce_hex": op_nonce_hex_val,
        "features": ["inbox.drop", "account.block"],
        "policy": {
            "type": "policy.limits",
            "min_ttl_secs": state.policy.min_ttl_secs,
            "max_ttl_secs": state.policy.max_ttl_secs,
            "default_ttl_secs": state.policy.default_ttl_secs,
        },
        "quota": {
            "type": "quota.status",
            "allocated_bytes": quota.allocated_bytes,
            "used_bytes": quota.used_bytes,
            "pending_count": quota.pending_count,
        }
    });
    if let Some(wake) = &state.wake {
        if let Some(key) = wake.web_key() {
            ready["wake_key"] = json!(key);
        }
        if wake.wakes_apple() {
            ready["wake_apple"] = json!(true);
        }
    }
    Ok(Some(ready))
}

/// Re-parse a stored mailbox blob before fan-out on reconnect.
fn envelope_for_pending_replay(blob: &str) -> Option<Value> {
    let envelope = serde_json::from_str::<Value>(blob).ok()?;
    let sender_wire = envelope.get("sender_wire")?.as_str()?;
    validate_envelope(&envelope, sender_wire).ok()?;
    Some(envelope)
}

/// `account.block`: whoever holds the key of an account blocks it. Needs no session, so the key alone
/// is enough, on any device.
async fn handle_block(
    frame: &Value,
    state: &Arc<WsState>,
) -> Result<Option<Value>, DeliveryError> {
    let block = AccountBlock::signed_in(frame)?;
    let wire = &block.identity_wire;
    if state.store.block_account(&block)? {
        tracing::info!("an account was blocked by its holder");
        state.registry.end_blocked(wire, json!({ "type": "account.blocked", "block": block })).await;
        // The sweeper does the rest if this is interrupted.
        forget_blocked_later(&state.store);
    }
    Ok(Some(json!({ "type": "account.block.ok" })))
}

fn forget_blocked_later(store: &Arc<MailboxStore>) {
    let store = Arc::clone(store);
    tokio::task::spawn_blocking(move || {
        if let Err(e) = store.forget_all_blocked() {
            tracing::warn!(error = %e, "deleting what blocked accounts left failed");
        }
    });
}

async fn handle_upload(
    frame: Value,
    state: &Arc<WsState>,
    authenticated: &Option<String>,
    op_nonce_hex: &mut Option<String>,
    challenges: &mut ChallengeStore,
) -> Result<Option<Value>, DeliveryError> {
    let session = authenticated
        .as_ref()
        .ok_or_else(|| DeliveryError::Unauthorized("session not ready".into()))?;
    let envelope = frame
        .get("envelope")
        .ok_or_else(|| DeliveryError::BadRequest("missing envelope".into()))?;
    let env = validate_envelope(envelope, session)?;

    let op_nonce = parse_nonce_hex(
        frame
            .get("op_nonce_hex")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest("missing op_nonce_hex".into()))?,
    )?;
    let sig = parse_signature_hex(
        frame
            .get("signature_hex")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest("missing signature_hex".into()))?,
    )?;
    let upload_msg = upload_challenge_bytes(&op_nonce, &env.message_id, &env.recipient_wire);
    verify_signature(session, &upload_msg, &sig)?;
    let ttl_secs = state
        .policy
        .clamp_ttl(frame.get("ttl_secs").and_then(|v| v.as_u64()))?;
    challenges.take_op_valid(session, &op_nonce)?;

    let message_id = env.message_id.clone();
    let recipient_wire = env.recipient_wire.clone();
    let envelope_push: Value = serde_json::from_str(&env.envelope_blob).map_err(|e| {
        DeliveryError::Internal(format!("stored envelope json: {e}"))
    })?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let expires_at_ms = (now_ms + (ttl_secs as i64) * 1000)
        .min(state.policy.max_expires_at_ms(now_ms));
    let upload_result = state.store.upload(env, ttl_secs, &state.policy);
    let (quota, replaced) = match upload_result {
        Ok(v) => v,
        Err(e) => {
            // Failed write must leave the same op nonce valid for retry.
            let _ = challenges.restore_op_nonce(session, op_nonce, Duration::from_secs(60));
            *op_nonce_hex = Some(hex::encode(op_nonce));
            return Err(e);
        }
    };

    let new_nonce = challenges.issue_op_nonce(session, Duration::from_secs(60))?;
    *op_nonce_hex = Some(hex::encode(new_nonce));
    state.ops.uploads_total.fetch_add(1, Ordering::Relaxed);

    state
        .registry
        .push_frame(
            &recipient_wire,
            inbound_frame(&message_id, envelope_push, expires_at_ms),
            Some(now_ms),
        )
        .await;
    if let Some(wake) = &state.wake {
        // What a person reads lasts longer than a day. Apps up to 1.3.0 don't say `quiet`.
        let quiet = frame["quiet"].as_bool().unwrap_or(false) || ttl_secs <= 24 * 3600;
        wake.message_waits(&state.store, session, &recipient_wire, now_ms, quiet);
    }
    push_quota_warning(state, session, &quota).await;

    Ok(Some(json!({
        "type": "message.upload.ok",
        "message_id": message_id,
        "replaced": replaced,
        "op_nonce_hex": op_nonce_hex,
        "quota": {
            "type": "quota.status",
            "allocated_bytes": quota.allocated_bytes,
            "used_bytes": quota.used_bytes,
            "pending_count": quota.pending_count,
        }
    })))
}

async fn push_quota_warning(state: &Arc<WsState>, sender: &str, quota: &QuotaStatus) {
    if !quota.above_warning_threshold() {
        return;
    }
    tracing::info!(
        used_bytes = quota.used_bytes,
        allocated_bytes = quota.allocated_bytes,
        "quota warning"
    );
    state
        .registry
        .push(
            sender,
            json!({
                "type": "quota.warning",
                "allocated_bytes": quota.allocated_bytes,
                "used_bytes": quota.used_bytes,
                "pending_count": quota.pending_count,
            }),
        )
        .await;
}

/// The recipient's identity, and which message of which sender a frame is about.
fn inbox_message<'a>(
    frame: &Value,
    authenticated: &'a Option<String>,
) -> Result<(&'a String, String, String), DeliveryError> {
    let session = authenticated
        .as_ref()
        .ok_or_else(|| DeliveryError::Unauthorized("session not ready".into()))?;
    let message_id = parse_wire_message_id(
        frame
            .get("message_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest("missing message_id".into()))?,
    )?;
    let sender_wire = frame
        .get("sender_wire")
        .and_then(|v| v.as_str())
        .ok_or_else(|| DeliveryError::BadRequest("missing sender_wire".into()))?;
    let sender = crate::identity::normalize_identity_wire(sender_wire)?;
    Ok((session, message_id, sender))
}

/// `inbox.drop`: the recipient doesn't want the message. The sender hears nothing.
fn handle_inbox_drop(
    frame: Value,
    state: &Arc<WsState>,
    authenticated: &Option<String>,
) -> Result<Option<Value>, DeliveryError> {
    let (session, message_id, sender) = inbox_message(&frame, authenticated)?;
    state.store.drop_contents(session, &message_id, &sender)?;
    Ok(Some(json!({ "type": "inbox.drop.ok", "message_id": message_id })))
}

/// `inbox.ack`, `inbox.read` and `inbox.played`: the recipient says how far a message got.
/// The sender hears of it once, and once more if the signature comes only later.
async fn handle_inbox_receipt(
    frame: Value,
    state: &Arc<WsState>,
    authenticated: &Option<String>,
) -> Result<Option<Value>, DeliveryError> {
    let (session, message_id, sender) = inbox_message(&frame, authenticated)?;

    let store = &state.store;
    let (reached, push_type, at_field, ok_type) = match frame["type"].as_str() {
        Some("inbox.ack") => ("delivered", "message.ack_to_sender", "delivered_at_ms", "inbox.ack.ok"),
        Some("inbox.read") => ("read", "message.read_to_sender", "read_at_ms", "inbox.read.ok"),
        _ => ("played", "message.played_to_sender", "played_at_ms", "inbox.played.ok"),
    };
    let receipt = signed_receipt(&frame, reached)?;
    let (_sender, newly) = match reached {
        "delivered" => store.ack_deliver(session, &message_id, &sender)?,
        "read" => store.ack_read(session, &message_id, &sender)?,
        _ => store.ack_played(session, &message_id, &sender)?,
    };
    let kept = match &receipt {
        Some(receipt) => match store.keep_receipt(session, &message_id, &sender, receipt) {
            // Just confirmed, and at once the oldest finished message above the limit.
            Err(DeliveryError::NotFound(_)) => false,
            kept => kept?,
        },
        None => false,
    };

    if newly || kept {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mut push = json!({
            "type": push_type,
            "message_id": message_id,
            "recipient_wire": session,
        });
        push[at_field] = json!(now);
        if let Some(receipt) = receipt {
            push["receipt"] = json!(receipt);
        }
        state.registry.push(&sender, push).await;
    }

    Ok(Some(json!({
        "type": ok_type,
        "message_id": message_id,
    })))
}

/// The recipient's signature in a receipt frame. Earlier apps send none.
fn signed_receipt(frame: &Value, reached: &str) -> Result<Option<Receipt>, DeliveryError> {
    const MAX_SIGNATURE_HEX: usize = 256;
    let Some(raw) = frame.get("receipt") else {
        return Ok(None);
    };
    let at_ms = raw.get("at_ms").and_then(Value::as_i64).filter(|t| *t > 0);
    let sig = raw
        .get("sig")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= MAX_SIGNATURE_HEX && s.bytes().all(|b| b.is_ascii_hexdigit()));
    match (at_ms, sig) {
        (Some(at_ms), Some(sig)) => Ok(Some(Receipt { state: reached.into(), at_ms, sig: sig.into() })),
        _ => Err(DeliveryError::BadRequest("invalid receipt".into())),
    }
}

async fn handle_outbox_list(
    frame: Value,
    state: &Arc<WsState>,
    authenticated: &Option<String>,
) -> Result<Option<Value>, DeliveryError> {
    let session = authenticated
        .as_ref()
        .ok_or_else(|| DeliveryError::Unauthorized("session not ready".into()))?;
    let include_expired = frame
        .get("include_expired")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let rows = state.store.list_outbox(session, include_expired)?;
    Ok(Some(json!({
        "type": "mailbox.outbox.snapshot",
        "rows": rows,
    })))
}

async fn handle_extend(
    frame: Value,
    state: &Arc<WsState>,
    authenticated: &Option<String>,
    op_nonce_hex: &mut Option<String>,
    challenges: &mut ChallengeStore,
) -> Result<Option<Value>, DeliveryError> {
    let session = authenticated
        .as_ref()
        .ok_or_else(|| DeliveryError::Unauthorized("session not ready".into()))?;
    let message_id = parse_wire_message_id(
        frame
            .get("message_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest("missing message_id".into()))?,
    )?;
    let extend_secs = frame
        .get("extend_secs")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| DeliveryError::BadRequest("missing extend_secs".into()))?;
    if extend_secs < state.policy.min_ttl_secs || extend_secs > state.policy.max_ttl_secs {
        return Err(DeliveryError::TtlInvalid(
            "extend_secs outside policy bounds".into(),
        ));
    }

    let op_nonce = parse_nonce_hex(
        frame
            .get("op_nonce_hex")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest("missing op_nonce_hex".into()))?,
    )?;
    let sig = parse_signature_hex(
        frame
            .get("signature_hex")
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest("missing signature_hex".into()))?,
    )?;
    let extend_msg = extend_challenge_bytes(&op_nonce, &message_id);
    verify_signature(session, &extend_msg, &sig)?;
    challenges.take_op_valid(session, &op_nonce)?;

    let row = match state
        .store
        .extend_ttl(session, &message_id, extend_secs, &state.policy)
    {
        Ok(row) => row,
        Err(e) => {
            let _ = challenges.restore_op_nonce(session, op_nonce, Duration::from_secs(60));
            *op_nonce_hex = Some(hex::encode(op_nonce));
            return Err(e);
        }
    };

    let new_nonce = challenges.issue_op_nonce(session, Duration::from_secs(60))?;
    *op_nonce_hex = Some(hex::encode(new_nonce));

    Ok(Some(json!({
        "type": "mailbox.ttl.extended",
        "row": row,
        "op_nonce_hex": op_nonce_hex,
    })))
}

/// A phone's address for the wake-up signal, or a call that should wake its callee. There is no
/// answer unless the request is wrong: a caller must not learn whether the callee has an address.
fn handle_wake(
    frame_type: &str,
    frame: &Value,
    state: &Arc<WsState>,
    authenticated: &Option<String>,
) -> Result<Option<Value>, DeliveryError> {
    let session = authenticated
        .as_ref()
        .ok_or_else(|| DeliveryError::Unauthorized("session not ready".into()))?;
    let field = |name: &str| {
        frame
            .get(name)
            .and_then(|v| v.as_str())
            .ok_or_else(|| DeliveryError::BadRequest(format!("missing {name}")))
    };
    let Some(wake) = &state.wake else {
        return Ok(None);
    };
    match frame_type {
        "wake.set" => state.store.keep_wake_address(session, check_address(field("address")?)?)?,
        "wake.refuse" => {
            let senders = frame["senders"].as_array().filter(|s| s.len() <= MAX_WAKE_REFUSED);
            let senders = senders.ok_or_else(|| DeliveryError::BadRequest("invalid senders".into()))?;
            let senders = senders
                .iter()
                .map(|s| crate::identity::normalize_identity_wire(s.as_str().unwrap_or_default()))
                .collect::<Result<Vec<_>, _>>()?;
            state.store.keep_wake_refused(session, &senders)?;
        }
        _ => {
            let callee = crate::identity::normalize_identity_wire(field("recipient_wire")?)?;
            wake.call(&state.store, session, &callee);
        }
    }
    Ok(None)
}

async fn handle_quota(
    state: &Arc<WsState>,
    authenticated: &Option<String>,
) -> Result<Option<Value>, DeliveryError> {
    let session = authenticated
        .as_ref()
        .ok_or_else(|| DeliveryError::Unauthorized("session not ready".into()))?;
    let quota = state.store.quota_status(session)?;
    Ok(Some(json!({
        "type": "quota.status",
        "allocated_bytes": quota.allocated_bytes,
        "used_bytes": quota.used_bytes,
        "pending_count": quota.pending_count,
    })))
}

fn error_frame(code: &str, message: &str, request_id: Option<Value>) -> Value {
    let mut v = json!({
        "type": "error",
        "code": code,
        "message": message,
    });
    if let Some(rid) = request_id {
        v["request_id"] = rid;
    }
    v
}

/// As long as the longest time a message may wait for its recipient.
const FINISHED_RETENTION: Duration = Duration::from_secs(30 * 24 * 3600);

/// People for whom one identity wants no wake-up signals.
const MAX_WAKE_REFUSED: usize = 1000;

/// An app sends its address with every connection. One that was away for this long is gone.
const WAKE_ADDRESS_RETENTION: Duration = Duration::from_secs(60 * 24 * 3600);

pub fn spawn_stall_sweeper(
    registry: &SessionRegistry,
    auth_timeout: Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    let memory = Arc::clone(&registry.memory);
    tokio::spawn(async move {
        let stopped = shutdown.wait_for(|stop| *stop);
        tokio::pin!(stopped);
        while tokio::time::timeout(STALL_CHECK_EVERY, &mut stopped).await.is_err() {
            // The socket's own task closes it first, if it isn't stuck in a write.
            memory.close_stalled(auth_timeout + CLOSE_TIMEOUT);
        }
    });
}

pub fn spawn_ttl_sweeper(
    store: Arc<MailboxStore>,
    registry: SessionRegistry,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    ops: Arc<OpsCounters>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        if *shutdown.borrow() {
            return;
        }
        loop {
            if *shutdown.borrow() {
                break;
            }
            tokio::select! {
                result = shutdown.changed() => {
                    if result.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                _ = interval.tick() => {
                    if let Err(e) = store.purge_finished(FINISHED_RETENTION) {
                        tracing::warn!(error = %e, "purge of finished messages failed");
                    }
                    forget_blocked_later(&store);
                    if let Err(e) = store.purge_wake_addresses(WAKE_ADDRESS_RETENTION) {
                        tracing::warn!(error = %e, "purge of old wake-up addresses failed");
                    }
                    if let Ok(expired) = store.sweep_expired() {
                        let n = expired.len() as u64;
                        if n > 0 {
                            ops.messages_expired.fetch_add(n, Ordering::Relaxed);
                        }
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as i64)
                            .unwrap_or(0);
                        for (sender, message_id, recipient) in expired {
                            registry
                                .push(
                                    &sender,
                                    json!({
                                        "type": "message.expired",
                                        "message_id": message_id,
                                        "recipient_wire": recipient,
                                        "expired_at_ms": now,
                                    }),
                                )
                                .await;
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admit_slots_are_bounded_and_released() {
        let reg = SessionRegistry::with_limits(2, 1024);
        assert!(reg.try_admit());
        assert!(reg.try_admit());
        assert!(!reg.try_admit());
        assert_eq!(reg.live_sockets(), 2);
        reg.release_admit();
        assert_eq!(reg.live_sockets(), 1);
        assert!(reg.try_admit());
        assert!(!reg.try_admit());
    }

    #[test]
    fn admit_guard_releases_on_drop() {
        let reg = SessionRegistry::with_limits(1, 1024);
        assert!(reg.try_admit());
        {
            let _g = AdmitGuard(&reg);
            assert!(!reg.try_admit());
        }
        assert_eq!(reg.live_sockets(), 0);
        assert!(reg.try_admit());
        reg.release_admit();
    }

    #[tokio::test]
    async fn push_prunes_disconnected_senders_from_registry() {
        let reg = SessionRegistry::with_limits(8, 1024);
        let wire = "02".repeat(33);
        let (live_tx, mut live_rx, _live) = push_channel(&reg.memory);
        let (dead_tx, dead_rx, _dead) = push_channel(&reg.memory);
        reg.register(&wire, live_tx).await;
        reg.register(&wire, dead_tx).await;
        drop(dead_rx);
        reg.push(&wire, json!({"type": "ping"})).await;
        assert_eq!(reg.connected_count().await, 1);
        assert!(matches!(live_rx.recv().await, Some(Push::Frame(_))));
    }

    #[tokio::test]
    async fn a_device_that_is_behind_gets_new_messages_from_the_mailbox() {
        let reg = SessionRegistry::with_limits(8, 10 * MAX_HELD_PER_SOCKET);
        let wire = "02".repeat(33);
        let (tx, mut rx, load) = push_channel(&reg.memory);
        reg.register(&wire, tx).await;
        let message = json!({ "type": "message.inbound", "x": "a".repeat(PIECE_BYTES / 2) });
        let fit = (MAX_HELD_PER_SOCKET / message.to_string().len()) as i64 + 1;
        for at_ms in 1..=fit + 2 {
            reg.push_frame(&wire, message.clone(), Some(at_ms)).await;
        }
        for _ in 0..fit {
            assert!(matches!(rx.recv().await, Some(Push::Frame(_))));
        }
        assert!(matches!(rx.recv().await, Some(Push::CheckMailbox)));
        assert!(rx.is_empty(), "one reminder is enough");
        assert_eq!(load.0.left_behind.swap(NOTHING_LEFT, Ordering::SeqCst), fit + 1);
        reg.push_frame(&wire, message, Some(fit + 3)).await;
        assert!(matches!(rx.recv().await, Some(Push::Frame(_))), "caught up again");
        reg.push_frame(&wire, json!({ "x": "a".repeat(PIECE_BYTES) }), Some(fit + 4)).await;
        assert!(matches!(rx.recv().await, Some(Push::CheckMailbox)), "large ones always");
        assert_eq!(reg.held_bytes(), 0);
    }

    #[tokio::test]
    async fn full_memory_closes_the_socket_that_waited_longest() {
        let reg = SessionRegistry::with_limits(8, 250);
        let (slow_tx, mut slow_rx, slow) = push_channel(&reg.memory);
        let (other_tx, mut other_rx, other) = push_channel(&reg.memory);
        assert!(slow_tx.send(&"a".repeat(100), None));
        assert!(other_tx.send(&"b".repeat(100), None));
        // The other one takes its frame and waits for the next one.
        drop(other_rx.recv().await);
        assert!(other_tx.send(&"c".repeat(100), None));
        assert!(!slow.0.is_closing() && !other.0.is_closing(), "still within the limit");
        assert!(other_tx.send(&"d".repeat(100), None));
        assert!(slow.0.is_closing());
        assert!(!other.0.is_closing());
        assert!(!slow_tx.send("e", None));
        assert_eq!(reg.closed_slow_sockets(), 1);
        slow_rx.close();
        drop((slow_rx, slow));
        assert_eq!(reg.held_bytes(), 200);
        assert_eq!(reg.memory.sockets().len(), 1);
    }

    #[tokio::test]
    async fn full_memory_spares_sockets_that_make_progress() {
        let reg = SessionRegistry::with_limits(8, 250);
        let (oldest_tx, _oldest_rx, oldest) = push_channel(&reg.memory);
        let (stuck_tx, _stuck_rx, stuck) = push_channel(&reg.memory);
        let (_new_tx, _new_rx, new) = push_channel(&reg.memory);
        assert!(oldest_tx.send(&"a".repeat(100), None));
        assert!(stuck_tx.send(&"b".repeat(100), None));
        oldest.0.touch();
        let _signing_in = new.0.hold(10);
        assert!(oldest_tx.send(&"d".repeat(100), None));
        assert!(stuck.0.is_closing());
        assert!(!oldest.0.is_closing(), "part of its message has just left");
        assert!(!new.0.is_closing());
    }

    #[tokio::test]
    async fn only_sockets_without_progress_are_closed_as_stalled() {
        let ago = |secs| Instant::now().checked_sub(Duration::from_secs(secs)).unwrap();
        let reg = SessionRegistry::with_limits(8, 1000);
        let new = |held: usize, moved_ago: u64| {
            let (tx, rx, load) = push_channel(&reg.memory);
            load.0.signed_in.store(true, Ordering::Relaxed);
            let hold = load.0.hold(held);
            *load.0.waiting_since.lock().unwrap() = ago(moved_ago);
            (load, hold, tx, rx)
        };
        let idle = new(0, 1000);
        let slow = new(100, 170);
        let stuck = new(100, 181);
        reg.memory.close_stalled(Duration::ZERO);
        assert!(!idle.0.0.is_closing() && !slow.0.0.is_closing());
        assert!(stuck.0.0.is_closing());
        assert_eq!(reg.closed_slow_sockets(), 1);
    }

    #[tokio::test]
    async fn sockets_that_never_sign_in_are_closed() {
        let reg = SessionRegistry::with_limits(8, 1000);
        let (_tx, _rx, guest) = push_channel(&reg.memory);
        reg.memory.close_stalled(Duration::from_secs(30));
        assert!(!guest.0.is_closing());
        reg.memory.close_stalled(Duration::ZERO);
        assert!(guest.0.is_closing());
    }

    #[tokio::test]
    async fn a_request_counts_until_it_is_done_with_and_must_be_small_before_sign_in() {
        let reg = SessionRegistry::with_limits(8, 1 << 20);
        let (_tx, _rx, load) = push_channel(&reg.memory);
        let (mut incoming, mut finished) = Incoming::new(&load.0);
        incoming.add(MAX_BYTES_BEFORE_SIGN_IN).unwrap();
        assert!(incoming.add(1).is_err());
        load.0.signed_in.store(true, Ordering::Relaxed);
        incoming.add(FRAME_BYTES).unwrap();
        incoming.done();
        incoming.add(5).unwrap();
        let request = finished.recv().await;
        assert_eq!(reg.held_bytes(), MAX_BYTES_BEFORE_SIGN_IN + FRAME_BYTES + 5);
        drop(request);
        assert_eq!(reg.held_bytes(), 5);
        drop(incoming);
        assert_eq!(reg.held_bytes(), 0);
    }

    #[tokio::test]
    async fn a_trickle_is_no_progress() {
        let reg = SessionRegistry::with_limits(8, 1 << 20);
        let (_tx, _rx, load) = push_channel(&reg.memory);
        load.0.signed_in.store(true, Ordering::Relaxed);
        let (mut incoming, _finished) = Incoming::new(&load.0);
        incoming.add(1).unwrap();
        let since = load.0.waiting_since();
        for _ in 0..100 {
            incoming.add(1).unwrap();
        }
        assert_eq!(load.0.waiting_since(), since);
        incoming.add(FRAME_BYTES).unwrap();
        assert!(load.0.waiting_since() > since);
    }

    #[test]
    fn pending_replay_skips_non_envelope_json() {
        assert!(super::envelope_for_pending_replay("not-json").is_none());
        assert!(super::envelope_for_pending_replay(r#"{"foo":1}"#).is_none());
    }
}
