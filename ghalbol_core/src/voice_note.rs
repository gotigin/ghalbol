//! Voice-note capture and playback. Hold-to-record in the UI calls [`voice_note_toggle`]
//! to start, then toggle again (or cancel) on release.
//!
//! PCM is mono 48 kHz, then packed with [`crate::voice_msg_v1`] (≤ 120 s).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample};

use crate::call_media::{LinearResampler, SAMPLE_RATE_HZ};
use crate::voice_output::{Output, Way};
use crate::voice_player::{Player, Playhead, SPEEDS};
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
    head: Arc<Playhead>,
    samples: usize,
}

impl PlayingSlot {
    /// How much of the note was played, 0 to 1.
    fn part(&self) -> f32 {
        (self.head.at() as f32 / self.samples.max(1) as f32).min(1.0)
    }
}

fn playing_slot() -> &'static Mutex<Option<PlayingSlot>> {
    static SLOT: OnceLock<Mutex<Option<PlayingSlot>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// The note that was stopped or dragged last and does not play, and how much of it is behind.
static LEFT_AT: Mutex<Option<(String, f32)>> = Mutex::new(None);

/// In percent, for every note until the app ends.
static SPEED: AtomicU32 = AtomicU32::new(SPEEDS[0]);

/// Active voice-note playback: `(path, elapsed_ms, duration_ms)`.
pub fn voice_play_progress() -> Option<(String, u32, u32)> {
    let slot = playing_slot().lock().ok()?;
    let p = slot.as_ref()?;
    let duration_ms = voice_msg_v1::duration_ms_from_pcm_len(p.samples).max(1);
    Some((p.path.clone(), (p.part() * duration_ms as f32) as u32, duration_ms))
}

/// How much of this note is behind, 0 to 1, and whether it plays now.
pub fn voice_play_place(path: &str) -> (f32, bool) {
    if let Ok(slot) = playing_slot().lock()
        && let Some(playing) = slot.as_ref().filter(|p| p.path == path)
    {
        return (playing.part(), true);
    }
    let left = LEFT_AT.lock().ok().and_then(|l| l.as_ref().filter(|(p, _)| p == path).map(|(_, part)| *part));
    (left.unwrap_or(0.0), false)
}

/// Go to this place in a note, 0 to 1. One that does not play starts there the next time.
pub fn voice_play_seek(path: &str, part: f32) {
    let part = part.clamp(0.0, 1.0);
    if let Ok(slot) = playing_slot().lock()
        && let Some(playing) = slot.as_ref().filter(|p| p.path == path)
    {
        playing.head.go_to((part * playing.samples as f32) as usize);
        return;
    }
    leave_at(path, part);
}

fn leave_at(path: &str, part: f32) {
    if let Ok(mut left) = LEFT_AT.lock() {
        *left = Some((path.to_string(), part));
    }
}

/// Ear or loudspeaker for the notes of the chat that is open. Nothing chosen means loud.
#[derive(Default)]
struct Choice {
    ear: Option<bool>,
    chat: String,
}

impl Choice {
    /// Loud again in another chat: nobody shall wonder later why notes are heard at the ear.
    /// `None`: no chat is open, or the app is not in front, and the same one may come back.
    fn chat_opened(&mut self, chat: Option<&str>) {
        if let Some(chat) = chat.filter(|c| *c != self.chat) {
            *self = Self { ear: None, chat: chat.to_string() };
        }
    }
}

static CHOICE: Mutex<Choice> = Mutex::new(Choice { ear: None, chat: String::new() });
/// Where the note that plays is heard.
static WAY: Mutex<Way> = Mutex::new(Way { outside: false, at_ear: None });

fn chose_ear() -> Option<bool> {
    CHOICE.lock().ok().and_then(|c| c.ear)
}

pub(crate) fn chat_opened(chat: Option<&str>) {
    if let Ok(mut choice) = CHOICE.lock() {
        choice.chat_opened(chat);
    }
}

/// Whether the note that plays is heard at the ear. `None` when there is no choice.
pub fn voice_play_at_ear() -> Option<bool> {
    WAY.lock().ok().and_then(|w| w.at_ear)
}

/// Move the note that plays to the ear or back to the loudspeaker. It goes on where it is.
pub fn voice_play_switch_ear() {
    if let Some(at_ear) = voice_play_at_ear()
        && let Ok(mut choice) = CHOICE.lock()
    {
        choice.ear = Some(!at_ear);
    }
}

fn show_way(way: Way) {
    if let Ok(mut now) = WAY.lock() {
        *now = way;
    }
}

pub fn voice_speed() -> u32 {
    SPEED.load(Ordering::Relaxed)
}

/// The next of the speeds, also for a note that plays.
pub fn voice_speed_next() -> u32 {
    let now = voice_speed();
    let next = SPEEDS.iter().copied().find(|&s| s > now).unwrap_or(SPEEDS[0]);
    SPEED.store(next, Ordering::Relaxed);
    if let Ok(slot) = playing_slot().lock()
        && let Some(playing) = slot.as_ref()
    {
        playing.head.set_speed(next);
    }
    next
}

