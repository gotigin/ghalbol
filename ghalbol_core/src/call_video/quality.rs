//! Adaptive capture/encode quality for WAN, relay, and cellular paths.
//!
//! This layer scales encode resolution and H.264 bitrate from transport pressure.

use std::time::{Duration, Instant};

use super::loss::{LossJudge, MOST_WITH_COPIES_BPS};
use super::{RawVideoFrame, i420_downscale_max_edge};

/// Target camera capture (even dimensions). HW/backends may deliver closest size (desktop nokhwa).
pub const CAP_WIDTH: u32 = 1280;
pub const CAP_HEIGHT: u32 = 720;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tier {
    pub max_edge: u32,
    pub bitrate_bps: u32,
    pub fps: u32,
}

const TIERS: [Tier; 7] = [
    Tier {
        max_edge: 1280,
        bitrate_bps: 2_500_000,
        fps: 30,
    },
    Tier {
        max_edge: 960,
        bitrate_bps: 1_600_000,
        fps: 30,
    },
    Tier {
        max_edge: 640,
        bitrate_bps: 900_000,
        fps: 30,
    },
    Tier {
        max_edge: 640,
        bitrate_bps: 500_000,
        fps: 15,
    },
    Tier {
        max_edge: 320,
        bitrate_bps: 250_000,
        fps: 15,
    },
    Tier {
        max_edge: 320,
        bitrate_bps: 150_000,
        fps: 10,
    },
    Tier {
        max_edge: 320,
        bitrate_bps: 100_000,
        fps: 10,
    },
];
/// Where a call starts: a picture at once on most paths, HD a few seconds later.
const START_TIER: usize = 2;

/// Part of what a full path delivers that the next step may use: the queue has to drain too.
const USABLE_PERCENT: u64 = 80;
/// Queue that means the path cannot carry the current step.
const QUEUE_CONGESTED: Duration = Duration::from_millis(200);
/// Twice that for this many ticks is a queue, also where packets get lost.
const DEEP_TICKS: u16 = 3;
/// Ticks (~100 ms) of a clear path before trying a better picture, doubled up to the maximum
/// each time the better picture turns out to be too much.
const STEP_UP_TICKS: u16 = 20;
const STEP_UP_TICKS_MAX: u16 = 600;
/// Clear ticks after which a better picture has proven itself.
const PROVEN_TICKS: u16 = 50;
/// Ticks without any acknowledgement after which the peer is taken for an older version that
/// sends none. Until then nothing is known about the path.
const UNKNOWN_TICKS: u16 = 30;
/// Ticks after a step down before the next: what was sent earlier has to drain first.
const SETTLE_TICKS: u16 = 15;
/// Ticks a device is behind before the picture gets smaller. One pause does not count.
const DEVICE_BEHIND_TICKS: u16 = 10;
/// Ticks before a larger picture is tried again on a device that was too slow for it, doubled
/// up to the maximum each time it still is.
const DEVICE_RETRY_TICKS: u16 = 300;
const DEVICE_RETRY_TICKS_MAX: u16 = 2_400;
/// Clear captures before trying a better picture.
const STEP_UP_CAPTURES: u8 = 20;

/// The best step that takes no more than this.
fn best_within(bps: u32) -> usize {
    TIERS.iter().position(|t| t.bitrate_bps <= bps).unwrap_or(TIERS.len() - 1)
}

