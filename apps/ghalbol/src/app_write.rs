//! "Write to us": problems, ideas and complaints, also about a person, sent from inside the app.
//!
//! The page can show the letter word for word before it goes out. See `ghalbol_core::write_to_us`.

use ghalbol_core::write_to_us::{self, Sent};
use ghalbol_core::{host, problem_note};
use makepad_widgets::*;

use crate::App;
use crate::app_help::VERSION;
use crate::{bg_jobs, i18n};

/// From Settings.
pub(crate) const PAGE: &str = "write";
/// About the person of the open chat.
pub(crate) const REPORT: &str = "report";
/// After the app has failed.
pub(crate) const PROBLEM: &str = "problem";

pub(crate) fn is_page(page: &str) -> bool {
    matches!(page, PAGE | REPORT | PROBLEM)
}

/// The letter on the page, beside its text.
#[derive(Default)]
pub(crate) struct Letter {
    /// Public key of the person it is about.
    person: Option<String>,
    note: Option<String>,
    /// As it was when the person added it, so that nothing is sent that could not be read.
    log: Option<String>,
    shown: bool,
    sending: bool,
    sent: bool,
}

impl App {
    pub(crate) fn push_write_texts(&self, cx: &mut Cx) {
        self.ui.button(cx, ids!(write_button)).set_text(cx, &i18n::tr("write_us"));
        self.ui.button(cx, ids!(write_show_button)).set_text(cx, &i18n::tr("write_show"));
        self.ui.check_box(cx, ids!(write_log_switch)).set_text(&i18n::tr("log"));
        self.ui.text_input(cx, ids!(write_log_lbl)).set_text(cx, &i18n::tr("write_log_about"));
        self.ui.text_input(cx, ids!(write_input)).set_empty_text(cx, i18n::tr("message"));
    }

    pub(crate) fn show_write_sheet(&mut self, cx: &mut Cx, page: &str) {
        let mut letter = Letter::default();
        let (title, body) = match page {
            REPORT => {
                self.sheet_peer = self.open_peer.clone();
                letter.person = Some(self.sheet_peer.clone());
                ("report", i18n::tr("report_body"))
            }
            PROBLEM => {
                letter.note = problem_note::read();
                ("write_us", i18n::tr("problem_body"))
            }
            _ => ("write_us", i18n::tr("write_body")),
        };
        self.letter = letter;
        self.ui.text_input(cx, ids!(write_input)).set_text(cx, "");
        self.ui.check_box(cx, ids!(write_log_switch)).set_active(cx, false, Animate::No);
        self.show_sheet(cx, page, &i18n::tr(title), body, &i18n::tr("send"));
        self.show_letter(cx);
    }

    /// The fields only on these pages, and only until the letter is gone.
    pub(crate) fn show_write_box(&self, cx: &mut Cx, page: &str) {
        self.ui.widget(cx, ids!(write_box)).set_visible(cx, is_page(page) && !self.letter.sent);
    }

    pub(crate) fn letter_is_sent(&self) -> bool {
        is_page(&self.page) && self.letter.sent
    }

    fn composed(&self, cx: &mut Cx) -> String {
        let text = self.ui.text_input(cx, ids!(write_input)).text();
        let letter = &self.letter;
        write_to_us::compose(VERSION, &text, letter.person.as_deref(), letter.note.as_deref(), letter.log.as_deref())
    }

    fn show_letter(&mut self, cx: &mut Cx) {
        let text = if self.letter.shown { self.composed(cx) } else { String::new() };
        self.ui.text_input(cx, ids!(write_preview_lbl)).set_text(cx, &text);
        self.ui.widget(cx, ids!(write_preview)).set_visible(cx, self.letter.shown);
        self.ui.widget(cx, ids!(sheet_view)).redraw(cx);
    }

    pub(crate) fn on_write_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(write_button)).clicked(actions) {
            self.open_page(cx, PAGE);
        }
        if !is_page(&self.page) || self.letter.sending {
            return;
        }
        if let Some(on) = self.ui.check_box(cx, ids!(write_log_switch)).changed(actions) {
            self.letter.log = on.then(write_to_us::log_text);
            self.show_letter(cx);
        }
        if self.ui.button(cx, ids!(write_show_button)).clicked(actions) {
            self.letter.shown = !self.letter.shown;
            self.show_letter(cx);
        }
        if self.letter.shown && self.ui.text_input(cx, ids!(write_input)).changed(actions).is_some() {
            self.show_letter(cx);
        }
    }

    pub(crate) fn send_letter(&mut self, cx: &mut Cx) {
        if self.letter.sending || self.letter.sent {
            return;
        }
        let field = self.ui.text_input(cx, ids!(write_input));
        // Where the app failed says enough without words.
        if field.text().trim().is_empty() && self.letter.note.is_none() {
            field.set_key_focus(cx);
            return;
        }
        let text = self.composed(cx);
        self.letter.sending = true;
        field.set_is_read_only(cx, true);
        Self::close_keyboard(cx);
        self.ui.button(cx, ids!(sheet_action)).set_text(cx, &format!("{}…", i18n::tr("send")));
        bg_jobs::send_letter(self.namespace.clone(), text);
    }

    pub(crate) fn take_sent_letter(&mut self, cx: &mut Cx) {
        let Some(result) = bg_jobs::take_letter() else {
            return;
        };
        self.letter.sending = false;
        self.ui.text_input(cx, ids!(write_input)).set_is_read_only(cx, false);
        let here = is_page(&self.page);
        if here {
            self.ui.button(cx, ids!(sheet_action)).set_text(cx, &i18n::tr("send"));
        }
        let words = match result {
            Ok(sent) => {
                if self.letter.note.take().is_some() {
                    problem_note::drop_note();
                    self.sync_problem_row(cx);
                }
                self.letter = Letter { sent: true, ..Letter::default() };
                i18n::tr(if sent == Sent::Arrived { "write_sent" } else { "write_waits" })
            }
            Err(e) => {
                host::log_warning("to_us", &e);
                i18n::shown_error(&e)
            }
        };
        if here {
            self.show_write_box(cx, &self.page.clone());
            self.show_sheet_button(cx, self.keyboard_free);
            self.say_on_new_page(cx, &words);
        }
    }
}
