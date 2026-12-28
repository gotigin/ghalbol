//! Keeps a call's picture going when the phone's video hardware fails.
//!
//! A hardware codec can refuse to work, or take pictures and never give one back. Then OpenH264
//! takes over, and the hardware gets a few more chances later: it is often only busy for a moment,
//! while the camera or another app starts.

use std::time::{Duration, Instant};

use super::codec::{EncodedVideoFrame, RawVideoFrame, VideoDecoder, VideoEncoder};
use super::i420_downscale_max_edge;

/// Largest side of a picture that OpenH264 has to encode on a phone.
const SOFTWARE_MAX_EDGE: u32 = 640;
/// How long the hardware is left alone after each failure. After the last one it stays off for the
/// rest of the call.
const TRY_AGAIN: [Duration; 3] =
    [Duration::from_secs(5), Duration::from_secs(20), Duration::from_secs(60)];
/// Pictures that went in without one coming out, and for how long, until a codec counts as stuck.
const STUCK_PICTURES: u32 = 10;
const STUCK_FOR: Duration = Duration::from_secs(2);

type Make<T> = Box<dyn Fn() -> Box<T> + Send>;

struct Hardware<T: ?Sized> {
    make: Make<T>,
    codec: Option<Box<T>>,
    failures: usize,
    again_at: Option<Instant>,
    /// Pictures that went in since the last one came out, and when the first of them did.
    unanswered: u32,
    unanswered_since: Instant,
}

impl<T: ?Sized> Hardware<T> {
    fn new(make: Make<T>) -> Self {
        Self {
            codec: Some(make()),
            make,
            failures: 0,
            again_at: None,
            unanswered: 0,
            unanswered_since: Instant::now(),
        }
    }

    /// Give the hardware its next chance, when that is due. True when it was off until now.
    fn try_again(&mut self, now: Instant) -> bool {
        if self.codec.is_some() || self.again_at.is_none_or(|at| now < at) {
            return false;
        }
        self.codec = Some((self.make)());
        self.unanswered = 0;
        true
    }

    /// One picture went in. `came_out`: at least one came back since the last call.
    fn note(&mut self, came_out: bool, now: Instant) -> Result<(), String> {
        if came_out {
            self.unanswered = 0;
            return Ok(());
        }
        if self.unanswered == 0 {
            self.unanswered_since = now;
        }
        self.unanswered += 1;
        let waited = now.saturating_duration_since(self.unanswered_since);
        if self.unanswered >= STUCK_PICTURES && waited >= STUCK_FOR {
            return Err("the video hardware gives nothing back".into());
        }
        Ok(())
    }

    fn fail(&mut self, error: &str, now: Instant) {
        crate::p2p::native_log::warn("call_video", format!("{error}; using OpenH264"));
        self.codec = None;
        self.again_at = TRY_AGAIN.get(self.failures).map(|wait| now + *wait);
        self.failures += 1;
    }
}

pub struct RecoveringEncoder {
    hardware: Hardware<dyn VideoEncoder>,
    software: Box<dyn VideoEncoder>,
    rate: Option<(u32, u32)>,
}

impl RecoveringEncoder {
    pub fn new(make: Make<dyn VideoEncoder>, software: Box<dyn VideoEncoder>) -> Self {
        Self { hardware: Hardware::new(make), software, rate: None }
    }

    fn encode_at(
        &mut self,
        frame: &RawVideoFrame,
        mut force_keyframe: bool,
        captured: u32,
        now: Instant,
    ) -> Result<Vec<(u32, EncodedVideoFrame)>, String> {
        if self.hardware.try_again(now) {
            // The peer cannot go on from one encoder to the other without a keyframe.
            force_keyframe = true;
            if let (Some(hardware), Some((bps, fps))) = (&mut self.hardware.codec, self.rate) {
                let _ = hardware.set_rate(bps, fps);
            }
        }
        if let Some(hardware) = &mut self.hardware.codec {
            let coded = hardware.encode(frame, force_keyframe, captured).and_then(|pictures| {
                self.hardware.note(!pictures.is_empty(), now).map(|()| pictures)
            });
            match coded {
                Ok(pictures) => return Ok(pictures),
                Err(e) => self.hardware.fail(&e, now),
            }
            if let Some((bps, fps)) = self.rate {
                let _ = self.software.set_rate(bps, fps);
            }
            force_keyframe = true;
        }
        self.software
            .encode(&i420_downscale_max_edge(frame, SOFTWARE_MAX_EDGE), force_keyframe, captured)
    }
}

