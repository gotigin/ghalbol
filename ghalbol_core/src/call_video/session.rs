//! Real-time **video** session: glues a [`VideoEngine`] to a capture/render backend
//! and a transport, both behind traits — mirroring `call_media::session`.
//!
//! Threading model:
//! * the capture backend **pushes** raw camera frames (I420) onto `capture_rx`;
//! * decoded frames are **pushed** to `render_tx` for the display backend;
//! * the transport bridges sealed wire chunks via `wire_out` (engine → peer) and
//!   `wire_in` (peer → engine).
//!
//! The session task owns the [`VideoEngine`] and runs the render clock; the codecs run on
//! their own threads (`workers`), so a slow codec never holds up the network. Like the
//! voice session, all device I/O (camera, display) lives in the backend, so the
//! same loop runs on desktop (nokhwa), Android (Camera2), and headless tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::mpsc;

use super::loss::Pictures;
use super::quality::AdaptiveQuality;
use super::workers::{DecodeWorker, EncodeWorker};
use super::even::{Decoded, show_evenly};
use super::{Captured, Codecs, RawVideoFrame, VideoEngine, i420_downscale_max_edge};

/// Channels between capture, engine, and render for one video session.
pub struct VideoStreams {
    /// Raw camera frames (I420) from the capture device.
    pub capture_rx: mpsc::Receiver<Captured>,
    /// Decoded frames to hand to the display/render surface.
    pub render_tx: mpsc::Sender<RawVideoFrame>,
}

/// Shared control flags for one video session (observable by FFI/logs).
#[derive(Clone, Default)]
pub struct VideoControls {
    /// When set, captured frames are dropped (camera off) — the peer simply
    /// receives no new frames and holds the last one.
    pub camera_off: Arc<AtomicBool>,
    pub stop: Arc<AtomicBool>,
    /// The camera is on but gives no pictures: another app has it, or it failed.
    pub(crate) camera_missing: Arc<AtomicBool>,
    /// Forces the next captured frame to be encoded as a keyframe.
    pub force_keyframe: Arc<AtomicBool>,
    /// The peer asked for a keyframe over the connect session.
    pub(crate) peer_key_request: Arc<AtomicBool>,
    /// Set by the RX jitter when a peer keyframe is needed; drained to send `key_request`.
    pub outbound_key_request: Arc<AtomicBool>,
    /// Our dial has not been answered: show our own preview, but send no picture yet.
    pub unanswered: Arc<AtomicBool>,
    /// Negotiated encode max edge from peer `video_on` caps (0 = use local default).
    pub remote_max_edge: Arc<AtomicU32>,
    /// The peer reaches our server through Tor.
    pub(crate) peer_slow: Arc<AtomicBool>,
    /// The peer has a new connect session.
    pub(crate) new_session: Arc<AtomicBool>,
    /// Packets that wait here for the connect session's socket.
    pub(crate) backlog: super::Backlog,
    /// Source frames encoded+sent.
    pub frames_sent: Arc<AtomicU64>,
    /// Frames decoded+rendered.
    pub frames_received: Arc<AtomicU64>,
}

impl VideoControls {
    pub fn new() -> Self {
        let c = Self::default();
        // Camera off until the user toggles video on (receive-only decode still runs).
        c.camera_off.store(true, Ordering::Relaxed);
        c.force_keyframe.store(true, Ordering::Relaxed);
        c
    }
    pub fn set_camera_off(&self, off: bool) {
        self.camera_off.store(off, Ordering::Relaxed);
    }
    pub fn is_camera_off(&self) -> bool {
        self.camera_off.load(Ordering::Relaxed)
    }
    pub fn set_unanswered(&self, unanswered: bool) {
        self.unanswered.store(unanswered, Ordering::Relaxed);
    }
    pub fn set_remote_max_edge(&self, max_edge: u32) {
        self.remote_max_edge.store(max_edge, Ordering::Relaxed);
    }
    pub fn remote_max_edge(&self) -> u32 {
        self.remote_max_edge.load(Ordering::Relaxed)
    }
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub fn take_outbound_key_request(&self) -> bool {
        self.outbound_key_request.swap(false, Ordering::Relaxed)
    }
    pub fn note_outbound_key_request(&self) {
        self.outbound_key_request.store(true, Ordering::Relaxed);
    }
    #[cfg(test)]
    pub fn sent(&self) -> u64 {
        self.frames_sent.load(Ordering::Relaxed)
    }
}

