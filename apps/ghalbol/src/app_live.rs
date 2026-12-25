//! "Live" in the open chat: both people see words as they are written, and hear each other while a
//! button is held. What it needs and what ends it: `ghalbol_core::file_transfer::live`.
//!
//! It is on only while its chat is on the screen, and nothing of it is kept.

use ghalbol_core::host::{self, LiveEnd, LiveMicrophone, LiveStanding, LiveView};
use makepad_widgets::event::TouchState;
use makepad_widgets::*;
use unicode_segmentation::UnicodeSegmentation;

use crate::App;
use crate::app_call::AfterQuestion;
use crate::chat_helpers::roster_title_for_key;
use crate::i18n;

/// The box beside the message field is small: it shows the end of what the other person writes.
const LINES: usize = 4;
/// On a phone in landscape.
const LINES_LOW: usize = 2;
/// What fits into the lines, as Latin letters. In landscape the chat stands beside the chat list.
const CHARS: usize = 240;
const CHARS_LOW: usize = 50;
/// With the keyboard as well there is one line (`show_last_words`), and the buttons beside it are
/// lower.
const AGREE_BUTTON: f64 = 44.0;
const END_BUTTON: f64 = 40.0;
const BUTTON_CRAMPED: f64 = 32.0;
/// A longer name would push out what is said about the person.
const NAME: usize = 18;
/// A window lower than this is a phone in landscape.
const LOW: f64 = 480.0;

/// The room for the bar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Room {
    #[default]
    Plenty,
    /// A phone in landscape.
    Low,
    /// With the keyboard as well.
    Cramped,
}

#[derive(Default)]
pub(crate) struct LiveChat {
    /// What the other person was shown last of the message field, or what stood there before.
    said: String,
    on: bool,
    /// The bar as it is on screen.
    painted: Painted,
    /// It needs the room of the buttons for calls and the menu too (`fit_composer`).
    pub(crate) tight: bool,
    invited_by: Vec<String>,
    hold: Hold,
    /// The finger holds "Hold to talk".
    talk: Talk,
}

/// The one finger or mouse button that is known to be down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Finger {
    Mouse,
    Touch(u64),
}

#[derive(Default)]
struct Hold {
    finger: Option<Finger>,
    /// See [`host::touches_lost`].
    lost: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Talk {
    #[default]
    No,
    /// The other person speaks; ours begins when they have finished.
    Waits,
    Speaks,
}

impl Hold {
    /// Every event passes here before anything else hears of it. When in doubt no finger is down.
    fn watch(&mut self, event: &Event) {
        match event {
            Event::MouseDown(e) => self.finger = e.button.is_primary().then_some(Finger::Mouse),
            Event::TouchUpdate(e) => self.touches(e.touches.iter().map(|t| (t.uid, t.state))),
            Event::MouseUp(_)
            | Event::ClearHover
            | Event::BackPressed { .. }
            | Event::WindowLostFocus(_)
            | Event::Pause
            | Event::Background
            | Event::Shutdown => self.finger = None,
            _ => {}
        }
    }

    fn touches(&mut self, touches: impl Iterator<Item = (u64, TouchState)>) {
        let touches: Vec<_> = touches.collect();
        self.finger = match touches[..] {
            // A second finger beside the first one, or in the place of one that was lost, is not it.
            [(uid, TouchState::Start)] => Some(Finger::Touch(uid)),
            _ => self.finger.filter(|finger| {
                touches.iter().any(|&(uid, state)| {
                    *finger == Finger::Touch(uid) && matches!(state, TouchState::Move | TouchState::Stable)
                })
            }),
        };
    }