impl VideoEncoder for RecoveringEncoder {
    fn encode(
        &mut self,
        frame: &RawVideoFrame,
        force_keyframe: bool,
        captured: u32,
    ) -> Result<Vec<(u32, EncodedVideoFrame)>, String> {
        self.encode_at(frame, force_keyframe, captured, Instant::now())
    }

    fn set_rate(&mut self, bps: u32, fps: u32) -> Result<(), String> {
        self.rate = Some((bps, fps));
        match &mut self.hardware.codec {
            Some(hardware) => hardware.set_rate(bps, fps),
            None => self.software.set_rate(bps, fps),
        }
    }
}

pub struct RecoveringDecoder {
    hardware: Hardware<dyn VideoDecoder>,
    software: Box<dyn VideoDecoder>,
    /// A picture came from [`VideoDecoder::poll`] since the last frame.
    polled: bool,
}

impl RecoveringDecoder {
    pub fn new(make: Make<dyn VideoDecoder>, software: Box<dyn VideoDecoder>) -> Self {
        Self { hardware: Hardware::new(make), software, polled: false }
    }

    fn decode_at(
        &mut self,
        frame: &EncodedVideoFrame,
        now: Instant,
    ) -> Result<Option<RawVideoFrame>, String> {
        // A decoder can only start with a keyframe.
        if frame.keyframe {
            self.hardware.try_again(now);
        }
        if let Some(hardware) = &mut self.hardware.codec {
            let polled = std::mem::take(&mut self.polled);
            let decoded = hardware.decode(frame).and_then(|picture| {
                self.hardware.note(polled || picture.is_some(), now).map(|()| picture)
            });
            match decoded {
                Ok(picture) => return Ok(picture),
                Err(e) => self.hardware.fail(&e, now),
            }
            if !frame.keyframe {
                return Err("waiting for a keyframe".into());
            }
        }
        self.software.decode(frame)
    }
}

impl VideoDecoder for RecoveringDecoder {
    fn decode(&mut self, frame: &EncodedVideoFrame) -> Result<Option<RawVideoFrame>, String> {
        self.decode_at(frame, Instant::now())
    }

    fn poll(&mut self) -> Result<Option<RawVideoFrame>, String> {
        let Some(hardware) = &mut self.hardware.codec else {
            return Ok(None);
        };
        let picture = hardware.poll();
        match &picture {
            Ok(picture) => self.polled |= picture.is_some(),
            Err(e) => self.hardware.fail(e, Instant::now()),
        }
        picture
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, AtomicU32, Ordering::SeqCst};

    const WORKS: u8 = 0;
    const FAILS: u8 = 1;
    const SILENT: u8 = 2;

    /// Marks its pictures with `tag`.
    struct Fake {
        tag: u8,
        state: Arc<AtomicU8>,
        bps: Arc<AtomicU32>,
    }

    impl Fake {
        fn answer<T>(&self, picture: T) -> Result<Option<T>, String> {
            match self.state.load(SeqCst) {
                WORKS => Ok(Some(picture)),
                FAILS => Err(String::new()),
                _ => Ok(None),
            }
        }
    }

    impl VideoEncoder for Fake {
        fn encode(
            &mut self,
            _: &RawVideoFrame,
            keyframe: bool,
            captured: u32,
        ) -> Result<Vec<(u32, EncodedVideoFrame)>, String> {
            let coded = EncodedVideoFrame { keyframe, data: vec![self.tag] };
            Ok(self.answer((captured, coded))?.into_iter().collect())
        }

        fn set_rate(&mut self, bps: u32, _: u32) -> Result<(), String> {
            self.bps.store(bps, SeqCst);
            Ok(())
        }
    }

    impl VideoDecoder for Fake {
        fn decode(&mut self, _: &EncodedVideoFrame) -> Result<Option<RawVideoFrame>, String> {
            self.answer(RawVideoFrame { width: 2, height: 2, data: vec![self.tag; 6] })
        }
    }

    const HARDWARE: u8 = 1;
    const SOFTWARE: u8 = 2;

    fn fake(tag: u8, state: &Arc<AtomicU8>, bps: &Arc<AtomicU32>) -> Fake {
        Fake { tag, state: Arc::clone(state), bps: Arc::clone(bps) }
    }

