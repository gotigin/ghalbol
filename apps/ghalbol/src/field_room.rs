//! Keep the field a person types in visible above the soft keyboard.
use makepad_widgets::*;
use crate::App;

/// Room above the keyboard, in layout points, from which a sheet keeps its button at the bottom.
const MIN_HEIGHT_FOR_SHEET_BUTTON: f64 = 200.0;

/// What a sheet keeps free below itself, as in `splash_ui.rs`.
const SHEET_BOTTOM: f64 = 16.0;

/// Draws after the keyboard or the cursor moved in which the page may still change its height.
const SETTLE_DRAWS: u8 = 4;

/// The height of a title row, and the least and most the message box may take. Above the most, its
/// text scrolls inside it.
const TITLE_ROW: f64 = 52.0;
const COMPOSER_LINE: f64 = 40.0;
const COMPOSER_MOST: f64 = 100.0;

/// Every field that lies on a scrolling page, with the page. A field outside a scroller (search,
/// the message box) stays in view because the rows around it make room.
const FIELDS: [(&[LiveId], &[LiveId]); 9] = [
    (ids!(password_input), ids!(unlock_scroll)),
    (ids!(again_input), ids!(unlock_scroll)),
    (ids!(secret_input), ids!(unlock_scroll)),
    (ids!(display_name_input), ids!(settings_scroll)),
    (ids!(paste_input), ids!(sheet_scroll)),
    (ids!(pk_input), ids!(sheet_scroll)),
    (ids!(alias_input), ids!(sheet_scroll)),
    (ids!(write_input), ids!(sheet_scroll)),
    (ids!(contact_name_input), ids!(sheet_scroll)),
];

