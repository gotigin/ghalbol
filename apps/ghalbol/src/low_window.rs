//! A window with little height, such as a phone held sideways: the hub's pages give up what stands
//! above their lists, so that the names get the room.
use makepad_widgets::*;

use crate::App;

/// Below this height the usual rows above the chat list (276 with title, actions, search and
/// filters) would leave room for less than three chats.
const LOW: f64 = 560.0;

/// From this width on, search and filters stand on one line.
const ONE_LINE: f64 = 560.0;
/// The search field on that line.
const SEARCH_W: f64 = 260.0;

/// The rail's name row, and a peer or Lock with a word on one line, as in `splash_ui.rs`.
const RAIL_NAME: f64 = 52.0;
const RAIL_TAB: f64 = 54.0;
const RAIL_TABS: f64 = 5.0;
/// Free below Lock, and between the peers, where the height allows it.
const RAIL_END: f64 = 14.0;
const RAIL_END_LOW: f64 = 4.0;
const RAIL_GAP: f64 = 8.0;

/// The shortcuts above the list, each with its twin beside the filters. The twins take over in a
/// low window, where the row of actions is hidden.
const TWINS: [(&[LiveId], &[LiveId]); 6] = [
    (ids!(new_chat_button), ids!(low_new_chat)),
    (ids!(invite_button), ids!(low_invite)),
    (ids!(join_button), ids!(low_join)),
    (ids!(scan_button), ids!(low_scan)),
    (ids!(delivery_button), ids!(low_delivery)),
    (ids!(hub_lock_button), ids!(low_lock)),
];

/// Before the first report of the window's size nothing is known, and the usual layout holds.
fn is_low(window_h: f64) -> bool {
    window_h > 0.0 && window_h < LOW
}

/// What the side rail does with `room`: whether its name row stays, the gap between the peers and
/// what is free below Lock.
fn rail_rows(low: bool, room: f64) -> (bool, f64, f64) {
    if !low {
        return (true, RAIL_GAP, RAIL_END);
    }
    let gap = |rows: f64| (room - rows - RAIL_TABS * RAIL_TAB - RAIL_END_LOW) / RAIL_TABS;
    let named = gap(RAIL_NAME) >= 0.0;
    let gap = gap(if named { RAIL_NAME } else { 0.0 });
    (named, gap.clamp(0.0, RAIL_GAP), RAIL_END_LOW)
}

/// Whether the search field and the filters are shown.
fn tools_shown(folded: bool, open: bool, searching: bool) -> (bool, bool) {
    let field = !folded || open || searching;
    (field, !searching && !(folded && field))
}

impl App {
    pub(crate) fn low_window(&self) -> bool {
        is_low(self.window_height)
    }

    /// A tap on a shortcut, in whichever place it stands.
    pub(crate) fn shortcut_clicked(&self, cx: &mut Cx, id: &[LiveId], actions: &Actions) -> bool {
        self.ui.button(cx, id).clicked(actions)
            || TWINS.iter().any(|(usual, twin)| *usual == id && self.ui.button(cx, twin).clicked(actions))
    }

    /// The twins say what the shortcuts say, in every language.
    pub(crate) fn name_twins(&self, cx: &mut Cx) {
        for (usual, twin) in TWINS {
            let text = self.ui.button(cx, usual).text();
            self.ui.button(cx, twin).set_text(cx, &text);
        }
    }

    /// The title and the shortcuts above the chat list.
    pub(crate) fn show_list_head(&self, cx: &mut Cx) {
        let searching = cx.has_key_focus(self.ui.text_input(cx, ids!(search_input)).area());
        let shown = !self.low_window() && !(self.cramped && searching);
        self.ui.widget(cx, ids!(roster_title_row)).set_visible(cx, shown);
        self.ui.widget(cx, ids!(roster_actions)).set_visible(cx, shown);
    }

    /// Search and filters. Folded, one of them has the line: the filters with a sign for the
    /// search, or the field while somebody searches.
    pub(crate) fn show_list_tools(&self, cx: &mut Cx) {
        let (field, filters) = tools_shown(self.search_folded, self.search_open, !self.search.trim().is_empty());
        self.ui.widget(cx, ids!(search_box)).set_visible(cx, field);
        self.ui.widget(cx, ids!(roster_filters)).set_visible(cx, filters);
        self.ui.widget(cx, ids!(low_search)).set_visible(cx, self.search_folded);
        self.show_search_clear(cx);
    }

    pub(crate) fn open_search(&mut self, cx: &mut Cx) {
        self.search_open = true;
        self.search_focus_in = 2;
        self.show_list_tools(cx);
        self.ui.widget(cx, ids!(roster_col)).redraw(cx);
        let _ = cx.new_next_frame();
    }

    pub(crate) fn focus_opened_search(&mut self, cx: &mut Cx) {
        if self.search_focus_in == 0 {
            return;
        }
        self.search_focus_in -= 1;
        if self.search_focus_in > 0 {
            let _ = cx.new_next_frame();
        } else if self.search_open && self.page.is_empty() && self.hub_tab == 0 {
            self.ui.text_input(cx, ids!(search_input)).set_key_focus(cx);
        }
    }

    /// The filters come back in place of an empty field. False if there was nothing to close.
    pub(crate) fn close_search(&mut self, cx: &mut Cx) -> bool {
        if !(self.search_folded && self.search_open) {
            return false;
        }
        self.search_open = false;
        self.search_focus_in = 0;
        self.leave_search_field(cx);
        self.show_list_tools(cx);
        self.ui.widget(cx, ids!(roster_col)).redraw(cx);
        true
    }

