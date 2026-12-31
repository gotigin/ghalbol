//! Platform microphone capture + speaker playback for native call voice.
//!
//! * Desktop (Linux/macOS/Windows): [`DeviceAudioBackend`] uses `cpal`, at the engine's 48 kHz
//!   when the device can, else resampled. Down-mixed to mono.
//! * Android: [`DeviceAudioBackend`] uses Oboe, opened as a voice call.
//! * iPhone: [`DeviceAudioBackend`] uses Apple's voice call unit (`apple_audio.rs`).
//! * Android before audio init, and headless builds: [`SilenceAudioBackend`] keeps the 20 ms clock
//!   alive (silent capture, discarded playout).
//!
//! All streams live on a dedicated OS thread that owns them for their whole lifetime (they are not
//! `Send` everywhere); audio crosses threads only through channels and a lock-free queue. When a
//! device goes away, that thread opens the current one, and the call goes on. So it does when there
//! is none: [`MissingSound`] tells the call screen, and a device that is connected later is used.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::FRAME_SAMPLES;
use super::missing_sound::MissingSound;
use super::session::{AudioBackend, AudioStreams, PlayoutWant};
use super::{log_audio_info, log_audio_warn};

/// Engine sample rate (mono). The codec and jitter buffer all assume this.
const ENGINE_RATE: u32 = super::SAMPLE_RATE_HZ;

/// Pick the cpal backend where audio I/O is wired up, else the silent fallback.
pub fn default_audio_backend() -> Box<dyn AudioBackend> {
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "ios"
    ))]
    {
        Box::new(DeviceAudioBackend::new())
    }
    #[cfg(target_os = "android")]
    {
        // cpal/Oboe needs the JavaVM + Context first (see `set_android_audio_ready`).
        // Until the `:p2p` JNI init runs, fall back to silence so we never panic.
        if android_audio_ready() {
            Box::new(DeviceAudioBackend::new())
        } else {
            log_audio_warn(
                "android audio not initialized (initAndroidAudio not called) — silent".to_string(),
            );
            Box::new(SilenceAudioBackend::new())
        }
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "ios",
        target_os = "android"
    )))]
    {
        Box::new(SilenceAudioBackend::new())
    }
}

/// Android only: set once the JNI side has handed cpal/Oboe the JavaVM + Context.
#[cfg(target_os = "android")]
static ANDROID_AUDIO_READY: AtomicBool = AtomicBool::new(false);

/// Called from the `:p2p` JNI init after `ndk_context::initialize_android_context`.
#[cfg(target_os = "android")]
pub fn set_android_audio_ready() {
    ANDROID_AUDIO_READY.store(true, Ordering::Relaxed);
    log_audio_info("android audio ready (cpal/Oboe enabled)".to_string());
}

#[cfg(target_os = "android")]
fn android_audio_ready() -> bool {
    ANDROID_AUDIO_READY.load(Ordering::Relaxed)
}

#[cfg(target_os = "android")]
pub(crate) fn is_android_audio_ready() -> bool {
    android_audio_ready()
}

/// Streaming linear resampler (mono). `step` is how far the read head moves
/// through the input for one output sample (`in_rate / out_rate`).
/// Downsampling (48 kHz engine → 44.1 kHz device, step ≈ 1.09) must skip input
/// samples. Treating that step as one output per input plays the engine clock
/// at the device clock and drops every tone by 44100/48000.
pub(crate) struct LinearResampler {
    /// Output spacing measured in input samples (`in_rate / out_rate`).
    step: f64,
    /// Read position inside the current input interval, in input samples.
    /// Values ≥ 1 mean this interval is already behind the read head (skip it).
    t: f64,
    prev: f32,
    have_prev: bool,
}

impl LinearResampler {
    pub(crate) fn new(in_rate: u32, out_rate: u32) -> Self {
        let step = in_rate.max(1) as f64 / out_rate.max(1) as f64;
        Self {
            step,
            t: 0.0,
            prev: 0.0,
            have_prev: false,
        }
    }

    pub(crate) fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &s in input {
            if !self.have_prev {
                self.prev = s;
                self.have_prev = true;
                continue;
            }
            while self.t < 1.0 {
                let v = self.prev + (s - self.prev) * (self.t as f32);
                out.push(v);
                self.t += self.step;
            }
            // One input sample consumed. If `step` > 1 the head may still be
            // past this interval; the next samples then emit nothing until it
            // catches up. Collapsing `t` below 1 here would force one output
            // per input whenever step < 2.
            self.t -= 1.0;
            self.prev = s;
        }
    }
}

fn f32_to_i16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
}

/// Silent backend: emits zero frames every 20 ms and drops playout. Keeps the
/// session clock alive so the transport/jitter/stats path is fully exercised.
/// Used where cpal has no usable I/O: Android before JNI audio init and any
/// platform without a cpal host (desktop always uses [`DeviceAudioBackend`]).
#[cfg(any(
    test,
    not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "ios"
    ))
))]
pub struct SilenceAudioBackend {
    stop: Arc<AtomicBool>,
}