/// Poll interval for the render/decode clock (~60 Hz). Video is event-driven by
/// arriving frames; this just drains the jitter buffer steadily.
const RENDER_TICK_MS: u64 = 16;
/// Decoded pictures that wait for their moment.
const DECODED_QUEUE: usize = 8;
/// New pictures wait while an older packet has not left this device after this long: the path is
/// full, and more would only come later.
const MAX_BACKLOG: Duration = Duration::from_millis(100);
/// Codec bytes per packet: on the connect session, voice has to wait for one that is being sent.
const CHUNK_BYTES_UDP: usize = 16 * 1024;
/// Where packets get lost, one that is sent again must be whole by itself: of a larger piece each
/// copy would miss something.
const CHUNK_BYTES_LOSSY: usize = 1_100;
const CHUNK_BYTES_SESSION: usize = 4 * 1024;
/// Largest side of our own preview: it is a small tile.
const PREVIEW_MAX_EDGE: u32 = 640;
/// A picture that takes this much longer than the path needs is not worth waiting for.
const STUCK_AFTER: Duration = Duration::from_millis(700);
/// After an outage, what waited gets this long to arrive.
const STEADY: Duration = Duration::from_secs(1);
/// Nothing at all has been confirmed for this long: the path pauses. On a full one something still
/// arrives in this time.
const PAUSE: Duration = Duration::from_millis(250);
const AFTER_PAUSE: Duration = Duration::from_millis(200);
/// Not again so soon: the new keyframe has to get through.
const STUCK_AGAIN: Duration = Duration::from_secs(2);

/// A codec that hangs again and again would leave one lost thread behind each time.
const MAX_NEW_THREADS: u32 = 3;
/// Ask the encoder again when the keyframe it was asked for has not come out.
const KEY_OWED: Duration = Duration::from_millis(500);

/// What the user actually sees: frames shown per period and the longest freeze between them.
struct PictureStats {
    since: std::time::Instant,
    last_shown: Option<std::time::Instant>,
    /// The last shown picture's turn.
    last_turn: Option<std::time::Instant>,
    shown: u32,
    /// Pictures shown too soon or too late after the one before: motion trembles.
    uneven: u32,
    sent: u32,
    decoded: u32,
    decode_time: Duration,
    /// How far behind the live picture this side was at worst.
    longest_lag_ms: i64,
    longest_freeze_ms: u128,
}

impl PictureStats {
    const PERIOD: Duration = Duration::from_secs(10);
    const UNEVEN: Duration = Duration::from_millis(8);

    fn new() -> Self {
        Self {
            since: std::time::Instant::now(),
            last_shown: None,
            last_turn: None,
            shown: 0,
            uneven: 0,
            sent: 0,
            decoded: 0,
            decode_time: Duration::ZERO,
            longest_lag_ms: 0,
            longest_freeze_ms: 0,
        }
    }

    fn note_shown(&mut self, turn: Option<std::time::Instant>) {
        let now = std::time::Instant::now();
        let last_turn = std::mem::replace(&mut self.last_turn, turn);
        if let Some(last) = self.last_shown.replace(now) {
            if let (Some(turn), Some(before)) = (turn, last_turn) {
                let wanted = turn.saturating_duration_since(before);
                self.uneven += u32::from((now - last).abs_diff(wanted) > Self::UNEVEN);
            }
            self.longest_freeze_ms = self.longest_freeze_ms.max((now - last).as_millis());
        }
        self.shown += 1;
    }

