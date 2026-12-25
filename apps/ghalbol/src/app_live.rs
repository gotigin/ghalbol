//! "Live" in the open chat: both people see words as they are written, and hear each other while a
//! button is held. What it needs and what ends it: `ghalbol_core::file_transfer::live`.
//!
//! It is on only while its chat is on the screen, and nothing of it is kept.

use ghalbol_core::host::{self, LiveEnd, LiveStanding, LiveView};
use makepad_widgets::*;

use crate::App;
use crate::app_call::AfterQuestion;
use crate::chat_helpers::roster_title_for_key;
use crate::i18n;

/// The box beside the message field is small: it shows the end of what the other person writes.
const LINES: usize = 4;
/// Beside the keyboard in landscape.
const LINES_CRAMPED: usize = 2;
const CHARS: usize = 240;

#[derive(Default)]
pub(crate) struct LiveChat {
    /// What the other person was shown last of the message field, or what stood there before.
    said: String,
    on: bool,
    /// The bar as it is on screen.
    painted: Painted,
    invited_by: Vec<String>,
}

#[derive(Default, PartialEq)]
struct Painted {
    shown: bool,
    line: String,
    words: String,
    agree: bool,
    talk: Option<String>,
}

fn tail(words: &str, lines: usize) -> String {
    let words = words.trim_end();
    let line = words.char_indices().rev().filter(|(_, c)| *c == '\n').nth(lines - 1).map_or(0, |(at, _)| at + 1);
    let chars = words.char_indices().rev().nth(lines * CHARS / LINES - 1).map_or(0, |(at, _)| at);
    match line.max(chars) {
        0 => words.to_string(),
        from => format!("… {}", &words[from..]),
    }
}

/// `arrived`: the last message of the other person. `cramped`: the keyboard leaves little room.
fn paint(view: &LiveView, name: &str, arrived: Option<&str>, cramped: bool) -> Painted {
    let named = |key: &str| i18n::trf(key, &[("name", name)]);
    let line = match view.standing {
        LiveStanding::Off | LiveStanding::Ended(_) => return Painted::default(),
        LiveStanding::Asked => named("live_asked"),
        LiveStanding::Invited => named("live_invited"),
        LiveStanding::Connecting => i18n::tr("file_no_direct"),
        LiveStanding::On => named("live_on"),
    };
    let on = view.is_on();
    // The message itself is there now.
    let words = if arrived.is_some_and(|text| text.trim() == view.words.trim()) { "" } else { &view.words };
    Painted {
        shown: true,
        line,
        words: tail(words, if cramped { LINES_CRAMPED } else { LINES }),
        agree: view.standing == LiveStanding::Invited,
        talk: (on && !cramped).then(|| if view.talking { format!("\u{f028}   {name}") } else { i18n::tr("live_talk") }),
    }
}

impl App {
    pub(crate) fn push_live_texts(&self, cx: &mut Cx) {
        for id in [ids!(menu_live_button), ids!(live_agree_button)] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr("live_start"));
        }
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
            host::live_stop_talking();
        }
    }

    fn talk_live(&mut self, cx: &mut Cx) {
        // One at a time: the speaker of this device would come back through its microphone.
        if host::live_view(&self.open_peer).talking {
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
        if let Err(e) = host::live_talk(&self.open_peer) {
            self.show_chat_error(cx, e);
        }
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
        let in_sight = self.page.is_empty() && self.hub_tab == 0 && (self.shell_split || self.narrow_show_room);
        if !in_sight || self.only_chat {
            self.end_live();
        }
        let view = host::live_view(&self.open_peer);
        self.say_live_words(cx, view.is_on());
        let name = roster_title_for_key(&self.roster_rows, &self.open_peer).unwrap_or_default();
        if let LiveStanding::Ended(why) = view.standing {
            host::end_live(&self.open_peer);
            let told = match why {
                LiveEnd::OtherSide => i18n::trf("live_ended", &[("name", &name)]),
                LiveEnd::NoAnswer => i18n::trf("msg_call_no_answer", &[("kind", "Live")]),
                LiveEnd::NoDirectWay => i18n::tr("live_no_way"),
            };
            self.show_call_line(cx, told);
        }
        let arrived = self.chat_rows.iter().rev().find_map(|row| row.inbound_text());
        let bar = paint(&view, &name, arrived, self.cramped);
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

    pub(crate) fn show_live_bar(&mut self, cx: &mut Cx) {
        let bar = &self.live_chat.painted;
        for (id, shown) in [
            (ids!(live_bar), bar.shown),
            (ids!(live_agree_button), bar.agree),
            (ids!(live_words), !bar.words.is_empty()),
            (ids!(live_talk_button), bar.talk.is_some()),
        ] {
            self.ui.widget(cx, id).set_visible(cx, shown);
        }
        self.ui.label(cx, ids!(live_line)).set_text(cx, &bar.line);
        self.ui.label(cx, ids!(live_words)).set_text(cx, &bar.words);
        if let Some(talk) = &bar.talk {
            self.ui.button(cx, ids!(live_talk_button)).set_text(cx, talk);
        }
        self.ui.view(cx, ids!(chat_col)).redraw(cx);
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
        assert_eq!(tail("short \n", LINES), "short");
        assert_eq!(tail("1\n2\n3\n4", LINES), "1\n2\n3\n4");
        assert_eq!(tail("1\n2\n3\n4\n5", LINES), "… 2\n3\n4\n5");
        let long = tail(&"é".repeat(CHARS + 1), LINES);
        assert_eq!(long.chars().count(), CHARS + 2);
    }

    #[test]
    fn the_bar_shows_what_can_be_done() {
        assert!(!paint(&view(LiveStanding::Off, "", false), "Kim", None, false).shown);
        let invited = paint(&view(LiveStanding::Invited, "", false), "Kim", None, false);
        assert!(invited.agree && invited.talk.is_none() && invited.line.contains("Kim"));
        let on = view(LiveStanding::On, "hello ", true);
        assert_eq!(paint(&on, "Kim", Some("before"), false).words, "hello");
        assert_eq!(paint(&on, "Kim", Some("hello"), false).words, "", "the message has arrived");
        assert!(paint(&on, "Kim", None, false).talk.unwrap().contains("Kim"));
        let cramped = paint(&LiveView { words: "1\n2\n3".into(), ..on }, "Kim", None, true);
        assert!(cramped.talk.is_none() && cramped.words == "… 2\n3");
    }
}
