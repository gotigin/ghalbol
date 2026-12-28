//! Whether the two devices of a call can hear each other. Only listens, and changes no sound.
//!
//! A voice between two devices that are close together reaches this microphone directly, and once
//! more from the other device, one way through the network later. When they are far apart, nothing
//! that arrives was at this microphone before.

use std::collections::VecDeque;

use super::fourier::Fourier;
use super::{FRAME_MS, FRAME_SAMPLES, SAMPLE_RATE_HZ, log_audio_info};

const DECIMATE: usize = 6;
const RATE: usize = SAMPLE_RATE_HZ as usize / DECIMATE;
const FRAME: usize = FRAME_SAMPLES / DECIMATE;
const SIZE: usize = 16_384;
/// The way from the other microphone to here takes 40 to 680 ms.
const LAGS: std::ops::Range<usize> = RATE / 25..RATE * 17 / 25;
/// Newest part of the received sound that is looked for, 1.36 s.
const PIECE: usize = SIZE - RATE * 17 / 25;
/// Small speakers and microphones say little outside 300 to 3200 Hz.
const BINS: std::ops::Range<usize> = 300 * SIZE / RATE..3_200 * SIZE / RATE;
/// Frames between two looks.
const EVERY: usize = 1_000 / FRAME_MS as usize;
/// How far the match must stand out from the rest, by chance it is about 3.5.
const CLEAR: f32 = 12.0;
/// Matches this close show the same way.
const SAME_LAG: usize = RATE / 20;
/// So many of the same way, among the last looks, prove it.
const MATCHES: usize = 3;
const LOOKS: usize = 6;
/// Looks without any match, one after the other, that show that the devices are apart.
const MISSES: usize = 5;
/// The same once the devices were near: some looks fail there too.
const MISSES_NEAR: usize = 15;
/// Looks with nothing but one steady tone, one after the other, after which the devices may have
/// come together: such a tone can be the whistle itself.
const ONLY_TONES: usize = 4;
/// Quietest received sound that says something, -50 dB of full scale.
const QUIETEST: f32 = 1e-5;
/// Frames by which the two sounds may drift from each other.
const SLACK: usize = 5;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Nearness {
    /// Nobody has spoken long enough yet.
    Unknown,
    Near,
    Apart,
}

pub(super) struct NearnessCheck {
    nearness: Nearness,
    mic: Track,
    received: Track,
    /// Which of the latest received frames held one steady tone: they say nothing here.
    tones: VecDeque<bool>,
    fourier: Fourier,
    re: Vec<f32>,
    im: Vec<f32>,
    /// The second half of a look waits for the next frame, so no frame takes long.
    half_done: bool,
    since: usize,
    /// The lag of each of the last looks that matched.
    matches: VecDeque<Option<usize>>,
    misses: usize,
    only_tones: usize,
}

impl NearnessCheck {
    pub(super) fn new() -> Self {
        Self {
            nearness: Nearness::Unknown,
            mic: Track::new(),
            received: Track::new(),
            tones: VecDeque::new(),
            fourier: Fourier::new(SIZE),
            re: vec![0.0; SIZE],
            im: vec![0.0; SIZE],
            half_done: false,
            since: 0,
            matches: VecDeque::new(),
            misses: 0,
            only_tones: 0,
        }
    }

    pub(super) fn get(&self) -> Nearness {
        self.nearness
    }

    /// The next 20 ms of the microphone.
    pub(super) fn on_mic(&mut self, pcm: &[i16]) {
        if self.mic.frames < self.received.frames + SLACK {
            self.mic.push(pcm);
        }
    }

    /// The next 20 ms from the other device. `tone`: they are one clear tone.
    pub(super) fn on_received(&mut self, pcm: &[i16], tone: bool) {
        self.received.push(pcm);
        // The microphone pauses while it is opened again.
        while self.mic.frames + SLACK < self.received.frames {
            self.mic.push(&[0; FRAME_SAMPLES]);
        }
        if self.tones.len() == PIECE / FRAME {
            self.tones.pop_front();
        }
        self.tones.push_back(tone);
        self.since += 1;
        if self.half_done {
            self.half_done = false;
            self.finish_look();
        } else if self.since >= EVERY && self.received.sound.len() == SIZE {
            self.since = 0;
            self.half_done = self.start_look();
        }
    }

