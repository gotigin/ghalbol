//! Loudspeaker or not. A voice call is heard at the ear and a video call from the loudspeaker; a
//! connected headset comes before both, and the speaker button before everything. Each call starts
//! afresh.

use std::sync::{Mutex, MutexGuard};

/// Where the sound of the call can go and what was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Loudspeaker {
    /// The call is, or was at some point, a video call of ours: the device is not at the ear.
    video: bool,
    /// What the button said last, without a headset.
    chosen: Option<bool>,
    /// The button was pressed while this headset was connected.
    over_headset: bool,
    earpiece: bool,
    /// Android's type of the connected headset, or a number for the iPhone's.
    headset: Option<i32>,
}

impl Loudspeaker {
    const fn new(earpiece: bool) -> Self {
        Self { video: false, chosen: None, over_headset: false, earpiece, headset: None }
    }

    fn on(&self) -> bool {
        if self.headset.is_some() {
            self.over_headset
        } else {
            // A tablet or a computer has nothing to hold to the ear.
            self.chosen.unwrap_or(self.video || !self.earpiece)
        }
    }

    fn begin(&mut self, video: bool) {
        self.video = video;
        self.chosen = None;
        self.over_headset = false;
    }

    fn choose(&mut self, on: bool) {
        self.over_headset = on && self.headset.is_some();
        // Back to the headset says nothing about the time after it.
        self.chosen = (on || self.headset.is_none()).then_some(on);
    }

    #[cfg(any(test, target_os = "android", target_os = "ios"))]
    fn devices(&mut self, earpiece: bool, headset: Option<i32>) {
        self.earpiece = earpiece;
        if self.headset != headset {
            // One that has just been connected is used at once.
            self.headset = headset;
            self.over_headset = false;
        }
    }
}

static NOW: Mutex<Loudspeaker> = Mutex::new(Loudspeaker::new(cfg!(any(target_os = "android", target_os = "ios"))));

fn now() -> MutexGuard<'static, Loudspeaker> {
    NOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// A call starts: what was chosen in the last one is over.
pub fn begin_call(video: bool) {
    now().begin(video);
}

/// Our camera goes on in the call. True when this moves the sound.
pub fn call_has_video() -> bool {
    let mut now = now();
    let before = now.on();
    now.video = true;
    now.on() != before
}

/// The speaker button.
pub fn choose_loudspeaker(on: bool) {
    now().choose(on);
}

/// On a computer: whether the call is heard at all.
pub fn loudspeaker_on() -> bool {
    now().on()
}

/// There is something else than the loudspeaker to hear the call from. A computer has always the
/// choice, because the button silences the call there.
pub fn loudspeaker_is_a_choice() -> bool {
    let now = now();
    cfg!(not(any(target_os = "android", target_os = "ios"))) || now.earpiece || now.headset.is_some()
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub(super) fn found_devices(earpiece: bool, headset: Option<i32>) -> bool {
    let mut now = now();
    now.devices(earpiece, headset);
    now.on()
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub(super) fn known_headset() -> Option<i32> {
    now().headset
}

/// Where the sound of a voice note goes on Android, which sends all sound to the ear while any app
/// has the phone in call mode. Some apps leave it so when their call is over.
#[cfg(any(test, target_os = "android"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteWay {
    /// Android's id of the device to use, when Android must not choose.
    pub device: Option<i32>,
    pub at_ear: bool,
    /// Headphones or something else are connected, and Android chooses.
    pub outside: bool,
    /// There is an earpiece and a loudspeaker to choose from.
    pub choice: bool,
}

/// What the phone does while a voice note starts.
#[cfg(any(test, target_os = "android"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Around {
    Nothing,
    /// The phone is in call mode, and there is no call.
    LeftBehind,
    /// A call of ours or of another app, heard from the loudspeaker or not.
    Call { loud: bool },
}

