//! A voice note on its way to the speaker: from any place, and faster without a higher voice.
//!
//! Faster means that pieces of 40 ms are laid over each other closer together than they were
//! spoken. Each piece is taken where it continues the sound before it best (WSOLA), so that the
//! waves of the voice stay whole.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use crate::call_media::SAMPLE_RATE_HZ;

/// Offered one after the other, in percent.
pub const SPEEDS: [u32; 3] = [100, 150, 200];

/// Half a piece, which is also how much comes out at a time: 20 ms.
const HALF: usize = SAMPLE_RATE_HZ as usize / 50;
/// How far from its place a piece may be taken: 10 ms, a whole wave of the lowest voices.
const REACH: usize = HALF / 2;
/// The best place is first looked for in steps, then exactly around it.
const STEP: usize = 6;

const NO_SEEK: usize = usize::MAX;

/// What the window and the sound share about the note that plays.
pub struct Playhead {
    at: AtomicUsize,
    seek: AtomicUsize,
    speed: AtomicU32,
    ended: AtomicBool,
}

impl Playhead {
    pub fn new(at: usize, speed: u32) -> Arc<Self> {
        Arc::new(Self {
            at: AtomicUsize::new(at),
            seek: AtomicUsize::new(NO_SEEK),
            speed: AtomicU32::new(speed),
            ended: AtomicBool::new(false),
        })
    }

    /// The sample that is heard now, or the one just asked for.
    pub fn at(&self) -> usize {
        match self.seek.load(Ordering::Acquire) {
            NO_SEEK => self.at.load(Ordering::Acquire),
            to => to,
        }
    }

    pub fn go_to(&self, sample: usize) {
        self.seek.store(sample.min(NO_SEEK - 1), Ordering::Release);
    }

    pub fn set_speed(&self, percent: u32) {
        self.speed.store(percent, Ordering::Release);
    }

    /// The last sample was handed out.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }
}

pub struct Player {
    pcm: Vec<i16>,
    head: Arc<Playhead>,
    /// Sample that continues what was handed out last.
    next: usize,
    /// Where the current piece should begin at this speed; `next` differs from it by the search.
    planned: f64,
    /// Handed out one after the other.
    ready: Vec<i16>,
    given: usize,
}

impl Player {
    pub fn new(pcm: Vec<i16>, head: Arc<Playhead>) -> Self {
        let next = head.at().min(pcm.len());
        Self { pcm, head, next, planned: next as f64, ready: Vec::with_capacity(HALF), given: 0 }
    }

    /// The next sample for the speaker; silence after the end.
    pub fn next_sample(&mut self) -> i16 {
        if self.given == self.ready.len() {
            self.fill();
        }
        let sample = self.ready.get(self.given).copied().unwrap_or(0);
        self.given += 1;
        sample
    }

    fn fill(&mut self) {
        self.ready.clear();
        self.given = 0;
        let to = self.head.seek.swap(NO_SEEK, Ordering::AcqRel);
        if to != NO_SEEK {
            self.next = to.min(self.pcm.len());
            self.planned = self.next as f64;
        }
        self.head.at.store(self.next, Ordering::Release);
        if self.next >= self.pcm.len() {
            self.head.ended.store(true, Ordering::Release);
            self.ready.resize(HALF, 0);
            return;
        }
        // Dragged back before the sound stopped.
        self.head.ended.store(false, Ordering::Release);
        let speed = self.head.speed.load(Ordering::Acquire);
        if speed <= 100 {
            let end = (self.next + HALF).min(self.pcm.len());
            self.ready.extend_from_slice(&self.pcm[self.next..end]);
            self.next = end;
            self.planned = end as f64;
            return;
        }
        // The new piece fades in over the continuation of the last one, and is itself continued
        // from its second half.
        let step = HALF as f64 * (f64::from(speed) / 100.0 - 1.0);
        let wanted = (self.planned + step) as usize;
        let from = self.best_start(wanted);
        for i in 0..HALF {
            let new = (i as f32 + 0.5) / HALF as f32;
            let mixed = self.sample(self.next + i) as f32 * (1.0 - new) + self.sample(from + i) as f32 * new;
            self.ready.push(mixed as i16);
        }
        self.planned += step + HALF as f64;
        self.next = from + HALF;
    }

