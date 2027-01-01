//! Voice receive buffer. [`NetEq`] (a Rust port of WebRTC's) orders packets, conceals lost ones,
//! and adapts the delay to the network: it grows when packets arrive unevenly and shrinks again,
//! by playing speech slightly faster, once they arrive evenly. After a pause [`CatchUp`] hurries.

use std::sync::Arc;

use neteq::api::audio_decoder::{AudioDecoder, AudioDecoderFactory, SpeechType};
use neteq::api::clock::Clock;
use neteq::{AudioFrame, Config, NetEq, NetEqError, RtpHeader, RtpPacketInfo, SdpAudioFormat};

use super::catch_up::CatchUp;
use super::{AudioCodec, FRAME_SAMPLES, MediaFrame, SAMPLE_RATE_HZ};

/// Makes the decoder, and a fresh one whenever the stream restarts.
pub type DecoderFactory = Arc<dyn Fn() -> Result<Box<dyn AudioCodec>, String> + Send + Sync>;

const PAYLOAD_TYPE: u8 = 111;
/// 1 s of voice. A longer burst after a stall is flushed, so the call returns to live speech.
const MAX_PACKETS: usize = 50;
/// The most that is held back on purpose. People who hear each other later than that talk over each
/// other, which is worse than a gap whenever the network pauses for longer.
const MAX_DELAY_MS: i32 = 300;
/// NetEq hands out 10 ms at a time.
const CHUNK: usize = FRAME_SAMPLES / 2;
/// A counter this far ahead comes from a new sender ([`super::first_counter`]), not from losses.
const NEW_SENDER: u64 = 1 << 31;
/// Frames of a new sender that may arrive after a later one.
const REORDER_ROOM: u64 = 8;

pub struct VoiceReceiver {
    neteq: NetEq,
    clock: Arc<dyn Clock>,
    seen: SeenWindow,
    /// Taken from the peer's counters to get the numbers NetEq and `seen` work with.
    shift: u64,
    chunk: AudioFrame,
}

impl VoiceReceiver {
    pub fn new(decoder: DecoderFactory, clock: Arc<dyn Clock>) -> Result<Self, String> {
        let config = Config {
            sample_rate_hz: SAMPLE_RATE_HZ as i32,
            max_packets_in_buffer: MAX_PACKETS,
            max_delay_ms: MAX_DELAY_MS,
            ..Config::default()
        };
        let for_controller = config.clone();
        let mut neteq = NetEq::builder(config)
            .controller_factory(Box::new(move |controller| {
                Box::new(CatchUp::new(&for_controller, controller))
            }))
            .clock(Arc::clone(&clock))
            .decoder_factory(Arc::new(CodecFactory(decoder)))
            .build();
        let format = SdpAudioFormat::new("voice", SAMPLE_RATE_HZ as i32, 1);
        if !neteq.register_payload_type(i32::from(PAYLOAD_TYPE), &format)
            || !neteq.create_decoder(i32::from(PAYLOAD_TYPE))
        {
            return Err("voice decoder could not be created".to_string());
        }
        Ok(Self {
            neteq,
            clock,
            seen: SeenWindow::default(),
            shift: 0,
            chunk: AudioFrame::new(),
        })
    }

    /// Take in one received frame. Copies of a frame already taken in are ignored: the direct path
    /// sends every packet twice, and counting the second one would make the network look slow.
    pub fn push(&mut self, frame: &MediaFrame) -> Result<(), NetEqError> {
        let Some(number) = self.number(frame.seq).filter(|&n| self.seen.insert(n)) else {
            return Ok(());
        };
        let header = RtpHeader {
            marker_bit: false,
            payload_type: PAYLOAD_TYPE,
            sequence_number: number as u16,
            timestamp: (number as u32).wrapping_mul(FRAME_SAMPLES as u32),
            ssrc: 1,
        };
        let info = RtpPacketInfo::new(&header, Some(self.clock.current_time_us()));
        self.neteq.insert_packet(&header, &frame.payload, info)
    }

