//! Voice-note capture and playback. Hold-to-record in the UI calls [`voice_note_toggle`]
//! to start, then toggle again (or cancel) on release.
//!
//! PCM is mono 48 kHz, then packed with [`crate::voice_msg_v1`] (≤ 120 s).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample};

use crate::call_media::{LinearResampler, SAMPLE_RATE_HZ};
use crate::voice_msg_v1::{self, VOICE_MAX_DURATION_MS, decode_opus_blob_to_pcm, encode_pcm_to_opus_blob};

struct Recording {
    stop: mpsc::Sender<()>,
    thread: thread::JoinHandle<()>,
    pcm: Arc<Mutex<Vec<i16>>>,
    started: Instant,
}

fn recording_slot() -> &'static Mutex<Option<Recording>> {
    static SLOT: OnceLock<Mutex<Option<Recording>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub fn voice_note_recording() -> bool {
    recording_slot().lock().ok().is_some_and(|g| g.is_some())
}

/// Elapsed ms of the in-progress recording, or `None` when idle.
pub fn voice_note_elapsed_ms() -> Option<u32> {
    let slot = recording_slot().lock().ok()?;
    let active = slot.as_ref()?;
    Some(
        active
            .started
            .elapsed()
            .as_millis()
            .min(VOICE_MAX_DURATION_MS as u128) as u32,
    )
}

/// Drop the in-progress recording without encoding or sending.
pub fn voice_note_cancel() -> Result<(), String> {
    let mut slot = recording_slot()
        .lock()
        .map_err(|_| "voice note lock".to_string())?;
    if let Some(active) = slot.take() {
        let _ = active.stop.send(());
        let _ = active.thread.join();
    }
    Ok(())
}

/// Start a note, or stop the current one and return Opus plus duration.
pub fn voice_note_toggle() -> Result<Option<(u32, Vec<u8>)>, String> {
    let mut slot = recording_slot()
        .lock()
        .map_err(|_| "voice note lock".to_string())?;
    if let Some(active) = slot.take() {
        let _ = active.stop.send(());
        let _ = active.thread.join();
        let pcm = active
            .pcm
            .lock()
            .map_err(|_| "pcm lock".to_string())?
            .clone();
        let elapsed = active.started.elapsed().as_millis() as u32;
        let duration_ms = voice_msg_v1::duration_ms_from_pcm_len(pcm.len()).min(elapsed.max(1));
        if duration_ms == 0 || pcm.is_empty() {
            return Err("recording is empty".into());
        }
        let opus = encode_pcm_to_opus_blob(&pcm)?;
        return Ok(Some((duration_ms.max(1), opus)));
    }
    let pcm = Arc::new(Mutex::new(Vec::<i16>::new()));
    let pcm_thread = Arc::clone(&pcm);
    let (stop_tx, stop_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let thread = thread::spawn(move || {
        match start_input(pcm_thread) {
            Ok(stream) => {
                if let Err(e) = stream.play() {
                    let _ = ready_tx.send(Err(format!("mic start: {e}")));
                    return;
                }
                let _ = ready_tx.send(Ok(()));
                let _ = stop_rx.recv();
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        }
    });
    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = thread.join();
            return Err(e);
        }
        Err(_) => return Err("microphone thread stopped".into()),
    }
    *slot = Some(Recording {
        stop: stop_tx,
        thread,
        pcm,
        started: Instant::now(),
    });
    Ok(None)
}

struct PlayingSlot {
    path: String,
    /// Ends this playback only: a note started right after it must not let it go on.
    stop: Arc<AtomicBool>,
    started: Instant,
    duration_ms: u32,
}

fn playing_slot() -> &'static Mutex<Option<PlayingSlot>> {
    static SLOT: OnceLock<Mutex<Option<PlayingSlot>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Active voice-note playback: `(path, elapsed_ms, duration_ms)`.
pub fn voice_play_progress() -> Option<(String, u32, u32)> {
    let slot = playing_slot().lock().ok()?;
    let p = slot.as_ref()?;
    let elapsed = p.started.elapsed().as_millis() as u32;
    Some((p.path.clone(), elapsed.min(p.duration_ms), p.duration_ms))
}

/// Stop a voice note that is playing.
pub fn stop_voice_play() {
    if let Ok(mut current) = playing_slot().lock()
        && let Some(playing) = current.take()
    {
        playing.stop.store(true, Ordering::Relaxed);
    }
}

