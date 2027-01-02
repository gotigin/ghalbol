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

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::Instant;

use super::loudness::Loudness;
use super::missing_sound::MissingSound;
use super::{FRAME_SAMPLES, MediaEngine, log_audio_info};
use crate::call_dial::{self, DialTone};
use crate::call_voice::StepVoice;

const REPORT_PERIOD: Duration = Duration::from_secs(10);
/// How late the microphone may be before silence is sent in its place. Longer than the bursts in
/// which slow devices deliver sound.
const MIC_LATE: Duration = Duration::from_millis(100);
/// How late the speaker may be before frames are taken from the jitter buffer without it.
const SPEAKER_LATE: Duration = Duration::from_millis(40);
/// Frames kept for a speaker that is late. Older ones are dropped.
const MAX_AHEAD: usize = 12;

/// Channels handed back by an [`AudioBackend`] when capture/playback start.
pub struct AudioStreams {
    /// Captured 20 ms mono frames (`FRAME_SAMPLES` i16) from the microphone.
    pub capture_rx: mpsc::Receiver<Vec<i16>>,
    /// Frames to render to the speaker (20 ms mono).
    pub playout_tx: mpsc::Sender<Vec<i16>>,
    pub playout_want: mpsc::Receiver<PlayoutWant>,
}

/// What the speaker asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayoutWant {
    /// The next frame.
    Frame,
    /// The speaker starts only now: skip what it should have played until then.
    CatchUp,
}

/// The longest time between two events since the last report. Devices and networks that work in
/// large blocks show long ones, and the voice delay has to cover them.
struct LongestGap {
    last: Instant,
    longest: Duration,
}

impl LongestGap {
    fn new() -> Self {
        Self {
            last: Instant::now(),
            longest: Duration::ZERO,
        }
    }

    fn event(&mut self) {
        let now = Instant::now();
        self.longest = self.longest.max(now - self.last);
        self.last = now;
    }

    fn take_ms(&mut self) -> u128 {
        std::mem::take(&mut self.longest).as_millis()
    }
}

/// Platform audio capture + playback. Real impls: cpal (desktop), AAudio (Android).
pub trait AudioBackend: Send {
    fn start(&mut self) -> Result<AudioStreams, String>;
    fn stop(&mut self);
    /// What the call has to do without, for backends that can tell.
    fn missing(&self) -> Option<Arc<MissingSound>> {
        None
    }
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
    pub call_id: Arc<str>,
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
    let mut small = false;
    let mut loudness = cfg!(target_os = "android").then(Loudness::new);
    #[cfg(not(target_os = "ios"))]
    let mut aec = if loudness.is_some() {
        super::aec::CallAec::for_loud_speaker()
    } else {
        super::aec::CallAec::new()
    };
    let mut link = None;
    let frame_time = Duration::from_millis(super::FRAME_MS as u64);
    // When the next frame of each is due, and when we stop waiting for it.
    let mut mic_due = Instant::now();
    let mut mic_limit = mic_due + MIC_LATE;
    let mut play_due = mic_due;
    let mut play_limit = play_due + SPEAKER_LATE;
    // Frames the speaker did not ask for in time. The jitter buffer measures time by the frames
    // taken from it, so a pause here would look to it like a network that has become slower.
    let mut ahead: VecDeque<Vec<i16>> = VecDeque::with_capacity(MAX_AHEAD);
    let (mut mic_gap, mut speaker_gap, mut wire_gap) =
        (LongestGap::new(), LongestGap::new(), LongestGap::new());
    // Until the other side answers, the caller hears the dial's tones, and nothing of the
    // microphone goes out. The first sound from there is an answer too: it can overtake the signal.
    let mut tone = DialTone::default();
    let mut voice = StepVoice::default();
    let waiting = || {
        controls.frames_received.load(Ordering::Relaxed) == 0
            && crate::call_state::is_dialing(&controls.call_id)
    };
    let send = |engine: &mut MediaEngine, pcm: &[i16]| {
        if let Ok(wire) = engine.on_capture(pcm) {
            // If the transport is backed up, skip rather than block the audio path.
            if wire_out.try_send(wire).is_ok() {
                controls.frames_sent.fetch_add(1, Ordering::Relaxed);
            }
        }
    };

