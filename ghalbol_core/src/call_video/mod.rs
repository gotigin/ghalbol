//! Native call **video** media engine (codec-agnostic, transport-agnostic).
//!
//! Pipeline (see `docs/GHALBOL_VIDEO_NATIVE_V1.md`):
//! ```text
//! camera frame ─▶ encode(keyframe/delta) ─▶ fragment ─▶ seal (identity key)
//!              ─▶ wire chunks ─▶ [transport]
//! [transport]  ─▶ wire chunks ─▶ open ─▶ reassemble ─▶ jitter(keyframe-aware)
//!              ─▶ decode ─▶ render frame
//! ```
//! This module owns encode/decode, per-frame crypto, fragmentation/reassembly, and
//! the keyframe-aware jitter buffer. Camera capture, the render surface, and the
//! transport (libp2p substream `/ghalbol/call-video/1.0.0` or QUIC datagrams) live
//! in separate layers and drive this engine — exactly mirroring the voice engine in
//! `call_media`.
//!
//! Crypto reuses `call_media::MediaCrypto` (AES-256-GCM, per-direction nonce) but is
//! keyed by a **distinct** video media key (different HKDF `info`), so audio and
//! video never share a `(key, nonce)` space.

mod android_video;
mod capture;
mod codec;
#[cfg(not(target_arch = "wasm32"))]
mod codec_h264;
#[cfg(target_os = "android")]
mod codec_mediacodec;
#[cfg(target_vendor = "apple")]
mod codec_videotoolbox;
mod backlog;
mod even;
mod flow;
mod h264_nal;
mod jitter;
mod loss;
mod packet;
mod playout;
mod quality;
#[cfg(any(target_os = "android", target_vendor = "apple", test))]
mod recover;
mod session;
mod workers;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
mod test_pattern;

pub(crate) use loss::Path;
pub use capture::{desktop_capture_backend, spawn_gated_camera};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) use capture::spawn_camera_capture;
#[cfg(test)]
pub use codec::NullVideoCodec;
pub use codec::{Captured, RawVideoFrame, VideoDecoder, VideoEncoder};
#[cfg(target_os = "android")]
use codec_mediacodec::{MediaCodecH264Decoder as HardwareDecoder, MediaCodecH264Encoder as HardwareEncoder};
#[cfg(target_vendor = "apple")]
use codec_videotoolbox::{VideoToolboxH264Decoder as HardwareDecoder, VideoToolboxH264Encoder as HardwareEncoder};
pub use quality::{CAP_HEIGHT, CAP_WIDTH};
pub(crate) use backlog::{Backlog, PathTime, Waiting};
pub use session::{VideoControls, VideoStreams, run_video_session};
#[cfg(target_os = "android")]
pub use android_video::{flip_camera, front_camera};
#[cfg(target_os = "ios")]
pub(crate) use android_video::yuv420888_to_i420;
#[cfg(target_os = "ios")]
pub use crate::ios_camera::{flip_camera, front_camera};
#[cfg(any(target_os = "android", test))]
pub(crate) use android_video::upright_rotation;

use codec::EncodedVideoFrame;
use crate::call_media::{MediaCrypto, MediaFrame};
use jitter::VideoJitter;
use packet::{
    Reassembler, VideoChunk, fragment_frame, MAX_VIDEO_MEDIA_PLAINTEXT,
};
pub(crate) use packet::MAX_VIDEO_MEDIA_WIRE;

use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex as StdMutex, OnceLock};

/// Latest decoded **remote** frame per active call, for the FFI render pull.
struct FrameSlot {
    frame: RawVideoFrame,
    generation: u64,
}

/// Frames are large; keep at most a handful of call_ids (matches session call media cap).
const MAX_FRAME_REGISTRY_ENTRIES: usize = 8;

fn remote_registry() -> &'static StdMutex<HashMap<String, FrameSlot>> {
    static REG: OnceLock<StdMutex<HashMap<String, FrameSlot>>> = OnceLock::new();
    REG.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn local_registry() -> &'static StdMutex<HashMap<String, FrameSlot>> {
    static REG: OnceLock<StdMutex<HashMap<String, FrameSlot>>> = OnceLock::new();
    REG.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn cap_frame_registry(m: &mut HashMap<String, FrameSlot>, call_id: &str) {
    if m.contains_key(call_id) || m.len() < MAX_FRAME_REGISTRY_ENTRIES {
        return;
    }
    if let Some(old) = m.keys().find(|k| k.as_str() != call_id).cloned() {
        m.remove(&old);
    }
}

/// Publish a freshly decoded **remote** frame for `call_id` (session render loop).
pub fn publish_decoded_frame(call_id: &str, frame: RawVideoFrame) {
    let (width, height) = (frame.width, frame.height);
    let first = remote_registry()
        .lock()
        .ok()
        .map(|m| !m.contains_key(call_id))
        .unwrap_or(false);
    if let Ok(mut m) = remote_registry().lock() {
        cap_frame_registry(&mut m, call_id);
        let next_gen = m.get(call_id).map(|s| s.generation).unwrap_or(0) + 1;
        m.insert(
            call_id.to_string(),
            FrameSlot {
                frame,
                generation: next_gen,
            },
        );
    } else {
        return;
    };
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
    crate::call_pictures::picture_ready();
    if first {
        crate::p2p::native_log::info(
            "call_video",
            format!(
                "first_remote_frame call_id={call_id} {width}x{height}"
            ),
        );
    }
}

/// Publish the latest **local** camera preview frame (before encode).
pub fn publish_local_preview(call_id: &str, frame: RawVideoFrame) {
    let (width, height) = (frame.width, frame.height);
    let first = local_registry()
        .lock()
        .ok()
        .map(|m| !m.contains_key(call_id))
        .unwrap_or(false);
    if let Ok(mut m) = local_registry().lock() {
        cap_frame_registry(&mut m, call_id);
        let frame_gen = m.get(call_id).map(|s| s.generation).unwrap_or(0) + 1;
        m.insert(
            call_id.to_string(),
            FrameSlot {
                frame,
                generation: frame_gen,
            },
        );
    } else {
        return;
    };
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
    crate::call_pictures::picture_ready();
    if first {
        crate::p2p::native_log::info(
            "call_video",
            format!(
                "first_local_preview call_id={call_id} {width}x{height}"
            ),
        );
    }
}

/// Pull the latest decoded **remote** frame if newer than `since_generation`.
pub fn latest_decoded_frame(call_id: &str, since_generation: u64) -> Option<(RawVideoFrame, u64)> {
    pull_frame(remote_registry(), call_id, since_generation)
}

