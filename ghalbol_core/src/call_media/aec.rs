//! Microphone clean-up for call audio: echo cancellation, noise suppression, and even volume
//! (quiet voices are raised, never above the limiter). Sonora processes 10 ms frames. The call
//! engine uses 20 ms frames, so each frame is two chunks.

use std::panic::{AssertUnwindSafe, catch_unwind};

use sonora::config::{
    AdaptiveDigital, EchoCanceller, EchoCanceller3Config, GainController2, MaxProcessingRate, NoiseSuppression, Pipeline,
};
use sonora::{AudioProcessing, Config, StreamConfig};

use super::SAMPLE_RATE_HZ;

const CHUNK: usize = (SAMPLE_RATE_HZ as usize) / 100;

/// On a loudspeaker that is driven hard, echo counts as audible from this part of the usual level on. Its
/// distortion cannot be predicted and is louder than the canceller thinks. Less than this would also
/// silence a person who talks at the same time.
const AUDIBLE_ECHO_WHEN_LOUD: f32 = 0.6;

pub struct CallAec {
    loud: bool,
    apm: AudioProcessing,
    render: Vec<f32>,
    capture: Vec<f32>,
    render_out: Vec<f32>,
    capture_out: Vec<f32>,
    cleaned: Vec<i16>,
}

impl CallAec {
    pub fn new() -> Self {
        Self::with(false)
    }

    /// For a phone, whose loudspeaker gets the sound of `loudness.rs`.
    #[cfg(not(target_os = "ios"))]
    pub fn for_loud_speaker() -> Self {
        Self::with(true)
    }

    fn with(loud: bool) -> Self {
        Self {
            loud,
            apm: Self::canceller(loud),
            render: vec![0.0; CHUNK],
            capture: vec![0.0; CHUNK],
            render_out: vec![0.0; CHUNK],
            capture_out: vec![0.0; CHUNK],
            cleaned: Vec::new(),
        }
    }

    fn canceller(loud: bool) -> AudioProcessing {
        let stream = StreamConfig::new(SAMPLE_RATE_HZ, 1);
        let config = Config {
            pipeline: Pipeline {
                maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz,
                ..Pipeline::default()
            },
            echo_canceller: Some(EchoCanceller::default()),
            noise_suppression: Some(NoiseSuppression::default()),
            gain_controller2: Some(GainController2 {
                // The default gain (up to 50 dB) also raises the hiss while nobody speaks.
                adaptive_digital: Some(AdaptiveDigital {
                    initial_gain_db: 6.0,
                    max_gain_db: 24.0,
                    ..AdaptiveDigital::default()
                }),
                ..GainController2::default()
            }),
            ..Config::default()
        };
        let mut echo = EchoCanceller3Config::default();
        if loud {
            let usual = &mut echo.suppressor.normal_tuning;
            for mask in [&mut usual.mask_lf, &mut usual.mask_hf] {
                mask.enr_transparent *= AUDIBLE_ECHO_WHEN_LOUD;
                mask.enr_suppress *= AUDIBLE_ECHO_WHEN_LOUD;
            }
        }
        AudioProcessing::builder()
            .echo_canceller3_config(echo)
            .config(config)
            .capture_config(stream)
            .render_config(stream)
            .build()
    }

    /// Run one step of the canceller. If it panics, the call goes on with a new one: a moment of
    /// echo is better than a call without sound.
    fn guarded(&mut self, step: impl FnOnce(&mut Self) -> bool) -> bool {
        catch_unwind(AssertUnwindSafe(|| step(self))).unwrap_or_else(|_| {
            crate::p2p::native_log::error(
                "call_audio",
                "echo canceller failed, starting a new one",
            );
            self.apm = Self::canceller(self.loud);
            false
        })
    }

    /// Tell the canceller what the speaker just played.
    // Apple's voice unit cancels the echo of a call; only voice notes are cleaned here on an iPhone.
    #[cfg(any(not(target_os = "ios"), test))]
    pub fn observe_playout(&mut self, pcm: &[i16]) {
        self.chunks(pcm, true);
    }

    /// Remove speaker echo from the microphone frame. Returns the original
    /// samples when the frame is not a whole number of 10 ms chunks.
    pub fn clean_capture(&mut self, pcm: &[i16]) -> Vec<i16> {
        if pcm.is_empty() || !pcm.len().is_multiple_of(CHUNK) {
            return pcm.to_vec();
        }
        self.cleaned.clear();
        self.cleaned.reserve(pcm.len());
        self.chunks(pcm, false);
        std::mem::take(&mut self.cleaned)
    }

