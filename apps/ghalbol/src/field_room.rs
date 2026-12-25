//! Keep the field a person types in visible above the soft keyboard.
use makepad_widgets::*;
use crate::App;

/// Room above the keyboard, in layout points, from which a sheet keeps its button at the bottom.
const MIN_HEIGHT_FOR_SHEET_BUTTON: f64 = 200.0;

/// Draws after the keyboard or the cursor moved in which the page may still change its height.
const SETTLE_DRAWS: u8 = 4;

/// Every field that lies on a scrolling page, with the page. A field outside a scroller (search,
/// the message box) stays in view because the rows around it make room.
const FIELDS: [(&[LiveId], &[LiveId]); 6] = [
    (ids!(password_input), ids!(unlock_scroll)),
    (ids!(secret_input), ids!(unlock_scroll)),
    (ids!(display_name_input), ids!(settings_scroll)),
    (ids!(paste_input), ids!(sheet_scroll)),
    (ids!(pk_input), ids!(sheet_scroll)),
    (ids!(alias_input), ids!(sheet_scroll)),
];

impl App {
    fn field_in_use(&self, cx: &mut Cx) -> Option<(Area, Area)> {
        FIELDS.iter().find_map(|(field, page)| {
            let field = self.ui.widget(cx, field).area();
            cx.has_key_focus(field)
                .then(|| (field, self.ui.widget(cx, page).area()))
        })
    }

    /// The keyboard came, changed or went, or another field took the cursor: `free` points of the
    /// window are above the keyboard.
    pub(crate) fn make_room_for_field(&mut self, cx: &mut Cx, free: f64) {
        let searching = cx.has_key_focus(self.ui.text_input(cx, ids!(search_input)).area());
        for (id, shown) in [
            (ids!(roster_actions), !(self.cramped && searching)),
            (ids!(sheet_back_row), !self.cramped),
        ] {
            self.ui.widget(cx, id).set_visible(cx, shown);
        }
        self.show_sheet_button(cx, free);
        self.apply_shell_layout(cx);
        self.field_draws = if self.keyboard_up { SETTLE_DRAWS } else { 0 };
        self.ui.redraw(cx);
    }

    /// Pages where every row is a choice of its own have no button at the bottom.
    pub(crate) fn show_sheet_button(&mut self, cx: &mut Cx, free: f64) {
        let is_list = matches!(self.page.as_str(), "contacts" | "blocked" | "lang" | "copies_kept");
        let room = !self.keyboard_up || free >= MIN_HEIGHT_FOR_SHEET_BUTTON;
        self.ui
            .widget(cx, ids!(sheet_action))
            .set_visible(cx, room && !is_list);
    }

    /// After a draw: scroll the page so that the field in use is on it.
    pub(crate) fn keep_field_in_view(&mut self, cx: &mut Cx) {
        if self.field_draws == 0 {
            return;
        }
        self.field_draws -= 1;
        if let Some((field, page)) = self.field_in_use(cx) {
            cx.send_trigger(page, Trigger { id: live_id!(scroll_focus_nav), from: field });
            page.redraw(cx);
        }
    }

    /// The person closed the keyboard: a field that kept the cursor would open it again.
    pub(crate) fn release_field(&mut self, cx: &mut Cx) {
        if self.field_in_use(cx).is_some() {
            Self::close_keyboard(cx);
        }
    }
}