/// Soft ceiling — product notes are ≤2 minutes; a hostile path must not map huge files.
const MAX_VOICE_PLAY_FILE_BYTES: u64 = 4 * 1024 * 1024;

fn read_voice_file(path: &str) -> Result<Vec<u8>, String> {
    if !path.to_ascii_lowercase().ends_with(".opus") {
        return Err("voice path must be .opus".into());
    }
    let cfg = crate::local_media::active_config();
    if crate::local_media::len(&cfg, path).is_some_and(|n| n > MAX_VOICE_PLAY_FILE_BYTES) {
        return Err("voice file too large".into());
    }
    crate::local_media::read_own_file(&cfg, path).map_err(|_| "invalid voice path".into())
}

pub fn play_opus_file(path: &str) -> Result<bool, String> {
    play_opus_file_inner(path, None, None)
}

pub fn play_voice_note(sender_pk: &str, message_id: &str, path: &str) -> Result<bool, String> {
    let sender = sender_pk.trim();
    let mid = message_id.trim();
    if sender.is_empty() || mid.is_empty() {
        return Err("voice play needs peer and message_id".into());
    }
    play_opus_file_inner(path, Some(sender.to_string()), Some(mid.to_string()))
}

fn play_opus_file_inner(
    path: &str,
    sender_pk: Option<String>,
    message_id: Option<String>,
) -> Result<bool, String> {
    let path = path.trim();
    play_opus(path, &read_voice_file(path)?, sender_pk, message_id)
}

/// Play a note that is only in memory, or stop it when it plays. `name` stands for its path in
/// [`voice_play_progress`].
pub fn play_opus_bytes(name: &str, opus: &[u8]) -> Result<bool, String> {
    play_opus(name, opus, None, None)
}

fn play_opus(
    path: &str,
    bytes: &[u8],
    sender_pk: Option<String>,
    message_id: Option<String>,
) -> Result<bool, String> {
    let path = path.to_string();
    let same = voice_play_progress().is_some_and(|(playing, ..)| playing == path);
    stop_voice_play();
    if same {
        return Ok(false);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let pcm = decode_opus_blob_to_pcm(bytes)?;
    let samples = pcm.len();
    let duration_ms = voice_msg_v1::duration_ms_from_pcm_len(samples).max(1);
    if let Ok(mut current) = playing_slot().lock() {
        *current = Some(PlayingSlot {
            path: path.clone(),
            stop: Arc::clone(&stop),
            started: Instant::now(),
            duration_ms,
        });
    }
    let receipt_peer = sender_pk;
    let receipt_mid = message_id;
    thread::spawn(move || {
        let mut stopped_early = false;
        // A played receipt means the person heard it: never send one when no output
        // device opened (or `play()` failed) and nothing came out of the speaker.
        let mut audible = false;
        let mut pcm = pcm.into_iter();
        let output = start_output(move || pcm.next().unwrap_or(0))
            .and_then(|s| s.play().map(|()| s).map_err(|e| format!("speaker start: {e}")));
        if let Err(e) = &output {
            crate::flow_log::warn("Voice", format!("voice note not played: {e}"));
        }
        if let Ok(stream) = output {
            audible = true;
            // Whole note in 100 ms ticks (+ a little tail). Whole seconds alone cut a
            // 1.9 s note off after 1.2 s.
            let play_ms = samples.saturating_mul(1000) / SAMPLE_RATE_HZ.max(1) as usize;
            for _ in 0..(play_ms / 100).saturating_add(3) {
                if stop.load(Ordering::Relaxed) {
                    stopped_early = true;
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(100));
            }
            drop(stream);
        }
        let mut natural_complete = false;
        if let Ok(mut current) = playing_slot().lock() {
            if current.as_ref().is_some_and(|s| Arc::ptr_eq(&s.stop, &stop)) {
                *current = None;
                natural_complete = audible && !stopped_early;
            }
        }
        if natural_complete {
            if let (Some(peer), Some(mid)) = (receipt_peer.as_deref(), receipt_mid.as_deref()) {
                #[cfg(not(target_arch = "wasm32"))]
                crate::delivery_played_acks::notify_voice_note_played(peer, mid);
            }
        }
    });
    Ok(true)
}

pub(crate) fn start_input(pcm: Arc<Mutex<Vec<i16>>>) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| "no microphone".to_string())?;
    let supported = device
        .default_input_config()
        .map_err(|e| format!("mic config: {e}"))?;
    let cfg = supported.config();
    let rate = cfg.sample_rate.0;
    let channels = cfg.channels.max(1);
    let max_samples = (u64::from(VOICE_MAX_DURATION_MS) * u64::from(SAMPLE_RATE_HZ) / 1000) as usize;
    match supported.sample_format() {
        cpal::SampleFormat::F32 => input_typed::<f32>(&device, &cfg, rate, channels, pcm, max_samples),
        cpal::SampleFormat::I16 => input_typed::<i16>(&device, &cfg, rate, channels, pcm, max_samples),
        cpal::SampleFormat::U16 => input_typed::<u16>(&device, &cfg, rate, channels, pcm, max_samples),
        other => Err(format!("unsupported mic format {other:?}")),
    }
}

