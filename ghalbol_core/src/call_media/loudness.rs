//! Makes a call louder on a phone's loudspeaker. Speech has short peaks far above its words, so the
//! loudspeaker is never used fully although the volume is at its highest. Here the words are raised
//! and only the peaks are held down, so nothing crackles. At the ear, in a headset and on a computer
//! the sound stays as it is.
//!
//! What is quieter than speech, such as hiss, is not raised.
//!
//! Two devices that hear each other can whistle, and more easily the louder they are. So nothing is
//! raised while [`NearnessCheck`] finds them near, or while it does not know yet and the call goes
//! directly inside one network. Sound that stays equally loud for longer than any word, as a whistle
//! does, takes the extra loudness away too.
//!
//! A louder loudspeaker also makes more echo, and a small one distorts, which the canceller cannot
//! remove. It then has to silence the person who talks at the same time. So the extra loudness is
//! gone at once while anything but silence leaves this device: the own voice, or echo.

use std::collections::VecDeque;

use super::nearness::{Nearness, NearnessCheck};
use super::spectrum::Spectrum;
use super::{FRAME_SAMPLES, SAMPLE_RATE_HZ};

const MOST_GAIN_DB: f32 = 6.0;
/// Sound below the first is not raised, sound above the second fully. Speech comes at -30 to -15.
const QUIET_DB: f32 = -50.0;
const SPEECH_DB: f32 = -38.0;
/// No sample gets higher than this.
const CEILING: f32 = 0.89;
/// 5 ms. The sound is held back by one piece, to be quieter before a peak arrives.
const PIECE: usize = SAMPLE_RATE_HZ as usize / 200;
/// How fast the gain comes back after a peak, and how fast it goes when sound or route change.
const BACK_DB: f32 = 40.0 / 200.0;
const LEAVE_DB: f32 = 60.0 / 200.0;
/// How fast the extra loudness is allowed again, for each frame: 3 dB a second.
const MORE_DB: f32 = 3.0 / 50.0;
/// After our own side has been heard: how long nothing is raised, in frames (0.8 s), and how fast the
/// extra loudness comes back then, for each frame: 12 dB a second.
const AFTER_OWN: u32 = 40;
const AFTER_OWN_DB: f32 = 12.0 / 50.0;
/// Our own side is heard when it is this loud, and this far above the noise of the room.
const OWN_DB: f32 = -40.0;
const ABOVE_ROOM_DB: f32 = 10.0;
/// How fast the noise of the room is taken to rise, for each frame: 2 dB a second.
const ROOM_RISES_DB: f32 = 2.0 / 50.0;
/// How long the last speech counts, in pieces: 300 ms.
const HOLD: u32 = 60;

fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Loudness of a piece, where 0 is the most there can be.
fn level_db(piece: impl ExactSizeIterator<Item = f32>) -> f32 {
    let count = piece.len().max(1) as f32;
    10.0 * (piece.map(|v| v * v).sum::<f32>() / count).max(1e-12).log10()
}

pub(super) struct Loudness {
    /// The piece that is played next.
    held: [f32; PIECE],
    /// Gain at the end of what was played, in dB.
    gain: f32,
    wanted: f32,
    hold: u32,
    steady: Steady,
    /// How much is allowed now. It comes back slowly, and nobody hears a step.
    most: f32,
    /// The same for the time after our own side was heard.
    most_after_own: f32,
    own_side: u32,
    room_db: f32,
    nearness: NearnessCheck,
    mic: Spectrum,
    received: Spectrum,
    same_network: bool,
}

impl Loudness {
    pub fn new() -> Self {
        Self {
            held: [0.0; PIECE],
            gain: 0.0,
            wanted: 0.0,
            hold: 0,
            steady: Steady::new(),
            most: MOST_GAIN_DB,
            most_after_own: MOST_GAIN_DB,
            own_side: 0,
            room_db: OWN_DB,
            nearness: NearnessCheck::new(),
            mic: Spectrum::new(),
            received: Spectrum::new(),
            same_network: false,
        }
    }

