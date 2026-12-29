//! Stops the whistle of two devices that are in one call and close together.
//!
//! Each microphone then hears the other device's loudspeaker, and sound goes round: speaker, air,
//! the other microphone, the network, speaker. When a lap makes it louder, it grows into a whistle.
//! The echo canceller cannot remove it, because it knows only the sound of its own speaker.
//!
//! [`FeedbackGuard`] works on the sound that is about to be played, in three steps:
//! 1. **Suspect.** A clear tone stays at one pitch. Music and alarms do that too.
//! 2. **Prove.** Everything played moves up by [`SHIFT_HZ`]. A whistle moves up again with every
//!    lap, because it is our own sound that comes back. A tone from elsewhere stays where it is,
//!    and the sound is left alone.
//! 3. **Lower.** The speaker gets quieter until the whistle fades. The volume comes back by itself.
//!
//! All this only while the two devices can hear each other ([`NearnessCheck`]), or while nobody
//! knows that yet and both are in the same network. The sound of any other call is never changed.

use std::collections::VecDeque;
use std::f32::consts::PI;
use std::ops::RangeInclusive;

use super::nearness::{Loudness, Nearness, NearnessCheck, RANGES};
use super::{FRAME_MS, FRAME_SAMPLES, SAMPLE_RATE_HZ, log_audio_info};

const FRAMES_PER_S: usize = 1000 / FRAME_MS as usize;

/// How far everything played moves up while a tone is tested. Voices stay natural, and a whistle
/// makes steps that no other sound makes.
const SHIFT_HZ: f32 = 12.0;
/// Tones this close are one tone that stays.
const SAME_HZ: f32 = 6.0;
/// How exactly a step of the whistle must fit.
const STEP_HZ: f32 = 4.0;
/// Below this, voices hold a pitch now and then, and small speakers hardly whistle.
const LOW_HZ: f32 = 400.0;
/// Quietest tone that matters, in dB of full scale.
const QUIETEST_DB: f32 = -50.0;

/// Possible lengths of a lap, in frames: from 160 ms to 1.5 s. After a pause of the network, the
/// sound comes much later than usual for some seconds.
const LAPS: RangeInclusive<usize> = 8..=75;
const LAP_COUNT: usize = *LAPS.end() + 1;
/// The length of a lap changes by up to so many frames while one is looked at.
const DRIFT: usize = 1;
/// Frames in which a steady tone is looked for.
const RECENT: usize = 75;
/// A tone that comes close to the loudest possible, as whistles do and hardly anything else.
const LOUD: f32 = FULL_TONE * 0.2;
/// So many of the [`RECENT`] frames must hold one pitch while it is not known whether the devices are near, unless
/// the sound is [`LOUD`].
const UNSURE: usize = 60;
/// Frames that count for the proof.
const PROOF: usize = 60;
/// Frames kept: the proof, the lap before it, and its neighbour.
const KEPT: usize = PROOF + LAP_COUNT + 2;

/// Tones this much weaker than the strongest do not count, 20 dB.
const FAINT: f32 = 0.1;

/// First lowering, and each further one, in dB.
const FIRST_CUT_DB: f32 = 20.0;
const NEXT_CUT_DB: f32 = 10.0;
const MOST_CUT_DB: f32 = 36.0;
/// How long the speaker stays lowered. Each return of the whistle doubles it.
const HOLD: usize = 8 * FRAMES_PER_S;
const LONGEST_HOLD: usize = 60 * FRAMES_PER_S;
/// How far above the lowering at which the whistle came back the volume waits once more.
const LIMIT_MARGIN_DB: f32 = 4.0;
const BACK_DB_PER_S: f32 = 1.0;
/// After this long at full volume the devices no longer count as close together.
const FORGET: usize = 60 * FRAMES_PER_S;
/// A tone that did not come from us is not tested again before it was away this long.
const LET_PASS: usize = 10 * FRAMES_PER_S;
/// Pause between tests that found nothing, as in music. Each further one doubles it.
const PAUSE: usize = 5 * FRAMES_PER_S;
const LONGEST_PAUSE: usize = 40 * FRAMES_PER_S;

/// A tone under test, and what is known so far.
struct Suspect {
    hz: f32,
    /// Best share of returned tones so far, and its lap.
    best: f32,
    lap: usize,
}

/// A proven whistle that has not faded yet.
struct Whistle {
    hz: f32,
    lap: usize,
    since_cut: usize,
    quiet: usize,
}

enum State {
    Listening,
    Testing(Suspect),
    Lowering(Whistle),
}