/// Stop a voice note that is playing. It goes on from there when it is played again.
pub fn stop_voice_play() {
    if let Ok(mut current) = playing_slot().lock()
        && let Some(playing) = current.take()
    {
        playing.stop.store(true, Ordering::Relaxed);
        show_way(Way::default());
        leave_at(&playing.path, playing.part());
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
    let (part, _) = voice_play_place(path);
    play_opus(path, &read_voice_file(path)?, part, sender_pk, message_id)
}

/// Play a note that is only in memory from its beginning, or stop it when it plays. `name` stands for its path in
/// [`voice_play_progress`].
pub fn play_opus_bytes(name: &str, opus: &[u8]) -> Result<bool, String> {
    play_opus(name, opus, 0.0, None, None)
}

fn play_opus(
    path: &str,
    bytes: &[u8],
    from: f32,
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
    let mut pcm = decode_opus_blob_to_pcm(bytes)?;
    // Only here, so that old notes are raised too and none is raised twice.
    crate::voice_level::raise(&mut pcm);
    let samples = pcm.len();
    // One that was heard to the end begins again.
    let from = if from < 0.99 { from } else { 0.0 };
    let head = Playhead::new((from * samples as f32) as usize, voice_speed());
    if let Ok(mut current) = playing_slot().lock() {
        *current = Some(PlayingSlot {
            path: path.clone(),
            stop: Arc::clone(&stop),
            head: Arc::clone(&head),
            samples,
        });
    }
    let receipt_peer = sender_pk;
    let receipt_mid = message_id;
    thread::spawn(move || {
        // A played receipt means the person heard it: never send one when no output
        // device opened and nothing came out of the speaker.
        let heard = play_to_end(pcm, &head, &stop);
        let mut natural_complete = false;
        if let Ok(mut current) = playing_slot().lock() {
            if current.as_ref().is_some_and(|s| Arc::ptr_eq(&s.stop, &stop)) {
                let part = current.take().map_or(0.0, |s| s.part());
                show_way(Way::default());
                if !heard {
                    // It goes on from there when it is played again.
                    leave_at(&path, part);
                } else if let Ok(mut left) = LEFT_AT.lock() {
                    left.take_if(|(left, _)| *left == path);
                }
                natural_complete = heard;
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

/// Play until the note is over. False when it was stopped or could not be played.
fn play_to_end(pcm: Vec<i16>, head: &Arc<Playhead>, stop: &AtomicBool) -> bool {
    /// A call that ends or a headset that comes takes the speaker away once or twice in a row, not
    /// more.
    const MOST_SPEAKERS: usize = 5;
    /// One that played this long was a good one.
    const GOOD: Duration = Duration::from_secs(1);
    const AGAIN_AFTER: Duration = Duration::from_millis(50);
    /// What the speaker had taken and nobody heard.
    const AGAIN: usize = SAMPLE_RATE_HZ as usize / 10;
    let player = Arc::new(Mutex::new(Player::new(pcm, Arc::clone(head))));
    let mut outside = false;
    let mut lost = 0;
    while lost < MOST_SPEAKERS {
        let from = Arc::clone(&player);
        let chosen = chose_ear();
        let next = move || from.lock().map_or(0, |mut p| p.next_sample());
        let output = match Output::start(chosen, next) {
            Ok(output) => output,
            Err(e) => {
                crate::flow_log::warn("Voice", format!("voice note not played: {e}"));
                return false;
            }
        };
        let way = output.way();
        if outside && !way.outside {
            // Headphones were pulled out: nobody else is meant to hear the rest.
            return false;
        }
        outside = way.outside;
        if stop.load(Ordering::Relaxed) {
            // The next note says itself where it is heard.
            return false;
        }
        show_way(way);
        let since = Instant::now();
        let end = wait_for_end(head, stop, &output, chosen);
        drop(output);
        match end {
            End::Heard => return true,
            End::Stopped => return false,
            End::Switched => lost = 0,
            End::SpeakerGone if since.elapsed() >= GOOD => lost = 1,
            End::SpeakerGone => {
                lost += 1;
                // Android is still changing the way of the sound.
                thread::sleep(AGAIN_AFTER * lost as u32);
            }
        }
        head.go_to(head.at().saturating_sub(AGAIN));
    }
    false
}

#[derive(Debug, PartialEq, Eq)]
enum End {
    Heard,
    /// By the person, or because the speaker takes no more sound.
    Stopped,
    /// The sound has to go another way now.
    SpeakerGone,
    /// The person chose ear or loudspeaker.
    Switched,
}

/// Wait until the note is over. `chosen`: ear or loudspeaker, as `output` was started.
fn wait_for_end(head: &Playhead, stop: &AtomicBool, output: &Output, chosen: Option<bool>) -> End {
    const TICK: Duration = Duration::from_millis(50);
    const STUCK: Duration = Duration::from_secs(5);
    /// What the speaker still holds when it has taken the last sample.
    const TAIL: Duration = Duration::from_millis(300);
    let (mut at, mut moved) = (head.at(), Instant::now());
    let mut ended = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            return End::Stopped;
        }
        if output.gone() && !head.ended() {
            return End::SpeakerGone;
        }
        if chose_ear() != chosen && output.way().at_ear.is_some() && !head.ended() {
            return End::Switched;
        }
        ended = if head.ended() { ended.or_else(|| Some(Instant::now())) } else { None };
        if ended.is_some_and(|since: Instant| since.elapsed() >= TAIL) {
            return End::Heard;
        }
        if head.at() != at {
            (at, moved) = (head.at(), Instant::now());
        } else if ended.is_none() && moved.elapsed() > STUCK {
            crate::flow_log::warn("Voice", "voice note not played: the speaker takes no sound");
            return End::Stopped;
        }
        thread::sleep(TICK);
    }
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

#[cfg(test)]
mod tests {
    use super::{Choice, LinearResampler, SAMPLE_RATE_HZ, read_voice_file};

    #[test]
    fn the_ear_is_chosen_for_one_chat() {
        let mut choice = Choice::default();
        choice.chat_opened(Some("a"));
        choice.ear = Some(true);
        choice.chat_opened(None);
        choice.chat_opened(Some("a"));
        assert_eq!(choice.ear, Some(true), "the app was only in the background");
        choice.chat_opened(Some("b"));
        assert_eq!(choice.ear, None);
    }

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