    /// The next 20 ms of the microphone.
    pub fn on_mic(&mut self, pcm: &[i16]) {
        if pcm.len() == FRAME_SAMPLES {
            self.mic.push(pcm);
            self.nearness.on_mic(self.mic.ranges());
        }
    }

    /// What leaves this device after the echo canceller, 20 ms of it.
    pub fn on_sent(&mut self, pcm: &[i16]) {
        let db = level_db(pcm.iter().map(|&s| f32::from(s) / 32768.0));
        self.room_db = db.min(self.room_db + ROOM_RISES_DB);
        self.own_side = if db > OWN_DB.max(self.room_db + ABOVE_ROOM_DB) {
            AFTER_OWN
        } else {
            self.own_side.saturating_sub(1)
        };
    }

    /// The call goes directly to a device in our own network.
    pub fn set_same_network(&mut self, same: bool) {
        self.same_network = same;
    }

    /// What is known about the other device, for the log.
    pub fn report(&mut self) -> String {
        format!("{} extra_db={:.0}", self.nearness.report(), self.most)
    }

    /// The next 20 ms on their way to the speaker. `loud`: they are heard from a loudspeaker.
    pub fn run(&mut self, pcm: &mut [i16], loud: bool) {
        if pcm.len() != FRAME_SAMPLES {
            return;
        }
        self.received.push(pcm);
        self.nearness.on_received(self.received.ranges(), self.received.is_tone());
        let may_whistle = match self.nearness.get() {
            // For a while longer than it is known: some looks fail between near devices.
            Nearness::Near => {
                self.steady.near();
                true
            }
            Nearness::Apart => false,
            Nearness::Unknown => self.same_network,
        };
        self.most = if self.steady.listen(pcm) || may_whistle {
            0.0
        } else {
            (self.most + MORE_DB).min(MOST_GAIN_DB)
        };
        self.most_after_own = if self.own_side > 0 {
            0.0
        } else {
            (self.most_after_own + AFTER_OWN_DB).min(MOST_GAIN_DB)
        };
        let allowed = if loud { self.most.min(self.most_after_own) } else { 0.0 };
        for piece in pcm.chunks_exact_mut(PIECE) {
            let mut next = [0.0; PIECE];
            for (n, s) in next.iter_mut().zip(piece.iter()) {
                *n = f32::from(*s) / 32768.0;
            }
            let db = level_db(next.iter().copied());
            let wanted = ((db - QUIET_DB) / (SPEECH_DB - QUIET_DB)).clamp(0.0, 1.0) * MOST_GAIN_DB;
            if wanted >= self.wanted {
                self.wanted = wanted;
                self.hold = HOLD;
            } else if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.wanted = (self.wanted - LEAVE_DB).max(wanted);
            }
            let target = self.wanted.min(allowed);
            let mut gain = target.clamp(self.gain - LEAVE_DB, self.gain + BACK_DB);
            // Low enough for the piece that begins where this one ends, and for this one too:
            // `gain` was low enough for it when it was the next.
            let peak = next.iter().fold(0f32, |a, v| a.max(v.abs()));
            gain = gain.min((20.0 * (CEILING / peak.max(1e-6)).log10()).max(0.0));
            let held_peak = self.held.iter().fold(0f32, |a, v| a.max(v.abs()));
            gain = gain.min((20.0 * (CEILING / held_peak.max(1e-6)).log10()).max(0.0));
            let (from, to) = (from_db(self.gain), from_db(gain));
            for (i, (s, v)) in piece.iter_mut().zip(self.held).enumerate() {
                let g = from + (to - from) * i as f32 / PIECE as f32;
                *s = (v * g * 32768.0).clamp(-32768.0, 32767.0) as i16;
            }
            self.gain = gain;
            self.held = next;
        }
    }
}