/// One played frame, as the peer sent it.
struct Heard {
    tones: Tones,
    loudness: f32,
    /// For each lap: how much of it is our own sound of that long ago, from -1 to 1.
    returned: [f32; LAP_COUNT],
    /// For each lap: how much of it sounded at the same pitch that long ago.
    repeated: [f32; LAP_COUNT],
}

pub struct FeedbackGuard {
    nearness: NearnessCheck,
    mic_spectrum: Spectrum,
    /// Both devices are in one local network.
    same_network: bool,
    spectrum: Spectrum,
    state: State,
    /// The one clear tone of each of the last frames, if it had one.
    recent: VecDeque<Option<f32>>,
    heard: VecDeque<Heard>,
    /// Frames since the shift began.
    shifted: usize,
    /// Tones that are not ours, and the frame until which each is left alone.
    foreign: Vec<(f32, usize)>,
    /// Lap and frame of a test that nearly was a proof.
    nearly: Option<(usize, usize)>,
    /// Lap of the last whistle, while the devices count as close together.
    near: Option<usize>,
    pause: usize,
    /// The same while the devices are near.
    near_pause: usize,
    pause_until: usize,
    /// The lowering now, in dB.
    cut: f32,
    /// The lowering at which the whistle came back: the volume waits there.
    limit: f32,
    hold: usize,
    hold_len: usize,
    calm: usize,
    shifter: Shifter,
    shifting: bool,
    /// The frame before, to start the shifter with.
    last: Vec<f32>,
    now: usize,
}

impl FeedbackGuard {
    pub fn new() -> Self {
        Self {
            nearness: NearnessCheck::new(),
            mic_spectrum: Spectrum::new(),
            same_network: false,
            spectrum: Spectrum::new(),
            state: State::Listening,
            recent: VecDeque::with_capacity(RECENT + 1),
            heard: VecDeque::with_capacity(KEPT + 1),
            shifted: 0,
            foreign: Vec::new(),
            nearly: None,
            near: None,
            pause: PAUSE,
            near_pause: FRAMES_PER_S,
            pause_until: 0,
            cut: 0.0,
            limit: 0.0,
            hold: 0,
            hold_len: HOLD,
            calm: 0,
            shifter: Shifter::default(),
            shifting: false,
            last: Vec::new(),
            now: 0,
        }
    }

    /// `pcm` is the next 20 ms of the microphone.
    pub fn on_mic(&mut self, pcm: &[i16]) {
        if pcm.len() == FRAME_SAMPLES {
            self.mic_spectrum.push(pcm);
            self.nearness.on_mic(self.mic_spectrum.ranges());
        }
    }

    /// What is known about the other device, for the log.
    pub fn report(&mut self) -> String {
        self.nearness.report()
    }

    pub fn set_same_network(&mut self, same: bool) {
        self.same_network = same;
    }

    /// Whether a whistle is possible at all. Otherwise no sound is ever touched.
    fn may_whistle(&self) -> bool {
        match self.nearness.get() {
            Nearness::Near => true,
            Nearness::Apart => false,
            // A whistle can begin before anybody has spoken.
            Nearness::Unknown => self.same_network,
        }
    }

    /// `pcm` is the next 20 ms for the speaker.
    pub fn on_playout(&mut self, pcm: &mut [i16]) {
        if pcm.len() != FRAME_SAMPLES {
            return;
        }
        self.now += 1;
        self.listen(pcm);
        let before = self.cut;
        self.bring_volume_back();
        self.state = match std::mem::replace(&mut self.state, State::Listening) {
            State::Listening => self.look_for_tone(),
            State::Testing(suspect) => self.test(suspect),
            State::Lowering(whistle) => self.lower_further(whistle),
        };
        self.play(pcm, before);
    }

    fn listen(&mut self, pcm: &[i16]) {
        self.spectrum.push(pcm);
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        let clear = self.spectrum.clear_tone();
        self.recent.push_back(clear);
        self.nearness
            .on_received(self.spectrum.ranges(), clear.is_some());
        if self.shifting {
            self.shifted += 1;
        }
        let tones = self.spectrum.tones();
        let (mut returned, mut repeated) = ([0.0; LAP_COUNT], [0.0; LAP_COUNT]);
        if tones.strongest() > 0.0 {
            for lap in LAPS.take_while(|lap| *lap < self.heard.len()) {
                // The newest one kept is one frame old.
                let end = self.heard.len() - lap;
                let earlier = self
                    .heard
                    .range(end.saturating_sub(DRIFT)..(end + 1 + DRIFT).min(self.heard.len()));
                let share = |shift| tones.share_from(earlier.clone().map(|h| &h.tones), shift);
                repeated[lap] = share(0.0);
                if self.shifting && lap < self.shifted {
                    returned[lap] = share(SHIFT_HZ) - repeated[lap].max(share(-SHIFT_HZ));
                }
            }
        }
        if self.heard.len() == KEPT {
            self.heard.pop_front();
        }
        self.heard.push_back(Heard {
            tones,
            loudness: self.spectrum.loudness(),
            returned,
            repeated,
        });
    }

