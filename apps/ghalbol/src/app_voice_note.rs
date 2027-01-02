//! Recording a voice note, and hearing it before it goes.
//!
//! Hold the microphone: letting go sends, letting go beside it throws the note away, as in other
//! chat apps. A slide up to the lock, or a short tap, goes on recording without the finger; then
//! **Stop** keeps the note in the bar, to be played, sent or thrown away. Such a note is only in
//! memory. It waits in its chat until it is sent, thrown away, or the app is locked.

use std::collections::HashMap;

use ghalbol_core::host;
use makepad_widgets::event::TouchState;
use makepad_widgets::*;

use crate::App;
use crate::app_call::AfterQuestion;
use crate::chat_helpers::{format_mmss, voice_length};
use crate::i18n;

/// A shorter note is a slip of the finger.
const SHORTEST_MS: u32 = 400;
/// How far above the microphone the finger is on the lock.
const LOCK_ABOVE: f64 = 16.0;

#[derive(Default)]
pub(crate) struct VoiceNotes {
    /// The finger is on the microphone.
    held: bool,
    /// It has been on the lock: letting go does not end the recording.
    locked: bool,
    /// See [`host::touches_lost`].
    lost: i32,
    /// The bar as it is on screen.
    bar: Bar,
    /// Recorded and not sent, by chat.
    waiting: HashMap<String, Waiting>,
}

struct Waiting {
    duration_ms: u32,
    opus: Vec<u8>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
enum Bar {
    /// The bar for writing.
    #[default]
    None,
    Held { locked: bool },
    Recording,
    Waiting { playing: bool },
}

fn bar_for(recording: bool, held: bool, locked: bool, waiting: Option<bool>) -> Bar {
    match (recording, waiting) {
        (true, _) if held => Bar::Held { locked },
        (true, _) => Bar::Recording,
        (false, Some(playing)) => Bar::Waiting { playing },
        (false, None) => Bar::None,
    }
}

/// Whether a finger at `at` is on the lock, which stands right above the microphone.
fn on_lock(microphone: Rect, at: Vec2d) -> bool {
    let middle = microphone.pos.x + microphone.size.x / 2.0;
    at.y < microphone.pos.y - LOCK_ABOVE && (at.x - middle).abs() < microphone.size.x * 1.5
}

impl App {
    pub(crate) fn on_voice_note_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let microphone = self.ui.button(cx, ids!(record_button));
        if microphone.pressed(actions) {
            self.hold_microphone(cx);
        }
        if microphone.clicked(actions) {
            self.let_go(cx, true);
        }
        // Not when Android took the finger away: `back_while_held` or the next touch decides then.
        if microphone.released(actions) && self.voice.lost == host::touches_lost() {
            self.let_go(cx, false);
        }
        if self.ui.button(cx, ids!(record_discard_button)).clicked(actions) {
            self.throw_voice_note_away(cx);
        }
        if self.ui.button(cx, ids!(record_stop_button)).clicked(actions) {
            self.stop_recording(cx);
        }
        if self.ui.button(cx, ids!(record_play_button)).clicked(actions) {
            self.play_waiting(cx);
        }
        // On the press, like the button for a written message.
        if self.ui.button(cx, ids!(record_send_button)).pressed(actions) {
            self.stop_recording(cx);
            self.send_waiting(cx);
        }
    }

    fn hold_microphone(&mut self, cx: &mut Cx) {
        if self.voice.held || host::voice_note_recording() {
            return;
        }
        if self.open_peer.is_empty() {
            self.show_chat_error(cx, "Select a chat first".into());
            return;
        }
        // The microphone is the call's: a note would also be heard by the other person.
        if self.call_open {
            self.show_chat_error(cx, i18n::tr("msg_microphone_unavailable"));
            return;
        }
        if self.ask_first(true, false, AfterQuestion::VoiceNote) {
            return;
        }
        // A note that plays would be recorded too.
        host::stop_voice_play();
        match host::voice_note_toggle() {
            Ok(_) => {
                self.voice.held = true;
                self.voice.lost = host::touches_lost();
                self.voice.locked = false;
            }
            Err(e) => self.show_chat_error(cx, e),
        }
        self.sync_voice_bar(cx);
    }

    /// The finger left the microphone: `over` it, or beside it.
    fn let_go(&mut self, cx: &mut Cx, over: bool) {
        if !self.voice.held {
            return;
        }
        self.voice.held = false;
        let tap = over && host::voice_note_elapsed_ms().unwrap_or(0) < SHORTEST_MS;
        if self.voice.locked || tap {
            self.sync_voice_bar(cx);
        } else if over {
            self.stop_recording(cx);
            self.send_waiting(cx);
        } else {
            self.throw_voice_note_away(cx);
        }
    }

