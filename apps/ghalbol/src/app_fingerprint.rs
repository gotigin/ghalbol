//! The fingerprint (or face) in place of the password: offered once, and asked for by itself on the
//! password screen. See docs/IDENTITY.md.
use ghalbol_core::host::{self, NoFingerprint};
use makepad_widgets::*;
use crate::App;
use crate::bg_jobs::{self, UnlockOutcome};
use crate::chat_helpers::clamp_ui_display_line;
use crate::i18n;

/// The page that offers it.
pub(crate) const PAGE: &str = "fingerprint";

impl App {
    /// The password screen is there, and the fingerprint opens it. Somebody who was handed the
    /// phone with one chat open needs the password.
    pub(crate) fn fingerprint_opens(&self) -> bool {
        !self.use_key
            && !self.confirm_delete
            && !self.forgot
            && !host::names_only_one()
            && host::keystore_exists(&self.namespace)
            && host::biometric_unlock_available(&self.namespace)
    }

    /// The password screen appeared: the phone asks by itself. Whoever closes that question types
    /// the password, or taps the button to be asked again.
    pub(crate) fn ask_fingerprint_when_due(&mut self, cx: &mut Cx) {
        if self.call_covers_app() {
            // A call needs the screen.
            if bg_jobs::unlock_busy() {
                host::stop_asking_fingerprint();
            }
            self.ask_fingerprint = false;
            return;
        }
        if !std::mem::take(&mut self.ask_fingerprint) {
            return;
        }
        let locked = self.session.is_none() || self.ui_locked;
        if locked && self.password.is_empty() && !bg_jobs::unlock_busy() && self.fingerprint_opens() {
            self.submit_biometric_unlock(cx);
        }
    }

    pub(crate) fn submit_biometric_unlock(&mut self, cx: &mut Cx) {
        let started = bg_jobs::start_biometric_unlock(self.namespace.clone(), self.ui_locked);
        let status = if started { String::new() } else { i18n::tr("still_unlocking") };
        self.show_identity_status(cx, &status);
    }

    pub(crate) fn show_no_fingerprint(&mut self, cx: &mut Cx, no: NoFingerprint) {
        match words(no) {
            Some(text) => self.show_identity_error(cx, &text),
            None => self.show_identity_status(cx, ""),
        }
    }

    /// Called with the password still in its field.
    pub(crate) fn keep_password_for_offer(&mut self, outcome: &UnlockOutcome) {
        let opened = matches!(outcome, UnlockOutcome::Session { .. } | UnlockOutcome::RelockOk { .. });
        if opened && !self.password.is_empty() && host::fingerprint_to_offer(&self.namespace) {
            self.offer_password = self.password.clone();
            self.offer_shown = false;
        }
    }

    /// Once, after the password was typed, and only where it interrupts nothing.
    pub(crate) fn offer_fingerprint(&mut self, cx: &mut Cx) {
        if self.offer_password.is_empty() || self.is_busy() {
            return;
        }
        if self.offer_shown {
            // The page is gone, whatever closed it.
            self.offer_password.clear();
        } else {
            self.open_page(cx, PAGE);
        }
    }

    pub(crate) fn show_fingerprint_offer(&mut self, cx: &mut Cx) {
        if self.offer_password.is_empty() {
            // Forward, after it was answered.
            return;
        }
        self.offer_shown = true;
        host::note_fingerprint_offered();
        let body = format!("{}\n\n{}", i18n::tr("biometric_body"), i18n::tr("copy_later"));
        let title = i18n::tr("unlock_with_biometrics");
        self.show_sheet(cx, PAGE, &title, body, &title);
    }

    /// The phone has answered whether the fingerprint opens the app from now on.
    pub(crate) fn take_fingerprint_on(&mut self, cx: &mut Cx) {
        let Some(result) = bg_jobs::take_fingerprint_on() else {
            return;
        };
        if result.is_ok() {
            host::note_fingerprint_offered();
            self.offer_password.clear();
            self.push_settings_pane(cx);
            self.push_identity_copy(cx);
        }
        if !matches!(self.page.as_str(), PAGE | "biometric") {
            return;
        }
        match result.map_err(words) {
            Ok(()) => self.close_sheet(cx),
            Err(Some(text)) => self.sync_sheet_body_text(cx, &text),
            Err(None) => {}
        }
    }
}

/// What to tell the person; nothing when they closed the question themselves.
fn words(no: NoFingerprint) -> Option<String> {
    match no {
        NoFingerprint::Closed => None,
        NoFingerprint::NeedsPassword => Some(i18n::tr("msg_app_password_required")),
        NoFingerprint::Phone(said) => Some(clamp_ui_display_line(&said)),
        NoFingerprint::Error(e) => Some(clamp_ui_display_line(&i18n::shown_error(&e))),
    }
}