    /// The frame's place in the voice stream. NetEq keeps 16 bits of it and would take a new sender's
    /// frames for old ones, so they go on from the last. `None`: from an earlier sender.
    fn number(&mut self, counter: u64) -> Option<u64> {
        let newest = self.seen.newest;
        if newest.is_none_or(|n| counter.saturating_sub(n + self.shift) >= NEW_SENDER) {
            self.shift = counter.saturating_sub(newest.unwrap_or(0) + REORDER_ROOM);
        }
        counter.checked_sub(self.shift)
    }

    /// The next 20 ms for the speaker.
    pub fn pop(&mut self, out: &mut Vec<i16>) {
        out.clear();
        for _ in 0..FRAME_SAMPLES / CHUNK {
            let end = out.len() + CHUNK;
            if self.neteq.get_audio(&mut self.chunk, None).is_ok() {
                out.extend(self.chunk.data().iter().take(CHUNK));
            }
            out.resize(end, 0);
        }
    }

    /// How the voice stream has arrived and played since the start, for the log.
    pub fn report(&self) -> String {
        let stats = self.neteq.lifetime_statistics();
        let per_ms = u64::from(SAMPLE_RATE_HZ) / 1000;
        format!(
            "voice in: {} frames, {} missing, {} came twice, buffer_ms={} target_ms={} concealed_ms={} concealed_times={} breaks={}",
            self.seen.frames,
            self.seen.missing(),
            self.seen.repeats,
            self.neteq.operations_and_state().current_buffer_size_ms,
            self.neteq.target_delay_ms(),
            stats.concealed_samples / per_ms,
            stats.concealment_events,
            stats.interruption_count,
        )
    }

    pub fn clear(&mut self) {
        self.neteq.flush_buffers();
        self.seen = SeenWindow::default();
    }

    /// Voice received but not played yet.
    #[cfg(test)]
    fn buffered_ms(&self) -> u64 {
        self.neteq.operations_and_state().current_buffer_size_ms
    }
}

/// Which of the latest 128 sequence numbers have arrived, and counts over the whole stream.
#[derive(Default)]
struct SeenWindow {
    newest: Option<u64>,
    /// Bit `n` stands for `newest - n`.
    bits: u128,
    oldest: u64,
    /// Different sequence numbers that arrived.
    frames: u64,
    /// Arrivals of a number that was already there.
    repeats: u64,
}

impl SeenWindow {
    /// False when `seq` arrived before, or is too old to tell.
    fn insert(&mut self, seq: u64) -> bool {
        let new = self.mark(seq);
        if new {
            self.oldest = if self.frames == 0 {
                seq
            } else {
                self.oldest.min(seq)
            };
            self.frames += 1;
        } else {
            self.repeats += 1;
        }
        new
    }

    /// Numbers between the oldest and the newest that never arrived.
    fn missing(&self) -> u64 {
        self.newest.map_or(0, |newest| {
            (newest - self.oldest)
                .saturating_add(1)
                .saturating_sub(self.frames)
        })
    }

    fn mark(&mut self, seq: u64) -> bool {
        let Some(newest) = self.newest else {
            self.newest = Some(seq);
            self.bits = 1;
            return true;
        };
        if seq > newest {
            let shift = u32::try_from(seq - newest).unwrap_or(u32::MAX);
            self.bits = self.bits.checked_shl(shift).unwrap_or(0) | 1;
            self.newest = Some(seq);
            return true;
        }
        let age = newest - seq;
        if age >= u64::from(u128::BITS) || self.bits & (1 << age) != 0 {
            return false;
        }
        self.bits |= 1 << age;
        true
    }
}

struct CodecFactory(DecoderFactory);

impl AudioDecoderFactory for CodecFactory {
    fn make_decoder(&self, _format: &SdpAudioFormat) -> Option<Box<dyn AudioDecoder>> {
        let codec = (self.0)().ok()?;
        Some(Box::new(CodecDecoder {
            codec,
            make: Arc::clone(&self.0),
            pcm: Vec::with_capacity(FRAME_SAMPLES),
        }))
    }
}

/// Lets NetEq drive an [`AudioCodec`].
struct CodecDecoder {
    codec: Box<dyn AudioCodec>,
    make: DecoderFactory,
    pcm: Vec<i16>,
}