    fn chunks(&mut self, pcm: &[i16], render: bool) {
        for chunk in pcm.chunks_exact(CHUNK) {
            for (dst, sample) in self.capture.iter_mut().zip(chunk) {
                *dst = *sample as f32 / 32768.0;
            }
            if render {
                self.render.copy_from_slice(&self.capture);
                self.guarded(|s| {
                    s.apm
                        .process_render_f32(&[&s.render], &mut [&mut s.render_out])
                        .is_ok()
                });
            } else if self.guarded(|s| {
                s.apm
                    .process_capture_f32(&[&s.capture], &mut [&mut s.capture_out])
                    .is_ok()
            }) {
                for sample in &self.capture_out {
                    let scaled = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
                    self.cleaned.push(scaled);
                }
            } else {
                self.cleaned.extend_from_slice(chunk);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(pcm: &[i16]) -> f64 {
        if pcm.is_empty() {
            return 0.0;
        }
        let energy: f64 = pcm.iter().map(|s| (*s as f64) * (*s as f64)).sum();
        (energy / pcm.len() as f64).sqrt()
    }

    #[test]
    fn echo_of_the_speaker_is_reduced() {
        let mut aec = CallAec::new();
        let tone: Vec<i16> = (0..CHUNK * 2)
            .map(|i| ((i as f32 * 0.07).sin() * 12000.0) as i16)
            .collect();
        let silence = vec![0i16; tone.len()];
        let mut last = tone.clone();
        let mut previous = silence.clone();
        for _ in 0..200 {
            aec.observe_playout(&tone);
            last = aec.clean_capture(&previous);
            previous = tone.clone();
        }
        assert!(
            rms(&last) < rms(&tone) * 0.5,
            "echo rms {} stayed near speaker rms {}",
            rms(&last),
            rms(&tone)
        );
    }

    /// A jump in the speaker delay resets the adaptive filter. sonora 0.1 panicked there.
    #[test]
    fn delay_jumps_do_not_stop_the_canceller() {
        let mut aec = CallAec::new();
        let mut seed = 1u32;
        let mut played: Vec<Vec<i16>> = Vec::new();
        for i in 0..3_000usize {
            let frame: Vec<i16> = (0..CHUNK * 2)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((seed >> 16) as i16) / 4
                })
                .collect();
            aec.observe_playout(&frame);
            played.push(frame);
            let delay = [2, 9, 4, 12, 1][i / 600];
            let mic = played.get(i.wrapping_sub(delay)).unwrap_or(&played[0]);
            let echo: Vec<i16> = mic.iter().map(|s| s / 2).collect();
            assert_eq!(aec.clean_capture(&echo).len(), echo.len());
        }
    }

    #[test]
    fn a_panic_is_contained_and_sound_goes_on() {
        let mut aec = CallAec::new();
        assert!(!aec.guarded(|_| panic!("canceller bug")));
        let frame = vec![100i16; CHUNK * 2];
        aec.observe_playout(&frame);
        assert_eq!(aec.clean_capture(&frame).len(), frame.len());
    }

    fn noise(seed: &mut u32, level: i32) -> i16 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (((*seed >> 16) as i16 as i32 * level) / 32_768) as i16
    }

    #[test]
    fn steady_noise_is_reduced() {
        let mut aec = CallAec::new();
        let mut seed = 1;
        let (mut mic, mut out) = (Vec::new(), Vec::new());
        for _ in 0..500 {
            mic = (0..CHUNK * 2).map(|_| noise(&mut seed, 400)).collect();
            out = aec.clean_capture(&mic);
        }
        assert!(
            rms(&out) < rms(&mic) * 0.5,
            "{} of {}",
            rms(&out),
            rms(&mic)
        );
    }

    /// A voice-like sound: harmonics of a gliding pitch, in syllables.
    #[test]
    fn a_quiet_voice_is_raised() {
        let mut aec = CallAec::new();
        let (mut phase, mut mic_all, mut out_all) = (0.0f64, Vec::new(), Vec::new());
        for frame in 0..750usize {
            let mic: Vec<i16> = (0..CHUNK * 2)
                .map(|i| {
                    let t = (frame * CHUNK * 2 + i) as f64 / f64::from(SAMPLE_RATE_HZ);
                    let pitch = 130.0 + 25.0 * (t * 4.0).sin();
                    phase += std::f64::consts::TAU * pitch / f64::from(SAMPLE_RATE_HZ);
                    let syllable = (t * 3.0 * std::f64::consts::TAU).sin().max(0.0);
                    let sum: f64 = (1..=20)
                        .map(|h| (phase * f64::from(h)).sin() / f64::from(h))
                        .sum();
                    (sum * syllable * 150.0) as i16
                })
                .collect();
            let out = aec.clean_capture(&mic);
            if frame >= 500 {
                mic_all.extend(mic);
                out_all.extend(out);
            }
        }
        assert!(
            rms(&out_all) > rms(&mic_all) * 3.0,
            "{} from {}",
            rms(&out_all),
            rms(&mic_all)
        );
    }

    #[test]
    fn silence_stays_quiet() {
        let mut aec = CallAec::new();
        let zeros = vec![0i16; CHUNK * 2];
        aec.observe_playout(&zeros);
        let out = aec.clean_capture(&zeros);
        assert!(rms(&out) < 50.0);
    }
}
