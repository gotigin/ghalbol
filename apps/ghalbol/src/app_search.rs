//! Messages found by the search field above the list of chats. They stand below the chats whose
//! name fits; a tap opens the chat at that message. The search itself is `host::search_messages`.
use ghalbol_core::host::{FoundMessage, RosterEntry};
use makepad_widgets::*;

use crate::App;
use crate::chat_helpers::*;
use crate::{bg_jobs, i18n, splash_string};

/// More would only be scrolled past; another word finds the message sooner.
const MOST: usize = 60;

/// What was looked for, and in which state of the chats.
type Asked = (u64, String);

#[derive(Default)]
pub(crate) struct MessageSearch {
    asked: Option<Asked>,
    /// The words that `found` belongs to.
    found_for: String,
    found: Vec<FoundMessage>,
}

impl App {
    /// Look again when the words or the chats changed.
    pub(crate) fn search_in_messages(&mut self, chats: u64) {
        let words = self.search.trim().to_string();
        if words.is_empty() {
            if self.message_search.asked.is_some() {
                self.forget_search();
            }
            return;
        }
        let asked = Some((chats, words.clone()));
        if self.message_search.asked != asked {
            self.message_search.asked = asked;
            bg_jobs::start_search(self.namespace.clone(), words, MOST);
        }
    }

    /// The ✕ in the field is there while there is something to clear, or the filters to bring back.
    pub(crate) fn show_search_clear(&self, cx: &mut Cx) {
        let clear = self.ui.widget(cx, ids!(search_clear));
        let shown = !self.search.is_empty() || (self.search_folded && self.search_open);
        if clear.visible() != shown {
            clear.set_visible(cx, shown);
        }
    }

    /// Back to the whole list of chats. False if nothing was searched for, or the list is hidden.
    pub(crate) fn clear_search(&mut self, cx: &mut Cx) -> bool {
        let list_shown = self.session.is_some()
            && !self.ui_locked
            && !self.only_chat
            && self.page.is_empty()
            && self.hub_tab == 0
            && (self.shell_split || !self.narrow_show_room);
        if !list_shown {
            return false;
        }
        let field = self.ui.text_input(cx, ids!(search_input));
        if field.text().is_empty() {
            return self.close_search(cx);
        }
        self.search_open = cx.has_key_focus(field.area());
        self.ui.text_input(cx, ids!(search_input)).set_text(cx, "");
        self.ui.view(cx, ids!(roster_list)).set_scroll_pos(cx, dvec2(0.0, 0.0));
        self.refresh_roster(cx);
        true
    }

    /// The list goes out of sight: a field that kept the cursor would open the keyboard again
    /// each time the list comes back.
    pub(crate) fn leave_search_field(&self, cx: &mut Cx) {
        if cx.has_key_focus(self.ui.text_input(cx, ids!(search_input)).area()) {
            Self::close_keyboard(cx);
        }
    }

    pub(crate) fn forget_search(&mut self) {
        bg_jobs::forget_search();
        self.message_search = MessageSearch::default();
    }

    /// Show what the search in the background found.
    pub(crate) fn take_found_messages(&mut self, cx: &mut Cx) {
        let Some((words, found)) = bg_jobs::take_search() else {
            return;
        };
        if words != self.search.trim() {
            return;
        }
        let same = self.message_search.found_for == words && self.message_search.found == found;
        self.message_search.found_for = words;
        self.message_search.found = found;
        if !same {
            self.roster_ver = u64::MAX;
            self.refresh_roster(cx);
        }
    }

    /// Append the found messages to the rows of the list. Returns how many, or `None` while the
    /// search still runs.
    pub(crate) fn push_found_messages(&self, cx: &mut Cx, roster: &[RosterEntry]) -> Option<usize> {
        let search = &self.message_search;
        let words = self.search.trim();
        if words.is_empty() {
            return Some(0);
        }
        // The rows of the shorter word stay until those of the longer one are there.
        let current = search.found_for == words;
        let lang = ghalbol_core::i18n::current();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
        let mut shown = 0;
        for hit in &search.found {
            let Some(chat) = roster.iter().find(|r| peer_public_key_eq(&r.public_key_hex, &hit.public_key_hex)) else {
                continue;
            };
            let title = chat.title.clone();
            let text = if hit.outgoing { format!("{}: {}", i18n::tr("you"), hit.text) } else { hit.text.clone() };
            script_eval!(cx, {
                mod.state.roster.push({
                    title: #(title)
                    pk: #(chat.public_key_hex.clone())
                    mid: #(hit.message_id.clone())
                    preview: #(text)
                    at: #(day_and_clock(&lang, now, hit.at_ms))
                })
                true
            });
            shown += 1;
        }
        (current || shown > 0).then_some(shown)
    }

    /// After a tap in the list: go to the message, if it was one.
    pub(crate) fn open_found_message(&mut self, cx: &mut Cx) {
        let id = script_eval!(cx, { mod.state.selected_mid });
        let id = splash_string(cx, id);
        if id.is_empty() {
            return;
        }
        self.jump_to_message(cx, id);
    }
}