    fn encoder(state: &Arc<AtomicU8>, software_bps: &Arc<AtomicU32>) -> RecoveringEncoder {
        let state = Arc::clone(state);
        RecoveringEncoder::new(
            Box::new(move || Box::new(fake(HARDWARE, &state, &Arc::default()))),
            Box::new(fake(SOFTWARE, &Arc::default(), software_bps)),
        )
    }

    fn picture() -> RawVideoFrame {
        RawVideoFrame { width: 2, height: 2, data: vec![0; 6] }
    }

    /// Who coded the picture, and whether it is a keyframe.
    fn coded(e: &mut RecoveringEncoder, now: Instant) -> Option<(u8, bool)> {
        let out = e.encode_at(&picture(), false, 0, now).unwrap();
        out.first().map(|(_, p)| (p.data[0], p.keyframe))
    }

    #[test]
    fn software_takes_over_with_the_present_rate_and_the_hardware_comes_back() {
        let (state, bps) = (Arc::new(AtomicU8::new(WORKS)), Arc::new(AtomicU32::new(0)));
        let mut e = encoder(&state, &bps);
        let start = Instant::now();
        e.set_rate(250_000, 15).unwrap();
        assert_eq!(coded(&mut e, start), Some((HARDWARE, false)));
        state.store(FAILS, SeqCst);
        assert_eq!(coded(&mut e, start), Some((SOFTWARE, true)));
        assert_eq!(bps.load(SeqCst), 250_000);
        state.store(WORKS, SeqCst);
        assert_eq!(coded(&mut e, start + Duration::from_secs(1)), Some((SOFTWARE, false)));
        assert_eq!(coded(&mut e, start + Duration::from_secs(6)), Some((HARDWARE, true)));
        assert_eq!(coded(&mut e, start + Duration::from_secs(7)), Some((HARDWARE, false)));
    }

    #[test]
    fn hardware_that_always_fails_is_left_alone_in_the_end() {
        let state = Arc::new(AtomicU8::new(FAILS));
        let mut e = encoder(&state, &Arc::default());
        let start = Instant::now();
        for second in 0..600 {
            assert_eq!(coded(&mut e, start + Duration::from_secs(second)).unwrap().0, SOFTWARE);
        }
        assert_eq!(e.hardware.failures, 1 + TRY_AGAIN.len());
    }

    #[test]
    fn an_encoder_that_gives_nothing_back_is_replaced() {
        let state = Arc::new(AtomicU8::new(SILENT));
        let mut e = encoder(&state, &Arc::default());
        let start = Instant::now();
        let first = (0..300).find(|i| coded(&mut e, start + Duration::from_millis(33 * i)).is_some());
        assert!(first.is_some_and(|i| (60..=62).contains(&i)), "{first:?}");
    }

    #[test]
    fn a_stuck_decoder_is_replaced_from_the_next_keyframe() {
        let state = Arc::new(AtomicU8::new(WORKS));
        let hardware = Arc::clone(&state);
        let mut d = RecoveringDecoder::new(
            Box::new(move || Box::new(fake(HARDWARE, &hardware, &Arc::default()))),
            Box::new(fake(SOFTWARE, &Arc::default(), &Arc::default())),
        );
        let start = Instant::now();
        let mut decode = |keyframe, at: u64| {
            let frame = EncodedVideoFrame { keyframe, data: vec![1] };
            d.decode_at(&frame, start + Duration::from_millis(at)).map(|p| p.map(|p| p.data[0]))
        };
        assert_eq!(decode(true, 0), Ok(Some(HARDWARE)));
        state.store(SILENT, SeqCst);
        // Nothing comes while the network is away: that is not the decoder's fault.
        assert_eq!(decode(false, 5_000), Ok(None));
        let failed = (1..100).find(|i| decode(false, 5_000 + 33 * i).is_err());
        assert!(failed.is_some_and(|i| (60..=62).contains(&i)), "{failed:?}");
        assert_eq!(decode(true, 9_000), Ok(Some(SOFTWARE)));
        state.store(WORKS, SeqCst);
        assert_eq!(decode(false, 30_000), Ok(Some(SOFTWARE)));
        assert_eq!(decode(true, 30_100), Ok(Some(HARDWARE)));
    }
}