#[cfg(any(
    test,
    not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "ios"
    ))
))]
impl Default for SilenceAudioBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(
    test,
    not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "ios"
    ))
))]
impl SilenceAudioBackend {
    pub fn new() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[cfg(any(
    test,
    not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows",
        target_os = "ios"
    ))
))]
impl AudioBackend for SilenceAudioBackend {
    fn start(&mut self) -> Result<AudioStreams, String> {
        let (cap_tx, capture_rx) = mpsc::channel::<Vec<i16>>(64);
        let (playout_tx, mut playout_rx) = mpsc::channel::<Vec<i16>>(256);
        let stop = Arc::clone(&self.stop);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(20));
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                tick.tick().await;
                if cap_tx.try_send(vec![0i16; FRAME_SAMPLES]).is_err() && cap_tx.is_closed() {
                    break;
                }
            }
        });
        let playout_want = super::session::frame_clock(Arc::clone(&self.stop));
        let stop_play = Arc::clone(&self.stop);
        tokio::spawn(async move {
            loop {
                if stop_play.load(Ordering::Relaxed) {
                    break;
                }
                match tokio::time::timeout(Duration::from_millis(50), playout_rx.recv()).await {
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(_) => {}
                }
            }
        });
        Ok(AudioStreams {
            capture_rx,
            playout_tx,
            playout_want,
        })
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "ios",
    target_os = "android"
))]
pub use device_backend::DeviceAudioBackend;

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "ios",
    target_os = "android"
))]
mod device_backend {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Frames asked for but not delivered yet, at most.
    const MAX_REQUESTED: usize = 8;

    /// What the speaker callback reports to the audio thread.
    #[derive(Default)]
    pub(super) struct SpeakerState {
        /// Most samples (per channel) one callback asked for.
        pub(super) largest_read: AtomicUsize,
        /// How often the speaker asked for sound.
        pub(super) reads: AtomicUsize,
        /// Callbacks that found too little sound waiting.
        underruns: AtomicUsize,
    }

    /// Decides when to ask for the next frame, so that little sound waits for the speaker but it
    /// never runs dry. Works in samples at the device rate.
    pub(super) struct PlayoutPacer {
        frame: usize,
        reserve: usize,
        max_reserve: usize,
        underruns_seen: usize,
    }

    impl PlayoutPacer {
        pub(super) fn new(rate: u32) -> Self {
            let frame = rate as usize * super::super::FRAME_MS as usize / 1000;
            Self {
                frame,
                reserve: frame / 2,
                max_reserve: frame * 4,
                underruns_seen: 0,
            }
        }

        /// Ask for one more frame? `waiting` counts sound that waits or is already asked for.
        pub(super) fn wants_frame(
            &mut self,
            waiting: usize,
            largest_read: usize,
            underruns: usize,
        ) -> bool {
            if underruns != self.underruns_seen {
                self.underruns_seen = underruns;
                // This device or a busy moment needs more in hand.
                self.reserve = (self.reserve + self.frame / 2).min(self.max_reserve);
            }
            waiting < largest_read + self.reserve
        }

        /// How this speaker behaved, for the log.
        fn report(&self, state: &SpeakerState) -> String {
            let ms = |samples: usize| samples * super::super::FRAME_MS as usize / self.frame;
            format!(
                "speaker: block_ms={} reserve_ms={} underruns={}",
                ms(state.largest_read.load(Ordering::Relaxed)),
                ms(self.reserve),
                self.underruns_seen,
            )
        }
    }

    pub struct DeviceAudioBackend {
        stop: Arc<AtomicBool>,
        missing: Arc<MissingSound>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Default for DeviceAudioBackend {
        fn default() -> Self {
            Self::new()
        }
    }

    impl DeviceAudioBackend {
        pub fn new() -> Self {
            Self {
                stop: Arc::new(AtomicBool::new(false)),
                missing: Arc::default(),
                thread: None,
            }
        }
    }

    impl AudioBackend for DeviceAudioBackend {
        fn start(&mut self) -> Result<AudioStreams, String> {
            let (cap_tx, capture_rx) = mpsc::channel::<Vec<i16>>(64);
            let (playout_tx, playout_rx) = mpsc::channel::<Vec<i16>>(MAX_REQUESTED);
            let (want_tx, playout_want) = mpsc::channel::<PlayoutWant>(MAX_REQUESTED);
            let stop = Arc::clone(&self.stop);
            let missing = Arc::clone(&self.missing);

            // The audio thread builds + owns both cpal streams (not Send) and says here when the
            // speaker runs, or that the call has to start without one.
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
            let thread = std::thread::Builder::new()
                .name("ghalbol-audio".into())
                .spawn(move || {
                    audio_thread_main(stop, &missing, cap_tx, playout_rx, want_tx, ready_tx);
                })
                .map_err(|e| format!("spawn audio thread: {e}"))?;
            self.thread = Some(thread);
            #[cfg(target_os = "linux")]
            super::super::sound_blocks::watch_for_dummies(&self.stop, &self.missing);

            if ready_rx.recv_timeout(HANGING).is_err() {
                // The device hangs. When it answers after all, the thread goes on with it.
                log_audio_warn("speaker does not answer, the call starts without it".to_string());
                self.missing.speaker_failed(true);
                // It waited for the speaker until now. The first sound it hears clears this.
                self.missing.mic_failed(true);
                if ready_rx.try_recv().is_ok() {
                    self.missing.speaker_failed(false);
                }
            }
            Ok(AudioStreams {
                capture_rx,
                playout_tx,
                playout_want,
            })
        }

