//! How much sound a desktop sound device holds at a time.
//!
//! cpal's usual 100 ms on Linux is heard as delay: once in the speaker, and again in the voice
//! buffer of the other side, because the microphone delivers in lumps. So a call on Linux asks for
//! [`SMALL_MS`], but only on an ordinary sound card. Bluetooth, network and virtual devices keep
//! the usual size, and so does everything until the app ends once a small one ran dry or failed.
//! Windows and macOS always keep the usual size.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::log_audio_warn;

const SMALL_MS: u32 = 40;
/// The speaker's queue may be found too short this often. The first time it only gets more in hand.
const EMPTY_QUEUES: u32 = 2;
/// So long without a callback is a hole: the buffer and one of its four parts. PipeWire then fills
/// in silence and asks for no more than usual.
const LATE: Duration = Duration::from_millis(SMALL_MS as u64 * 5 / 4);
/// Callbacks at the start whose times don't count, about half a second.
const SETTLING: u32 = 50;
/// How often to look whether the sound moved to another device, which PulseAudio and PipeWire do
/// without telling the stream.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Set for good by the first trouble with a small block.
static USUAL_ONLY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Side {
    Speaker,
    Mic,
}

/// The size chosen for one stream.
#[derive(Clone)]
pub(super) struct Blocks {
    side: Side,
    /// Samples per channel, `None` for the usual size.
    small: Option<u32>,
    /// Lives as long as the stream's callback.
    alive: Arc<()>,
}

impl Blocks {
    /// The size for a stream at `rate` that is about to open on the default device.
    pub(super) fn choose(side: Side, rate: u32) -> Self {
        let small =
            cfg!(target_os = "linux") && !USUAL_ONLY.load(Ordering::Relaxed) && on_card(side);
        Self {
            side,
            small: small.then_some(rate * SMALL_MS / 1000),
            alive: Arc::new(()),
        }
    }

    pub(super) fn apply(&self, config: &cpal::SupportedStreamConfig) -> cpal::StreamConfig {
        let mut config = config.config();
        if let Some(samples) = self.small {
            config.buffer_size = cpal::BufferSize::Fixed(samples);
        }
        config
    }

    /// The stream could not open, or ended with an error.
    pub(super) fn failed(&self) {
        if self.small.is_some() && !USUAL_ONLY.swap(true, Ordering::Relaxed) {
            log_audio_warn(format!(
                "{:?}: trouble with {SMALL_MS} ms blocks, the usual ones from now on",
                self.side
            ));
        }
    }

    /// For the stream's callback.
    pub(super) fn late(&self, gone: &Arc<AtomicBool>) -> Late {
        Late {
            blocks: self.clone(),
            gone: Arc::clone(gone),
            callbacks: 0,
            last: Instant::now(),
            empty_queues: 0,
        }
    }

    /// Open the stream again, with the usual size, when the sound moves to a device that needs it.
    pub(super) fn watch(&self, gone: &Arc<AtomicBool>) {
        if self.small.is_none() {
            return;
        }
        let (side, alive, gone) = (self.side, Arc::downgrade(&self.alive), Arc::clone(gone));
        let spawned = std::thread::Builder::new()
            .name("ghalbol-sound-watch".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(LOOK_EVERY);
                    let moved = !on_card(side);
                    // Looked at last: the flag belongs to the next stream once this one closed.
                    let Some(_open) = alive.upgrade() else { break };
                    if moved {
                        gone.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            });
        if let Err(e) = spawned {
            log_audio_warn(format!("sound watch thread: {e}"));
        }
    }
}

impl fmt::Display for Blocks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.small {
            Some(_) => write!(f, "buffer={SMALL_MS}ms"),
            None => write!(f, "buffer=usual"),
        }
    }
}

/// Notices in the callback that this computer is too slow for a small buffer.
pub(super) struct Late {
    blocks: Blocks,
    gone: Arc<AtomicBool>,
    callbacks: u32,
    last: Instant,
    empty_queues: u32,
}

impl Late {
    /// A callback for `samples` per channel. After the first one, a request for the whole buffer
    /// means that the speaker had nothing left to play, or that the microphone had no room left.
    pub(super) fn callback(&mut self, samples: usize) {
        self.callback_at(samples, Instant::now());
    }

    fn callback_at(&mut self, samples: usize, now: Instant) {
        let Some(small) = self.blocks.small else {
            return;
        };
        let whole = self.callbacks > 0 && samples >= small as usize;
        let late = self.callbacks > SETTLING && now.duration_since(self.last) > LATE;
        if whole || late {
            self.give_up();
        }
        self.callbacks = self.callbacks.saturating_add(1);
        self.last = now;
    }

    /// The call did not deliver sound for the speaker in time.
    pub(super) fn queue_was_short(&mut self) {
        self.empty_queues += 1;
        if self.blocks.small.is_some() && self.empty_queues >= EMPTY_QUEUES {
            self.give_up();
        }
    }

    fn give_up(&self) {
        if !self.gone.swap(true, Ordering::Relaxed) {
            self.blocks.failed();
        }
    }
}

/// Is the default device an ordinary sound card? Also false when nobody can tell.
fn on_card(side: Side) -> bool {
    let (ask, card) = match side {
        Side::Speaker => ("get-default-sink", "alsa_output."),
        Side::Mic => ("get-default-source", "alsa_input."),
    };
    pactl(ask).is_some_and(|name| is_card(&name, card))
}

