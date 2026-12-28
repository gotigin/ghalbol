//! What the caller hears and reads between the tap on Call and the answer.
//!
//! One dial at a time: how far it has come, and how it ended when nobody answered. The tones are
//! our own, made here sample by sample. The call's sound session mixes them into what it plays,
//! so they come out where the call will, the echo canceller knows them, and they end with the
//! very frame in which the other side is heard.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::call_media::SAMPLE_RATE_HZ;

/// How far an unanswered dial has come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum DialStage {
    /// The invitation has not gone out: there is no way to the other device yet.
    #[default]
    Connecting,
    /// The invitation went out. A version up to 1.1.1 never says that it rings.
    Sent,
    /// The other device says that it rings.
    Ringing,
    /// The same, during another call of theirs.
    InOtherCall,
}

/// Why nobody answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialEnd {
    Declined,
    NoAnswer,
    /// The invitation never went out, or its connection was lost before anything came back.
    Unreachable,
}

struct Dial {
    call_id: String,
    stage: DialStage,
    end: Option<(DialEnd, Instant)>,
}

static DIAL: Mutex<Option<Dial>> = Mutex::new(None);

fn with_dial<T>(call_id: &str, f: impl FnOnce(&mut Dial) -> T) -> Option<T> {
    let mut dial = DIAL.lock().unwrap_or_else(|e| e.into_inner());
    dial.as_mut().filter(|d| d.call_id == call_id).map(f)
}

/// We call. Asking again for the same call changes nothing.
pub(crate) fn begin(call_id: &str) {
    let mut dial = DIAL.lock().unwrap_or_else(|e| e.into_inner());
    if dial.as_ref().is_none_or(|d| d.call_id != call_id) {
        crate::call_voice::begin();
        *dial = Some(Dial { call_id: call_id.to_string(), stage: DialStage::Connecting, end: None });
    }
}

/// An invitation that is sent again does not stop the ringing.
pub(crate) fn reached(call_id: &str, stage: DialStage) {
    with_dial(call_id, |d| d.stage = d.stage.max(stage));
}

/// The connection on which the invitation went out is gone, and nothing says that it arrived.
pub(crate) fn lost(call_id: &str) {
    with_dial(call_id, |d| {
        if d.stage == DialStage::Sent {
            d.stage = DialStage::Connecting;
        }
    });
}

pub fn stage(call_id: &str) -> DialStage {
    with_dial(call_id, |d| d.stage).unwrap_or_default()
}

/// Nobody answered. The first reason stays.
pub(crate) fn ended(call_id: &str, declined: bool) {
    with_dial(call_id, |d| {
        let end = match (declined, d.stage) {
            (true, _) => DialEnd::Declined,
            (false, DialStage::Connecting) => DialEnd::Unreachable,
            (false, _) => DialEnd::NoAnswer,
        };
        d.end.get_or_insert((end, Instant::now()));
    });
}

/// How this dial ended, for as long as `within` after it.
pub fn end_of(call_id: &str, within: Duration) -> Option<DialEnd> {
    with_dial(call_id, |d| d.end.filter(|(_, at)| at.elapsed() < within).map(|(end, _)| end)).flatten()
}

/// Whether another dial has begun since.
pub(crate) fn replaced(call_id: &str) -> bool {
    with_dial(call_id, |_| ()).is_none()
}

/// A sound of one or two notes at a time: (start ms, length ms, Hz, Hz).
#[derive(Clone, Copy)]
struct Melody {
    notes: &'static [(u32, u32, f32, f32)],
    /// Starts again after this long. 0: once.
    every_ms: u32,
    loud: f32,
}

/// Two soft, short notes: something is being done.
const CONNECTING: Melody =
    Melody { notes: &[(0, 90, 440.0, 440.0), (180, 90, 440.0, 440.0)], every_ms: 1500, loud: 0.07 };
/// The double ring that a caller hears in India, Britain and many other countries.
const RINGING: Melody =
    Melody { notes: &[(0, 400, 400.0, 450.0), (600, 400, 400.0, 450.0)], every_ms: 3000, loud: 0.16 };
