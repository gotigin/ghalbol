//! Keeps a call's picture going when the phone's video hardware fails.
//!
//! A hardware codec can refuse to work, or take pictures and never give one back. Then OpenH264
//! takes over, and the hardware gets a few more chances later: it is often only busy for a moment,
//! while the camera or another app starts.
//!
//! A decoder that stops is a frozen picture, until it is found out and the peer has sent a
//! keyframe. So hardware decodes on the side first, while OpenH264 shows the pictures, and it has
//! to prove itself before it takes over. What went wrong is remembered for the calls after this.

#[cfg(any(target_os = "android", target_vendor = "apple"))]
use std::sync::LazyLock;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::codec::{EncodedVideoFrame, RawVideoFrame, VideoDecoder, VideoEncoder};
use super::i420_downscale_max_edge;

/// Largest side of a picture that OpenH264 has to encode on a phone.
const SOFTWARE_MAX_EDGE: u32 = 640;
/// How long the hardware is left alone after each failure. After the last one the encoder stays
/// off for the rest of the call, and the decoder for [`DECODER_REST`] each time.
const TRY_AGAIN: [Duration; 3] =
    [Duration::from_secs(5), Duration::from_secs(20), Duration::from_secs(60)];
const DECODER_REST: Duration = Duration::from_secs(3_600);

/// Pictures that went in without one coming out, and for how long, until a codec counts as stuck.
struct Stuck {
    pictures: u32,
    after: Duration,
}
const ENCODER_STUCK: Stuck = Stuck { pictures: 10, after: Duration::from_secs(2) };
/// A working decoder never holds this many back: it would show the peer half a second late.
const DECODER_STUCK: Stuck = Stuck { pictures: 8, after: Duration::from_millis(500) };
/// Pictures a hardware decoder has to give back on the side before it takes over.
const PROOF: u32 = 30;

type Make<T> = Box<dyn Fn() -> Box<T> + Send>;

/// What the hardware did so far, and when it gets its next chance.
#[derive(Default)]
struct Past {
    failures: usize,
    again_at: Option<Instant>,
}

/// The decoder's past is kept while the app runs.
#[cfg(any(target_os = "android", target_vendor = "apple"))]
static DECODER_PAST: LazyLock<Arc<Mutex<Past>>> = LazyLock::new(Arc::default);

struct Hardware<T: ?Sized> {
    make: Make<T>,
    codec: Option<Box<T>>,
    past: Arc<Mutex<Past>>,
    stuck: Stuck,
    /// The wait after each failure that [`TRY_AGAIN`] has none for.
    rest: Option<Duration>,
    /// Pictures that went in since the last one came out, and when the first of them did.
    unanswered: u32,
    unanswered_since: Instant,
}

impl<T: ?Sized> Hardware<T> {
    fn new(make: Make<T>, past: Arc<Mutex<Past>>, stuck: Stuck, rest: Option<Duration>) -> Self {
        let fresh = past.lock().unwrap_or_else(|e| e.into_inner()).failures == 0;
        Self {
            codec: fresh.then(&make),
            make,
            past,
            stuck,
            rest,
            unanswered: 0,
            unanswered_since: Instant::now(),
        }
    }