    fn log_if_due(&mut self, call_id: &str) {
        if self.since.elapsed() < Self::PERIOD {
            return;
        }
        // A freeze that is still going on has no later frame to end it.
        let open_freeze = self.last_shown.map_or(0, |t| t.elapsed().as_millis());
        crate::p2p::native_log::info(
            "call_video",
            format!(
                "picture call_id={call_id} last {}s: shown={} uneven={} longest_freeze_ms={} longest_lag_ms={} sent={} decoded={} decode_ms={}",
                Self::PERIOD.as_secs(),
                self.shown,
                self.uneven,
                self.longest_freeze_ms.max(open_freeze),
                self.longest_lag_ms,
                self.sent,
                self.decoded,
                self.decode_time.as_millis() / u128::from(self.decoded.max(1))
            ),
        );
        *self = Self {
            last_shown: self.last_shown,
            last_turn: self.last_turn,
            ..Self::new()
        };
    }
}

/// How long pictures have waited for the connect session's socket. Over UDP that says nothing: after
/// an outage the socket holds its pictures for a while longer.
fn waiting_in_session(controls: &VideoControls, link: Option<usize>) -> Duration {
    if link.is_some() { Duration::ZERO } else { controls.backlog.oldest() }
}

/// The most that pictures may take where they share one connection through Tor with the voice.
const SLOW_WAY_BPS: u32 = 150_000;
/// There the voice gets this long to settle before the first picture.
const SLOW_WAY_START: Duration = Duration::from_secs(3);

/// The pictures go through Tor, on our side or the peer's.
fn is_slow_way(controls: &VideoControls, link: Option<usize>) -> bool {
    link.is_none() && (controls.peer_slow.load(Ordering::Relaxed) || crate::reachability::calls_take_tor())
}