/// One long and one short note: it rings, but they are talking to somebody else.
const IN_OTHER_CALL: Melody =
    Melody { notes: &[(0, 700, 400.0, 450.0), (850, 150, 480.0, 480.0)], every_ms: 3500, loud: 0.16 };
/// The usual three beeps of a call that will not be.
const DECLINED: Melody = Melody {
    notes: &[(0, 220, 425.0, 425.0), (400, 220, 425.0, 425.0), (800, 220, 425.0, 425.0)],
    every_ms: 0,
    loud: 0.16,
};
const NO_ANSWER: Melody =
    Melody { notes: &[(0, 260, 480.0, 480.0), (320, 450, 380.0, 380.0)], every_ms: 0, loud: 0.16 };
const UNREACHABLE: Melody = Melody {
    notes: &[(0, 200, 620.0, 620.0), (240, 200, 500.0, 500.0), (480, 420, 380.0, 380.0)],
    every_ms: 0,
    loud: 0.16,
};

/// A note swells and fades this long, so that it does not click.
const FADE_MS: f32 = 12.0;

impl Melody {
    fn of_stage(stage: DialStage) -> Self {
        match stage {
            DialStage::Connecting | DialStage::Sent => CONNECTING,
            DialStage::Ringing => RINGING,
            DialStage::InOtherCall => IN_OTHER_CALL,
        }
    }

    fn of_end(end: DialEnd) -> Self {
        match end {
            DialEnd::Declined => DECLINED,
            DialEnd::NoAnswer => NO_ANSWER,
            DialEnd::Unreachable => UNREACHABLE,
        }
    }

    fn length_ms(&self) -> u32 {
        self.notes.iter().map(|(at, len, ..)| at + len).max().unwrap_or(0)
    }

    fn sample(&self, n: u64) -> f32 {
        let ms = n as f64 * 1000.0 / f64::from(SAMPLE_RATE_HZ);
        let ms = if self.every_ms > 0 { ms % f64::from(self.every_ms) } else { ms } as f32;
        let Some((at, len, low, high)) = self
            .notes
            .iter()
            .find(|(at, len, ..)| (*at as f32..(at + len) as f32).contains(&ms))
        else {
            return 0.0;
        };
        let into = ms - *at as f32;
        let fade = (into.min(*len as f32 - into) / FADE_MS).clamp(0.0, 1.0);
        let wave = |hz: f32| (into / 1000.0 * hz * std::f32::consts::TAU).sin();
        (wave(*low) + wave(*high)) * 0.5 * fade * self.loud
    }
}

/// Plays the tones of one dial, frame by frame.
#[derive(Default)]
pub(crate) struct DialTone {
    stage: Option<DialStage>,
    ending: Option<DialEnd>,
    at: u64,
}

impl DialTone {
    fn fill(&mut self, melody: Melody, out: &mut Vec<i16>, samples: usize) {
        out.clear();
        out.extend((0..samples as u64).map(|i| (melody.sample(self.at + i) * f32::from(i16::MAX)) as i16));
        self.at += samples as u64;
    }

    /// The next frame while nobody has answered.
    pub(crate) fn waiting(&mut self, stage: DialStage, out: &mut Vec<i16>, samples: usize) {
        let new = Melody::of_stage(stage);
        let changed = self.stage.is_none_or(|old| !std::ptr::eq(Melody::of_stage(old).notes, new.notes));
        self.stage = Some(stage);
        if changed {
            self.at = 0;
        }
        self.fill(new, out, samples);
    }

    /// The next frame after the end. False when all of it has been played.
    pub(crate) fn ending(&mut self, end: DialEnd, out: &mut Vec<i16>, samples: usize) -> bool {
        if self.ending.replace(end).is_none() {
            self.at = 0;
        }
        let melody = Melody::of_end(end);
        let more = self.at * 1000 < u64::from(melody.length_ms()) * u64::from(SAMPLE_RATE_HZ);
        self.fill(melody, out, samples);
        more
    }
}