/// Observes wire-queue drops and steps between [`TIERS`].
#[derive(Debug)]
pub struct AdaptiveQuality {
    tier_idx: usize,
    congested_ticks: u8,
    clear_ticks: u8,
    /// Consecutive ticks with a queue, and with a clear path.
    queue_ticks: u16,
    path_clear_ticks: u16,
    step_up_after: u16,
    /// The last change was a step up that has not proven itself yet.
    probing: bool,
    settle_ticks: u16,
    /// The last change was a step down because of a queue.
    settling_down: bool,
    /// The step before the last queue.
    before_queue: Option<usize>,
    /// Best step that has proven itself on this path.
    proven_tier: Option<usize>,
    /// Best step both devices keep up with (measured, never assumed from the model), and how
    /// long until a better one is tested again.
    device_tier: usize,
    device_retry: u16,
    device_retry_after: u16,
    /// Rises while a device is behind and falls slowly while it is not.
    device_behind: u16,
    ticks: u16,
    last_logged_tier: usize,
    /// Peer-advertised cap from `video_on` (0 = uncapped beyond local tiers).
    peer_max_edge: u32,
    /// When the next capture should be encoded.
    encode_due: Option<Instant>,
    /// What the path has delivered lately, in bits per second.
    delivered_bps: Option<u32>,
    /// Best step that the losses allow, with the copies they make necessary.
    loss_tier: usize,
    /// How long the queue has been longer than a packet needs that is sent again.
    deep_ticks: u16,
    /// Packets have been lost lately.
    resends: bool,
    /// It is not known yet what the last change did to the losses.
    testing: bool,
    /// The step before the losses made it smaller for a test.
    before_test: Option<usize>,
    /// Best step that our server has room for.
    server_tier: usize,
}

impl AdaptiveQuality {
    pub fn new() -> Self {
        Self {
            tier_idx: START_TIER,
            congested_ticks: 0,
            clear_ticks: 0,
            queue_ticks: 0,
            path_clear_ticks: 0,
            step_up_after: STEP_UP_TICKS,
            probing: false,
            settle_ticks: 0,
            settling_down: false,
            before_queue: None,
            proven_tier: None,
            device_tier: 0,
            device_retry: 0,
            device_retry_after: DEVICE_RETRY_TICKS,
            device_behind: 0,
            ticks: 0,
            last_logged_tier: START_TIER,
            peer_max_edge: 0,
            encode_due: None,
            delivered_bps: None,
            loss_tier: 0,
            deep_ticks: 0,
            resends: false,
            testing: false,
            before_test: None,
            server_tier: 0,
        }
    }

    /// Returns true when this capture should be encoded at the current step's pictures per
    /// second, whatever the camera's own rate is (it falls in the dark).
    pub fn should_encode_frame(&mut self, now: Instant) -> bool {
        let every = Duration::from_secs(1) / self.tier().fps.max(1);
        // Captures do not come evenly: take the one nearest to its turn.
        let due = self.encode_due.unwrap_or(now);
        if now + every / 4 < due {
            return false;
        }
        self.encode_due = Some(due.max(now.checked_sub(every).unwrap_or(now)) + every);
        true
    }

    /// The voice shares a slow path with the pictures: begin with the smallest.
    pub fn start_low(&mut self) {
        self.tier_idx = TIERS.len() - 1;
        self.probing = false;
        self.proven_tier = None;
        self.queue_ticks = 0;
        self.path_clear_ticks = 0;
    }

    pub fn set_peer_max_edge(&mut self, max_edge: u32) {
        self.peer_max_edge = max_edge;
    }

    pub fn tier(&self) -> Tier {
        let mut t = TIERS[self.tier_idx];
        if self.peer_max_edge > 0 && t.max_edge > self.peer_max_edge {
            t.max_edge = self.peer_max_edge;
            // Keep bitrate proportional to the clamped edge vs the top tier.
            let scale = (self.peer_max_edge as u64 * t.bitrate_bps as u64)
                / u64::from(TIERS[0].max_edge).max(1);
            t.bitrate_bps = (scale as u32).max(250_000).min(t.bitrate_bps);
        }
        t
    }

    /// Prepare a frame for the encoder at the current tier.
    pub fn frame_for_encode(&self, frame: &RawVideoFrame) -> RawVideoFrame {
        i420_downscale_max_edge(frame, self.tier().max_edge)
    }

    /// Call once per captured frame with wire chunk send stats.
    pub fn note_wire_send(&mut self, drops: u32, total: u32) {
        // A few `try_send` misses on a 256-deep queue are normal — only treat sustained
        // heavy loss as congestion (avoids false tier steps on LAN).
        let congested = total > 0 && drops * 2 > total;
        if congested {
            self.congested_ticks = self.congested_ticks.saturating_add(1);
            self.clear_ticks = 0;
        } else {
            self.clear_ticks = self.clear_ticks.saturating_add(1);
            if self.clear_ticks >= 6 {
                self.congested_ticks = 0;
            }
        }
    }

