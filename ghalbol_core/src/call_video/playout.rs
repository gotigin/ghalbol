//! When to show each frame, so motion stays even although frames arrive unevenly.
//!
//! Every frame carries its capture time. The fastest frames tell how long the path takes at
//! best; a resent packet makes its frame late by a round trip or more. Frames are held back by
//! about as much as most of them are late, so a late one is still in time for its turn.
//! The delay follows the path: close to nothing on a clean link, never more than [`MAX_DELAY_MS`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const MAX_DELAY_MS: f64 = 250.0;
/// Recent frames that decide the delay.
const WINDOW: usize = 300;
const WINDOW_MS: f64 = 10_000.0;
/// Share of frames that should be in time.
const IN_TIME_PERCENT: usize = 98;
/// The delay grows by this part of the time that passes: all at once, the picture would stand still
/// for as long.
const GROWS: f64 = 0.2;
const MAX_PENDING: usize = 256;
/// Half a render tick: show a frame at the nearest tick, not always the one after.
const TICK_TOLERANCE_MS: f64 = 8.0;
/// A whole render tick: decode a picture before its turn rather than after it. It is shown when its
/// turn has come ([`super::even`]).
const DECODE_EARLY_MS: f64 = 16.0;
/// The most that evened capture times differ from the sender's.
const EVENED_BY_MS: f64 = 15.0;
/// A picture that is this much too late was held back on the way, with others.
const HELD_BACK_MS: f64 = 100.0;
/// Time to decode what came all at once.
const CATCH_UP_MS: f64 = 500.0;
/// Pictures further apart than this have nothing to do with each other.
const PAUSE_MS: f64 = 200.0;

/// Capture times as the camera's steady rhythm has them. Senders without the camera's own clock stamp
/// a picture when they get around to it, and whole milliseconds are not exact either.
#[derive(Default)]
struct Rhythm {
    /// The last time as it came and evened out.
    last: Option<(f64, f64)>,
    /// Time from one picture to the next.
    every: f64,
}

impl Rhythm {
    fn even(&mut self, captured: f64) -> f64 {
        let Some((before, evened)) = self.last else {
            self.last = Some((captured, captured));
            return captured;
        };
        let step = captured - before;
        if step <= 0.0 {
            // An older picture that came late.
            return captured;
        }
        if step > PAUSE_MS || self.every == 0.0 {
            self.every = if step > PAUSE_MS { 0.0 } else { step };
            self.last = Some((captured, captured));
            return captured;
        }
        // The sender may leave pictures out.
        let pictures = (step / self.every).round().max(1.0);
        let every = step / pictures;
        if (every - self.every).abs() < self.every / 3.0 {
            self.every += (every - self.every) * 0.05;
        } else {
            self.every = every;
        }
        let expected = evened + pictures * self.every;
        let evened = (expected + (captured - expected) * 0.1)
            .clamp(captured - EVENED_BY_MS, captured + EVENED_BY_MS);
        self.last = Some((captured, evened));
        evened
    }
}

/// One clock for all senders of this app run: when our camera starts again, the peer goes on
/// comparing capture times with those from before.
pub fn app_clock_start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

pub struct Playout {
    epoch: Instant,
    /// Capture times of frames that have arrived and are not shown yet.
    captured: BTreeMap<u32, f64>,
    rhythm: Rhythm,
    newest_captured: Option<i64>,
    /// Arrival minus capture time. The clocks differ, so only differences mean anything.
    /// With the arrival time.
    transits: VecDeque<(f64, f64)>,
    /// Transit a frame may take and still be shown on time.
    allowed: f64,
    /// When a picture last came that had been held back.
    held_back: Option<f64>,
}

impl Playout {
    pub fn new() -> Self {
        Self {
            epoch: app_clock_start(),
            newest_captured: None,
            captured: BTreeMap::new(),
            rhythm: Rhythm::default(),
            transits: VecDeque::new(),
            allowed: 0.0,
            held_back: None,
        }
    }

