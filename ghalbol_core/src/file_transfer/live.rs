//! "Live" in a chat: both people see words as they are written, and hear each other for as long as
//! a button is held.
//!
//! It is on only when **both** have turned it on, and each device says once a second that it has.
//! Words and voice go only over a direct path or the same network ([`super::hub`]), never through
//! our server. Nothing of it is stored or logged: the words stand here in memory until it ends.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Without a sign of the other device for this long, it has turned it off.
const SIGN_LIMIT: Duration = Duration::from_secs(8);
/// The other person gets this long to agree, and the devices to find each other.
const MEET_LIMIT: Duration = Duration::from_secs(60);
/// A direct way that is lost gets this long to come back.
const WAY_LIMIT: Duration = Duration::from_secs(15);
/// A sign that was still on its way when it was turned off does not count.
const QUIET: Duration = Duration::from_secs(3);
/// Words that were sent stay in sight until the message itself is there.
const SENT_STAYS: Duration = Duration::from_secs(5);
const TALK_ENDS: Duration = Duration::from_millis(600);
/// Longer texts are shown from their end.
const MOST_CHARS: usize = 4000;

/// What the devices say to each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LiveSay {
    /// This person has it on.
    On,
    Off,
    /// All that stands in the message field. Newer words have a higher number.
    Words { number: u64, text: String },
    /// The words went as a message.
    Sent,
    /// 20 ms of voice (Opus).
    Voice(Vec<u8>),
}

impl LiveSay {
    pub(super) fn pack(&self) -> Vec<u8> {
        match self {
            Self::On => vec![1],
            Self::Off => vec![2],
            Self::Words { number, text } => {
                let from = text.char_indices().rev().nth(MOST_CHARS - 1).map_or(0, |(at, _)| at);
                [&[3][..], &number.to_be_bytes(), &text.as_bytes()[from..]].concat()
            }
            Self::Sent => vec![4],
            Self::Voice(packet) => [&[5][..], packet].concat(),
        }
    }