    /// Among the last `window` frames: how many held clear tones, and which share of them was ours.
    fn returned(&self, lap: usize, window: usize) -> (usize, f32) {
        let span = self.shifted.saturating_sub(lap).min(window);
        self.average(span, |h| h.returned[lap])
    }

    /// Whether the last second repeats itself, as a whistle does that still wanders in pitch.
    fn repeats(&self) -> bool {
        LAPS.map(|lap| self.average(PROOF, |h| h.repeated[lap]))
            .any(|(frames, share)| frames >= 30 && share >= 0.45)
    }

    /// Number of the last `span` frames that hold clear tones, and the mean of `value` over them.
    fn average(&self, span: usize, value: impl Fn(&Heard) -> f32) -> (usize, f32) {
        let latest = || self.heard.iter().rev().take(span);
        // A whistle comes in bursts, and what is heard in between says nothing about it.
        let loudest = latest().map(|h| h.tones.strongest()).fold(0.0, f32::max);
        let clear = || latest().filter(|h| h.tones.strongest() > FAINT * loudest);
        let frames = clear().count();
        let sum: f32 = clear().map(value).sum();
        (frames, sum / frames.max(1) as f32)
    }

    /// Frames of the last `window` with their one clear tone at `hz`.
    fn frames_at(&self, hz: f32, window: usize) -> usize {
        let recent = self.recent.iter().rev().take(window).flatten();
        recent.filter(|h| (*h - hz).abs() < STEP_HZ).count()
    }

    fn look_for_tone(&mut self) -> State {
        let now = self.now;
        self.foreign.retain(|(_, until)| *until > now);
        let Some(Some(hz)) = self.recent.back().copied() else {
            return State::Listening;
        };
        if !self.may_whistle() {
            return State::Listening;
        }
        let known = |f: &&mut (f32, usize)| (f.0 - hz).abs() < 2.0 * SAME_HZ;
        if let Some(foreign) = self.foreign.iter_mut().find(known) {
            if self.near.is_none() {
                foreign.1 = now + LET_PASS;
            }
            return State::Listening;
        }
        let same = |h: &f32| (h - hz).abs() < SAME_HZ;
        let (count, sum) = self
            .recent
            .iter()
            .flatten()
            .filter(|h| same(h))
            .fold((0, 0.0), |(n, sum), h| (n + 1, sum + h));
        // Otherwise the devices may be in two rooms, and only a long tone is worth a test.
        let likely = self.near.is_some()
            || self.nearness.get() == Nearness::Near
            || self
                .heard
                .iter()
                .rev()
                .take(RECENT)
                .filter(|h| h.loudness > LOUD)
                .count()
                >= 16;
        let enough = match self.near {
            Some(_) => 12,
            // A tone that fills the sound for so long is worth a test at any time.
            None if now < self.pause_until => 70,
            None if hz < LOW_HZ && likely => 25,
            None if !likely => UNSURE,
            None => 16,
        };
        let wandering = likely && now >= self.pause_until && hz >= LOW_HZ && self.repeats();
        if count < enough && !wandering {
            return State::Listening;
        }
        self.shifted = 0;
        State::Testing(Suspect {
            hz: sum / count as f32,
            best: 0.0,
            lap: 0,
        })
    }

