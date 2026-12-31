//! End-to-end flow control for call video.
//!
//! The receiver acknowledges the newest complete frame about ten times a second. The sender
//! compares how long frames now take with the best time the path has shown: the difference is
//! the queue that has built up anywhere on the way (our socket, the bridge, the last hop).
//! Frames are skipped **before** encoding while that queue is deep, so the picture stays
//! decodable and recent instead of piling up behind a slow link.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How often a receiver acknowledges.
pub const ACK_INTERVAL: Duration = Duration::from_millis(100);
/// Queue at which new frames wait: more than this is visible lag.
const MAX_QUEUE: Duration = Duration::from_millis(400);
/// The same where the voice waits in the same queue.
const MAX_QUEUE_WITH_VOICE: Duration = Duration::from_millis(150);
/// Silence after which frames on the way count as lost (a reconnect drops them): send again
/// instead of waiting for an acknowledgement that will never come.
const LOST_AFTER: Duration = Duration::from_secs(3);
/// Unacknowledged frames remembered for a peer that never acknowledges.
const MAX_TRACKED: usize = 600;
/// The path's rate is the best second of the last few: a short stall says nothing about it.
const RATE_OVER: Duration = Duration::from_secs(1);
/// Time over which the rate right now is measured.
const RATE_NOW: Duration = Duration::from_millis(500);
const RATE_WINDOW: Duration = Duration::from_secs(3);
/// Frames that take longer than the best time by this much may have a longer way now.
const LONGER_BY: Duration = Duration::from_millis(100);
/// A queue gets shorter within this time when less is sent.
const DRAINS_WITHIN: Duration = Duration::from_millis(1_000);
/// Times of a way without a queue differ by less than this.
const EVEN: Duration = Duration::from_millis(50);

/// How often a frame goes out although others take long, as long as they do not take longer and
/// longer. It shows whether that is a queue, and the picture still moves.
const TRY_EVERY: Duration = Duration::from_millis(100);

/// Frames have been taking longer for a while.
struct Longer {
    /// When each was acknowledged, its time, and its bytes.
    acks: VecDeque<(Instant, Duration, usize)>,
    /// The most bytes that arrived within [`DRAINS_WITHIN`] since then.
    most: usize,
}

struct Sent {
    seq: u32,
    at: Instant,
    bytes: usize,
    /// Nothing else was on the way: this frame measures the path itself, not a queue.
    alone: bool,
}

#[derive(Default)]
pub struct SendFlow {
    /// Frames on the way, oldest first.
    in_flight: VecDeque<Sent>,
    /// The path's time without a queue. It never creeps up while frames keep queueing; a longer
    /// route is learned from a frame that travelled alone.
    best_rtt: Option<Duration>,
    last_rtt: Duration,
    /// A frame other than the first has shown how long the path takes.
    measured: bool,
    /// The connect session's own measure of both, while it carries the frames.
    path: Option<(Duration, Duration)>,
    last_ack: Option<Instant>,
    /// Bytes that arrived, by when that was acknowledged.
    delivered: VecDeque<(Instant, usize)>,
    /// Older versions do not acknowledge: they get no throttling.
    peer_acks: bool,
    newest_arrived: Option<u32>,
    /// Frames were given up, but what the network holds of them is still ahead of the next one.
    draining: bool,
    longer: Option<Longer>,
    /// The way has turned out to be longer: what looked like a queue was none.
    was_longer: bool,
    voice_first: bool,
    /// Nothing at all gets through at the moment, or did not until now.
    paused: bool,
    /// A picture may come with a later copy: that is no queue.
    spread: Duration,
}

impl SendFlow {
    pub fn on_sent(&mut self, seq: u32, bytes: usize, now: Instant) {
        if self.in_flight.len() >= MAX_TRACKED {
            self.in_flight.pop_front();
        }
        let alone = self.in_flight.is_empty() && !self.draining;
        self.in_flight.push_back(Sent { seq, at: now, bytes, alone });
    }