    fn sample(&self, i: usize) -> i16 {
        self.pcm.get(i).copied().unwrap_or(0)
    }

    /// The start near `wanted` whose sound is most like the one that would have come next.
    fn best_start(&self, wanted: usize) -> usize {
        let low = wanted.saturating_sub(REACH).max(self.next);
        let high = (wanted + REACH).max(low);
        let coarse = self.most_alike((low..=high).step_by(STEP), STEP);
        self.most_alike(coarse.saturating_sub(STEP).max(low)..=(coarse + STEP).min(high), 2)
    }

    fn most_alike(&self, starts: impl Iterator<Item = usize>, stride: usize) -> usize {
        let mut best = (f32::MIN, self.next);
        for start in starts {
            let (mut both, mut power) = (0.0f32, 1.0f32);
            for i in (0..HALF).step_by(stride) {
                let (old, new) = (self.sample(self.next + i) as f32, self.sample(start + i) as f32);
                both += old * new;
                power += new * new;
            }
            let alike = both / power.sqrt();
            if alike > best.0 {
                best = (alike, start);
            }
        }
        best.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = SAMPLE_RATE_HZ as usize;

    fn tone(hz: f32, samples: usize) -> Vec<i16> {
        (0..samples)
            .map(|i| ((i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * 12_000.0) as i16)
            .collect()
    }

    fn play(pcm: Vec<i16>, speed: u32) -> Vec<i16> {
        let head = Playhead::new(0, speed);
        let mut player = Player::new(pcm, Arc::clone(&head));
        let mut out = Vec::new();
        while !head.ended() {
            out.push(player.next_sample());
        }
        out
    }

    fn pitch(sound: &[i16]) -> f32 {
        let rises = sound.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        rises as f32 * RATE as f32 / sound.len() as f32
    }

    #[test]
    fn at_its_own_speed_a_note_is_unchanged() {
        let pcm = tone(200.0, RATE + 77);
        let out = play(pcm.clone(), 100);
        assert_eq!(out[..pcm.len()], pcm);
    }

    #[test]
    fn faster_is_shorter_with_the_same_voice() {
        for hz in [90.0, 180.0, 410.0] {
            for (speed, seconds) in [(150, 2.0), (200, 1.5)] {
                let out = play(tone(hz, 3 * RATE), speed);
                let took = out.len() as f32 / RATE as f32;
                assert!((took - seconds).abs() < 0.08, "{speed}: {took} s");
                let heard = pitch(&out[RATE / 10..out.len() - RATE / 10]);
                assert!((heard - hz).abs() < hz * 0.03, "{speed}: {hz} Hz became {heard}");
                // Whole waves: no clicks and no holes where the pieces meet.
                let steepest = tone(hz, RATE).windows(2).map(|w| (w[1] - w[0]).abs()).max().unwrap();
                let jump = out[..out.len() - RATE / 10].windows(2).map(|w| (w[1] as i32 - w[0] as i32).abs()).max().unwrap();
                assert!(jump < 2 * steepest as i32 + 8, "{speed}, {hz} Hz: jump {jump}, tone {steepest}");
            }
        }
    }

    #[test]
    fn a_note_goes_on_from_where_it_is_put() {
        let pcm: Vec<i16> = (0..RATE).map(|i| (i / 10) as i16).collect();
        let head = Playhead::new(0, 100);
        let mut player = Player::new(pcm.clone(), Arc::clone(&head));
        player.next_sample();
        head.go_to(RATE / 2);
        assert_eq!(head.at(), RATE / 2);
        for _ in 1..HALF {
            player.next_sample();
        }
        assert_eq!(player.next_sample(), pcm[RATE / 2]);
        // Past the end it ends, and can be brought back.
        head.go_to(usize::MAX);
        for _ in 0..HALF {
            player.next_sample();
        }
        assert!(head.ended());
        head.go_to(0);
        for _ in 0..HALF {
            player.next_sample();
        }
        assert!(!head.ended());
    }

    #[test]
    fn silence_and_very_short_notes_end_too() {
        assert!(play(vec![0; RATE], 200).len() < RATE);
        assert!(play(vec![5; 10], 150).len() < RATE / 10);
        assert!(play(Vec::new(), 200).len() <= 1);
    }
}