        fn stop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let Some(thread) = self.thread.take() else {
                return;
            };
            // A device that hangs cannot be waited for. Its thread ends when it answers.
            let until = Instant::now() + HANGING;
            while !thread.is_finished() {
                if Instant::now() >= until {
                    log_audio_warn("sound device does not answer, left alone".to_string());
                    return;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let _ = thread.join();
        }

        fn missing(&self) -> Option<Arc<MissingSound>> {
            Some(Arc::clone(&self.missing))
        }
    }

    impl Drop for DeviceAudioBackend {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// The speaker side of a stream callback. Never waits and never allocates.
    pub(super) struct SpeakerFeed {
        queue: rtrb::Consumer<f32>,
        state: Arc<SpeakerState>,
        started: bool,
        last: f32,
    }

    impl SpeakerFeed {
        /// Start one callback that needs `frames` samples from [`Self::next_sample`].
        /// False when too little sound waits.
        pub(super) fn begin(&mut self, frames: usize) -> bool {
            self.state.largest_read.fetch_max(frames, Ordering::Relaxed);
            self.state.reads.fetch_add(1, Ordering::Relaxed);
            self.started |= !self.queue.is_empty();
            let short = self.started && self.queue.slots() < frames;
            if short {
                self.state.underruns.fetch_add(1, Ordering::Relaxed);
            }
            !short
        }

        pub(super) fn next_sample(&mut self) -> f32 {
            // Fade out instead of stopping short, which would click.
            self.last = self.queue.pop().unwrap_or(self.last * 0.98);
            self.last
        }
    }

    /// The microphone side: device samples (mono) in, 20 ms engine frames out.
    pub(super) struct MicFeed {
        resampler: LinearResampler,
        resampled: Vec<f32>,
        frame: Vec<i16>,
        out: MicOut,
    }

    /// Where the microphone's sound goes.
    #[derive(Clone)]
    pub(super) struct MicOut {
        frames: mpsc::Sender<Vec<i16>>,
        /// Set whenever sound arrives.
        heard: Arc<AtomicBool>,
    }

    impl MicOut {
        pub(super) fn new(frames: mpsc::Sender<Vec<i16>>) -> Self {
            Self {
                frames,
                heard: Arc::new(AtomicBool::new(false)),
            }
        }
    }

    impl MicFeed {
        pub(super) fn new(rate: u32, out: MicOut) -> Self {
            Self {
                resampler: LinearResampler::new(rate, ENGINE_RATE),
                resampled: Vec::with_capacity(2048),
                frame: Vec::with_capacity(FRAME_SAMPLES),
                out,
            }
        }

        pub(super) fn push(&mut self, mono: &[f32]) {
            self.out.heard.store(true, Ordering::Relaxed);
            self.resampled.clear();
            self.resampler.process(mono, &mut self.resampled);
            for v in &self.resampled {
                self.frame.push(f32_to_i16(*v));
                if self.frame.len() == FRAME_SAMPLES {
                    let _ = self.out.frames.try_send(std::mem::take(&mut self.frame));
                    self.frame.reserve(FRAME_SAMPLES);
                }
            }
        }
    }

    /// An open speaker stream, and the audio thread's end of its queue.
    pub(super) struct OpenSpeaker<S> {
        pub(super) stream: S,
        pub(super) rate: u32,
        pub(super) queue: rtrb::Producer<f32>,
        pub(super) state: Arc<SpeakerState>,
    }

    /// The queue between the audio thread and a speaker that runs at `rate`: mono, 1 s.
    pub(super) fn speaker_queue(
        rate: u32,
    ) -> (rtrb::Producer<f32>, SpeakerFeed, Arc<SpeakerState>) {
        let (speaker, queue) = rtrb::RingBuffer::new(rate as usize);
        let state = Arc::new(SpeakerState::default());
        let feed = SpeakerFeed {
            queue,
            state: Arc::clone(&state),
            started: false,
            last: 0.0,
        };
        (speaker, feed, state)
    }

    #[cfg(target_os = "ios")]
    use super::apple_device::{open_mic, open_speaker};
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    use super::cpal_device::{open_mic, open_speaker};
    #[cfg(target_os = "android")]
    use super::oboe_device::{open_mic, open_speaker};

    /// Wait before a device is opened again when that just failed, or when it left at once.
    const REOPEN_WAIT: Duration = Duration::from_millis(200);
    /// How long a call may be without a device before it says so, and starts without one. Android
    /// closes a stream that is opened while the sound moves from the ringtone to the call, and the
    /// next one works.
    const MISSING_AFTER: Duration = Duration::from_secs(2);
    /// A device that has not answered for this long is not waited for.
    const HANGING: Duration = Duration::from_secs(5);
    /// Wait before looking again for a device that is missing.
    const MISSING_RETRY: Duration = Duration::from_secs(2);
    /// A microphone that delivers nothing for this long, not even silence, is opened again.
    const MIC_STUCK: Duration = Duration::from_secs(3);
    /// A speaker that has not asked for sound for this long after it opened counts as missing. One
    /// that stops asking is opened again: a device can go away without an error (Linux, when the
    /// sound service ends).
    const SPEAKER_SILENT: Duration = Duration::from_secs(3);