    /// Give the hardware its next chance, when that is due. True when it was off until now.
    fn try_again(&mut self, now: Instant) -> bool {
        let again_at = self.past.lock().unwrap_or_else(|e| e.into_inner()).again_at;
        if self.codec.is_some() || again_at.is_none_or(|at| now < at) {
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
        if self.unanswered >= self.stuck.pictures && waited >= self.stuck.after {
            return Err("the video hardware gives nothing back".into());
        }
        Ok(())
    }

    fn fail(&mut self, error: &str, now: Instant) {
        crate::p2p::native_log::warn("call_video", format!("{error}; using OpenH264"));
        self.codec = None;
        let mut past = self.past.lock().unwrap_or_else(|e| e.into_inner());
        let wait = TRY_AGAIN.get(past.failures).copied().or(self.rest);
        past.again_at = wait.map(|wait| now + wait);
        past.failures += 1;
    }
}

pub struct RecoveringEncoder {
    hardware: Hardware<dyn VideoEncoder>,
    software: Box<dyn VideoEncoder>,
    rate: Option<(u32, u32)>,
}

impl RecoveringEncoder {
    pub fn new(make: Make<dyn VideoEncoder>, software: Box<dyn VideoEncoder>) -> Self {
        let hardware = Hardware::new(make, Arc::default(), ENCODER_STUCK, None);
        Self { hardware, software, rate: None }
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
    /// Pictures the hardware gave back on the side. It takes over after [`PROOF`] of them.
    proven: u32,
    /// The hardware has had its first keyframe.
    started: bool,
    /// OpenH264 could not decode the last picture, so the hardware's are shown already.
    software_fails: bool,
}

impl RecoveringDecoder {
    #[cfg(any(target_os = "android", target_vendor = "apple"))]
    pub fn new(make: Make<dyn VideoDecoder>, software: Box<dyn VideoDecoder>) -> Self {
        Self::with_past(make, software, Arc::clone(&DECODER_PAST))
    }

    fn with_past(
        make: Make<dyn VideoDecoder>,
        software: Box<dyn VideoDecoder>,
        past: Arc<Mutex<Past>>,
    ) -> Self {
        let hardware = Hardware::new(make, past, DECODER_STUCK, Some(DECODER_REST));
        Self { hardware, software, polled: false, proven: 0, started: false, software_fails: false }
    }

    fn decode_at(
        &mut self,
        frame: &EncodedVideoFrame,
        now: Instant,
    ) -> Result<Option<RawVideoFrame>, String> {
        // A decoder can only start with a keyframe.
        if frame.keyframe && self.hardware.try_again(now) {
            self.proven = 0;
        }
        let shows = self.proven >= PROOF;
        let mut on_the_side = None;
        if let Some(hardware) = &mut self.hardware.codec
            && (frame.keyframe || self.started)
        {
            self.started = true;
            let polled = std::mem::take(&mut self.polled);
            let decoded = hardware.decode(frame).and_then(|picture| {
                let came_out = polled || picture.is_some();
                self.proven += u32::from(came_out && !shows);
                self.hardware.note(came_out, now).map(|()| picture)
            });
            match decoded {
                Ok(picture) if shows => return Ok(picture),
                Ok(picture) => on_the_side = picture,
                Err(e) => self.stop_hardware(&e, now),
            }
            if shows && !frame.keyframe {
                return Err("waiting for a keyframe".into());
            }
        }
        let decoded = self.software.decode(frame);
        self.software_fails = decoded.is_err();
        if decoded.is_err() && on_the_side.is_some() { Ok(on_the_side) } else { decoded }
    }

    fn stop_hardware(&mut self, error: &str, now: Instant) {
        self.hardware.fail(error, now);
        self.proven = 0;
        self.started = false;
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
        let shows = self.proven >= PROOF;
        match hardware.poll() {
            Ok(picture) => {
                self.polled |= picture.is_some();
                Ok(picture.filter(|_| shows || self.software_fails))
            }
            Err(e) => {
                self.stop_hardware(&e, Instant::now());
                if shows { Err(e) } else { Ok(None) }
            }
        }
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
        assert_eq!(e.hardware.past.lock().unwrap().failures, 1 + TRY_AGAIN.len());
    }

    #[test]
    fn an_encoder_that_gives_nothing_back_is_replaced() {
        let state = Arc::new(AtomicU8::new(SILENT));
        let mut e = encoder(&state, &Arc::default());
        let start = Instant::now();
        let first = (0..300).find(|i| coded(&mut e, start + Duration::from_millis(33 * i)).is_some());
        assert!(first.is_some_and(|i| (60..=62).contains(&i)), "{first:?}");
    }

    struct Decoder {
        d: RecoveringDecoder,
        state: Arc<AtomicU8>,
        software: Arc<AtomicU8>,
        start: Instant,
    }

