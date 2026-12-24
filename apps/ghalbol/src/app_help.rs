//! Terms, privacy, help, version, reporting a person, and the note about the app's own failures.
use makepad_widgets::*;
use ghalbol_core::host;
use ghalbol_core::links::{self, Page, SUPPORT_EMAIL};
use ghalbol_core::problem_note;
use crate::App;
use crate::i18n;

/// The one version number of every package, from `Cargo.toml` (baked by `build.rs`).
pub(crate) const VERSION: &str = env!("GHALBOL_VERSION");

impl App {
    /// The words of this module, in the chosen language.
    pub(crate) fn push_help_texts(&self, cx: &mut Cx) {
        let labels = [
            (ids!(setup_terms_button), "terms"),
            (ids!(setup_privacy_button), "privacy"),
            (ids!(help_button), "help"),
            (ids!(terms_button), "terms"),
            (ids!(privacy_button), "privacy"),
            (ids!(licences_button), "licences"),
            (ids!(problem_button), "problem_nav"),
            (ids!(menu_report_button), "report"),
        ];
        for (id, key) in labels {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
        self.ui
            .text_input(cx, ids!(terms_agree_lbl))
            .set_text(cx, &i18n::tr("terms_agree"));
        self.ui
            .text_input(cx, ids!(version_lbl))
            .set_text(cx, &format!("Ghal Bol {VERSION}"));
        self.sync_problem_row(cx);
    }

    pub(crate) fn sync_problem_row(&self, cx: &mut Cx) {
        self.ui
            .widget(cx, ids!(problem_button))
            .set_visible(cx, problem_note::read().is_some());
    }

    pub(crate) fn on_help_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let pages = [
            (ids!(setup_terms_button), Page::Terms),
            (ids!(setup_privacy_button), Page::Privacy),
            (ids!(help_button), Page::Help),
            (ids!(terms_button), Page::Terms),
            (ids!(privacy_button), Page::Privacy),
            (ids!(licences_button), Page::Licences),
            (ids!(update_button), Page::LinuxDownload),
        ];
        for (id, page) in pages {
            if self.ui.button(cx, id).clicked(actions)
                && let Err(e) = links::open_page(page)
            {
                host::log_warning("links", &e);
            }
        }
        if self.ui.button(cx, ids!(problem_button)).clicked(actions) {
            self.open_page(cx, "problem");
        }
        if self.ui.button(cx, ids!(menu_report_button)).clicked(actions) {
            self.set_chat_menu_open(cx, false);
            if !self.open_peer.is_empty() {
                self.open_page(cx, "report");
            }
        }
    }

    /// The sheet of `page` ("report" or "problem"): what the mail will say, before it exists.
    pub(crate) fn show_mail_sheet(&mut self, cx: &mut Cx, page: &str) {
        let (title, body) = if page == "report" {
            self.sheet_peer = self.open_peer.clone();
            (i18n::tr("report"), i18n::trf("report_body", &[("email", SUPPORT_EMAIL)]))
        } else {
            let note = problem_note::read().unwrap_or_default();
            (i18n::tr("help"), format!("{}\n\n{note}", i18n::tr("problem_body")))
        };
        self.show_sheet(cx, page, &title, body, &i18n::tr("send"));
    }

    /// Hand the mail of the open sheet to the person's mail app.
    pub(crate) fn send_mail_sheet(&mut self, cx: &mut Cx, page: &str) -> Result<String, String> {
        if page == "report" {
            let about = format!("{}: {}\n\n", i18n::tr("public_key"), self.sheet_peer);
            links::write_to_support(&i18n::tr("report"), &about)?;
        } else {
            links::write_to_support("Ghal Bol", &problem_note::read().unwrap_or_default())?;
            problem_note::drop_note();
            self.sync_problem_row(cx);
        }
        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    /// Android's version name is a second place in the same file; stores show it.
    #[test]
    fn android_and_desktop_have_one_version() {
        let manifest = include_str!("../Cargo.toml");
        assert!(manifest.contains(&format!("version_name = \"{}\"", super::VERSION)));
    }
}