    /// Runs the speaker, and the microphone on a thread of its own: a new route (speaker button,
    /// headset) closes both, and neither should wait for the other to come back.
    fn audio_thread_main(
        stop: Arc<AtomicBool>,
        missing: &Arc<MissingSound>,
        cap_tx: mpsc::Sender<Vec<i16>>,
        mut playout_rx: mpsc::Receiver<Vec<i16>>,
        want_tx: mpsc::Sender<PlayoutWant>,
        ready_tx: std::sync::mpsc::Sender<()>,
    ) {
        // The microphone waits for the first speaker, but not for one that hangs. `cap_tx` stays
        // open here as well: the call would end with it.
        let (mic_go, mic_wait) = std::sync::mpsc::channel::<()>();
        let (mic_stop, mic_missing, mic_tx) =
            (Arc::clone(&stop), Arc::clone(missing), cap_tx.clone());
        let mic = std::thread::Builder::new()
            .name("ghalbol-mic".into())
            .spawn(move || {
                let _ = mic_wait.recv_timeout(HANGING);
                mic_thread_main(&mic_stop, &mic_missing, &mic_tx);
            })
            .map_err(|e| {
                log_audio_warn(format!("mic thread: {e}"));
                missing.mic_failed(true);
            })
            .ok();
        let start_call = || {
            let _ = ready_tx.send(());
            let _ = mic_go.send(());
        };
        // Set by a stream that failed or whose device went away.
        let gone = Arc::new(AtomicBool::new(false));
        let mut speaker = open_some_speaker(open_speaker, &stop, &gone, missing, &start_call);
        start_call();
        let mut silent_since = None;
        while let Some(open) = speaker {
            let opened = Instant::now();
            let silent = (missing.as_ref(), &mut silent_since);
            if !run_speaker(&stop, &gone, silent, open, &mut playout_rx, &want_tx) {
                break;
            }
            log_audio_info("speaker went away, opening the current one".to_string());
            if opened.elapsed() < REOPEN_WAIT {
                std::thread::sleep(REOPEN_WAIT);
            }
            speaker = open_some_speaker(open_speaker, &stop, &gone, missing, || ());
        }
        // The session may have ended first; the mic must close as well.
        stop.store(true, Ordering::Relaxed);
        if let Some(mic) = mic {
            let _ = mic.join();
        }
        log_audio_info("audio devices stopped".to_string());
    }