    fn test(&mut self, mut suspect: Suspect) -> State {
        if !self.may_whistle() {
            return State::Listening;
        }
        let hz = suspect.hz;
        for lap in LAPS {
            let (frames, share) = self.returned(lap, PROOF);
            if frames >= 12.max(lap * 7 / 10) && share > suspect.best {
                suspect.best = share;
                suspect.lap = lap;
            }
            let short = frames >= 14.max(lap * 7 / 10) && share >= 0.55;
            let long = frames >= 30.max(lap) && share >= 0.33 && hz >= LOW_HZ;
            let known = self.near.is_some_and(|near| near.abs_diff(lap) <= 2)
                && frames >= 10
                && share >= 0.45;
            // Whistles often pulse, and then a lap holds only some frames of them.
            let pulsing = self.nearness.get() == Nearness::Near
                && hz >= LOW_HZ
                && frames >= 10.max(lap * 2 / 5)
                && share >= 0.5;
            if short || long || known || pulsing {
                return self.found(hz, lap);
            }
        }
        let stayed = self.shifted >= LAP_COUNT + 15
            && self.frames_at(hz, self.shifted) * 10 >= self.shifted.min(RECENT) * 9;
        let doubtful = suspect.best >= 0.2 && self.shifted < 250;
        // Even the longest lap has brought something back by now.
        let nothing = suspect.best < 0.1 && self.shifted >= LAP_COUNT + 20;
        if !stayed && !nothing && (self.shifted < 2 * LAP_COUNT || doubtful) {
            return State::Testing(suspect);
        }
        self.recent.clear();
        if suspect.best >= 0.3 {
            let again = |(lap, at): (usize, usize)| {
                lap.abs_diff(suspect.lap) <= 1 && self.now - at < LET_PASS
            };
            if self.nearly.is_some_and(again) {
                return self.found(hz, suspect.lap);
            }
            self.nearly = Some((suspect.lap, self.now));
        } else if self.near.is_some() {
            self.foreign.push((hz, self.now + FRAMES_PER_S));
        } else if self.nearness.get() == Nearness::Near {
            // A whistle that jumps between pitches can fail a test, so the next one comes soon.
            let pause = self.near_pause;
            self.foreign.push((hz, self.now + pause));
            self.pause_until = self.now + pause;
            self.near_pause = (pause * 2).min(LET_PASS);
        } else {
            self.foreign.push((hz, self.now + LET_PASS));
            // Without a lap in sight, this is music or a machine, and more such tones will come.
            if suspect.best < 0.2 {
                self.pause_until = self.now + self.pause;
                self.pause = (self.pause * 2).min(LONGEST_PAUSE);
            }
        }
        State::Listening
    }

    fn found(&mut self, hz: f32, lap: usize) -> State {
        if self.cut > 0.0 {
            self.hold_len = (self.hold_len * 2).min(LONGEST_HOLD);
            self.limit = self.cut + LIMIT_MARGIN_DB;
            self.lower(NEXT_CUT_DB);
        } else {
            if self.near.is_some() {
                self.hold_len = (self.hold_len * 2).min(LONGEST_HOLD);
                self.limit = LIMIT_MARGIN_DB;
            }
            self.lower(FIRST_CUT_DB);
        }
        log_audio_info(format!(
            "whistle between two devices: {hz:.0} Hz, {} ms a lap, speaker lowered by {:.0} dB",
            lap * FRAME_MS as usize,
            self.cut
        ));
        self.near = Some(lap);
        self.nearly = None;
        self.recent.clear();
        self.pause = PAUSE;
        self.near_pause = FRAMES_PER_S;
        self.pause_until = 0;
        State::Lowering(Whistle {
            hz,
            lap,
            since_cut: 0,
            quiet: 0,
        })
    }

    fn lower(&mut self, db: f32) {
        self.cut = (self.cut + db).min(MOST_CUT_DB);
        self.hold = self.hold_len;
        self.calm = 0;
    }

    fn lower_further(&mut self, mut whistle: Whistle) -> State {
        let Whistle { hz, lap, .. } = whistle;
        whistle.since_cut += 1;
        // The shift still runs, so a tone that is where it was did not come from us after all.
        let (frames, share) = self.returned(lap, PROOF.min(2 * lap + 10));
        let stayed = self.frames_at(hz, whistle.since_cut.saturating_sub(lap + LAP_COUNT));
        if frames >= 15 && share < -0.4 || stayed >= 5 && share < 0.2 {
            log_audio_info(format!(
                "the tone at {hz:.0} Hz was no whistle, volume back"
            ));
            self.cut = 0.0;
            self.hold_len = HOLD;
            self.near = None;
            self.recent.clear();
            self.foreign.push((hz, self.now + LET_PASS));
            return State::Listening;
        }
        let (frames, share) = self.returned(lap, lap);
        if frames * 3 > lap && share >= 0.5 {
            whistle.quiet = 0;
            if whistle.since_cut >= lap + 12 {
                let loudness = |skip: usize| -> f32 {
                    let lap_before = self.heard.iter().rev().skip(skip).take(lap);
                    lap_before.map(|h| h.loudness).sum()
                };
                if loudness(0) > 0.4 * loudness(lap) {
                    self.lower(NEXT_CUT_DB);
                    whistle.since_cut = 0;
                } else {
                    whistle.since_cut = lap;
                }
            }
        } else {
            whistle.quiet += 1;
            if whistle.quiet > lap + FRAMES_PER_S / 2 {
                self.recent.clear();
                return State::Listening;
            }
        }
        State::Lowering(whistle)
    }