    pub(super) fn unpack(said: &[u8]) -> Option<Self> {
        let (kind, body) = said.split_first()?;
        Some(match kind {
            1 => Self::On,
            2 => Self::Off,
            3 => {
                let (number, text) = body.split_first_chunk::<8>()?;
                let text = std::str::from_utf8(text).ok()?;
                if text.chars().count() > MOST_CHARS {
                    return None;
                }
                Self::Words { number: u64::from_be_bytes(*number), text: text.to_string() }
            }
            4 => Self::Sent,
            5 => Self::Voice(body.to_vec()),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The other person turned it off.
    OtherSide,
    /// The other person did not agree.
    Declined,
    NoAnswer,
    /// The devices do not reach each other directly.
    NoDirectWay,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveStanding {
    #[default]
    Off,
    /// We have it on, the other person not yet.
    Asked,
    /// The other person has it on and we have not.
    Invited,
    /// Both have it on, and the devices look for a direct way.
    Connecting,
    On,
    /// It ended without us.
    Ended(Why),
}

/// "Live" with one person as the chat shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveView {
    pub standing: LiveStanding,
    /// What the other person is writing.
    pub words: String,
    /// The other person is speaking.
    pub talking: bool,
}

impl LiveView {
    pub fn is_on(&self) -> bool {
        self.standing == LiveStanding::On
    }
}

#[derive(Default)]
pub(super) struct Live {
    /// Since when we have it on.
    mine: Option<Instant>,
    /// The last sign that the other person has it on.
    theirs: Option<Instant>,
    /// It has been on for both.
    met: bool,
    /// Since when there is no direct way, while both have it on.
    no_way: Option<Instant>,
    quiet_until: Option<Instant>,
    ended: Option<Why>,
    words: String,
    number: u64,
    sent: Option<Instant>,
    talked: Option<Instant>,
}

impl Live {
    pub(super) fn turn_on(&mut self, now: Instant) {
        if self.mine.is_none() {
            *self = Self { mine: Some(now), theirs: self.theirs, ..Self::default() };
        }
    }

    /// Whether the other person has to hear of it.
    pub(super) fn turn_off(&mut self, now: Instant) -> bool {
        let tell = self.mine.is_some() || self.theirs(now);
        *self = Self { quiet_until: Some(now + QUIET), ..Self::default() };
        tell
    }

    pub(super) fn forget(&mut self) {
        *self = Self::default();
    }

    pub(super) fn is_mine(&self) -> bool {
        self.mine.is_some()
    }

    /// Both people have it on. Before that, neither device tells the other its address for it.
    pub(super) fn is_agreed(&self, now: Instant) -> bool {
        self.mine.is_some() && self.theirs(now)
    }

    /// One of the two has it on and waits for the other.
    pub(super) fn is_invitation(&self, now: Instant) -> bool {
        self.mine.is_some() != self.theirs(now)
    }

    #[cfg(test)]
    pub(super) fn asked_earlier(&mut self, by: Duration) {
        self.mine = self.mine.and_then(|at| at.checked_sub(by));
    }

    fn theirs(&self, now: Instant) -> bool {
        self.theirs.is_some_and(|at| now - at < SIGN_LIMIT)
    }

    fn end(&mut self, now: Instant, why: Why) {
        // Only who had it on is told how it ended.
        let ended = self.mine.map(|_| why);
        *self = Self { ended, quiet_until: Some(now + QUIET), ..Self::default() };
    }

    /// Returns voice to be played.
    pub(super) fn heard(&mut self, said: LiveSay, now: Instant) -> Option<Vec<u8>> {
        let both = self.is_agreed(now);
        match said {
            LiveSay::On if self.quiet_until.is_some_and(|until| now < until) && self.mine.is_none() => {}
            LiveSay::On => self.theirs = Some(now),
            LiveSay::Off => self.end(now, if self.theirs(now) { Why::OtherSide } else { Why::Declined }),
            LiveSay::Words { number, text } if both && number > self.number => {
                self.number = number;
                // An empty field after sending: the words stay until the message comes.
                if !(text.is_empty() && self.sent.is_some()) {
                    self.words = text;
                    self.sent = None;
                }
            }
            LiveSay::Sent if both => self.sent = Some(now),
            LiveSay::Voice(packet) if both => {
                self.talked = Some(now);
                return Some(packet);
            }
            _ => {}
        }
        None
    }

    /// `way`: a direct one; `reached`: any. Returns why it has just ended.
    pub(super) fn tick(&mut self, now: Instant, way: bool, reached: bool) -> Option<Why> {
        let mine = self.mine?;
        let theirs = self.theirs(now);
        self.met |= theirs && way;
        if theirs && !way {
            self.no_way.get_or_insert(now);
        } else {
            self.no_way = None;
        }
        let limit = if self.met { WAY_LIMIT } else { MEET_LIMIT / 2 };
        let why = if self.no_way.is_some_and(|since| now - since > limit) {
            Why::NoDirectWay
        } else if self.met && !theirs {
            if reached { Why::OtherSide } else { Why::NoDirectWay }
        } else if !theirs && now - mine > MEET_LIMIT {
            Why::NoAnswer
        } else {
            return None;
        };
        self.end(now, why);
        Some(why)
    }

    pub(super) fn view(&self, now: Instant, way: bool) -> LiveView {
        let standing = match (self.mine.is_some(), self.theirs(now)) {
            (true, true) if way => LiveStanding::On,
            (true, true) => LiveStanding::Connecting,
            (true, false) => LiveStanding::Asked,
            (false, true) => LiveStanding::Invited,
            (false, false) => self.ended.map_or(LiveStanding::Off, LiveStanding::Ended),
        };
        let gone = self.sent.is_some_and(|at| now - at > SENT_STAYS);
        LiveView {
            standing,
            words: if gone { String::new() } else { self.words.clone() },
            talking: self.talked.is_some_and(|at| now - at < TALK_ENDS),
        }
    }
}

static ON_CHANGE: OnceLock<fn()> = OnceLock::new();

/// `wake` is called, on any thread, when a [`LiveView`] has changed.
pub fn on_live_change(wake: fn()) {
    let _ = ON_CHANGE.set(wake);
}

pub(crate) fn changed() {
    if let Some(wake) = ON_CHANGE.get() {
        wake();
    }
}

pub(crate) fn start(peer: &str) -> Result<(), String> {
    let hub = super::running().ok_or("You are offline")?;
    // With one person at a time: there is one message field.
    for (other, view) in hub.live_peers() {
        if other != peer && !matches!(view.standing, LiveStanding::Off | LiveStanding::Invited) {
            hub.end_live(&other);
        }
    }
    hub.start_live(peer)
}

pub(crate) fn end(peer: &str) {
    if let Some(hub) = super::running() {
        hub.end_live(peer);
    }
}

pub(crate) fn view(peer: &str) -> LiveView {
    super::running().map(|hub| hub.live_view(peer)).unwrap_or_default()
}

/// Who would like to go live with us.
pub(crate) fn invitations() -> Vec<String> {
    let all = super::running().map(|hub| hub.live_peers()).unwrap_or_default();
    all.into_iter().filter(|(_, v)| v.standing == LiveStanding::Invited).map(|(peer, _)| peer).collect()
}

pub(crate) fn send(peer: &str, said: &LiveSay) -> bool {
    super::running().is_some_and(|hub| hub.send_live(peer, said))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn words(number: u64, text: &str) -> LiveSay {
        LiveSay::Words { number, text: text.into() }
    }

    #[test]
    fn everything_said_is_understood_and_long_words_are_cut_at_their_start() {
        for said in [LiveSay::On, LiveSay::Off, words(7, "ab \u{1F600}"), words(8, ""), LiveSay::Sent, LiveSay::Voice(vec![1, 2])] {
            assert_eq!(LiveSay::unpack(&said.pack()), Some(said));
        }
        let long = format!("start{}", "\u{e9}".repeat(MOST_CHARS));
        assert_eq!(LiveSay::unpack(&words(1, &long).pack()), Some(words(1, &long[5..])));
        assert_eq!(LiveSay::unpack(&[]), None);
        assert_eq!(LiveSay::unpack(&[3, 0, 0]), None);
        assert_eq!(LiveSay::unpack(&[99]), None);
    }

    #[test]
    fn nothing_is_shown_until_both_have_it_on() {
        let now = Instant::now();
        let mut live = Live::default();
        live.heard(LiveSay::On, now);
        assert_eq!(live.view(now, true).standing, LiveStanding::Invited);
        live.heard(words(1, "too early"), now);
        assert_eq!(live.heard(LiveSay::Voice(vec![1]), now), None);
        live.turn_on(now);
        assert_eq!(live.view(now, false).standing, LiveStanding::Connecting);
        assert_eq!(live.view(now, true), LiveView { standing: LiveStanding::On, ..LiveView::default() });

        live.heard(words(3, "hello"), now);
        live.heard(words(2, "hel"), now);
        assert_eq!(live.view(now, true).words, "hello");
        assert_eq!(live.heard(LiveSay::Voice(vec![1]), now), Some(vec![1]));
        assert!(live.view(now, true).talking && !live.view(now + SECOND, true).talking);
        // Sent: they stay until the message is there, or something new is written.
        live.heard(LiveSay::Sent, now);
        live.heard(words(4, ""), now);
        assert_eq!(live.view(now, true).words, "hello");
        assert_eq!(live.view(now + 6 * SECOND, true).words, "");
        live.heard(words(5, "n"), now);
        live.heard(words(6, ""), now);
        assert_eq!(live.view(now, true).words, "");
    }

    #[test]
    fn it_ends_for_both() {
        let now = Instant::now();
        let both = || {
            let mut live = Live::default();
            live.turn_on(now);
            live.heard(LiveSay::On, now);
            live.heard(words(1, "secret"), now);
            assert_eq!(live.tick(now, true, true), None);
            live
        };
        let mut live = both();
        assert!(live.turn_off(now));
        assert_eq!(live.view(now, true), LiveView::default());
        live.heard(LiveSay::On, now + SECOND);
        assert_eq!(live.view(now + SECOND, true).standing, LiveStanding::Off, "a late sign");
        live.heard(LiveSay::On, now + 4 * SECOND);
        assert_eq!(live.view(now + 4 * SECOND, true).standing, LiveStanding::Invited);

        let mut live = both();
        live.heard(LiveSay::Off, now);
        let ended = |why| LiveView { standing: LiveStanding::Ended(why), ..LiveView::default() };
        assert_eq!(live.view(now, true), ended(Why::OtherSide));
        let mut asked = Live::default();
        asked.turn_on(now);
        asked.heard(LiveSay::Off, now);
        assert_eq!(asked.view(now, true), ended(Why::Declined));
        let mut live = both();
        assert_eq!(live.tick(now + 9 * SECOND, true, true), Some(Why::OtherSide));
        assert_eq!(both().tick(now + 9 * SECOND, false, false), Some(Why::NoDirectWay));
        let mut live = both();
        for second in 1..=16 {
            live.heard(LiveSay::On, now + second * SECOND);
            assert_eq!(live.tick(now + second * SECOND, false, true), None);
            assert_eq!(live.view(now + second * SECOND, false).standing, LiveStanding::Connecting);
        }
        live.heard(LiveSay::On, now + 17 * SECOND);
        assert_eq!(live.tick(now + 17 * SECOND, false, true), Some(Why::NoDirectWay));
        assert_eq!(live.view(now + 17 * SECOND, false), ended(Why::NoDirectWay));

        let mut alone = Live::default();
        alone.turn_on(now);
        assert_eq!(alone.tick(now + 59 * SECOND, false, true), None);
        assert_eq!(alone.tick(now + 61 * SECOND, false, true), Some(Why::NoAnswer));
        // One who only was invited hears nothing of the end.
        let mut invited = Live::default();
        invited.heard(LiveSay::On, now);
        invited.heard(LiveSay::Off, now);
        assert_eq!(invited.view(now, true).standing, LiveStanding::Off);
    }
}