    /// A finger that begins on the microphone and slides away throws the note away. The microphone
    /// stands at the edge of the window, where such a slide would also leave the chat.
    pub(crate) fn on_microphone(&self, cx: &mut Cx, at: Vec2d) -> bool {
        if !self.page.is_empty() || self.ui_locked || self.only_chat || self.open_peer.is_empty() {
            return false;
        }
        // The buttons of the bar for a recording stand at the edge too.
        let on_bar = self.voice.bar != Bar::None
            && self.ui.view(cx, ids!(recording_bar)).area().rect(cx).contains(at);
        on_bar || self.ui.button(cx, ids!(record_button)).area().rect(cx).contains(at)
    }

    /// Android's own Back gesture begins at the same edge. It takes the finger away from the app,
    /// and Back follows: that is the slide away from the microphone, and the chat stays.
    pub(crate) fn back_while_held(&mut self, cx: &mut Cx) -> bool {
        let held = self.voice.held;
        self.let_go(cx, false);
        held
    }

    /// Called with every event: a finger that slides from the microphone up to the lock leaves the
    /// recording on.
    pub(crate) fn watch_voice_slide(&mut self, cx: &mut Cx, event: &Event) {
        if !self.voice.held || self.voice.locked {
            return;
        }
        // After a gesture of Android that was broken off no Back follows. The next finger finds the
        // recording going on without one, with its buttons.
        if let Event::TouchUpdate(e) = event
            && e.touches.len() == 1
            && e.touches[0].state == TouchState::Start
        {
            self.voice.locked = true;
            self.let_go(cx, true);
            return;
        }
        let microphone = self.ui.button(cx, ids!(record_button)).area().rect(cx);
        let reached = match event {
            Event::MouseMove(e) => on_lock(microphone, e.abs),
            Event::TouchUpdate(e) => e.touches.iter().any(|t| on_lock(microphone, t.abs)),
            _ => false,
        };
        if reached {
            self.voice.locked = true;
            self.sync_voice_bar(cx);
        }
    }

    /// End the recording and keep it in its chat.
    fn stop_recording(&mut self, cx: &mut Cx) {
        self.voice.held = false;
        if host::voice_note_recording() {
            match host::voice_note_toggle() {
                Ok(Some((duration_ms, _))) if duration_ms < SHORTEST_MS => {
                    self.show_chat_error(cx, "Recording too short".into());
                }
                Ok(Some((duration_ms, opus))) => {
                    self.voice.waiting.insert(self.open_peer.clone(), Waiting { duration_ms, opus });
                }
                Ok(None) => {}
                Err(e) => self.show_chat_error(cx, e),
            }
        }
        self.sync_voice_bar(cx);
    }

    /// Something else begins, such as another chat or a call: what was said so far is not lost.
    pub(crate) fn keep_recording(&mut self, cx: &mut Cx) {
        if host::voice_note_recording() {
            self.stop_recording(cx);
        }
        self.stop_waiting_play();
    }

    /// Nothing recorded stays readable while the app is locked.
    pub(crate) fn forget_voice_notes(&mut self, cx: &mut Cx) {
        self.stop_waiting_play();
        let _ = host::voice_note_cancel();
        self.voice.held = false;
        self.voice.waiting.clear();
        self.sync_voice_bar(cx);
    }

    fn throw_voice_note_away(&mut self, cx: &mut Cx) {
        self.voice.held = false;
        self.stop_waiting_play();
        let _ = host::voice_note_cancel();
        self.voice.waiting.remove(&self.open_peer);
        self.sync_voice_bar(cx);
        self.show_call_line(cx, "Recording discarded".into());
    }

    fn play_waiting(&mut self, cx: &mut Cx) {
        let played = match self.voice.waiting.get(&self.open_peer) {
            // The speaker is the call's.
            Some(_) if self.call_open => return,
            Some(note) => host::play_voice_draft(&note.opus),
            None => return,
        };
        if let Err(e) = played {
            self.show_chat_error(cx, e);
        }
        self.sync_voice_bar(cx);
    }

    fn stop_waiting_play(&mut self) {
        if waiting_played().is_some() {
            host::stop_voice_play();
        }
    }