    loop {
        if controls.stop.load(Ordering::Relaxed) {
            break;
        }
        tokio::select! {
            // Mic → encode/seal → transport.
            cap = audio.capture_rx.recv() => {
                match cap {
                    Some(frame) => {
                        mic_gap.event();
                        let src = if controls.mic_muted.load(Ordering::Relaxed) {
                            &silence
                        } else {
                            &frame
                        };
                        if src.len() == FRAME_SAMPLES {
                            if let Some(loudness) = &mut loudness {
                                loudness.on_mic(src);
                            }
                            // Apple's voice unit has taken the echo out already.
                            #[cfg(not(target_os = "ios"))]
                            let src = &aec.clean_capture(src);
                            if let Some(loudness) = &mut loudness {
                                loudness.on_sent(src);
                            }
                            send(&mut engine, if waiting() { &silence } else { src });
                            mic_due = Instant::now() + frame_time;
                            mic_limit = mic_due + MIC_LATE;
                        }
                    }
                    None => break, // capture ended
                }
            }
            // No microphone, or it is being opened again. The peer cannot tell that from a slow
            // network, and would hold back all later sound by the length of the gap.
            _ = tokio::time::sleep_until(mic_limit) => {
                while mic_due <= Instant::now() {
                    send(&mut engine, &silence);
                    mic_due += frame_time;
                }
                mic_limit = mic_due;
            }
            // Transport → open/unseal → jitter buffer.
            w = wire_in.recv() => {
                match w {
                    Some(bytes) => {
                        wire_gap.event();
                        if engine.on_wire(&bytes).is_ok() {
                            controls.frames_received.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    None => break, // transport closed
                }
            }
            // The speaker needs 20 ms more: jitter buffer → speaker.
            want = audio.playout_want.recv() => {
                match want {
                    Some(PlayoutWant::Frame) => {}
                    Some(PlayoutWant::CatchUp) => {
                        ahead.clear();
                        continue;
                    }
                    None => break, // speaker closed
                }
                speaker_gap.event();
                play_due = Instant::now() + frame_time;
                play_limit = play_due + SPEAKER_LATE;
                match ahead.pop_front() {
                    Some(frame) => out = frame,
                    None => engine.on_playout(&mut out),
                }
                if waiting() {
                    let stage = call_dial::stage(&controls.call_id);
                    tone.waiting(stage, &mut out, FRAME_SAMPLES);
                    voice.mix(stage, &mut out);
                } else if let Some(loudness) = &mut loudness {
                    loudness.run(&mut out, crate::call_media::loudspeaker_on());
                }
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                if !crate::call_media::loudspeaker_on() {
                    out.fill(0);
                }
                #[cfg(not(target_os = "ios"))]
                aec.observe_playout(&out);
                let _ = audio.playout_tx.try_send(out.clone());
            }
            // The speaker is late, or it is being opened again.
            _ = tokio::time::sleep_until(play_limit) => {
                while play_due <= Instant::now() {
                    if ahead.len() == MAX_AHEAD {
                        ahead.pop_front();
                    }
                    let mut frame = Vec::with_capacity(FRAME_SAMPLES);
                    engine.on_playout(&mut frame);
                    ahead.push_back(frame);
                    play_due += frame_time;
                }
                play_limit = play_due;
            }
            _ = report.tick() => log_audio_info(format!(
                "{}{} mic_gap_ms={} speaker_gap_ms={} wire_gap_ms={}",
                engine.receive_report(),
                loudness.as_mut().map(|l| format!(" other_device={}", l.report())).unwrap_or_default(),
                mic_gap.take_ms(),
                speaker_gap.take_ms(),
                wire_gap.take_ms(),
            )),
            _ = stop_poll.tick() => {
                let only_voice = crate::call_servers::video_limit_bps(&controls.call_id) == Some(0);
                if std::mem::replace(&mut small, only_voice) != only_voice {
                    engine.set_small(only_voice);
                }
                if let Some(loudness) = &mut loudness {
                    let now = crate::call_direct::link_id(&controls.call_id);
                    if std::mem::replace(&mut link, now) != now {
                        loudness.set_same_network(crate::call_direct::is_same_network(&controls.call_id));
                    }
                }
            }
        }
    }
    log_audio_info(engine.receive_report());
    engine.reset_receive_state();
    drop(wire_out);
    play_end_tone(&mut tone, &mut audio, &controls.call_id).await;
    // Drop our sender so we never block teardown waiting on `closed()` while we
    // still hold this `Sender` handle.
    drop(audio.playout_tx);
}

/// When nobody answered, say so where the call's sound was. Another dial does not wait for it.
async fn play_end_tone(tone: &mut DialTone, audio: &mut AudioStreams, call_id: &str) {
    let Some(end) = call_dial::end_of(call_id, call_dial::END_TONE_LIMIT) else {
        return;
    };
    let mut out = Vec::with_capacity(FRAME_SAMPLES);
    let _ = tokio::time::timeout(call_dial::END_TONE_LIMIT, async {
        while !call_dial::replaced(call_id) {
            match audio.playout_want.recv().await {
                Some(PlayoutWant::Frame) => {}
                Some(PlayoutWant::CatchUp) => continue,
                None => return,
            }
            if !tone.ending(end, &mut out, FRAME_SAMPLES) {
                // What the speaker still holds.
                tokio::time::sleep(Duration::from_millis(100)).await;
                return;
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            if !crate::call_media::loudspeaker_on() {
                out.fill(0);
            }
            let _ = audio.playout_tx.try_send(out.clone());
        }
    })
    .await;
}

/// Asks for a frame every 20 ms, for backends without a real speaker.
#[cfg(any(
    test,
    not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "ios"
    ))
))]
pub(super) fn frame_clock(stop: Arc<AtomicBool>) -> mpsc::Receiver<PlayoutWant> {
    let (want_tx, want_rx) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(super::FRAME_MS as u64));
        while !stop.load(Ordering::Relaxed) {
            tick.tick().await;
            if want_tx.send(PlayoutWant::Frame).await.is_err() {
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

    /// Sound that stays under our control: nothing is captured or played unless a test does it.
    fn idle_audio() -> (
        AudioStreams,
        mpsc::Sender<Vec<i16>>,
        mpsc::Sender<PlayoutWant>,
        mpsc::Receiver<Vec<i16>>,
    ) {
        let (cap_tx, capture_rx) = mpsc::channel(64);
        let (want_tx, playout_want) = mpsc::channel(64);
        let (playout_tx, playout_rx) = mpsc::channel(256);
        let audio = AudioStreams {
            capture_rx,
            playout_tx,
            playout_want,
        };
        (audio, cap_tx, want_tx, playout_rx)
    }

    #[tokio::test(start_paused = true)]
    async fn silence_fills_in_for_a_missing_microphone() {
        let (audio, cap_tx, _want_tx, _playout_rx) = idle_audio();
        let (out_tx, mut out_rx) = mpsc::channel(1024);
        let (_in_tx, in_rx) = mpsc::channel(8);
        let ctl = MediaControls::new();
        tokio::spawn(run_media_session(
            engine(true),
            audio,
            out_tx,
            in_rx,
            ctl.clone(),
        ));
        let mut sent = || std::iter::from_fn(|| out_rx.try_recv().ok()).count();
        // The mic works for 1 s, is away for 1 s, and works again.
        for mic in [true, false, true] {
            for _ in 0..50 {
                if mic {
                    cap_tx.send(tone(1)).await.unwrap();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        let sent = sent();
        assert!((149..=151).contains(&sent), "{sent} frames for 3 s");
        ctl.request_stop();
    }

    /// How late a call is after the speaker was away, in frames: before, and 10 s later.
    async fn lateness_around(away: u64) -> (i64, i64) {
        let (audio, _cap_tx, want_tx, mut playout_rx) = idle_audio();
        let (out_tx, _out_rx) = mpsc::channel(1024);
        let (in_tx, in_rx) = mpsc::channel(1024);
        let ctl = MediaControls::new();
        tokio::spawn(run_media_session(
            engine(false),
            audio,
            out_tx,
            in_rx,
            ctl.clone(),
        ));
        let mut peer = engine(true);
        // The level tells how old the sound is.
        let mut now = 0i16;
        let mut late = [0; 2];
        for (speaker, frames) in [(true, 500), (false, away), (true, 500)] {
            if speaker {
                want_tx.send(PlayoutWant::CatchUp).await.unwrap();
            }
            for _ in 0..frames {
                now += 20;
                let wire = peer.on_capture(&vec![now; FRAME_SAMPLES]).unwrap();
                in_tx.send(wire).await.unwrap();
                if speaker {
                    want_tx.send(PlayoutWant::Frame).await.unwrap();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
                while let Ok(f) = playout_rx.try_recv() {
                    late[1] = i64::from(now - f[0]) / 20;
                }
            }
            if late[0] == 0 {
                late[0] = late[1];
            }
        }
        ctl.request_stop();
        (late[0], late[1])
    }

    #[tokio::test(start_paused = true)]
    async fn a_speaker_switch_leaves_no_delay_behind() {
        for away in [5, 12, 40] {
            let (before, after) = lateness_around(away).await;
            assert!(
                after <= before + 3,
                "away for {away} frames: {before} frames late before, {after} after"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn voice_does_not_pile_up_while_the_speaker_is_away() {
        let (audio, _cap_tx, want_tx, mut playout_rx) = idle_audio();
        let (out_tx, _out_rx) = mpsc::channel(1024);
        let (in_tx, in_rx) = mpsc::channel(1024);
        let ctl = MediaControls::new();
        tokio::spawn(run_media_session(
            engine(false),
            audio,
            out_tx,
            in_rx,
            ctl.clone(),
        ));
        let mut peer = engine(true);
        // The level tells how old the sound is.
        let mut now = 0;
        // The second time the speaker is away too briefly to be noticed without its message.
        for (speaker, frames) in [(true, 50), (false, 30), (true, 25), (false, 10), (true, 25)] {
            if speaker {
                want_tx.send(PlayoutWant::CatchUp).await.unwrap();
            }
            for _ in 0..frames {
                now += 100;
                in_tx
                    .send(peer.on_capture(&vec![now; FRAME_SAMPLES]).unwrap())
                    .await
                    .unwrap();
                if speaker {
                    want_tx.send(PlayoutWant::Frame).await.unwrap();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        let last = std::iter::from_fn(|| playout_rx.try_recv().ok())
            .last()
            .unwrap();
        let late = (now - last[0]) / 100;
        assert!((0..=7).contains(&late), "{late} frames late");
        ctl.request_stop();
    }

    fn loud(frame: &[i16]) -> bool {
        frame.iter().any(|s| s.unsigned_abs() > 200)
    }

    #[tokio::test(start_paused = true)]
    async fn a_dial_is_heard_until_the_other_side_is() {
        use crate::call_sig_v1::CallSigKind;
        const PK: &str = "03e5b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        let _lock = crate::call_state::lock_call_state_tests();
        crate::call_state::clear_all_calls();
        crate::call_state::apply_outbound_ex(PK, "tone-1", CallSigKind::Invite, false).unwrap();
        let (audio, cap_tx, want_tx, mut playout_rx) = idle_audio();
        let (out_tx, mut out_rx) = mpsc::channel(1024);
        let (in_tx, in_rx) = mpsc::channel(8);
        let mut ctl = MediaControls::new();
        ctl.call_id = "tone-1".into();
        let run = tokio::spawn(run_media_session(engine(true), audio, out_tx, in_rx, ctl.clone()));
        let mut peer = engine(false);
        let mut heard = Vec::new();
        let mut spoken = Vec::new();
        for frame in 0..60 {
            if frame == 30 {
                // Their first sound comes before the signal that they answered.
                in_tx.send(peer.on_capture(&[0; FRAME_SAMPLES]).unwrap()).await.unwrap();
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            cap_tx.send(tone(5000)).await.unwrap();
            want_tx.send(PlayoutWant::Frame).await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            heard.push(loud(&playout_rx.try_recv().unwrap()));
            while let Ok(wire) = out_rx.try_recv() {
                peer.on_wire(&wire).unwrap();
            }
            let mut out = Vec::new();
            peer.on_playout(&mut out);
            spoken.push(loud(&out));
        }
        assert!(heard[0] && heard[10], "two soft notes: {heard:?}");
        assert!(heard[30..].iter().all(|on| !on), "no tone after the answer");
        assert!(spoken[..30].iter().all(|on| !on), "nothing of the microphone before the answer");
        assert!(spoken[45..].iter().any(|on| *on), "the microphone after it");
        ctl.request_stop();
        run.await.unwrap();
        assert!(playout_rx.try_recv().is_err(), "an answered call ends without a tone");
        crate::call_state::clear_all_calls();
    }

    #[tokio::test(start_paused = true)]
    async fn a_declined_dial_says_so_and_then_closes_the_sound() {
        let _lock = crate::call_state::lock_call_state_tests();
        call_dial::begin("tone-2");
        let (audio, _cap_tx, want_tx, mut playout_rx) = idle_audio();
        let (out_tx, _out_rx) = mpsc::channel(1024);
        let (_in_tx, in_rx) = mpsc::channel(8);
        let mut ctl = MediaControls::new();
        ctl.call_id = "tone-2".into();
        let run = tokio::spawn(run_media_session(engine(true), audio, out_tx, in_rx, ctl.clone()));
        tokio::time::sleep(Duration::from_millis(150)).await;
        call_dial::ended("tone-2", true);
        ctl.request_stop();
        tokio::time::sleep(Duration::from_millis(110)).await;
        let from = Instant::now();
        let mut heard = 0;
        while !run.is_finished() && from.elapsed() < Duration::from_secs(5) {
            let _ = want_tx.try_send(PlayoutWant::Frame);
            tokio::time::sleep(Duration::from_millis(20)).await;
            while let Ok(frame) = playout_rx.try_recv() {
                heard += usize::from(loud(&frame));
            }
        }
        assert!((30..=36).contains(&heard), "three beeps of 220 ms, {heard} frames");
        assert!(from.elapsed() < Duration::from_millis(1500));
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