/// The longest end tone, and a little for the speaker to play it out.
pub(crate) const END_TONE_LIMIT: Duration = Duration::from_millis(1400);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_media::FRAME_SAMPLES;

    fn loudest(frame: &[i16]) -> i16 {
        frame.iter().map(|s| s.saturating_abs()).max().unwrap_or(0)
    }

    /// Per 20 ms frame: is there sound?
    fn heard(tone: &mut DialTone, stage: DialStage, frames: usize) -> Vec<bool> {
        let mut out = Vec::new();
        (0..frames)
            .map(|_| {
                tone.waiting(stage, &mut out, FRAME_SAMPLES);
                assert_eq!(out.len(), FRAME_SAMPLES);
                loudest(&out) > 200
            })
            .collect()
    }

    #[test]
    fn a_dial_keeps_the_ringing_and_its_first_end() {
        let _lock = crate::call_state::lock_call_state_tests();
        begin("dial-a");
        assert_eq!(stage("dial-a"), DialStage::Connecting);
        reached("dial-a", DialStage::Ringing);
        reached("dial-a", DialStage::Sent);
        begin("dial-a");
        assert_eq!(stage("dial-a"), DialStage::Ringing);
        reached("another", DialStage::InOtherCall);
        assert_eq!(stage("dial-a"), DialStage::Ringing);
        let long = Duration::from_secs(60);
        assert_eq!(end_of("dial-a", long), None);
        ended("dial-a", true);
        ended("dial-a", false);
        assert_eq!(end_of("dial-a", long), Some(DialEnd::Declined));
        assert_eq!(end_of("dial-a", Duration::ZERO), None);
        assert!(!replaced("dial-a"));
        begin("dial-b");
        assert!(replaced("dial-a"));
        assert_eq!(end_of("dial-a", long), None);
        ended("dial-b", false);
        assert_eq!(end_of("dial-b", long), Some(DialEnd::Unreachable));
        begin("dial-c");
        reached("dial-c", DialStage::Sent);
        ended("dial-c", false);
        assert_eq!(end_of("dial-c", long), Some(DialEnd::NoAnswer));
        begin("dial-d");
        reached("dial-d", DialStage::Sent);
        lost("dial-d");
        ended("dial-d", false);
        assert_eq!(end_of("dial-d", long), Some(DialEnd::Unreachable));
        begin("dial-e");
        reached("dial-e", DialStage::Ringing);
        lost("dial-e");
        assert_eq!(stage("dial-e"), DialStage::Ringing, "it did ring there");
    }

    #[test]
    fn ringing_starts_at_once_and_repeats() {
        let mut tone = DialTone::default();
        // In the pause of the connecting tone, not after it.
        let quiet = heard(&mut tone, DialStage::Connecting, 40);
        assert!(quiet[0] && !quiet[39]);
        // Sent sounds the same, and does not start the tone anew.
        assert!(heard(&mut tone, DialStage::Sent, 30).iter().all(|on| !on));
        let ring = heard(&mut tone, DialStage::Ringing, 300);
        assert!(ring[..19].iter().all(|on| *on));
        assert!(!ring[25] && ring[35] && !ring[60]);
        assert_eq!(ring[..150], ring[150..]);
    }

    #[test]
    fn an_end_tone_ends_and_nothing_is_too_loud_or_clicks() {
        for end in [DialEnd::Declined, DialEnd::NoAnswer, DialEnd::Unreachable] {
            let mut tone = DialTone::default();
            let (mut out, mut all) = (Vec::new(), Vec::new());
            while tone.ending(end, &mut out, FRAME_SAMPLES) {
                all.extend_from_slice(&out);
            }
            let length = Duration::from_millis(all.len() as u64 * 1000 / u64::from(SAMPLE_RATE_HZ));
            assert!(length < END_TONE_LIMIT, "{end:?}: {length:?}");
            assert!((1000..8000).contains(&loudest(&all)));
            let step = all.windows(2).map(|w| (i32::from(w[1]) - i32::from(w[0])).abs()).max();
            assert!(step.unwrap() < 700, "{end:?}: {step:?}");
        }
    }
}
