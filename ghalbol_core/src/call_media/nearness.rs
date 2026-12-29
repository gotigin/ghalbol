//! Whether the two devices of a call can hear each other. Only listens, and changes no sound.
//!
//! What is heard near both devices reaches this microphone directly, and once more from the other
//! device, one way through the network later. When the other device hears our loudspeaker, what it
//! sends also repeats what it sent one lap ago. When they are far apart, neither happens.
//!
//! Rooms, microphones and noise reduction change a sound wave so much that the two do not match any
//! more. The rhythm in which each pitch range gets louder and quieter survives, so that is compared.

use std::collections::VecDeque;

use super::{FRAME_MS, log_audio_info};

const FRAMES_PER_S: usize = 1_000 / FRAME_MS as usize;
/// Pitch ranges from 300 to 3400 Hz: small speakers and microphones say little outside.
pub(super) const RANGES: usize = 20;
/// Loudness of each range in one frame, as a logarithm.
pub(super) type Loudness = [f32; RANGES];

/// Newest part of the received sound that is looked for.
const PIECE: usize = 3 * FRAMES_PER_S;
/// How much earlier it may have been heard, in frames: up to 1.5 s, for a network that pauses.
const LONGEST: usize = 75;
/// The way from the other microphone to here takes at least this long, and a whole lap.
const SHORTEST_WAY: usize = 2;
const SHORTEST_LAP: usize = 4;
const KEPT: usize = PIECE + LONGEST;
/// Loudness is compared with its mean over this many frames around.
const AROUND: usize = FRAMES_PER_S;
/// Frames between two looks.
const EVERY: usize = FRAMES_PER_S;
/// Least match, from 0 to 1. Voices that have nothing to do with each other reach about 0.25.
const CLEAR: f32 = 0.35;
/// How far it must stand out from other delays, so that a steady beat does not count.
const STANDS_OUT: f32 = 1.3;
/// Between now and the match, the share must once fall to this part of it. Slow music and long tones
/// match at all short delays.
const VALLEY: f32 = 0.7;
/// Matches this many frames apart show the same way. The delay changes during a call.
const SAME_WAY: usize = 6;
/// So many of the same way, among the last looks, prove it.
const MATCHES: usize = 2;
const LOOKS: usize = 5;
/// Looks without any match, one after the other, that show that the devices are apart.
const MISSES: usize = 5;
/// The same once the devices were near: some looks fail there too.
const MISSES_NEAR: usize = 15;
/// Looks with nothing but one steady tone, one after the other, after which the devices may have
/// come together: such a tone can be the whistle itself.
const ONLY_TONES: usize = 4;
/// Sound that varies less than this has no rhythm to compare.
const EVEN: f32 = 0.5;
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
    mic: VecDeque<Loudness>,
    received: VecDeque<Loudness>,
    /// Which of the latest received frames held one steady tone: they say nothing here.
    tones: VecDeque<bool>,
    /// How many frames the microphone is ahead of the received sound.
    ahead: isize,
    since: usize,
    /// The ways that matched in each of the last looks.
    matches: VecDeque<[Option<usize>; 2]>,
    misses: usize,
    only_tones: usize,
    /// Best match since the last report, and its delay in frames.
    best: (f32, usize),
}

impl NearnessCheck {
    pub(super) fn new() -> Self {
        Self {
            nearness: Nearness::Unknown,
            mic: VecDeque::new(),
            received: VecDeque::new(),
            tones: VecDeque::new(),
            ahead: 0,
            since: 0,
            matches: VecDeque::new(),
            misses: 0,
            only_tones: 0,
            best: (0.0, 0),
        }
    }

    #[cfg(test)]
    pub(super) fn near() -> Self {
        Self {
            nearness: Nearness::Near,
            ..Self::new()
        }
    }

    pub(super) fn get(&self) -> Nearness {
        self.nearness
    }

    /// The best match since the last call, for the log.
    pub(super) fn report(&mut self) -> String {
        let (share, lag) = std::mem::take(&mut self.best);
        format!(
            "{:?}, match={share:.2} delay_ms={}",
            self.nearness,
            lag * FRAME_MS as usize
        )
    }

    /// The next 20 ms of the microphone.
    pub(super) fn on_mic(&mut self, loudness: Loudness) {
        if self.ahead < SLACK as isize {
            self.ahead += 1;
            keep(&mut self.mic, loudness, KEPT);
        }
    }