    /// The cursor went elsewhere, from the field at `left` perhaps: nobody searches any more.
    pub(crate) fn search_lost_cursor(&mut self, cx: &mut Cx, left: Area) {
        let field = self.ui.text_input(cx, ids!(search_input));
        if self.search_open && !left.is_empty() && left == field.area() && !cx.has_key_focus(left) && field.text().is_empty() {
            self.close_search(cx);
        }
    }

    /// Before a draw: the chats stand closer in a low window. Each `render` of the list brings back
    /// what `splash_ui.rs` says.
    pub(crate) fn close_up_list(&self, cx: &mut Cx) {
        if !self.low_window() {
            return;
        }
        if let Some(mut list) = self.ui.view(cx, ids!(roster_list)).borrow_mut() {
            list.layout.spacing = 2.0;
            list.layout.padding.top = 0.0;
            list.layout.padding.bottom = 4.0;
        }
    }

    /// Lay out the hub for the window's height. `list_w`: the width of the chat list.
    pub(crate) fn fit_window_height(&mut self, cx: &mut Cx, list_w: f64, rail_shown: bool) {
        let low = self.low_window();
        self.show_list_head(cx);
        if !low && let Some(mut list) = self.ui.view(cx, ids!(roster_list)).borrow_mut() {
            list.layout.spacing = 6.0;
            list.layout.padding.top = 8.0;
            list.layout.padding.bottom = 12.0;
        }
        for id in [ids!(low_line), ids!(low_new_chat), ids!(low_invite), ids!(low_join), ids!(low_scan), ids!(low_delivery)] {
            self.ui.widget(cx, id).set_visible(cx, low);
        }
        self.ui.widget(cx, ids!(low_lock)).set_visible(cx, low && !rail_shown);

        let one_line = low && list_w >= ONE_LINE;
        if let Some(mut head) = self.ui.view(cx, ids!(roster_tools)).borrow_mut() {
            head.layout.flow = if one_line { Flow::right() } else { Flow::Down };
            head.layout.spacing = if low { 6.0 } else { 10.0 };
            head.layout.align.y = if one_line { 0.5 } else { 0.0 };
        }
        if let Some(mut head) = self.ui.view(cx, ids!(roster_head)).borrow_mut() {
            let edge = if low { 6.0 } else { 12.0 };
            head.layout.padding.top = edge;
            head.layout.padding.bottom = edge;
        }
        self.search_folded = low && !one_line;
        // Turned while the cursor is in the field: it stays there.
        self.search_open = self.search_folded
            && (self.search_open || cx.has_key_focus(self.ui.text_input(cx, ids!(search_input)).area()));
        self.show_list_tools(cx);
        let width = if one_line { Size::Fixed(SEARCH_W) } else { Size::fill() };
        self.ui.view(cx, ids!(search_box)).set_walk(cx, Walk::new(width, Size::fit()));

        for page in [ids!(contacts_scroll), ids!(invite_scroll), ids!(settings_scroll)] {
            if let Some(mut page) = self.ui.view(cx, page).borrow_mut() {
                let edge = if low { 12.0 } else { 32.0 };
                page.layout.padding.top = edge;
                page.layout.padding.bottom = edge;
            }
        }

        if let Some(mut ways) = self.ui.view(cx, ids!(contacts_ways)).borrow_mut() {
            ways.layout.flow = if low { Flow::right() } else { Flow::Down };
        }
        let blocked = crate::i18n::tr(if low { "blocked" } else { "nav_blocked" });
        self.ui.button(cx, ids!(blocked_button)).set_text(cx, &blocked);

        let edges = cx.display_context.safe_area_insets;
        let (named, gap, end) = rail_rows(low, self.window_height - edges.top - edges.bottom);
        self.ui.widget(cx, ids!(rail_name)).set_visible(cx, named);
        for part in [ids!(nav_rail), ids!(rail_tabs)] {
            if let Some(mut part) = self.ui.view(cx, part).borrow_mut() {
                part.layout.spacing = gap;
            }
        }
        if let Some(mut rail) = self.ui.view(cx, ids!(nav_rail)).borrow_mut() {
            rail.layout.padding.bottom = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_low_window_gives_up_rows() {
        assert!(!is_low(0.0), "not known yet");
        for phone_sideways in [320.0, 360.0, 393.0, 480.0] {
            assert!(is_low(phone_sideways));
        }
        for other in [600.0, 640.0, 760.0, 1080.0] {
            assert!(!is_low(other));
        }
    }

    #[test]
    fn search_and_filters_take_turns_only_when_folded() {
        assert_eq!(tools_shown(false, false, false), (true, true));
        assert_eq!(tools_shown(false, false, true), (true, false), "a search looks through all chats");
        assert_eq!(tools_shown(true, false, false), (false, true));
        assert_eq!(tools_shown(true, true, false), (true, false));
        // Turned sideways with words in the field.
        assert_eq!(tools_shown(true, false, true), (true, false));
    }

    #[test]
    fn every_peer_and_lock_fit_the_rail_of_a_phone_held_sideways() {
        assert_eq!(rail_rows(false, 700.0), (true, RAIL_GAP, RAIL_END));
        // The room between Android's bars, down to a phone 320 points wide.
        for room in [274.0, 312.0, 337.0, 400.0, 500.0] {
            let (named, gap, end) = rail_rows(true, room);
            let name = if named { RAIL_NAME } else { 0.0 };
            assert!(name + RAIL_TABS * (RAIL_TAB + gap) + end <= room, "{room}");
        }
        assert!(rail_rows(true, 337.0).0, "the name stays while there is room");
        assert!(!rail_rows(true, 312.0).0);
    }
}
