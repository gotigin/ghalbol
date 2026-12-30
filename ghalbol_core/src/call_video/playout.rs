//! When to show each frame, so motion stays even although frames arrive unevenly.
//!
//! Every frame carries its capture time. The fastest frames tell how long the path takes at
//! best; a resent packet makes its frame late by a round trip or more. Frames are held back by
//! about as much as most of them are late, so a late one is still in time for its turn.
//! The delay follows the path: close to nothing on a clean link, never more than [`MAX_DELAY_MS`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;
use std::time::Instant;

const MAX_DELAY_MS: i64 = 250;
/// Recent frames that decide the delay.
const WINDOW: usize = 300;
const WINDOW_MS: i64 = 10_000;
/// Share of frames that should be in time.
const IN_TIME_PERCENT: usize = 95;
/// The delay grows by this part of the time that passes: all at once, the picture would stand still
/// for as long.
const GROWS_PERCENT: i64 = 20;
const MAX_PENDING: usize = 256;
/// Half a render tick: show a frame at the nearest tick, not always the one after.
const TICK_TOLERANCE_MS: i64 = 8;

/// One clock for all senders of this app run: when our camera starts again, the peer goes on
/// comparing capture times with those from before.
pub fn app_clock_start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

pub struct Playout {
    epoch: Instant,
    /// Capture times of frames that have arrived and are not shown yet.
    captured: BTreeMap<u32, i64>,
    newest_captured: Option<i64>,
    /// Arrival minus capture time. The clocks differ, so only differences mean anything.
    /// With the arrival time.
    transits: VecDeque<(i64, i64)>,
    /// Transit a frame may take and still be shown on time.
    allowed: i64,
}

impl Playout {
    pub fn new() -> Self {
        Self {
            epoch: app_clock_start(),
            newest_captured: None,
            captured: BTreeMap::new(),
            transits: VecDeque::new(),
            allowed: 0,
        }
    }

    fn ms(&self, now: Instant) -> i64 {
        now.saturating_duration_since(self.epoch).as_millis() as i64
    }

    /// Our own clock, for the frames we send.
    pub fn capture_time(&self, now: Instant) -> u32 {
        self.ms(now) as u32
    }

    pub fn on_frame(&mut self, seq: u32, captured_ms: u32, now: Instant) {
        // The sender's 32 bits start over after 49 days of its app running.
        let captured = self.newest_captured.map_or(i64::from(captured_ms), |newest| {
            newest + i64::from(captured_ms.wrapping_sub(newest as u32) as i32)
        });
        self.newest_captured = Some(captured);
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
        let mut sorted: Vec<i64> = self.transits.iter().map(|(_, transit)| *transit).collect();
        sorted.sort_unstable();
        let most = sorted[(sorted.len() - 1) * IN_TIME_PERCENT / 100];
        let wanted = most.min(sorted[0] + MAX_DELAY_MS);
        let most_now = last.map_or(wanted, |last| {
            // A part of a millisecond counts as a whole one, or the delay would never grow.
            self.allowed + ((arrived - last).max(0) * GROWS_PERCENT + 99) / 100
        });
        self.allowed = wanted.min(most_now);
    }

    /// Frames without a capture time (older versions) are shown as they come.
    pub fn is_due(&self, seq: u32, now: Instant) -> bool {
        self.captured
            .get(&seq)
            .is_none_or(|captured| self.ms(now) + TICK_TOLERANCE_MS >= captured + self.allowed)
    }

    /// How much later than on the best path so far this frame is.
    pub fn lag_ms(&self, seq: u32, now: Instant) -> i64 {
        match (self.captured.get(&seq), self.transits.iter().map(|(_, transit)| transit).min()) {
            (Some(captured), Some(best)) => self.ms(now) - captured - best,
            _ => 0,
        }
    }

    pub fn on_shown(&mut self, seq: u32) {
        self.captured = self.captured.split_off(&seq.saturating_add(1));
    }

    #[cfg(test)]
    fn delay_ms(&self) -> i64 {
        self.allowed - self.transits.iter().map(|(_, transit)| *transit).min().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
        assert_eq!(play(5, 2_000).delay_ms(), MAX_DELAY_MS);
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
    fn frame_waits_for_its_turn() {
        let p = play(5, 90);
        let on_time = p.epoch + Duration::from_millis(5_000 + 33 * 299);
        assert!(!p.is_due(299, on_time));
        assert!(p.is_due(299, on_time + Duration::from_millis(90)));
        assert!(p.is_due(9_999, on_time));
    }
}
