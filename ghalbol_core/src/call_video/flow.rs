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
/// The best path time is re-learned over this long, so a route change is not mistaken for a queue.
const MIN_RTT_WINDOW: Duration = Duration::from_secs(20);
/// Silence after which frames on the way count as lost (a reconnect drops them): send again
/// instead of waiting for an acknowledgement that will never come.
const LOST_AFTER: Duration = Duration::from_secs(3);
/// Unacknowledged frames remembered for a peer that never acknowledges.
const MAX_TRACKED: usize = 600;

#[derive(Default)]
pub struct SendFlow {
    /// Frames on the way: sequence and when each was handed to the transport.
    in_flight: VecDeque<(u32, Instant)>,
    /// Path times by age, oldest first.
    rtts: VecDeque<(Instant, Duration)>,
    last_rtt: Duration,
    /// Older versions do not acknowledge: they get no throttling.
    peer_acks: bool,
}

impl SendFlow {
    pub fn on_sent(&mut self, seq: u32, now: Instant) {
        if self.in_flight.len() >= MAX_TRACKED {
            self.in_flight.pop_front();
        }
        self.in_flight.push_back((seq, now));
    }

    /// The peer has every frame it can use up to `seq`.
    pub fn on_ack(&mut self, seq: u32, now: Instant) {
        self.peer_acks = true;
        let mut newest = None;
        while self.in_flight.front().is_some_and(|(s, _)| *s <= seq) {
            newest = self.in_flight.pop_front();
        }
        let Some((_, sent)) = newest else {
            return;
        };
        self.last_rtt = now.saturating_duration_since(sent);
        self.rtts.push_back((now, self.last_rtt));
        while self
            .rtts
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > MIN_RTT_WINDOW)
        {
            self.rtts.pop_front();
        }
    }

    /// Time frames currently spend queued on the way to the peer.
    pub fn queue_delay(&self, now: Instant) -> Duration {
        if !self.peer_acks {
            return Duration::ZERO;
        }
        let best = self.rtts.iter().map(|(_, r)| *r).min().unwrap_or_default();
        let waiting = self
            .in_flight
            .front()
            .map(|(_, sent)| now.saturating_duration_since(*sent))
            .unwrap_or_default();
        // With nothing on the way the queue has drained, whatever the last frame took.
        let current = if self.in_flight.is_empty() {
            Duration::ZERO
        } else {
            waiting.max(self.last_rtt)
        };
        current.saturating_sub(best + ACK_INTERVAL)
    }

    pub fn can_send(&mut self, now: Instant) -> bool {
        if self
            .in_flight
            .back()
            .is_some_and(|(_, sent)| now.saturating_duration_since(*sent) > LOST_AFTER)
        {
            self.in_flight.clear();
        }
        self.queue_delay(now) < MAX_QUEUE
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
            f.on_sent(i, t);
        }
        assert_eq!(f.in_flight.len(), MAX_TRACKED);
        assert!(f.can_send(t + ms(2_000)));
        assert!(f.can_send(t + ms(10_000)));
    }

    #[test]
    fn steady_long_path_is_not_a_queue() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        for i in 0..100u32 {
            let sent = t + ms(33 * u64::from(i));
            f.on_sent(i, sent);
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
        f.on_sent(0, t);
        f.on_ack(0, t + ms(300));
        f.on_sent(1, t + ms(300));
        assert!(!f.can_send(t + ms(2_000)));
        assert!(f.can_send(t + ms(3_400)));
    }

    #[test]
    fn stalled_path_pauses_then_resumes() {
        let t = Instant::now();
        let mut f = SendFlow::default();
        f.on_sent(0, t);
        f.on_ack(0, t + ms(300));
        for i in 1..10 {
            f.on_sent(i, t + ms(300));
        }
        assert!(f.can_send(t + ms(700)));
        assert!(!f.can_send(t + ms(1_200)));
        f.on_ack(9, t + ms(1_300));
        assert!(f.can_send(t + ms(1_300)));
    }
}
