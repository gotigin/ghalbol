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
    /// One of the person's own categories ([`crate::app_categories`]).
    Category(u32),
}

impl ListFilter {
    /// `open`: this chat is on the screen beside the list. It stays in "Unread" after it was read.
    pub(crate) fn shows(self, row: &RosterEntry, open: bool) -> bool {
        match self {
            Self::All => true,
            Self::Unread => row.unread > 0 || open,
            Self::YourTurn => row.your_turn,
            Self::Category(id) => crate::app_categories::is_in(row, id),
        }
    }

    /// How many chats stand in the list. The open one is not counted as unread once it was read.
    fn count(self, roster: &[RosterEntry]) -> usize {
        roster.iter().filter(|r| !r.is_blocked && self.shows(r, false)).count()
    }

    /// What an empty list says.
    pub(crate) fn empty_texts(self) -> (String, String) {
        match self {
            Self::All => (i18n::tr("no_chats_yet"), i18n::tr("no_chats_body")),
            Self::Unread => (i18n::tr("unread_empty"), String::new()),
            Self::YourTurn => (i18n::tr("your_turn_empty"), i18n::tr("your_turn_empty_body")),
            Self::Category(_) => (i18n::tr("none"), String::new()),
        }
    }
}

/// "Unread · 3", and the word alone when there are none.
pub(crate) fn with_count(word: &str, count: usize) -> String {
    if count == 0 { word.to_string() } else { format!("{word} · {count}") }
}

/// Where a strip scrolled to `at`, `room` wide, has to stand to show the button at `start` whole.
fn scroll_to_see(at: f64, room: f64, start: f64, width: f64) -> f64 {
    at.max(start + width - room).min(start)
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
            if self.ui.button(cx, id).clicked(actions) {
                self.choose_filter(cx, filter);
            }
        }
    }

    pub(crate) fn choose_filter(&mut self, cx: &mut Cx, filter: ListFilter) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.lists.chats = Default::default();
        self.ui.view(cx, ids!(roster_list)).set_scroll_pos(cx, dvec2(0.0, 0.0));
        self.roster_ver = u64::MAX;
        self.refresh_roster(cx);
    }

    /// The buttons above the list, each with the number of its chats.
    pub(crate) fn show_filters(&self, cx: &mut Cx, roster: &[RosterEntry]) {
        for (id, filter, word) in [
            (ids!(filter_all), ListFilter::All, "filter_all"),
            (ids!(filter_unread), ListFilter::Unread, "filter_unread"),
            (ids!(filter_turn), ListFilter::YourTurn, "your_turn"),
        ] {
            let text = with_count(&i18n::tr(word), filter.count(roster));
            self.ui.button(cx, id).set_text(cx, &text);
            apply_algo_chip_style(cx, &mut self.ui.widget(cx, id), self.filter == filter);
        }
        self.show_list_tools(cx);
    }

    /// The same for the strip above the chats and the one above the contacts.
    pub(crate) fn show_chosen_filters(&mut self, cx: &mut Cx) {
        self.show_chosen_filter(cx);
        self.show_chosen_category(cx);
    }

    /// Scroll the strip so that the chosen filter shows whole, with its number, when it was chosen
    /// or when the room for it changed. In between the strip stays where a finger put it.
    fn show_chosen_filter(&mut self, cx: &mut Cx) {
        let button = |cx: &mut Cx, id: &[LiveId]| self.ui.button(cx, id).area().rect(cx);
        let chip = match self.filter {
            ListFilter::All => button(cx, ids!(filter_all)),
            ListFilter::Unread => button(cx, ids!(filter_unread)),
            ListFilter::YourTurn => button(cx, ids!(filter_turn)),
            ListFilter::Category(id) => self.category_chip(cx, id).unwrap_or_default(),
        };
        let first = button(cx, ids!(filter_all));
        let strip = self.ui.view(cx, ids!(roster_filters));
        let now = (self.filter, strip.area().rect(cx).size.x, chip.size.x);
        if now != self.filter_in_sight && bring_into_sight(cx, &strip, first, chip) {
            self.filter_in_sight = now;
        }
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

/// Scroll `strip`, which begins with the button `first`, until `chip` shows whole. False while they
/// are not drawn.
pub(crate) fn bring_into_sight(cx: &mut Cx, strip: &ViewRef, first: Rect, chip: Rect) -> bool {
    let seen = strip.area().rect(cx);
    if seen.size.x <= 0.0 || chip.size.x <= 0.0 {
        return false;
    }
    let at = seen.pos.x - first.pos.x;
    let to = scroll_to_see(at, seen.size.x, chip.pos.x - first.pos.x, chip.size.x);
    if to != at {
        strip.set_scroll_pos(cx, dvec2(to, 0.0));
    }
    true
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

    #[test]
    fn the_chosen_filter_shows_whole() {
        assert_eq!(scroll_to_see(0.0, 300.0, 180.0, 100.0), 0.0, "it already does");
        assert_eq!(scroll_to_see(0.0, 250.0, 180.0, 100.0), 30.0, "cut on the right");
        assert_eq!(scroll_to_see(30.0, 250.0, 0.0, 70.0), 0.0, "cut on the left");
        assert_eq!(scroll_to_see(0.0, 80.0, 180.0, 100.0), 180.0, "wider than the strip: its beginning");
    }

    #[test]
    fn each_filter_counts_its_own_chats_without_blocked_people() {
        let row = |unread, your_turn, is_blocked| RosterEntry {
            unread,
            your_turn,
            is_blocked,
            ..crate::chat_helpers::bubble_tests::contact()
        };
        let roster = [row(5, true, false), row(0, true, false), row(0, false, false), row(1, true, true)];
        assert_eq!(ListFilter::All.count(&roster), 3);
        assert_eq!(ListFilter::Unread.count(&roster), 1, "chats, not messages");
        assert_eq!(ListFilter::YourTurn.count(&roster), 2);
        assert_eq!(with_count("All", 3), "All · 3");
        assert_eq!(with_count("All", 0), "All");
    }
}
