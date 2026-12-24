//! Real-time media session: glues an [`MediaEngine`] to an audio backend and a
//! transport, both behind traits so the same loop runs on desktop (cpal),
//! Android (AAudio), and in headless tests (mock backend + loopback channels).
//!
//! Threading model (matches cpal/AAudio callbacks):
//! * the audio backend **pushes** captured 20 ms PCM frames onto `capture_rx`,
//!   asks for each playout frame on `playout_want`, and gets it on `playout_tx`;
//! * the transport bridges wire bytes via `wire_out` (engine → peer) and
//!   `wire_in` (peer → engine).
//!
//! The session task owns the [`MediaEngine`]. The speaker sets the playout pace, so its clock and
//! ours cannot drift apart.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::mpsc;

use super::{FRAME_SAMPLES, MediaEngine, log_audio_info};

const REPORT_PERIOD: Duration = Duration::from_secs(10);

/// Channels handed back by an [`AudioBackend`] when capture/playback start.
pub struct AudioStreams {
    /// Captured 20 ms mono frames (`FRAME_SAMPLES` i16) from the microphone.
    pub capture_rx: mpsc::Receiver<Vec<i16>>,
    /// Frames to render to the speaker (20 ms mono).
    pub playout_tx: mpsc::Sender<Vec<i16>>,
    /// One message for each frame the speaker needs next.
    pub playout_want: mpsc::Receiver<()>,
}

/// Platform audio capture + playback. Real impls: cpal (desktop), AAudio (Android).
pub trait AudioBackend: Send {
    fn start(&mut self) -> Result<AudioStreams, String>;
    fn stop(&mut self);
}

/// Shared mute flag — when set, captured frames are replaced with silence before
/// encoding (keeps the stream/clock alive so the peer's jitter buffer is steady).
#[derive(Clone, Default)]
pub struct MediaControls {
    pub mic_muted: Arc<AtomicBool>,
    pub stop: Arc<AtomicBool>,
    /// Encoded+sealed frames handed to the transport (observable by FFI/logs).
    pub frames_sent: Arc<AtomicU64>,
    /// Sealed frames opened from the transport (observable by FFI/logs).
    pub frames_received: Arc<AtomicU64>,
}

impl MediaControls {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set_mic_muted(&self, muted: bool) {
        self.mic_muted.store(muted, Ordering::Relaxed);
    }
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Run one call's media until `controls.stop` is set or a channel closes.
///
/// `wire_out` carries sealed packets to the transport writer; `wire_in` delivers
/// received sealed packets from the transport reader.
pub async fn run_media_session(
    mut engine: MediaEngine,
    mut audio: AudioStreams,
    wire_out: mpsc::Sender<Vec<u8>>,
    mut wire_in: mpsc::Receiver<Vec<u8>>,
    controls: MediaControls,
) {
    let mut stop_poll = tokio::time::interval(Duration::from_millis(100));
    let mut report = tokio::time::interval(REPORT_PERIOD);
    report.reset();
    let mut out = Vec::with_capacity(FRAME_SAMPLES);
    let silence = vec![0i16; FRAME_SAMPLES];
    let mut aec = super::aec::CallAec::new();

    loop {
        if controls.stop.load(Ordering::Relaxed) {
            break;
        }
        tokio::select! {
            // Mic → encode/seal → transport.
            cap = audio.capture_rx.recv() => {
                match cap {
                    Some(frame) => {
                        let src = if controls.mic_muted.load(Ordering::Relaxed) {
                            &silence
                        } else {
                            &frame
                        };
                        if src.len() == FRAME_SAMPLES {
                            let cleaned = aec.clean_capture(src);
                            if let Ok(wire) = engine.on_capture(&cleaned) {
                                // Drop-oldest: if the transport is backed up, skip
                                // rather than block the audio path (latency control).
                                if wire_out.try_send(wire).is_ok() {
                                    controls.frames_sent.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                    None => break, // capture ended
                }
            }
            // Transport → open/unseal → jitter buffer.
            w = wire_in.recv() => {
                match w {
                    Some(bytes) => {
                        if engine.on_wire(&bytes).is_ok() {
                            controls.frames_received.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    None => break, // transport closed
                }
            }
            // The speaker needs 20 ms more: jitter buffer → speaker.
            want = audio.playout_want.recv() => {
                if want.is_none() {
                    break; // speaker closed
                }
                engine.on_playout(&mut out);
                #[cfg(not(target_os = "android"))]
                if !crate::call_media::desktop_speaker_on() {
                    out.fill(0);
                }
                aec.observe_playout(&out);
                let _ = audio.playout_tx.try_send(out.clone());
            }
            _ = report.tick() => log_audio_info(engine.receive_report()),
            _ = stop_poll.tick() => {}
        }
    }
    log_audio_info(engine.receive_report());
    engine.reset_receive_state();
    // Drop our sender so we never block teardown waiting on `closed()` while we
    // still hold this `Sender` handle.
    drop(audio.playout_tx);
}

/// Asks for a frame every 20 ms, for backends without a real speaker.
#[cfg(any(
    test,
    not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
))]
pub(super) fn frame_clock(stop: Arc<AtomicBool>) -> mpsc::Receiver<()> {
    let (want_tx, want_rx) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(super::FRAME_MS as u64));
        while !stop.load(Ordering::Relaxed) {
            tick.tick().await;
            if want_tx.send(()).await.is_err() {
                break;
            }
        }
    });
    want_rx
}

/// Test/headless audio backend: feeds preset capture frames, collects playout.
#[cfg(test)]
pub struct MockAudioBackend {
    capture_frames: Vec<Vec<i16>>,
    played: Arc<std::sync::Mutex<Vec<Vec<i16>>>>,
}

#[cfg(test)]
impl MockAudioBackend {
    pub fn new(capture_frames: Vec<Vec<i16>>) -> (Self, Arc<std::sync::Mutex<Vec<Vec<i16>>>>) {
        let played = Arc::new(std::sync::Mutex::new(Vec::new()));
        (
            Self {
                capture_frames,
                played: Arc::clone(&played),
            },
            played,
        )
    }
}

#[cfg(test)]
impl AudioBackend for MockAudioBackend {
    fn start(&mut self) -> Result<AudioStreams, String> {
        let (cap_tx, capture_rx) = mpsc::channel::<Vec<i16>>(64);
        let (playout_tx, mut playout_rx) = mpsc::channel::<Vec<i16>>(256);
        let frames = std::mem::take(&mut self.capture_frames);
        tokio::spawn(async move {
            for f in frames {
                if cap_tx.send(f).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(super::FRAME_MS as u64)).await;
            }
            // keep sender alive a bit so the session doesn't see capture-close early
            tokio::time::sleep(Duration::from_millis(500)).await;
            drop(cap_tx);
        });
        let playout_want = frame_clock(Arc::new(AtomicBool::new(false)));
        let played = Arc::clone(&self.played);
        tokio::spawn(async move {
            while let Some(f) = playout_rx.recv().await {
                if let Ok(mut g) = played.lock() {
                    g.push(f);
                }
            }
        });
        Ok(AudioStreams {
            capture_rx,
            playout_tx,
            playout_want,
        })
    }
    fn stop(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_media::{MediaEngine, NullCodec};

    fn engine(local_is_a: bool) -> MediaEngine {
        let decoder =
            Arc::new(|| Ok(Box::new(NullCodec) as Box<dyn crate::call_media::AudioCodec>));
        MediaEngine::new(&key(), local_is_a, Box::new(NullCodec), decoder).unwrap()
    }

    fn key() -> [u8; 32] {
        let mut k = [0u8; 32];
        for (i, b) in k.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(7).wrapping_add(1);
        }
        k
    }

