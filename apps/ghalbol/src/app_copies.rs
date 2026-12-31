//! Copies of the account: choosing them, looking after them in Settings, and opening one after the
//! app was installed again. See docs/ACCOUNT_COPY.md.
use makepad_widgets::*;
use ghalbol_core::host::{self, CopySource, CopyStatus, Deletion, GoogleProblem};
use crate::App;
use crate::bg_jobs;
use crate::chat_helpers::*;
use crate::i18n;

impl App {
    /// The words of this module that never change, in the chosen language.
    pub(crate) fn push_copies_texts(&self, cx: &mut Cx) {
        let buttons = [
            (ids!(copies_button), "copy_settings"),
            (ids!(use_file_button), "copy_use_file"),
            (ids!(new_account_button), "copy_new_account"),
            (ids!(other_account_button), "other_account"),
            (ids!(file_save_button), "copy_save_file"),
            (ids!(copies_explain_button), "copy_explain"),
            (ids!(copies_none_button), "copy_none"),
        ];
        for (id, key) in buttons {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
        let switches = [
            (ids!(google_switch), "copy_google"),
            (ids!(file_switch), "copy_file"),
            (ids!(key_switch), "key_file"),
            (ids!(messages_switch), "copy_messages"),
        ];
        for (id, key) in switches {
            self.ui.check_box(cx, id).set_text(&i18n::tr(key));
        }
        let texts: [(&[LiveId], &str); 21] = [
            (ids!(google_body_lbl), "copy_google_body"),
            (ids!(google_need.ask), "copy_need"),
            (ids!(google_need.answer), "copy_google_need"),
            (ids!(google_who.ask), "copy_who"),
            (ids!(google_who.answer), "copy_google_who"),
            (ids!(google_know.ask), "copy_know"),
            (ids!(google_know.answer), "copy_google_know"),
            (ids!(file_title_lbl), "copy_file"),
            (ids!(file_need.ask), "copy_need"),
            (ids!(file_need.answer), "copy_file_need"),
            (ids!(file_who.ask), "copy_who"),
            (ids!(file_who.answer), "copy_file_who"),
            (ids!(file_know.ask), "copy_know"),
            (ids!(file_know.answer), "copy_file_know"),
            (ids!(key_title_lbl), "key_file"),
            (ids!(key_body_lbl), "key_file_body"),
            (ids!(key_who.ask), "copy_who"),
            (ids!(key_who.answer), "key_file_who"),
            (ids!(key_know.ask), "copy_know"),
            (ids!(key_know.answer), "key_file_know"),
            (ids!(messages_body_lbl), "copy_messages_body"),
        ];
        for (id, key) in texts {
            self.ui.text_input(cx, id).set_text(cx, &i18n::tr(key));
        }
    }

    /// "copies" is the choice, "copies_kept" the page in Settings.
    pub(crate) fn open_copies_page(&mut self, cx: &mut Cx, page: &str) {
        let (title, body, action) = match page {
            "copies" => ("copy_title", "copy_intro", "copy_keep"),
            _ => ("copy_settings", "", ""),
        };
        let body = if body.is_empty() { String::new() } else { i18n::tr(body) };
        let mut action = if action.is_empty() { String::new() } else { i18n::tr(action) };
        let status = host::copy_status(&self.namespace);
        for (id, on) in [
            (ids!(google_switch), status.google),
            (ids!(file_switch), suggests_file(&status)),
            // Readable by anyone who has it, so it is never suggested.
            (ids!(key_switch), false),
            (ids!(messages_switch), status.messages),
        ] {
            self.ui.check_box(cx, id).set_active(cx, on, Animate::No);
        }
        if page == "copies" && !self.any_copy_ticked(cx) {
            action = i18n::tr("copy_none");
        }
        self.show_sheet(cx, page, &i18n::tr(title), body, &action);
        if page == "copies" {
            self.name_copies_action(cx);
        }
    }

    /// Show the parts of the sheet that `page` has, or hide them for a page of another kind.
    pub(crate) fn show_copies_box(&mut self, cx: &mut Cx, page: &str) {
        let choice = page == "copies";
        let kept = page == "copies_kept";
        let google = host::google_copy_supported();
        for (id, show) in [
            (ids!(copies_box), choice || kept),
            (ids!(google_card), google),
            (ids!(google_know), choice),
            (ids!(google_facts), choice),
            (ids!(google_kept), kept),
            (ids!(file_switch), choice),
            (ids!(file_facts), choice),
            (ids!(file_kept), kept),
            (ids!(file_save_button), kept),
            (ids!(key_switch), choice),
            (ids!(key_kept), kept),
            (ids!(key_facts), choice),
            (ids!(key_show_button), kept),
            (ids!(copies_explain_button), kept),
            (ids!(contacts_box), page == crate::app_contacts_file::EXPORT),
        ] {
            self.ui.widget(cx, id).set_visible(cx, show);
        }
        if kept {
            self.paint_kept_copies(cx, &host::copy_status(&self.namespace));
        } else if choice {
            let mut body = i18n::tr("copy_google_body");
            if !host::screen_lock_set() {
                body = format!("{body}\n\n{}", i18n::tr("copy_no_lock"));
            }
            self.ui.text_input(cx, ids!(google_body_lbl)).set_text(cx, &body);
            let mut note = vec![i18n::tr("copy_settings_note"), i18n::tr("copy_later")];
            if google {
                note.insert(0, i18n::tr("copy_advice"));
            }
            self.ui.text_input(cx, ids!(copies_note_lbl)).set_text(cx, &note.join("\n\n"));
        }
    }

    /// Back in the app, perhaps from setting a screen lock.
    #[cfg(target_os = "android")]
    pub(crate) fn look_at_copies_again(&mut self, cx: &mut Cx) {
        if matches!(self.page.as_str(), "copies" | "copies_kept") {
            let page = self.page.clone();
            self.show_copies_box(cx, &page);
        } else if self.session.is_none() && host::google_deletion(&self.namespace).is_some() {
            // The page for a new account says whether the old copy at Google is gone.
            self.push_identity_copy(cx);
        }
    }

    fn paint_kept_copies(&self, cx: &mut Cx, status: &CopyStatus) {
        let google = match (status.google_problem, status.google_at_ms) {
            (Some(GoogleProblem::NoScreenLock), _) => i18n::tr("copy_no_lock"),
            (None, None) => not_in_google_yet(status.file_at_ms.is_some()),
            (None, at) => saved_line(at),
        };
        let mut file = saved_line(status.file_at_ms);
        if status.contacts_since_file > 0 {
            let n = status.contacts_since_file.to_string();
            file = format!("{file}\n\n{}", i18n::trf("copy_new_contacts", &[("n", &n)]));
        }
        let mut note = i18n::tr("copy_settings_note");
        if let Some(deletion) = host::google_deletion(&self.namespace) {
            note = format!("{}\n\n{note}", deletion_line(deletion));
        }
        for (id, text) in [
            (ids!(google_state_lbl), google),
            (ids!(file_state_lbl), file),
            (ids!(copies_note_lbl), note),
        ] {
            self.ui.text_input(cx, id).set_text(cx, &text);
        }
        self.ui.widget(cx, ids!(google_kept)).set_visible(cx, status.google);
    }

    fn ticked(&self, cx: &Cx, id: &[LiveId]) -> bool {
        self.ui.check_box(cx, id).active(cx)
    }

    fn any_copy_ticked(&self, cx: &Cx) -> bool {
        self.ticked(cx, ids!(google_switch)) || self.ticked(cx, ids!(file_switch)) || self.ticked(cx, ids!(key_switch))
    }

    pub(crate) fn name_copies_action(&self, cx: &mut Cx) {
        let any = self.any_copy_ticked(cx);
        let key = if any { "copy_keep" } else { "copy_none" };
        self.ui.button(cx, ids!(sheet_action)).set_text(cx, &i18n::tr(key));
        // A file is switched on from the start, and going on without one stays a single tap.
        self.ui.widget(cx, ids!(copies_none_button)).set_visible(cx, self.must_choose_copies && any);
    }

    /// Makepad gives the button its first words back when it sets the screens anew, as in a new window.
    pub(crate) fn sync_copies_action(&self, cx: &mut Cx) {
        let key = if self.any_copy_ticked(cx) { "copy_keep" } else { "copy_none" };
        if self.page == "copies" && self.ui.button(cx, ids!(sheet_action)).text() != i18n::tr(key) {
            self.name_copies_action(cx);
        }
    }

    pub(crate) fn on_copies_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(copies_button)).clicked(actions) {
            self.open_page(cx, "copies_kept");
        }
        if self.ui.button(cx, ids!(copies_explain_button)).clicked(actions) {
            self.open_page(cx, "copies");
        }
        if self.ui.button(cx, ids!(file_save_button)).clicked(actions) {
            self.keep_copies(cx, true);
        }
        if self.ui.button(cx, ids!(key_show_button)).clicked(actions) {
            self.open_page(cx, "key");
        }
        if self.ui.button(cx, ids!(copies_none_button)).clicked(actions) && self.page == "copies" && self.must_choose_copies {
            self.skip_offer(cx);
            return;
        }
        let google = self.ui.check_box(cx, ids!(google_switch)).changed(actions).is_some();
        let file = self.ui.check_box(cx, ids!(file_switch)).changed(actions).is_some();
        let key = self.ui.check_box(cx, ids!(key_switch)).changed(actions).is_some();
        let messages = self.ui.check_box(cx, ids!(messages_switch)).changed(actions).is_some();
        if self.page == "copies" && (google || file || key) {
            self.name_copies_action(cx);
        } else if self.page == "copies_kept" && (google || messages) {
            self.keep_copies(cx, false);
        }
        if self.ui.button(cx, ids!(use_file_button)).clicked(actions) {
            #[cfg(target_os = "android")]
            android_pick::open(cx, android_pick::ACCOUNT_FILE, &i18n::tr("copy_use_file"), None);
            #[cfg(not(target_os = "android"))]
            if let Some(path) = rfd::FileDialog::new().pick_file() {
                self.use_account_file(cx, &path.display().to_string());
            }
        }
        if self.ui.button(cx, ids!(new_account_button)).clicked(actions) {
            if self.account_here() {
                self.leave_account(cx);
            }
            self.account_file = None;
            self.start_new = true;
            self.forgot = false;
            self.begin_new_account();
            self.reset_unlock_screen(cx);
        }
    }

    /// The account on this device, unless the person is about to open or make another one.
    pub(crate) fn account_here(&self) -> bool {
        !self.left_account && host::keystore_exists(&self.namespace)
    }

    /// Neither password nor code: the screens go on as on a new device. The account here is put aside
    /// only when another one opens, so Back or closing the app changes nothing.
    pub(crate) fn leave_account(&mut self, cx: &mut Cx) {
        let _ = host::end_call();
        self.refresh_call_line(cx);
        self.save_drafts(cx);
        host::lock();
        self.session = None;
        self.ui_locked = false;
        self.call_open = false;
        self.forget_account(cx);
        self.left_account = true;
    }

    /// Back to the account that [`Self::leave_account`] left. False if there is none.
    pub(crate) fn bring_back_account(&mut self, cx: &mut Cx) -> bool {
        if self.session.is_some() || self.account_file.is_some() || !std::mem::take(&mut self.left_account) {
            return false;
        }
        self.start_new = false;
        self.reset_unlock_screen(cx);
        true
    }

    /// Back from the password of an account file to where it was chosen. False if there is none.
    pub(crate) fn leave_account_file(&mut self, cx: &mut Cx) -> bool {
        if self.session.is_some() || self.account_file.take().is_none() {
            return false;
        }
        if self.start_new || !self.bring_back_account(cx) {
            self.reset_unlock_screen(cx);
        }
        true
    }

    /// A new account is being made although an old one is on this device or came back from Google.
    pub(crate) fn left_an_old_one(&self) -> bool {
        self.left_account || (self.start_new && host::found_copy(&self.namespace).is_some())
    }

    /// Back to "Welcome back" after "Start with a new account". False if nothing had come back.
    pub(crate) fn bring_back_copy(&mut self, cx: &mut Cx) -> bool {
        if self.session.is_some() || !self.left_an_old_one() {
            return false;
        }
        self.start_new = false;
        self.reset_unlock_screen(cx);
        true
    }

    /// The question was answered: the account that Google gave back goes for good.
    pub(crate) fn delete_old_account(&mut self, cx: &mut Cx) {
        let deleted = host::delete_found_copy(&self.namespace);
        self.confirm_delete = false;
        if deleted.is_ok() {
            self.begin_new_account();
        }
        self.reset_unlock_screen(cx);
        if let Err(e) = deleted {
            let e = clamp_ui_display_line(&i18n::shown_error(&e));
            self.show_identity_error(cx, &e);
        }
    }

    /// The button at the bottom of the choice.
    pub(crate) fn answer_copies_page(&mut self, cx: &mut Cx) {
        if self.must_choose_copies && !self.any_copy_ticked(cx) {
            self.skip_offer(cx);
        } else {
            let file = self.ticked(cx, ids!(file_switch));
            self.key_file_due = self.ticked(cx, ids!(key_switch));
            self.keep_copies(cx, file);
        }
    }

    /// Past the offer for a new account, to the chats. Nothing is stored or deleted: Google may still
    /// hold the copy of an older account.
    pub(crate) fn skip_offer(&mut self, cx: &mut Cx) {
        self.key_file_due = false;
        self.copies_are_kept(cx);
    }

    /// Do what the switches say, and make a file to save if `file`.
    fn keep_copies(&mut self, cx: &mut Cx, file: bool) {
        let google = host::google_copy_supported() && self.ticked(cx, ids!(google_switch));
        let messages = self.ticked(cx, ids!(messages_switch));
        bg_jobs::start_copies(self.namespace.clone(), google, messages, file);
    }

    pub(crate) fn apply_copies_result(&mut self, cx: &mut Cx) {
        match bg_jobs::take_copies() {
            None => {}
            Some(Ok(None)) => self.copies_are_kept(cx),
            Some(Ok(Some(bytes))) => self.save_account_file(cx, bytes),
            Some(Err(e)) => self.show_copies_error(cx, &e),
        }
    }

    /// The save dialog opens over the page after a new account: Android may close this window.
    #[cfg(target_os = "android")]
    pub(crate) fn leave_offer_to_next_window(&self, cx: &Cx) {
        *android_pick::offer_left() = self.must_choose_copies.then(|| android_pick::OfferLeft {
            file: self.ticked(cx, ids!(file_switch)),
            key: self.ticked(cx, ids!(key_switch)),
            owner: self.owner_here,
        });
    }

    /// The page goes on in this window as it was left in the one before, and the dialog that was open
    /// there answers here.
    #[cfg(target_os = "android")]
    pub(crate) fn go_on_with_offer(&mut self, cx: &mut Cx) {
        let Some(left) = android_pick::offer_left().take() else {
            return;
        };
        for (id, on) in [(ids!(file_switch), left.file), (ids!(key_switch), left.key)] {
            self.ui.check_box(cx, id).set_active(cx, on, Animate::No);
        }
        self.name_copies_action(cx);
        self.owner_here = left.owner;
        // The key is saved after the account file. If its own dialog was open, nothing comes after it.
        self.key_file_due = left.file && left.key;
        self.asked_where = true;
    }

    #[cfg(target_os = "android")]
    fn save_account_file(&mut self, cx: &mut Cx, bytes: Vec<u8>) {
        self.asked_where = true;
        self.leave_offer_to_next_window(cx);
        android_pick::KEY_FILE_NEXT.store(self.key_file_due, std::sync::atomic::Ordering::Relaxed);
        android_pick::keep_to_save(bytes);
        android_pick::ask_where_to_save(cx, android_pick::ACCOUNT_FILE, host::account_file_name());
    }

    #[cfg(not(target_os = "android"))]
    fn save_account_file(&mut self, cx: &mut Cx, bytes: Vec<u8>) {
        let place = rfd::FileDialog::new().set_file_name(host::account_file_name()).save_file();
        // No place chosen: the page stays, and nothing counts as saved.
        if let Some(path) = place {
            self.write_account_file(cx, &path.display().to_string(), &bytes);
        }
    }

    pub(crate) fn write_account_file(&mut self, cx: &mut Cx, place: &str, bytes: &[u8]) {
        let saved = host::write_picked_file(place, bytes)
            .and_then(|()| host::note_account_file_saved(&self.namespace));
        match saved {
            Ok(()) => {
                self.untick(cx, ids!(file_switch));
                self.copies_are_kept(cx);
            }
            Err(e) => self.show_copies_error(cx, &e),
        }
    }

    /// Done with this one. The page may stay for the next, whose place is not chosen yet.
    pub(crate) fn untick(&self, cx: &mut Cx, switch: &[LiveId]) {
        if self.page == "copies" {
            self.ui.check_box(cx, switch).set_active(cx, false, Animate::No);
            self.name_copies_action(cx);
        }
    }

    /// Everything asked for is done: on to the chats for a new account, else show how things are.
    pub(crate) fn copies_are_kept(&mut self, cx: &mut Cx) {
        let key = std::mem::take(&mut self.key_file_due);
        if key && self.owner_here {
            self.save_open_key(cx);
            return;
        }
        self.owner_here = false;
        if std::mem::take(&mut self.must_choose_copies) {
            host::copies_offer(&self.namespace, false);
            let pk = self.session.as_ref().map(|s| s.public_key_hex.clone()).unwrap_or_default();
            self.page.clear();
            self.show_hub(cx, &pk, "");
            let _ = bg_jobs::start_network_bg(self.namespace.clone());
            // Whoever removes the app before the phone has made the first copy gets nothing back, or
            // an older account. Say so while a file can still be saved.
            if key {
                // It asks for the password, which nobody has typed now.
                self.open_page(cx, "key");
            } else if only_waits_for_google(&host::copy_status(&self.namespace)) {
                self.open_page(cx, "copies_kept");
            }
        } else if key {
            self.open_page(cx, "key");
        } else if self.page == "copies" {
            self.open_page(cx, "copies_kept");
        } else if self.page == "copies_kept" {
            self.paint_kept_copies(cx, &host::copy_status(&self.namespace));
        }
    }

    pub(crate) fn show_copies_error(&mut self, cx: &mut Cx, error: &str) {
        if !matches!(self.page.as_str(), "copies" | "copies_kept") {
            return;
        }
        let page = self.page.clone();
        self.key_file_due = false;
        // The switches show what is kept, not what failed.
        self.open_page(cx, &page);
        self.say_on_new_page(cx, &i18n::shown_error(error));
    }

    /// Nothing is on this device, but there is a copy whose password can be asked for.
    pub(crate) fn has_copy_to_open(&self) -> bool {
        !self.account_here()
            && (self.account_file.is_some()
                || (!self.start_new && host::found_copy(&self.namespace).is_some()))
    }

    pub(crate) fn copy_to_open(&self) -> Option<CopySource> {
        self.has_copy_to_open()
            .then(|| self.account_file.clone().map_or(CopySource::Google, CopySource::File))
    }

    /// The lines above the password when a copy is there.
    pub(crate) fn copy_found_text(&self) -> String {
        let mut lines = vec![i18n::tr("copy_welcome")];
        if self.account_file.is_some() {
            lines.push(i18n::tr("copy_file_found"));
            // Another account may be on this device: it only makes room when the file opens.
            lines.push(i18n::tr(if self.left_account { "fresh_body" } else { "copy_or_new" }));
        } else {
            let saved = saved_line(host::found_copy(&self.namespace));
            lines.push(format!("{}\n{saved}", i18n::tr("copy_found")));
            // It can be of an account from long ago, and then today's password is not the one.
            lines.extend([i18n::tr("copy_or_new"), i18n::tr("copy_settings_note")]);
        }
        lines.join("\n\n")
    }

    /// An account file was chosen: next its password is asked. A file with the private key opens as if
    /// the key was typed, and a new password is asked.
    pub(crate) fn use_account_file(&mut self, cx: &mut Cx, picked: &str) {
        let read = host::read_picked_file(picked, host::MAX_ACCOUNT_FILE_BYTES).map(|(_, bytes)| bytes);
        if let Some((secret, algorithm)) = read.as_ref().ok().and_then(|bytes| host::read_key_file(bytes)) {
            self.use_key_file(cx, secret.to_string(), algorithm);
            return;
        }
        match read.and_then(|bytes| host::check_account_file(&bytes).map(|()| bytes)) {
            Ok(bytes) => {
                if self.account_here() {
                    self.leave_account(cx);
                }
                self.account_file = Some(bytes);
                // The file can be chosen on "Forgot password?": what comes next is its password.
                self.forgot = false;
                self.reset_unlock_screen(cx);
            }
            Err(e) => {
                let e = clamp_ui_display_line(&i18n::shown_error(&e));
                self.show_identity_error(cx, &e);
            }
        }
    }
}