    /// Call once per tick with the time frames spend queued on the way to the peer, and with what
    /// the path delivered lately.
    pub fn note_queue(&mut self, delay: Duration, delivered_bps: Option<u32>) {
        self.delivered_bps = delivered_bps;
        self.deep_ticks = if delay >= QUEUE_CONGESTED * 2 { self.deep_ticks.saturating_add(1) } else { 0 };
        if delay >= QUEUE_CONGESTED {
            self.queue_ticks = self.queue_ticks.saturating_add(1);
            self.path_clear_ticks = 0;
        } else if delivered_bps.is_some() || self.ticks >= UNKNOWN_TICKS {
            self.queue_ticks = 0;
            self.path_clear_ticks = self.path_clear_ticks.saturating_add(1);
        }
    }

    /// Call instead of [`Self::note_queue`] while nothing at all gets through: a radio that is away for
    /// a moment holds everything back and then delivers it at once. That is no full path, and a
    /// smaller picture would not help.
    pub fn note_pause(&mut self) {
        self.deep_ticks = 0;
    }

    /// Call once per tick with what the losses say ([`super::loss::LossJudge`]).
    pub fn note_loss(&mut self, judge: &LossJudge) {
        let copies = judge.copies();
        let most = if copies > 1 { MOST_WITH_COPIES_BPS / copies } else { u32::MAX };
        self.loss_tier = best_within(judge.limit_bps().map_or(most, |limit| limit.min(most)));
        self.testing = judge.is_testing();
        self.resends = judge.lost_lately();
    }

    /// Call once per tick with the most that our server wants to pass on, where the video goes
    /// through it.
    pub fn note_server_limit(&mut self, bps: Option<u32>) {
        self.server_tier = best_within(bps.unwrap_or(u32::MAX));
    }

    /// Pictures got stuck on a path that delivers only this much now. Returns the new step when it
    /// changes.
    pub fn note_stuck(&mut self, bps: u32) -> Option<Tier> {
        if self.tier_idx + 1 >= TIERS.len() {
            return None;
        }
        self.delivered_bps = Some(bps);
        self.tier_idx = self.step_down();
        self.note_step_failed();
        self.settle_ticks = SETTLE_TICKS;
        self.queue_ticks = 0;
        self.path_clear_ticks = 0;
        Some(self.log_tier_change("stuck"))
    }

    /// The best step that the path and the server allow.
    fn path_tier(&self) -> usize {
        self.server_tier.max(self.loss_tier)
    }

    /// The best step that also the devices allow.
    fn best_tier(&self) -> usize {
        self.device_tier.max(self.path_tier())
    }

    /// Call once per tick with whether our encoder or the peer's decoder is behind.
    pub fn note_device(&mut self, behind: bool) {
        self.ticks = self.ticks.wrapping_add(1);
        if behind {
            self.device_behind += 1;
        } else if self.ticks % 4 == 0 {
            self.device_behind = self.device_behind.saturating_sub(1);
        }
        self.device_retry = self.device_retry.saturating_sub(1);
        if self.device_retry == 0 {
            self.device_tier = 0;
        }
    }

    /// The step for a full path: at once what it can carry. One step at a time would fill the
    /// queue further on the way down.
    fn step_down(&self) -> usize {
        let usable = |t: &Tier| {
            self.delivered_bps.is_none_or(|bps| {
                u64::from(t.bitrate_bps) * 100 <= u64::from(bps) * USABLE_PERCENT
            })
        };
        let next = self.tier_idx + 1;
        if self.probing && self.proven_tier == Some(next) {
            return next;
        }
        TIERS[next..].iter().position(usable).map_or(TIERS.len() - 1, |i| next + i)
    }

    /// What the next better picture takes, when only the losses may stand against it.
    pub fn next_bps(&self) -> Option<u32> {
        let others = self.device_tier.max(self.server_tier);
        (self.is_clear() && self.tier_idx > others).then(|| TIERS[self.tier_idx - 1].bitrate_bps)
    }