/// Pull the latest **local** preview frame if newer than `since_generation`.
pub fn latest_local_preview(call_id: &str, since_generation: u64) -> Option<(RawVideoFrame, u64)> {
    pull_frame(local_registry(), call_id, since_generation)
}

fn pull_frame(
    reg: &StdMutex<HashMap<String, FrameSlot>>,
    call_id: &str,
    since_generation: u64,
) -> Option<(RawVideoFrame, u64)> {
    let m = reg.lock().ok()?;
    let slot = m.get(call_id)?;
    if slot.generation <= since_generation {
        return None;
    }
    Some((slot.frame.clone(), slot.generation))
}

/// Hard ceiling for downscale — pathological width×height must not OOM.
const MAX_I420_CONVERT_DIM: u32 = 4_096;
const MAX_I420_CONVERT_PIXELS: u64 = 8 * 1024 * 1024;

fn i420_dims_safe(width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && width <= MAX_I420_CONVERT_DIM
        && height <= MAX_I420_CONVERT_DIM
        && (u64::from(width) * u64::from(height)) <= MAX_I420_CONVERT_PIXELS
}

/// Downscale planar I420 so the longest edge is at most `max_edge`.
pub fn i420_downscale_max_edge(frame: &RawVideoFrame, max_edge: u32) -> RawVideoFrame {
    let w = frame.width as usize;
    let h = frame.height as usize;
    if !i420_dims_safe(frame.width, frame.height) {
        return RawVideoFrame {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
    }
    if max_edge == 0 || frame.width.max(frame.height) <= max_edge {
        return frame.clone();
    }
    let edge = frame.width.max(frame.height) as usize;
    let max_edge = max_edge as usize;
    // Multiples of 4 keep the chroma planes even.
    let (dw, dh) = (w * max_edge / edge & !3, h * max_edge / edge & !3);
    if dw == 0 || dh == 0 {
        return frame.clone();
    }
    let y_size = w * h;
    let uv_w = w / 2;
    let uv_h = h / 2;
    let u_off = y_size;
    let v_off = y_size + uv_w * uv_h;
    if frame.data.len() < y_size + 2 * uv_w * uv_h {
        return RawVideoFrame {
            width: dw as u32,
            height: dh as u32,
            data: vec![0u8; dw * dh + 2 * (dw / 2) * (dh / 2)],
        };
    }
    let d = &frame.data;
    let d_uv_w = dw / 2;
    let d_uv_h = dh / 2;
    let mut out = vec![0u8; dw * dh + 2 * d_uv_w * d_uv_h];
    let out_u = dw * dh;
    let out_v = out_u + d_uv_w * d_uv_h;
    // Average all source pixels an output pixel covers: skipping some would make edges jagged
    // and motion shimmer.
    let shrink = |src: &[u8], sw: usize, dst: &mut [u8], dw: usize| {
        let (sh, dh) = (src.len() / sw, dst.len() / dw);
        let spans = |from: usize, to: usize| -> Vec<(usize, usize)> {
            (0..to)
                .map(|i| (i * from / to, ((i + 1) * from).div_ceil(to)))
                .collect()
        };
        let columns = spans(sw, dw);
        let mut sums = vec![0u32; sw];
        if sw == 2 * dw && sh == 2 * dh {
            // Half the size, the most common step: simple enough for the compiler to do many at once.
            for (line, rows) in dst.chunks_exact_mut(dw).zip(src.chunks_exact(2 * sw)) {
                let (top, bottom) = rows.split_at(sw);
                for ((out, t), b) in line.iter_mut().zip(top.chunks_exact(2)).zip(bottom.chunks_exact(2)) {
                    *out = ((u16::from(t[0]) + u16::from(t[1]) + u16::from(b[0]) + u16::from(b[1]) + 2) / 4) as u8;
                }
            }
            return;
        }
        for (line, (top, bottom)) in dst.chunks_exact_mut(dw).zip(spans(sh, dh)) {
            sums.fill(0);
            for row in src[top * sw..bottom * sw].chunks_exact(sw) {
                for (sum, &p) in sums.iter_mut().zip(row) {
                    *sum += u32::from(p);
                }
            }
            for (out, &(left, right)) in line.iter_mut().zip(&columns) {
                let area = ((right - left) * (bottom - top)) as u32;
                let sum: u32 = sums[left..right].iter().sum();
                *out = ((sum + area / 2) / area) as u8;
            }
        }
    };
    shrink(&d[..y_size], w, &mut out[..out_u], dw);
    shrink(&d[u_off..v_off], uv_w, &mut out[out_u..out_v], d_uv_w);
    shrink(&d[v_off..v_off + uv_w * uv_h], uv_w, &mut out[out_v..], d_uv_w);
    RawVideoFrame {
        width: dw as u32,
        height: dh as u32,
        data: out,
    }
}

/// Max in-flight partial frames during reassembly, and max buffered complete frames
/// in the jitter buffer. Video tolerates more buffering than audio but we keep this
/// bounded for latency + memory.
pub const DEFAULT_REASSEMBLY_PENDING: usize = 64;
/// Room for a burst after a network stall (~4 s). This adds no delay: every render tick decodes
/// all that is ready and shows the newest. A small cap would drop frames that did arrive, and
/// each drop freezes the picture until the next keyframe.
pub const DEFAULT_VIDEO_JITTER_MAX: usize = 120;
/// Lag at which a slow decoder skips ahead. Above what playout and flow control allow by design.
const MAX_LAG_MS: i64 = 900;
/// How long one "decoder is behind" counts. It is repeated every [`flow::ACK_INTERVAL`], so a lost
/// "not behind any more" cannot stop the picture.
const BEHIND_FOR: std::time::Duration = std::time::Duration::from_millis(350);
/// How long a keyframe may take to arrive, and how soon after one that has arrived the next
/// request is a new one.
const KEYFRAME_TAKES: std::time::Duration = std::time::Duration::from_millis(1_500);
const ANSWER_AGAIN: std::time::Duration = std::time::Duration::from_millis(500);
/// `MediaFrame.flags` for an acknowledgement; its payload is the newest complete frame sequence.
/// Too short to be a video chunk, so versions that do not know it drop it.
const FLAG_ACK: u8 = 0x01;
/// With [`FLAG_ACK`]: the decoder cannot keep up. Versions that do not know it ignore it.
const FLAG_BEHIND: u8 = 0x04;
/// With [`FLAG_ACK`]: a keyframe is needed. The same request also goes over the connect session,
/// which older versions listen to, but which can be slow or gone while the media path works.
const FLAG_NEEDS_KEYFRAME: u8 = 0x08;
/// How often it is repeated.
const ASK_KEYFRAME_EVERY: std::time::Duration = std::time::Duration::from_millis(400);
/// `MediaFrame.ts` is the capture time in milliseconds of the sender's clock.
const FLAG_CAPTURE_TIME: u8 = 0x02;

/// The first number no frame of this app run has used yet, before the offset of the call.
static NEXT_FRAME_SEQ: AtomicU32 = AtomicU32::new(0);

/// First frame number for a new sender. The peer keeps its session when our camera starts again and
/// drops numbers it has passed, so they go on from the app's clock instead of from 0.
fn first_frame_seq() -> u32 {
    /// More than any camera makes: the numbers of an earlier sender stay behind the clock.
    const PER_SECOND: u128 = 128;
    let clock = playout::app_clock_start().elapsed().as_millis() * PER_SECOND / 1000;
    (clock as u32).max(NEXT_FRAME_SEQ.load(Ordering::Relaxed))
}

/// Where a call's frame numbers and capture times start: random, and the same for all its
/// sessions, so a new one goes on from the last. Older apps cannot follow a number that starts
/// over, so both stay in the lower half of the range.
fn call_offsets(call_id: &str) -> (u32, u32) {
    static SECRET: OnceLock<[u8; 32]> = OnceLock::new();
    let secret = SECRET.get_or_init(|| {
        let mut secret = [0u8; 32];
        OsRng.fill_bytes(&mut secret);
        secret
    });
    let hash = Sha256::new().chain_update(secret).chain_update(call_id).finalize();
    let half = |at: usize| u32::from_le_bytes([hash[at], hash[at + 1], hash[at + 2], hash[at + 3]]) >> 1;
    (half(0), half(4))
}

/// The video engine for one active call. Not internally locked — the owner drives it
/// from the capture, network, and render paths (typically one task), like
/// `call_media::MediaEngine`. The codecs run beside it, on their own threads (`workers`).
pub struct VideoEngine {
    crypto: MediaCrypto,
    reasm: Reassembler,
    jitter: VideoJitter,
    chunk_data_bytes: usize,
    /// Monotonic per-direction chunk counter — the AES-GCM nonce counter.
    tx_chunk_seq: u64,
    /// Monotonic frame counter for ordering/reassembly.
    tx_frame_seq: u32,
    /// Added to the frame numbers and capture times we send.
    frame_offset: u32,
    capture_offset: u32,
    flow: flow::SendFlow,
    playout: playout::Playout,
    /// Newest complete frame received, and the newest one acknowledged.
    rx_newest: Option<u32>,
    rx_acked: Option<u32>,
    /// Render ticks since the last acknowledgement: with a due frame waiting for a full
    /// decoder, and all.
    decoder_full: (u32, u32),
    /// The last acknowledgement said that our decoder is behind.
    rx_told_behind: bool,
    /// When the peer last said so about its decoder.
    peer_behind_at: Option<std::time::Instant>,
    /// Newest acknowledgement seen. They travel separately, so an older one can come later.
    peer_ack_seq: Option<u64>,
    /// How late the newest decoded frame was, and when its turn is.
    rx_lag_ms: i64,
    rx_turn: Option<std::time::Instant>,
    /// We need a keyframe, and when that was last said.
    rx_needs_keyframe: bool,
    rx_asked_keyframe: Option<std::time::Instant>,
    /// The peer needs a keyframe.
    peer_needs_keyframe: bool,
    /// The last keyframe sent, and when.
    last_keyframe: Option<(u32, std::time::Instant)>,
    #[cfg(test)]
    rx_open_failures: u64,
}

impl VideoEngine {
    pub fn with_params(
        key: impl Into<crate::call_media::CallKey>,
        local_is_a: bool,
        call_id: &str,
        chunk_data_bytes: usize,
        reassembly_pending: usize,
        jitter_max: usize,
    ) -> Self {
        let (frame_offset, capture_offset) = call_offsets(call_id);
        Self {
            crypto: MediaCrypto::with_limits(
                key,
                local_is_a,
                MAX_VIDEO_MEDIA_WIRE,
                MAX_VIDEO_MEDIA_PLAINTEXT,
            ),
            reasm: Reassembler::new(reassembly_pending),
            jitter: VideoJitter::new(jitter_max),
            chunk_data_bytes: chunk_data_bytes.max(1),
            tx_chunk_seq: crate::call_media::first_counter(),
            tx_frame_seq: first_frame_seq(),
            frame_offset,
            capture_offset,
            flow: flow::SendFlow::default(),
            playout: playout::Playout::new(),
            rx_newest: None,
            rx_acked: None,
            decoder_full: (0, 0),
            rx_told_behind: false,
            peer_behind_at: None,
            peer_ack_seq: None,
            rx_lag_ms: 0,
            rx_turn: None,
            rx_needs_keyframe: false,
            rx_asked_keyframe: None,
            peer_needs_keyframe: false,
            last_keyframe: None,
            #[cfg(test)]
            rx_open_failures: 0,
        }
    }

    /// Capture time to pass with a frame to [`Self::seal_frame`].
    pub fn capture_time(&self, taken: std::time::Instant) -> u32 {
        self.playout
            .capture_time(taken)
            .wrapping_add(self.capture_offset)
    }

    /// Send path: fragment one coded picture and seal each chunk into a wire packet.
    pub fn seal_frame(
        &mut self,
        encoded: &EncodedVideoFrame,
        captured: u32,
    ) -> Result<Vec<Vec<u8>>, String> {
        let frame_seq = self.tx_frame_seq.wrapping_add(self.frame_offset);
        self.tx_frame_seq = self.tx_frame_seq.wrapping_add(1);
        NEXT_FRAME_SEQ.fetch_max(self.tx_frame_seq, Ordering::Relaxed);
        let chunks = fragment_frame(frame_seq, encoded, self.chunk_data_bytes);
        let mut wires = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            if self.tx_chunk_seq == u64::MAX {
                return Err("video tx counter exhausted".to_string());
            }
            let media = MediaFrame {
                seq: self.tx_chunk_seq,
                ts: captured,
                flags: FLAG_CAPTURE_TIME,
                payload: chunk.to_payload(),
            };
            self.tx_chunk_seq += 1;
            wires.push(self.crypto.seal(&media)?);
        }
        let bytes = wires.iter().map(Vec::len).sum();
        let now = std::time::Instant::now();
        if encoded.keyframe {
            self.last_keyframe = Some((frame_seq, now));
        }
        self.flow.on_sent(frame_seq, bytes, now);
        Ok(wires)
    }

    /// Sealed acknowledgement for the peer, when there is something new to report: the newest
    /// complete frame, and whether our decoder keeps up. The two are separate on purpose: a slow
    /// path comes and goes, a slow decoder needs a smaller picture for good.
    pub fn take_ack(&mut self) -> Option<Vec<u8>> {
        let (full, ticks) = std::mem::take(&mut self.decoder_full);
        let behind = full * 2 > ticks;
        let asks = self.rx_needs_keyframe
            && self.rx_asked_keyframe.is_none_or(|at| at.elapsed() >= ASK_KEYFRAME_EVERY);
        // Nothing has the number 0 behind it: a request can come before the first frame.
        let newest = self.rx_newest.or(asks.then_some(0))?;
        // Repeated while behind: the sender stops believing it when it is not renewed.
        let news = self.rx_acked != Some(newest) || self.rx_told_behind != behind || behind || asks;
        if !news || self.tx_chunk_seq == u64::MAX {
            return None;
        }
        self.rx_told_behind = behind;
        let mut flags = if behind { FLAG_ACK | FLAG_BEHIND } else { FLAG_ACK };
        if asks {
            flags |= FLAG_NEEDS_KEYFRAME;
            self.rx_needs_keyframe = false;
            self.rx_asked_keyframe = Some(std::time::Instant::now());
        }
        let media = MediaFrame {
            seq: self.tx_chunk_seq,
            ts: newest,
            flags,
            payload: newest.to_le_bytes().to_vec(),
        };
        self.tx_chunk_seq += 1;
        self.rx_acked = Some(newest);
        self.crypto.seal(&media).ok()
    }

    /// The peer cannot decode as fast as we send.
    pub fn peer_behind(&self) -> bool {
        self.peer_behind_at
            .is_some_and(|at| at.elapsed() < BEHIND_FOR)
    }

    /// False while the path to the peer or its decoder is backed up: skip capture frames before encoding.
    pub fn can_send(&mut self) -> bool {
        !self.peer_behind() && self.flow.can_send(std::time::Instant::now())
    }

    /// The frames on the way are lost with their path.
    pub fn restart_flow(&mut self) {
        self.flow.restart();
    }

    /// The pictures share their path with the voice, and what queues there holds it up.
    pub fn set_voice_first(&mut self, yes: bool) {
        self.flow.set_voice_first(yes);
    }

    /// Nothing at all gets through at the moment, or did not until now.
    pub fn set_paused(&mut self, yes: bool) {
        self.flow.set_paused(yes);
    }

    /// The path's time without a queue, as far as known.
    pub fn best_rtt(&self) -> std::time::Duration {
        self.flow.best_rtt()
    }

    /// Bits per second that arrive right now.
    pub fn present_bps(&self) -> u32 {
        self.flow.present_bps(std::time::Instant::now())
    }

    /// The peer asked for a keyframe with an acknowledgement.
    pub fn take_peer_needs_keyframe(&mut self) -> bool {
        std::mem::take(&mut self.peer_needs_keyframe)
    }

    /// The last keyframe may still arrive, or came too late for the request that is here now. A
    /// second one would only make a slow path slower. `rtt`: what the path takes now.
    pub fn keyframe_under_way(&self, rtt: std::time::Duration) -> bool {
        let takes = KEYFRAME_TAKES.max(rtt * 3);
        self.last_keyframe.is_some_and(|(seq, at)| {
            at.elapsed() < if self.flow.has_arrived(seq) { ANSWER_AGAIN } else { takes }
        })
    }

    /// The pictures on the way are given up; the path stays.
    pub fn abandon_flow(&mut self) {
        self.flow.abandon();
    }

    pub fn queue_delay(&self) -> std::time::Duration {
        self.flow.queue_delay(std::time::Instant::now())
    }

    /// The connect session's best time to the peer and back while it carries the pictures, and
    /// how much longer it takes now.
    pub fn set_session_path(&mut self, path: Option<(std::time::Duration, std::time::Duration)>) {
        self.flow.set_path(path);
    }

    /// What the path has been able to carry lately, in bits per second. `None`: not known yet.
    pub fn delivered_bps(&self) -> Option<u32> {
        self.flow.delivered_bps(std::time::Instant::now())
    }

    /// True once after the way to the peer has turned out to be longer than before.
    pub fn take_longer_way(&mut self) -> bool {
        self.flow.take_longer_way()
    }

    /// Every picture is sent this often, one copy after the other.
    pub fn set_copies(&mut self, copies: u32) {
        self.flow.set_spread(crate::call_direct::NEXT_COPY_AFTER * copies.saturating_sub(1));
    }

    /// What the path takes there and back now: a missing picture may be sent again.
    pub fn set_rtt(&mut self, rtt: std::time::Duration) {
        self.jitter.set_rtt(rtt);
    }

    /// Codec bytes per packet for the frames that follow.
    pub fn set_chunk_bytes(&mut self, bytes: usize) {
        self.chunk_data_bytes = bytes.max(1);
    }

    /// Network path: open one received wire chunk and feed it to reassembly. When a
    /// frame completes it is queued in the jitter buffer. Decrypt failures are
    /// counted and dropped (no plaintext leakage), matching the voice engine.
    pub fn on_wire(&mut self, wire: &[u8]) -> Result<(), String> {
        let media = match self.crypto.open(wire) {
            Ok(m) => m,
            Err(e) => {
                #[cfg(test)]
                {
                    self.rx_open_failures += 1;
                }
                return Err(e);
            }
        };
        if media.flags & FLAG_ACK != 0 {
            if self.peer_ack_seq.is_none_or(|newest| media.seq > newest) {
                self.peer_ack_seq = Some(media.seq);
                self.peer_behind_at =
                    (media.flags & FLAG_BEHIND != 0).then(std::time::Instant::now);
            }
            self.peer_needs_keyframe |= media.flags & FLAG_NEEDS_KEYFRAME != 0;
            let seq = media.payload.as_slice().try_into().map_err(|_| "bad video ack")?;
            self.flow
                .on_ack(u32::from_le_bytes(seq), std::time::Instant::now());
            return Ok(());
        }
        let chunk = VideoChunk::from_payload(&media.payload)?;
        if let Some((frame_seq, encoded)) = self.reasm.push(chunk) {
            self.rx_newest = Some(self.rx_newest.map_or(frame_seq, |n| n.max(frame_seq)));
            if media.flags & FLAG_CAPTURE_TIME != 0 {
                self.playout
                    .on_frame(frame_seq, media.ts, std::time::Instant::now());
            }
            self.jitter.push(frame_seq, encoded);
        }
        Ok(())
    }

    /// Next coded picture whose turn has come, for the decoder. `None` when nothing is due, or
    /// a frame is missing, or a keyframe is needed first.
    pub fn next_due(&mut self) -> Option<EncodedVideoFrame> {
        self.rx_turn = None;
        if let Some(seq) = self.jitter.next_ready() {
            if !self.playout.should_decode(seq, std::time::Instant::now()) {
                return None;
            }
            self.rx_turn = self.playout.turn(seq);
            let now = std::time::Instant::now();
            self.rx_lag_ms = self.playout.lag_ms(seq, now);
            self.playout.on_shown(seq);
        }
        self.jitter.pop()
    }

    /// When the picture from [`Self::next_due`] should be seen.
    pub fn turn(&self) -> Option<std::time::Instant> {
        self.rx_turn
    }

    /// A new decoder starts empty: go on from a keyframe.
    pub fn restart_decoder(&mut self) {
        self.jitter.skip_to_newest_keyframe();
        self.rx_needs_keyframe = true;
    }

    /// The decoder failed: only a keyframe helps.
    pub fn note_decoder_failed(&mut self) {
        self.rx_needs_keyframe = true;
    }

    /// How late the newest decoded frame was, compared with the best path so far.
    pub fn lag_ms(&self) -> i64 {
        self.rx_lag_ms
    }

    /// Call once per render tick with whether the decoder has room for another frame. A decoder
    /// that is full while the next frame is due is behind, unless the network has just delivered many
    /// at once: a smaller picture would not help against that. Once that is visible lag, the backlog
    /// is dropped and the picture goes on from a keyframe: a call shows what happens now, not
    /// everything that happened.
    pub fn note_decoder(&mut self, has_room: bool) {
        let now = std::time::Instant::now();
        let waiting = self
            .jitter
            .next_ready()
            .filter(|&seq| !has_room && self.playout.is_due(seq, now));
        self.decoder_full.0 += u32::from(waiting.is_some() && !self.playout.catches_up(now));
        self.decoder_full.1 += 1;
        if waiting.is_some_and(|seq| self.playout.lag_ms(seq, now) > MAX_LAG_MS) {
            self.jitter.skip_to_newest_keyframe();
        }
    }

    /// True when the jitter buffer needs a peer keyframe (loss / late join).
    pub fn take_keyframe_request(&mut self) -> bool {
        let needed = self.jitter.take_keyframe_request();
        self.rx_needs_keyframe |= needed;
        needed
    }

    #[cfg(test)]
    pub fn open_failures(&self) -> u64 {
        self.rx_open_failures
    }

    #[cfg(test)]
    pub(crate) fn set_tx_chunk_seq_for_test(&mut self, v: u64) {
        self.tx_chunk_seq = v;
    }
}

