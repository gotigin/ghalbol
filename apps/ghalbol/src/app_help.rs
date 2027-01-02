//! Terms, privacy, help, version, what the phone must allow, and where to write to us (`app_write`).
use std::time::Duration;
#[cfg(target_os = "android")]
use std::time::Instant;

use makepad_widgets::*;
use ghalbol_core::host::{self, MissingPermissions};
use ghalbol_core::links::{self, Page};
use ghalbol_core::problem_note;
use ghalbol_core::self_update::{self, Stage};
use ghalbol_core::update_check::{self, Newer};
use crate::App;
use crate::i18n;
use crate::menu_row::MenuRowWidgetRefExt;

/// The clocks notice a pause up to two seconds after the app runs again.
const LOOK_FOR_PAUSE: Duration = Duration::from_secs(4);

/// The one version number of every package, from `Cargo.toml` (baked by `build.rs`).
pub(crate) const VERSION: &str = env!("GHALBOL_VERSION");

/// The page about the time in which the app was off.
pub(crate) const OFF_PAGE: &str = "was_off";

fn off_line(lang: &str, off: host::OffTime) -> String {
    // The day only where the two are not of the same one.
    let from = crate::chat_helpers::day_and_clock(lang, off.to_ms, off.from_ms);
    let to = crate::chat_helpers::day_and_clock(lang, off.from_ms, off.to_ms);
    i18n::trf("was_off", &[("from", &from), ("to", &to)])
}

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
            (ids!(background_button), "background_title"),
            (ids!(allow_button), "allow_title"),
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
            .set_text(cx, &format!("GhalBol {VERSION}"));
        self.show_update(cx);
        self.write_off_time(cx, host::off_time());
        self.sync_problem_row(cx);
        // Only phones stop apps that are not on the screen.
        self.ui
            .widget(cx, ids!(background_button))
            .set_visible(cx, cfg!(target_os = "android"));
        self.sync_allow_row(cx);
    }

    /// The app is back in front. Not before the first unlock.
    pub(crate) fn look_for_update(&self) {
        if self.session.is_some() {
            crate::bg_jobs::look_for_update();
        }
    }

    /// The newer version: above the chats until the person puts it aside, and in Settings always.
    pub(crate) fn show_update(&self, cx: &mut Cx) {
        let there = match &self.newer {
            Some(Newer { version: Some(version), .. }) => {
                i18n::trf("update_ready", &[("version", version)])
            }
            Some(_) => i18n::tr("update_there"),
            None => String::new(),
        };
        let (text, button) = match self.update_stage {
            Stage::Downloading(Some(percent)) => (format!("{} {percent} %", i18n::tr("downloading")), None),
            Stage::Downloading(None) => (i18n::tr("downloading"), None),
            Stage::Ready if self.update_wanted => (i18n::tr("update_after_call"), None),
            Stage::Restart => (i18n::tr("update_after_call"), None),
            Stage::Ready => (there, Some("update_restart")),
            Stage::Installing => (there, None),
            Stage::Failed => (i18n::tr("update_failed"), Some("update_now")),
            Stage::Offered => (there, Some("update_now")),
        };
        let button = button.map(i18n::tr);
        self.ui.text_input(cx, ids!(update_lbl)).set_text(cx, &text);
        self.ui.button(cx, ids!(update_button)).set_text(cx, button.as_deref().unwrap_or_default());
        self.ui.widget(cx, ids!(update_button)).set_visible(cx, button.is_some());
        let line = button.map_or(text.clone(), |button| format!("{text} — {button}"));
        self.ui.button(cx, ids!(settings_update_button)).set_text(cx, &line);
        self.ui.widget(cx, ids!(settings_update_button)).set_visible(cx, self.newer.is_some());
        let offered = self
            .newer
            .as_ref()
            .is_some_and(|newer| !update_check::is_aside(&self.namespace, newer));
        self.ui.widget(cx, ids!(update_row)).set_visible(cx, offered);
    }

    /// Not for a version that the person put aside.
    pub(crate) fn download_update_by_itself(&self) {
        if let Some(newer) = &self.newer
            && host::updates_by_themselves(&self.namespace)
            && !update_check::is_aside(&self.namespace, newer)
        {
            self_update::download_by_itself(newer);
        }
    }

    /// The button beside the newer version.
    fn tap_update(&mut self, cx: &mut Cx) {
        let Some(newer) = &self.newer else { return };
        match self_update::stage() {
            Stage::Offered if self_update::is_possible() => self_update::download(newer),
            Stage::Offered | Stage::Failed => {
                if let Err(e) = update_check::open_update() {
                    host::log_warning("update", &e);
                }
            }
            Stage::Ready => {
                self.update_wanted = true;
                self.show_update(cx);
                self.go_on_with_update(cx);
            }
            Stage::Downloading(_) | Stage::Installing | Stage::Restart => {}
        }
    }

    /// Shows the next step, and takes it when it ends the app: never during a call.
    pub(crate) fn go_on_with_update(&mut self, cx: &mut Cx) {
        #[cfg(not(target_os = "android"))]
        self.look_for_update();
        let stage = self_update::stage();
        if self.update_stage != stage {
            self.update_stage = stage;
            self.show_update(cx);
        }
        let installs = self.update_wanted && stage == Stage::Ready;
        let restarts = stage == Stage::Restart && !self.update_left;
        if !(installs || restarts) || host::call_view().phase != host::CallPhase::None {
            return;
        }
        self.save_drafts(cx);
        if installs {
            self.update_wanted = false;
            self_update::install();
            return;
        }
        self.update_left = true;
        match self_update::restart() {
            Ok(()) => cx.quit(),
            Err(e) => host::log_warning("update", &e),
        }
    }

    /// In Settings only while something is missing.
    pub(crate) fn sync_allow_row(&self, cx: &mut Cx) {
        self.ui
            .widget(cx, ids!(allow_button))
            .set_visible(cx, !MissingPermissions::now().is_empty());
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
        ];
        for (id, page) in pages {
            if self.ui.button(cx, id).clicked(actions)
                && let Err(e) = links::open_page(page)
            {
                host::log_warning("links", &e);
            }
        }
        let update = self.ui.button(cx, ids!(update_button)).clicked(actions)
            || self.ui.button(cx, ids!(settings_update_button)).clicked(actions);
        if update {
            self.tap_update(cx);
        }
        if self.ui.button(cx, ids!(update_aside_button)).clicked(actions)
            && let Some(newer) = &self.newer
        {
            if let Err(e) = update_check::put_aside(&self.namespace, newer) {
                host::log_warning("update", &e);
            }
            self.ui.widget(cx, ids!(update_row)).set_visible(cx, false);
        }
        if self.ui.button(cx, ids!(off_button)).clicked(actions) {
            self.open_page(cx, OFF_PAGE);
        }
        if self.ui.button(cx, ids!(off_aside_button)).clicked(actions) {
            self.put_off_time_aside(cx);
        }
        if self.ui.button(cx, ids!(problem_button)).clicked(actions) {
            self.open_page(cx, crate::app_write::PROBLEM);
        }
        if self.ui.button(cx, ids!(background_button)).clicked(actions) {
            self.open_page(cx, "background");
        }
        if self.ui.button(cx, ids!(allow_button)).clicked(actions) {
            self.open_allow_page(cx, MissingPermissions::ALL);
        }
        if self.ui.menu_row(cx, ids!(menu_report_button)).clicked(actions) {
            self.set_chat_menu_open(cx, false);
            if !self.open_peer.is_empty() {
                self.open_page(cx, crate::app_write::REPORT);
            }
        }
    }

    /// Above the chats, until the person puts it aside or has read the page.
    pub(crate) fn show_off_time(&mut self, cx: &mut Cx, off: Option<host::OffTime>) {
        self.shown_off_time = off;
        self.write_off_time(cx, off);
    }

    fn write_off_time(&self, cx: &mut Cx, off: Option<host::OffTime>) {
        if let Some(off) = off {
            self.ui.button(cx, ids!(off_button)).set_text(cx, &off_line(&self.lang, off));
        }
        self.ui.widget(cx, ids!(off_row)).set_visible(cx, off.is_some());
        self.ui.widget(cx, ids!(roster_head)).redraw(cx);
    }

    /// It is known a moment after the account is open, and also when no window was there.
    pub(crate) fn look_for_off_time(&mut self, cx: &mut Cx) {
        let off = host::off_time();
        if off != self.shown_off_time {
            self.show_off_time(cx, off);
        }
    }

    fn put_off_time_aside(&mut self, cx: &mut Cx) {
        host::put_off_time_aside();
        self.show_off_time(cx, None);
    }

    /// What the time without the app meant, and what helps against the next one.
    pub(crate) fn show_off_sheet(&mut self, cx: &mut Cx) {
        let Some(off) = self.shown_off_time else { return };
        let body = i18n::tr("was_off_body");
        let (body, action) = match off.why {
            host::WhyOff::Problem => (body, "problem_nav"),
            host::WhyOff::Restart => (body, "ask_password_title"),
            host::WhyOff::Closed => {
                let help = match host::background() {
                    host::Background::Limited => "background_limited",
                    _ => "background_maker",
                };
                (format!("{body}\n\n{}", i18n::tr(help)), "background_open")
            }
        };
        self.show_sheet(cx, OFF_PAGE, &off_line(&self.lang.clone(), off), body, &i18n::tr(action));
    }

    pub(crate) fn off_sheet_go(&mut self, cx: &mut Cx) {
        let Some(off) = self.shown_off_time else { return };
        self.put_off_time_aside(cx);
        match off.why {
            host::WhyOff::Problem => self.open_page(cx, crate::app_write::PROBLEM),
            host::WhyOff::Restart => self.open_page(cx, crate::app_ask_password::PAGE),
            host::WhyOff::Closed => host::open_background_settings(),
        }
    }

    /// Whether the phone lets messages and calls through while the screen is off, and what to do.
    pub(crate) fn show_background_sheet(&mut self, cx: &mut Cx) {
        let body = match host::background() {
            host::Background::Free => "background_free",
            host::Background::Limited => "background_limited",
            host::Background::Maker => "background_maker",
        };
        let mut text = i18n::tr(body);
        if body == "background_limited" {
            // Seen on vivo: the switch was on, and the phone went on saving.
            text = format!("{text}\n\n{}", i18n::tr("background_switch"));
        }
        let (title, action) = (i18n::tr("background_title"), i18n::tr("background_open"));
        self.show_sheet(cx, "background", &title, text, &action);
    }

    /// Say that `what` is not allowed, with the way to the phone's settings.
    pub(crate) fn open_allow_page(&mut self, cx: &mut Cx, what: MissingPermissions) {
        self.allow = what;
        self.open_page(cx, "allow");
    }

    /// Of what the page "allow" is about.
    pub(crate) fn missing(&self) -> MissingPermissions {
        MissingPermissions::now().only(self.allow)
    }

    pub(crate) fn show_allow_sheet(&mut self, cx: &mut Cx) {
        let missing = self.missing();
        let lines = [
            (MissingPermissions::NOTICES, "allow_notices"),
            (MissingPermissions::LOCK_SCREEN, "allow_lock_screen"),
            (MissingPermissions::MICROPHONE, "allow_microphone"),
            (MissingPermissions::CAMERA, "allow_camera"),
        ];
        let body: Vec<String> =
            lines.into_iter().filter(|(one, _)| missing.has(*one)).map(|(_, key)| format!("• {}", i18n::tr(key))).collect();
        let (title, action) = (i18n::tr("allow_title"), i18n::tr("background_open"));
        self.show_sheet(cx, "allow", &title, body.join("\n"), &action);
    }

    /// Back in the app, perhaps from the phone's settings or from the question about notices:
    /// Makepad passes on no answer to that one.
    #[cfg(target_os = "android")]
    pub(crate) fn look_at_permissions_again(&mut self, cx: &mut Cx) {
        if std::mem::take(&mut self.asking_notices) {
            self.look_at_permissions = true;
        }
        self.sync_allow_row(cx);
        if self.page == "allow" {
            if self.missing().is_empty() {
                self.close_sheet(cx);
            } else {
                self.show_allow_sheet(cx);
            }
        }
    }

    /// Once, after the question about notices: without them nobody notices a message or a call.
    pub(crate) fn tell_about_permissions(&mut self, cx: &mut Cx) {
        if !self.look_at_permissions || self.is_busy() {
            return;
        }
        self.look_at_permissions = false;
        if host::take_missing_notice() {
            self.open_allow_page(cx, MissingPermissions::TO_BE_REACHED);
        }
    }

    /// A page that comes by itself would interrupt something.
    pub(crate) fn is_busy(&self) -> bool {
        let reads_a_chat = !self.open_peer.is_empty() && (self.shell_split || self.narrow_show_room);
        // Before the first unlock there is no session, and what was told cannot be read yet.
        self.session.is_none()
            || self.ui_locked
            || self.only_chat
            || self.must_choose_copies
            || self.asking_notices
            || self.call_open
            || !self.page.is_empty()
            || reads_a_chat
    }

    /// Once, after the phone has stopped the app or at the first start on a phone known for that, and
    /// only where it interrupts nothing.
    pub(crate) fn tell_about_background(&mut self, cx: &mut Cx) {
        if !self.look_at_background || self.is_busy() {
            return;
        }
        if host::take_background_notice(&self.namespace) {
            self.look_at_background = false;
            self.open_page(cx, "background");
            return;
        }
        // Resume can come before the clocks have compared: keep looking until they have.
        if self
            .look_at_background_at
            .is_some_and(|at| at.elapsed() >= LOOK_FOR_PAUSE)
        {
            self.look_at_background = false;
        }
    }

    /// The app started, or is back in front, perhaps from the phone's settings.
    #[cfg(target_os = "android")]
    pub(crate) fn look_at_background_again(&mut self, cx: &mut Cx) {
        self.look_at_background = true;
        self.look_at_background_at = Some(Instant::now());
        if self.page == "background" {
            self.show_background_sheet(cx);
        }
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
