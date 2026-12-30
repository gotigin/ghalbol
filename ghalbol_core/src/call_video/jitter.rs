//! Keyframe-aware video jitter buffer.
//!
//! Unlike the audio jitter buffer, video frames have inter-frame dependencies: a
//! delta (inter) frame is undecodable without its reference chain back to a
//! keyframe. So this buffer:
//!   - never starts before it has a keyframe (can't decode delta-first),
//!   - reorders by `frame_seq` and emits in order,
//!   - on an unrecoverable gap, **jumps forward to the next keyframe** rather than
//!     feeding the decoder garbage, and
//!   - raises a **keyframe request** flag (the transport sends `key_request` so the
//!     sender forces an IDR) when it is stalled behind a gap with no newer keyframe.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::codec::EncodedVideoFrame;

/// How long a missing frame may still be on its way: a lost packet is resent within a round trip
/// or two. On a long way that takes longer ([`VideoJitter::set_rtt`]). Asking for a keyframe sooner
/// costs a large frame on a link that is already losing.
const RESEND_GRACE: Duration = Duration::from_millis(500);

pub struct VideoJitter {
    map: BTreeMap<u32, EncodedVideoFrame>,
    next_seq: Option<u32>,
    started: bool,
    max_depth: usize,
    keyframe_request: bool,
    /// Since when the next frame is missing while later ones are here.
    gap_since: Option<Instant>,
    resend_grace: Duration,
}

impl VideoJitter {
    pub fn new(max_depth: usize) -> Self {
        Self {
            map: BTreeMap::new(),
            next_seq: None,
            started: false,
            max_depth: max_depth.max(2),
            keyframe_request: false,
            gap_since: None,
            resend_grace: RESEND_GRACE,
        }
    }

    /// Asking before a resend can be here brings a large frame that nobody needs.
    pub fn set_rtt(&mut self, rtt: Duration) {
        self.resend_grace = RESEND_GRACE.max(rtt * 5 / 4 + Duration::from_millis(100));
    }

    /// How far ahead of the play cursor / buffer base we accept (bounds sparse-seq DoS).
    fn forward_window(&self) -> u32 {
        (self.max_depth as u32).saturating_add(8)
    }

    fn forward_base(&self, incoming: u32) -> u32 {
        match (self.next_seq, self.map.keys().next().copied()) {
            (Some(n), _) => n,
            (None, Some(k)) => k,
            (None, None) => incoming,
        }
    }

    /// Insert a completed encoded frame. Frames older than the play cursor are
    /// dropped; overflow restarts at the newest keyframe.
    pub fn push(&mut self, frame_seq: u32, frame: EncodedVideoFrame) {
        if let Some(n) = self.next_seq {
            if frame_seq < n {
                return;
            }
        }
        let base = self.forward_base(frame_seq);
        if frame_seq > base.saturating_add(self.forward_window()) {
            if !frame.keyframe {
                self.keyframe_request = true;
                return;
            }
            // A keyframe needs nothing before it: restart there, or the picture stays frozen
            // for good once a stall has lost more frames than the window.
            self.map.clear();
            self.next_seq = Some(frame_seq);
            self.started = true;
        }
        self.map.insert(frame_seq, frame);
        if self.map.len() > self.max_depth {
            self.skip_to_newest_keyframe();
        }
    }

    /// Drop what is waiting and go on from the newest keyframe, or wait for one. Frames after a
    /// dropped one cannot be decoded: they would smear the picture.
    pub fn skip_to_newest_keyframe(&mut self) {
        self.gap_since = None;
        match self.map.iter().rev().find(|(_, f)| f.keyframe).map(|(&s, _)| s) {
            // When it is already the next one, show it: another would take a while to come.
            Some(s) if self.next_seq != Some(s) || self.map.len() <= self.max_depth => {
                self.map = self.map.split_off(&s);
                self.next_seq = Some(s);
                self.started = true;
            }
            _ => {
                self.map.clear();
                self.started = false;
                self.keyframe_request = true;
            }
        }
    }

