//! How often this device asks for the password: the page in Settings, and what follows from the
//! choice when the app starts or comes back. See docs/IDENTITY.md.
use std::time::{Duration, Instant};

use ghalbol_core::host::{self, AskPassword};
use makepad_widgets::*;

use crate::App;
use crate::bg_jobs;
use crate::env_load::{splash_f64, splash_string};
use crate::i18n;
use crate::menu_row;

pub(crate) const PAGE: &str = "ask_password";

/// A key store that takes longer than this: show the password page meanwhile.
const HIDE_PASSWORD_PAGE: Duration = Duration::from_secs(2);

struct Choice {
    ask: AskPassword,
    id: &'static str,
    name: &'static str,
    about: &'static str,
}

const CHOICES: [Choice; 3] = [
    Choice { ask: AskPassword::Away, id: "away", name: "ask_away", about: "" },
    Choice { ask: AskPassword::Start, id: "start", name: "ask_start", about: "ask_start_body" },
    Choice { ask: AskPassword::Never, id: "never", name: "ask_never", about: "ask_never_body" },
];

impl App {
    pub(crate) fn show_ask_password(&mut self, cx: &mut Cx) {
        self.show_sheet(cx, PAGE, &i18n::tr("ask_password_title"), String::new(), "");
        self.paint_ask_password(cx, host::ask_password(&self.namespace), None);
    }

    fn paint_ask_password(&mut self, cx: &mut Cx, chosen: AskPassword, error: Option<String>) {
        let note = i18n::tr("ask_password_note");
        let body = error.map_or(note.clone(), |e| format!("{}\n\n{note}", i18n::shown_error(&e)));
        // The rows are drawn anew with the text of the state: both have to know it.
        let text = body.clone();
        script_eval!(cx, {
            mod.state.sheet_body = #(text)
            mod.state.asks = []
            true
        });
        for choice in CHOICES {
            // A window on a computer is not "away": people leave it open beside others.
            if choice.ask == AskPassword::Away && !cfg!(phone) {
                continue;
            }
            let on = choice.ask == chosen;
            let sign = if on { menu_row::CHOSEN } else { menu_row::NOT_CHOSEN };
            let name = i18n::tr(choice.name);
            // On a phone the account is open by then: only the screen asks.
            let about = match choice.ask {
                AskPassword::Away | AskPassword::Start if cfg!(phone) => "ask_arrives",
                _ => choice.about,
            };
            let about = if about.is_empty() { String::new() } else { i18n::tr(about) };
            let id = choice.id;
            script_eval!(cx, {
                mod.state.asks.push({ id: #(id) name: #(name) about: #(about) sign: #(sign) on: #(on) })
                true
            });
        }
        script_eval!(cx, { ui.sheet_copy.render() });
        self.sync_sheet_body_text(cx, &body);
    }

    /// A choice was tapped.
    pub(crate) fn sync_ask_password(&mut self, cx: &mut Cx) {
        let tapped = script_eval!(cx, { mod.state.ask_gen });
        let tapped = splash_f64(cx, tapped);
        if tapped == self.seen_ask || tapped == 0.0 {
            return;
        }
        self.seen_ask = tapped;
        let id = script_eval!(cx, { mod.state.ask });
        let id = splash_string(cx, id);
        let Some(choice) = CHOICES.iter().find(|c| c.id == id) else { return };
        if self.page != PAGE || self.ask_changing || choice.ask == host::ask_password(&self.namespace) {
            return;
        }
        self.ask_changing = true;
        self.paint_ask_password(cx, choice.ask, None);
        bg_jobs::start_ask_change(self.namespace.clone(), choice.ask);
    }

    pub(crate) fn take_ask_password(&mut self, cx: &mut Cx) {
        let Some(done) = bg_jobs::take_ask_change() else { return };
        self.ask_changing = false;
        if self.page != PAGE {
            return;
        }
        self.paint_ask_password(cx, host::ask_password(&self.namespace), done.err());
    }

    /// The app starts and the account opens by itself: no password page until it is known whether the
    /// window asks.
    pub(crate) fn open_without_password(&mut self, cx: &mut Cx) {
        if self.session.is_some() || !host::opens_by_itself(&self.namespace) {
            return;
        }
        bg_jobs::start_kept_account(self.namespace.clone());
        self.ui.widget(cx, ids!(unlock_scroll)).set_visible(cx, false);
        self.password_page_hidden = Some(Instant::now());
    }

    pub(crate) fn stop_hiding_password_page(&mut self, cx: &mut Cx) {
        let over = |since: Instant| since.elapsed() > HIDE_PASSWORD_PAGE || !bg_jobs::unlock_busy();
        if self.password_page_hidden.is_some_and(over) {
            self.password_page_hidden = None;
            self.ui.widget(cx, ids!(unlock_scroll)).set_visible(cx, true);
            self.ui.redraw(cx);
        }
    }

    pub(crate) fn show_kept_account(&mut self, cx: &mut Cx, net_status: String) {
        self.join_running_session();
        // Without an account, or after **Lock**: the fingerprint is asked for now.
        self.ask_fingerprint = self.session.is_none() || self.ui_locked;
        if self.session.is_some() {
            self.use_saved_language(cx);
        }
        self.push_identity_copy(cx);
        self.show_joined_session(cx);
        if self.ui_locked {
            self.show_identity_status(cx, &i18n::tr("locked_hint"));
        }
        if !net_status.is_empty() && !self.ui_locked {
            self.show_chat_error(cx, net_status);
        }
    }

    #[cfg(phone)]
    pub(crate) fn note_away(&mut self) {
        host::note_away();
        self.call_when_left = self.call_open.then(|| self.call.view.call_id.clone());
    }

    /// Whoever was talking all the time was not away.
    #[cfg(phone)]
    pub(crate) fn lock_after_long_away(&mut self, cx: &mut Cx) {
        let talked = self.call_when_left.take();
        let still_talks = self.call_open && talked.is_some_and(|id| id == self.call.view.call_id);
        if host::back_from_away(&self.namespace) && !still_talks && self.session.is_some() && !self.ui_locked {
            self.submit_lock(cx);
        }
    }
}

/// iOS started the app for a call or a message, and there may be no window. True once the account is
/// open.
#[cfg(target_os = "ios")]
pub(crate) fn open_account_when_woken() -> bool {
    let namespace = host::default_app_namespace();
    i18n::set_lang(&host::ui_locale(&namespace).unwrap_or_else(i18n::system_code));
    bg_jobs::open_kept_account(&namespace).is_some()
}

/// `GhalbolStart.java`: the phone was restarted, the app updated or ended by Android, and there is no
/// window. True once the account is open, so that messages and calls arrive.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_makepad_android_GhalbolStart_openAccount(
    env: *mut std::ffi::c_void,
    _class: *mut std::ffi::c_void,
    context: *mut std::ffi::c_void,
) -> bool {
    std::panic::catch_unwind(|| {
        crate::env_load::load_env_once();
        // SAFETY: Java is calling with them now.
        unsafe { host::install_android_context_from_java(env, context) };
        let namespace = host::default_app_namespace();
        i18n::set_lang(&host::ui_locale(&namespace).unwrap_or_else(i18n::system_code));
        bg_jobs::open_kept_account(&namespace).is_some()
    })
    .unwrap_or(false)
}