    /// The next 20 ms from the other device. `tone`: they are one clear tone.
    pub(super) fn on_received(&mut self, loudness: Loudness, tone: bool) {
        keep(&mut self.received, loudness, KEPT);
        keep(&mut self.tones, tone, PIECE);
        self.ahead -= 1;
        // The microphone pauses while it is opened again.
        while self.ahead < -(SLACK as isize) {
            let last = self.mic.back().copied().unwrap_or_default();
            self.ahead += 1;
            keep(&mut self.mic, last, KEPT);
        }
        self.since += 1;
        if self.since >= EVERY && self.received.len() == KEPT && self.mic.len() == KEPT {
            self.since = 0;
            self.look();
        }
    }

    fn look(&mut self) {
        let received = rhythm(&self.received);
        let mic = rhythm(&self.mic);
        let varies = |frames: &[Loudness]| energy(frames) > EVEN * EVEN * (PIECE * RANGES) as f32;
        let tones = self.tones.iter().filter(|t| **t).count();
        self.only_tones = if tones * 2 > self.tones.len() {
            self.only_tones + 1
        } else {
            0
        };
        let piece = &received[LONGEST..];
        // A muted microphone is even too, and tells nothing.
        let says_something = varies(piece) && energy(&mic) > 0.0;
        let ways = if says_something {
            [(&mic, SHORTEST_WAY), (&received, SHORTEST_LAP)].map(|(earlier, shortest)| {
                let (share, lag, others, valley) = best_match(piece, earlier, shortest);
                if share > self.best.0 {
                    self.best = (share, lag);
                }
                let clear = share >= CLEAR && share >= STANDS_OUT * others;
                (clear && valley <= VALLEY * share).then_some(lag)
            })
        } else {
            [None; 2]
        };
        keep(&mut self.matches, ways, LOOKS);
        if ways.iter().any(Option::is_some) {
            self.misses = 0;
            let proven = ways.iter().flatten().copied().find(|way| {
                let same = |w: &usize| w.abs_diff(*way) <= SAME_WAY;
                let looks = self.matches.iter();
                looks.filter(|l| l.iter().flatten().any(same)).count() >= MATCHES
            });
            if let Some(lag) = proven {
                self.now(Nearness::Near, lag);
            }
        } else if says_something && tones * 4 < self.tones.len() {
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
                    lag * FRAME_MS as usize
                ),
                Nearness::Apart => "the two devices do not hear each other".to_string(),
                Nearness::Unknown => "the two devices may have come together".to_string(),
            });
        }
    }
}

fn keep<T>(all: &mut VecDeque<T>, new: T, most: usize) {
    if all.len() == most {
        all.pop_front();
    }
    all.push_back(new);
}

/// Changes of loudness only: without the usual loudness of each range, and without what all ranges
/// have in common.
fn rhythm(loudness: &VecDeque<Loudness>) -> Vec<Loudness> {
    let mut sums = vec![[0f32; RANGES]];
    for frame in loudness {
        let mut sum = sums[sums.len() - 1];
        sum.iter_mut().zip(frame).for_each(|(s, x)| *s += x);
        sums.push(sum);
    }
    let one = |(i, frame): (usize, &Loudness)| {
        let from = i.saturating_sub(AROUND / 2);
        let to = (i + AROUND / 2 + 1).min(loudness.len());
        let mean = |r: usize| (sums[to][r] - sums[from][r]) / (to - from) as f32;
        let mut out: Loudness = std::array::from_fn(|r| frame[r] - mean(r));
        let common = out.iter().sum::<f32>() / RANGES as f32;
        out.iter_mut().for_each(|x| *x -= common);
        out
    };
    loudness.iter().enumerate().map(one).collect()
}

fn energy(frames: &[Loudness]) -> f32 {
    frames.iter().flatten().map(|x| x * x).sum()
}

