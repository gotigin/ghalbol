//! Which chats the list shows: all, those with something unread, or those where it is this
//! person's turn to write.
use ghalbol_core::host::{self, RosterEntry};
use makepad_widgets::*;

use crate::App;
use crate::chat_helpers::*;
use crate::{i18n, splash_f64, splash_string};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ListFilter {
    #[default]
    All,
    Unread,
    YourTurn,
}

impl ListFilter {
    /// `open`: this chat is on the screen beside the list. It stays in "Unread" after it was read.
    pub(crate) fn shows(self, row: &RosterEntry, open: bool) -> bool {
        match self {
            Self::All => true,
            Self::Unread => row.unread > 0 || open,
            Self::YourTurn => row.your_turn,
        }
    }

    /// What an empty list says.
    pub(crate) fn empty_texts(self) -> (String, String) {
        match self {
            Self::All => (i18n::tr("no_chats_yet"), i18n::tr("no_chats_body")),
            Self::Unread => (i18n::tr("unread_empty"), String::new()),
            Self::YourTurn => (i18n::tr("your_turn_empty"), i18n::tr("your_turn_empty_body")),
        }
    }
}

impl App {
    /// The filter in use. A search looks through all chats.
    pub(crate) fn list_filter(&self) -> ListFilter {
        if self.search.trim().is_empty() { self.filter } else { ListFilter::All }
    }

    pub(crate) fn on_chat_list_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        for (id, filter) in [
            (ids!(filter_all), ListFilter::All),
            (ids!(filter_unread), ListFilter::Unread),
            (ids!(filter_turn), ListFilter::YourTurn),
        ] {
            if self.ui.button(cx, id).clicked(actions) && self.filter != filter {
                self.filter = filter;
                self.lists.chats = Default::default();
                self.ui.view(cx, ids!(roster_list)).set_scroll_pos(cx, dvec2(0.0, 0.0));
                self.roster_ver = u64::MAX;
                self.refresh_roster(cx);
            }
        }
    }

    /// The buttons above the list; `turns` chats wait for an answer.
    pub(crate) fn show_filters(&self, cx: &mut Cx, turns: usize) {
        let your_turn = match turns {
            0 => i18n::tr("your_turn"),
            n => format!("{} · {n}", i18n::tr("your_turn")),
        };
        for (id, filter, text) in [
            (ids!(filter_all), ListFilter::All, i18n::tr("filter_all")),
            (ids!(filter_unread), ListFilter::Unread, i18n::tr("filter_unread")),
            (ids!(filter_turn), ListFilter::YourTurn, your_turn),
        ] {
            self.ui.button(cx, id).set_text(cx, &text);
            apply_algo_chip_style(cx, &mut self.ui.widget(cx, id), self.filter == filter);
        }
        self.ui.widget(cx, ids!(roster_filters)).set_visible(cx, self.search.trim().is_empty());
    }

    /// "No reply needed" was tapped in one of the rows.
    pub(crate) fn sync_no_reply(&mut self, cx: &mut Cx) {
        let count = script_eval!(cx, { mod.state.answered_gen });
        let count = splash_f64(cx, count);
        if count == self.seen_answered {
            return;
        }
        self.seen_answered = count;
        let peer = script_eval!(cx, { mod.state.answered });
        let peer = splash_string(cx, peer);
        if let Err(e) = host::no_reply_needed(&self.namespace, &peer) {
            self.show_chat_error(cx, e);
        }
        self.refresh_roster(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_that_was_read_still_waits_for_an_answer() {
        let row = |unread, your_turn| RosterEntry {
            unread,
            your_turn,
            ..crate::chat_helpers::bubble_tests::contact()
        };
        let shown = |filter: ListFilter, row: &RosterEntry| filter.shows(row, false);
        for (row, unread, turn) in [(row(2, true), true, true), (row(0, true), false, true), (row(0, false), false, false)] {
            assert!(shown(ListFilter::All, &row));
            assert_eq!(shown(ListFilter::Unread, &row), unread);
            assert_eq!(shown(ListFilter::YourTurn, &row), turn);
        }
        assert!(ListFilter::Unread.shows(&row(0, false), true), "open beside the list");
    }
}