    /// The step of this tick was made because the path is full.
    pub fn is_settling_down(&self) -> bool {
        self.settling_down
    }

    /// A lasting queue, not one large picture, and not one that is sent again.
    pub fn is_queued(&self) -> bool {
        let enough = if self.resends && self.deep_ticks < DEEP_TICKS { 10 } else { 5 };
        self.queue_ticks >= enough
    }

    /// The path has been clear for long enough to try a better picture.
    fn is_clear(&self) -> bool {
        self.clear_ticks >= STEP_UP_CAPTURES && self.path_clear_ticks >= self.step_up_after
    }

    /// The path was too full. When the last step up did that, the next one waits longer.
    fn note_step_failed(&mut self) {
        if self.probing {
            self.step_up_after = (self.step_up_after * 2).min(STEP_UP_TICKS_MAX);
        } else {
            self.proven_tier = None;
        }
        self.probing = false;
    }

    /// What looked like a queue was a longer way: back to the step before.
    pub fn note_longer_way(&mut self) {
        self.queue_ticks = 0;
        self.step_up_after = STEP_UP_TICKS;
        if let Some(step) = self.before_queue.take() {
            self.proven_tier = Some(step);
            self.path_clear_ticks = STEP_UP_TICKS;
        }
    }

    /// Periodic tick (~100 ms). Returns the new step when it changes.
    pub fn tick(&mut self) -> Option<Tier> {
        self.settling_down = false;
        if self.device_behind >= DEVICE_BEHIND_TICKS && self.tier_idx + 1 < TIERS.len() {
            self.device_behind = 0;
            self.tier_idx += 1;
            self.device_tier = self.tier_idx;
            self.device_retry = self.device_retry_after;
            self.device_retry_after = (self.device_retry_after * 2).min(DEVICE_RETRY_TICKS_MAX);
            self.probing = false;
            return Some(self.log_tier_change("device"));
        }
        // The test has shown that a smaller picture does not help.
        let back = self.before_test.filter(|_| !self.testing);
        if back.is_some() {
            self.before_test = None;
        }
        if let Some(step) = back.map(|step| step.max(self.best_tier())).filter(|step| *step < self.tier_idx) {
            self.tier_idx = step;
            self.path_clear_ticks = 0;
            self.settle_ticks = SETTLE_TICKS;
            return Some(self.log_tier_change("test over"));
        }
        if self.tier_idx < self.path_tier() {
            if self.testing {
                self.before_test.get_or_insert(self.tier_idx);
            }
            self.tier_idx = self.path_tier();
            self.path_clear_ticks = 0;
            self.probing = false;
            // What was sent before still has to drain.
            self.settle_ticks = SETTLE_TICKS;
            self.queue_ticks = 0;
            return Some(self.log_tier_change("loss or server"));
        }
        self.settle_ticks = self.settle_ticks.saturating_sub(1);
        let congested =
            (self.congested_ticks >= 8 || self.is_queued()) && self.settle_ticks == 0;
        if congested && self.tier_idx + 1 < TIERS.len() {
            self.before_queue.get_or_insert(self.tier_idx);
            self.tier_idx = self.step_down();
            self.settle_ticks = SETTLE_TICKS;
            self.queue_ticks = 0;
            self.path_clear_ticks = 0;
            self.note_step_failed();
            self.settling_down = true;
            self.congested_ticks = 0;
            self.clear_ticks = 0;
            return Some(self.log_tier_change("queue"));
        }
        if self.path_clear_ticks >= PROVEN_TICKS {
            self.probing = false;
            self.proven_tier = Some(self.tier_idx);
            self.before_queue = None;
        }
        if self.is_clear()
            && self.tier_idx > self.best_tier()
            && !self.testing
        {
            // Quality is seen to be good only for this long: that is proof enough to come back.
            if self.path_clear_ticks >= STEP_UP_TICKS && !self.probing {
                self.proven_tier = Some(self.tier_idx);
            }
            self.tier_idx -= 1;
            // The larger picture starts with a keyframe, which has to drain first.
            self.settle_ticks = SETTLE_TICKS;
            self.path_clear_ticks = 0;
            self.probing = true;
            self.congested_ticks = 0;
            self.clear_ticks = 0;
            return Some(self.log_tier_change("clear"));
        }
        None
    }