    /// Send the note that waits in the open chat. One that cannot be sent goes on waiting.
    fn send_waiting(&mut self, cx: &mut Cx) {
        let peer = self.open_peer.clone();
        let Some(note) = self.voice.waiting.get(&peer) else {
            return;
        };
        let sent = host::send_voice_note(&peer, note.duration_ms, note.opus.clone());
        self.stop_waiting_play();
        match sent {
            Ok(()) => {
                self.voice.waiting.remove(&peer);
                self.sync_voice_bar(cx);
                self.refresh_transcript(cx);
            }
            Err(e) => {
                self.sync_voice_bar(cx);
                self.show_chat_error(cx, e);
            }
        }
    }

    /// Show the bar that fits, and the time in it. The microphone stays on screen while it is held,
    /// so that it hears of the finger leaving.
    pub(crate) fn sync_voice_bar(&mut self, cx: &mut Cx) {
        let recording = host::voice_note_recording();
        let elapsed = host::voice_note_elapsed_ms().unwrap_or(0);
        // The longest note there can be: nothing more is recorded.
        if recording && !self.voice.held && elapsed >= host::VOICE_LONGEST_MS {
            self.stop_recording(cx);
            return;
        }
        let waiting = self.voice.waiting.get(&self.open_peer).map(|note| note.duration_ms);
        let played = waiting_played();
        let bar = bar_for(recording, self.voice.held, self.voice.locked, waiting.map(|_| played.is_some()));
        if bar != self.voice.bar {
            self.voice.bar = bar;
            self.show_voice_bar(cx);
        }
        let time = match bar {
            Bar::None => return,
            Bar::Held { locked: false } => i18n::trf("release_to_send", &[("time", &format_mmss(elapsed))]),
            Bar::Held { locked: true } | Bar::Recording => format_mmss(elapsed),
            Bar::Waiting { .. } => {
                let whole = voice_length(waiting.unwrap_or(0));
                played.map_or(whole.clone(), |at| format!("{} / {whole}", format_mmss(at)))
            }
        };
        let label = self.ui.label(cx, ids!(record_timer_label));
        if label.text() != time {
            label.set_text(cx, &time);
        }
    }

    /// The screens were built anew, with the bar for writing.
    pub(crate) fn show_voice_bar_again(&mut self, cx: &mut Cx) {
        if self.voice.bar != Bar::None {
            self.show_voice_bar(cx);
        }
    }

    fn show_voice_bar(&mut self, cx: &mut Cx) {
        let bar = self.voice.bar;
        let held = matches!(bar, Bar::Held { .. });
        let waiting = matches!(bar, Bar::Waiting { .. });
        for (id, shown) in [
            (ids!(recording_bar), bar != Bar::None),
            (ids!(composer_row), bar == Bar::None || held),
            (ids!(record_lock_button), held),
            (ids!(record_discard_button), !held),
            (ids!(record_play_button), waiting),
            (ids!(record_dot), !waiting),
            (ids!(record_stop_button), bar == Bar::Recording),
            (ids!(record_send_button), !held),
        ] {
            self.ui.widget(cx, id).set_visible(cx, shown);
        }
        let lock = if bar == (Bar::Held { locked: true }) { "\u{f023}" } else { "\u{f09c}" };
        self.ui.button(cx, ids!(record_lock_button)).set_text(cx, lock);
        let play = if bar == (Bar::Waiting { playing: true }) { "\u{f04d}" } else { "\u{f04b}" };
        self.ui.button(cx, ids!(record_play_button)).set_text(cx, play);
        self.ui.view(cx, ids!(composer_bar)).redraw(cx);
    }
}

/// How far the waiting note has played, if it plays.
fn waiting_played() -> Option<u32> {
    host::voice_play_progress().filter(|(name, ..)| name == host::VOICE_DRAFT).map(|(_, at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_follows_the_recording() {
        assert_eq!(bar_for(false, false, false, None), Bar::None);
        assert_eq!(bar_for(true, true, false, None), Bar::Held { locked: false });
        assert_eq!(bar_for(true, true, true, None), Bar::Held { locked: true });
        assert_eq!(bar_for(true, false, true, None), Bar::Recording);
        assert_eq!(bar_for(false, false, false, Some(true)), Bar::Waiting { playing: true });
    }

    #[test]
    fn only_a_slide_up_reaches_the_lock() {
        let microphone = Rect { pos: dvec2(4.0, 700.0), size: dvec2(40.0, 40.0) };
        assert!(on_lock(microphone, dvec2(30.0, 670.0)));
        assert!(!on_lock(microphone, dvec2(30.0, 695.0)));
        assert!(!on_lock(microphone, dvec2(200.0, 670.0)));
        assert!(!on_lock(microphone, dvec2(200.0, 720.0)));
    }
}