fn input_typed<T>(
    device: &cpal::Device,
    cfg: &cpal::StreamConfig,
    rate: u32,
    channels: u16,
    pcm: Arc<Mutex<Vec<i16>>>,
    max_samples: usize,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample,
    f32: FromSample<T>,
{
    let channels = channels.max(1) as usize;
    let mut to_ours = LinearResampler::new(rate, SAMPLE_RATE_HZ);
    let (mut mono, mut ours) = (Vec::new(), Vec::new());
    device
        .build_input_stream(
            cfg,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                mono.clear();
                mono.extend(data.chunks_exact(channels).map(|frame| {
                    frame.iter().map(|&v| f32::from_sample(v)).sum::<f32>() / channels as f32
                }));
                ours.clear();
                to_ours.process(&mono, &mut ours);
                let Ok(mut pcm) = pcm.lock() else {
                    return;
                };
                let room = max_samples.saturating_sub(pcm.len());
                pcm.extend(ours.iter().take(room).map(|v| (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16));
            },
            |e| eprintln!("ghalbol voice note mic: {e}"),
            None,
        )
        .map_err(|e| format!("mic stream: {e}"))
}

/// `next` gives one sample after the other, mono at 48 kHz.
pub(crate) fn start_output(next: impl FnMut() -> i16 + Send + 'static) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no speaker".to_string())?;
    let supported = device
        .default_output_config()
        .map_err(|e| format!("speaker config: {e}"))?;
    let cfg = supported.config();
    let rate = cfg.sample_rate.0;
    let channels = cfg.channels.max(1) as usize;
    match supported.sample_format() {
        cpal::SampleFormat::F32 => output_typed::<f32>(&device, &cfg, rate, channels, next),
        cpal::SampleFormat::I16 => output_typed::<i16>(&device, &cfg, rate, channels, next),
        cpal::SampleFormat::U16 => output_typed::<u16>(&device, &cfg, rate, channels, next),
        other => Err(format!("unsupported speaker format {other:?}")),
    }
}

fn output_typed<T>(
    device: &cpal::Device,
    cfg: &cpal::StreamConfig,
    rate: u32,
    channels: usize,
    mut next: impl FnMut() -> i16 + Send + 'static,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + FromSample<f32>,
{
    let mut sample = next();
    let mut index = 0.0f64;
    let step = f64::from(SAMPLE_RATE_HZ) / f64::from(rate.max(1));
    device
        .build_output_stream(
            cfg,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(channels) {
                    let out = T::from_sample(sample as f32 / i16::MAX as f32);
                    index += step;
                    while index >= 1.0 {
                        index -= 1.0;
                        sample = next();
                    }
                    for slot in frame.iter_mut() {
                        *slot = out;
                    }
                }
            },
            |e| eprintln!("ghalbol voice note speaker: {e}"),
            None,
        )
        .map_err(|e| format!("speaker stream: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{LinearResampler, SAMPLE_RATE_HZ, read_voice_file};

    #[test]
    fn a_second_stays_a_second_with_every_microphone() {
        for rate in [8000, 16_000, 44_100, 48_000, 96_000] {
            let heard: Vec<f32> = (0..rate).map(|i| i as f32 / rate as f32).collect();
            let mut ours = Vec::new();
            LinearResampler::new(rate, SAMPLE_RATE_HZ).process(&heard, &mut ours);
            assert!(ours.len().abs_diff(SAMPLE_RATE_HZ as usize) <= 6, "{rate}: {}", ours.len());
            assert!((ours[ours.len() / 2] - 0.5).abs() < 0.001, "{rate}");
        }
    }

    #[test]
    fn voice_play_rejects_path_climb_and_wrong_ext() {
        assert!(read_voice_file("../etc/passwd").is_err());
        assert!(read_voice_file("/tmp/note.txt").is_err());
        assert!(read_voice_file("").is_err());
    }
}
