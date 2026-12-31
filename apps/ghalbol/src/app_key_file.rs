//! The private key with its algorithm: shown after the password, copied, saved as a plain text file,
//! and read from one. See docs/IDENTITY.md § Private key.
use makepad_widgets::*;
use ghalbol_core::IdentityAlgorithm;
use ghalbol_core::host::{self, CopySource};
use crate::App;
use crate::chat_helpers::*;
use crate::i18n;

impl App {
    pub(crate) fn push_key_file_texts(&self, cx: &mut Cx) {
        for (id, key) in [
            (ids!(key_show_button), "nav_show_key"),
            (ids!(key_text_copy_button), "copy"),
            (ids!(key_save_button), "key_save"),
        ] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
    }

    /// The button on the page "key", after the password was typed.
    pub(crate) fn show_key_here(&mut self, cx: &mut Cx) {
        match host::reveal_secret(&self.namespace, self.paste.trim()) {
            Ok(text) => {
                self.key_text = i18n::shown(&text);
                self.key_shown = true;
                host::secret_shown(true);
                let text = self.key_text.clone();
                script_eval!(cx, {
                    mod.state.sheet_body = #(text.clone())
                    ui.sheet_copy.render()
                });
                self.sync_sheet_body_text(cx, &text);
                self.push_key_file_texts(cx);
                self.show_key_box(cx);
                self.ui.widget(cx, ids!(paste_row)).set_visible(cx, false);
                self.ui.widget(cx, ids!(forgot_here_button)).set_visible(cx, false);
                self.show_sheet_button(cx, self.keyboard_free);
                Self::close_keyboard(cx);
            }
            Err(e) => self.sync_sheet_body_text(cx, &i18n::shown_error(&e)),
        }
    }

    /// "Copy" and "Save" belong to the key on the screen.
    pub(crate) fn show_key_box(&self, cx: &mut Cx) {
        self.ui.widget(cx, ids!(key_box)).set_visible(cx, self.page == "key" && self.key_shown);
    }

    pub(crate) fn on_key_file_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(key_text_copy_button)).clicked(actions) && self.key_shown {
            let done = match copy_secret_to_clipboard(cx, &self.key_text) {
                Ok(()) => format!("\u{2713} {}", i18n::tr("copy")),
                Err(e) => i18n::shown_error(&e),
            };
            self.ui.button(cx, ids!(key_text_copy_button)).set_text(cx, &done);
        }
        if self.ui.button(cx, ids!(key_save_button)).clicked(actions) {
            self.save_shown_key(cx);
        }
    }

    pub(crate) fn save_shown_key(&mut self, cx: &mut Cx) {
        if self.key_shown {
            self.ask_where_key_goes(cx, self.key_text.clone());
        }
    }

    /// For the choice of copies, right after the password was typed.
    pub(crate) fn save_open_key(&mut self, cx: &mut Cx) {
        match host::open_key_text() {
            Ok(text) => self.ask_where_key_goes(cx, i18n::shown(&text)),
            Err(e) => self.show_copies_error(cx, &e),
        }
    }

    fn ask_where_key_goes(&mut self, cx: &mut Cx, text: String) {
        // The save dialog takes the key off the screen.
        let bytes = format!("GhalBol\n\n{text}\n").into_bytes();
        #[cfg(target_os = "android")]
        {
            self.asked_where = true;
            self.leave_offer_to_next_window(cx);
            android_pick::keep_to_save(bytes);
            android_pick::ask_where_to_save(cx, android_pick::KEY_FILE, host::key_file_name());
        }
        #[cfg(not(target_os = "android"))]
        if let Some(path) = rfd::FileDialog::new().set_file_name(host::key_file_name()).save_file() {
            self.write_key_file(cx, &path.display().to_string(), &bytes);
        }
    }

    pub(crate) fn write_key_file(&mut self, cx: &mut Cx, place: &str, bytes: &[u8]) {
        let saved = host::write_picked_file(place, bytes);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if saved.is_ok() {
            // Other users of this computer can't read it, where the disk knows users.
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(place, std::fs::Permissions::from_mode(0o600));
        }
        if self.page == "copies" {
            match saved {
                Ok(()) => {
                    self.untick(cx, ids!(key_switch));
                    self.copies_are_kept(cx);
                }
                Err(e) => self.show_copies_error(cx, &e),
            }
            return;
        }
        let text = match saved {
            Ok(()) => i18n::tr("saved_prefix"),
            Err(e) => i18n::shown_error(&e),
        };
        if self.page == "key" {
            if self.key_shown {
                self.ui.button(cx, ids!(key_save_button)).set_text(cx, &text);
            } else {
                self.sync_sheet_body_text(cx, &text);
            }
        } else if self.confirm_delete {
            self.show_identity_status(cx, &text);
        }
    }

    /// A file with a private key was chosen. It opens what is waiting for a password here, if that is
    /// its account, and otherwise its own account.
    pub(crate) fn use_key_file(&mut self, cx: &mut Cx, secret: String, algorithm: IdentityAlgorithm) {
        let copy = self.copy_to_open();
        let fits = host::key_fits(&self.namespace, copy.as_ref(), &secret, algorithm);
        self.other_key &= !fits && copy.is_none();
        match copy {
            Some(CopySource::File(_)) if !fits => {
                self.show_identity_error(cx, &i18n::shown_error(host::OTHER_KEY));
                return;
            }
            Some(CopySource::Google) if !fits => self.start_new = true,
            None if !fits && self.account_here() => {
                self.leave_account(cx);
                self.other_key = true;
            }
            _ => {}
        }
        self.key_file = Some((secret, algorithm.wire_id().to_string()));
        self.use_key = false;
        self.forgot = false;
        self.reset_unlock_screen(cx);
    }
}
