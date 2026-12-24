//! How many pieces may be under way at once.
//!
//! More pieces than the line carries only wait in buffers, and a call on the same line waits behind
//! them. So the number follows the time a piece takes to be confirmed: it grows while that stays
//! close to the best time seen, and shrinks when it does not.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Extra time a piece may take when nothing else needs the line.
const EXTRA: Duration = Duration::from_millis(150);
/// The same during a call.
const EXTRA_IN_CALL: Duration = Duration::from_millis(30);
/// The best time is looked for in the last one to two of these: the line may have changed.
const MEMORY: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Pieces under way at most, whatever the line carries.
    pub(crate) most: usize,
    pub(crate) in_call: bool,
}

pub(crate) struct Pace {
    window: f64,
    /// Until the first sign of a queue the number doubles with every round.
    starting: bool,
    /// Pieces under way: index and when it was sent.
    sent: VecDeque<(u64, Instant)>,
    best: Option<Duration>,
    best_before: Option<Duration>,
    best_since: Option<Instant>,
    /// Pieces sent before this moment say nothing about the number chosen then.
    shrunk_at: Option<Instant>,
}

impl Pace {
    pub(crate) fn new() -> Self {
        Self {
            window: 2.0,
            starting: true,
            sent: VecDeque::new(),
            best: None,
            best_before: None,
            best_since: None,
            shrunk_at: None,
        }
    }

    pub(crate) fn may_send(&self, limits: Limits) -> bool {
        self.sent.len() < (self.window as usize).clamp(1, limits.most.max(1))
    }

    pub(crate) fn sent(&mut self, index: u64, now: Instant) {
        self.sent.push_back((index, now));
    }

    /// The other side starts from another place: what is under way no longer counts.
    pub(crate) fn restart(&mut self) {
        self.sent.clear();
    }

    /// Every piece before `before` has arrived.
    pub(crate) fn got(&mut self, before: u64, now: Instant, limits: Limits) {
        let mut newest = None;
        let mut arrived = 0;
        while let Some((_, at)) = self.sent.front().filter(|(index, _)| *index < before) {
            newest = Some(*at);
            arrived += 1;
            self.sent.pop_front();
        }
        let Some(at) = newest else {
            return;
        };
        let took = now.saturating_duration_since(at);
        if self.best_since.is_none_or(|since| now.saturating_duration_since(since) > MEMORY) {
            self.best_before = self.best.take();
            self.best_since = Some(now);
        }
        self.best = Some(self.best.map_or(took, |best| best.min(took)));
        let best = self.best_before.into_iter().chain(self.best).min().unwrap_or(took);
        let extra = if limits.in_call { EXTRA_IN_CALL } else { EXTRA };
        if took > best + extra {
            // Once per round: the pieces already under way will be as late.
            if self.shrunk_at.is_none_or(|then| at > then) {
                self.window = (self.window * 0.7).max(1.0);
                self.shrunk_at = Some(now);
            }
            self.starting = false;
        } else {
            let step = if self.starting { 1.0 } else { 1.0 / self.window };
            self.window = (self.window + step * f64::from(arrived)).min(limits.most.max(1) as f64);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line that carries one piece every `each` and takes `way` there and back. Returns pieces
    /// carried and the average number under way in the second half.
    fn run(each: Duration, way: Duration, limits: Limits) -> (usize, f64) {
        let start = Instant::now();
        let end = start + Duration::from_secs(60);
        let mut pace = Pace::new();
        let (mut now, mut free_at, mut next) = (start, start, 0u64);
        let mut arrivals: VecDeque<(u64, Instant)> = VecDeque::new();
        let (mut carried, mut sum, mut looks) = (0, 0usize, 0usize);
        while now < end {
            while pace.may_send(limits) {
                free_at = free_at.max(now) + each;
                pace.sent(next, now);
                arrivals.push_back((next, free_at + way));
                next += 1;
            }
            let (index, at) = arrivals.pop_front().unwrap();
            now = at;
            pace.got(index + 1, now, limits);
            carried += 1;
            if now > start + Duration::from_secs(30) {
                sum += arrivals.len() + 1;
                looks += 1;
            }
        }
        (carried, sum as f64 / looks.max(1) as f64)
    }

    #[test]
    fn a_line_is_used_well_without_a_long_queue() {
        // 20 Mbit/s and 100 ms: about 8 pieces fit on the way.
        let (each, way) = (Duration::from_micros(13_100), Duration::from_millis(100));
        let limits = Limits { most: 512, in_call: false };
        let (carried, under_way) = run(each, way, limits);
        assert!(carried > 60_000 / 14 * 8 / 10, "{carried}");
        assert!(under_way < 25.0, "{under_way}");
        let (_, in_call) = run(each, way, Limits { in_call: true, ..limits });
        assert!(in_call < 13.0, "{in_call}");
    }

    #[test]
    fn a_slow_line_gets_one_or_two_pieces_and_a_fast_one_stops_at_the_limit() {
        let limits = Limits { most: 24, in_call: false };
        let (_, slow) = run(Duration::from_millis(520), Duration::from_millis(60), limits);
        assert!(slow < 2.5, "{slow}");
        let (_, fast) = run(Duration::from_micros(300), Duration::from_millis(100), limits);
        assert!((23.0..=24.0).contains(&fast), "{fast}");
    }

    #[test]
    fn a_restart_frees_the_window() {
        let limits = Limits { most: 1, in_call: false };
        let mut pace = Pace::new();
        pace.sent(0, Instant::now());
        assert!(!pace.may_send(limits));
        pace.restart();
        assert!(pace.may_send(limits));
    }
}