    /// Sleep, but not past the end of the call.
    fn pause(stop: &AtomicBool, wait: Duration) {
        let until = Instant::now() + wait;
        while !stop.load(Ordering::Relaxed) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The current speaker, as soon as one opens. After [`MISSING_AFTER`] it counts as missing, and
    /// `none_yet` runs. `None` when the call ended first.
    pub(super) fn open_some_speaker<S>(
        open: impl Fn(&Arc<AtomicBool>) -> Result<S, String>,
        stop: &AtomicBool,
        gone: &Arc<AtomicBool>,
        missing: &MissingSound,
        none_yet: impl Fn(),
    ) -> Option<S> {
        let until = Instant::now() + MISSING_AFTER;
        let mut warned = false;
        let mut late = false;
        while !stop.load(Ordering::Relaxed) {
            gone.store(false, Ordering::Relaxed);
            match open(gone) {
                Ok(speaker) => return Some(speaker),
                Err(e) if !warned => log_audio_warn(format!("open speaker, trying again: {e}")),
                Err(_) => {}
            }
            warned = true;
            if !late && Instant::now() >= until {
                late = true;
                log_audio_warn("no speaker, the call goes on without it".to_string());
                missing.speaker_failed(true);
                none_yet();
            }
            pause(stop, if late { MISSING_RETRY } else { REOPEN_WAIT });
        }
        None
    }

    /// The mic is optional: a call still works one-way without it, and one that is connected
    /// later is picked up.
    fn mic_thread_main(
        stop: &AtomicBool,
        missing: &MissingSound,
        cap_tx: &mpsc::Sender<Vec<i16>>,
    ) {
        const POLL: Duration = Duration::from_millis(10);
        let gone = Arc::new(AtomicBool::new(false));
        let out = MicOut::new(cap_tx.clone());
        let mut warned = false;
        let mut heard_last = Instant::now();
        let mut follow_route = true;
        while !stop.load(Ordering::Relaxed) {
            gone.store(false, Ordering::Relaxed);
            let opened = Instant::now();
            let wait = match open_mic(&out, &gone, follow_route) {
                Ok(_mic) => {
                    let mut heard_at = Instant::now();
                    while !stop.load(Ordering::Relaxed) && !gone.load(Ordering::Relaxed) {
                        std::thread::sleep(POLL);
                        if out.heard.swap(false, Ordering::Relaxed) {
                            heard_at = Instant::now();
                            heard_last = heard_at;
                            warned = false;
                            missing.mic_failed(false);
                        } else if heard_at.elapsed() > MIC_STUCK {
                            log_audio_warn("mic delivers nothing, opening it again".to_string());
                            follow_route = false;
                            break;
                        }
                    }
                    REOPEN_WAIT.saturating_sub(opened.elapsed())
                }
                Err(e) => {
                    if !warned {
                        log_audio_warn(format!("no mic, the call is playback-only: {e}"));
                    }
                    warned = true;
                    MISSING_RETRY
                }
            };
            if heard_last.elapsed() >= MISSING_AFTER {
                missing.mic_failed(true);
            }
            pause(stop, wait);
        }
    }

    /// Bridge engine playout (mono 48 kHz) → speaker queue. Returns true when the speaker went
    /// away and the call goes on.
    pub(super) fn run_speaker<S>(
        stop: &AtomicBool,
        gone: &AtomicBool,
        (missing, silent_since): (&MissingSound, &mut Option<Instant>),
        speaker: OpenSpeaker<S>,
        playout_rx: &mut mpsc::Receiver<Vec<i16>>,
        want_tx: &mpsc::Sender<PlayoutWant>,
    ) -> bool {
        let OpenSpeaker {
            stream: _stream,
            rate,
            queue: mut speaker,
            state,
        } = speaker;
        let running = || !stop.load(Ordering::Relaxed) && !gone.load(Ordering::Relaxed);
        // Counted over all speakers that opened and never asked for sound.
        let since = *silent_since.get_or_insert_with(Instant::now);
        loop {
            if state.largest_read.load(Ordering::Relaxed) > 0 {
                *silent_since = None;
                missing.speaker_failed(false);
                break;
            }
            if since.elapsed() >= SPEAKER_SILENT {
                missing.speaker_failed(true);
            }
            if !running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        // Meant for the speaker before this one.
        while playout_rx.try_recv().is_ok() {}
        let _ = want_tx.try_send(PlayoutWant::CatchUp);
        let mut pacer = PlayoutPacer::new(rate);
        let mut requested = 0usize;
        let mut resampler = LinearResampler::new(ENGINE_RATE, rate);
        let mut mono_out: Vec<f32> = Vec::with_capacity(2048);
        let mut reads = 0;
        let mut asked_at = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let now_read = state.reads.load(Ordering::Relaxed);
            if now_read != reads {
                reads = now_read;
                asked_at = Instant::now();
            }
            let stuck = asked_at.elapsed() >= SPEAKER_SILENT;
            if stuck {
                log_audio_warn("speaker stopped asking for sound".to_string());
            }
            if stuck || gone.load(Ordering::Relaxed) {
                log_audio_info(pacer.report(&state));
                return true;
            }
            match playout_rx.try_recv() {
                Ok(frame) => {
                    requested = requested.saturating_sub(1);
                    let fin: Vec<f32> = frame.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                    mono_out.clear();
                    resampler.process(&fin, &mut mono_out);
                    for &m in &mono_out {
                        if speaker.push(m).is_err() {
                            break;
                        }
                    }
                }
                Err(mpsc::error::TryRecvError::Empty) => {
                    let queued = speaker.buffer().capacity() - speaker.slots();
                    let waiting = queued + requested * pacer.frame;
                    let largest_read = state.largest_read.load(Ordering::Relaxed);
                    let underruns = state.underruns.load(Ordering::Relaxed);
                    if pacer.wants_frame(waiting, largest_read, underruns)
                        && want_tx.try_send(PlayoutWant::Frame).is_ok()
                    {
                        requested += 1;
                    } else {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
                Err(mpsc::error::TryRecvError::Disconnected) => break,
            }
        }
        log_audio_info(pacer.report(&state));
        false
    }
}

#[cfg(any(target_os = "ios", all(test, target_os = "macos")))]
#[path = "apple_audio.rs"]
mod apple_device;
#[cfg(target_os = "ios")]
pub(super) use apple_device::open_again;

/// Desktop streams.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod cpal_device {
    use super::super::sound_blocks::{Blocks, Side};
    use super::device_backend::{MicFeed, MicOut, OpenSpeaker, SpeakerFeed, speaker_queue};
    use super::*;

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, Sample, SupportedStreamConfig, SupportedStreamConfigRange};

    /// The device's default, but at the engine rate when it can: then nothing is resampled here.
    fn at_engine_rate(
        default: SupportedStreamConfig,
        mut ranges: impl Iterator<Item = SupportedStreamConfigRange>,
    ) -> SupportedStreamConfig {
        ranges
            .find(|r| {
                r.channels() == default.channels()
                    && r.sample_format() == default.sample_format()
                    && (r.min_sample_rate().0..=r.max_sample_rate().0).contains(&ENGINE_RATE)
            })
            .map(|r| r.with_sample_rate(cpal::SampleRate(ENGINE_RATE)))
            .unwrap_or(default)
    }

    fn on_error(
        what: &'static str,
        gone: &Arc<AtomicBool>,
        blocks: &Blocks,
    ) -> impl Fn(cpal::StreamError) + use<> {
        let gone = Arc::clone(gone);
        let blocks = blocks.clone();
        // Any error ends the stream, and the call opens a new one. On Linux an underrun can leave it
        // in a state where cpal only repeats the error, as fast as it can, and plays nothing more.
        move |e| {
            if !gone.swap(true, Ordering::Relaxed) {
                log_audio_warn(format!("{what} stream error: {e}"));
                blocks.failed();
            }
        }
    }

    pub(super) fn open_speaker(
        gone: &Arc<AtomicBool>,
    ) -> Result<OpenSpeaker<cpal::Stream>, String> {
        let dev = cpal::default_host()
            .default_output_device()
            .ok_or("no default output device")?;
        let default = dev
            .default_output_config()
            .map_err(|e| format!("output config: {e}"))?;
        let config = match dev.supported_output_configs() {
            Ok(ranges) => at_engine_rate(default, ranges),
            Err(_) => default,
        };
        let rate = config.sample_rate().0;
        let blocks = Blocks::choose(Side::Speaker, rate);
        let (queue, feed, state) = speaker_queue(rate);
        let stream = build_output_stream(&dev, &config, feed, gone, &blocks)
            .and_then(|s| {
                s.play()
                    .map(|()| s)
                    .map_err(|e| format!("start output: {e}"))
            })
            .inspect_err(|_| blocks.failed())?;
        blocks.watch(gone);
        log_audio_info(format!(
            "speaker up: {rate}Hz x{} {blocks}",
            config.channels()
        ));
        Ok(OpenSpeaker {
            stream,
            rate,
            queue,
            state,
        })
    }

    pub(super) fn open_mic(
        out: &MicOut,
        gone: &Arc<AtomicBool>,
        _follow_route: bool,
    ) -> Result<cpal::Stream, String> {
        let dev = cpal::default_host()
            .default_input_device()
            .ok_or("no default input device")?;
        let default = dev
            .default_input_config()
            .map_err(|e| format!("input config: {e}"))?;
        let config = match dev.supported_input_configs() {
            Ok(ranges) => at_engine_rate(default, ranges),
            Err(_) => default,
        };
        let blocks = Blocks::choose(Side::Mic, config.sample_rate().0);
        let feed = MicFeed::new(config.sample_rate().0, out.clone());
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build_input::<f32>(&dev, &config, feed, gone, &blocks),
            cpal::SampleFormat::I16 => build_input::<i16>(&dev, &config, feed, gone, &blocks),
            cpal::SampleFormat::U16 => build_input::<u16>(&dev, &config, feed, gone, &blocks),
            other => Err(format!("unsupported input format {other:?}")),
        }
        .and_then(|s| s.play().map(|()| s).map_err(|e| format!("start mic: {e}")))
        .inspect_err(|_| blocks.failed())?;
        blocks.watch(gone);
        log_audio_info(format!(
            "mic up: {}Hz x{} {blocks}",
            config.sample_rate().0,
            config.channels()
        ));
        Ok(stream)
    }