    /// Both spectra, and how they fit. False when there is nothing to compare.
    fn start_look(&mut self) -> bool {
        let start = SIZE - PIECE;
        let power = |t: &Track| t.sound.range(start..).map(|x| x * x).sum::<f32>() / PIECE as f32;
        if power(&self.received) < QUIETEST || power(&self.mic) == 0.0 {
            return false;
        }
        for (re, x) in self.re.iter_mut().zip(&self.mic.sound) {
            *re = *x;
        }
        for (i, (im, x)) in self.im.iter_mut().zip(&self.received.sound).enumerate() {
            let turn = i.saturating_sub(start) as f32 / PIECE as f32 * std::f32::consts::TAU;
            *im = x * (0.5 - 0.5 * turn.cos());
        }
        // Two real sounds share one transform.
        self.fourier.run(&mut self.re, &mut self.im);
        for k in BINS {
            let (r, i) = (self.re[k], self.im[k]);
            let (r2, i2) = (self.re[SIZE - k], self.im[SIZE - k]);
            let (mic_re, mic_im) = (r + r2, i - i2);
            let (got_re, got_im) = (i + i2, r2 - r);
            let re = mic_re * got_re + mic_im * got_im;
            let im = mic_re * got_im - mic_im * got_re;
            // Every pitch counts the same, so that a loud one does not decide alone.
            let size = (re * re + im * im).sqrt() + 1e-12;
            (self.re[k], self.im[k]) = (re / size, -im / size);
        }
        for part in [&mut self.re, &mut self.im] {
            part[..BINS.start].fill(0.0);
            part[BINS.end..].fill(0.0);
        }
        true
    }

    fn finish_look(&mut self) {
        self.fourier.run(&mut self.re, &mut self.im);
        let fit = |lag: usize| self.re[lag].powi(2) + self.im[lag].powi(2);
        let best = LAGS.max_by(|a, b| fit(*a).total_cmp(&fit(*b))).unwrap_or(0);
        let clear = (fit(best) / BINS.len() as f32).sqrt();
        let matched = (clear >= CLEAR).then_some(best);
        if self.matches.len() == LOOKS {
            self.matches.pop_front();
        }
        self.matches.push_back(matched);
        let tones = self.tones.iter().filter(|t| **t).count();
        self.only_tones = if tones * 2 > self.tones.len() {
            self.only_tones + 1
        } else {
            0
        };
        if matched.is_some() {
            self.misses = 0;
            let same = |lag: &&usize| lag.abs_diff(best) <= SAME_LAG;
            if self.matches.iter().flatten().filter(same).count() >= MATCHES {
                self.now(Nearness::Near, best);
            }
        } else if tones * 4 < self.tones.len() {
            self.misses += 1;
            let enough = match self.nearness {
                Nearness::Near => MISSES_NEAR,
                _ => MISSES,
            };
            if self.misses >= enough {
                self.now(Nearness::Apart, 0);
            }
        } else if self.nearness == Nearness::Apart && self.only_tones >= ONLY_TONES {
            self.now(Nearness::Unknown, 0);
        }
    }

    fn now(&mut self, nearness: Nearness, lag: usize) {
        if self.nearness != nearness {
            self.nearness = nearness;
            log_audio_info(match nearness {
                Nearness::Near => format!(
                    "the two devices hear each other, {} ms apart",
                    lag * 1_000 / RATE
                ),
                Nearness::Apart => "the two devices do not hear each other".to_string(),
                Nearness::Unknown => "the two devices may have come together".to_string(),
            });
        }
    }
}

/// The latest sound at [`RATE`].
struct Track {
    low_pass: [LowPass; 2],
    sound: VecDeque<f32>,
    frames: usize,
}

