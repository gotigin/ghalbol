//! The pages "Ringtone" and "Message sound" in Settings: listen to a sound, or choose it.
use ghalbol_core::sounds::{self, APP, DEVICE, For, NONE, Sound};
use makepad_widgets::*;

use crate::App;
#[cfg(target_os = "android")]
use crate::chat_helpers::android_pick;
use crate::env_load::{splash_f64, splash_string};
use crate::i18n;
use crate::menu_row;

pub(crate) const RINGTONE: &str = "sound_ringtone";
pub(crate) const MESSAGE: &str = "sound_message";

/// The page is about this one.
pub(crate) fn of_page(page: &str) -> Option<For> {
    match page {
        RINGTONE => Some(For::Calls),
        MESSAGE => Some(For::Messages),
        _ => None,
    }
}

impl App {
    pub(crate) fn push_sound_texts(&self, cx: &mut Cx) {
        for (id, key) in [(ids!(ringtone_button), RINGTONE), (ids!(message_sound_button), MESSAGE)] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
    }

    pub(crate) fn show_sounds(&mut self, cx: &mut Cx, page: &str) {
        self.show_sheet(cx, page, &i18n::tr(page), String::new(), &i18n::tr("choose_file_short"));
        self.of_device = of_page(page).map(sounds::of_device).unwrap_or_default();
        self.paint_sounds(cx, None);
    }

    fn paint_sounds(&mut self, cx: &mut Cx, error: Option<String>) {
        let Some(what) = of_page(&self.page) else { return };
        let now = sounds::now(what);
        let three = [(APP, "GhalBol".to_string()), (DEVICE, i18n::tr("sound_usual")), (NONE, i18n::tr("sound_none"))];
        let mut rows: Vec<Sound> = three
            .into_iter()
            .filter(|(id, _)| *id != DEVICE || sounds::device_has_one(what))
            .map(|(id, name)| Sound { id: id.into(), name })
            .collect();
        // A file of their own, which no list has.
        if !rows.iter().chain(&self.of_device).any(|s| s.id == now.id) {
            let name = if now.name.is_empty() { i18n::tr("file") } else { now.name.clone() };
            rows.push(Sound { id: now.id.clone(), name });
        }
        rows.extend(self.of_device.iter().cloned());

        // The rows are drawn anew with the text of the state: both have to know it.
        let body = error.map(|e| i18n::shown_error(&e)).unwrap_or_default();
        let text = body.clone();
        script_eval!(cx, {
            mod.state.sheet_body = #(text)
            mod.state.sounds = []
            true
        });
        for Sound { id, name } in rows {
            let on = id == now.id;
            let sign = if on { menu_row::CHOSEN } else { menu_row::NOT_CHOSEN };
            // Silence can't be heard.
            let plays = if id == NONE { "" } else { "\u{f04b}" };
            script_eval!(cx, {
                mod.state.sounds.push({ id: #(id) name: #(name) sign: #(sign) on: #(on) plays: #(plays) })
                true
            });
        }
        script_eval!(cx, { ui.sheet_copy.render() });
        self.sync_sheet_body_text(cx, &body);
    }

    /// A row was tapped, or its button to listen.
    pub(crate) fn sync_sounds(&mut self, cx: &mut Cx) {
        let tapped = script_eval!(cx, { mod.state.sound_gen });
        let tapped = splash_f64(cx, tapped);
        if tapped == self.seen_sound || tapped == 0.0 {
            return;
        }
        self.seen_sound = tapped;
        let id = script_eval!(cx, { mod.state.sound });
        let id = splash_string(cx, id);
        let only_listen = script_eval!(cx, { mod.state.sound_listen });
        let only_listen = splash_string(cx, only_listen) == "1";
        let Some(what) = of_page(&self.page) else { return };
        if only_listen {
            sounds::play(what, &id);
            return;
        }
        let mut error = None;
        if id != sounds::now(what).id {
            let name = self.of_device.iter().find(|s| s.id == id).map(|s| s.name.clone()).unwrap_or_default();
            error = sounds::choose(what, &Sound { id: id.clone(), name }).err();
            self.paint_sounds(cx, error.clone());
        }
        if error.is_none() {
            sounds::play(what, &id);
        }
    }

    /// The button at the bottom.
    pub(crate) fn pick_sound_file(&mut self, cx: &mut Cx) {
        sounds::stop();
        #[cfg(target_os = "android")]
        {
            let id = if self.page == RINGTONE { android_pick::RINGTONE } else { android_pick::MESSAGE_SOUND };
            android_pick::open(cx, id, &i18n::tr(&self.page), None);
        }
        #[cfg(not(target_os = "android"))]
        if let Some(path) = rfd::FileDialog::new().pick_file() {
            let page = self.page.clone();
            self.use_sound_file(cx, &page, &path.display().to_string());
        }
    }

    pub(crate) fn use_sound_file(&mut self, cx: &mut Cx, page: &str, picked: &str) {
        if self.page != page {
            // Android closed the window behind the dialog: this is a new one, without the page.
            self.open_settings_page_again(cx, page);
        }
        let Some(what) = of_page(page).filter(|_| self.page == page) else { return };
        let error = sounds::choose_file(what, picked).err();
        self.paint_sounds(cx, error.clone());
        if error.is_none() {
            sounds::play(what, &sounds::now(what).id);
        }
    }

    /// The page was left, or the app: nothing goes on playing.
    pub(crate) fn hush_left_page(&mut self) {
        let on = of_page(&self.page).is_some();
        if std::mem::replace(&mut self.on_sounds, on) && !on {
            sounds::stop();
        }
    }
}