    fn build_output_stream(
        dev: &cpal::Device,
        config: &SupportedStreamConfig,
        feed: SpeakerFeed,
        gone: &Arc<AtomicBool>,
        blocks: &Blocks,
    ) -> Result<cpal::Stream, String> {
        match config.sample_format() {
            cpal::SampleFormat::F32 => build_output::<f32>(dev, config, feed, gone, blocks),
            cpal::SampleFormat::I16 => build_output::<i16>(dev, config, feed, gone, blocks),
            cpal::SampleFormat::U16 => build_output::<u16>(dev, config, feed, gone, blocks),
            other => Err(format!("unsupported output format {other:?}")),
        }
    }

    fn build_output<T>(
        dev: &cpal::Device,
        config: &SupportedStreamConfig,
        mut feed: SpeakerFeed,
        gone: &Arc<AtomicBool>,
        blocks: &Blocks,
    ) -> Result<cpal::Stream, String>
    where
        T: cpal::SizedSample + FromSample<f32>,
    {
        let channels = config.channels().max(1) as usize;
        let mut late = blocks.late(gone);
        dev.build_output_stream(
            &blocks.apply(config),
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                late.callback(data.len() / channels);
                if !feed.begin(data.len() / channels) {
                    late.queue_was_short();
                }
                for frame in data.chunks_mut(channels) {
                    frame.fill(T::from_sample(feed.next_sample()));
                }
            },
            on_error("output", gone, blocks),
            None,
        )
        .map_err(|e| format!("build output stream: {e}"))
    }

    fn build_input<T>(
        dev: &cpal::Device,
        config: &SupportedStreamConfig,
        mut feed: MicFeed,
        gone: &Arc<AtomicBool>,
        blocks: &Blocks,
    ) -> Result<cpal::Stream, String>
    where
        T: cpal::SizedSample,
        f32: FromSample<T>,
    {
        let channels = config.channels().max(1) as usize;
        let mut late = blocks.late(gone);
        let mut mono: Vec<f32> = Vec::with_capacity(2048);
        dev.build_input_stream(
            &blocks.apply(config),
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                late.callback(data.len() / channels);
                mono.clear();
                mono.extend(data.chunks(channels).map(|frame| {
                    frame.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32
                }));
                feed.push(&mono);
            },
            on_error("input", gone, blocks),
            None,
        )
        .map_err(|e| format!("build input stream: {e}"))
    }
}

/// Android streams, opened as a voice call: the phone then uses its call volume, its call
/// microphone tuning, and the route that `CallAudioRoute` picks. cpal cannot ask for that.
#[cfg(target_os = "android")]
mod oboe_device {
    use super::device_backend::{MicFeed, MicOut, OpenSpeaker, SpeakerFeed, speaker_queue};
    use super::*;

    use oboe::{
        AudioApi, AudioInputCallback, AudioInputStreamSafe, AudioOutputCallback,
        AudioOutputStreamSafe, AudioStream, AudioStreamAsync, AudioStreamBase, AudioStreamBuilder,
        AudioStreamSafe, ContentType, DataCallbackResult, Error, Input, InputPreset, Mono, Output,
        PerformanceMode, SampleRateConversionQuality, Usage,
    };

    pub(super) struct Speaker {
        feed: SpeakerFeed,
        gone: Arc<AtomicBool>,
    }

    impl AudioOutputCallback for Speaker {
        type FrameType = (f32, Mono);

        fn on_audio_ready(
            &mut self,
            _stream: &mut dyn AudioOutputStreamSafe,
            data: &mut [f32],
        ) -> DataCallbackResult {
            self.feed.begin(data.len());
            for sample in data {
                *sample = self.feed.next_sample();
            }
            DataCallbackResult::Continue
        }