    fn bring_volume_back(&mut self) {
        if self.hold > 0 {
            self.hold -= 1;
        } else if self.cut > 0.0 {
            let next = (self.cut - BACK_DB_PER_S / FRAMES_PER_S as f32).max(0.0);
            if self.cut > self.limit && next <= self.limit {
                self.hold = self.hold_len;
            }
            self.cut = next;
            if self.cut == 0.0 {
                self.calm = FORGET;
            }
        } else if self.calm > 0 {
            self.calm -= 1;
            if self.calm == 0 {
                self.hold_len = HOLD;
                self.limit = 0.0;
                self.near = None;
            }
        }
    }

    /// Apply the shift and the lowering. Each change is spread over the frame, so nothing clicks.
    fn play(&mut self, pcm: &mut [i16], cut_before: f32) {
        let was = self.shifting;
        self.shifting = !matches!(self.state, State::Listening);
        let input: Vec<f32> = pcm.iter().map(|s| f32::from(*s)).collect();
        if was || self.shifting {
            if !was {
                self.shifter = Shifter::default();
                for x in &self.last {
                    self.shifter.step(*x);
                }
            }
            let fade = (FRAME_SAMPLES / 2) as f32;
            for (i, (sample, x)) in pcm.iter_mut().zip(&input).enumerate() {
                let moved = self.shifter.step(*x);
                let new = (i as f32 / fade).min(1.0);
                let part = match (was, self.shifting) {
                    (true, true) => 1.0,
                    (false, _) => new,
                    (true, false) => 1.0 - new,
                };
                *sample = (x + (moved - x) * part) as i16;
            }
        }
        self.last = input;
        if cut_before > 0.0 || self.cut > 0.0 {
            let gain = |cut: f32| 10f32.powf(-cut / 20.0);
            let (from, to) = (gain(cut_before), gain(self.cut));
            for (i, sample) in pcm.iter_mut().enumerate() {
                let gain = from + (to - from) * i as f32 / FRAME_SAMPLES as f32;
                *sample = (f32::from(*sample) * gain) as i16;
            }
        }
    }
}

/// The clearest tones of a frame: pitch and strength, strongest first. Strength 0: none.
#[derive(Clone, Copy, Default)]
struct Tones([(f32, f32); 5]);

impl Tones {
    fn strongest(&self) -> f32 {
        self.0[0].1
    }

    fn present(&self) -> impl Iterator<Item = (f32, f32)> {
        self.0.into_iter().filter(|t| t.1 > 0.0)
    }

    /// Share of these tones, by strength, that `earlier` held `shift` lower.
    fn share_from<'a>(&self, earlier: impl Iterator<Item = &'a Tones> + Clone, shift: f32) -> f32 {
        let (mut all, mut held) = (0.0, 0.0);
        for (hz, strength) in self.present() {
            all += strength;
            let mut before = earlier.clone().flat_map(Tones::present);
            if before.any(|(h, _)| (h + shift - hz).abs() < STEP_HZ) {
                held += strength;
            }
        }
        if all > 0.0 { held / all } else { 0.0 }
    }
}

const DECIMATE: usize = 3;
const WINDOW: usize = 1024;
const BIN_HZ: f32 = SAMPLE_RATE_HZ as f32 / (DECIMATE * WINDOW) as f32;
/// Tones are looked for from 250 to 7500 Hz.
const TONE_BINS: std::ops::Range<usize> = 16..480;
/// A tone fills three bins on each side of its own.
const TONE_WIDTH: usize = 3;
const FILTER: usize = 48;

/// What a sine at full scale gives in [`Spectrum`].
const FULL_TONE: f32 = (WINDOW * WINDOW) as f32 * 1.5 / 16.0;

/// Power of a pitch range that counts as silence.
const SILENCE: f32 = (WINDOW * WINDOW) as f32 * 1e-8;

