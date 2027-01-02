//! Native call **voice** media engine (codec-agnostic, transport-agnostic).
//!
//! Pipeline (see `docs/GHALBOL_CALL_NATIVE_V2.md`):
//! ```text
//! capture PCM ─▶ encode ─▶ seal (identity key) ─▶ wire bytes ─▶ [transport]
//! [transport] ─▶ wire bytes ─▶ open ─▶ jitter buffer (decode, conceal, adapt delay) ─▶ playout PCM
//! ```
//! This module owns encode/decode, per-frame crypto, and the jitter buffer.
//! Audio device I/O and echo cancellation live beside this engine. The session
//! feeds speaker audio into the canceller before it encodes the microphone. `loudness` raises voices for a
//! phone's loudspeaker, unless `nearness` hears that the two devices are close together.

mod aec;
mod android_audio;
mod audio_device;
mod catch_up;
mod codec;
mod crypto;
#[cfg(target_os = "ios")]
mod ios_audio;
mod jitter;
mod loudness;
mod loudspeaker;
pub(crate) mod missing_sound;
mod nearness;
#[cfg(target_os = "android")]
mod note_track;
mod session;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod sound_blocks;
mod spectrum;

pub(crate) use audio_device::LinearResampler;
pub use audio_device::default_audio_backend;
#[cfg(target_os = "android")]
pub use audio_device::set_android_audio_ready;

/// True after `:p2p` JNI init (`initAndroidAudio`) — video capture reuses the same Context.
#[cfg(target_os = "android")]
pub fn android_p2p_context_ready() -> bool {
    audio_device::is_android_audio_ready()
}
#[cfg(target_os = "android")]
pub use android_audio::{CallAudioRoute, reroute_call};
#[cfg(target_os = "android")]
pub(crate) use android_audio::{app_in_front, note_way};
#[cfg(target_os = "android")]
pub(crate) use note_track::NoteTrack;
#[cfg(target_os = "ios")]
pub use ios_audio::{CallAudioRoute, reopen_call_sound, reroute_call};
pub(crate) use aec::CallAec;
pub use loudspeaker::{
    begin_call, call_has_video, choose_loudspeaker, loudspeaker_is_a_choice, loudspeaker_on,
};
#[cfg(test)]
pub use codec::NullCodec;
pub use codec::{
    AudioCodec, FRAME_MS, FRAME_SAMPLES, OpusDecoderCodec, OpusEncoderCodec, SAMPLE_RATE_HZ,
};
pub use session::{MediaControls, run_media_session};

use std::sync::Arc;

pub use crypto::CallKey;
pub(crate) use crypto::{MediaCrypto, first_counter};

fn log_audio_info(msg: String) {
    crate::p2p::native_log::info("call_audio", &msg);
}

fn log_audio_warn(msg: String) {
    crate::p2p::native_log::warn("call_audio", &msg);
}

use crypto::MAX_AUDIO_CODEC_BYTES;
use jitter::{DecoderFactory, VoiceReceiver};
use neteq::api::clock::SystemClock;

/// One decoded/encoded media frame moving through the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFrame {
    /// Monotonic per-sender counter; also the AES-GCM nonce counter and the
    /// jitter-buffer ordering key.
    pub seq: u64,
    /// Sample-clock timestamp (`seq * FRAME_SAMPLES`) for A/V sync + diagnostics.
    pub ts: u32,
    /// Reserved bit flags (DTX/comfort-noise markers, etc.).
    pub flags: u8,
    /// Codec payload.
    pub payload: Vec<u8>,
}

/// True when the local identity sorts lexicographically lower than the peer —
/// used to pick opposite crypto directions on the two sides (see [`crypto`]).
pub fn local_is_a(local_identity_wire: &str, peer_identity_wire: &str) -> bool {
    use crate::public_key_util::normalize_contact_identity_wire;
    let a = normalize_contact_identity_wire(local_identity_wire)
        .unwrap_or_else(|_| local_identity_wire.trim().to_ascii_lowercase());
    let b = normalize_contact_identity_wire(peer_identity_wire)
        .unwrap_or_else(|_| peer_identity_wire.trim().to_ascii_lowercase());
    a < b
}

/// The voice engine for one active call. Not internally locked — the owner drives
/// it from the capture, network, and playout paths (typically one task).
pub struct MediaEngine {
    crypto: MediaCrypto,
    encoder: Box<dyn AudioCodec>,
    receiver: VoiceReceiver,
    tx_seq: u64,
    #[cfg(test)]
    rx_count: u64,
    #[cfg(test)]
    rx_open_failures: u64,
}

impl MediaEngine {
    pub fn new(
        key: impl Into<CallKey>,
        local_is_a: bool,
        encoder: Box<dyn AudioCodec>,
        decoder: DecoderFactory,
    ) -> Result<Self, String> {
        Ok(Self {
            crypto: MediaCrypto::new(key, local_is_a),
            encoder,
            receiver: VoiceReceiver::new(decoder, Arc::new(SystemClock))?,
            tx_seq: first_counter(),
            #[cfg(test)]
            rx_count: 0,
            #[cfg(test)]
            rx_open_failures: 0,
        })
    }

