//! What pitches a call's sound holds at the moment, for [`super::nearness`].

use std::f32::consts::PI;

use super::SAMPLE_RATE_HZ;
use super::nearness::{Loudness, RANGES};

const DECIMATE: usize = 3;
const WINDOW: usize = 1024;
const BIN_HZ: f32 = SAMPLE_RATE_HZ as f32 / (DECIMATE * WINDOW) as f32;
/// Tones are looked for from 250 to 7500 Hz.
const TONE_BINS: std::ops::Range<usize> = 16..480;
/// A tone fills three bins on each side of its own.
const TONE_WIDTH: usize = 3;
const FILTER: usize = 48;
/// Quietest tone that matters: -50 dB of what a sine at full scale gives here.
const QUIETEST: f32 = (WINDOW * WINDOW) as f32 * 1.5 / 16.0 * 1e-5;
/// Power of a pitch range that counts as silence.
const SILENCE: f32 = (WINDOW * WINDOW) as f32 * 1e-8;

/// Spectrum of the last 64 ms.
pub(super) struct Spectrum {
    /// Low-pass for the lower sample rate of the analysis.
    filter: Vec<f32>,
    input: Vec<f32>,
    ring: Vec<f32>,
    window: Vec<f32>,
    turns: Vec<(f32, f32)>,
    re: Vec<f32>,
    im: Vec<f32>,
    power: Vec<f32>,
}

impl Spectrum {
    pub(super) fn new() -> Self {
        let cutoff = 7_400.0 / SAMPLE_RATE_HZ as f32;
        let mut filter: Vec<f32> = (0..FILTER)
            .map(|i| {
                let x = i as f32 - (FILTER - 1) as f32 / 2.0;
                let hamming = 0.54 - 0.46 * (2.0 * PI * i as f32 / (FILTER - 1) as f32).cos();
                (2.0 * PI * cutoff * x).sin() / x * hamming
            })
            .collect();
        let sum: f32 = filter.iter().sum();
        filter.iter_mut().for_each(|t| *t /= sum);
        let turn = |i: usize| 2.0 * PI * i as f32 / WINDOW as f32;
        Self {
            filter,
            input: vec![0.0; FILTER - 1],
            ring: vec![0.0; WINDOW],
            window: (0..WINDOW).map(|i| 0.5 - 0.5 * turn(i).cos()).collect(),
            turns: (0..WINDOW / 2).map(|i| (-turn(i)).sin_cos()).collect(),
            re: vec![0.0; WINDOW],
            im: vec![0.0; WINDOW],
            power: vec![0.0; WINDOW / 2],
        }
    }

    pub(super) fn push(&mut self, pcm: &[i16]) {
        self.input
            .extend(pcm.iter().map(|s| f32::from(*s) / 32_768.0));
        self.ring.drain(..pcm.len() / DECIMATE);
        for at in (0..pcm.len()).step_by(DECIMATE) {
            let taps = self.input[at..at + FILTER].iter().zip(&self.filter);
            self.ring.push(taps.map(|(x, t)| x * t).sum());
        }
        self.input.drain(..pcm.len());
        for (re, (x, w)) in self.re.iter_mut().zip(self.ring.iter().zip(&self.window)) {
            *re = x * w;
        }
        self.im.fill(0.0);
        self.transform();
        for (p, (re, im)) in self.power.iter_mut().zip(self.re.iter().zip(&self.im)) {
            *p = re * re + im * im;
        }
    }

    /// Fourier transform of `re` and `im`, in place.
    fn transform(&mut self) {
        let (re, im) = (&mut self.re, &mut self.im);
        let bits = WINDOW.trailing_zeros();
        for i in 0..WINDOW {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut half = 1;
        while half < WINDOW {
            for start in (0..WINDOW).step_by(2 * half) {
                for k in 0..half {
                    let (sin, cos) = self.turns[k * (WINDOW / 2 / half)];
                    let (i, j) = (start + k, start + k + half);
                    let (a, b) = (re[j] * cos - im[j] * sin, re[j] * sin + im[j] * cos);
                    (re[j], im[j]) = (re[i] - a, im[i] - b);
                    re[i] += a;
                    im[i] += b;
                }
            }
            half *= 2;
        }
    }

    /// One tone makes up most of the sound.
    pub(super) fn is_tone(&self) -> bool {
        let Some(bin) = TONE_BINS.max_by(|a, b| self.power[*a].total_cmp(&self.power[*b])) else {
            return false;
        };
        let tone: f32 = self.power[bin - TONE_WIDTH..=bin + TONE_WIDTH].iter().sum();
        // Hum and rumble below 60 Hz do not count. Voices hold a pitch below 400 Hz now and then.
        let all: f32 = self.power[4..].iter().sum();
        let part = if (bin as f32) * BIN_HZ < 400.0 { 0.7 } else { 0.5 };
        tone > QUIETEST && tone >= part * all
    }

    /// Loudness of each pitch range. Hiss below -80 dB counts as silence.
    pub(super) fn ranges(&self) -> Loudness {
        std::array::from_fn(|r| {
            let edge = |r: usize| {
                let hz = 300.0 * (3_400.0f32 / 300.0).powf(r as f32 / RANGES as f32);
                (hz / BIN_HZ).round() as usize
            };
            let (from, to) = (edge(r), edge(r + 1));
            let power: f32 = self.power[from..to.max(from + 1)].iter().sum();
            (power + SILENCE).ln()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_media::FRAME_SAMPLES;

    fn after(sound: impl Fn(f32) -> f32) -> Spectrum {
        let mut spectrum = Spectrum::new();
        for frame in 0..10 {
            let pcm: Vec<i16> = (0..FRAME_SAMPLES)
                .map(|i| sound((frame * FRAME_SAMPLES + i) as f32 / SAMPLE_RATE_HZ as f32) as i16)
                .collect();
            spectrum.push(&pcm);
        }
        spectrum
    }

    fn sine(hz: f32, t: f32) -> f32 {
        3000.0 * (2.0 * PI * hz * t).sin()
    }

    #[test]
    fn a_tone_is_found_in_its_range() {
        let spectrum = after(|t| sine(1000.0, t));
        assert!(spectrum.is_tone());
        let ranges = spectrum.ranges();
        let loudest = (0..RANGES).max_by(|a, b| ranges[*a].total_cmp(&ranges[*b])).unwrap();
        // 300 Hz times 11.3 to the power of 9.9 / 20.
        assert!((9..=10).contains(&loudest), "{loudest}");
    }

    #[test]
    fn voices_and_silence_are_no_tone() {
        assert!(!after(|t| (1..20).map(|h| sine(140.0 * h as f32, t)).sum::<f32>() / 6.0).is_tone());
        assert!(!after(|_| 0.0).is_tone());
    }
}