    fn ms(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.epoch).as_secs_f64() * 1_000.0
    }

    /// Our own clock, for the frames we send.
    pub fn capture_time(&self, now: Instant) -> u32 {
        // By way of 64 bits: 32 start over after 49 days.
        self.ms(now) as u64 as u32
    }

    pub fn on_frame(&mut self, seq: u32, captured_ms: u32, now: Instant) {
        // The sender's 32 bits start over after 49 days of its app running.
        let captured = self.newest_captured.map_or(i64::from(captured_ms), |newest| {
            newest + i64::from(captured_ms.wrapping_sub(newest as u32) as i32)
        });
        self.newest_captured = Some(captured);
        let captured = self.rhythm.even(captured as f64);
        self.captured.insert(seq, captured);
        while self.captured.len() > MAX_PENDING {
            self.captured.pop_first();
        }
        let arrived = self.ms(now);
        let last = self.transits.back().map(|(at, _)| *at);
        self.transits.push_back((arrived, arrived - captured));
        while self.transits.len() > WINDOW
            || self.transits.front().is_some_and(|(at, _)| arrived - at > WINDOW_MS)
        {
            self.transits.pop_front();
        }
        let mut sorted: Vec<f64> = self.transits.iter().map(|(_, transit)| *transit).collect();
        sorted.sort_unstable_by(f64::total_cmp);
        let most = sorted[(sorted.len() - 1) * IN_TIME_PERCENT / 100];
        let wanted = most.min(sorted[0] + MAX_DELAY_MS);
        let most_now = last.map_or(wanted, |last| {
            self.allowed + (arrived - last).max(0.0) * GROWS
        });
        self.allowed = wanted.min(most_now);
        if arrived - captured > self.allowed + HELD_BACK_MS {
            self.held_back = Some(arrived);
        }
    }

    /// Many pictures have just come at once. That they wait for the decoder does not mean it is slow.
    pub fn catches_up(&self, now: Instant) -> bool {
        self.held_back.is_some_and(|at| self.ms(now) - at < CATCH_UP_MS)
    }

    /// Frames without a capture time (older versions) are shown as they come.
    pub fn is_due(&self, seq: u32, now: Instant) -> bool {
        self.captured
            .get(&seq)
            .is_none_or(|captured| self.ms(now) + TICK_TOLERANCE_MS >= captured + self.allowed)
    }

    /// The picture should go to the decoder now, to be ready for its turn.
    pub fn should_decode(&self, seq: u32, now: Instant) -> bool {
        self.captured
            .get(&seq)
            .is_none_or(|captured| self.ms(now) + DECODE_EARLY_MS >= captured + self.allowed)
    }

    /// When the picture's turn is.
    pub fn turn(&self, seq: u32) -> Option<Instant> {
        let due = self.captured.get(&seq)? + self.allowed;
        Some(self.epoch + Duration::from_secs_f64(due.max(0.0) / 1_000.0))
    }

    /// How much later than on the best path so far this frame is.
    pub fn lag_ms(&self, seq: u32, now: Instant) -> i64 {
        let best = self.transits.iter().map(|(_, transit)| *transit).reduce(f64::min);
        match (self.captured.get(&seq), best) {
            (Some(captured), Some(best)) => (self.ms(now) - captured - best).round() as i64,
            _ => 0,
        }
    }

    pub fn on_shown(&mut self, seq: u32) {
        self.captured = self.captured.split_off(&seq.saturating_add(1));
    }

    #[cfg(test)]
    fn delay_ms(&self) -> i64 {
        let best = self.transits.iter().map(|(_, transit)| *transit).reduce(f64::min);
        (self.allowed - best.unwrap_or_default()).round() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(late_every: u32, late_ms: u64) -> Playout {
        let mut p = Playout::new();
        for i in 0..WINDOW as u32 {
            let late = if late_every > 0 && i % late_every == 0 { late_ms } else { 0 };
            let at = p.epoch + Duration::from_millis(5_000 + 33 * u64::from(i) + late);
            p.on_frame(i, 33 * i, at);
        }
        p
    }

    #[test]
    fn clean_path_adds_no_delay() {
        assert_eq!(play(0, 0).delay_ms(), 0);
    }

    #[test]
    fn resends_are_covered_and_stalls_are_capped() {
        assert_eq!(play(5, 90).delay_ms(), 90);
        assert_eq!(play(5, 2_000).delay_ms(), MAX_DELAY_MS as i64);
    }

    #[test]
    fn the_delay_grows_while_the_picture_moves() {
        let mut p = play(0, 0);
        // After a pause everything comes late at once.
        let mut before = p.delay_ms();
        for i in 300..400u32 {
            p.on_frame(i, 33 * i, p.epoch + Duration::from_millis(5_000 + 33 * u64::from(i) + 200));
            assert!(p.delay_ms() - before <= 8, "{} after {before}", p.delay_ms());
            before = p.delay_ms();
        }
        assert_eq!(before, 200);
    }

    #[test]
    fn capture_time_may_start_over() {
        let mut p = Playout::new();
        for i in 0..20u32 {
            let at = p.epoch + Duration::from_millis(5_000 + 33 * u64::from(i));
            p.on_frame(i, (u32::MAX - 300).wrapping_add(33 * i), at);
            assert_eq!((p.lag_ms(i, at), p.delay_ms()), (0, 0));
        }
    }

    #[test]
    fn uneven_capture_times_are_evened_out() {
        // A camera with 29.97 pictures a second; the sender stamps them up to 9 ms late, leaves every
        // tenth out, and sends whole milliseconds.
        let mut rhythm = Rhythm::default();
        let taken = |i: u32| f64::from(i) * 1_000.0 / 29.97;
        let mut off = Vec::new();
        for i in (0..600).filter(|i| i % 10 != 9) {
            let stamp = (taken(i) + f64::from(i * 7 % 10)).floor();
            let evened = rhythm.even(stamp);
            assert!((evened - stamp).abs() <= EVENED_BY_MS);
            off.push(evened - taken(i));
        }
        let steps = off[200..].windows(2).map(|o| (o[1] - o[0]).abs());
        assert!(steps.fold(0.0, f64::max) < 2.0);
    }

    #[test]
    fn a_new_camera_rhythm_is_followed() {
        let mut rhythm = Rhythm::default();
        let mut at = 0.0;
        for every in [33.0, 66.0, 100.0, 40.0, 33.0] {
            for _ in 0..100 {
                at += every;
                assert!((rhythm.even(at) - at).abs() <= EVENED_BY_MS);
            }
            assert!((rhythm.even(at + every) - at - every).abs() < 1.0);
            at += every;
        }
    }

    #[test]
    fn pictures_after_a_pause_need_time_to_be_decoded() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut p = Playout::new();
        for i in 0..60u64 {
            p.on_frame(i as u32, (i * 33) as u32, at(i * 33 + 50));
            assert!(!p.catches_up(at(i * 33 + 50)));
        }
        // Nothing for a second, then all of it.
        for i in 60..90u64 {
            p.on_frame(i as u32, (i * 33) as u32, at(90 * 33 + 50));
        }
        assert!(p.catches_up(at(90 * 33 + 400)));
        assert!(!p.catches_up(at(90 * 33 + 600)));
    }

    #[test]
    fn frame_waits_for_its_turn() {
        let p = play(5, 90);
        let on_time = p.epoch + Duration::from_millis(5_000 + 33 * 299);
        assert!(!p.is_due(299, on_time));
        assert!(p.is_due(299, on_time + Duration::from_millis(90)));
        assert!(p.is_due(9_999, on_time));
    }
}