/// Run one call's video until `controls.stop` is set or a channel closes. `new_codecs` replaces a
/// codec whose thread is lost.
pub async fn run_video_session(
    mut engine: VideoEngine,
    (encoder, decoder): Codecs,
    new_codecs: fn() -> Result<Codecs, String>,
    mut video: VideoStreams,
    call_id: String,
    wire_out: mpsc::Sender<Vec<u8>>,
    mut wire_in: mpsc::Receiver<Vec<u8>>,
    controls: VideoControls,
) {
    let mut render = tokio::time::interval(Duration::from_millis(RENDER_TICK_MS));
    render.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut stop_poll = tokio::time::interval(Duration::from_millis(100));
    let mut adaptive = AdaptiveQuality::new();
    let mut losses = super::loss::LossJudge::default();
    let mut logged_first = false;
    let mut link: Option<usize> = None;
    let mut abandoned_at: Option<std::time::Instant> = None;
    let mut paused_at: Option<std::time::Instant> = None;
    let mut voice_only = false;
    let mut was_slow = false;
    let mut not_before: Option<std::time::Instant> = None;
    // A picture was skipped because the encoder had not finished the one before.
    let mut encoder_busy = false;
    let stats = Arc::new(std::sync::Mutex::new(PictureStats::new()));
    let note = |f: &dyn Fn(&mut PictureStats)| {
        if let Ok(mut s) = stats.lock() {
            f(&mut s);
        }
    };
    let (shown, received, render_tx) = (
        Arc::clone(&stats),
        Arc::clone(&controls.frames_received),
        video.render_tx,
    );
    let (decoded_tx, decoded_rx) = mpsc::channel::<Decoded>(DECODED_QUEUE);
    let decoded_stats = Arc::clone(&stats);
    let show = move |decoded, took| {
        // Full only when the app is paused: the pictures after it will do.
        let _ = decoded_tx.try_send(decoded);
        if let Ok(mut s) = decoded_stats.lock() {
            s.decoded += 1;
            s.decode_time += took;
        }
    };
    tokio::spawn(show_evenly(decoded_rx, move |picture, turn| {
        if render_tx.try_send(picture).is_ok() {
            received.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut s) = shown.lock() {
                s.note_shown(turn);
            }
        }
    }));
    let workers = EncodeWorker::spawn(encoder)
        .and_then(|encode| Ok((encode, DecodeWorker::spawn(decoder, show.clone())?)));
    let ((mut encode, mut encoded_rx), mut decode) = match workers {
        Ok(w) => w,
        Err(e) => {
            crate::p2p::native_log::warn("call_video", e);
            controls.request_stop();
            return;
        }
    };
    if is_slow_way(&controls, crate::call_direct::link_id(&call_id)) {
        adaptive.start_low();
        not_before = Some(std::time::Instant::now() + SLOW_WAY_START);
        was_slow = true;
    }
    encode.set_rate(adaptive.tier().bitrate_bps, adaptive.tier().fps);
    let mut new_threads = 0;
    // Since when the encoder owes a keyframe: it may leave a picture out.
    let mut key_owed: Option<std::time::Instant> = None;
    let mut ack = tokio::time::interval(super::flow::ACK_INTERVAL);
    ack.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    // Hands the decoder what it should work on now.
    let feed = |engine: &mut VideoEngine, decode: &DecodeWorker| {
        while decode.has_room() {
            let Some(coded) = engine.next_due() else {
                break;
            };
            decode.decode(coded, engine.turn());
            let lag = engine.lag_ms();
            note(&|s| s.longest_lag_ms = s.longest_lag_ms.max(lag));
        }
    };

    loop {
        if controls.stop.load(Ordering::Relaxed) {
            break;
        }
        adaptive.set_peer_max_edge(controls.remote_max_edge());
        tokio::select! {
            // Camera → encode/seal → transport (each frame may be several chunks).
            cap = video.capture_rx.recv() => {
                match cap {
                    Some(Captured { frame, at }) => {
                        if controls.camera_off.load(Ordering::Relaxed) {
                            continue;
                        }
                        crate::call_video::publish_local_preview(
                            &call_id,
                            i420_downscale_max_edge(&frame, PREVIEW_MAX_EDGE),
                        );
                        if controls.unanswered.load(Ordering::Relaxed) {
                            // The time counts from the answer.
                            if not_before.is_some() {
                                not_before = Some(std::time::Instant::now() + SLOW_WAY_START);
                            }
                            continue;
                        }
                        if voice_only
                            || not_before.is_some_and(|at| std::time::Instant::now() < at)
                            || !engine.can_send()
                            || waiting_in_session(&controls, link) > MAX_BACKLOG
                            || !adaptive.should_encode_frame(std::time::Instant::now())
                        {
                            continue;
                        }
                        let max_edge = adaptive.tier().max_edge;
                        if !std::mem::replace(&mut logged_first, true) {
                            crate::p2p::native_log::info(
                                "call_video",
                                format!(
                                    "first_local_frame call_id={call_id} cap={}x{} max_edge={max_edge}",
                                    frame.width,
                                    frame.height,
                                ),
                            );
                        }
                        let force = controls.force_keyframe.swap(false, Ordering::Relaxed);
                        if !encode.encode(frame, max_edge, force, engine.capture_time(at)) {
                            encoder_busy = true;
                            if force {
                                controls.force_keyframe.store(true, Ordering::Relaxed);
                            }
                        } else if force {
                            key_owed.get_or_insert_with(std::time::Instant::now);
                        }
                    }
                    None => break, // capture ended
                }
            }
            // Encoder → fragment/seal → transport (each frame may be several chunks).
            Some(coded) = encoded_rx.recv() => {
                engine.set_chunk_bytes(if !crate::call_direct::has_link(&call_id) {
                    CHUNK_BYTES_SESSION
                } else if losses.is_losing() {
                    CHUNK_BYTES_LOSSY
                } else {
                    CHUNK_BYTES_UDP
                });
                let sealed = coded.and_then(|coded| {
                    if coded.frame.keyframe {
                        key_owed = None;
                    }
                    engine.seal_frame(&coded.frame, coded.captured)
                });
                match sealed {
                    Ok(wires) => {
                        let mut drops = 0u32;
                        let total = wires.len() as u32;
                        for w in wires {
                            // Drop if the transport is backed up — never block (latency control).
                            if wire_out.try_send(w).is_err() {
                                drops += 1;
                            }
                        }
                        adaptive.note_wire_send(drops, total);
                        if drops > 0 {
                            // The peer cannot decode what follows an incomplete picture.
                            controls.force_keyframe.store(true, Ordering::Relaxed);
                        }
                        controls.frames_sent.fetch_add(1, Ordering::Relaxed);
                        note(&|s| s.sent += 1);
                    }
                    Err(_) => {
                        // Encoder hiccup — force a keyframe on the next frame.
                        controls.force_keyframe.store(true, Ordering::Relaxed);
                    }
                }
            }
            // Transport → open/unseal → reassemble → jitter.
            w = wire_in.recv() => {
                match w {
                    Some(bytes) => {
                        let _ = engine.on_wire(&bytes);
                        // Not at the next tick only: that would be a different wait each time.
                        feed(&mut engine, &decode);
                    }
                    None => break, // transport closed
                }
            }
            // Render clock: jitter → decode → display.
            _ = render.tick() => {
                feed(&mut engine, &decode);
                engine.note_decoder(decode.has_room());
                // Ask the peer for a keyframe when the picture cannot recover without one.
                let failed = decode.take_failure();
                if failed {
                    engine.note_decoder_failed();
                }
                if engine.take_keyframe_request() | failed {
                    controls.note_outbound_key_request();
                }
            }
            _ = ack.tick() => {
                if let Some(wire) = engine.take_ack() {
                    if let Err(wire) = crate::call_direct::send_ack(&call_id, wire) {
                        let _ = wire_out.try_send(wire);
                    }
                }
            }
            _ = stop_poll.tick() => {
                if new_threads < MAX_NEW_THREADS && (encode.is_lost() || decode.is_lost()) {
                    new_threads += 1;
                    crate::p2p::native_log::warn(
                        "call_video",
                        format!(
                            "codec thread lost call_id={call_id} encoder={} decoder={}",
                            encode.is_lost(),
                            decode.is_lost()
                        ),
                    );
                    let started = new_codecs().and_then(|(encoder, decoder)| {
                        if encode.is_lost() {
                            (encode, encoded_rx) = EncodeWorker::spawn(encoder)?;
                            encode.set_rate(adaptive.tier().bitrate_bps, adaptive.tier().fps);
                            controls.force_keyframe.store(true, Ordering::Relaxed);
                        }
                        if decode.is_lost() {
                            decode = DecodeWorker::spawn(decoder, show.clone())?;
                            engine.restart_decoder();
                        }
                        Ok(())
                    });
                    if let Err(e) = started {
                        crate::p2p::native_log::warn("call_video", e);
                    }
                }
                if key_owed.is_some_and(|since| since.elapsed() >= KEY_OWED) {
                    key_owed = None;
                    controls.force_keyframe.store(true, Ordering::Relaxed);
                }
                let now_link = crate::call_direct::link_id(&call_id);
                let udp = now_link.is_some();
                let now = std::time::Instant::now();
                let new_session = controls.new_session.swap(false, Ordering::Relaxed);
                // Also back from the connect session: what it still holds must not keep the picture waiting.
                let moved = std::mem::replace(&mut link, now_link) != now_link;
                if moved || (!udp && new_session) {
                    crate::call_direct::abandon_video(&call_id);
                    engine.restart_flow();
                    controls.backlog.forget_path();
                    controls.force_keyframe.store(true, Ordering::Relaxed);
                }
                let asked = engine.take_peer_needs_keyframe()
                    | controls.peer_key_request.swap(false, Ordering::Relaxed);
                let rtt = crate::call_direct::rtt(&call_id);
                let asked = asked && !engine.keyframe_under_way(rtt);
                if asked {
                    controls.force_keyframe.store(true, Ordering::Relaxed);
                }
                // The peer waits already: do not give the old pictures much longer.
                let late = if asked { STUCK_AFTER / 2 } else { STUCK_AFTER } + 2 * engine.best_rtt();
                // One packet can get lost again and again. A quarter of a second of pictures is late
                // only when the path is full.
                let much = adaptive.tier().bitrate_bps as usize / 8 / 4;
                if udp
                    && crate::call_direct::steady_for(&call_id) >= STEADY
                    && abandoned_at.is_none_or(|at| at.elapsed() >= STUCK_AGAIN.max(rtt * 3))
                    && crate::call_direct::late_video(&call_id, late) >= much
                {
                    // The path carries much less than before. Drop what is still on the way: a
                    // keyframe must not wait behind it.
                    abandoned_at = Some(std::time::Instant::now());
                    let bytes = crate::call_direct::abandon_video(&call_id);
                    engine.abandon_flow();
                    controls.force_keyframe.store(true, Ordering::Relaxed);
                    // Nothing of a full path's queue may have arrived in this time.
                    let bps = engine.present_bps().max(adaptive.tier().bitrate_bps / 6);
                    crate::p2p::native_log::info(
                        "call_video",
                        format!("pictures stuck call_id={call_id} dropped_bytes={bytes} path_bps={bps}"),
                    );
                    if let Some(tier) = adaptive.note_stuck(bps) {
                        encode.set_rate(tier.bitrate_bps, tier.fps);
                    }
                    losses.note_stuck(adaptive.tier().bitrate_bps, now);
                }
                engine.set_session_path(if udp { None } else { controls.backlog.path() });
                engine.set_copies(losses.copies());
                if engine.take_longer_way() {
                    adaptive.note_longer_way();
                    losses.note_longer_way(now);
                }
                let queue = engine.queue_delay().max(waiting_in_session(&controls, link));
                if crate::call_direct::quiet_for(&call_id) >= PAUSE {
                    paused_at = Some(now);
                }
                // What was held back is confirmed a round trip after the pause.
                let paused = paused_at.is_some_and(|at| at.elapsed() < AFTER_PAUSE + 2 * engine.best_rtt());
                engine.set_paused(paused);
                if paused {
                    adaptive.note_pause();
                } else {
                    adaptive.note_queue(queue, engine.delivered_bps());
                }
                engine.set_rtt(rtt);
                let pictures = Pictures {
                    bps: adaptive.tier().bitrate_bps,
                    next_bps: adaptive.next_bps(),
                    queued: adaptive.is_queued(),
                };
                losses.tick(crate::call_direct::path(&call_id), pictures, now);
                adaptive.note_loss(&losses);
                let limit = crate::call_servers::video_limit_bps(&call_id);
                let slow = is_slow_way(&controls, link);
                engine.set_voice_first(slow);
                if slow && !std::mem::replace(&mut was_slow, slow) {
                    adaptive.start_low();
                    not_before = Some(std::time::Instant::now() + SLOW_WAY_START);
                    encode.set_rate(adaptive.tier().bitrate_bps, adaptive.tier().fps);
                    controls.force_keyframe.store(true, Ordering::Relaxed);
                }
                was_slow = slow;
                if !slow {
                    not_before = None;
                }
                let most = slow.then_some(SLOW_WAY_BPS);
                adaptive.note_server_limit(limit.map_or(most, |l| Some(l.min(most.unwrap_or(l)))));
                let only_voice = limit == Some(0);
                if std::mem::replace(&mut voice_only, only_voice) && !only_voice {
                    controls.force_keyframe.store(true, Ordering::Relaxed);
                }
                adaptive.note_device(std::mem::take(&mut encoder_busy) || engine.peer_behind());
                note(&|s| s.log_if_due(&call_id));
                let edge = adaptive.tier().max_edge;
                if let Some(tier) = adaptive.tick() {
                    encode.set_rate(tier.bitrate_bps, tier.fps);
                    if adaptive.is_settling_down() {
                        losses.note_full(tier.bitrate_bps, now);
                    }
                    // Of the same size, the next pictures can go on from the last ones.
                    if tier.max_edge != edge {
                        controls.force_keyframe.store(true, Ordering::Relaxed);
                    }
                }
                crate::call_direct::set_sending(
                    &call_id,
                    adaptive.tier().bitrate_bps,
                    losses.copies(),
                    losses.extra(),
                    losses.is_losing(),
                    losses.full_at(),
                );
            }
        }
    }
    // The camera closes with this: only its own gate may do it, a newer call may use it already.
    controls.request_stop();
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    crate::call_video::capture::reset_desktop_capture_backend();
}