/// The file with a password is switched on until there is one. Nothing is saved before the person
/// taps the button and says where.
fn suggests_file(status: &CopyStatus) -> bool {
    status.file_at_ms.is_none()
}

/// The Google backup is the only copy that was chosen, and Android has not taken one yet.
fn only_waits_for_google(status: &CopyStatus) -> bool {
    status.google && status.google_at_ms.is_none() && status.file_at_ms.is_none()
}

/// Whether Google still has the copy that is to go.
pub(crate) fn deletion_line(deletion: Deletion) -> String {
    i18n::tr(match deletion {
        Deletion::Waits => "copy_delete_waits",
        Deletion::Done => "copy_delete_done",
    })
}

/// Nothing is there yet, when it comes, and without a file the advice to save one as well.
fn not_in_google_yet(has_file: bool) -> String {
    let mut lines = vec![i18n::tr("copy_never"), i18n::tr("copy_google_know")];
    if !has_file {
        lines.push(i18n::tr("copy_advice"));
    }
    lines.join("\n\n")
}

fn saved_line(at_ms: Option<i64>) -> String {
    match at_ms {
        Some(at) => {
            let when = saved_when(at);
            i18n::trf("copy_saved", &[("when", &when)])
        }
        None => i18n::tr("copy_never"),
    }
}

/// `Yesterday 14:05`.
fn saved_when(at_ms: i64) -> String {
    day_and_clock(&ghalbol_core::i18n::current(), 0, at_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_suggested_until_there_is_one() {
        assert!(suggests_file(&CopyStatus::default()));
        assert!(suggests_file(&CopyStatus { google: true, google_at_ms: Some(1), ..Default::default() }));
        assert!(!suggests_file(&CopyStatus { file_at_ms: Some(1), ..Default::default() }));
    }

    #[test]
    fn a_first_google_copy_that_is_not_made_yet_is_named() {
        let status = |google, google_at_ms, file_at_ms| CopyStatus { google, google_at_ms, file_at_ms, ..Default::default() };
        assert!(only_waits_for_google(&status(true, None, None)));
        assert!(!only_waits_for_google(&status(true, Some(1), None)));
        assert!(!only_waits_for_google(&status(true, None, Some(1))));
        assert!(!only_waits_for_google(&status(false, None, None)));
        assert!(not_in_google_yet(false).contains(&i18n::tr("copy_advice")));
        assert!(!not_in_google_yet(true).contains(&i18n::tr("copy_advice")));
    }
}