    /// Production engine using Opus (Voip + FEC) encoder/decoder.
    pub fn new_opus(key: impl Into<CallKey>, local_is_a: bool) -> Result<Self, String> {
        let encoder = Box::new(OpusEncoderCodec::new()?);
        let decoder: DecoderFactory = Arc::new(|| Ok(Box::new(OpusDecoderCodec::new()?)));
        Self::new(key, local_is_a, encoder, decoder)
    }

    /// Send with as few bytes as speech needs, or with the usual quality.
    pub fn set_small(&mut self, small: bool) {
        self.encoder.set_small(small);
    }

    /// Capture path: encode + seal one 20 ms PCM frame into wire bytes to send.
    pub fn on_capture(&mut self, pcm: &[i16]) -> Result<Vec<u8>, String> {
        let payload = self.encoder.encode(pcm)?;
        if payload.len() > MAX_AUDIO_CODEC_BYTES {
            return Err("encoded media frame too large".to_string());
        }
        if self.tx_seq == u64::MAX {
            return Err("media tx counter exhausted".to_string());
        }
        let seq = self.tx_seq;
        self.tx_seq += 1;
        let frame = MediaFrame {
            seq,
            ts: (seq as u32).wrapping_mul(FRAME_SAMPLES as u32),
            flags: 0,
            payload,
        };
        self.crypto.seal(&frame)
    }

    /// Network path: open a received wire packet and enqueue it for playout.
    /// Decryption failures are counted and dropped (no plaintext leakage).
    pub fn on_wire(&mut self, wire: &[u8]) -> Result<(), String> {
        match self.crypto.open(wire) {
            Ok(frame) => {
                if frame.payload.len() > MAX_AUDIO_CODEC_BYTES {
                    #[cfg(test)]
                    {
                        self.rx_open_failures += 1;
                    }
                    return Err("decoded media frame too large".to_string());
                }
                #[cfg(test)]
                {
                    self.rx_count += 1;
                }
                self.receiver.push(&frame).map_err(|e| e.to_string())
            }
            Err(e) => {
                #[cfg(test)]
                {
                    self.rx_open_failures += 1;
                }
                Err(e)
            }
        }
    }

    /// The next 20 ms for the speaker.
    pub fn on_playout(&mut self, out: &mut Vec<i16>) {
        self.receiver.pop(out);
    }

    #[cfg(test)]
    pub fn frames_received(&self) -> u64 {
        self.rx_count
    }

    #[cfg(test)]
    pub fn open_failures(&self) -> u64 {
        self.rx_open_failures
    }

    #[cfg(test)]
    pub(crate) fn set_tx_seq_for_test(&mut self, v: u64) {
        self.tx_seq = v;
    }

    /// How the peer's voice has arrived and played so far, for the log.
    pub fn receive_report(&self) -> String {
        self.receiver.report()
    }

    /// Teardown: drop jitter state so codec payloads are not retained after stop.
    pub fn reset_receive_state(&mut self) {
        self.receiver.clear();
    }
}

impl Drop for MediaEngine {
    fn drop(&mut self) {
        self.receiver.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> [u8; 32] {
        let mut k = [0u8; 32];
        for (i, b) in k.iter_mut().enumerate() {
            *b = i as u8;
        }
        k
    }

    fn ramp(base: i16) -> Vec<i16> {
        (0..FRAME_SAMPLES)
            .map(|i| base.wrapping_add(i as i16))
            .collect()
    }

    fn null_engine(key: &[u8; 32], local_is_a: bool) -> MediaEngine {
        let decoder: DecoderFactory = Arc::new(|| Ok(Box::new(NullCodec)));
        MediaEngine::new(key, local_is_a, Box::new(NullCodec), decoder).unwrap()
    }

    fn engine_a() -> MediaEngine {
        null_engine(&key(), true)
    }
    fn engine_b() -> MediaEngine {
        null_engine(&key(), false)
    }

    /// Direction and counter of a sealed packet: its nonce.
    fn nonce(wire: &[u8]) -> [u8; 9] {
        wire[..9].try_into().unwrap()
    }

    #[test]
    fn restarted_voice_continues_the_counter() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..5 {
            for mut side in [engine_a(), engine_b()] {
                for i in 0..50 {
                    assert!(seen.insert(nonce(&side.on_capture(&ramp(i)).unwrap())));
                }
            }
        }
    }

    #[test]
    fn voice_is_heard_after_the_sender_restarts() {
        let mut b = engine_b();
        let mut out = Vec::new();
        for level in [5_000i16, 9_000, 3_000] {
            let mut a = engine_a();
            for _ in 0..50 {
                b.on_wire(&a.on_capture(&vec![level; FRAME_SAMPLES]).unwrap()).unwrap();
                b.on_playout(&mut out);
            }
            assert!(out == vec![level; FRAME_SAMPLES], "sender with level {level}");
        }
    }