/// Spectrum of the last 64 ms.
struct Spectrum {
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
    fn new() -> Self {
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

    fn push(&mut self, pcm: &[i16]) {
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

    /// Exact pitch of the peak at `bin`.
    fn pitch(&self, bin: usize) -> f32 {
        let ln = |b: usize| self.power[b].max(1e-20).ln();
        let (left, mid, right) = (ln(bin - 1), ln(bin), ln(bin + 1));
        let curve = left - 2.0 * mid + right;
        let off = if curve < 0.0 {
            0.5 * (left - right) / curve
        } else {
            0.0
        };
        (bin as f32 + off) * BIN_HZ
    }

    /// The one tone that makes up most of the sound.
    fn clear_tone(&self) -> Option<f32> {
        let bin = TONE_BINS.max_by(|a, b| self.power[*a].total_cmp(&self.power[*b]))?;
        let tone: f32 = self.power[bin - TONE_WIDTH..=bin + TONE_WIDTH].iter().sum();
        // Hum and rumble below 60 Hz do not count.
        let all: f32 = self.power[4..].iter().sum();
        let hz = self.pitch(bin);
        let loud = tone > FULL_TONE * 10f32.powf(QUIETEST_DB / 10.0);
        let part = if hz < LOW_HZ { 0.7 } else { 0.5 };
        (loud && tone >= part * all).then_some(hz)
    }

    /// Peaks that stand well above their surroundings, down to 20 dB below the strongest.
    fn tones(&self) -> Tones {
        let p = &self.power;
        let mut tones = Tones::default();
        let mut bins = [0; 5];
        for b in TONE_BINS {
            let peak = p[b] >= p[b - 1] && p[b] > p[b + 1];
            if !peak || p[b] < 1e-5 || p[b] < 30.0 * p[b - 5].max(p[b + 5]) {
                continue;
            }
            let Some(at) = bins.iter().position(|o| *o == 0 || p[b] > p[*o]) else {
                continue;
            };
            bins[at..].rotate_right(1);
            bins[at] = b;
        }
        for (tone, b) in tones.0.iter_mut().zip(bins) {
            if b > 0 && p[b] > 0.01 * p[bins[0]] {
                *tone = (self.pitch(b), p[b].sqrt());
            }
        }
        tones
    }

    /// Loudness of each pitch range. Hiss below -80 dB counts as silence.
    fn ranges(&self) -> Loudness {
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

    fn loudness(&self) -> f32 {
        self.power[TONE_BINS].iter().sum()
    }
}

/// Moves every frequency up by [`SHIFT_HZ`]: two all-pass chains whose outputs are a quarter turn
/// apart, turned at that speed.
#[derive(Default)]
struct Shifter {
    in_phase: [AllPass; 4],
    quarter: [AllPass; 4],
    delayed: f64,
    turn: f64,
}

/// `y[n] = c² (x[n] + y[n-2]) - x[n-2]`
#[derive(Default)]
struct AllPass {
    x: [f64; 2],
    y: [f64; 2],
}

/// Coefficients by Olli Niemitalo (public domain): within 0.7° of a quarter turn from 45 Hz up.
const IN_PHASE: [f64; 4] = [0.6923878, 0.9360654322959, 0.9882295226860, 0.9987488452737];
const QUARTER: [f64; 4] = [
    0.4021921162426,
    0.8561710882420,
    0.9722909545651,
    0.9952884791278,
];

impl AllPass {
    fn chain(chain: &mut [Self; 4], factors: &[f64; 4], x: f64) -> f64 {
        chain.iter_mut().zip(factors).fold(x, |x, (s, c)| {
            let y = c * c * (x + s.y[1]) - s.x[1];
            s.x = [x, s.x[0]];
            s.y = [y, s.y[0]];
            y
        })
    }
}

impl Shifter {
    fn step(&mut self, x: f32) -> f32 {
        let x = f64::from(x);
        let now = AllPass::chain(&mut self.in_phase, &IN_PHASE, x);
        let i = std::mem::replace(&mut self.delayed, now);
        let q = AllPass::chain(&mut self.quarter, &QUARTER, x);
        self.turn = (self.turn + f64::from(SHIFT_HZ) / f64::from(SAMPLE_RATE_HZ)).fract();
        let (sin, cos) = (self.turn * std::f64::consts::TAU).sin_cos();
        (i * cos + q * sin) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_media::aec::CallAec;
    use crate::call_media::{AudioCodec, OpusDecoderCodec, OpusEncoderCodec};

    const LAP: usize = 11;

    fn sine(n: usize, hz: f32) -> f32 {
        (2.0 * PI * (hz * n as f32 / SAMPLE_RATE_HZ as f32).fract()).sin()
    }

    fn loudness_db(pcm: &[i16]) -> f32 {
        let sum: f32 = pcm.iter().map(|s| (f32::from(*s) / 32_768.0).powi(2)).sum();
        10.0 * (sum / pcm.len() as f32 + 1e-12).log10()
    }

    /// A small resonance, as every loudspeaker has: the whistle starts there.
    struct Resonance {
        hz: f32,
        x: [f32; 2],
        y: [f32; 2],
    }

    impl Resonance {
        fn new(hz: f32) -> Self {
            Self {
                hz,
                x: [0.0; 2],
                y: [0.0; 2],
            }
        }

        /// Gain 1 at `hz`, less elsewhere.
        fn step(&mut self, x: f32) -> f32 {
            let w = 2.0 * PI * self.hz / SAMPLE_RATE_HZ as f32;
            let a = w.sin() / 4.0;
            let y = (a * (x - self.x[1]) + 2.0 * w.cos() * self.y[0] - (1.0 - a) * self.y[1])
                / (1.0 + a);
            self.x = [x, self.x[0]];
            self.y = [y, self.y[0]];
            y
        }
    }

    /// Two devices side by side: what one plays comes back `LAP` frames later, through the other
    /// one's microphone, clean-up and codec. Returns the loudness of each played frame.
    fn call_side_by_side(gain: f32, frames: usize, apart_at: usize, guarded: bool) -> Vec<f32> {
        let mut guard = FeedbackGuard::new();
        guard.set_same_network(true);
        let mut peer = CallAec::new();
        let mut encoder = OpusEncoderCodec::new().unwrap();
        let mut decoder = OpusDecoderCodec::new().unwrap();
        let mut air = Resonance::new(1_400.0);
        let mut under_way = VecDeque::from(vec![vec![0i16; FRAME_SAMPLES]; LAP]);
        let mut seed = 1u32;
        let mut played = Vec::new();
        for frame in 0..frames {
            let mut pcm = under_way.pop_front().unwrap();
            if guarded {
                guard.on_playout(&mut pcm);
            }
            played.push(loudness_db(&pcm));
            let near = if frame < apart_at { gain } else { 0.0 };
            // Somebody says a short word at the start.
            let word = if (20..40).contains(&frame) { 2_000 } else { 20 };
            let mic: Vec<i16> = pcm
                .iter()
                .map(|s| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let room = f32::from((seed >> 16) as i16) / 32_768.0 * word as f32;
                    (air.step(f32::from(*s)) * near + room) as i16
                })
                .collect();
            let wire = encoder.encode(&peer.clean_capture(&mic)).unwrap();
            let mut back = Vec::new();
            decoder.decode(&wire, &mut back).unwrap();
            under_way.push_back(back);
        }
        played
    }

    fn loud_frames(played: &[f32]) -> usize {
        played.iter().filter(|db| **db > -30.0).count()
    }

    #[test]
    fn a_whistle_between_two_devices_stops() {
        for gain in [2.5, 5.0] {
            let without = loud_frames(&call_side_by_side(gain, 600, 600, false));
            let with = call_side_by_side(gain, 600, 600, true);
            let left = loud_frames(&with);
            assert!(
                without > 400,
                "gain {gain}: no whistle, {without} loud frames"
            );
            assert!(
                left * 5 < without * 3,
                "gain {gain}: {left} of {without} loud frames left"
            );
            assert_eq!(loud_frames(&with[400..]), 0, "gain {gain}: it goes on");
        }
    }

    /// With a long lap, the whistle is one short burst that goes round.
    #[test]
    fn a_whistle_that_pulses_stops() {
        const LONG_LAP: usize = 30;
        let mut guard = FeedbackGuard::new();
        guard.nearness = NearnessCheck::near();
        let mut under_way: VecDeque<Vec<i16>> = (0..LONG_LAP * FRAME_SAMPLES)
            .map(|n| {
                let on = n < 9 * FRAME_SAMPLES;
                (sine(n, 4_900.0) * if on { 6_000.0 } else { 0.0 }) as i16
            })
            .collect::<Vec<_>>()
            .chunks(FRAME_SAMPLES)
            .map(<[i16]>::to_vec)
            .collect();
        let lowered = (0..8 * FRAMES_PER_S).find(|_| {
            let mut pcm = under_way.pop_front().unwrap();
            guard.on_playout(&mut pcm);
            under_way.push_back(pcm);
            guard.cut > 0.0
        });
        assert!(lowered.is_some(), "it goes on");
    }

    #[test]
    fn the_volume_comes_back_when_the_devices_are_apart() {
        let mut guard = FeedbackGuard::new();
        guard.found(1_000.0, LAP);
        assert_eq!(guard.cut, FIRST_CUT_DB);
        for frame in 0..40 * FRAMES_PER_S {
            let mut pcm: Vec<i16> = (0..FRAME_SAMPLES)
                .map(|i| (voice(frame * FRAME_SAMPLES + i) * 12_000.0) as i16)
                .collect();
            let sent = pcm.clone();
            guard.on_playout(&mut pcm);
            if frame == 39 * FRAMES_PER_S {
                assert_eq!(guard.cut, 0.0);
                assert!(pcm == sent, "still changed");
            }
        }
    }

    /// Play `sound` (sample number to value from -1 to 1) without a loop. Returns the largest
    /// lowering, and the number of changed frames.
    fn play_foreign(seconds: usize, sound: impl Fn(usize) -> f32) -> (f32, usize) {
        play_in_network(true, seconds, sound)
    }

    fn play_in_network(same: bool, seconds: usize, sound: impl Fn(usize) -> f32) -> (f32, usize) {
        let mut guard = FeedbackGuard::new();
        guard.set_same_network(same);
        let (mut cut, mut changed) = (0f32, 0);
        for frame in 0..seconds * FRAMES_PER_S {
            let pcm: Vec<i16> = (0..FRAME_SAMPLES)
                .map(|i| (sound(frame * FRAME_SAMPLES + i) * 12_000.0) as i16)
                .collect();
            let mut out = pcm.clone();
            guard.on_playout(&mut out);
            cut = cut.max(guard.cut);
            changed += usize::from(out != pcm);
        }
        (cut, changed)
    }

    /// Alarms, flutes and organs hold one pitch too.
    #[test]
    fn tones_from_elsewhere_are_not_lowered() {
        for hz in [440.0, 1_000.0, 2_730.0, 5_005.0] {
            let (cut, changed) = play_foreign(20, |n| sine(n, hz));
            assert_eq!(cut, 0.0, "{hz} Hz");
            // One test of two seconds, then the tone is known.
            assert!(
                changed <= 2 * FRAMES_PER_S,
                "{hz} Hz: {changed} frames changed"
            );
            let beeps = |n: usize| {
                if (n / 9_600).is_multiple_of(2) {
                    sine(n, hz)
                } else {
                    0.0
                }
            };
            assert_eq!(play_foreign(20, beeps).0, 0.0, "beeps at {hz} Hz");
        }
    }

    #[test]
    fn nothing_from_another_network_is_changed() {
        for hz in [440.0, 1_000.0, 2_730.0] {
            assert_eq!(play_in_network(false, 20, |n| sine(n, hz)), (0.0, 0));
        }
    }

    #[test]
    fn a_melody_is_not_lowered() {
        let notes = [
            523.25, 587.33, 659.25, 698.46, 783.99, 659.25, 880.0, 523.25,
        ];
        for note in [9_600, 24_000, 48_000] {
            let (cut, changed) = play_foreign(60, |n| sine(n, notes[n / note % notes.len()]));
            assert_eq!(cut, 0.0, "notes of {note} samples");
            assert!(changed < 15 * FRAMES_PER_S, "{changed} frames changed");
        }
    }

    /// A voice: harmonics of a pitch that moves.
    fn voice(n: usize) -> f32 {
        let t = n as f32 / SAMPLE_RATE_HZ as f32;
        // Phase of a pitch that swings by 25 Hz around 130 Hz.
        let phase = 130.0 * t - 25.0 * (t * 4.0).cos() / 4.0 / (2.0 * PI);
        let syllable = (t * 3.0 * 2.0 * PI).sin().max(0.0);
        let harmonic = |h: i32| (2.0 * PI * phase * h as f32).sin() / h as f32;
        (1..=20).map(harmonic).sum::<f32>() * syllable * 0.4
    }

    #[test]
    fn speech_is_played_exactly_as_it_came() {
        assert_eq!(play_foreign(20, voice), (0.0, 0));
    }

    #[test]
    fn the_shifter_moves_a_tone_up_and_keeps_its_loudness() {
        for hz in [300.0, 1_000.0, 4_000.0] {
            let mut shifter = Shifter::default();
            let mut spectrum = Spectrum::new();
            let mut out = Vec::new();
            for frame in 0..20 {
                let pcm = |i| sine(frame * FRAME_SAMPLES + i, hz) * 8_000.0;
                out = (0..FRAME_SAMPLES)
                    .map(|i| shifter.step(pcm(i)) as i16)
                    .collect();
                spectrum.push(&out);
            }
            let moved = spectrum.clear_tone().unwrap() - hz;
            assert!((moved - SHIFT_HZ).abs() < 1.5, "{hz} Hz moved by {moved}");
            let level = loudness_db(&out) - 20.0 * (8_000.0 / 32_768.0 / 2f32.sqrt()).log10();
            assert!(level.abs() < 0.5, "{hz} Hz: {level} dB");
        }
    }
}
