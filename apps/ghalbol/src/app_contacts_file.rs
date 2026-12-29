//! Export contacts to a file, and import them into another account. See docs/ACCOUNT_COPY.md.
use makepad_widgets::*;
use ghalbol_core::host::{self, ImportedContacts};
use crate::App;
use crate::bg_jobs::{self, ContactsJob};
#[cfg(target_os = "android")]
use crate::chat_helpers::android_pick;
use crate::i18n;

/// Choose between a plain file and a locked one.
pub(crate) const EXPORT: &str = "contacts_export";
/// Choose a password for the locked one.
pub(crate) const LOCK: &str = "contacts_lock";
pub(crate) const SAVED: &str = "contacts_saved";
/// Choose the file.
pub(crate) const IMPORT: &str = "contacts_import";
/// Its password.
pub(crate) const OPEN: &str = "contacts_open";
pub(crate) const DONE: &str = "contacts_done";

#[derive(Default)]
pub(crate) struct ContactsFile {
    /// Chosen, and waiting for its password.
    chosen: Option<Vec<u8>>,
    /// Made, and waiting for a place, with the number of people in it.
    to_save: (Vec<u8>, usize),
    /// How it went, on [`SAVED`] and [`DONE`].
    result: String,
    /// "Export contacts" was tapped on the delete question: that page comes once the account is open.
    pub(crate) after_unlock: bool,
}

impl App {
    pub(crate) fn push_contacts_file_texts(&self, cx: &mut Cx) {
        for (id, key) in [
            (ids!(export_button), "contacts_export"),
            (ids!(delete_export_button), "contacts_export"),
            (ids!(import_button), "contacts_import"),
            (ids!(contacts_plain_button), "key_file"),
            (ids!(contacts_locked_button), "copy_file"),
        ] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
        for (id, key) in [
            (ids!(contacts_plain_lbl), "contacts_plain_body"),
            (ids!(contacts_locked_lbl), "contacts_locked_body"),
        ] {
            self.ui.text_input(cx, id).set_text(cx, &i18n::tr(key));
        }
    }

    pub(crate) fn open_contacts_file_page(&mut self, cx: &mut Cx, page: &str) {
        // Forward finds these pages again when what they were about is gone.
        let page = match page {
            OPEN if self.contacts_file.chosen.is_none() => IMPORT,
            DONE if self.contacts_file.result.is_empty() => IMPORT,
            SAVED if self.contacts_file.result.is_empty() => EXPORT,
            other => other,
        };
        let title = if matches!(page, EXPORT | LOCK | SAVED) { "contacts_export" } else { "contacts_import" };
        let action = match page {
            LOCK => "contacts_export",
            IMPORT => "choose_file_short",
            OPEN => "contacts_import",
            _ => "",
        };
        let action = if action.is_empty() { String::new() } else { i18n::tr(action) };
        let body = self.contacts_file_body(page);
        self.show_sheet(cx, page, &i18n::tr(title), body, &action);
        if page == LOCK {
            self.ui.text_input(cx, ids!(pk_input)).set_empty_text(cx, i18n::tr("password_hint"));
        } else if page == OPEN {
            self.ui.text_input(cx, ids!(paste_input)).set_empty_text(cx, i18n::tr("password_hint"));
        }
    }

    fn contacts_file_body(&self, page: &str) -> String {
        match page {
            EXPORT => i18n::tr("contacts_export_body"),
            LOCK => i18n::tr("contacts_locked_body"),
            IMPORT => i18n::trf("contacts_import_body", &[("export", &i18n::tr("contacts_export"))]),
            OPEN => i18n::tr("contacts_open_body"),
            _ => self.contacts_file.result.clone(),
        }
    }

    /// The next step takes the place of this one: Back leads to where the person came from.
    fn next_contacts_page(&mut self, cx: &mut Cx, page: &str) {
        let suppressed = std::mem::replace(&mut self.history_suppress, true);
        self.open_page(cx, page);
        self.history_suppress = suppressed;
        self.hub_history.replace_top(self.hub_snapshot());
    }