    /// The voice, once it plays, must hold what was sent.
    #[test]
    fn round_trip_plays_what_was_sent() {
        let mut a = engine_a();
        let mut b = engine_b();
        let level = vec![5_000i16; FRAME_SAMPLES];
        let mut out = Vec::new();
        for _ in 0..50 {
            b.on_wire(&a.on_capture(&level).unwrap()).unwrap();
            b.on_playout(&mut out);
        }
        assert_eq!(out, level);
        assert_eq!(b.open_failures(), 0);
    }

    #[test]
    fn reorder_is_sorted_on_playout() {
        let mut a = engine_a();
        let mut b = engine_b();
        // Each frame is louder than the one before it.
        let wires: Vec<Vec<u8>> = (1..=20)
            .map(|i| a.on_capture(&vec![i * 500; FRAME_SAMPLES]).unwrap())
            .collect();
        for pair in wires.chunks(2) {
            for wire in pair.iter().rev() {
                b.on_wire(wire).unwrap();
            }
        }
        let mut out = Vec::new();
        let mut loudness = Vec::new();
        for _ in 0..10 {
            b.on_playout(&mut out);
            loudness.push(out[FRAME_SAMPLES - 1]);
        }
        assert!(loudness.is_sorted(), "{loudness:?}");
        assert!(loudness[9] >= 5_000, "{loudness:?}");
    }

    #[test]
    fn tampered_wire_is_rejected() {
        let mut a = engine_a();
        let mut b = engine_b();
        let mut wire = a.on_capture(&ramp(7)).unwrap();
        let last = wire.len() - 1;
        wire[last] ^= 0xFF; // corrupt the GCM tag
        assert!(b.on_wire(&wire).is_err());
        assert_eq!(b.frames_received(), 0);
        assert_eq!(b.open_failures(), 1);
    }

    #[test]
    fn wrong_key_cannot_open() {
        let mut a = engine_a();
        let mut other = [0u8; 32];
        other[0] = 0xAA;
        let mut b = null_engine(&other, false);
        let wire = a.on_capture(&ramp(9)).unwrap();
        assert!(b.on_wire(&wire).is_err());
    }

    #[test]
    fn opposite_directions_use_distinct_nonces() {
        // Same key, both sending seq 0 — different dir byte must yield different wire.
        let mut a = engine_a();
        let mut b = engine_b();
        let wa = a.on_capture(&ramp(0)).unwrap();
        let wb = b.on_capture(&ramp(0)).unwrap();
        assert_ne!(wa[0], wb[0], "direction byte must differ");
        assert_ne!(wa, wb, "ciphertext must differ across directions");
    }

    #[test]
    fn local_is_a_orders_by_pubkey() {
        assert!(local_is_a("02aa", "03bb"));
        assert!(!local_is_a("03bb", "02aa"));
    }

    #[test]
    fn reset_receive_state_clears_jitter() {
        let mut a = engine_a();
        let mut b = engine_b();
        let wire = a.on_capture(&ramp(1)).unwrap();
        b.on_wire(&wire).unwrap();
        assert_eq!(b.frames_received(), 1);
        b.reset_receive_state();
        let mut out = Vec::new();
        b.on_playout(&mut out);
        assert_eq!(out, vec![0i16; FRAME_SAMPLES]);
    }

    #[test]
    fn tx_counter_exhaustion_rejects_capture() {
        let mut a = engine_a();
        a.set_tx_seq_for_test(u64::MAX);
        assert!(
            a.on_capture(&ramp(0))
                .unwrap_err()
                .contains("counter exhausted")
        );
    }

    #[test]
    fn opus_engine_round_trip_runs() {
        let mut a = MediaEngine::new_opus(&key(), true).expect("opus a");
        let mut b = MediaEngine::new_opus(&key(), false).expect("opus b");
        let tone: Vec<i16> = (0..FRAME_SAMPLES)
            .map(|i| ((i as f32 * 0.05).sin() * 8000.0) as i16)
            .collect();
        let wires: Vec<Vec<u8>> = (0..20).map(|_| a.on_capture(&tone).unwrap()).collect();
        for w in &wires {
            b.on_wire(w).unwrap();
        }
        let mut out = Vec::new();
        let mut decoded_any = false;
        for _ in 0..20 {
            b.on_playout(&mut out);
            assert_eq!(
                out.len(),
                FRAME_SAMPLES,
                "opus frame must be one 20 ms frame"
            );
            if out.iter().any(|&s| s != 0) {
                decoded_any = true;
            }
        }
        assert!(decoded_any, "opus should decode non-silent audio");
        assert_eq!(b.open_failures(), 0);
        // Opus compresses: a 20 ms speech frame is far smaller than raw PCM.
        assert!(wires[0].len() < FRAME_SAMPLES * 2);
    }
}
