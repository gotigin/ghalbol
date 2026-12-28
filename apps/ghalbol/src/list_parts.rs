//! Lists of people are drawn in parts: the first rows, and more once somebody scrolls towards the
//! end. Thousands of rows at once would stop the window.
use makepad_widgets::*;

use crate::App;

/// Rows drawn at first, and added each time.
pub(crate) const PART: usize = 100;

/// How many heights of the list have to be ready below the one in sight. A flick that reaches the
/// end springs back from it.
const AHEAD: f64 = 4.0;

/// How many rows of a list are drawn, and how many there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub drawn: usize,
    pub all: usize,
}

impl Default for Part {
    fn default() -> Self {
        Self { drawn: PART, all: 0 }
    }
}

impl Part {
    /// The rows to draw now, of all that there are.
    pub(crate) fn of(&mut self, all: usize) -> usize {
        self.all = all;
        self.drawn
    }

    /// Whether another part is due. `seen`: the height in sight; `below`: how far under it the last row ends.
    fn more(&mut self, seen: f64, below: f64) -> bool {
        let due = self.drawn < self.all && seen > 0.0 && below < AHEAD * seen;
        if due {
            self.drawn += PART;
        }
        due
    }
}

/// The lists that can be long.
#[derive(Default)]
pub(crate) struct Lists {
    pub chats: Part,
    pub contacts: Part,
    /// On a page: blocked people, or who gets a message.
    pub people: Part,
}

impl App {
    /// Draw the next rows of the list on the screen before its end comes into sight.
    pub(crate) fn draw_more_rows(&mut self, cx: &mut Cx) {
        // A finger that still drags would put the list back to where the drag began.
        if self.chat_touched {
            return;
        }
        if self.page.is_empty() {
            if let Some((seen, below)) = self.end_below(cx, ids!(roster_list), ids!(roster_list))
                && self.lists.chats.more(seen, below)
            {
                self.roster_ver = u64::MAX;
                self.refresh_roster(cx);
            }
            if let Some((seen, below)) = self.end_below(cx, ids!(contacts_scroll), ids!(contacts_list))
                && self.lists.contacts.more(seen, below)
            {
                self.contact_rows = None;
                self.roster_ver = u64::MAX;
                self.refresh_roster(cx);
            }
        } else if let Some((seen, below)) = self.end_below(cx, ids!(sheet_scroll), ids!(sheet_copy))
            && self.lists.people.more(seen, below)
        {
            self.paint_people(cx);
        }
    }

    /// Whether the list of chats stands at its beginning.
    pub(crate) fn chats_at_top(&self, cx: &mut Cx) -> bool {
        let list = self.ui.view(cx, ids!(roster_list));
        let top = list.area().rect(cx).pos.y;
        list.borrow().and_then(|l| Some(l.children.first()?.1.area().rect(cx).pos.y >= top)).unwrap_or(true)
    }

    /// The height of `scroll`, and how far below it the last of `rows` ends. `None` while they are
    /// not drawn.
    fn end_below(&self, cx: &mut Cx, scroll: &[LiveId], rows: &[LiveId]) -> Option<(f64, f64)> {
        let seen = self.ui.view(cx, scroll).area().rect(cx);
        let last = self.ui.view(cx, rows).borrow()?.children.last()?.1.area().rect(cx);
        let below = last.pos.y + last.size.y - seen.pos.y - seen.size.y;
        (seen.size.y > 0.0 && last.size.y > 0.0).then_some((seen.size.y, below))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_added_until_all_are_drawn() {
        let mut part = Part::default();
        assert_eq!(part.of(250), PART);
        assert!(!part.more(800.0, 3300.0), "the end is far away");
        assert!(part.more(800.0, 3100.0));
        assert_eq!(part.of(250), 2 * PART);
        assert!(part.more(800.0, 0.0));
        assert!(!part.more(800.0, 0.0), "nobody is left");
        assert!(!Part::default().more(800.0, 0.0));
    }
}