        fn on_error_after_close(&mut self, _stream: &mut dyn AudioOutputStreamSafe, e: Error) {
            log_audio_warn(format!("output stream error: {e:?}"));
            self.gone.store(true, Ordering::Relaxed);
        }
    }

    pub(super) struct Mic {
        feed: MicFeed,
        gone: Arc<AtomicBool>,
    }

    impl AudioInputCallback for Mic {
        type FrameType = (f32, Mono);

        fn on_audio_ready(
            &mut self,
            _stream: &mut dyn AudioInputStreamSafe,
            data: &[f32],
        ) -> DataCallbackResult {
            self.feed.push(data);
            DataCallbackResult::Continue
        }

        fn on_error_after_close(&mut self, _stream: &mut dyn AudioInputStreamSafe, e: Error) {
            log_audio_warn(format!("input stream error: {e:?}"));
            self.gone.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn open_speaker(
        gone: &Arc<AtomicBool>,
    ) -> Result<OpenSpeaker<AudioStreamAsync<Output, Speaker>>, String> {
        let (queue, feed, state) = speaker_queue(ENGINE_RATE);
        let mut stream = AudioStreamBuilder::default()
            .set_output()
            .set_mono()
            .set_f32()
            .set_sample_rate(ENGINE_RATE as i32)
            .set_sample_rate_conversion_quality(SampleRateConversionQuality::Medium)
            .set_channel_conversion_allowed(true)
            .set_format_conversion_allowed(true)
            .set_performance_mode(PerformanceMode::LowLatency)
            .set_usage(Usage::VoiceCommunication)
            .set_content_type(ContentType::Speech)
            .set_callback(Speaker {
                feed,
                gone: Arc::clone(gone),
            })
            .open_stream()
            .map_err(|e| format!("open output: {e:?}"))?;

        stream.start().map_err(|e| format!("start output: {e:?}"))?;
        log_audio_info(format!(
            "speaker up: {}Hz {:?} {:?}",
            stream.get_sample_rate(),
            stream.get_audio_api(),
            stream.get_performance_mode(),
        ));
        Ok(OpenSpeaker {
            stream,
            rate: ENGINE_RATE,
            queue,
            state,
        })
    }

    /// `follow_route`: through OpenSL ES, which moves an open stream to the new microphone when the
    /// route changes. AAudio closes it instead, and opening another takes most of a second.
    pub(super) fn open_mic(
        out: &MicOut,
        gone: &Arc<AtomicBool>,
        follow_route: bool,
    ) -> Result<AudioStreamAsync<Input, Mic>, String> {
        if follow_route {
            match open_mic_with(AudioApi::OpenSLES, out, gone) {
                Ok(mic) => return Ok(mic),
                Err(e) => log_audio_warn(format!("mic that follows the route: {e}")),
            }
        }
        open_mic_with(AudioApi::Unspecified, out, gone)
    }

    fn open_mic_with(
        api: AudioApi,
        out: &MicOut,
        gone: &Arc<AtomicBool>,
    ) -> Result<AudioStreamAsync<Input, Mic>, String> {
        let mut mic = AudioStreamBuilder::default()
            .set_input()
            .set_mono()
            .set_f32()
            .set_sample_rate(ENGINE_RATE as i32)
            .set_sample_rate_conversion_quality(SampleRateConversionQuality::Medium)
            .set_channel_conversion_allowed(true)
            .set_format_conversion_allowed(true)
            .set_performance_mode(PerformanceMode::LowLatency)
            .set_audio_api(api)
            .set_input_preset(InputPreset::VoiceCommunication)
            .set_callback(Mic {
                feed: MicFeed::new(ENGINE_RATE, out.clone()),
                gone: Arc::clone(gone),
            })
            .open_stream()
            .map_err(|e| format!("open mic: {e:?}"))?;
        mic.start().map_err(|e| format!("start mic: {e:?}"))?;
        log_audio_info(format!(
            "mic up: {}Hz {:?} {:?}",
            mic.get_sample_rate(),
            mic.get_audio_api(),
            mic.get_performance_mode(),
        ));
        Ok(mic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_unity_passthrough() {
        let mut r = LinearResampler::new(48_000, 48_000);
        let input: Vec<f32> = (0..100).map(|i| (i as f32) / 100.0).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        // Unity ratio drops only the first priming sample.
        assert!(out.len() >= input.len() - 2);
    }

    #[test]
    fn resampler_upsample_produces_more() {
        let mut r = LinearResampler::new(24_000, 48_000);
        let input: Vec<f32> = (0..100).map(|i| (i as f32 * 0.01).sin()).collect();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        assert!(out.len() > input.len(), "upsample should grow sample count");
    }

    /// 48 kHz → 44.1 kHz must shorten the buffer by 44100/48000 and keep a
    /// sine's pitch. One output per input plays 600 Hz as ~551 Hz.
    #[test]
    fn resampler_downsample_keeps_pitch() {
        let (in_rate, out_rate) = (48_000u32, 44_100u32);
        let freq = 600.0f64;
        let n = in_rate as usize;
        let input: Vec<f32> = (0..n)
            .map(|i| (2.0 * std::f64::consts::PI * freq * i as f64 / in_rate as f64).sin() as f32)
            .collect();
        let mut r = LinearResampler::new(in_rate, out_rate);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        let expect = (n as f64 * out_rate as f64 / in_rate as f64) as i64;
        let len_err = out.len() as i64 - expect;
        assert!(
            len_err.abs() < 8,
            "len {} expected ~{expect} (err {len_err})",
            out.len()
        );
        let mut zc = 0u32;
        for w in out.windows(2) {
            if w[0] < 0.0 && w[1] >= 0.0 {
                zc += 1;
            }
        }
        let heard = zc as f64 / (out.len() as f64 / out_rate as f64);
        assert!(
            (heard - freq).abs() < 2.0,
            "downsampled {freq} Hz heard as {heard} Hz"
        );
    }

    /// Plays for `ms` milliseconds; every `answer_ms` the session delivers what was asked for.
    /// Returns the sound left waiting and the underruns of the second half.
    fn run_pacer(rate: u32, read: usize, answer_ms: usize, ms: usize) -> (usize, usize) {
        let mut pacer = device_backend::PlayoutPacer::new(rate);
        let frame = rate as usize / 50;
        let (mut queued, mut requested, mut played) = (0usize, 0usize, 0usize);
        let (mut underruns, mut early) = (0, 0);
        for t in 0..ms {
            if t % answer_ms == 0 {
                queued += requested * frame;
                requested = 0;
            }
            while played + read <= t * rate as usize / 1000 {
                played += read;
                underruns += usize::from(queued < read);
                queued = queued.saturating_sub(read);
            }
            while pacer.wants_frame(queued + requested * frame, read, underruns) {
                requested += 1;
            }
            if t == ms / 2 {
                early = underruns;
            }
        }
        (queued, underruns - early)
    }

    #[test]
    fn playout_settles_without_gaps_on_different_devices() {
        for (rate, read) in [(48_000, 96), (48_000, 960), (44_100, 1_024), (16_000, 640)] {
            for answer_ms in [1, 5, 15] {
                let (waiting, gaps) = run_pacer(rate, read, answer_ms, 60_000);
                assert_eq!(gaps, 0, "rate {rate} read {read} answer {answer_ms}");
                let limit = read + rate as usize * 80 / 1000;
                assert!(
                    waiting <= limit,
                    "{waiting} waiting, rate {rate} read {read}"
                );
            }
        }
    }

    #[test]
    fn a_call_starts_without_a_speaker_and_takes_the_one_that_comes() {
        use std::cell::Cell;

        let (stop, gone) = (AtomicBool::new(false), Arc::default());
        let missing = MissingSound::default();
        let (tries, started) = (Cell::new(0), Cell::new(0));
        let open = |_: &Arc<AtomicBool>| {
            tries.set(tries.get() + 1);
            if started.get() == 0 { Err("no device".to_string()) } else { Ok("speaker") }
        };
        let got = device_backend::open_some_speaker(open, &stop, &gone, &missing, || {
            assert!(missing.speaker());
            started.set(started.get() + 1);
        });
        assert_eq!((got, started.get()), (Some("speaker"), 1));
        assert!(tries.get() > 5, "a speaker that comes at once is not waited for: {}", tries.get());

        // A hiccup is nobody's business.
        let missing = MissingSound::default();
        let (tries, late) = (Cell::new(0), Cell::new(false));
        let open = |_: &Arc<AtomicBool>| {
            tries.set(tries.get() + 1);
            if tries.get() < 3 { Err("busy".to_string()) } else { Ok(()) }
        };
        let got =
            device_backend::open_some_speaker(open, &stop, &gone, &missing, || late.set(true));
        assert!(got.is_some() && !missing.speaker() && !late.get());

        // The call ended meanwhile.
        stop.store(true, Ordering::Relaxed);
        let open = |_: &Arc<AtomicBool>| Err::<(), _>("no device".to_string());
        assert!(device_backend::open_some_speaker(open, &stop, &gone, &missing, || ()).is_none());
    }

    /// A sound service that ends takes the device away without an error.
    #[test]
    fn a_speaker_that_stops_asking_is_opened_again() {
        use device_backend::{OpenSpeaker, run_speaker, speaker_queue};

        let (stop, gone) = (AtomicBool::new(false), AtomicBool::new(false));
        let missing = MissingSound::default();
        missing.speaker_failed(true);
        let (_frames, mut playout_rx) = mpsc::channel(4);
        let (want_tx, _wants) = mpsc::channel(4);
        let (queue, mut feed, state) = speaker_queue(ENGINE_RATE);
        let speaker = OpenSpeaker { stream: (), rate: ENGINE_RATE, queue, state };
        // Asks longer than the limit, and then no more.
        let asks = Duration::from_millis(3500);
        let device = std::thread::spawn(move || {
            let until = Instant::now() + asks;
            while Instant::now() < until {
                feed.begin(480);
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let began = Instant::now();
        let mut silent = None;
        assert!(run_speaker(
            &stop,
            &gone,
            (&missing, &mut silent),
            speaker,
            &mut playout_rx,
            &want_tx
        ));
        assert!(began.elapsed() > asks + Duration::from_secs(2), "{:?}", began.elapsed());
        assert!(!missing.speaker());
        device.join().unwrap();
    }

    #[tokio::test]
    async fn silence_backend_emits_frames() {
        let mut b = SilenceAudioBackend::new();
        let mut s = b.start().unwrap();
        let f = tokio::time::timeout(Duration::from_millis(200), s.capture_rx.recv())
            .await
            .expect("capture frame within 200ms")
            .expect("frame present");
        assert_eq!(f.len(), FRAME_SAMPLES);
        b.stop();
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
}
