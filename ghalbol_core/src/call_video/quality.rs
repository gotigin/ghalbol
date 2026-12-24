//! Adaptive capture/encode quality for WAN, relay, and cellular paths.
//!
//! This layer scales encode resolution and H.264 bitrate from transport pressure.

use std::time::Duration;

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

const TIERS: [Tier; 6] = [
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
];
/// Where a call starts: a picture at once on most paths, HD a few seconds later.
const START_TIER: usize = 2;

/// Queue that means the path cannot carry the current step.
const QUEUE_CONGESTED: Duration = Duration::from_millis(200);
/// Ticks (~100 ms) of a clear path before trying a better picture, doubled up to the maximum
/// each time the better picture turns out to be too much.
const STEP_UP_TICKS: u16 = 20;
const STEP_UP_TICKS_MAX: u16 = 600;
/// Clear ticks after which a better picture has proven itself.
const PROVEN_TICKS: u16 = 50;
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
    /// Capture frames seen since last encode (for fps ladder skip).
    frames_seen: u32,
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
            device_tier: 0,
            device_retry: 0,
            device_retry_after: DEVICE_RETRY_TICKS,
            device_behind: 0,
            ticks: 0,
            last_logged_tier: START_TIER,
            peer_max_edge: 0,
            frames_seen: 0,
        }
    }

    /// Returns true when this capture frame should be encoded at the current fps tier.
    /// Assumes capture ≈ 30 fps; skips so effective encode rate ≈ `tier.fps`.
    pub fn should_encode_frame(&mut self) -> bool {
        self.frames_seen = self.frames_seen.wrapping_add(1);
        let fps = self.tier().fps.max(1);
        // Keep every Nth frame: 30/fps rounded.
        let keep_every = (30u32 / fps).max(1);
        self.frames_seen % keep_every == 0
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

    /// Call once per tick with the time frames spend queued on the way to the peer.
    pub fn note_queue(&mut self, delay: Duration) {
        if delay >= QUEUE_CONGESTED {
            self.queue_ticks = self.queue_ticks.saturating_add(1);
            self.path_clear_ticks = 0;
        } else {
            self.queue_ticks = 0;
            self.path_clear_ticks = self.path_clear_ticks.saturating_add(1);
        }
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

    /// Periodic tick (~100 ms). Returns new bitrate when the tier changes.
    pub fn tick(&mut self) -> Option<u32> {
        if self.device_behind >= DEVICE_BEHIND_TICKS && self.tier_idx + 1 < TIERS.len() {
            self.device_behind = 0;
            self.tier_idx += 1;
            self.device_tier = self.tier_idx;
            self.device_retry = self.device_retry_after;
            self.device_retry_after = (self.device_retry_after * 2).min(DEVICE_RETRY_TICKS_MAX);
            self.probing = false;
            return Some(self.log_tier_change());
        }
        self.settle_ticks = self.settle_ticks.saturating_sub(1);
        let congested =
            (self.congested_ticks >= 8 || self.queue_ticks >= 5) && self.settle_ticks == 0;
        if congested && self.tier_idx + 1 < TIERS.len() {
            self.tier_idx += 1;
            self.settle_ticks = SETTLE_TICKS;
            self.queue_ticks = 0;
            self.path_clear_ticks = 0;
            if self.probing {
                self.step_up_after = (self.step_up_after * 2).min(STEP_UP_TICKS_MAX);
            }
            self.probing = false;
            self.congested_ticks = 0;
            self.clear_ticks = 0;
            return Some(self.log_tier_change());
        }
        if self.probing && self.path_clear_ticks >= PROVEN_TICKS {
            self.probing = false;
        }
        if self.clear_ticks >= STEP_UP_CAPTURES
            && self.path_clear_ticks >= self.step_up_after
            && self.tier_idx > self.device_tier
        {
            self.tier_idx -= 1;
            self.path_clear_ticks = 0;
            self.probing = true;
            self.congested_ticks = 0;
            self.clear_ticks = 0;
            return Some(self.log_tier_change());
        }
        None
    }

    fn log_tier_change(&mut self) -> u32 {
        let t = self.tier();
        if self.last_logged_tier != self.tier_idx {
            self.last_logged_tier = self.tier_idx;
            crate::p2p::native_log::info(
                "call_video",
                format!(
                    "quality_tier max_edge={} bitrate_bps={}",
                    t.max_edge, t.bitrate_bps
                ),
            );
        }
        t.bitrate_bps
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
            q.note_queue(Duration::from_millis(delay_ms));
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
        run(&mut q, 300, 5);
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
}