impl AudioDecoder for CodecDecoder {
    fn decode_internal(
        &mut self,
        encoded: &[u8],
        _sample_rate_hz: i32,
        decoded: &mut [i16],
        speech_type: &mut SpeechType,
    ) -> i32 {
        *speech_type = SpeechType::Speech;
        if self.codec.decode(encoded, &mut self.pcm).is_err() {
            return -1;
        }
        let Some(out) = decoded.get_mut(..self.pcm.len()) else {
            return -1;
        };
        out.copy_from_slice(&self.pcm);
        self.pcm.len() as i32
    }

    fn reset(&mut self) {
        if let Ok(codec) = (self.make)() {
            self.codec = codec;
        }
    }

    fn packet_duration(&self, _encoded: &[u8]) -> i32 {
        FRAME_SAMPLES as i32
    }

    fn sample_rate_hz(&self) -> i32 {
        SAMPLE_RATE_HZ as i32
    }

    fn channels(&self) -> usize {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_media::NullCodec;
    use neteq::api::clock::SimulatedClock;

    const FRAME_MS: i64 = 20;

    struct Rig {
        rx: VoiceReceiver,
        clock: SimulatedClock,
        out: Vec<i16>,
    }

    impl Rig {
        fn new() -> Self {
            let clock = SimulatedClock::new(1_000_000);
            let decoder: DecoderFactory = Arc::new(|| Ok(Box::new(NullCodec)));
            let rx = VoiceReceiver::new(decoder, Arc::new(clock.clone())).unwrap();
            Self {
                rx,
                clock,
                out: Vec::new(),
            }
        }

        fn push(&mut self, seq: u64) {
            let payload = (0..FRAME_SAMPLES as u64)
                .flat_map(|i| {
                    let t = (seq * FRAME_SAMPLES as u64 + i) as f64 / f64::from(SAMPLE_RATE_HZ);
                    let v = (t * 220.0 * std::f64::consts::TAU).sin() * 8000.0;
                    (v as i16).to_le_bytes()
                })
                .collect();
            let frame = MediaFrame {
                seq,
                ts: 0,
                flags: 0,
                payload,
            };
            self.rx.push(&frame).unwrap();
        }

        /// Play one frame. True when it holds sound.
        fn tick(&mut self) -> bool {
            self.rx.pop(&mut self.out);
            self.clock.advance_time_ms(FRAME_MS);
            assert_eq!(self.out.len(), FRAME_SAMPLES);
            self.out.iter().any(|s| s.abs() > 4000)
        }

        /// `frames` ticks with one packet each, from `seq` on.
        fn steady(&mut self, seq: u64, frames: u64) {
            for s in seq..seq + frames {
                self.push(s);
                self.tick();
            }
        }
    }

    #[test]
    fn delay_shrinks_again_after_a_network_pause() {
        let mut rig = Rig::new();
        rig.steady(0, 250);
        let before = rig.rx.buffered_ms();
        // Nothing arrives for 300 ms, then all of it at once.
        for _ in 0..15 {
            rig.tick();
        }
        for seq in 250..265 {
            rig.push(seq);
        }
        let burst = rig.rx.buffered_ms();
        assert!(
            burst >= before + 200,
            "burst {burst} ms, before {before} ms"
        );
        rig.steady(265, 1000);
        let after = rig.rx.buffered_ms();
        assert!(after <= before + 40, "after {after} ms, before {before} ms");
    }

    #[test]
    fn the_voice_is_soon_back_to_now_after_a_long_pause() {
        let mut rig = Rig::new();
        rig.steady(0, 250);
        for _ in 0..40 {
            rig.tick();
        }
        for seq in 250..290 {
            rig.push(seq);
        }
        assert!(rig.rx.buffered_ms() >= 700);
        rig.steady(290, 100);
        let after = rig.rx.buffered_ms();
        // The limit, what is left to the usual way, and a frame.
        assert!(after <= MAX_DELAY_MS as u64 + 120, "after 2 s {after} ms");
    }

    #[test]
    fn pauses_again_and_again_do_not_make_the_call_late() {
        let mut rig = Rig::new();
        rig.steady(0, 250);
        let (mut seq, mut waiting) = (250, Vec::new());
        for _ in 0..10 {
            for _ in 0..40 {
                rig.tick();
            }
            for s in seq..seq + 40 {
                rig.push(s);
            }
            rig.steady(seq + 40, 400);
            seq += 440;
            waiting.push(rig.rx.buffered_ms());
        }
        assert!(waiting.iter().all(|ms| *ms <= MAX_DELAY_MS as u64 + 120), "{waiting:?}");
    }

    #[test]
    fn repeated_packets_do_not_add_delay() {
        let (mut once, mut twice) = (Rig::new(), Rig::new());
        once.steady(0, 500);
        for seq in 0..500 {
            if seq > 0 {
                twice.push(seq - 1);
            }
            twice.push(seq);
            twice.tick();
        }
        assert_eq!(once.rx.buffered_ms(), twice.rx.buffered_ms());
    }

    /// The direct path adds an older copy when it loses several packets in a row.
    #[test]
    fn an_older_copy_covers_groups_of_lost_packets() {
        const COPY_BACK: u64 = 5;
        let concealed_ms = |older_copy: bool| {
            let mut rig = Rig::new();
            for seq in COPY_BACK..3000 {
                // Four lost in a row, more than once a second.
                if seq % 62 >= 4 {
                    if older_copy {
                        rig.push(seq - COPY_BACK);
                    }
                    rig.push(seq - 1);
                    rig.push(seq);
                }
                rig.tick();
            }
            rig.rx.neteq.lifetime_statistics().concealed_samples
                / (u64::from(SAMPLE_RATE_HZ) / 1000)
        };
        let (with, without) = (concealed_ms(true), concealed_ms(false));
        assert!(with * 10 < without, "with {with} ms, without {without} ms");
    }

    #[test]
    fn a_lost_packet_is_concealed() {
        let mut rig = Rig::new();
        rig.steady(0, 50);
        for seq in 51..100 {
            rig.push(seq);
            assert!(rig.tick(), "silence near lost packet, seq {seq}");
        }
    }

    #[test]
    fn voice_returns_after_a_long_gap() {
        let mut rig = Rig::new();
        rig.steady(0, 50);
        for _ in 0..200 {
            rig.tick();
        }
        rig.steady(5_000, 50);
        assert!(rig.tick());
    }

    #[test]
    fn voice_goes_on_with_a_new_sender() {
        let mut rig = Rig::new();
        let first = 7 << 40;
        rig.steady(first, 500);
        let second = first + (1 << 32);
        // Its first two frames arrive in the wrong order.
        rig.push(second + 1);
        rig.push(second);
        rig.steady(second + 2, 50);
        assert!(rig.tick());
        assert_eq!(rig.rx.seen.frames, 552);
        assert!(rig.rx.seen.missing() < REORDER_ROOM);
        // The earlier sender's frames do not play again.
        for seq in first + 400..first + 500 {
            rig.push(seq);
        }
        assert_eq!(rig.rx.seen.frames, 552);
    }

    #[test]
    fn a_huge_burst_stays_bounded() {
        let mut rig = Rig::new();
        rig.steady(0, 50);
        for seq in 50..5_000 {
            rig.push(seq);
        }
        assert!(rig.rx.buffered_ms() <= MAX_PACKETS as u64 * FRAME_MS as u64 + 100);
        assert!((0..10).any(|_| rig.tick()));
    }

    #[test]
    fn far_apart_sequence_numbers_do_not_stop_the_voice() {
        let mut rig = Rig::new();
        rig.steady(0, 20);
        for i in 1..200u64 {
            rig.push(i * 10_000_000);
        }
        rig.steady(3_000_000_000, 60);
        assert!(rig.tick());
    }

    #[test]
    fn seen_window_counts_missing_and_repeated_numbers() {
        let mut seen = SeenWindow::default();
        assert_eq!(seen.missing(), 0);
        for seq in [11, 10, 11, 14, 13, 14] {
            seen.insert(seq);
        }
        assert_eq!((seen.frames, seen.repeats, seen.missing()), (4, 2, 1));
    }

    #[test]
    fn seen_window_accepts_each_number_once() {
        let mut seen = SeenWindow::default();
        assert!(seen.insert(5));
        assert!(!seen.insert(5));
        assert!(seen.insert(7));
        assert!(seen.insert(6));
        assert!(!seen.insert(6));
        assert!(seen.insert(7 + 127));
        assert!(!seen.insert(7));
        assert!(!seen.insert(6), "older than the window");
        assert!(seen.insert(u64::MAX));
        assert!(!seen.insert(7 + 127));
    }
}