#[cfg(any(test, target_os = "android"))]
impl NoteWay {
    /// Loud, unless the person `chose` the ear. In a call the note stays with the call's sound until
    /// they choose: from the loudspeaker the other person would hear it too. `outputs`: Android's
    /// ids and types.
    pub(super) fn find(around: Around, outputs: &[(i32, i32)], chose_ear: Option<bool>) -> Self {
        const EARPIECE: i32 = 1;
        const SPEAKER: i32 = 2;
        /// Those two, the phone network, and the loudspeaker for alarms.
        const BUILT_IN: [i32; 4] = [EARPIECE, SPEAKER, 18, 24];
        if outputs.iter().any(|(_, kind)| !BUILT_IN.contains(kind)) {
            return Self { outside: true, ..Self::default() };
        }
        let id = |kind| outputs.iter().find(|(_, k)| *k == kind).map(|(id, _)| *id);
        let (Some(earpiece), Some(speaker)) = (id(EARPIECE), id(SPEAKER)) else {
            return Self::default();
        };
        let (device, at_ear) = match (chose_ear, around) {
            (Some(true), _) => (Some(earpiece), true),
            // By name also without any call: Android leaves the ear only after a moment.
            (Some(false), _) | (None, Around::LeftBehind) => (Some(speaker), false),
            (None, Around::Nothing) => (None, false),
            (None, Around::Call { loud }) => (None, !loud),
        };
        Self { device, at_ear, outside: false, choice: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Android's ids and types of earpiece, loudspeaker and phone network.
    const PHONE: [(i32, i32); 3] = [(3, 1), (4, 2), (9, 18)];

    fn note(around: Around, chose_ear: Option<bool>) -> (Option<i32>, bool) {
        let way = NoteWay::find(around, &PHONE, chose_ear);
        assert!(way.choice && !way.outside);
        (way.device, way.at_ear)
    }

    #[test]
    fn a_voice_note_is_loud_unless_there_is_a_call() {
        assert_eq!(note(Around::Nothing, None), (None, false));
        assert_eq!(note(Around::LeftBehind, None), (Some(4), false));
        assert_eq!(note(Around::Call { loud: false }, None), (None, true));
        assert_eq!(note(Around::Call { loud: true }, None), (None, false));
    }

    #[test]
    fn the_person_moves_a_voice_note_to_the_ear_and_back() {
        let calls = [Around::Call { loud: false }, Around::Call { loud: true }];
        for around in [Around::Nothing, Around::LeftBehind].into_iter().chain(calls) {
            assert_eq!(note(around, Some(true)), (Some(3), true));
            assert_eq!(note(around, Some(false)), (Some(4), false));
        }
    }

    #[test]
    fn headphones_come_first_and_a_tablet_has_no_choice() {
        // Bluetooth music, wired headphones, a hearing aid.
        for kind in [8, 4, 23] {
            let connected = [PHONE.as_slice(), &[(12, kind)]].concat();
            let way = NoteWay::find(Around::LeftBehind, &connected, Some(true));
            assert_eq!(way, NoteWay { outside: true, ..NoteWay::default() });
        }
        assert_eq!(NoteWay::find(Around::Nothing, &[(4, 2)], Some(true)), NoteWay::default());
    }

    const WIRED: Option<i32> = Some(3);

    fn call(earpiece: bool, video: bool) -> Loudspeaker {
        let mut l = Loudspeaker::new(earpiece);
        l.begin(video);
        l
    }

    #[test]
    fn voice_is_at_the_ear_and_video_is_loud() {
        assert!(!call(true, false).on());
        assert!(call(true, true).on());
        // Nothing to hold to the ear.
        assert!(call(false, false).on());
    }

    #[test]
    fn a_camera_that_goes_on_makes_it_loud_unless_the_button_was_used() {
        let mut l = call(true, false);
        l.video = true;
        assert!(l.on());
        let mut l = call(true, false);
        l.choose(true);
        l.choose(false);
        l.video = true;
        assert!(!l.on());
    }

    #[test]
    fn the_next_call_starts_afresh() {
        let mut l = call(true, false);
        l.choose(true);
        assert!(l.on());
        l.begin(false);
        assert!(!l.on());
        l.begin(true);
        l.choose(false);
        l.begin(true);
        assert!(l.on());
    }

    #[test]
    fn a_headset_comes_first_and_the_button_before_it() {
        for video in [false, true] {
            let mut l = call(true, video);
            l.devices(true, WIRED);
            assert!(!l.on());
            l.choose(true);
            assert!(l.on());
            l.devices(true, WIRED);
            assert!(l.on(), "still the same headset");
            l.choose(false);
            assert!(!l.on());
            l.devices(true, None);
            assert_eq!(l.on(), video, "as without a headset");
        }
    }

    #[test]
    fn a_headset_connected_later_is_used_and_the_choice_comes_back_after_it() {
        let mut l = call(true, false);
        l.choose(true);
        l.devices(true, WIRED);
        assert!(!l.on());
        l.devices(true, None);
        assert!(l.on());
    }
}
