//! Blocking an account whose private key somebody else may have: the page in Settings, the button
//! beside a private key on the first page, and what a blocked account looks like. See
//! docs/ACCOUNT_BLOCK.md.
use makepad_widgets::*;

use ghalbol_core::host;

use crate::App;
use crate::bg_jobs;
use crate::i18n;

pub(crate) const PAGE: &str = "account_block";

impl App {
    /// The words of an account that is blocked; `None` for any other.
    pub(crate) fn own_block_text(&self) -> Option<String> {
        let block = host::own_account_block(&self.namespace)?;
        let mut lines = vec![i18n::tr("msg_account_blocked")];
        if !block.confirmed {
            lines.push(i18n::tr("call_say_server"));
        }
        Some(lines.join("\n\n"))
    }

    pub(crate) fn show_account_block(&mut self, cx: &mut Cx) {
        let title = i18n::tr("account_block");
        let body = match self.own_block_text() {
            // The way on is a new account.
            Some(blocked) => format!("{blocked}\n\n{}\n{}", i18n::tr("contacts_export"), i18n::tr("contacts_export_body")),
            None => i18n::tr("account_block_body"),
        };
        self.show_sheet(cx, PAGE, &title, body, &title);
        self.ui.redraw(cx);
    }

    /// The servers answer while the page is open.
    pub(crate) fn follow_account_block(&mut self, cx: &mut Cx) {
        if self.page == PAGE && self.own_block_text() != self.account_block.0 {
            self.account_block.0 = self.own_block_text();
            self.show_account_block_lines(cx);
            self.show_account_block(cx);
            // The list behind it, and the open chat.
            self.roster_ver = u64::MAX;
        }
    }

    /// The red button of the page, with the password typed.
    pub(crate) fn block_this_account(&mut self, cx: &mut Cx) {
        match host::block_open_account(&self.namespace, self.paste.trim()) {
            Ok(()) => {
                Self::close_keyboard(cx);
                self.follow_account_block(cx);
            }
            Err(e) => {
                let body = format!("{}\n\n{}", i18n::shown_error(&e), i18n::tr("account_block_body"));
                self.sync_sheet_body_text(cx, &body);
            }
        }
    }

    /// After every look at the people: the line over the chats and over the open one, and no way to
    /// write or call where nothing would arrive.
    pub(crate) fn sync_account_block(&mut self, cx: &mut Cx, roster: &[host::RosterEntry]) {
        let own = self.own_block_text();
        let theirs = roster
            .iter()
            .any(|r| r.account_blocked && crate::chat_helpers::peer_public_key_eq(&r.public_key_hex, &self.open_peer));
        let theirs = own.clone().or_else(|| theirs.then(|| i18n::tr("account_blocked_contact")));
        let now = (own, theirs);
        if self.account_block == now {
            return;
        }
        self.account_block = now;
        self.show_account_block_lines(cx);
        // With or without the buttons for a call.
        self.apply_shell_layout(cx);
        self.sync_contact_rows(cx);
        if self.writes_to_nobody() && self.page.is_empty() {
            // The field it was open for is gone.
            Self::close_keyboard(cx);
        }
        self.ui.widget(cx, ids!(chat_menu_button)).redraw(cx);
        if self.page == PAGE {
            self.show_account_block(cx);
        }
    }

    pub(crate) fn show_account_block_lines(&mut self, cx: &mut Cx) {
        let (own, chat) = self.account_block.clone();
        for (line, label, text) in [
            (ids!(own_block_line), ids!(own_block_lbl), own),
            (ids!(chat_block_line), ids!(chat_block_lbl), chat),
        ] {
            self.ui.label(cx, label).set_text(cx, text.as_deref().unwrap_or_default());
            self.ui.widget(cx, line).set_visible(cx, text.is_some());
        }
        // Closing the options of a message, or the one open chat, decides the same.
        if !self.only_chat && self.message_menu.is_empty() {
            self.ui.widget(cx, ids!(composer_bar)).set_visible(cx, !self.writes_to_nobody());
        }
        self.ui.redraw(cx);
    }

    /// The open account or the one of the open chat is blocked.
    pub(crate) fn writes_to_nobody(&self) -> bool {
        self.account_block.1.is_some()
    }

    /// The button beside a private key on the first page. The first tap says what it does.
    pub(crate) fn tap_block_by_key(&mut self, cx: &mut Cx) {
        if !self.confirm_block {
            self.confirm_block = true;
            // Its text says that nothing brings the account back.
            self.scroll_unlock_to_top(cx);
            self.show_identity_status(cx, "");
            self.push_identity_copy(cx);
            return;
        }
        self.pull_password(cx);
        let (secret, algorithm) = self.key_file.clone().unwrap_or_else(|| (self.secret.clone(), self.algorithm.clone()));
        if secret.trim().is_empty() {
            self.ui.text_input(cx, ids!(secret_input)).set_key_focus(cx);
            return;
        }
        if bg_jobs::start_block_by_key(self.namespace.clone(), secret, algorithm) {
            self.show_identity_status(cx, &i18n::tr("call_say_server"));
        }
    }

    pub(crate) fn take_block_by_key(&mut self, cx: &mut Cx) {
        let Some(done) = bg_jobs::take_block_by_key() else { return };
        if self.confirm_block {
            match done {
                Ok(()) => self.show_identity_status(cx, &i18n::tr("msg_account_blocked")),
                Err(e) => self.show_identity_error(cx, &i18n::shown_error(&e)),
            }
        }
    }
}