    fn tone(base: i16) -> Vec<i16> {
        (0..FRAME_SAMPLES)
            .map(|i| base.wrapping_add((i % 64) as i16 * 100))
            .collect()
    }

    #[tokio::test]
    async fn two_sessions_exchange_audio_over_loopback() {
        // Loopback wire channels between A and B.
        let (a2b_tx, a2b_rx) = mpsc::channel::<Vec<u8>>(256);
        let (b2a_tx, b2a_rx) = mpsc::channel::<Vec<u8>>(256);

        // A captures 12 tone frames; B captures nothing.
        let a_frames: Vec<Vec<i16>> = (0..12).map(|i| tone(i as i16 * 10)).collect();
        let (mut a_backend, _a_played) = MockAudioBackend::new(a_frames);
        let (mut b_backend, b_played) = MockAudioBackend::new(Vec::new());
        let a_audio = a_backend.start().unwrap();
        let b_audio = b_backend.start().unwrap();

        let a_eng = engine(true);
        let b_eng = engine(false);
        let a_ctl = MediaControls::new();
        let b_ctl = MediaControls::new();

        let a = tokio::spawn(run_media_session(
            a_eng,
            a_audio,
            a2b_tx,
            b2a_rx,
            a_ctl.clone(),
        ));
        let b = tokio::spawn(run_media_session(
            b_eng,
            b_audio,
            b2a_tx,
            a2b_rx,
            b_ctl.clone(),
        ));

        tokio::time::sleep(Duration::from_millis(600)).await;
        a_ctl.request_stop();
        b_ctl.request_stop();
        let _ = tokio::time::timeout(Duration::from_secs(2), a).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), b).await;

        let played = b_played.lock().unwrap();
        // B must have produced playout frames, and at least one must be the
        // audio A sent (non-silent) — proving capture→wire→jitter→playout works.
        assert!(!played.is_empty(), "B produced no playout frames");
        assert!(
            played.iter().any(|f| f.iter().any(|&s| s != 0)),
            "B never played non-silent audio from A",
        );
    }

    #[tokio::test]
    async fn stop_exits_session_promptly() {
        let (out_tx, _out_rx) = mpsc::channel::<Vec<u8>>(8);
        let (_in_tx, in_rx) = mpsc::channel::<Vec<u8>>(8);
        let (mut backend, _) = MockAudioBackend::new(vec![tone(1)]);
        let audio = backend.start().unwrap();
        let eng = engine(true);
        let ctl = MediaControls::new();
        let h = tokio::spawn(run_media_session(eng, audio, out_tx, in_rx, ctl.clone()));
        tokio::time::sleep(Duration::from_millis(80)).await;
        ctl.request_stop();
        let _ = tokio::time::timeout(Duration::from_secs(1), h)
            .await
            .expect("session must exit within 1s after stop")
            .expect("session task finished");
    }
}