pub type Codecs = (Box<dyn VideoEncoder>, Box<dyn VideoDecoder>);

/// H.264 encoder/decoder pair for calls: the device's video hardware on Android, iPhone and Mac
/// (with OpenH264 behind it), OpenH264 elsewhere.
#[cfg(not(target_arch = "wasm32"))]
pub fn create_h264_codecs() -> Result<Codecs, String> {
    #[cfg(any(target_os = "android", target_vendor = "apple"))]
    return Ok((
        Box::new(recover::RecoveringEncoder::new(
            Box::new(|| Box::new(HardwareEncoder::new())),
            Box::new(codec_h264::H264Encoder::new()?),
        )),
        Box::new(recover::RecoveringDecoder::new(
            Box::new(|| Box::new(HardwareDecoder::new())),
            Box::new(codec_h264::H264Decoder::new()?),
        )),
    ));
    #[cfg(not(any(target_os = "android", target_vendor = "apple")))]
    Ok((
        Box::new(codec_h264::H264Encoder::new()?),
        Box::new(codec_h264::H264Decoder::new()?),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An engine with its codecs, run in step.
    struct Rig {
        engine: VideoEngine,
        encoder: Box<dyn VideoEncoder>,
        decoder: Box<dyn VideoDecoder>,
    }

    impl Rig {
        fn new(
            key: &[u8; 32],
            local_is_a: bool,
            encoder: Box<dyn VideoEncoder>,
            decoder: Box<dyn VideoDecoder>,
            chunk_data_bytes: usize,
            reassembly_pending: usize,
            jitter_max: usize,
        ) -> Self {
            Self {
                engine: VideoEngine::with_params(
                    key,
                    local_is_a,
                    "call",
                    chunk_data_bytes,
                    reassembly_pending,
                    jitter_max,
                ),
                encoder,
                decoder,
            }
        }

        fn new_h264(local_is_a: bool) -> Result<Self, String> {
            let (encoder, decoder) = create_h264_codecs()?;
            Ok(Self::new(&key(), local_is_a, encoder, decoder, 1024, 8, 16))
        }

        fn on_capture(&mut self, f: &RawVideoFrame, key: bool) -> Result<Vec<Vec<u8>>, String> {
            let mut wires = Vec::new();
            for (captured, coded) in self.encoder.encode(f, key, self.engine.capture_time(std::time::Instant::now()))? {
                wires.extend(self.engine.seal_frame(&coded, captured)?);
            }
            Ok(wires)
        }

        /// Decode all that is due; the newest picture is the one shown.
        fn on_render(&mut self) -> Result<Option<RawVideoFrame>, String> {
            let mut newest = None;
            while let Some(coded) = self.engine.next_due() {
                newest = self.decoder.decode(&coded)?.or(newest);
            }
            Ok(newest)
        }

        /// Like `on_render`, once the next picture's turn has come. On a busy machine pictures
        /// arrive unevenly, and one may wait a little.
        fn on_next_render(&mut self) -> Option<RawVideoFrame> {
            while let Some(seq) = self.engine.jitter.next_ready()
                && !self.engine.playout.should_decode(seq, std::time::Instant::now())
            {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            self.on_render().unwrap()
        }
    }

    impl std::ops::Deref for Rig {
        type Target = VideoEngine;
        fn deref(&self) -> &VideoEngine {
            &self.engine
        }
    }

    impl std::ops::DerefMut for Rig {
        fn deref_mut(&mut self) -> &mut VideoEngine {
            &mut self.engine
        }
    }

    fn key() -> [u8; 32] {
        let mut k = [0u8; 32];
        for (i, b) in k.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(7).wrapping_add(1);
        }
        k
    }

    fn frame(w: u32, h: u32, fill: u8, len: usize) -> RawVideoFrame {
        RawVideoFrame {
            width: w,
            height: h,
            data: vec![fill; len],
        }
    }

    #[test]
    fn restarted_video_continues_the_counter() {
        let picture = EncodedVideoFrame { keyframe: true, data: vec![7; 5_000] };
        let start = |local_is_a| VideoEngine::with_params(&key(), local_is_a, "call", 1024, 8, 16);
        let mut seen = std::collections::HashSet::new();
        let mut note = |wire: &[u8]| assert!(seen.insert(wire[..9].to_vec()));
        for _ in 0..5 {
            let (mut a, mut b) = (start(true), start(false));
            for _ in 0..10 {
                // Pictures and acknowledgements share one counter, on both sides.
                let (from_a, from_b) =
                    (a.seal_frame(&picture, 0).unwrap(), b.seal_frame(&picture, 0).unwrap());
                from_a.iter().for_each(|w| b.on_wire(w).unwrap());
                from_b.iter().for_each(|w| a.on_wire(w).unwrap());
                let acks = [a.take_ack().unwrap(), b.take_ack().unwrap()];
                from_a.iter().chain(&from_b).chain(&acks).for_each(|w| note(w));
            }
        }
    }

    #[test]
    fn picture_returns_after_the_sender_restarts() {
        let (mut a, mut b) = (engine_a(), engine_b());
        let mut before = Vec::new();
        for i in 0..40u8 {
            before.extend(a.on_capture(&frame(16, 16, i, 20), i == 0).unwrap());
        }
        // The last one is still under way when the sender restarts.
        let shown = &before[..before.len() - 1];
        shown.iter().for_each(|w| b.on_wire(w).unwrap());
        while b.on_next_render().is_some() {}
        for i in 100..103u8 {
            let mut a = engine_a();
            for (picture, key) in [(i, true), (i + 50, false)] {
                for w in &a.on_capture(&frame(16, 16, picture, 20), key).unwrap() {
                    b.on_wire(w).unwrap();
                }
                assert_eq!(b.on_next_render().unwrap(), frame(16, 16, picture, 20));
            }
            assert!(b.lag_ms() < MAX_LAG_MS);
            // Pictures from before the restart do not play again.
            before.iter().for_each(|w| b.on_wire(w).unwrap());
            assert!(b.on_next_render().is_none());
        }
        assert!(!b.take_keyframe_request());
    }

    #[test]
    fn picture_returns_after_many_quick_restarts() {
        let mut b = engine_b();
        for restarts in 0..4u8 {
            for _ in 0..8 {
                engine_a();
            }
            let mut a = engine_a();
            for i in 0..200u8 {
                for w in &a.on_capture(&frame(16, 16, i, 20), i == 0).unwrap() {
                    b.on_wire(w).unwrap();
                }
                assert_eq!(b.on_next_render().unwrap(), frame(16, 16, i, 20), "{restarts}");
            }
        }
    }

    #[test]
    fn sessions_of_a_call_share_their_offsets() {
        let offsets = |call_id| {
            let e = VideoEngine::with_params(&key(), true, call_id, 1024, 8, 16);
            (e.frame_offset, e.capture_offset)
        };
        let (one, other) = (offsets("one"), offsets("other"));
        assert_eq!(one, offsets("one"));
        assert!(one.0 != other.0 && one.1 != other.1 && one.0 != one.1);
        assert!([one.0, one.1, other.0, other.1].iter().all(|&o| o < 1 << 31));
    }

    #[test]
    fn a_keyframe_is_asked_for_and_sent_once() {
        let (mut a, mut b) = (engine_a(), engine_b());
        let rtt = std::time::Duration::ZERO;
        let mut wires = Vec::new();
        for i in 0..3u8 {
            wires = a.on_capture(&frame(16, 16, i, 20), i == 0).unwrap();
        }
        assert!(b.take_ack().is_none());
        // The decoder starts with nothing: it never saw the first frames.
        b.note_decoder_failed();
        let ask = b.take_ack().expect("a request goes out before any picture has come");
        assert!(b.take_ack().is_none(), "not again at once");
        a.on_wire(&ask).unwrap();
        assert!(a.take_peer_needs_keyframe());
        assert!(!a.take_peer_needs_keyframe());
        // What is on the way answers the request already.
        assert!(a.keyframe_under_way(rtt));
        wires.iter().for_each(|w| b.on_wire(w).unwrap());
        a.on_wire(&b.take_ack().unwrap()).unwrap();
        assert!(!a.take_peer_needs_keyframe());
        std::thread::sleep(ANSWER_AGAIN);
        assert!(!a.keyframe_under_way(rtt), "it has arrived and did not help");
    }

    #[test]
    fn i420_convert_rejects_pathological_dimensions() {
        let down = i420_downscale_max_edge(
            &RawVideoFrame {
                width: 4096,
                height: 4096,
                data: vec![0u8; 4],
            },
            320,
        );
        assert!(down.data.is_empty());
        let down = i420_downscale_max_edge(
            &RawVideoFrame {
                width: MAX_I420_CONVERT_DIM + 1,
                height: 32,
                data: vec![0u8; 4],
            },
            320,
        );
        assert_eq!((down.width, down.height), (0, 0));
        assert!(down.data.is_empty());
    }

    #[test]
    fn downscale_keeps_shape_and_averages() {
        let (w, h) = (1280usize, 720usize);
        let mut data = vec![90u8; w * h * 3 / 2];
        for (i, y) in data[..w * h].iter_mut().enumerate() {
            *y = if i % w % 2 == 0 { 0 } else { 200 };
        }
        let full = RawVideoFrame { width: 1280, height: 720, data };
        for (edge, size) in [(960, (960, 540)), (640, (640, 360)), (320, (320, 180))] {
            let small = i420_downscale_max_edge(&full, edge);
            assert_eq!((small.width, small.height), size);
            let luma = (size.0 * size.1) as usize;
            assert_eq!(small.data.len(), luma * 3 / 2);
            assert!(small.data[luma..].iter().all(|&c| c == 90));
        }
        let half = i420_downscale_max_edge(&full, 640);
        assert!(half.data[..640 * 360].iter().all(|&y| y == 100));
    }

    fn engine_a() -> Rig {
        // Small chunk size so multi-chunk frames are exercised.
        Rig::new(
            &key(),
            true,
            Box::new(NullVideoCodec),
            Box::new(NullVideoCodec),
            16,
            8,
            16,
        )
    }
    fn engine_b() -> Rig {
        Rig::new(
            &key(),
            false,
            Box::new(NullVideoCodec),
            Box::new(NullVideoCodec),
            16,
            8,
            16,
        )
    }

    #[test]
    fn production_chunk_bytes_round_trip() {
        let mut a = Rig::new(
            &key(),
            true,
            Box::new(NullVideoCodec),
            Box::new(NullVideoCodec),
            16 * 1024,
            8,
            16,
        );
        let mut b = Rig::new(
            &key(),
            false,
            Box::new(NullVideoCodec),
            Box::new(NullVideoCodec),
            16 * 1024,
            8,
            16,
        );
        let f = frame(640, 480, 0xCD, 48 * 1024);
        for w in a.on_capture(&f, true).unwrap() {
            b.on_wire(&w).unwrap();
        }
        assert_eq!(b.on_render().unwrap().unwrap(), f);
        assert_eq!(b.open_failures(), 0);
    }

    #[test]
    fn round_trip_multichunk_frame() {
        let mut a = engine_a();
        let mut b = engine_b();
        // 100-byte payload at 16 bytes/chunk → 7 chunks (plus 8-byte null header).
        let f = frame(640, 480, 0xAB, 100);
        let wires = a.on_capture(&f, true).unwrap();
        assert!(wires.len() > 1, "frame must fragment into multiple chunks");
        for w in &wires {
            b.on_wire(w).unwrap();
        }
        let got = b.on_render().unwrap().expect("a frame should render");
        assert_eq!(got, f, "reassembled+decoded frame must match the original");
        assert_eq!(b.open_failures(), 0);
    }

    #[test]
    fn chunks_out_of_order_still_reassemble() {
        let mut a = engine_a();
        let mut b = engine_b();
        let f = frame(320, 240, 0x5C, 70);
        let mut wires = a.on_capture(&f, true).unwrap();
        wires.reverse(); // deliver chunks last-first
        for w in &wires {
            b.on_wire(w).unwrap();
        }
        assert_eq!(b.on_render().unwrap().unwrap(), f);
    }

    #[test]
    fn frames_render_in_order() {
        let mut a = engine_a();
        let mut b = engine_b();
        let f0 = frame(16, 16, 1, 20);
        let f1 = frame(16, 16, 2, 20);
        let f2 = frame(16, 16, 3, 20);
        for f in [&f0, &f1, &f2] {
            for w in &a.on_capture(f, true).unwrap() {
                b.on_wire(w).unwrap();
            }
        }
        // Everything that is ready is decoded; only the newest picture is shown.
        assert_eq!(b.on_render().unwrap().unwrap(), f2);
        assert!(b.on_render().unwrap().is_none());
        for w in &a.on_capture(&f0, false).unwrap() {
            b.on_wire(w).unwrap();
        }
        assert_eq!(b.on_render().unwrap().unwrap(), f0);
    }

    #[test]
    fn burst_after_a_stall_is_all_decoded() {
        let mut a = engine_a();
        let mut b = Rig::new(
            &key(),
            false,
            Box::new(NullVideoCodec),
            Box::new(NullVideoCodec),
            64,
            DEFAULT_REASSEMBLY_PENDING,
            DEFAULT_VIDEO_JITTER_MAX,
        );
        for i in 0..100u8 {
            for w in &a.on_capture(&frame(16, 16, i, 20), i == 0).unwrap() {
                b.on_wire(w).unwrap();
            }
        }
        let mut last = None;
        while let Some(f) = b.on_render().unwrap() {
            last = Some(f);
        }
        assert_eq!(last.unwrap(), frame(16, 16, 99, 20));
        assert!(!b.take_keyframe_request());
    }

    #[test]
    fn acknowledgement_reaches_the_sender_once() {
        let mut a = engine_a();
        let mut b = engine_b();
        assert!(b.take_ack().is_none());
        for w in &a.on_capture(&frame(16, 16, 1, 20), true).unwrap() {
            b.on_wire(w).unwrap();
        }
        let ack = b.take_ack().unwrap();
        assert!(b.take_ack().is_none());
        a.on_wire(&ack).unwrap();
        assert!(a.can_send());
        assert!(a.on_render().unwrap().is_none());
    }

    #[test]
    fn slow_decoder_is_reported_to_the_sender() {
        let mut a = engine_a();
        let mut b = engine_b();
        let send = |a: &mut Rig, b: &mut Rig, captured: u32| {
            let coded = a.encoder.encode(&frame(16, 16, 1, 20), true, captured).unwrap();
            for w in &a.engine.seal_frame(&coded[0].1, captured).unwrap() {
                b.on_wire(w).unwrap();
            }
        };
        send(&mut a, &mut b, 5_000);
        b.next_due().unwrap();
        b.note_decoder(false);
        a.on_wire(&b.take_ack().unwrap()).unwrap();
        assert!(!a.peer_behind(), "full, but nothing is waiting");
        send(&mut a, &mut b, 5_000);
        b.note_decoder(true);
        b.note_decoder(false);
        a.on_wire(&b.take_ack().unwrap()).unwrap();
        assert!(!a.peer_behind(), "full for a moment only");
        b.note_decoder(false);
        a.on_wire(&b.take_ack().unwrap()).unwrap();
        assert!(a.peer_behind() && !a.can_send());
        b.note_decoder(false);
        let still_behind = b.take_ack().expect("repeated while behind");
        b.note_decoder(true);
        a.on_wire(&b.take_ack().unwrap()).unwrap();
        assert!(!a.peer_behind() && a.can_send());
        assert!(b.take_ack().is_none());
        a.on_wire(&still_behind).unwrap();
        assert!(!a.peer_behind(), "an older report that comes late changes nothing");
        // The report that it caught up is lost.
        b.note_decoder(false);
        a.on_wire(&b.take_ack().unwrap()).unwrap();
        assert!(!a.can_send());
        std::thread::sleep(BEHIND_FOR);
        assert!(a.can_send());
    }

    #[test]
    fn dropped_chunk_drops_only_that_frame() {
        let mut a = engine_a();
        let mut b = engine_b();
        let f0 = frame(16, 16, 7, 50); // multi-chunk
        let f1 = frame(16, 16, 8, 50);
        let w0 = a.on_capture(&f0, true).unwrap();
        let w1 = a.on_capture(&f1, true).unwrap();
        // Deliver f0 missing its 2nd chunk; deliver all of f1.
        for (i, w) in w0.iter().enumerate() {
            if i == 1 {
                continue;
            }
            b.on_wire(w).unwrap();
        }
        for w in &w1 {
            b.on_wire(w).unwrap();
        }
        // f0 never completes; the buffer recovers to the next keyframe (f1).
        let rendered = b
            .on_render()
            .unwrap()
            .expect("f1 should render after f0 loss");
        assert_eq!(rendered, f1);
    }

    #[test]
    fn waits_for_keyframe_before_first_render() {
        // A real codec: only the first frame is a keyframe; the rest are deltas.
        struct DeltaCodec {
            sent_keyframe: bool,
        }
        impl VideoEncoder for DeltaCodec {
            fn encode(
                &mut self,
                frame: &RawVideoFrame,
                force: bool,
                captured: u32,
            ) -> Result<Vec<(u32, EncodedVideoFrame)>, String> {
                let keyframe = force || !self.sent_keyframe;
                self.sent_keyframe = true;
                let mut data = Vec::new();
                data.extend_from_slice(&frame.width.to_le_bytes());
                data.extend_from_slice(&frame.height.to_le_bytes());
                data.extend_from_slice(&frame.data);
                Ok(vec![(captured, EncodedVideoFrame { keyframe, data })])
            }
        }
        impl VideoDecoder for DeltaCodec {
            fn decode(&mut self, f: &EncodedVideoFrame) -> Result<Option<RawVideoFrame>, String> {
                let w = u32::from_le_bytes(f.data[0..4].try_into().unwrap());
                let h = u32::from_le_bytes(f.data[4..8].try_into().unwrap());
                Ok(Some(RawVideoFrame {
                    width: w,
                    height: h,
                    data: f.data[8..].to_vec(),
                }))
            }
        }
        let mut a = Rig::new(
            &key(),
            true,
            Box::new(DeltaCodec {
                sent_keyframe: false,
            }),
            Box::new(DeltaCodec {
                sent_keyframe: false,
            }),
            64,
            8,
            16,
        );
        let mut b = Rig::new(
            &key(),
            false,
            Box::new(DeltaCodec {
                sent_keyframe: false,
            }),
            Box::new(DeltaCodec {
                sent_keyframe: false,
            }),
            64,
            8,
            16,
        );
        let kf = frame(16, 16, 1, 10); // keyframe
        let delta = frame(16, 16, 2, 10); // delta
        let wkf = a.on_capture(&kf, false).unwrap();
        let wdelta = a.on_capture(&delta, false).unwrap();
        // Deliver only the delta first → nothing renders (no keyframe yet) + request raised.
        for w in &wdelta {
            b.on_wire(w).unwrap();
        }
        assert!(
            b.on_render().unwrap().is_none(),
            "must not render a delta before a keyframe"
        );
        assert!(
            b.take_keyframe_request(),
            "should request a keyframe while stalled"
        );
        // Now deliver the keyframe → both decode, and the newer picture shows.
        for w in &wkf {
            b.on_wire(w).unwrap();
        }
        assert_eq!(b.on_render().unwrap().unwrap(), delta);
    }

    #[test]
    fn tampered_wire_is_rejected() {
        let mut a = engine_a();
        let mut b = engine_b();
        let mut wires = a.on_capture(&frame(8, 8, 4, 10), true).unwrap();
        let last = wires[0].len() - 1;
        wires[0][last] ^= 0xFF; // corrupt GCM tag of the first chunk
        assert!(b.on_wire(&wires[0]).is_err());
        assert_eq!(b.open_failures(), 1);
    }

    /// Full pipeline with the real H.264 codec across two engines: encode → fragment
    /// → seal → wire → open → reassemble → keyframe-aware jitter → decode → render.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn h264_full_pipeline_two_engines() {
        let (w, h) = (96u32, 64u32);
        fn i420(w: u32, h: u32, t: u8) -> RawVideoFrame {
            let (w, h) = (w as usize, h as usize);
            let mut data = vec![128u8; w * h + 2 * ((w / 2) * (h / 2))];
            for (i, b) in data[..w * h].iter_mut().enumerate() {
                *b = (i as u8).wrapping_add(t);
            }
            RawVideoFrame {
                width: w as u32,
                height: h as u32,
                data,
            }
        }
        let mut a = Rig::new_h264(true).expect("h264 a");
        let mut b = Rig::new_h264(false).expect("h264 b");

        let mut rendered = None;
        for t in 0..3u8 {
            // First frame forces a keyframe so the receiver can start.
            let wires = a.on_capture(&i420(w, h, t * 20), t == 0).unwrap();
            for wire in &wires {
                b.on_wire(wire).unwrap();
            }
            if let Some(frame) = b.on_render().unwrap() {
                rendered = Some(frame);
            }
        }
        let frame = rendered.expect("a frame should decode through the full pipeline");
        assert_eq!((frame.width, frame.height), (w, h));
        assert_eq!(b.open_failures(), 0);
    }

    #[test]
    fn wrong_key_cannot_open() {
        let mut a = engine_a();
        let mut other = key();
        other[0] ^= 0xFF;
        let mut b = Rig::new(
            &other,
            false,
            Box::new(NullVideoCodec),
            Box::new(NullVideoCodec),
            16,
            8,
            16,
        );
        let wires = a.on_capture(&frame(8, 8, 9, 10), true).unwrap();
        for w in &wires {
            assert!(b.on_wire(w).is_err());
        }
    }

    #[test]
    fn tx_chunk_counter_exhaustion_rejects_capture() {
        let mut a = engine_a();
        a.set_tx_chunk_seq_for_test(u64::MAX);
        assert!(
            a.on_capture(&frame(8, 8, 1, 10), true)
                .unwrap_err()
                .contains("counter exhausted")
        );
    }

    #[test]
    fn frame_registry_evicts_when_capped() {
        if let Ok(mut m) = remote_registry().lock() {
            m.clear();
        }
        let tiny = RawVideoFrame {
            width: 2,
            height: 2,
            data: vec![0u8; 6],
        };
        for i in 0..(MAX_FRAME_REGISTRY_ENTRIES + 5) {
            publish_decoded_frame(&format!("call-{i}"), tiny.clone());
        }
        let len = remote_registry().lock().map(|g| g.len()).unwrap_or(usize::MAX);
        assert!(
            len <= MAX_FRAME_REGISTRY_ENTRIES,
            "remote frame registry grew past cap: {len}"
        );
        if let Ok(mut m) = remote_registry().lock() {
            m.clear();
        }
    }
}