/// How well `piece`, the newest frames, matches `earlier` frames: the best share, how many frames
/// ago that was, the best share at clearly other times, and the least share since then.
fn best_match(piece: &[Loudness], earlier: &[Loudness], shortest: usize) -> (f32, usize, f32, f32) {
    let size = energy(piece);
    let share = |lag: usize| {
        let then = &earlier[LONGEST - lag..][..PIECE];
        let frames = piece.iter().zip(then);
        let both: f32 = frames
            .map(|(a, b)| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>())
            .sum();
        both / (size * energy(then) + 1e-3).sqrt()
    };
    let shares: Vec<f32> = (shortest..=LONGEST).map(share).collect();
    let best = (0..shares.len())
        .max_by(|a, b| shares[*a].total_cmp(&shares[*b]))
        .unwrap_or(0);
    let others = shares.iter().enumerate();
    let others = others.filter(|(i, _)| i.abs_diff(best) > FRAMES_PER_S / 5);
    let other = others.map(|(_, s)| *s).fold(0.0, f32::max);
    let valley = shares[..best].iter().copied().fold(f32::MAX, f32::min);
    (shares[best], best + shortest, other, valley)
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Each range gets louder and quieter by itself, a few times a second, as in speech.
    fn talk(seconds: usize, seed: u32) -> Vec<Loudness> {
        let mut state = seed;
        let mut level = [0f32; RANGES];
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f32::from((state >> 16) as i16) / 32_768.0
        };
        let mut frame = || {
            level.iter_mut().for_each(|x| *x = 0.8 * *x + 2.0 * next());
            level
        };
        (0..seconds * FRAMES_PER_S).map(|_| frame()).collect()
    }

    fn later(frames: usize, sound: &[Loudness]) -> Vec<Loudness> {
        let silence = std::iter::repeat_n([0.0; RANGES], frames);
        silence.chain(sound.iter().copied()).collect()
    }

    fn mix(a: &[Loudness], b: &[Loudness], part: f32) -> Vec<Loudness> {
        let frames = a.iter().zip(b);
        frames
            .map(|(a, b)| std::array::from_fn(|r| a[r] + part * b[r]))
            .collect()
    }

    fn listen(check: &mut NearnessCheck, mic: &[Loudness], received: &[Loudness], tone: bool) {
        for (m, r) in mic.iter().zip(received) {
            check.on_mic(*m);
            check.on_received(*r, tone);
        }
    }

    fn after(mic: &[Loudness], received: &[Loudness]) -> Nearness {
        let mut check = NearnessCheck::new();
        listen(&mut check, mic, received, false);
        check.get()
    }

    #[test]
    fn a_voice_that_reaches_both_microphones_shows_that_they_are_near() {
        let voice = talk(15, 7);
        // Each room and microphone adds something of its own.
        let mic = mix(&voice, &talk(15, 8), 0.7);
        for late in [4, 11, 30, 60] {
            let received = later(late, &mix(&voice, &talk(15, 9), 0.7));
            assert_eq!(after(&mic, &received), Nearness::Near, "{late} frames late");
        }
    }

    #[test]
    fn our_own_sound_that_comes_back_shows_that_they_are_near() {
        let mic = talk(15, 1);
        for lap in [10, 40] {
            let mut received = talk(15, 7);
            for i in lap..received.len() {
                let before = received[i - lap];
                for (x, b) in received[i].iter_mut().zip(before) {
                    *x += 0.7 * b;
                }
            }
            assert_eq!(after(&mic, &received), Nearness::Near, "{lap} frames a lap");
        }
    }

    #[test]
    fn other_voices_show_that_the_devices_are_apart() {
        for seed in 1..20 {
            let (mic, received) = (talk(15, seed), talk(15, seed + 100));
            assert_eq!(after(&mic, &received), Nearness::Apart, "seed {seed}");
        }
    }

    #[test]
    fn our_own_speaker_in_the_microphone_is_no_sign() {
        let voice = talk(15, 7);
        // The echo comes after the sound was received, never before.
        assert_eq!(after(&later(3, &voice), &voice), Nearness::Apart);
    }

    #[test]
    fn a_steady_beat_is_no_sign() {
        let bar = talk(1, 5);
        let music: Vec<Loudness> = bar[..25].iter().cycle().take(750).copied().collect();
        assert_ne!(after(&talk(15, 8), &music), Nearness::Near);
    }

    #[test]
    fn a_long_tone_makes_it_unknown_again_and_silence_says_nothing() {
        let mut check = NearnessCheck::new();
        let silence = vec![[0.0; RANGES]; 15 * FRAMES_PER_S];
        listen(&mut check, &talk(15, 3), &silence, false);
        assert_eq!(check.get(), Nearness::Unknown);
        listen(&mut check, &silence, &talk(15, 3), false);
        assert_eq!(check.get(), Nearness::Unknown, "the microphone is muted");
        listen(&mut check, &talk(15, 7), &talk(15, 8), false);
        listen(&mut check, &talk(15, 3), &silence, false);
        assert_eq!(check.get(), Nearness::Apart);
        listen(&mut check, &talk(8, 7), &silence, true);
        assert_eq!(check.get(), Nearness::Unknown);
    }
}