    /// `lost`: how often Android has taken the fingers away so far.
    fn is_down(&mut self, lost: i32) -> bool {
        if lost != self.lost {
            self.lost = lost;
            self.finger = None;
        }
        self.finger.is_some()
    }
}

/// What comes next for a finger on the button. `allowed`: it is still there, and nothing else has
/// come in front of the chat.
fn next_talk(talk: Talk, allowed: bool, microphone: LiveMicrophone, theirs: bool) -> Talk {
    match talk {
        _ if !allowed => Talk::No,
        Talk::No => Talk::No,
        Talk::Waits if theirs => Talk::Waits,
        Talk::Waits => Talk::Speaks,
        Talk::Speaks if microphone != LiveMicrophone::Off => Talk::Speaks,
        // Both began at once, and it is the other person's turn.
        Talk::Speaks if theirs => Talk::Waits,
        // It closed by itself: a new press is needed.
        Talk::Speaks => Talk::No,
    }
}

#[derive(Default, PartialEq)]
struct Painted {
    shown: bool,
    line: String,
    room: Room,
    words: String,
    agree: bool,
    talk: Option<String>,
    /// Our microphone is open: said in red over the button.
    microphone: bool,
}

fn tail(words: &str, lines: usize, chars: usize) -> String {
    let words = words.trim_end();
    let line = words.char_indices().rev().filter(|(_, c)| *c == '\n').nth(lines - 1).map_or(0, |(at, _)| at + 1);
    let mut width = 0;
    let from = words
        .char_indices()
        .rev()
        .take_while(|(_, c)| {
            // Chinese, Japanese and Korean letters are twice as wide.
            width += if *c >= '\u{1100}' { 2 } else { 1 };
            width <= chars
        })
        .last()
        .map_or(words.len(), |(at, _)| at);
    // Not between a letter and its marks.
    let from = words.grapheme_indices(true).map(|(at, _)| at).find(|at| *at >= from).unwrap_or(words.len());
    match line.max(from) {
        0 => words.to_string(),
        from => format!("… {}", &words[from..]),
    }
}

fn short_name(name: &str) -> String {
    // Not between a letter and its marks: only whole words are left out, or a very long one is cut.
    if name.chars().count() <= NAME {
        return name.to_string();
    }
    let end = name.char_indices().nth(NAME).map_or(name.len(), |(at, _)| at);
    let end = name[..end].rfind(char::is_whitespace).filter(|at| *at > 0).unwrap_or(end);
    format!("{}…", name[..end].trim_end())
}

/// `arrived`: the last message of the other person.
fn paint(view: &LiveView, name: &str, arrived: Option<&str>, microphone: LiveMicrophone, room: Room) -> Painted {
    let name = &short_name(name);
    let named = |key: &str| i18n::trf(key, &[("name", name)]);
    let line = match view.standing {
        LiveStanding::Off | LiveStanding::Ended(_) => return Painted::default(),
        LiveStanding::Asked => named("live_asked"),
        LiveStanding::Invited => named("live_invited"),
        LiveStanding::Connecting => i18n::tr("file_no_direct"),
        LiveStanding::On => named("live_on"),
    };
    // The button gives way too.
    let button = view.is_on() && room != Room::Cramped;
    // The message itself is there now.
    let words = if arrived.is_some_and(|text| text.trim() == view.words.trim()) { "" } else { &view.words };
    Painted {
        shown: true,
        line,
        room,
        words: match room {
            Room::Plenty => tail(words, LINES, CHARS),
            Room::Low => tail(words, LINES_LOW, CHARS_LOW),
            Room::Cramped => tail(words, 1, CHARS_LOW),
        },
        agree: view.standing == LiveStanding::Invited,
        talk: button.then(|| if view.talking {
            format!("\u{f028}   {}", named("live_speaks"))
        } else {
            i18n::tr("live_talk")
        }),
        microphone: button && microphone == LiveMicrophone::On,
    }
}

impl App {
    pub(crate) fn push_live_texts(&self, cx: &mut Cx) {
        for id in [ids!(menu_live_button), ids!(live_agree_button)] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr("live_start"));
        }
        let on = format!("\u{f130}   {}", i18n::tr("msg_microphone_on"));
        self.ui.label(cx, ids!(live_microphone_line)).set_text(cx, &on);
    }

    pub(crate) fn on_live_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let start = self.ui.button(cx, ids!(menu_live_button)).clicked(actions);
        if start {
            self.set_chat_menu_open(cx, false);
        }
        if start || self.ui.button(cx, ids!(live_agree_button)).clicked(actions) {
            if let Err(e) = host::start_live(&self.open_peer) {
                self.show_chat_error(cx, e);
            }
            self.sync_live(cx);
        }
        if self.ui.button(cx, ids!(live_end_button)).clicked(actions) {
            host::end_live(&self.open_peer);
            self.sync_live(cx);
        }
        let talk = self.ui.button(cx, ids!(live_talk_button));
        if talk.pressed(actions) {
            self.talk_live(cx);
        }
        if talk.clicked(actions) || talk.released(actions) {
            self.stop_live_talk(cx);
        }
    }

    fn talk_live(&mut self, cx: &mut Cx) {
        // A press from the keyboard holds nothing.
        if !self.live_chat.hold.is_down(host::touches_lost()) {
            return;
        }
        if self.call_open || host::voice_note_recording() {
            self.show_chat_error(cx, i18n::tr("msg_microphone_unavailable"));
            return;
        }
        if self.ask_first(true, false, AfterQuestion::VoiceNote) {
            return;
        }
        host::stop_voice_play();
        // One at a time: the speaker of this device would come back through its microphone.
        self.live_chat.talk = Talk::Waits;
        self.keep_talking(cx);
    }

    /// Before anything else hears of an event.
    pub(crate) fn watch_live_finger(&mut self, event: &Event) {
        self.live_chat.hold.watch(event);
    }

    /// After every event, and at least with every poll: the microphone is open only while a finger
    /// is known to hold the button and nothing has come in front of it.
    pub(crate) fn keep_talking(&mut self, cx: &mut Cx) {
        if self.live_chat.painted.talk.is_none() && self.live_chat.talk == Talk::No {
            return;
        }
        // Also before a press, so that a touch lost earlier does not count against it.
        let held = self.live_chat.hold.is_down(host::touches_lost());
        if self.live_chat.talk == Talk::No {
            return;
        }
        let allowed = held
            && self.live_in_sight()
            && !self.call_open
            && !self.ui_locked
            && !self.only_chat
            && !self.chat_menu_open
            && self.message_menu.is_empty()
            && self.live_chat.painted.talk.is_some();
        let view = host::live_view(&self.open_peer);
        let before = self.live_chat.talk;
        let next = next_talk(before, allowed && view.is_on(), host::live_microphone(), view.talking);
        if next == Talk::No {
            self.stop_live_talk(cx);
            return;
        }
        self.live_chat.talk = next;
        match (before, next) {
            (Talk::Waits, Talk::Speaks) => {
                host::live_talk(&self.open_peer);
                self.sync_live(cx);
            }
            (_, Talk::Speaks) => host::live_still_held(),
            _ => {}
        }
    }

    pub(crate) fn stop_live_talk(&mut self, cx: &mut Cx) {
        host::live_stop_talking();
        if self.live_chat.talk != Talk::No {
            self.live_chat.talk = Talk::No;
            // It may never hear that the finger is gone.
            self.ui.button(cx, ids!(live_talk_button)).reset_hover(cx);
        }
        if self.live_chat.painted.microphone {
            self.live_chat.painted.microphone = false;
            self.show_live_bar(cx);
        }
    }

    fn live_in_sight(&self) -> bool {
        self.page.is_empty() && self.hub_tab == 0 && (self.shell_split || self.narrow_show_room)
    }

    /// A finger that begins on "Hold to talk" does not leave the chat.
    pub(crate) fn on_talk_button(&self, cx: &mut Cx, at: Vec2d) -> bool {
        self.live_chat.painted.talk.is_some() && self.ui.button(cx, ids!(live_talk_button)).area().rect(cx).contains(at)
    }

    /// The chat is left, the app locked or out of sight.
    pub(crate) fn end_live(&mut self) {
        let standing = host::live_view(&self.open_peer).standing;
        if !matches!(standing, LiveStanding::Off | LiveStanding::Invited) {
            host::end_live(&self.open_peer);
        }
        self.live_chat.on = false;
        self.live_chat.said.clear();
    }

    /// Say what is written here, and show what is written there.
    pub(crate) fn sync_live(&mut self, cx: &mut Cx) {
        if self.session.is_none() || self.ui_locked {
            return;
        }
        let invited_by = host::live_invitations();
        if invited_by != self.live_chat.invited_by {
            self.live_chat.invited_by = invited_by;
            self.roster_ver = u64::MAX;
        }
        if let Some(e) = host::take_live_refused() {
            self.show_chat_error(cx, e);
        }
        if !self.live_in_sight() || self.only_chat {
            self.end_live();
        }
        let view = host::live_view(&self.open_peer);
        self.say_live_words(cx, view.is_on());
        let name = roster_title_for_key(&self.roster_rows, &self.open_peer).unwrap_or_default();
        if let LiveStanding::Ended(why) = view.standing {
            host::end_live(&self.open_peer);
            let told = match why {
                LiveEnd::OtherSide => i18n::trf("live_ended", &[("name", &name)]),
                LiveEnd::Declined => i18n::trf("live_declined", &[("name", &name)]),
                LiveEnd::NoAnswer => i18n::trf("msg_call_no_answer", &[("kind", "Live")]),
                LiveEnd::NoDirectWay => i18n::tr("live_no_way"),
            };
            self.show_call_line(cx, told);
        }
        let arrived = self.chat_rows.iter().rev().find_map(|row| row.inbound_text());
        let bar = paint(&view, &name, arrived, host::live_microphone(), self.live_room());
        if bar != self.live_chat.painted {
            self.live_chat.painted = bar;
            self.show_live_bar(cx);
        }
    }

    fn say_live_words(&mut self, cx: &mut Cx, on: bool) {
        // What stood there before is not shown to anybody until it is changed.
        if on != self.live_chat.on {
            self.live_chat.on = on;
            self.live_chat.said = self.ui.text_input(cx, ids!(composer)).text();
        }
        // An earlier message that is being changed is not a new one.
        if !on || self.editing.is_some() {
            return;
        }
        let text = self.ui.text_input(cx, ids!(composer)).text();
        if text != self.live_chat.said && host::live_words(&self.open_peer, &text) {
            self.live_chat.said = text;
        }
    }

    fn live_room(&self) -> Room {
        if self.cramped {
            Room::Cramped
        } else if (if self.keyboard_up { self.keyboard_free } else { self.window_height }) < LOW {
            Room::Low
        } else {
            Room::Plenty
        }
    }

    /// Whether the bar needs the room of rows that can be done without.
    pub(crate) fn live_needs_room(&self) -> bool {
        self.live_chat.painted.shown && self.live_chat.painted.room != Room::Plenty
    }

    pub(crate) fn show_live_bar(&mut self, cx: &mut Cx) {
        self.show_chat_rows(cx);
        let bar = &self.live_chat.painted;
        let low = bar.room != Room::Plenty;
        let cramped = bar.room == Room::Cramped;
        // The words say as well that it is on.
        let line = !(low && !bar.words.is_empty());
        for (id, shown) in [
            (ids!(live_bar), bar.shown),
            (ids!(live_line), line && !low),
            (ids!(live_line_low), line && low),
            (ids!(live_agree_button), bar.agree),
            (ids!(live_words), !bar.words.is_empty() && !cramped),
            (ids!(live_words_row), !bar.words.is_empty() && cramped),
            // Without the button its row would still take room.
            (ids!(live_talk_row), bar.talk.is_some()),
            (ids!(live_talk_button), bar.talk.is_some()),
            (ids!(live_microphone), bar.microphone),
        ] {
            self.ui.widget(cx, id).set_visible(cx, shown);
        }
        for id in [ids!(live_line), ids!(live_line_low)] {
            self.ui.label(cx, id).set_text(cx, &bar.line);
        }
        for id in [ids!(live_words), ids!(live_words_low)] {
            self.ui.label(cx, id).set_text(cx, &bar.words);
        }
        for (id, height) in [(ids!(live_agree_button), AGREE_BUTTON), (ids!(live_end_button), END_BUTTON)] {
            let height = if cramped { BUTTON_CRAMPED } else { height };
            let mut button = self.ui.widget(cx, id);
            script_apply_eval!(cx, button, { height: #(height) });
        }
        let (top, bottom) = if cramped { (0.0, 0.0) } else { (2.0, 4.0) };
        let mut around = self.ui.widget(cx, ids!(live_bar));
        script_apply_eval!(cx, around, { padding: mod.prelude.widgets.Inset{left: 12.0 right: 2.0 top: #(top) bottom: #(bottom)} });
        if let Some(talk) = &bar.talk {
            self.ui.button(cx, ids!(live_talk_button)).set_text(cx, talk);
        }
        self.ui.view(cx, ids!(chat_col)).redraw(cx);
    }

    /// After a draw: words wider than their one line are moved to the left, so that the last ones are
    /// seen in every script and at every width.
    pub(crate) fn show_last_words(&mut self, cx: &mut Cx) {
        if self.live_chat.painted.room != Room::Cramped || self.live_chat.painted.words.is_empty() {
            return;
        }
        let row = self.ui.view(cx, ids!(live_words_row));
        let room = row.area().rect(cx).size.x;
        // Not drawn yet.
        if room <= 0.0 {
            return;
        }
        // The area of a label is that of its first letter.
        let words = self.ui.label(cx, ids!(live_words_low)).borrow().map_or(0.0, |label| {
            let text = &self.live_chat.painted.words;
            let laid_out = label.draw_text.layout(cx, 0.0, 0.0, None, false, Align::default(), text);
            f64::from(laid_out.size_in_lpxs.width * label.draw_text.font_scale)
        });
        let past = (words - room).max(0.0).ceil();
        if let Some(mut row) = row.borrow_mut()
            && row.layout.scroll.x != past
        {
            row.layout.scroll.x = past;
            row.redraw(cx);
        }
    }

    pub(crate) fn is_invited_live(&self, peer: &str) -> bool {
        self.live_chat.invited_by.iter().any(|by| ghalbol_core::same_contact_identity(by, peer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(standing: LiveStanding, words: &str, talking: bool) -> LiveView {
        LiveView { standing, words: words.into(), talking }
    }

    #[test]
    fn long_words_are_shown_from_their_end() {
        assert_eq!(tail("short \n", LINES, CHARS), "short");
        assert_eq!(tail("1\n2\n3\n4", LINES, CHARS), "1\n2\n3\n4");
        assert_eq!(tail("1\n2\n3\n4\n5", LINES, CHARS), "… 2\n3\n4\n5");
        let long = tail(&"é".repeat(CHARS + 1), LINES, CHARS);
        assert_eq!(long.chars().count(), CHARS + 2);
        assert_eq!(tail(&"字".repeat(40), LINES_LOW, CHARS_LOW).chars().count(), CHARS_LOW / 2 + 2);
        assert_eq!(tail("", LINES_LOW, CHARS_LOW), "");
        // The first letter that would be cut is "व्य".
        assert_eq!(tail("व्यक्ति", 1, 6), "… क्ति");
    }

    #[test]
    fn the_bar_shows_what_can_be_done() {
        assert!(!paint(&view(LiveStanding::Off, "", false), "Kim", None, LiveMicrophone::Off, Room::Plenty).shown);
        let invited = paint(&view(LiveStanding::Invited, "", false), "Kim", None, LiveMicrophone::Off, Room::Plenty);
        assert!(invited.agree && invited.talk.is_none() && invited.line.contains("Kim"));
        let on = view(LiveStanding::On, "hello ", true);
        assert_eq!(paint(&on, "Kim", Some("before"), LiveMicrophone::Off, Room::Plenty).words, "hello");
        assert_eq!(paint(&on, "Kim", Some("hello"), LiveMicrophone::Off, Room::Plenty).words, "", "the message has arrived");
        assert!(paint(&on, "Kim", None, LiveMicrophone::Off, Room::Plenty).talk.unwrap().contains("Kim"));
        let quiet = view(LiveStanding::On, "", false);
        assert!(!paint(&quiet, "Kim", None, LiveMicrophone::Opening, Room::Plenty).microphone, "it hears nothing yet");
        assert!(paint(&quiet, "Kim", None, LiveMicrophone::On, Room::Plenty).microphone);
        let long = LiveView { words: "1\n2\n3".into(), ..on };
        let cramped = paint(&long, "Kim", None, LiveMicrophone::On, Room::Cramped);
        assert!(cramped.talk.is_none() && !cramped.microphone && cramped.words == "… 3", "one line");
        let low = paint(&long, "Kim", None, LiveMicrophone::Off, Room::Low);
        assert!(low.talk.is_some() && low.words == "… 2\n3");
    }

    #[test]
    fn a_long_name_leaves_room_for_what_is_said() {
        assert_eq!(short_name("Kim"), "Kim");
        assert_eq!(short_name("Bartholomew Featherstonehaugh"), "Bartholomew…");
        assert_eq!(short_name(&"x".repeat(40)), format!("{}…", "x".repeat(NAME)));
        assert_eq!(short_name("श्रीमती राजलक्ष्मी वेंकटरमण"), "श्रीमती…");
    }

    fn mouse_down(button: MouseButton) -> Event {
        Event::MouseDown(event::MouseDownEvent {
            abs: dvec2(1.0, 1.0),
            button,
            window_id: CxWindowPool::id_zero(),
            modifiers: KeyModifiers::default(),
            handled: Default::default(),
            time: 0.0,
        })
    }

    fn held() -> Hold {
        let mut hold = Hold::default();
        hold.watch(&mouse_down(MouseButton::PRIMARY));
        assert!(hold.is_down(0));
        hold
    }

    #[test]
    fn whatever_takes_the_finger_away_is_noticed() {
        let window = CxWindowPool::id_zero();
        let up = Event::MouseUp(event::MouseUpEvent {
            abs: dvec2(900.0, 900.0),
            button: MouseButton::PRIMARY,
            window_id: window,
            modifiers: KeyModifiers::default(),
            time: 0.0,
        });
        for gone in [up, Event::WindowLostFocus(window), Event::Pause, Event::Background, Event::Shutdown] {
            let mut hold = held();
            hold.watch(&Event::Signal);
            assert!(hold.is_down(0));
            hold.watch(&gone);
            assert!(!hold.is_down(0), "{gone:?}");
        }
        let mut hold = held();
        assert!(!hold.is_down(1), "Android took it away");
        hold.watch(&mouse_down(MouseButton::PRIMARY));
        assert!(hold.is_down(1), "the next one counts again");
        let mut hold = Hold::default();
        assert!(!hold.is_down(5));
        hold.watch(&mouse_down(MouseButton::PRIMARY));
        assert!(hold.is_down(5), "lost before this press");
        hold.watch(&mouse_down(MouseButton::SECONDARY));
        assert!(!hold.is_down(1));
    }

    #[test]
    fn a_finger_counts_until_it_is_lifted_lost_or_replaced() {
        use TouchState::{Move, Stable, Start, Stop};
        let after = |updates: &[&[(u64, TouchState)]]| {
            let mut hold = Hold::default();
            for touches in updates {
                hold.touches(touches.iter().copied());
            }
            hold.finger
        };
        let first = Some(Finger::Touch(1));
        assert_eq!(after(&[&[(1, Start)]]), first);
        assert_eq!(after(&[&[(1, Start)], &[(1, Move)], &[(1, Stable)]]), first);
        assert_eq!(after(&[&[(1, Start)], &[(1, Move), (2, Start)], &[(1, Move), (2, Stop)]]), first);
        assert_eq!(after(&[&[(1, Start)], &[(1, Stop)]]), None);
        assert_eq!(after(&[&[(1, Start)], &[(1, Move), (2, Start)], &[(1, Stop), (2, Move)], &[(2, Move)]]), None);
        assert_eq!(after(&[&[(1, Start)], &[(2, Move)]]), None, "it is not there any more");
        assert_eq!(after(&[&[(1, Move)]]), None, "nobody saw it come");
    }

    #[test]
    fn one_speaks_at_a_time_and_only_with_a_finger_on_the_button() {
        use LiveMicrophone::{Off, On, Opening};
        assert_eq!(next_talk(Talk::Waits, true, Off, false), Talk::Speaks);
        for microphone in [Opening, On] {
            assert_eq!(next_talk(Talk::Speaks, true, microphone, false), Talk::Speaks);
        }
        assert_eq!(next_talk(Talk::Waits, true, Off, true), Talk::Waits, "their turn");
        assert_eq!(next_talk(Talk::Speaks, true, Off, true), Talk::Waits, "both began at once");
        assert_eq!(next_talk(Talk::Speaks, true, Off, false), Talk::No, "it closed by itself");
        for talk in [Talk::No, Talk::Waits, Talk::Speaks] {
            assert_eq!(next_talk(talk, false, On, false), Talk::No);
        }
        assert_eq!(next_talk(Talk::No, true, Off, false), Talk::No, "never without a press");
    }
}