impl Track {
    fn new() -> Self {
        Self {
            low_pass: [LowPass::new(0.54), LowPass::new(1.31)],
            sound: VecDeque::from(vec![0.0; SIZE]),
            frames: 0,
        }
    }

    fn push(&mut self, pcm: &[i16]) {
        self.frames += 1;
        for (i, s) in pcm.iter().enumerate() {
            let x = f32::from(*s) / 32_768.0;
            let y = self.low_pass.iter_mut().fold(x, |x, f| f.step(x));
            if i % DECIMATE == 0 {
                self.sound.pop_front();
                self.sound.push_back(y);
            }
        }
    }
}

/// Second-order low-pass at 3300 Hz.
struct LowPass {
    b: f32,
    a: [f32; 2],
    z: [f32; 2],
}

impl LowPass {
    fn new(q: f32) -> Self {
        let (sin, cos) = (std::f32::consts::TAU * 3_300.0 / SAMPLE_RATE_HZ as f32).sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b: (1.0 - cos) / 2.0 / a0,
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    fn step(&mut self, x: f32) -> f32 {
        let y = self.b * x + self.z[0];
        self.z[0] = 2.0 * self.b * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b * x - self.a[1] * y;
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise that comes and goes, as speech does.
    fn talk(seconds: usize, seed: u32) -> Vec<i16> {
        let mut state = seed;
        (0..seconds * SAMPLE_RATE_HZ as usize)
            .map(|n| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = f32::from((state >> 16) as i16) / 32_768.0;
                let swell = (n as f32 / 9_000.0 + seed as f32).sin().max(0.0);
                (noise * swell * 6_000.0) as i16
            })
            .collect()
    }

    /// Feeds both sounds, `received` as late as the network makes it.
    fn listen(check: &mut NearnessCheck, mic: &[i16], received: &[i16], late: usize, tone: bool) {
        let silence = vec![0; late * FRAME_SAMPLES];
        let received: Vec<i16> = silence.iter().chain(received).copied().collect();
        for (m, r) in mic
            .chunks_exact(FRAME_SAMPLES)
            .zip(received.chunks_exact(FRAME_SAMPLES))
        {
            check.on_mic(m);
            check.on_received(r, tone);
        }
    }

    #[test]
    fn a_voice_that_reaches_both_microphones_shows_that_they_are_near() {
        for late in [4, 11, 30] {
            let voice = talk(10, 7);
            let quieter: Vec<i16> = voice.iter().map(|s| s / 4).collect();
            let mut check = NearnessCheck::new();
            listen(&mut check, &quieter, &voice, late, false);
            assert_eq!(check.get(), Nearness::Near, "{late} frames late");
        }
    }

    #[test]
    fn other_voices_show_that_the_devices_are_apart() {
        let mut check = NearnessCheck::new();
        listen(&mut check, &talk(12, 7), &talk(12, 8), 11, false);
        assert_eq!(check.get(), Nearness::Apart);
    }

    #[test]
    fn our_own_speaker_in_the_microphone_is_no_sign() {
        let voice = talk(12, 7);
        // The echo comes after the sound was received, never before.
        let echo: Vec<i16> = [vec![0; 3 * FRAME_SAMPLES], voice.clone()].concat();
        let mut check = NearnessCheck::new();
        listen(&mut check, &echo, &voice, 0, false);
        assert_eq!(check.get(), Nearness::Apart);
    }

    #[test]
    fn a_long_tone_makes_it_unknown_again_and_silence_says_nothing() {
        let mut check = NearnessCheck::new();
        let silence = vec![0; 10 * SAMPLE_RATE_HZ as usize];
        listen(&mut check, &talk(10, 3), &silence, 0, false);
        assert_eq!(check.get(), Nearness::Unknown);
        listen(&mut check, &talk(12, 7), &talk(12, 8), 0, false);
        listen(&mut check, &talk(10, 3), &silence, 0, false);
        assert_eq!(check.get(), Nearness::Apart);
        listen(&mut check, &talk(8, 7), &talk(8, 9), 0, true);
        assert_eq!(check.get(), Nearness::Unknown);
    }
}
