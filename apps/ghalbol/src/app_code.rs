//! The recovery code: offered once, shown again in Settings, and saved as a page to print. Typing it
//! is on the password screen (`by_code` in app_shell.rs). See docs/IDENTITY.md § Recovery code.
use makepad_widgets::*;
use ghalbol_core::host;
use crate::App;
use crate::chat_helpers::*;
use crate::i18n;

/// The offer after an account was made, or once for an account from before there was a code.
pub(crate) const OFFER: &str = "code_new";
/// Settings: asks for the password first.
pub(crate) const ASK: &str = "code";
/// Settings, after the password.
pub(crate) const SHOWN: &str = "code_shown";

const PAGE_NAME: &str = "GhalBol recovery code.html";

impl App {
    pub(crate) fn push_code_texts(&self, cx: &mut Cx) {
        for (id, key) in [
            (ids!(code_button), "code_use"),
            (ids!(code_page_button), "code_title"),
            (ids!(code_save_button), "code_save"),
        ] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
        // Turning the phone sets the screens anew.
        if self.code_open {
            self.paint_code(cx);
        }
    }

    pub(crate) fn offer_code(&mut self, cx: &mut Cx) {
        self.code_open = true;
        self.open_page(cx, OFFER);
    }

    /// The same on a device that never asks for the password. Nobody has typed it now, so the page
    /// asks for it before it shows the code.
    pub(crate) fn offer_code_unopened(&mut self, cx: &mut Cx) {
        let never = host::ask_password(&self.namespace) == host::AskPassword::Never;
        let free = !self.only_chat && self.page.is_empty() && self.open_peer.is_empty();
        if never && free && host::offers_due(&self.namespace).0 {
            self.code_offered = true;
            self.open_page(cx, ASK);
        }
    }

    pub(crate) fn open_code_page(&mut self, cx: &mut Cx, page: &str) {
        // Forward and Back find these pages again, but only the password shows the code again.
        let page = if self.code_open { page } else { ASK };
        let body = if page == ASK { "code_opens" } else { "code_body" };
        let action = if page == SHOWN { String::new() } else { i18n::tr("go_on") };
        self.show_sheet(cx, page, &i18n::tr("code_title"), i18n::tr(body), &action);
    }

    pub(crate) fn show_code_box(&mut self, cx: &mut Cx, page: &str) {
        let shown = matches!(page, OFFER | SHOWN) && self.code_open;
        self.ui.widget(cx, ids!(code_box)).set_visible(cx, shown);
        if shown {
            self.ui.button(cx, ids!(code_save_button)).set_text(cx, &i18n::tr("code_save"));
            self.paint_code(cx);
        } else {
            self.forget_code(cx);
        }
    }

    fn paint_code(&self, cx: &mut Cx) {
        match host::recovery_code() {
            Ok(code) => self.ui.text_input(cx, ids!(code_lbl)).set_text(cx, &code),
            Err(e) => self.ui.text_input(cx, ids!(code_lbl)).set_text(cx, &i18n::shown_error(&e)),
        }
    }

    /// The code leaves the screen's memory with its page. Whoever has seen it is not asked again.
    pub(crate) fn forget_code(&mut self, cx: &mut Cx) {
        let passed = self.page != ASK && std::mem::take(&mut self.code_offered);
        let shown = std::mem::take(&mut self.code_open);
        if shown || passed {
            // The lock takes the page away as well; that is no answer.
            if !self.ui_locked {
                host::code_offer_answered(&self.namespace);
            }
            self.ui.text_input(cx, ids!(code_lbl)).set_text(cx, "");
        }
    }

    /// The keyboard treats the code like a password that is shown: it suggests nothing and learns
    /// nothing. Whoever types from paper has to see it.
    pub(crate) fn guard_code_field(&self, cx: &mut Cx) {
        let field = self.ui.text_input(cx, ids!(code_input));
        field.set_is_password(cx, true);
        field.toggle_is_password(cx);
    }

    /// The button at the bottom.
    pub(crate) fn answer_code_page(&mut self, cx: &mut Cx) {
        if self.page != ASK {
            self.close_sheet(cx);
            return;
        }
        match host::reveal_secret(&self.namespace, self.paste.trim()) {
            Ok(_) => {
                self.code_open = true;
                self.open_page(cx, SHOWN);
            }
            Err(e) => {
                let e = clamp_ui_display_line(&i18n::shown_error(&e));
                self.sync_sheet_body_text(cx, &e);
            }
        }
    }

    pub(crate) fn on_code_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(code_button)).clicked(actions) {
            self.by_code = true;
            self.reset_unlock_screen(cx);
        }
        if self.ui.button(cx, ids!(code_page_button)).clicked(actions) {
            self.open_page(cx, ASK);
        }
        if self.ui.button(cx, ids!(code_save_button)).clicked(actions) && self.code_open {
            #[cfg(target_os = "android")]
            android_pick::ask_where_to_save(cx, android_pick::CODE_PAGE, PAGE_NAME.into());
            #[cfg(not(target_os = "android"))]
            if let Some(path) = rfd::FileDialog::new().set_file_name(PAGE_NAME).save_file() {
                self.save_code_page(cx, &path.display().to_string());
            }
        }
    }

    pub(crate) fn save_code_page(&mut self, cx: &mut Cx, place: &str) {
        let page = host::recovery_code().map(|code| code_page(&code));
        let text = match page.and_then(|page| host::write_picked_file(place, page.as_bytes())) {
            Ok(()) => i18n::tr("saved_prefix"),
            Err(e) => i18n::shown_error(&e),
        };
        self.ui.button(cx, ids!(code_save_button)).set_text(cx, &text);
    }
}

/// A page that any browser shows and prints.
fn code_page(code: &str) -> String {
    let plain = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;");
    let title = plain(&i18n::tr("code_title"));
    let body = plain(&i18n::tr("code_body"));
    format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">\
         <title>GhalBol</title><style>body{{font:18px sans-serif;margin:2em;max-width:36em}}\
         pre{{font:bold 26px monospace;line-height:1.7;direction:ltr}}</style></head>\n\
         <body dir=\"auto\"><h1 dir=\"auto\">GhalBol: {title}</h1>\n<pre>{code}</pre>\n<p dir=\"auto\">{body}</p></body></html>\n"
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_printed_page_has_the_code_as_it_is_typed() {
        let page = super::code_page("02SGA NX9ZH 791R9\nSNGZD 2RZP1 2DJV1");
        assert!(page.contains("<pre>02SGA NX9ZH 791R9\nSNGZD 2RZP1 2DJV1</pre>"));
    }
}