/// Finds sound that stays equally loud for longer than speech does: a whistle between two near
/// devices, of one tone or of several.
struct Steady {
    /// Loudness of the last frames, the newest last.
    db: VecDeque<f32>,
    /// Frames until sound may be raised again, and how long that is after the next whistle.
    pause: u32,
    next_pause: u32,
}

impl Steady {
    /// 800 ms: a whistle. The devices are near, and stay so for a while.
    const FRAMES: usize = 40;
    const SPAN_DB: f32 = 7.0;
    const FIRST_PAUSE: u32 = 60 * 50;
    const LONGEST_PAUSE: u32 = 480 * 50;
    /// Quieter sound does not come from a whistle that matters.
    const LOUD_DB: f32 = -35.0;

    fn new() -> Self {
        Self { db: VecDeque::new(), pause: 0, next_pause: Self::FIRST_PAUSE }
    }

    /// True while there was steady sound not long ago.
    fn listen(&mut self, pcm: &[i16]) -> bool {
        if self.db.len() == Self::FRAMES {
            self.db.pop_front();
        }
        self.db.push_back(level_db(pcm.iter().map(|&s| f32::from(s) / 32768.0)));
        self.pause = self.pause.saturating_sub(1);
        let lowest = self.db.iter().copied().fold(f32::MAX, f32::min);
        let highest = self.db.iter().copied().fold(f32::MIN, f32::max);
        let whole = self.db.len() == Self::FRAMES;
        if whole && self.pause == 0 && lowest > Self::LOUD_DB && highest - lowest < Self::SPAN_DB {
            self.pause = self.next_pause;
            self.next_pause = (self.next_pause * 2).min(Self::LONGEST_PAUSE);
        }
        self.pause > 0
    }

    /// The devices hear each other.
    fn near(&mut self) {
        self.pause = self.pause.max(Self::FIRST_PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words of 300 ms with pauses of 200 ms: harmonics of a voice, `peak` high.
    fn words(seconds: usize, peak: f32, pitch: f32) -> Vec<i16> {
        let voice = |t: f32| {
            let sum: f32 = (1..12).map(|h| (std::f32::consts::TAU * pitch * h as f32 * t).cos()).sum();
            sum / 11.0
        };
        (0..seconds * SAMPLE_RATE_HZ as usize)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE_HZ as f32;
                let spoken = if t % 0.5 < 0.3 { (t % 0.5 / 0.3 * std::f32::consts::PI).sin() } else { 0.0 };
                (spoken * peak * voice(t)) as i16
            })
            .collect()
    }

    fn play(loudness: &mut Loudness, pcm: &[i16], loud: bool) -> Vec<i16> {
        let mut out = pcm.to_vec();
        out.chunks_exact_mut(FRAME_SAMPLES).for_each(|frame| loudness.run(frame, loud));
        out
    }

    fn db(pcm: &[i16]) -> f32 {
        level_db(pcm.iter().map(|&s| f32::from(s) / 32768.0))
    }

    fn peak(pcm: &[i16]) -> f32 {
        pcm.iter().map(|s| f32::from(s.unsigned_abs())).fold(0.0, f32::max) / 32768.0
    }

    #[test]
    fn a_voice_gets_louder_and_never_crackles() {
        for (height, least) in [(6_000.0, 5.5), (18_000.0, 3.0), (32_000.0, 0.0)] {
            let voice = words(4, height, 140.0);
            let out = play(&mut Loudness::new(), &voice, true);
            let more = db(&out) - db(&voice);
            assert!(more >= least - 0.5, "{height}: {more} dB");
            assert!(peak(&out) <= CEILING.max(peak(&voice)) + 0.001, "{height}: {}", peak(&out));
        }
    }

    #[test]
    fn at_the_ear_the_sound_stays_and_a_switch_makes_no_step() {
        let voice = words(4, 6_000.0, 140.0);
        let mut loudness = Loudness::new();
        let out = play(&mut loudness, &voice, false);
        assert_eq!(out[PIECE..], voice[..voice.len() - PIECE]);
        play(&mut loudness, &voice, true);
        // Nothing at the ear stays louder for long.
        let out = play(&mut loudness, &voice, false);
        let from = SAMPLE_RATE_HZ as usize / 2;
        assert_eq!(out[from + PIECE..], voice[from..voice.len() - PIECE]);
    }

