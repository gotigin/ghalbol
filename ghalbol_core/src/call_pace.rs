//! How fast a call's packets leave this device.
//!
//! The network must not get a large picture in one go: where a line on the way is slower and keeps
//! little waiting, most of it is lost, and every resend takes a whole round trip. So packets are
//! spread out. The amount itself is not decided here: the video quality follows what arrives
//! ([`crate::call_video`]), and the voice needs little. The usual congestion controls answer a loss
//! by sending less for several round trips. On a long way that is a picture that stands still.

use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use quinn::congestion::{Controller, ControllerFactory};
use quinn_proto::RttEstimator;

/// Voice with its copies, and what goes along with it.
const VOICE_BPS: u32 = 150_000;
/// A large picture must not take much longer than others, however little goes out on average.
const SLOWEST_BPS: u32 = 1_500_000;
/// Before the first picture.
const START_BPS: u32 = 4_000_000;
/// QUIC spreads a full window over this part of a round trip.
const SPREAD: f64 = 0.8;
/// Confirmations come this much later than the round trip at most.
const ACK_SLACK: Duration = Duration::from_millis(20);
const MIN_WINDOW: u64 = 32 * 1024;

/// The present speed, shared by the video session and the connection.
#[derive(Debug)]
pub(crate) struct Pace {
    speed: Mutex<Speed>,
    confirmed: AtomicU64,
}

#[derive(Clone, Copy, Debug)]
struct Speed {
    bps: u32,
    before: u32,
    since: Instant,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            speed: Mutex::new(Speed { bps: START_BPS, before: START_BPS, since: Instant::now() }),
            confirmed: AtomicU64::new(0),
        }
    }
}

impl Pace {
    /// `video_bps`: with all copies. `losing`: packets get lost here. `full_at`: the most that has
    /// gone well on a path that carries no more. The fewer get lost, the faster a large picture goes.
    pub(crate) fn set(&self, video_bps: u32, losing: bool, full_at: Option<u32>) {
        let rate = video_bps.saturating_add(VOICE_BPS);
        let rate = match full_at {
            Some(most) => (rate / 2 * 3).max(most / 10 * 11),
            None if losing => rate / 2 * 5,
            None => rate.saturating_mul(4),
        };
        let rate = rate.max(SLOWEST_BPS);
        let mut speed = self.speed.lock().unwrap_or_else(|e| e.into_inner());
        if speed.bps != rate {
            *speed = Speed { bps: rate, before: speed.bps, since: Instant::now() };
        }
    }

    /// Bytes that may be on the way at once.
    fn held(&self, on_the_way: Duration, now: Instant) -> u64 {
        let speed = *self.speed.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = |bps: u32, time: Duration| f64::from(bps) / 8.0 * time.as_secs_f64();
        // What left faster is still on the way for a while. The pictures after it must not wait.
        let faster = on_the_way.saturating_sub(now.saturating_duration_since(speed.since));
        let more = bytes(speed.before.saturating_sub(speed.bps), faster);
        ((bytes(speed.bps, on_the_way) + more) * SPREAD) as u64
    }

    /// How many of our packets the other side has confirmed. The number of confirmations that came in
    /// says less: QUIC repeats them while nothing of ours arrives.
    pub(crate) fn confirmed(&self) -> u64 {
        self.confirmed.load(Ordering::Relaxed)
    }

    /// The one that this connection follows. `None`: it was not made for a call.
    pub(crate) fn of(conn: &quinn::Connection) -> Option<Arc<Self>> {
        conn.congestion_state().into_any().downcast::<Paced>().ok().map(|p| p.pace)
    }
}

#[derive(Default)]
pub(crate) struct PaceConfig(Arc<Pace>);

impl ControllerFactory for PaceConfig {
    fn build(self: Arc<Self>, now: Instant, _mtu: u16) -> Box<dyn Controller> {
        Box::new(Paced { pace: Arc::clone(&self.0), rtt: Duration::from_millis(100), heard: now })
    }
}

#[derive(Clone)]
struct Paced {
    pace: Arc<Pace>,
    rtt: Duration,
    heard: Instant,
}

impl Paced {
    fn window_at(&self, now: Instant) -> u64 {
        // While nothing is confirmed, what goes out adds up. It must not stop then: the way may have
        // become longer, and in an outage the first packet that gets through ends it.
        let silent = now.saturating_duration_since(self.heard);
        self.pace.held(self.rtt + ACK_SLACK + silent, now).max(MIN_WINDOW)
    }
}

impl Controller for Paced {
    fn on_ack(&mut self, now: Instant, sent: Instant, _bytes: u64, _app_limited: bool, rtt: &RttEstimator) {
        self.heard = now;
        self.pace.confirmed.fetch_add(1, Ordering::Relaxed);
        // The average follows a longer way only after a while.
        self.rtt = rtt.get().max(now.saturating_duration_since(sent));
    }

    fn on_congestion_event(&mut self, _now: Instant, _sent: Instant, _persistent: bool, _lost: u64) {}

    fn on_mtu_update(&mut self, _mtu: u16) {}

    fn window(&self) -> u64 {
        self.window_at(Instant::now())
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(self.clone())
    }

    fn initial_window(&self) -> u64 {
        self.window()
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paced(rtt_ms: u64) -> Paced {
        // Long after the speed was set.
        let heard = Instant::now() + Duration::from_secs(1);
        Paced { pace: Arc::default(), rtt: Duration::from_millis(rtt_ms), heard }
    }

    /// Bits per second that QUIC lets out: a window and a quarter per round trip.
    fn speed(p: &Paced) -> f64 {
        p.window_at(p.heard) as f64 * 1.25 * 8.0 / p.rtt.as_secs_f64()
    }

    #[test]
    fn a_long_way_gets_the_packets_spread_out() {
        let p = paced(300);
        p.pace.set(900_000, true, None);
        assert!((2_500_000.0..3_000_000.0).contains(&speed(&p)), "{}", speed(&p));
        // Everything that is on the way has room, also when the round trip gets longer.
        assert!(p.window_at(p.heard) * 8 > 1_050_000 / 10 * 4);
        p.pace.set(900_000, false, None);
        assert!(speed(&p) > 4_000_000.0);
    }

    #[test]
    fn a_short_way_is_hardly_slowed() {
        let p = paced(5);
        p.pace.set(2_500_000, false, None);
        assert!(speed(&p) > 40_000_000.0);
    }

    #[test]
    fn during_an_outage_the_voice_goes_on() {
        let p = paced(300);
        p.pace.set(100_000, true, Some(100_000));
        let after = |s| p.window_at(p.heard + Duration::from_secs(s));
        assert!((after(3) - after(1)) * 8 / 2 > u64::from(VOICE_BPS + 100_000));
    }
}