/// Pages whose button takes something away; it is red.
fn takes_away(page: &str) -> bool {
    use crate::{app_account_block, app_categories};
    matches!(
        page,
        "remove_contact" | "block" | "log_out" | app_account_block::PAGE | app_categories::REMOVE
    )
}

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
        self.show_list_head(cx);
        for (id, shown) in [
            (ids!(sheet_back_row), !self.cramped),
            (ids!(trust_banner), self.stranger && !self.only_chat && !self.cramped),
            (ids!(send_files_strip), !self.cramped && self.files_to_send.as_ref().is_some_and(|f| f.are_several())),
        ] {
            self.ui.widget(cx, id).set_visible(cx, shown);
        }
        self.show_sheet_button(cx, free);
        self.apply_shell_layout(cx);
        self.field_draws = if self.keyboard_up { SETTLE_DRAWS } else { 0 };
        self.ui.redraw(cx);
    }

    /// The pages keep Android's bar at the bottom edge free. The keyboard's height counts it too, so
    /// above the keyboard it would be a strip of nothing.
    pub(crate) fn keep_edge_free(&mut self, cx: &mut Cx) {
        let edge = (cx.display_context.safe_area_insets.bottom - self.keyboard_height).max(0.0);
        for (page, more) in [(ids!(identity_view), 0.0), (ids!(hub_view), 0.0), (ids!(send_files_view), 0.0), (ids!(camera_view), 0.0), (ids!(sheet_view), SHEET_BOTTOM)] {
            if let Some(mut page) = self.ui.view(cx, page).borrow_mut() {
                page.layout.padding.bottom = edge + more;
            }
        }
        self.ui.redraw(cx);
    }

    /// Pages where every row is a choice of its own have no button at the bottom.
    pub(crate) fn show_sheet_button(&mut self, cx: &mut Cx, free: f64) {
        let is_list = matches!(
            self.page.as_str(),
            "blocked" | "lang" | "copies_kept" | crate::app_contacts_file::EXPORT | crate::app_contacts_file::SAVED | crate::app_contacts_file::DONE | crate::app_ask_password::PAGE | crate::app_categories::ONE
        );
        let nobody = self.page == crate::app_forward::PAGE && !self.forward.as_ref().is_some_and(|f| f.has_people());
        let room = !self.keyboard_up || free >= MIN_HEIGHT_FOR_SHEET_BUTTON;
        let key_is_there = self.page == "key" && self.key_shown;
        let no_files = crate::app_sounds::of_page(&self.page).is_some_and(|what| !ghalbol_core::sounds::takes_files(what));
        let blocked = self.page == crate::app_account_block::PAGE && self.account_block.0.is_some();
        let shown = room && !blocked && !no_files && !is_list && !nobody && !key_is_there && !self.letter_is_sent();
        let stop = takes_away(&self.page);
        self.ui.widget(cx, ids!(sheet_action)).set_visible(cx, shown && !stop);
        self.ui.widget(cx, ids!(sheet_stop)).set_visible(cx, shown && stop);
    }

    /// After a draw: scroll the page so that the field in use is on it.
    pub(crate) fn keep_field_in_view(&mut self, cx: &mut Cx) {
        if self.field_draws == 0 {
            return;
        }
        self.field_draws -= 1;
        if let Some((field, page)) = self.field_in_use(cx) {
            let (row, whole) = (field.rect(cx), page.rect(cx));
            // The button that goes on is as important as the field: with both on the page,
            // nobody has to look for it behind the keyboard.
            let button = self.ui.widget(cx, ids!(unlock_button)).area();
            let end = button.rect(cx);
            let both = end.size.y > 0.0
                && whole == self.ui.widget(cx, ids!(unlock_scroll)).area().rect(cx)
                && end.pos.y + end.size.y - row.pos.y + 10.0 <= whole.size.y
                && row.pos.y >= whole.pos.y;
            let from = if both { button } else { field };
            cx.send_trigger(page, Trigger { id: live_id!(scroll_focus_nav), from });
            page.redraw(cx);
        }
    }

    /// After a draw: in landscape a longer message needs the room of the chat's title, and on very
    /// low screens it scrolls earlier. Otherwise its last line would be under the keyboard.
    pub(crate) fn fit_composer(&mut self, cx: &mut Cx) {
        let height = |app: &Self, cx: &mut Cx, id: &[LiveId]| app.ui.widget(cx, id).area().rect(cx).size.y;
        let chat = height(self, cx, ids!(chat_col));
        let bar = height(self, cx, ids!(composer_bar));
        let composer = height(self, cx, ids!(composer));
        // Not on screen, or not drawn this time.
        if chat <= 0.0 || bar <= 0.0 || composer <= 0.0 {
            return;
        }
        let title = !self.cramped || bar + TITLE_ROW <= chat;
        let title_row = self.ui.widget(cx, ids!(chat_title_row));
        if title_row.visible() != title {
            title_row.set_visible(cx, title);
            self.ui.redraw(cx);
        }
        let most = (chat - (bar - composer)).clamp(COMPOSER_LINE, COMPOSER_MOST).floor();
        if most != self.composer_max {
            self.composer_max = most;
            let mut field = self.ui.widget(cx, ids!(composer));
            script_apply_eval!(cx, field, { height: mod.prelude.widgets.Fit{max: mod.prelude.widgets.FitBound.Abs(#(most))} });
            self.ui.redraw(cx);
        }
    }

    /// The screens were set anew (the phone turned): an empty field shows its hint as dark as text
    /// until its animator, which still holds the state, plays it again.
    pub(crate) fn show_hints_again(&mut self, cx: &mut Cx) {
        let others: [&[LiveId]; 4] = [ids!(search_input), ids!(people_search), ids!(composer), ids!(send_files_caption)];
        for id in FIELDS.iter().map(|(field, _)| *field).chain(others) {
            let field = self.ui.text_input(cx, id);
            let Some(mut field) = field.borrow_mut() else { continue };
            if field.text().is_empty() {
                field.animator_cut(cx, ids!(empty.off));
                field.animator_cut(cx, ids!(empty.on));
            }
        }
    }

    /// The person closed the keyboard: a field that kept the cursor would open it again.
    pub(crate) fn release_field(&mut self, cx: &mut Cx) {
        let searching = [ids!(search_input), ids!(people_search)]
            .iter()
            .any(|id| cx.has_key_focus(self.ui.text_input(cx, *id).area()));
        if searching || self.field_in_use(cx).is_some() {
            Self::close_keyboard(cx);
        }
    }
}