    /// Produce the next frame to decode/render, or `None` if nothing is renderable
    /// this tick (still buffering, missing frame, or waiting for a keyframe).
    pub fn pop(&mut self) -> Option<EncodedVideoFrame> {
        if self.map.is_empty() {
            return None;
        }
        if !self.started {
            // Can't decode a delta before a keyframe — start at the earliest keyframe.
            match self.map.iter().find(|(_, f)| f.keyframe).map(|(&s, _)| s) {
                Some(s) => {
                    let pre: Vec<u32> = self.map.range(..s).map(|(&k, _)| k).collect();
                    for k in pre {
                        self.map.remove(&k);
                    }
                    self.next_seq = Some(s);
                    self.started = true;
                }
                None => {
                    self.keyframe_request = true;
                    return None;
                }
            }
        }
        let n = self.next_seq?;
        if let Some(frame) = self.map.remove(&n) {
            self.next_seq = Some(n + 1);
            self.gap_since = None;
            return Some(frame);
        }
        // `n` is missing. Recover cleanly by jumping to the next keyframe if one is
        // buffered (a delta after a gap can't be decoded anyway).
        if let Some(ks) = self.map.iter().find(|(_, f)| f.keyframe).map(|(&s, _)| s) {
            let pre: Vec<u32> = self.map.range(..ks).map(|(&k, _)| k).collect();
            for k in pre {
                self.map.remove(&k);
            }
            let Some(frame) = self.map.remove(&ks) else {
                self.keyframe_request = true;
                return None;
            };
            self.next_seq = Some(ks + 1);
            self.gap_since = None;
            return Some(frame);
        }
        // Gap with no recovery keyframe buffered: stall (don't render garbage) and
        // ask the sender for a keyframe once a resend had its chance. The transport throttles
        // the actual request.
        self.note_gap(Instant::now());
        None
    }

    fn note_gap(&mut self, now: Instant) {
        let since = *self.gap_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= self.resend_grace {
            self.keyframe_request = true;
        }
    }

    /// Sequence of the frame that `pop` would return next, when it is here.
    pub fn next_ready(&self) -> Option<u32> {
        self.next_seq
            .filter(|n| self.started && self.map.contains_key(n))
    }

    /// Take and clear the pending keyframe-request flag (polled by the transport).
    pub fn take_keyframe_request(&mut self) -> bool {
        let r = self.keyframe_request;
        self.keyframe_request = false;
        r
    }

    #[cfg(test)]
    fn buffered_len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_video::codec::EncodedVideoFrame;

    fn enc(keyframe: bool) -> EncodedVideoFrame {
        EncodedVideoFrame {
            keyframe,
            data: vec![1, 2, 3],
        }
    }

    #[test]
    fn push_rejects_sparse_seq_far_ahead_of_window() {
        let mut j = VideoJitter::new(4);
        j.push(10, enc(true));
        assert_eq!(j.buffered_len(), 1);
        j.push(10 + j.forward_window() + 1, enc(false));
        assert_eq!(j.buffered_len(), 1);
        assert!(j.take_keyframe_request());
    }

    #[test]
    fn a_keyframe_that_is_next_is_not_dropped() {
        let mut j = VideoJitter::new(4);
        j.push(1, enc(true));
        assert!(j.pop().is_some());
        j.push(2, enc(true));
        j.push(3, enc(false));
        j.skip_to_newest_keyframe();
        assert!(j.pop().is_some_and(|f| f.keyframe));
        assert!(!j.take_keyframe_request());
    }

    #[test]
    fn keyframe_far_ahead_restarts_the_picture() {
        let mut j = VideoJitter::new(4);
        j.push(1, enc(true));
        assert!(j.pop().is_some());
        j.push(1_000, enc(false));
        assert!(j.pop().is_none());
        j.push(1_001, enc(true));
        assert!(j.pop().is_some());
        j.push(1_002, enc(false));
        assert!(j.pop().is_some());
    }

    #[test]
    fn missing_frame_gets_time_for_a_resend() {
        let mut j = VideoJitter::new(8);
        j.push(1, enc(true));
        assert!(j.pop().is_some());
        j.push(3, enc(false));
        let now = Instant::now();
        assert!(j.pop().is_none());
        assert!(!j.take_keyframe_request());
        j.note_gap(now + RESEND_GRACE * 2);
        assert!(j.take_keyframe_request());
        j.push(2, enc(false));
        assert!(j.pop().is_some());
        assert!(j.pop().is_some());
        assert!(j.gap_since.is_none());
    }
    #[test]
    fn overflow_never_decodes_past_a_dropped_frame() {
        let mut j = VideoJitter::new(4);
        j.push(1, enc(true));
        assert!(j.pop().is_some());
        for seq in 2..=6 {
            j.push(seq, enc(false));
        }
        assert!(j.take_keyframe_request());
        j.push(7, enc(false));
        assert!(j.pop().is_none());
        assert!(j.take_keyframe_request());
        j.push(8, enc(true));
        j.push(9, enc(false));
        assert!(j.pop().is_some_and(|f| f.keyframe));
        assert!(j.pop().is_some());
        // With a keyframe among the waiting frames, go on from there.
        for (seq, key) in [(10, false), (11, false), (12, true), (13, false)] {
            j.push(seq, enc(key));
        }
        j.skip_to_newest_keyframe();
        assert_eq!(j.next_ready(), Some(12));
        assert!(!j.take_keyframe_request());
    }
}