/// Platform video capture + render surface. Headless/tests use [`MockVideoBackend`].
#[cfg(test)]
trait VideoCaptureBackend: Send {
    fn start(&mut self) -> Result<VideoStreams, String>;
}

/// Test/headless backend: feeds preset capture frames, collects rendered frames. Like a camera it
/// stays open until the session ends: the last frame repeats, as a busy sender may skip some.
#[cfg(test)]
pub struct MockVideoBackend {
    capture_frames: Vec<RawVideoFrame>,
    rendered: Arc<std::sync::Mutex<Vec<RawVideoFrame>>>,
}

#[cfg(test)]
impl MockVideoBackend {
    pub fn new(
        capture_frames: Vec<RawVideoFrame>,
    ) -> (Self, Arc<std::sync::Mutex<Vec<RawVideoFrame>>>) {
        let rendered = Arc::new(std::sync::Mutex::new(Vec::new()));
        (
            Self {
                capture_frames,
                rendered: Arc::clone(&rendered),
            },
            rendered,
        )
    }
}

#[cfg(test)]
impl VideoCaptureBackend for MockVideoBackend {
    fn start(&mut self) -> Result<VideoStreams, String> {
        let (cap_tx, capture_rx) = mpsc::channel::<Captured>(8);
        let (render_tx, mut render_rx) = mpsc::channel::<RawVideoFrame>(16);
        let frames = std::mem::take(&mut self.capture_frames);
        tokio::spawn(async move {
            let last = frames.last().cloned();
            for f in frames.into_iter().chain(std::iter::from_fn(|| last.clone())) {
                if cap_tx.send(f.into()).await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(33)).await;
            }
            cap_tx.closed().await;
        });
        let rendered = Arc::clone(&self.rendered);
        tokio::spawn(async move {
            while let Some(f) = render_rx.recv().await {
                if let Ok(mut g) = rendered.lock() {
                    g.push(f);
                }
            }
        });
        Ok(VideoStreams {
            capture_rx,
            render_tx,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_video::{NullVideoCodec, VideoEngine};

    fn key() -> [u8; 32] {
        let mut k = [0u8; 32];
        for (i, b) in k.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(7).wrapping_add(1);
        }
        k
    }

    fn null_codecs() -> Result<Codecs, String> {
        Ok((Box::new(NullVideoCodec), Box::new(NullVideoCodec)))
    }

    fn frame(tag: u8) -> RawVideoFrame {
        RawVideoFrame {
            width: 32,
            height: 24,
            data: vec![tag; 32 * 24],
        }
    }

    fn engine(local_is_a: bool) -> VideoEngine {
        VideoEngine::with_params(
            &key(),
            local_is_a,
            "call",
            64,
            8,
            16,
        )
    }

    #[tokio::test]
    async fn two_sessions_exchange_video_over_loopback() {
        let (a2b_tx, a2b_rx) = mpsc::channel::<Vec<u8>>(256);
        let (b2a_tx, b2a_rx) = mpsc::channel::<Vec<u8>>(256);

        let a_frames: Vec<RawVideoFrame> = (1..=8).map(frame).collect();
        let (mut a_backend, _a_rendered) = MockVideoBackend::new(a_frames);
        let (mut b_backend, b_rendered) = MockVideoBackend::new(Vec::new());
        let a_video = a_backend.start().unwrap();
        let b_video = b_backend.start().unwrap();

        let a_ctl = VideoControls::new();
        a_ctl.set_camera_off(false);
        let b_ctl = VideoControls::new();
        let a = tokio::spawn(run_video_session(
            engine(true),
            null_codecs().unwrap(),
            null_codecs,
            a_video,
            "test-a".to_string(),
            a2b_tx,
            b2a_rx,
            a_ctl.clone(),
        ));
        let b = tokio::spawn(run_video_session(
            engine(false),
            null_codecs().unwrap(),
            null_codecs,
            b_video,
            "test-b".to_string(),
            b2a_tx,
            a2b_rx,
            b_ctl.clone(),
        ));

        // Wait until the last picture is shown at B (deterministic instead of fixed sleep).
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if a_ctl.sent() >= 8 && b_rendered.lock().unwrap().contains(&frame(8)) {
                break;
            }
        }
        a_ctl.request_stop();
        b_ctl.request_stop();
        let _ = tokio::time::timeout(Duration::from_secs(2), a).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), b).await;

        let rendered = b_rendered.lock().unwrap();
        assert!(!rendered.is_empty(), "B rendered no frames from A");
        assert!(
            rendered.iter().any(|f| *f == frame(1)),
            "first frame missing"
        );
        assert!(
            rendered.iter().any(|f| *f == frame(8)),
            "later frame missing"
        );
        assert!(a_ctl.sent() >= 8, "A should have sent its captured frames");
    }
}