fn is_card(name: &str, card: &str) -> bool {
    name.trim().starts_with(card) && !name.trim().ends_with(".monitor")
}

/// On a computer without a sound card, PulseAudio and PipeWire swallow the sound themselves, and
/// every stream opens as if there were a device. Look for that until the call ends.
#[cfg(target_os = "linux")]
pub(super) fn watch_for_dummies(stop: &Arc<AtomicBool>, missing: &Arc<super::missing_sound::MissingSound>) {
    let (stop, missing) = (Arc::clone(stop), Arc::clone(missing));
    let spawned = std::thread::Builder::new()
        .name("ghalbol-sound-look".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let dummy = |ask| pactl(ask).is_some_and(|name| is_dummy(&name));
                missing.only_dummies(dummy("get-default-sink"), dummy("get-default-source"));
                let until = Instant::now() + LOOK_EVERY;
                while !stop.load(Ordering::Relaxed) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        });
    if let Err(e) = spawned {
        log_audio_warn(format!("sound look thread: {e}"));
    }
}

#[cfg(any(test, target_os = "linux"))]
fn is_dummy(name: &str) -> bool {
    matches!(name.trim(), "auto_null" | "auto_null.monitor")
}

/// Answer of PulseAudio's `pactl`, which PipeWire answers too. Never waits long.
fn pactl(ask: &str) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    const LIMIT: Duration = Duration::from_millis(300);
    let mut child = Command::new("pactl")
        .arg(ask)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + LIMIT;
    let done = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(3));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let mut name = String::new();
    let read = child.stdout.take()?.read_to_string(&mut name);
    (done && read.is_ok()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ordinary_cards_get_small_blocks() {
        let speaker = |n| is_card(n, "alsa_output.");
        assert!(speaker("alsa_output.pci-0000_00_1f.3.analog-stereo\n"));
        assert!(speaker("alsa_output.usb-Some_Headset-00.analog-stereo"));
        assert!(!speaker("bluez_output.00_11_22_33_44_55.1\n"));
        assert!(!speaker("bluez_sink.00_11_22_33_44_55.a2dp_sink"));
        assert!(!speaker("tunnel.other-computer.local"));
        assert!(!speaker("easyeffects_sink"));
        assert!(!speaker("auto_null"));
        assert!(!speaker(""));
        assert!(!is_card(
            "alsa_output.pci.analog-stereo.monitor",
            "alsa_input."
        ));
        assert!(!is_card("alsa_input.pci.monitor", "alsa_input."));
        assert!(is_card("alsa_input.pci.analog-stereo", "alsa_input."));
    }

    #[test]
    fn a_dummy_is_no_device() {
        assert!(is_dummy("auto_null\n"));
        assert!(is_dummy("auto_null.monitor"));
        assert!(!is_dummy("alsa_output.pci-0000_00_1f.3.analog-stereo"));
        assert!(!is_dummy("easyeffects_sink"));
        assert!(!is_dummy(""));
    }

    #[test]
    fn a_hole_between_callbacks_ends_the_stream() {
        let gone = Arc::new(AtomicBool::new(false));
        let mut late = Blocks {
            side: Side::Mic,
            small: Some(1920),
            alive: Arc::new(()),
        }
        .late(&gone);
        let mut now = Instant::now();
        late.callback_at(480, now);
        // A device may start slowly.
        now += Duration::from_millis(200);
        for _ in 0..=SETTLING {
            late.callback_at(480, now);
            now += Duration::from_millis(10);
        }
        now += Duration::from_millis(30);
        late.callback_at(960, now);
        assert!(!gone.load(Ordering::Relaxed));
        now += Duration::from_millis(60);
        late.callback_at(480, now);
        assert!(gone.load(Ordering::Relaxed));
    }

    #[test]
    fn a_queue_that_stays_too_short_ends_the_stream() {
        let gone = Arc::new(AtomicBool::new(false));
        let mut late = Blocks {
            side: Side::Speaker,
            small: Some(1920),
            alive: Arc::new(()),
        }
        .late(&gone);
        late.queue_was_short();
        assert!(!gone.load(Ordering::Relaxed));
        late.queue_was_short();
        assert!(gone.load(Ordering::Relaxed));
    }

    #[test]
    fn the_first_dry_buffer_ends_small_blocks() {
        let gone = Arc::new(AtomicBool::new(false));
        let small = Blocks {
            side: Side::Speaker,
            small: Some(1920),
            alive: Arc::new(()),
        };
        let mut late = small.late(&gone);
        // The first callback fills the empty buffer.
        late.callback(1920);
        late.callback(960);
        assert!(!gone.load(Ordering::Relaxed));
        late.callback(1920);
        assert!(gone.load(Ordering::Relaxed));
        assert!(USUAL_ONLY.load(Ordering::Relaxed));
        assert_eq!(Blocks::choose(Side::Speaker, 48_000).small, None);

        // The usual size never asks for another stream.
        let gone = Arc::new(AtomicBool::new(false));
        let mut late = Blocks::choose(Side::Speaker, 48_000).late(&gone);
        late.callback(4800);
        late.callback(4800);
        late.queue_was_short();
        late.queue_was_short();
        assert!(!gone.load(Ordering::Relaxed));
    }
}