    fn log_tier_change(&mut self, why: &str) -> Tier {
        let t = self.tier();
        if self.last_logged_tier != self.tier_idx {
            self.last_logged_tier = self.tier_idx;
            crate::p2p::native_log::info(
                "call_video",
                format!(
                    "quality_tier max_edge={} bitrate_bps={} why={why}",
                    t.max_edge, t.bitrate_bps
                ),
            );
        }
        t
    }
}

impl Default for AdaptiveQuality {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stuck_pictures_step_down_to_what_arrives() {
        let mut q = AdaptiveQuality::new();
        assert_eq!(q.note_stuck(400_000).unwrap().bitrate_bps, 250_000);
        assert_eq!(q.note_stuck(0).unwrap().bitrate_bps, 100_000);
        assert!(q.note_stuck(0).is_none());
    }

    #[test]
    fn pictures_sent_twice_stay_below_the_servers_limit() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 600);
        assert_eq!(q.tier_idx, 0);
        for copies in 2..=4 {
            q.loss_tier = best_within(MOST_WITH_COPIES_BPS / copies);
            run(&mut q, 0, 600);
            assert!(q.tier().bitrate_bps * copies <= MOST_WITH_COPIES_BPS);
        }
        q.loss_tier = 0;
        run(&mut q, 0, 600);
        assert_eq!(q.tier_idx, 0);
    }

    #[test]
    fn a_test_that_changed_nothing_brings_the_picture_back() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 600);
        (q.loss_tier, q.testing) = (3, true);
        run(&mut q, 0, 5);
        assert_eq!(q.tier_idx, 3);
        (q.loss_tier, q.testing) = (0, false);
        q.tick();
        assert_eq!(q.tier_idx, 0);
    }

    #[test]
    fn a_pause_of_the_network_keeps_the_picture() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 600);
        for _ in 0..5 {
            for _ in 0..12 {
                q.note_pause();
                assert!(q.tick().is_none());
            }
            run(&mut q, 0, 20);
        }
        assert_eq!(q.tier_idx, 0);
    }

    #[test]
    fn a_longer_way_brings_the_picture_back() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 600);
        run(&mut q, 300, 20);
        assert!(q.tier_idx > 1);
        q.note_longer_way();
        run(&mut q, 0, 60);
        assert_eq!(q.tier_idx, 0);
    }

    #[test]
    fn steps_down_on_sustained_drops() {
        let mut q = AdaptiveQuality::new();
        assert_eq!(q.tier(), TIERS[START_TIER]);
        for _ in 0..8 {
            q.note_wire_send(10, 10);
            let _ = q.tick();
        }
        assert_eq!(q.tier(), TIERS[START_TIER + 1]);
    }

    fn run(q: &mut AdaptiveQuality, delay_ms: u64, ticks: usize) {
        for _ in 0..ticks {
            q.note_wire_send(0, 1);
            q.note_queue(Duration::from_millis(delay_ms), Some(10_000_000));
            let _ = q.tick();
        }
    }

    #[test]
    fn clear_path_reaches_hd_in_seconds() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 40);
        assert_eq!(q.tier(), TIERS[0]);
        assert_eq!(q.tier().max_edge, CAP_WIDTH);
    }

    #[test]
    fn queue_steps_down_and_failed_probe_waits_longer() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 40);
        run(&mut q, 300, 15);
        assert_eq!(q.tier(), TIERS[1]);
        // Too much for the last step up: the next try takes twice as long.
        run(&mut q, 0, 39);
        assert_eq!(q.tier(), TIERS[1]);
        run(&mut q, 0, 1);
        assert_eq!(q.tier(), TIERS[0]);
        // Proven good now, so a later stall does not double it again.
        run(&mut q, 0, 50);
        run(&mut q, 300, 5);
        run(&mut q, 0, 40);
        assert_eq!(q.tier(), TIERS[0]);
    }

    #[test]
    fn slow_device_settles_on_a_smaller_picture() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 40);
        assert_eq!(q.tier(), TIERS[0]);
        // Behind about half of the time.
        for i in 0..40 {
            q.note_device(i % 2 == 0);
            run(&mut q, 0, 1);
        }
        assert_eq!(q.tier(), TIERS[1]);
        for _ in 0..200 {
            q.note_device(false);
            run(&mut q, 0, 1);
        }
        assert_eq!(q.tier(), TIERS[1], "no larger picture although the path is clear");
        // A single pause, such as a decoder restart, changes nothing.
        for i in 0..40 {
            q.note_device(i < 5);
            run(&mut q, 0, 1);
        }
        assert_eq!(q.tier(), TIERS[1]);
        // Later it gets another chance, in case the device was only busy.
        for _ in 0..100 {
            q.note_device(false);
            run(&mut q, 0, 1);
        }
        assert_eq!(q.tier(), TIERS[0]);
    }

    #[test]
    fn a_server_that_saves_gets_a_smaller_picture() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 40);
        q.note_server_limit(Some(500_000));
        run(&mut q, 0, 1);
        assert_eq!(q.tier().bitrate_bps, 500_000);
        run(&mut q, 0, 200);
        assert_eq!(q.tier().bitrate_bps, 500_000);
        q.note_server_limit(Some(50_000));
        run(&mut q, 0, 1);
        assert_eq!(q.tier(), TIERS[TIERS.len() - 1]);
        // On a direct path there is no limit.
        q.note_server_limit(None);
        run(&mut q, 0, 400);
        assert_eq!(q.tier(), TIERS[0]);
    }

    #[test]
    fn a_slow_way_begins_small_and_stays_below_its_limit() {
        let mut q = AdaptiveQuality::new();
        q.start_low();
        assert_eq!(q.tier(), TIERS[TIERS.len() - 1]);
        q.note_server_limit(Some(150_000));
        run(&mut q, 0, 600);
        assert_eq!(q.tier().bitrate_bps, 150_000);
        q.note_server_limit(None);
        run(&mut q, 0, 600);
        assert_eq!(q.tier(), TIERS[0]);
    }

    #[test]
    fn peer_cap_clamps_tier_edge() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 40);
        // An older version that takes no more than 640.
        q.set_peer_max_edge(640);
        assert_eq!(q.tier().max_edge, 640);
        assert_eq!(q.tier().bitrate_bps, TIERS[0].bitrate_bps / 2);
        q.set_peer_max_edge(360);
        assert_eq!(q.tier().max_edge, 360);
    }

    #[test]
    fn full_path_goes_at_once_to_what_it_carries() {
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 40);
        let full = |q: &mut AdaptiveQuality, bps, ticks| {
            for _ in 0..ticks {
                q.note_wire_send(0, 1);
                q.note_queue(Duration::from_millis(300), Some(bps));
                let _ = q.tick();
            }
        };
        full(&mut q, 400_000, SETTLE_TICKS);
        assert_eq!(q.tier().bitrate_bps, 250_000);
        // A stall on a path that is otherwise fast costs one step.
        let mut q = AdaptiveQuality::new();
        run(&mut q, 0, 40);
        full(&mut q, 6_000_000, SETTLE_TICKS);
        assert_eq!(q.tier(), TIERS[1]);
        full(&mut q, 1_000, SETTLE_TICKS - 1);
        assert_eq!(q.tier(), TIERS[1], "settling");
    }

    #[test]
    fn picture_rate_does_not_depend_on_the_camera() {
        for camera_fps in [15u32, 30] {
            let mut q = AdaptiveQuality::new();
            q.tier_idx = TIERS.len() - 1;
            let t = Instant::now();
            let taken = (0..camera_fps * 10)
                .filter(|&i| q.should_encode_frame(t + Duration::from_secs(1) * i / camera_fps))
                .count();
            assert!((95..=105).contains(&taken), "{taken} of 100 at {camera_fps}");
        }
    }
}
