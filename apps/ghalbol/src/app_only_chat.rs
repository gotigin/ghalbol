//! "Show only this chat": hand somebody the phone with one chat open, to read only.
//!
//! It is a lock with one chat left open. "Unlock" goes through the real lock and its password
//! screen, so every way that opens a locked app also ends this. Kept in memory only: an app that
//! starts again asks for the password anyway.
use ghalbol_core::host;
use makepad_widgets::*;
use crate::App;
use crate::i18n;
use crate::menu_row::MenuRowWidgetRefExt;

impl App {
    /// One chat is on the screen and nothing else may open.
    pub(crate) fn shows_only_chat(&self) -> bool {
        self.only_chat && !self.ui_locked
    }

    pub(crate) fn push_only_chat_texts(&self, cx: &mut Cx) {
        for (id, key) in [
            (ids!(menu_only_button), "only_chat"),
            (ids!(only_unlock_button), "unlock"),
            (ids!(only_back_button), "back"),
        ] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
        self.ui.label(cx, ids!(only_line)).set_text(cx, &i18n::tr("only_chat_line"));
    }

    pub(crate) fn on_only_chat_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.menu_row(cx, ids!(menu_only_button)).clicked(actions) {
            self.start_only_chat(cx);
        }
        if self.ui.button(cx, ids!(only_unlock_button)).clicked(actions) {
            self.submit_lock(cx);
        }
        if self.ui.button(cx, ids!(only_back_button)).clicked(actions) {
            if !self.leave_account_file(cx) {
                self.back_to_only_chat(cx);
            }
        }
    }

    /// Notices and calls name nobody else meanwhile.
    pub(crate) fn set_only_chat(&mut self, only: bool) {
        self.only_chat = only;
        host::name_only(only.then_some(self.open_peer.as_str()));
    }

    fn start_only_chat(&mut self, cx: &mut Cx) {
        self.set_chat_menu_open(cx, false);
        if self.open_peer.is_empty() || self.ui_locked {
            return;
        }
        self.close_message_menu(cx);
        self.set_reply(cx, None);
        self.keep_recording(cx);
        self.end_live();
        self.release_composer_key_focus(cx);
        self.set_only_chat(true);
        self.sync_only_chat(cx);
        self.apply_shell_layout(cx);
        self.pin_chat_bottom(cx);
    }

    /// From the password screen back to the one open chat.
    pub(crate) fn back_to_only_chat(&mut self, cx: &mut Cx) {
        if !self.only_chat || !self.ui_locked {
            return;
        }
        let Some(key) = self.session.as_ref().map(|s| s.public_key_hex.clone()) else {
            return;
        };
        self.ui_locked = false;
        self.use_key = false;
        self.key_file = None;
        self.forgot = false;
        self.confirm_delete = false;
        self.clear_unlock_fields(cx);
        self.show_hub(cx, &key, "");
    }

    /// Show or hide what differs while only one chat is open.
    pub(crate) fn sync_only_chat(&mut self, cx: &mut Cx) {
        let only = self.only_chat;
        for (id, shown) in [
            (ids!(only_unlock_button), only),
            (ids!(only_bar), only),
            (ids!(composer_bar), !only && !self.writes_to_nobody()),
            (ids!(photo_save_button), !only),
        ] {
            self.ui.widget(cx, id).set_visible(cx, shown);
        }
        if only {
            self.ui.widget(cx, ids!(trust_banner)).set_visible(cx, false);
        }
        // What can be done with a file is not offered.
        let read_only = if only { "1" } else { "" };
        script_eval!(cx, {
            mod.state.read_only = #(read_only)
            ui.chat_log.render()
            true
        });
        self.show_chat_rows(cx);
        self.ui.view(cx, ids!(chat_col)).redraw(cx);
    }
}