    /// The peer has every frame it can use up to `seq`.
    pub fn on_ack(&mut self, seq: u32, now: Instant) {
        self.peer_acks = true;
        self.newest_arrived = self.newest_arrived.max(Some(seq));
        let is_first = self.best_rtt.is_none();
        let mut newest = None;
        let mut bytes = 0;
        while self.in_flight.front().is_some_and(|f| f.seq <= seq) {
            newest = self.in_flight.pop_front();
            bytes += newest.as_ref().map_or(0, |f| f.bytes);
        }
        let Some(frame) = newest else {
            return;
        };
        self.last_ack = Some(now);
        self.draining = false;
        self.last_rtt = now.saturating_duration_since(frame.at);
        if frame.alone || self.best_rtt.is_none_or(|best| self.last_rtt < best) {
            self.best_rtt = Some(self.last_rtt);
            self.measured |= !is_first;
        }
        self.look_for_longer_way(bytes, now);
        self.delivered.push_back((now, bytes));
        while self
            .delivered
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > RATE_WINDOW)
        {
            self.delivered.pop_front();
        }
    }

    /// The way itself may have become longer. A queue drains when less is sent: when the frames take
    /// just as long after that, it is none.
    fn look_for_longer_way(&mut self, bytes: usize, now: Instant) {
        let best = self.best_rtt.unwrap_or_default();
        if self.last_rtt < best + LONGER_BY + self.spread {
            self.longer = None;
            return;
        }
        let longer = self.longer.get_or_insert_with(|| Longer { acks: VecDeque::new(), most: 0 });
        longer.acks.push_back((now, self.last_rtt, bytes));
        let since = longer.acks[0].0;
        while longer.acks.front().is_some_and(|(at, ..)| now.duration_since(*at) > DRAINS_WITHIN) {
            longer.acks.pop_front();
        }
        let arrived: usize = longer.acks.iter().map(|(.., bytes)| bytes).sum();
        longer.most = longer.most.max(arrived);
        let shortest = |late: bool| {
            let half = |at: &Instant| (now.duration_since(*at) < DRAINS_WITHIN / 2) == late;
            longer.acks.iter().filter(|(at, ..)| half(at)).map(|(_, took, _)| *took).min()
        };
        if let (Some(early), Some(late)) = (shortest(false), shortest(true)) {
            let is_even = early.abs_diff(late) < EVEN;
            if is_even && now.duration_since(since) > DRAINS_WITHIN && arrived * 4 <= longer.most * 3 {
                self.best_rtt = Some(early.min(late));
                self.measured = true;
                self.longer = None;
                self.was_longer = true;
            }
        }
    }

    /// The frames take long, but no longer than a moment ago.
    fn is_even(&self, now: Instant) -> bool {
        let Some(longer) = &self.longer else {
            return false;
        };
        let since = |at: &Instant| now.saturating_duration_since(*at);
        let before = longer.acks.iter().filter(|(at, ..)| since(at) >= DRAINS_WITHIN / 4);
        let earlier = before.map(|(_, took, _)| *took).min();
        let fresh = longer.acks.back().is_some_and(|(at, ..)| since(at) < self.last_rtt + ACK_INTERVAL);
        fresh && earlier.is_some_and(|earlier| self.last_rtt < earlier + EVEN)
    }

    /// True once after the way has turned out to be longer.
    pub fn take_longer_way(&mut self) -> bool {
        std::mem::take(&mut self.was_longer)
    }

    /// What was on the way is lost, and the next frames take another path.
    pub fn restart(&mut self) {
        self.in_flight.clear();
        self.last_rtt = Duration::ZERO;
        self.longer = None;
        self.draining = false;
    }

    /// What was on the way is given up, on the same path.
    pub fn abandon(&mut self) {
        self.restart();
        self.draining = true;
    }

    pub fn set_voice_first(&mut self, yes: bool) {
        self.voice_first = yes;
    }

    /// The network is away for a moment. A few pictures still go out: when it is back, they are there
    /// at once, and nobody has to wait for the first acknowledgement.
    pub fn set_paused(&mut self, yes: bool) {
        self.paused = yes;
    }

    pub fn set_spread(&mut self, spread: Duration) {
        self.spread = spread;
    }

    pub fn set_path(&mut self, path: Option<(Duration, Duration)>) {
        self.path = path;
    }

    /// Bits per second that arrived in the best second lately. This is what the path can carry
    /// only while there is a queue; otherwise it is just what was sent.
    pub fn delivered_bps(&self, now: Instant) -> Option<u32> {
        let recent = |at: &Instant| now.saturating_duration_since(*at) <= RATE_WINDOW;
        let mut best = 0;
        for (i, (end, _)) in self.delivered.iter().enumerate().filter(|(_, (at, _))| recent(at)) {
            let second: usize = self.delivered.range(..=i)
                .filter(|(at, _)| end.saturating_duration_since(*at) < RATE_OVER)
                .map(|(_, bytes)| bytes)
                .sum();
            best = best.max(second);
        }
        (best > 0).then(|| u32::try_from(best * 8).unwrap_or(u32::MAX))
    }

    /// What arrives right now: when a path gets slower, a longer time would still hold its better days.
    pub fn present_bps(&self, now: Instant) -> u32 {
        let bytes: usize = self
            .delivered
            .iter()
            .filter(|(at, _)| now.saturating_duration_since(*at) < RATE_NOW)
            .map(|(_, bytes)| bytes)
            .sum();
        u32::try_from(bytes as u128 * 8_000 / RATE_NOW.as_millis()).unwrap_or(u32::MAX)
    }

    /// The path's time without a queue, as far as known.
    pub fn best_rtt(&self) -> Duration {
        self.best_rtt.unwrap_or_default()
    }

    pub fn has_arrived(&self, seq: u32) -> bool {
        self.newest_arrived.is_some_and(|newest| newest >= seq)
    }

    /// Time frames currently spend queued on the way to the peer.
    pub fn queue_delay(&self, now: Instant) -> Duration {
        if !self.peer_acks {
            return self.path.map_or(Duration::ZERO, |(_, queue)| queue);
        }
        // With nothing on the way the queue has drained, whatever the last frame took.
        let Some(oldest) = self.in_flight.front() else {
            return Duration::ZERO;
        };
        // The first frame is large and may itself have filled the path. After that the frames know
        // better: the best time the session ever saw may be far below what its way takes now.
        let session = self.path.map(|(best, _)| best).filter(|_| !self.measured);
        let best = [self.best_rtt, session].into_iter().flatten().min();
        let current = now.saturating_duration_since(oldest.at).max(self.last_rtt);
        current.saturating_sub(best.unwrap_or_default() + ACK_INTERVAL + self.spread)
    }

    pub fn can_send(&mut self, now: Instant) -> bool {
        let quiet = |since: Instant| now.saturating_duration_since(since) > LOST_AFTER;
        if self.in_flight.back().is_some_and(|f| quiet(f.at)) && self.last_ack.is_none_or(quiet) {
            self.in_flight.clear();
        }
        // On an uneven way the session's times look like a queue for ever. Only a frame can tell.
        if !self.peer_acks && self.in_flight.is_empty() {
            return true;
        }
        if self.voice_first {
            return self.queue_delay(now) < MAX_QUEUE_WITH_VOICE;
        }
        let is_due = |last: &Sent| now.saturating_duration_since(last.at) >= TRY_EVERY;
        self.queue_delay(now) < MAX_QUEUE || (self.in_flight.back().is_none_or(is_due) && (self.paused || self.is_even(now)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn peer_without_acks_is_never_throttled() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        for i in 0..1_000 {
            f.on_sent(i, 1_000, t);
        }
        assert_eq!(f.in_flight.len(), MAX_TRACKED);
        assert!(f.can_send(t + ms(2_000)));
        assert!(f.can_send(t + ms(10_000)));
    }

    #[test]
    fn pictures_leave_the_queue_to_the_voice() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.on_sent(0, 1_000, t);
        f.on_ack(0, t + ms(100));
        f.on_sent(1, 1_000, t + ms(100));
        // 200 ms more than the path takes.
        let now = t + ms(400) + ACK_INTERVAL;
        assert!(f.can_send(now));
        f.set_voice_first(true);
        assert!(!f.can_send(now));
    }

    #[test]
    fn a_few_pictures_go_out_during_a_pause() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.on_sent(0, 1_000, t);
        f.on_ack(0, t + ms(50));
        f.on_sent(1, 1_000, t + ms(50));
        assert!(!f.can_send(t + ms(800)));
        f.set_paused(true);
        assert!(f.can_send(t + ms(800)));
        f.on_sent(2, 1_000, t + ms(800));
        assert!(!f.can_send(t + ms(833)));
        assert!(f.can_send(t + ms(900)));
        f.set_paused(false);
        assert!(!f.can_send(t + ms(1_000)));
    }

    #[test]
    fn steady_long_path_is_not_a_queue() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        for i in 0..100u32 {
            let sent = t + ms(33 * u64::from(i));
            f.on_sent(i, 1_000, sent);
            if i >= 18 {
                // 600 ms path: frame i-18 is acknowledged as frame i leaves.
                f.on_ack(i - 18, sent);
                assert!(f.can_send(sent));
                assert_eq!(f.queue_delay(sent), Duration::ZERO);
            }
        }
    }

    #[test]
    fn lost_frames_do_not_stop_the_picture_for_good() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.on_sent(0, 1_000, t);
        f.on_ack(0, t + ms(300));
        f.on_sent(1, 1_000, t + ms(300));
        assert!(!f.can_send(t + ms(2_000)));
        assert!(f.can_send(t + ms(3_400)));
    }

    #[test]
    fn a_new_session_does_not_wait_for_what_the_old_one_lost() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.on_sent(0, 1_000, t);
        f.on_ack(0, t + ms(300));
        f.on_sent(1, 1_000, t + ms(300));
        assert!(!f.can_send(t + ms(2_000)));
        f.restart();
        assert!(f.can_send(t + ms(2_000)));
        f.on_sent(2, 1_000, t + ms(2_000));
        assert!(f.can_send(t + ms(2_300)));
    }

    #[test]
    fn a_full_path_is_not_taken_for_a_longer_one_after_frames_are_given_up() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.on_sent(0, 1_000, t);
        f.on_ack(0, t + ms(100));
        f.on_sent(1, 60_000, t + ms(100));
        f.abandon();
        assert!(f.can_send(t + ms(1_500)));
        // Behind what the network still holds of the frame before.
        f.on_sent(2, 1_000, t + ms(1_500));
        f.on_ack(2, t + ms(3_000));
        assert_eq!(f.best_rtt(), ms(100));
        assert!(f.has_arrived(2) && !f.has_arrived(3));
    }

    #[test]
    fn stalled_path_pauses_then_resumes() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.on_sent(0, 1_000, t);
        f.on_ack(0, t + ms(300));
        for i in 1..10 {
            f.on_sent(i, 1_000, t + ms(300));
        }
        assert!(f.can_send(t + ms(700)));
        assert!(!f.can_send(t + ms(1_200)));
        f.on_ack(9, t + ms(1_300));
        assert!(f.can_send(t + ms(1_300)));
    }

    /// A path with 300 ms that carries 10 frames of 5000 bytes a second, given 11 a second.
    #[test]
    fn a_lasting_queue_is_never_taken_for_the_path() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        let mut arrives = VecDeque::new();
        let (mut free, mut seq, mut held) = (0u64, 0u32, 0);
        for now in (0..120_000u64).step_by(10) {
            while arrives.front().is_some_and(|(at, _)| *at <= now) {
                f.on_ack(arrives.pop_front().unwrap().1, t + ms(now));
            }
            if now % 90 == 0 {
                if f.can_send(t + ms(now)) {
                    f.on_sent(seq, 5_000, t + ms(now));
                    free = free.max(now) + 100;
                    arrives.push_back((free + 300, seq));
                    seq += 1;
                } else {
                    held += 1;
                }
            }
            assert!(free.saturating_sub(now) < 700, "queue of {} ms", free - now);
        }
        assert!(held > 0);
        let bps = f.delivered_bps(t + ms(120_000)).unwrap();
        assert!((350_000..=450_000).contains(&bps), "{bps}");
    }

    #[test]
    fn a_first_frame_that_fills_the_path_is_seen() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.set_path(Some((ms(250), ms(0))));
        f.on_sent(0, 60_000, t);
        f.on_sent(1, 5_000, t + ms(33));
        f.on_ack(0, t + ms(1_250));
        assert_eq!(f.queue_delay(t + ms(1_250)), ms(1_250 - 33 - 250 - 100).max(ms(900)));
        assert!(!f.can_send(t + ms(1_250)));
    }

    #[test]
    fn a_longer_route_is_learned() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        let mut arrives = VecDeque::new();
        let (mut seq, mut late) = (0u32, 0);
        for now in (0..20_000u64).step_by(10) {
            while arrives.front().is_some_and(|(at, _)| *at <= now) {
                f.on_ack(arrives.pop_front().unwrap().1, t + ms(now));
            }
            let path = if now < 5_000 { 40 } else { 700 };
            if now % 50 == 0 && f.can_send(t + ms(now)) {
                f.on_sent(seq, 1_000, t + ms(now));
                arrives.push_back((now + path, seq));
                seq += 1;
                late += u32::from(now > 8_000);
            }
        }
        assert!(late > 200, "only {late} of 240 frames");
    }

    #[test]
    fn a_longer_way_is_learned_when_less_brings_no_change() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        let mut arrives = VecDeque::new();
        let mut seq = 0u32;
        let mut learned = None;
        for now in (0..20_000u64).step_by(10) {
            while arrives.front().is_some_and(|(at, _)| *at <= now) {
                f.on_ack(arrives.pop_front().unwrap().1, t + ms(now));
            }
            if f.take_longer_way() {
                learned.get_or_insert(now);
            }
            // Too little to stop the pictures, and half as much from 7 s on.
            let path = if now < 5_000 { 300 } else { 500 };
            if now % 30 == 0 && f.can_send(t + ms(now)) {
                f.on_sent(seq, if now < 7_000 { 5_000 } else { 2_500 }, t + ms(now));
                arrives.push_back((now + path, seq));
                seq += 1;
            }
        }
        assert!(learned.is_some_and(|at| (7_000..10_000).contains(&at)), "{learned:?}");
        assert_eq!(f.best_rtt(), ms(500));
    }

    #[test]
    fn later_copies_are_no_queue() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.on_sent(0, 1_000, t);
        f.on_ack(0, t + ms(300));
        f.on_sent(1, 1_000, t + ms(300));
        let now = t + ms(300 + 300 + 100 + 140);
        assert_eq!(f.queue_delay(now), ms(140));
        f.set_spread(ms(140));
        assert_eq!(f.queue_delay(now), Duration::ZERO);
    }

    /// A way like Tor's: 690 ms at best, up to 600 ms more, changing slowly, in order, and it carries
    /// `bytes_per_ms`. Pictures leave at most 10 times a second, of 1,500 bytes, the first one of 9,000.
    /// Pictures sent within a minute, when the first was sent, and the longest queue they made.
    fn on_an_uneven_way(bytes_per_ms: u64) -> (u32, u64, u64) {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.set_voice_first(true);
        let mut arrives = VecDeque::new();
        let (mut free, mut seq, mut last, mut first, mut longest) = (0u64, 0u32, 0u64, None, 0);
        let more = |now: u64| {
            let wave = |period: u64| (now % period).abs_diff(period / 2) * 2 * 300 / period;
            wave(2_300) + wave(7_100)
        };
        for now in (0..60_000u64).step_by(10) {
            while arrives.front().is_some_and(|(at, _)| *at <= now) {
                f.on_ack(arrives.pop_front().unwrap().1, t + ms(now));
            }
            f.set_path(Some((ms(690), ms(more(now).max(160)))));
            if now % 100 == 0 && f.can_send(t + ms(now)) {
                let bytes = if seq == 0 { 9_000 } else { 1_500 };
                f.on_sent(seq, bytes, t + ms(now));
                first.get_or_insert(now);
                free = free.max(now) + bytes as u64 / bytes_per_ms;
                longest = longest.max(free - now);
                last = last.max(free + 690 + more(now));
                arrives.push_back((last.next_multiple_of(100), seq));
                seq += 1;
            }
        }
        (seq, first.unwrap_or(u64::MAX), longest)
    }

    #[test]
    fn an_uneven_way_is_not_a_queue() {
        for (bytes_per_ms, most_ms) in [(100, 100), (18, 600)] {
            let (pictures, first, longest) = on_an_uneven_way(bytes_per_ms);
            assert_eq!(first, 0);
            assert!(pictures > 350, "only {pictures} of 600");
            assert!(longest < most_ms, "queue of {longest} ms");
        }
    }
}