    impl Decoder {
        fn new(state: u8, past: &Arc<Mutex<Past>>, start: Instant) -> Self {
            let state = Arc::new(AtomicU8::new(state));
            let hardware = Arc::clone(&state);
            let software = Arc::default();
            let d = RecoveringDecoder::with_past(
                Box::new(move || Box::new(fake(HARDWARE, &hardware, &Arc::default()))),
                Box::new(fake(SOFTWARE, &software, &Arc::default())),
                Arc::clone(past),
            );
            Self { d, state, software, start }
        }

        /// Who decoded the picture that came `at` ms.
        fn at(&mut self, keyframe: bool, at: u64) -> Result<Option<u8>, String> {
            let frame = EncodedVideoFrame { keyframe, data: vec![1] };
            let now = self.start + Duration::from_millis(at);
            self.d.decode_at(&frame, now).map(|p| p.map(|p| p.data[0]))
        }

        /// A keyframe `at` ms and pictures after it until the hardware shows one.
        fn takes_over(&mut self, at: u64) -> Option<u64> {
            assert_eq!(self.at(true, at), Ok(Some(SOFTWARE)));
            (1..200).find(|i| self.at(false, at + 33 * i).unwrap() == Some(HARDWARE))
        }
    }

    #[test]
    fn a_hardware_decoder_shows_pictures_when_it_has_proven_itself() {
        let mut d = Decoder::new(WORKS, &Arc::default(), Instant::now());
        assert_eq!(d.takes_over(0), Some(u64::from(PROOF)));
    }

    #[test]
    fn what_openh264_cannot_decode_is_shown_from_the_hardware_at_once() {
        let mut d = Decoder::new(WORKS, &Arc::default(), Instant::now());
        assert_eq!(d.at(true, 0), Ok(Some(SOFTWARE)));
        d.software.store(FAILS, SeqCst);
        assert_eq!(d.at(false, 33), Ok(Some(HARDWARE)));
        d.state.store(SILENT, SeqCst);
        assert!(d.at(false, 66).is_err());
    }

    #[test]
    fn a_hardware_decoder_that_fails_on_the_side_is_never_seen() {
        let past = Arc::default();
        for state in [SILENT, FAILS] {
            let mut d = Decoder::new(state, &past, Instant::now());
            for i in 0..3_000 {
                assert_eq!(d.at(i % 60 == 0, 33 * i), Ok(Some(SOFTWARE)), "{state} {i}");
            }
        }
    }

    #[test]
    fn a_stuck_decoder_is_replaced_from_the_next_keyframe() {
        let mut d = Decoder::new(WORKS, &Arc::default(), Instant::now());
        assert!(d.takes_over(0).is_some());
        d.state.store(SILENT, SeqCst);
        // Nothing comes while the network is away: that is not the decoder's fault.
        assert_eq!(d.at(false, 5_000), Ok(None));
        let failed = (1..100).find(|i| d.at(false, 5_000 + 33 * i).is_err());
        assert!(failed.is_some_and(|i| (15..=17).contains(&i)), "{failed:?}");
        assert_eq!(d.at(true, 9_000), Ok(Some(SOFTWARE)));
        d.state.store(WORKS, SeqCst);
        assert_eq!(d.at(false, 30_000), Ok(Some(SOFTWARE)));
        assert_eq!(d.takes_over(30_100), Some(u64::from(PROOF)));
    }

    #[test]
    fn the_next_call_knows_that_the_hardware_decoder_failed() {
        let (past, start) = (Arc::default(), Instant::now());
        let mut first = Decoder::new(SILENT, &past, start);
        for i in 0..6_000 {
            assert_eq!(first.at(true, 33 * i), Ok(Some(SOFTWARE)));
        }
        let failures = past.lock().unwrap().failures;
        assert_eq!(failures, 1 + TRY_AGAIN.len());
        let mut second = Decoder::new(WORKS, &past, start);
        assert!(second.d.hardware.codec.is_none());
        assert_eq!(second.takes_over(300_000), None);
        assert_eq!(second.takes_over(300_000 + 3_600_000), Some(u64::from(PROOF)));
    }
}