    #[test]
    fn hiss_is_not_raised() {
        let mut seed = 1u32;
        let hiss: Vec<i16> = (0..SAMPLE_RATE_HZ)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 16) as i16) / 512
            })
            .collect();
        let out = play(&mut Loudness::new(), &hiss, true);
        assert!((db(&out) - db(&hiss)).abs() < 0.5, "{}", db(&out) - db(&hiss));
    }

    #[test]
    fn a_whistle_gets_no_help() {
        let whistle: Vec<i16> = (0..SAMPLE_RATE_HZ * 3)
            .map(|i| ((i as f32 * 0.4).sin() * 3_000.0) as i16)
            .collect();
        let out = play(&mut Loudness::new(), &whistle, true);
        let end = 2 * SAMPLE_RATE_HZ as usize;
        assert!((db(&out[end..]) - db(&whistle[end..])).abs() < 0.1);
    }

    #[test]
    fn after_a_whistle_or_near_devices_it_stays_away_for_a_minute() {
        let whistle: Vec<i16> = (0..SAMPLE_RATE_HZ)
            .map(|i| ((i as f32 * 0.4).sin() * 3_000.0) as i16)
            .collect();
        let voice = words(55, 6_000.0, 140.0);
        for near in [false, true] {
            let mut loudness = Loudness::new();
            if near {
                loudness.steady.near();
            } else {
                play(&mut loudness, &whistle, true);
            }
            let out = play(&mut loudness, &voice, true);
            let from = SAMPLE_RATE_HZ as usize;
            assert_eq!(out[from + PIECE..], voice[from..voice.len() - PIECE], "near {near}");
            let out = play(&mut loudness, &words(12, 6_000.0, 140.0), true);
            assert!(db(&out[9 * from..]) > db(&voice) + 4.0, "near {near}: and then it comes back");
        }
    }

    #[test]
    fn devices_that_hear_each_other_stay_as_they_were() {
        let voice = words(4, 6_000.0, 140.0);
        let mut loudness = Loudness::new();
        loudness.set_same_network(true);
        let out = play(&mut loudness, &voice, true);
        assert_eq!(out[PIECE..], voice[..voice.len() - PIECE], "not known yet, one network");
        loudness.set_same_network(false);
        let out = play(&mut loudness, &voice, true);
        assert!(db(&out[voice.len() / 2..]) > db(&voice) + 4.0, "different networks");
    }

    #[test]
    fn nothing_is_raised_while_our_own_side_is_heard() {
        let voice = words(4, 6_000.0, 140.0);
        let mut loudness = Loudness::new();
        // The noise of the room is not our voice, however long it lasts.
        let mut call = |own: &dyn Fn(usize) -> i16| {
            let mut out = voice.clone();
            for (i, frame) in out.chunks_exact_mut(FRAME_SAMPLES).enumerate() {
                let sent: Vec<i16> =
                    (0..FRAME_SAMPLES).map(|k| if k % 2 == 0 { own(i) } else { -own(i) }).collect();
                loudness.on_sent(&sent);
                loudness.run(frame, true);
            }
            db(&out[voice.len() / 2..]) - db(&voice[voice.len() / 2..])
        };
        assert!(call(&|_| 30) > 4.0, "quiet room");
        assert!(call(&|i| if i % 25 < 15 { 3_000 } else { 30 }).abs() < 0.2, "we talk, too");
        assert!(call(&|_| 30) > 4.0, "we listen again");
        assert!(call(&|_| 200) > 4.0, "fan");
        // Loud noise counts as our voice only until it is known.
        for _ in 0..5 {
            call(&|_| 700);
        }
        assert!(call(&|_| 700) > 4.0, "street");
    }
}