    fn show_contacts_file_error(&mut self, cx: &mut Cx, error: &str) {
        self.say_over_contacts_body(cx, &i18n::shown_error(error));
    }

    fn say_over_contacts_body(&mut self, cx: &mut Cx, line: &str) {
        let body = format!("{line}\n\n{}", self.contacts_file_body(&self.page));
        self.sync_sheet_body_text(cx, &body);
    }

    /// An error from an earlier try is no longer true.
    fn clear_contacts_file_error(&mut self, cx: &mut Cx) {
        let body = self.contacts_file_body(&self.page);
        self.sync_sheet_body_text(cx, &body);
    }

    /// The button at the bottom.
    pub(crate) fn answer_contacts_file_page(&mut self, cx: &mut Cx) {
        match self.page.as_str() {
            LOCK => {
                let password = self.ui.text_input(cx, ids!(pk_input)).text().trim().to_string();
                let again = self.ui.text_input(cx, ids!(alias_input)).text();
                if password.is_empty() {
                    self.ui.text_input(cx, ids!(pk_input)).set_key_focus(cx);
                } else if again.trim() != password {
                    self.show_contacts_file_error(cx, &i18n::tr("msg_passwords_do_not_match"));
                } else {
                    self.clear_contacts_file_error(cx);
                    bg_jobs::start_contacts_export(self.namespace.clone(), Some(password));
                }
            }
            IMPORT => {
                #[cfg(target_os = "android")]
                android_pick::open(cx, android_pick::CONTACTS_FILE, &i18n::tr("contacts_import"), None);
                #[cfg(not(target_os = "android"))]
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    self.use_contacts_file(cx, &path.display().to_string());
                }
            }
            OPEN => {
                let typed = self.ui.text_input(cx, ids!(paste_input)).text().trim().to_string();
                if typed.is_empty() {
                    self.ui.text_input(cx, ids!(paste_input)).set_key_focus(cx);
                } else if let Some(file) = self.contacts_file.chosen.clone() {
                    // Takes a moment on a slow phone.
                    self.say_over_contacts_body(cx, &i18n::tr("unlocking"));
                    bg_jobs::start_contacts_import(self.namespace.clone(), file, typed);
                }
            }
            _ => self.close_sheet(cx),
        }
    }

    /// One of the two choices on [`EXPORT`].
    fn choose_contacts_file(&mut self, cx: &mut Cx, locked: bool) {
        if host::contacts_to_export(&self.namespace) == 0 {
            self.show_contacts_file_error(cx, &i18n::tr("none"));
        } else if locked {
            self.open_page(cx, LOCK);
        } else {
            self.clear_contacts_file_error(cx);
            bg_jobs::start_contacts_export(self.namespace.clone(), None);
        }
    }

    /// A file was chosen, plain or locked: the file itself says which.
    pub(crate) fn use_contacts_file(&mut self, cx: &mut Cx, picked: &str) {
        if self.page != IMPORT {
            // Android closed the window behind the dialog: this is a new one, without the page.
            self.open_settings_page_again(cx, IMPORT);
        }
        if self.page != IMPORT {
            return;
        }
        let read = host::read_picked_file(picked, host::MAX_CONTACTS_FILE_BYTES)
            .and_then(|(_, bytes)| host::check_contacts_file(&bytes).map(|()| bytes));
        match read {
            Ok(bytes) if !host::contacts_file_needs_password(&bytes) => {
                // Many people take a moment.
                self.say_over_contacts_body(cx, &format!("{}…", i18n::tr("contacts_import")));
                bg_jobs::start_contacts_import(self.namespace.clone(), bytes, String::new());
            }
            Ok(bytes) => {
                self.contacts_file.chosen = Some(bytes);
                self.next_contacts_page(cx, OPEN);
            }
            Err(e) => self.show_contacts_file_error(cx, &e),
        }
    }

    pub(crate) fn apply_contacts_job(&mut self, cx: &mut Cx) {
        match bg_jobs::take_contacts_job() {
            Some(ContactsJob::Export(made)) if matches!(self.page.as_str(), EXPORT | LOCK) => match made {
                Ok(made) => {
                    self.contacts_file.to_save = made;
                    self.ask_where_contacts_go(cx);
                }
                Err(e) => self.show_contacts_file_error(cx, &e),
            },
            Some(ContactsJob::Import(done)) if matches!(self.page.as_str(), IMPORT | OPEN) => match done {
                Ok(done) => {
                    self.contacts_file.chosen = None;
                    self.contacts_file.result = import_result(done);
                    self.next_contacts_page(cx, DONE);
                }
                Err(e) => self.show_contacts_file_error(cx, &e),
            },
            _ => {}
        }
    }

    fn ask_where_contacts_go(&mut self, cx: &mut Cx) {
        let name = host::contacts_file_name(self.page == LOCK);
        #[cfg(target_os = "android")]
        {
            self.asked_where = true;
            android_pick::keep_to_save(self.contacts_file.to_save.0.clone());
            android_pick::ask_where_to_save(cx, android_pick::CONTACTS_FILE, name);
        }
        #[cfg(not(target_os = "android"))]
        if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file() {
            self.write_contacts_file(cx, &path.display().to_string());
        }
    }

    pub(crate) fn write_contacts_file(&mut self, cx: &mut Cx, place: &str) {
        let (bytes, n) = std::mem::take(&mut self.contacts_file.to_save);
        match host::write_picked_file(place, &bytes) {
            Ok(()) if matches!(self.page.as_str(), EXPORT | LOCK) => {
                let import = i18n::tr("contacts_import");
                self.contacts_file.result = i18n::trf("contacts_saved", &[("n", &n.to_string()), ("import", &import)]);
                self.next_contacts_page(cx, SAVED);
            }
            Ok(()) => {}
            Err(e) => self.show_contacts_file_error(cx, &e),
        }
    }

    /// After the password was right on the delete question.
    pub(crate) fn export_after_unlock(&mut self, cx: &mut Cx) {
        if std::mem::take(&mut self.contacts_file.after_unlock) && !self.ui_locked && self.page.is_empty() {
            self.open_page(cx, EXPORT);
        }
    }

    pub(crate) fn on_contacts_file_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(export_button)).clicked(actions) {
            self.open_page(cx, EXPORT);
        }
        if self.ui.button(cx, ids!(import_button)).clicked(actions) {
            self.open_page(cx, IMPORT);
        }
        for (id, locked) in [(ids!(contacts_plain_button), false), (ids!(contacts_locked_button), true)] {
            if self.ui.button(cx, id).clicked(actions) {
                self.choose_contacts_file(cx, locked);
            }
        }
        let enter = match self.page.as_str() {
            LOCK => self.ui.text_input(cx, ids!(alias_input)).returned(actions).is_some(),
            OPEN => self.ui.text_input(cx, ids!(paste_input)).returned(actions).is_some(),
            _ => false,
        };
        if enter {
            self.answer_contacts_file_page(cx);
        }
        if self.ui.button(cx, ids!(delete_export_button)).clicked(actions) {
            self.contacts_file.after_unlock = true;
            self.submit_unlock(cx);
        }
    }
}

/// How to take the contacts along, for whoever is about to leave an old account.
pub(crate) fn take_contacts_along() -> String {
    i18n::trf("contacts_first", &[("export", &i18n::tr("contacts_export"))])
}

fn import_result(done: ImportedContacts) -> String {
    let counts = [("n", done.added.to_string()), ("m", done.already_here.to_string())];
    let counts: Vec<(&str, &str)> = counts.iter().map(|(name, n)| (*name, n.as_str())).collect();
    let mut lines = vec![i18n::trf("contacts_done", &counts)];
    if done.new_to_them {
        lines.push(i18n::tr("contacts_new_person"));
    }
    lines.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_people_of_another_account_have_to_be_told() {
        let text = |new_to_them| import_result(ImportedContacts { added: 12, already_here: 3, new_to_them });
        assert!(text(true).contains("12") && text(true).contains('3'));
        assert!(text(true).contains(&i18n::tr("contacts_new_person")));
        assert!(!text(false).contains(&i18n::tr("contacts_new_person")));
    }
}
