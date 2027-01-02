//! App methods (Makepad shell).
use crate::nav_bar::NavBarWidgetRefExt;
use makepad_widgets::*;
use ghalbol_core::chat_time;
use ghalbol_core::host::{self, FileStanding, RosterEntry};
use ghalbol_core::self_update;
use crate::app_call::AfterQuestion;
use crate::app_chat_list::ListFilter;
use crate::app_invite::shape_within;
use crate::App;
use crate::app_message::Fresh;
use crate::chat_helpers::*;
use crate::chat_photo::{self, ChatPhoto, ChatPhotoAction};
use crate::env_load::*;
use crate::i18n;
use crate::menu_row;
use crate::voice_bar::VoiceBarAction;

impl App {

    pub(crate) fn close_sheet(&mut self, cx: &mut Cx) {
        if self.must_choose_copies {
            self.skip_offer(cx);
            return;
        }
        if self.page == "scan" {
            self.end_qr_scan_ui();
        }
        self.page.clear();
        self.set_screen(cx, "hub");
        self.refresh_roster(cx);
        // Finished a sheet via Back button / action — replace so Forward does not
        // resurrect a completed flow. History walks use force_close_sheet instead.
        if !self.history_suppress {
            self.hub_history.replace_top(self.hub_snapshot());
        }
    }

    pub(crate) fn save_availability(&mut self, status: &str) -> Result<String, String> {
        let normalized = normalize_availability_status(status).unwrap_or_default();
        self.add_alias = normalized.clone();
        save_status_line(status)
    }

    pub(crate) fn apply_status_preset(&mut self, cx: &mut Cx, status: &str) {
        let msg = match save_status_line(status) {
            Ok(m) => i18n::shown(&m),
            Err(e) => i18n::shown_error(&e),
        };
        self.add_alias = status.to_string();
        let custom = self.add_alias.clone();
        script_eval!(cx, {
            mod.state.sheet_body = #(msg.clone())
            ui.sheet_copy.render()
        });
        self.sync_sheet_body_text(cx, &msg);
        self.ui.text_input(cx, ids!(alias_input)).set_text(cx, &custom);
        self.refresh_roster(cx);
    }

    pub(crate) fn sheet_go(&mut self, cx: &mut Cx) {
        let paste = self.ui.text_input(cx, ids!(paste_input)).text();
        if !paste.is_empty() {
            self.paste = paste;
        }
        let pk = self.ui.text_input(cx, ids!(pk_input)).text();
        if !pk.is_empty() || self.page == "password" {
            self.add_pk = pk;
        }
        let alias = self.ui.text_input(cx, ids!(alias_input)).text();
        if !alias.is_empty()
            || self.page == "about"
            || self.page == "password"
            || self.page == "rename"
        {
            self.add_alias = alias;
        }
        let page = self.page.clone();
        let ns = self.namespace.clone();
        let result = match page.as_str() {
            crate::app_forward::PAGE => {
                self.forward_now(cx);
                return;
            }
            "join" => {
                let invite = self.paste.trim();
                if invite.is_empty() {
                    Err("Paste an invitation link.".into())
                } else if crate::bg_jobs::invite_busy() {
                    Err("Join already in progress.".into())
                } else if crate::bg_jobs::start_accept_invite(ns.clone(), invite.to_string()) {
                    let joining = i18n::tr("joining");
                    script_eval!(cx, {
                        mod.state.sheet_body = #(joining.clone())
                        ui.sheet_copy.render()
                    });
                    self.sync_sheet_body_text(cx, &joining);
                    return;
                } else {
                    Err("Could not start join.".into())
                }
            }
            "rename" | "remove_contact" | "block" => match self.contact_sheet_go(cx, &page) {
                Ok(()) => return,
                Err(e) => Err(e),
            },
            "log_out" => {
                self.submit_logout(cx);
                return;
            }
            "about" => {
                let status = self.add_alias.trim().to_string();
                self.save_availability(&status)
            }
            "delivery" | "log" => Ok(String::new()),
            crate::app_help::OFF_PAGE => {
                self.off_sheet_go(cx);
                return;
            }
            "background" => {
                host::open_background_settings();
                return;
            }
            "allow" => {
                self.missing().open_settings();
                return;
            }
            page if crate::app_write::is_page(page) => {
                self.send_letter(cx);
                return;
            }
            "old_ask" | "old_send" => self.answer_old_messages_sheet(&page),
            crate::app_invite::PAGE => {
                self.invite_sheet_go(cx);
                return;
            }
            crate::app_invite::CONTACT_PAGE => {
                self.send_contact(cx);
                return;
            }
            page if crate::app_categories::is_page(page) => {
                self.category_sheet_go(cx);
                return;
            }
            crate::app_contact::KEY_PAGE => {
                self.copy_contact_key(cx);
                return;
            }
            "scan" => {
                match self.start_qr_scan() {
                    Ok(()) => Ok("Point the camera at an invitation QR…".into()),
                    Err(e) => Err(e),
                }
            }
            "key" => {
                self.show_key_here(cx);
                return;
            }
            crate::app_account_block::PAGE => {
                self.block_this_account(cx);
                return;
            }
            "biometric" => {
                let password = self.paste.trim().to_string();
                crate::bg_jobs::start_fingerprint_on(ns, password);
                return;
            }
            crate::app_fingerprint::PAGE => {
                let password = self.offer_password.clone();
                crate::bg_jobs::start_fingerprint_on(ns, password);
                return;
            }
            "copies" => {
                self.answer_copies_page(cx);
                return;
            }
            page if crate::app_sounds::of_page(page).is_some() => {
                self.pick_sound_file(cx);
                return;
            }
            page if page.starts_with("contacts_") => {
                self.answer_contacts_file_page(cx);
                return;
            }
            "password" => {
                let current = self.paste.trim();
                let new_password = self.add_pk.trim();
                let confirm = self.add_alias.trim();
                if current.is_empty() || new_password.is_empty() {
                    Err("Enter the current password and a new password.".into())
                } else if new_password != confirm {
                    Err("New password and confirmation do not match.".into())
                } else if crate::bg_jobs::password_busy() {
                    Err("Still changing password…".into())
                } else {
                    let _ = crate::bg_jobs::start_password_change(
                        ns.clone(),
                        current.to_string(),
                        new_password.to_string(),
                    );
                    let changing = i18n::tr("changing_password");
                    script_eval!(cx, {
                        mod.state.sheet_body = #(changing.clone())
                        ui.sheet_copy.render()
                    });
                    self.sync_sheet_body_text(cx, &changing);
                    return;
                }
            }
            _ => {
                self.close_sheet(cx);
                return;
            }
        };
        match result {
            Ok(msg) => {
                if page == "delivery" || page == "log" {
                    self.open_page(cx, &page);
                } else if page == "password"
                    || page == "scan"
                {
                    let msg = i18n::shown(&msg);
                    script_eval!(cx, {
                        mod.state.sheet_body = #(msg.clone())
                        ui.sheet_copy.render()
                    });
                    self.sync_sheet_body_text(cx, &msg);
                } else {
                    self.close_sheet(cx);
                    if page.starts_with("old_") {
                        self.chat_rev = 0;
                        self.refresh_transcript(cx);
                    }
                }
            }
            Err(e) => {
                let e = i18n::shown_error(&e);
                script_eval!(cx, {
                    mod.state.sheet_body = #(e.clone())
                    ui.sheet_copy.render()
                });
                self.sync_sheet_body_text(cx, &e);
            }
        }
    }

    pub(crate) fn transcript_limit(&self) -> usize {
        if self.window_limit == 0 { 50 } else { self.window_limit }
    }

    /// The ⋮ menu shows and changes settings of the open contact, so it closes with the chat it was
    /// opened in, and a voice note still being recorded for that contact stops and waits there.
    /// Beside the chat list the next chat opens without going back first.
    pub(crate) fn set_open_peer(&mut self, cx: &mut Cx, peer: String) {
        if peer != self.open_peer {
            self.set_chat_menu_open(cx, false);
            self.close_camera_page(cx);
            self.drop_files_to_send(cx);
            self.keep_recording(cx);
            self.end_live();
            self.open_peer = peer;
            self.sync_voice_bar(cx);
            self.sync_live(cx);
        }
        self.show_chat_title(cx);
    }

    /// The name over the chat comes from `open_peer`, as everything in the chat does. Only this
    /// writes it.
    pub(crate) fn show_chat_title(&mut self, cx: &mut Cx) {
        let title = if self.ui_locked {
            String::new()
        } else {
            chat_title(&self.roster_rows, &self.open_peer)
        };
        let label = self.ui.label(cx, ids!(chat_title_label));
        if label.text() != title {
            label.set_text(cx, &title);
            self.ui.view(cx, ids!(chat_bar)).redraw(cx);
        }
    }

    pub(crate) fn set_chat_menu_open(&mut self, cx: &mut Cx, open: bool) {
        if self.chat_menu_open == open {
            return;
        }
        self.chat_menu_open = open;
        if open {
            self.sync_contact_rows(cx);
            self.ui
                .view(cx, ids!(chat_menu))
                .set_scroll_pos(cx, dvec2(0.0, 0.0));
        }
        self.ui.widget(cx, ids!(chat_menu)).set_visible(cx, open);
        self.ui.view(cx, ids!(chat_col)).redraw(cx);
    }

    pub(crate) fn open_languages(&mut self, cx: &mut Cx) {
        if self.shows_only_chat() {
            return;
        }
        if !self.history_suppress {
            self.hub_history.replace_top(self.hub_snapshot());
        }
        self.start_sheet_page(cx, "lang");
        let lang_title = i18n::tr("language");
        let lang_body = i18n::tr("language_body");
        let (lang_title_sync, lang_body_sync) = (lang_title.clone(), lang_body.clone());
        script_eval!(cx, {
            mod.state.sheet_title = #(lang_title)
            mod.state.sheet_body = #(lang_body)
            mod.state.languages = []
            mod.state.asks = []
            mod.state.sounds = []
            mod.state.people = []
            true
        });
        self.ui.text_input(cx, ids!(people_search)).set_text(cx, "");
        self.paint_languages(cx, "");
        self.sync_sheet_copy_text(cx, &lang_title_sync, &lang_body_sync);
        self.show_copies_box(cx, "lang");
        self.show_sheet_button(cx, self.keyboard_free);
        self.ui.widget(cx, ids!(invite_box)).set_visible(cx, false);
        self.ui.widget(cx, ids!(scan_frame)).set_visible(cx, false);
        self.ui.widget(cx, ids!(paste_row)).set_visible(cx, false);
        self.ui.widget(cx, ids!(pk_row)).set_visible(cx, false);
        self.ui.widget(cx, ids!(alias_row)).set_visible(cx, false);
        self.ui.widget(cx, ids!(status_row)).set_visible(cx, false);
        self.ui.widget(cx, ids!(people_title)).set_visible(cx, false);
        self.ui.widget(cx, ids!(people_search_row)).set_visible(cx, true);
        self.show_list_field_hint(cx, "lang");
        self.ui.widget(cx, ids!(category_box)).set_visible(cx, false);
        self.set_screen(cx, "sheet");
        self.record_hub_nav();
    }

    /// The languages that `search` finds, by region, with a mark at the one in use.
    fn paint_languages(&mut self, cx: &mut Cx, search: &str) {
        script_eval!(cx, {
            mod.state.languages = []
            true
        });
        let found = i18n::find_languages(search);
        if found.is_empty() {
            let name = i18n::tr("no_matches");
            script_eval!(cx, {
                mod.state.languages.push({ code: "" name: #(name) sign: "" on: false })
                true
            });
        }
        let mut last_region = "";
        for lang in found {
            if lang.region != last_region {
                last_region = lang.region;
                let region = i18n::tr(lang.region);
                script_eval!(cx, {
                    mod.state.languages.push({ code: "" name: #(region) sign: "" on: false })
                    true
                });
            }
            let on = lang.code == self.lang;
            let sign = if on { menu_row::CHOSEN } else { menu_row::NOT_CHOSEN };
            let code = lang.code.to_string();
            let name = if lang.native_name == lang.name_en {
                lang.native_name.to_string()
            } else {
                format!("{} — {}", lang.native_name, lang.name_en)
            };
            script_eval!(cx, {
                mod.state.languages.push({ code: #(code) name: #(name) sign: #(sign) on: #(on) })
                true
            });
        }
        script_eval!(cx, { ui.sheet_copy.render() });
        self.ui.widget(cx, ids!(sheet_view)).redraw(cx);
    }

    pub(crate) fn on_language_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.page != "lang" {
            return;
        }
        if let Some(search) = self.ui.text_input(cx, ids!(people_search)).changed(actions) {
            self.paint_languages(cx, &search);
            self.ui.view(cx, ids!(sheet_scroll)).set_scroll_pos(cx, dvec2(0.0, 0.0));
        }
    }

    pub(crate) fn sync_play(&mut self, cx: &mut Cx) {
        let gen_val = script_eval!(cx, { mod.state.play_gen });
        let play_n = splash_f64(cx, gen_val);
        if play_n == self.seen_play {
            return;
        }
        self.seen_play = play_n;
        // The end of the hold that opened the options is not a tap.
        if !self.message_menu.is_empty() {
            return;
        }
        let path_val = script_eval!(cx, { mod.state.play_path });
        let path = splash_string(cx, path_val);
        let action_val = script_eval!(cx, { mod.state.play_action });
        let action = splash_string(cx, action_val);
        // Files are not opened, saved, fetched or sent again in a chat that is only shown.
        if path.is_empty() || self.only_chat {
            return;
        }
        let peer = self.open_peer.clone();
        // **Open** on a file that would run as a program saves it instead.
        let save_instead =
            !matches!(action.as_str(), "fetch" | "save" | "resend") && host::file_can_run(&path);
        let msg: Result<String, String> = if action == "fetch" {
            if crate::bg_jobs::attachment_fetch_busy() {
                Ok("Downloading".into())
            } else if crate::bg_jobs::start_attachment_fetch(peer, path) {
                Ok("Downloading".into())
            } else {
                Ok("Downloading".into())
            }
        } else if action == "save" || save_instead {
            match self.save_file(cx, &path) {
                Some(saved) => saved,
                None => return,
            }
        } else if action == "resend" {
            host::resend_failed(&peer, &path).map(|()| "Resent".into())
        } else {
            host::open_local_file(&path).map(|()| "Opened".into())
        };
        let note = match &msg {
            Ok(text) if action != "file" || save_instead => text.clone(),
            Err(e) => e.clone(),
            Ok(_) => String::new(),
        };
        if action == "resend" && msg.is_ok() {
            self.chat_rev = 0;
            self.refresh_transcript(cx);
        }
        if !note.is_empty() {
            if msg.is_err() {
                self.show_chat_error(cx, note);
            } else {
                self.show_call_line(cx, note);
            }
        }
    }

    pub(crate) fn on_photo_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        for action in actions {
            if let Some(action) = action.as_widget_action()
                && let ChatPhotoAction::Tapped(path) = action.cast()
                && self.open_photo.is_empty()
                && self.message_menu.is_empty()
            {
                if self.files_to_send.is_some() {
                    self.look_at_file_to_send(cx, &path);
                } else {
                    self.show_photo(cx, path);
                }
            }
        }
        if self.ui.button(cx, ids!(photo_back_button)).clicked(actions) {
            self.close_photo(cx);
        }
        if self.ui.button(cx, ids!(photo_save_button)).clicked(actions) {
            let path = self.open_photo.clone();
            if let Some(saved) = self.save_file(cx, &path) {
                self.show_photo_note(cx, saved);
            }
        }
    }

    pub(crate) fn on_voice_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        for action in actions {
            let Some(action) = action.as_widget_action() else {
                continue;
            };
            match action.cast::<VoiceBarAction>() {
                // The end of the hold that opened the options is not a tap.
                VoiceBarAction::Toggle(path, message_id) if self.message_menu.is_empty() => {
                    let played = if self.open_peer.is_empty() || message_id.is_empty() {
                        host::play_voice_file(&path)
                    } else {
                        host::play_voice_note(&self.open_peer, &message_id, &path)
                    };
                    if let Err(e) = played {
                        self.show_chat_error(cx, e);
                    }
                }
                VoiceBarAction::Changed => {}
                _ => continue,
            }
            // The note that played before shows that it stopped, and every one the new speed.
            self.ui.view(cx, ids!(chat_log)).redraw(cx);
        }
    }

    fn show_photo_note(&mut self, cx: &mut Cx, saved: Result<String, String>) {
        self.say_over_photo(cx, &saved.unwrap_or_else(|e| i18n::shown_error(&e)));
    }

    /// A long file name may be cut off, what stands in the lines below it may not.
    fn say_over_photo(&mut self, cx: &mut Cx, note: &str) {
        let (first, more) = note.split_once('\n').unwrap_or((note, ""));
        self.ui.label(cx, ids!(photo_note)).set_text(cx, first);
        self.ui.label(cx, ids!(photo_note_more)).set_text(cx, more);
        self.ui.widget(cx, ids!(photo_note_more)).set_visible(cx, !more.is_empty());
    }

    /// Save to Downloads, and what to say about it. `None`: the system asks for the place first, and
    /// `save_file_to` goes on with the answer.
    fn save_file(&mut self, cx: &mut Cx, path: &str) -> Option<Result<String, String>> {
        self.say_over_photo(cx, "");
        // The share sheet says by itself what became of it.
        #[cfg(target_os = "ios")]
        return host::share_attachment(path).err().map(Err);
        #[cfg(target_os = "android")]
        if let Some(name) = host::name_for_save_dialog(path) {
            self.attachment_to_save = path.to_string();
            android_pick::ask_where_to_save(cx, android_pick::SAVED_FILE, name);
            return None;
        }
        #[cfg(not(target_os = "ios"))]
        Some(host::save_attachment(path).map(|done| saved_note(&done)))
    }

    #[cfg(phone)]
    pub(crate) fn save_file_to(&mut self, cx: &mut Cx, document: &str) {
        let path = std::mem::take(&mut self.attachment_to_save);
        let saved = host::save_attachment_to(&path, document).map(|()| i18n::tr("saved_not_encrypted"));
        if !self.open_photo.is_empty() {
            self.show_photo_note(cx, saved);
        } else {
            match saved {
                Ok(note) => self.show_call_line(cx, note),
                Err(e) => self.show_chat_error(cx, e),
            }
        }
    }

    fn show_photo(&mut self, cx: &mut Cx, path: String) {
        self.release_composer_key_focus(cx);
        self.photo_place = self.place_to_keep(cx);
        if let Some(mut photo) = self.ui.widget(cx, ids!(photo_full)).borrow_mut::<ChatPhoto>() {
            photo.show(cx, &path);
        }
        // There is nothing worth saving before the photo itself has arrived.
        self.ui.widget(cx, ids!(photo_save_button)).set_visible(cx, !host::is_small_copy(&path));
        self.open_photo = path;
        self.say_over_photo(cx, "");
        self.ui.widget(cx, ids!(hub_view)).set_visible(cx, false);
        self.ui.widget(cx, ids!(photo_view)).set_visible(cx, true);
        self.ui.widget(cx, ids!(photo_view)).redraw(cx);
    }

    /// False when no photo was open.
    pub(crate) fn close_photo(&mut self, cx: &mut Cx) -> bool {
        if std::mem::take(&mut self.open_photo).is_empty() {
            return false;
        }
        self.ui.widget(cx, ids!(photo_view)).set_visible(cx, false);
        self.ui.widget(cx, ids!(hub_view)).set_visible(cx, true);
        self.ui.redraw(cx);
        self.back_to_place(cx);
        true
    }

    /// Where the chat stands, before something covers it; `None` at its end.
    pub(crate) fn place_to_keep(&mut self, cx: &mut Cx) -> Option<crate::chat_scroll::Place> {
        if self.chat_log_near_bottom(cx) { None } else { self.chat_place(cx) }
    }

    pub(crate) fn back_to_place(&mut self, cx: &mut Cx) {
        match self.photo_place.take() {
            Some(place) => self.keep_place(cx, place),
            None => self.pin_chat_bottom(cx),
        }
    }

    /// Draw photos that a worker has finished; the chat stays at its end if it was there, else at
    /// the message being read. A drag puts the chat where the finger says, so photos wait for its end.
    pub(crate) fn show_decoded_photos(&mut self, cx: &mut Cx) {
        if self.chat_touched {
            return;
        }
        // Between a grown photo and the next frame of a pin the chat is not at its end yet.
        let at_end = self.pin.is_some() || self.chat_log_near_bottom(cx);
        if !chat_photo::take_decoded(cx) {
            return;
        }
        self.ui.redraw(cx);
        if self.open_peer.is_empty() || self.chat_is_covered() {
            return;
        }
        if at_end {
            self.pin_chat_bottom(cx);
        } else {
            self.keep_place_for_photos(cx);
        }
    }

    pub(crate) fn sync_language(&mut self, cx: &mut Cx) {
        let gen_val = script_eval!(cx, { mod.state.lang_gen });
        let lang_n = splash_f64(cx, gen_val);
        if lang_n == self.seen_lang || lang_n == 0.0 {
            return;
        }
        self.seen_lang = lang_n;
        let code_val = script_eval!(cx, { mod.state.lang_code });
        let code = splash_string(cx, code_val);
        if code.is_empty() {
            return;
        }
        self.lang = code.clone();
        i18n::set_lang(&code);
        let _ = host::set_ui_locale(&self.namespace, &code);
        self.show_new_language(cx);
        self.close_sheet(cx);
    }

    fn show_new_language(&mut self, cx: &mut Cx) {
        if !self.chat_rows.is_empty() {
            self.keep_chat_while_resizing(cx);
        }
        self.apply_language(cx);
        // Texts painted from Rust (not chrome labels) pick up the new words.
        self.push_identity_copy(cx);
        self.push_settings_pane(cx);
        self.roster_ver = u64::MAX;
        self.refresh_roster(cx);
        self.chat_rev = 0;
        self.refresh_transcript(cx);
        self.painted_call_strip = None;
        self.refresh_call_line(cx);
    }

    /// Whoever chose no language in the app has the one of the device, also when that changes while the
    /// app is open.
    #[cfg(phone)]
    pub(crate) fn follow_device_language(&mut self, cx: &mut Cx) {
        let code = i18n::system_code();
        if self.namespace.is_empty() || code == self.lang || host::ui_locale(&self.namespace).is_some() {
            return;
        }
        i18n::set_lang(&code);
        self.lang = code;
        // An open page keeps its words until it is opened again: something may be typed there.
        self.show_new_language(cx);
    }

    /// Getting an account back brings its language along.
    pub(crate) fn use_saved_language(&mut self, cx: &mut Cx) {
        let Some(code) = host::ui_locale(&self.namespace).filter(|code| *code != self.lang) else {
            return;
        };
        i18n::set_lang(&code);
        self.lang = code;
        self.apply_language(cx);
        self.push_identity_copy(cx);
    }

    pub(crate) fn apply_language(&self, cx: &mut Cx) {
        let lang = self.lang.as_str();
        let unlock = i18n::text(lang, i18n::Key::Unlock).to_string();
        let new_chat = i18n::text(lang, i18n::Key::NewChat).to_string();
        let invitation = i18n::text(lang, i18n::Key::Invitation).to_string();
        let join = i18n::text(lang, i18n::Key::Join).to_string();
        let contacts = i18n::text(lang, i18n::Key::Contacts).to_string();
        let blocked = i18n::text(lang, i18n::Key::Blocked).to_string();
        let delivery = i18n::text(lang, i18n::Key::Delivery).to_string();
        let log = i18n::text(lang, i18n::Key::AppLog).to_string();
        let password = i18n::text(lang, i18n::Key::PasswordMenu).to_string();
        let about = i18n::text(lang, i18n::Key::About).to_string();
        let language = i18n::text(lang, i18n::Key::Language).to_string();
        let lock = i18n::text(lang, i18n::Key::Lock).to_string();
        let lock_hub = lock.clone();
        let logout = i18n::text(lang, i18n::Key::Logout).to_string();
        let delete_identity = i18n::tr("delete_identity");
        let older = i18n::text(lang, i18n::Key::Older).to_string();
        let scan = i18n::text(lang, i18n::Key::ScanQr).to_string();
        let scan_file = i18n::text(lang, i18n::Key::QrPicture).to_string();
        let chats = i18n::text(lang, i18n::Key::Chats).to_string();
        let invite_tab = i18n::text(lang, i18n::Key::InviteTab).to_string();
        // Short ActionBar label (same word as the Invite hub peer) — not "My invitation".
        let invite_chip = invite_tab.clone();
        let settings = i18n::text(lang, i18n::Key::Settings).to_string();
        let voice_call = i18n::text(lang, i18n::Key::VoiceCall).to_string();
        let video_call = i18n::text(lang, i18n::Key::VideoCall).to_string();
        let add_menu = i18n::phrase(lang, "add_short");
        let block_menu = i18n::text(lang, i18n::Key::Block).to_string();
        let lock_menu = lock.clone();
        let add_contact_nav = i18n::phrase(lang, "add_go");
        let join_nav = i18n::phrase(lang, "paste");
        let scan_nav = scan.clone();
        let delivery_nav = delivery.clone();
        let show_qr = invitation.clone();
        let bottom = [chats.clone(), contacts.clone(), invite_tab.clone(), settings.clone()];
        let nav = [
            chats.clone(),
            chats,
            contacts.clone(),
            contacts,
            invite_tab.clone(),
            invite_tab,
            settings.clone(),
            settings,
        ];
        let [
            tab_chats_l,
            tab_chats_on_l,
            tab_contacts_l,
            tab_contacts_on_l,
            tab_invite_l,
            tab_invite_on_l,
            tab_settings_l,
            tab_settings_on_l,
        ] = nav;
        self.ui.nav_bar(cx, ids!(bottom_nav_bar)).set_words(cx, bottom);
        self.fit_rail_words(cx);
        let _ = unlock; // push_identity_copy owns the identity button's words.
        let tx = |k: &str| i18n::phrase(lang, k);
        let (t_download, t_open, t_save) = (tx("download"), tx("open"), tx("save_short"));
        let scan_chip = tx("scan");
        // Two buttons share a line in a low window.
        let nav_blocked = tx(if self.low_window() { "blocked" } else { "nav_blocked" });
        let (invite_title, show_qr_full) = (tx("invite"), tx("show_qr_invitation"));
        let (copy_invite, copy_key, join_title) =
            (tx("copy_invitation_link"), tx("copy_public_key"), tx("join_someone"));
        let (nav_paste, nav_scan, nav_qr_pic) =
            (tx("paste"), tx("nav_scan_invite"), tx("nav_qr_picture"));
        let (settings_title, dn_title, dn_help) = (
            tx("settings"),
            tx("display_name_title"),
            tx("display_name_help"),
        );
        let (save_dn, expert_title, nav_key, nav_password) = (
            tx("save_display_name"),
            tx("advanced"),
            tx("nav_show_key"),
            tx("nav_change_password"),
        );
        let (bio_on, bio_off) = (
            tx("unlock_with_biometrics"),
            tx("disable_biometric_unlock"),
        );
        let (nav_language, nav_delivery, nav_log, nav_about) =
            (tx("nav_language"), tx("delivery_short"), tx("nav_log"), tx("nav_about"));
        let (trust_text, trust_add, trust_block) =
            (tx("trust_unknown_text"), tx("add_short"), tx("block"));
        let (back_label, bio_button) = (tx("back"), tx("unlock_with_biometrics"));
        let (st_available, st_busy, st_away, st_call, st_clear) = (
            tx("status_available"),
            tx("status_busy"),
            tx("status_away"),
            tx("status_in_call"),
            tx("clear"),
        );
        self.push_help_texts(cx);
        self.push_write_texts(cx);
        self.push_copies_texts(cx);
        self.push_key_file_texts(cx);
        for id in [ids!(account_block_button), ids!(block_by_key_button)] {
            self.ui.button(cx, id).set_text(cx, &tx("account_block"));
        }
        self.push_contacts_file_texts(cx);
        self.push_sound_texts(cx);
        self.ui.button(cx, ids!(keep_password_button)).set_text(cx, &tx("biometric_use_password"));
        for id in [ids!(ask_button), ids!(ask_here_button)] {
            self.ui.button(cx, id).set_text(cx, &tx("ask_password_title"));
        }
        self.push_invite_texts(cx);
        self.ui.label(cx, ids!(message_unsigned)).set_text(cx, &tx("not_signed_why"));
        self.push_contact_texts(cx);
        self.push_only_chat_texts(cx);
        self.push_live_texts(cx);
        self.ui.button(cx, ids!(menu_old_button)).set_text(cx, &tx("old_ask"));
        script_eval!(cx, {
            mod.state.t_download = #(t_download)
            mod.state.t_open = #(t_open)
            mod.state.t_save = #(t_save)
            ui.biometric_button.set_text(#(bio_button))
            ui.back_button.set_text(#(back_label))
            ui.status_available.set_text(#(st_available))
            ui.status_busy.set_text(#(st_busy))
            ui.status_away.set_text(#(st_away))
            ui.status_call.set_text(#(st_call))
            ui.status_clear.set_text(#(st_clear))
            ui.trust_text_lbl.set_text(#(trust_text))
            ui.trust_add_button.set_text(#(trust_add))
            ui.trust_block_button.set_text(#(trust_block))
            ui.invite_title_lbl.set_text(#(invite_title))
            ui.invite_copy_button.set_text(#(copy_invite))
            ui.key_copy_button.set_text(#(copy_key))
            ui.join_title_lbl.set_text(#(join_title))
            ui.settings_title_lbl.set_text(#(settings_title))
            ui.display_name_title_lbl.set_text(#(dn_title))
            ui.display_name_help_lbl.set_text(#(dn_help))
            ui.save_display_name_button.set_text(#(save_dn))
            ui.expert_title_lbl.set_text(#(expert_title))
            ui.biometric_enable_button.set_text(#(bio_on))
            ui.biometric_disable_button.set_text(#(bio_off))
            ui.roster_list.render()
            ui.chat_log.render()
        });
        let field_hints = [
            (ids!(secret_input), tx("private_key_hex")),
            (ids!(again_input), tx("confirm_new_password")),
            (ids!(search_input), tx("search_chats")),
            (ids!(people_search), tx("search_chats")),
            (ids!(composer), tx("message")),
            (ids!(send_files_caption), tx("message")),
            (ids!(display_name_input), tx("your_name_optional")),
        ];
        for (id, hint) in field_hints {
            self.ui.text_input(cx, id).set_empty_text(cx, hint);
        }
        for id in [ids!(hide_address_switch), ids!(contact_hide_address_switch)] {
            self.ui.check_box(cx, id).set_text(&tx("hide_address"));
        }
        self.ui.check_box(cx, ids!(call_voice_switch)).set_text(&tx("call_voice"));
        self.ui.check_box(cx, ids!(update_switch)).set_text(&tx("update_by_itself"));
        self.ui
            .text_input(cx, ids!(hide_address_warning_lbl))
            .set_text(cx, &tx("hide_address_warning"));
        script_eval!(cx, {
            ui.new_chat_button.set_text(#(new_chat))
            // ActionBar chips stay short so New chat · Invite · Join · Scan fit at 360
            // without clipping; invite pane primary keeps the full "My invitation" string.
            ui.invite_button.set_text(#(invite_chip))
            ui.join_button.set_text(#(join))
            ui.scan_button.set_text(#(scan_chip))
            ui.scan_file_button.set_text(#(nav_qr_pic))
            ui.blocked_button.set_text(#(nav_blocked))
            ui.delivery_button.set_text(#(delivery))
            ui.log_button.set_text(#(nav_log))
            ui.key_button.set_text(#(nav_key))
            ui.password_button.set_text(#(nav_password))
            ui.about_button.set_text(#(nav_about))
            ui.language_button.set_text(#(nav_language))
            ui.lock_button.set_text(#(lock))
            ui.hub_lock_button.set_text(#(lock_hub))
            ui.logout_button.set_text(#(logout))
            ui.settings_delete_button.set_text(#(delete_identity))
            ui.older_button.set_text(#(older))
            // Hub peers — idle + active faces share the same label.
            ui.tab_chats.set_text(#(tab_chats_l))
            ui.tab_chats_on.set_text(#(tab_chats_on_l))
            ui.tab_contacts.set_text(#(tab_contacts_l))
            ui.tab_contacts_on.set_text(#(tab_contacts_on_l))
            ui.tab_invite.set_text(#(tab_invite_l))
            ui.tab_invite_on.set_text(#(tab_invite_on_l))
            ui.tab_settings.set_text(#(tab_settings_l))
            ui.tab_settings_on.set_text(#(tab_settings_on_l))
            // Room ⋮ menu + peer HubDest rows (composer IconBtn glyphs stay FA).
            ui.menu_call_button.set_text(#(voice_call))
            ui.menu_video_button.set_text(#(video_call))
            ui.menu_add_button.set_text(#(add_menu))
            ui.menu_block_button.set_text(#(block_menu))
            ui.menu_lock_button.set_text(#(lock_menu))
            ui.add_contact_button.set_text(#(add_contact_nav))
            ui.join_nav_button.set_text(#(nav_paste))
            ui.scan_nav_button.set_text(#(nav_scan))
            ui.delivery_nav_button.set_text(#(nav_delivery))
            ui.invite_button_id.set_text(#(show_qr_full))
        });
        self.name_twins(cx);
        let _ = (join_nav, scan_nav, delivery_nav, show_qr, blocked, log, password);
        let _ = (about, language, scan_file);
        // Composer/mic/attach stay FA IconBtn glyphs — keep Key variants constructed
        // so catalogs stay complete without translating onto icon faces.
        let _chrome_icon_keys = (
            i18n::text(lang, i18n::Key::VoiceNote),
            i18n::text(lang, i18n::Key::ChooseFile),
            i18n::text(lang, i18n::Key::Send),
        );
        let _ = _chrome_icon_keys;
    }

    pub(crate) fn sync_open_chat(&mut self, cx: &mut Cx) {
        if self.session.is_none() || self.ui_locked || self.only_chat {
            return;
        }
        let open_val = script_eval!(cx, { mod.state.open_gen });
        let open_gen = splash_f64(cx, open_val);
        // Counted up by a tap in the list.
        if open_gen == self.seen_open_gen {
            return;
        }
        self.seen_open_gen = open_gen;
        let pk_val = script_eval!(cx, { mod.state.selected_pk });
        let pk = splash_string(cx, pk_val);
        self.open_chat(cx, &pk);
        self.open_found_message(cx);
    }

    fn open_chat(&mut self, cx: &mut Cx, pk: &str) {
        let pk = canonical_peer_key(pk);
        let peer_changed = pk != self.open_peer;
        if peer_changed {
            self.clear_chat_notice();
            self.leave_messages(cx);
        }
        self.change_draft(cx, &pk);
        self.set_open_peer(cx, pk.clone());
        if pk.is_empty() {
            self.narrow_show_room = false;
            self.sync_open_room(cx);
            self.sync_trust_banner(cx, &[]);
            self.release_composer_key_focus(cx);
            self.apply_shell_layout(cx);
            if peer_changed {
                self.roster_ver = u64::MAX;
                self.refresh_roster(cx);
                self.hub_history.replace_top(self.hub_snapshot());
            }
            return;
        }
        if !self.shell_split {
            self.leave_search_field(cx);
        }
        let opened_room = if !self.shell_split {
            let was = self.narrow_show_room;
            self.narrow_show_room = true;
            !was
        } else {
            peer_changed
        };
        self.sync_open_room(cx);
        // Force roster repaint so open-room green / unread blue wash update now
        // (not only after the next contacts_version bump).
        self.roster_ver = u64::MAX;
        self.refresh_roster(cx);
        self.apply_shell_layout(cx);
        let rev = host::transcript_revision(&self.namespace, &pk);
        if should_refresh_transcript_on_open(
            peer_changed,
            rev,
            self.chat_rev,
            &self.chat_lines_peer,
            &pk,
        ) {
            self.refresh_transcript(cx);
        }
        if opened_room {
            // A chat that was loaded while it was hidden (after a lock) is not at its end.
            self.show_newest(cx);
            self.record_hub_nav();
        } else if peer_changed {
            // Another chat in the place of the last one: Back leads to the list as before.
            self.show_newest(cx);
            self.hub_history.replace_top(self.hub_snapshot());
        }
    }

    /// Text that was typed for one contact must not be sent to the next: it waits in its own chat.
    pub(crate) fn change_draft(&mut self, cx: &mut Cx, to: &str) {
        let composer = self.ui.text_input(cx, ids!(composer));
        let typed = composer.text();
        if !self.open_peer.is_empty() && !typed.trim().is_empty() {
            self.drafts.insert(self.open_peer.clone(), typed);
        }
        self.composer = self.drafts.remove(to).unwrap_or_default();
        composer.set_text(cx, &self.composer);
    }

    /// Unsent text is still there when the app starts again. It is on the disk when this returns:
    /// for when the app closes or logs out.
    pub(crate) fn save_drafts(&mut self, cx: &mut Cx) {
        if self.session.is_none() {
            return;
        }
        // Also when nothing changed: the last save may still be waiting for the disk.
        let unsent = self.unsent(cx);
        self.note_drafts(host::save_drafts(&self.namespace, &unsent), unsent);
    }

    fn save_drafts_soon(&mut self, cx: &mut Cx) {
        if self.session.is_none() {
            return;
        }
        let unsent = self.unsent(cx);
        if unsent != self.drafts_saved {
            self.note_drafts(host::save_drafts_soon(&self.namespace, unsent.clone()), unsent);
        }
    }

    fn note_drafts(&mut self, saved: Result<(), String>, unsent: std::collections::HashMap<String, String>) {
        if let Err(e) = saved {
            host::log_warning("Storage", &format!("drafts: {e}"));
        }
        self.drafts_saved = unsent;
    }

    fn unsent(&mut self, cx: &mut Cx) -> std::collections::HashMap<String, String> {
        self.drafts_saved_at = Some(std::time::Instant::now());
        let mut unsent = self.drafts.clone();
        if !self.open_peer.is_empty() {
            // A message being edited is no unsent text.
            let text = match &self.editing {
                Some(editing) => editing.draft.clone(),
                None => self.ui.text_input(cx, ids!(composer)).text(),
            };
            if !text.trim().is_empty() {
                unsent.insert(self.open_peer.clone(), text);
            }
        }
        unsent
    }

    fn save_drafts_now_and_then(&mut self, cx: &mut Cx) {
        let every = std::time::Duration::from_secs(3);
        if self.drafts_saved_at.is_none_or(|at| at.elapsed() >= every) {
            self.save_drafts_soon(cx);
        }
    }

    /// Leave the open room entirely (block, remove): native leave drain via
    /// `set_open_room(None)`, hub state cleared so the poll does not reopen it.
    pub(crate) fn close_open_room(&mut self, cx: &mut Cx) {
        self.leave_messages(cx);
        self.change_draft(cx, "");
        self.set_open_peer(cx, String::new());
        self.sync_open_room(cx);
        self.narrow_show_room = false;
        self.chat_lines_peer.clear();
        self.chat_lines_len = 0;
        self.clear_chat_notice();
        self.release_composer_key_focus(cx);
        script_eval!(cx, {
            mod.state.selected_pk = ""
            mod.state.lines = []
            mod.state.transcript = ""
            ui.chat_log.render()
        });
        self.roster_ver = u64::MAX;
        self.refresh_roster(cx);
        self.apply_shell_layout(cx);
        self.hub_history.replace_top(self.hub_snapshot());
    }

    /// Contact-trust banner (Add / Block) for the open peer — visible only while
    /// `is_known` is false. Chrome only; ack policy lives in `ghalbol_core`.
    pub(crate) fn sync_trust_banner(&mut self, cx: &mut Cx, roster: &[RosterEntry]) {
        self.sync_account_block(cx, roster);
        let unknown = !self.only_chat
            && !self.open_peer.is_empty()
            && roster
                .iter()
                .find(|r| peer_public_key_eq(&r.public_key_hex, &self.open_peer))
                .map(|r| !r.is_known && !r.is_blocked && !r.account_blocked)
                .unwrap_or(false);
        self.stranger = unknown;
        // It would push the message box under the keyboard.
        let shown = unknown && !self.cramped;
        let banner = self.ui.view(cx, ids!(trust_banner));
        if banner.visible() != shown {
            banner.set_visible(cx, shown);
            self.ui.view(cx, ids!(chat_col)).redraw(cx);
        }
    }

    pub(crate) fn refresh_transcript(&mut self, cx: &mut Cx) {
        if self.ui_locked {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.open_peer.is_empty() {
            return;
        }
        self.chat_rev = host::transcript_revision(&self.namespace, &self.open_peer);
        self.painted_day = chat_time::today();
        let mut page = match host::load_transcript_until(
            &session.app_namespace,
            &self.open_peer,
            self.transcript_limit(),
            self.window_end.as_ref(),
        ) {
            Ok(page) => page,
            Err(e) => {
                let err = clamp_ui_display_line(&format!("Could not load chat: {e}"));
                if preserve_transcript_on_load_error(self.chat_lines_len) {
                    self.show_chat_error(cx, err);
                    return;
                }
                let err = i18n::shown_error(&err);
                self.chat_lines_len = 0;
                script_eval!(cx, {
                    mod.state.transcript = #(err)
                    mod.state.lines = []
                    ui.chat_log.render()
                });
                return;
            }
        };
        let room_changed = self.chat_lines_peer != self.open_peer;
        // Same-room refresh with 0 rows: keep the painted chat (DESIGN.md / AGENTS
        // anti-pattern — empty merge must not clear an open room mid-session).
        if keep_painted_transcript(page.lines.len(), room_changed, self.chat_lines_len) {
            return;
        }
        let newest = std::mem::replace(&mut self.newest, page.newest.clone());
        let older_part = self.window_end.is_some();
        if !page.has_newer {
            self.window_end = None;
        } else if !room_changed && self.newest != newest {
            if self.newest.as_ref().is_some_and(|n| n.outgoing) {
                // Whoever writes goes back to the newest messages.
                self.show_newest(cx);
                return;
            }
            self.unseen += 1;
        }
        // A freshly opened room lands on the newest line, and so does anything the person
        // sends. What arrives moves the view only if it was already near the end.
        let fresh = if room_changed || older_part { Fresh::default() } else { Fresh::of(&self.chat_rows, &page.lines) };
        let grew = !older_part && (fresh.count > 0 || page.lines.len() > self.chat_lines_len);
        // A message may only get taller, such as a file that is paused or has arrived.
        let at_end = self.message_menu.is_empty() && (self.pin.is_some() || self.chat_end.is_some());
        let follow = room_changed || fresh.own || (at_end && !older_part) || (grew && self.chat_log_near_bottom(cx));
        if !follow && fresh.count > 0 && page.has_more {
            // The oldest lines fell out of the window, which would move what is being read.
            self.window_limit = self.transcript_limit() + fresh.count;
            if let Ok(longer) =
                host::load_transcript(&session.app_namespace, &self.open_peer, self.transcript_limit())
            {
                page = longer;
            }
        }
        self.unseen = if follow { 0 } else { self.unseen + fresh.inbound };
        let empty = if page.lines.is_empty() {
            i18n::tr("no_messages_yet")
        } else {
            String::new()
        };
        self.has_more = page.has_more;
        self.show_chat_rows(cx);
        self.chat_lines_peer = self.open_peer.clone();
        self.chat_lines_len = page.lines.len();
        let peer_title =
            roster_title_for_key(&self.roster_rows, &self.open_peer)
                .unwrap_or_else(|| short_key(&self.open_peer));
        script_eval!(cx, {
            mod.state.transcript = #(empty)
            mod.state.lines = []
            true
        });
        let mut previous_ms = None;
        self.chat_rows.clear();
        self.show_pinned(cx, page.pinned);
        for line in page.lines {
            let day = chat_time::day_separator(&self.lang, previous_ms, line.at_ms).unwrap_or_default();
            if line.at_ms > 0 {
                previous_ms = Some(line.at_ms);
            }
            let mut bubble = bubble_of(&line, &peer_title);
            let mut earlier = String::new();
            if !line.message_id.is_empty() && line.message_id == self.history_of {
                earlier = earlier_of(&self.lang, &line);
                if !line.earlier.is_empty() {
                    let written = day_and_clock(&self.lang, line.at_ms, line.edited_ms);
                    bubble.caption = format!("{} · {written}", i18n::tr("edited"));
                    if line.unsigned {
                        bubble.caption = format!("{} · {}", i18n::tr("not_signed"), bubble.caption);
                    }
                }
            }
            let reactions = reactions_of(&line);
            self.chat_rows.push(crate::app_message::Row::new(&line, !day.is_empty(), !reactions.is_empty()));
            let (quote_who, quote) = match &line.reply_to {
                Some(q) => (quote_author(q, &peer_title), i18n::shown_preview(&q.text)),
                None => Default::default(),
            };
            let body = bubble.body;
            let detail = bubble.detail;
            let caption = bubble.caption;
            let tick = bubble.tick;
            let read = if bubble.read {
                "1"
            } else if bubble.failed {
                "failed"
            } else {
                "0"
            };
            let side = if line.outgoing { "out" } else { "in" };
            let open = if line.kind == "voice" && !line.audio_path.is_empty() {
                line.audio_path.clone()
            } else if !line.local_path.is_empty() {
                line.local_path.clone()
            } else if can_fetch(&line) {
                line.message_id.clone()
            } else {
                String::new()
            };
            let (open, action) = if line.outgoing
                && line.delivery == "failed"
                && !line.message_id.is_empty()
                && (line.kind == "text"
                    || line.kind.is_empty()
                    || line.kind == "voice"
                    || (line.kind == "attachment_offer" && !line.local_path.is_empty()))
            {
                (line.resend_id.clone(), "resend".to_string())
            } else if line.kind == "voice" && !line.audio_path.is_empty() {
                (open, "voice".to_string())
            } else if !line.photo.is_empty() {
                (line.photo.clone(), "photo".to_string())
            } else if matches!(line.transfer, Some(FileStanding::Moving(_))) && !line.outgoing {
                // Holding the message offers pause and cancel.
                (open, String::new())
            } else if can_fetch(&line) {
                (line.message_id.clone(), "fetch".to_string())
            } else if line.kind == "attachment_offer" && !line.local_path.is_empty() {
                (open, "file".to_string())
            } else if !open.is_empty() && line.kind != "text" {
                (open, "file".to_string())
            } else {
                (open, String::new())
            };
            let voice_ms = f64::from(line.duration_ms);
            let voice_mid = if line.kind == "voice" && !line.message_id.is_empty() {
                line.message_id.clone()
            } else {
                String::new()
            };
            let body = if action == "resend" {
                format!(
                    "{body}\n{}",
                    i18n::phrase(&self.lang, "tap_to_resend")
                )
            } else {
                body
            };
            // Below a photo, and on the card of a file, they stand apart from its name.
            let apart = action == "photo" || (!line.outgoing && matches!(action.as_str(), "fetch" | "file"));
            let (body, words) = if apart {
                (body, line.caption.clone())
            } else if line.caption.is_empty() {
                (body, String::new())
            } else {
                (format!("{body}\n{}", line.caption), String::new())
            };
            let words_from = if i18n::reads_right_to_left(if words.is_empty() { &body } else { &words }) {
                1.0
            } else {
                0.0
            };
            script_eval!(cx, {
                mod.state.lines.push({
                    body: #(body)
                    words: #(words)
                    words_from: #(words_from)
                    detail: #(detail)
                    caption: #(caption)
                    tick: #(tick)
                    read: #(read)
                    side: #(side)
                    path: #(open)
                    action: #(action)
                    voice_mid: #(voice_mid)
                    voice_ms: #(voice_ms)
                    day: #(day)
                    quote_who: #(quote_who)
                    quote: #(quote)
                    earlier: #(earlier)
                    reactions: #(reactions)
                })
                true
            });
        }
        script_eval!(cx, { ui.chat_log.render() });
        if follow {
            self.pin_chat_bottom(cx);
        }
    }

    pub(crate) fn refresh_roster(&mut self, cx: &mut Cx) {
        if self.ui_locked {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        // Live widget text — IME / xdotool can paint the Field before `changed`
        // lands in handle_actions; poll must still filter and swap empty copy.
        let live = self.ui.text_input(cx, ids!(search_input)).text();
        if live != self.search {
            self.search = live;
        }
        self.show_search_clear(cx);
        let ver = host::contacts_version();
        self.search_in_messages(ver);
        if ver == self.roster_ver && self.roster_query == self.search {
            return;
        }
        let Ok(roster) = host::list_roster(&self.namespace) else {
            // Transient native error — keep the painted roster and retry on the next bump.
            return;
        };
        if self.roster_query != self.search || (self.roster_ver != u64::MAX && self.chats_at_top(cx)) {
            self.lists.chats = Default::default();
        }
        self.roster_ver = ver;
        self.roster_query = self.search.clone();
        let self_line = i18n::trf("you_key", &[("key", &short_key(&session.public_key_hex))]);
        script_eval!(cx, {
            mod.state.self_line = #(self_line)
            mod.state.roster = []
            true
        });
        self.show_category_chips(cx, &roster);
        self.show_contacts(cx, &roster);
        self.push_roster_rows(cx, roster);
        script_eval!(cx, { ui.roster_list.render() });
    }

    /// Fill `mod.state.roster` (and `self.roster_rows`) from the native roster:
    /// blocked peers are hidden, the search filter applies, and each row carries
    /// the fields `RosterRow` renders. Also syncs the open room's trust banner.
    pub(crate) fn push_roster_rows(&mut self, cx: &mut Cx, roster: Vec<RosterEntry>) {
        self.sync_trust_banner(cx, &roster);
        self.roster_rows.clear();
        let searching = !self.search.trim().is_empty();
        let mut shown = 0usize;
        let most = self.lists.chats.drawn;
        self.show_filters(cx, &roster);
        let filter = self.list_filter();
        let ask = if filter == ListFilter::YourTurn { "1" } else { "0" };
        script_eval!(cx, {
            mod.state.your_turn = #(ask)
            mod.state.t_no_reply = #(i18n::tr("no_reply_needed"))
            true
        });
        for row in &roster {
            // The name of the open chat comes from here, also when the list leaves it out.
            self.roster_rows.push((row.public_key_hex.clone(), row.title.clone()));
            let open = self.shell_split && peer_public_key_eq(&row.public_key_hex, &self.open_peer);
            if row.is_blocked || !roster_matches(row, &self.search) || !filter.shows(row, open) {
                continue;
            }
            shown += 1;
            if shown > most {
                continue;
            }
            let title = row.title.clone();
            let pk = row.public_key_hex.clone();
            let initial = roster_initial(row);
            let status = i18n::shown_preview(&row.availability);
            let missed = if host::is_missed_call(&row.preview) { "1" } else { "0" };
            let preview = if self.is_invited_live(&pk) {
                i18n::trf("live_invited", &[("name", &title)])
            } else if row.preview.is_empty() {
                i18n::tr("tap_to_open_chat")
            } else {
                i18n::shown_preview(&row.preview)
            };
            let mark = chat_mark(row);
            let unread = row.unread.to_string();
            let muted = if row.muted { "1" } else { "0" };
            script_eval!(cx, {
                mod.state.roster.push({
                    title: #(title)
                    initial: #(initial)
                    status: #(status)
                    preview: #(preview)
                    missed: #(missed)
                    mark: #(mark)
                    pk: #(pk)
                    unread: #(unread)
                    muted: #(muted)
                    mid: ""
                })
                true
            });
        }
        self.lists.chats.of(shown);
        // They stand below the last chat.
        let found = if shown > most { Some(0) } else { self.push_found_messages(cx, &roster) };
        shown += found.unwrap_or(0);
        // Flutter empty-search copy — distinguish "no chats" from "no match".
        // Stable roster_empty_* widgets (not on_render) so title/body swap when the
        // list stays empty.
        let (empty_title, empty_body) = if shown == 0 && searching {
            (i18n::tr("no_matches"), i18n::tr("try_different_search"))
        } else {
            filter.empty_texts()
        };
        let show_empty = shown == 0 && found.is_some();
        let title_lbl = empty_title.clone();
        let body_lbl = empty_body.clone();
        script_eval!(cx, {
            mod.state.roster_empty_title = #(empty_title)
            mod.state.roster_empty_body = #(empty_body)
            mod.state.roster_empty_gen = mod.state.roster_empty_gen + 1
            ui.roster_empty_title_lbl.set_text(#(title_lbl))
            ui.roster_empty_body_lbl.set_text(#(body_lbl))
            ui.roster_empty_block.set_visible(#(show_empty))
        });
        // The open contact may have a new name.
        self.show_chat_title(cx);
    }

    pub(crate) fn push_settings_pane(&self, cx: &mut Cx) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        self.sync_problem_row(cx);
        let self_line = i18n::trf("you_key", &[("key", &short_key(&session.public_key_hex))]);
        let display = host::local_display_name(&session.app_namespace);
        #[cfg(phone)]
        let bio_on = host::biometric_unlock_available(&session.app_namespace);
        #[cfg(phone)]
        let bio_can = host::biometric_unlock_supported();
        #[cfg(not(phone))]
        let (bio_on, bio_can) = (false, false);
        script_eval!(cx, {
            mod.state.self_line = #(self_line)
            ui.display_name_input.set_text(#(display))
            ui.biometric_enable_button.set_visible(#(!bio_on && bio_can))
            ui.biometric_disable_button.set_visible(#(bio_on))
        });
        self.ui
            .check_box(cx, ids!(hide_address_switch))
            .set_active(cx, host::hide_address(&session.app_namespace), Animate::No);
        self.ui
            .check_box(cx, ids!(call_voice_switch))
            .set_active(cx, host::call_voice(&session.app_namespace), Animate::No);
        self.ui.widget(cx, ids!(update_switch)).set_visible(cx, self_update::has_switch());
        self.ui
            .check_box(cx, ids!(update_switch))
            .set_active(cx, host::updates_by_themselves(&session.app_namespace), Animate::No);
        self.ui
            .widget(cx, ids!(biometric_enable_button))
            .set_visible(cx, !bio_on && bio_can);
        self.ui
            .widget(cx, ids!(biometric_disable_button))
            .set_visible(cx, bio_on);
    }

    pub(crate) fn apply_shell_widths(&mut self, cx: &mut Cx, window_w: f64) {
        self.window_w = window_w;
        self.apply_shell_layout(cx);
    }

    /// The rows a chat gives up while the keyboard leaves little room.
    pub(crate) fn show_chat_rows(&mut self, cx: &mut Cx) {
        let roomy = !self.cramped;
        self.ui
            .widget(cx, ids!(older_button))
            .set_visible(cx, roomy && self.has_more && !self.live_needs_room());
    }

    pub(crate) fn submit_send(&mut self, cx: &mut Cx) {
        // Prefer live widget text — self.composer can lag behind Android IME.
        let typed = self.ui.text_input(cx, ids!(composer)).text();
        if !typed.is_empty() {
            self.composer = typed;
        }
        let peer = self.open_peer.clone();
        if let Some(msg) = send_text_block_reason(
            self.session.is_some(),
            self.ui_locked,
            peer.is_empty(),
        ) {
            self.show_chat_error(cx, msg);
            return;
        }
        let text = self.composer.trim().to_string();
        if text.is_empty() {
            return;
        }
        if text.len() > host::MAX_TEXT_DM_BYTES {
            self.show_chat_error(
                cx,
                i18n::trf(
                    "msg_message_too_long",
                    &[("kb", &(host::MAX_TEXT_DM_BYTES / 1024).to_string())],
                ),
            );
            return;
        }
        if let Some(editing) = &self.editing {
            match host::edit_message(&peer, &editing.id, &text) {
                Ok(()) => {
                    // The draft that was there before comes back.
                    self.set_reply(cx, None);
                    self.clear_chat_notice();
                    self.refresh_transcript(cx);
                }
                Err(e) => self.show_chat_error(cx, e),
            }
            return;
        }
        let sent = match &self.reply_to {
            Some(to) => host::send_reply(&peer, &text, &to.id),
            None => host::send_text(&peer, &text),
        };
        match sent {
            Ok(()) => {
                host::live_sent(&peer);
                self.set_reply(cx, None);
                self.composer.clear();
                self.ui.text_input(cx, ids!(composer)).set_text(cx, "");
                self.save_drafts_soon(cx);
                self.clear_chat_notice();
                self.delivery_hint = host::delivery_offline_hint().map(|h| i18n::shown_error(&h)).unwrap_or_default();
                self.refresh_transcript(cx);
                self.refresh_call_line(cx);
                // Own send always lands on the new line (Flutter `force: true`).
                self.pin_chat_bottom(cx);
            }
            Err(e) => {
                self.show_chat_error(cx, e);
            }
        }
    }

    pub(crate) fn drain_events(&mut self, cx: &mut Cx) {
        // Background jobs (Argon2 unlock, delivery RPC, password) finish here.
        self.apply_unlock_outcome(cx);
        self.apply_copies_result(cx);
        self.apply_contacts_job(cx);
        self.take_fingerprint_on(cx);
        self.take_found_password(cx);
        self.take_ask_password(cx);
        self.take_block_by_key(cx);
        self.stop_hiding_password_page(cx);
        self.ask_fingerprint_when_due(cx);
        #[cfg(target_os = "ios")]
        if host::take_media_answer() {
            self.question_answered(cx);
        }
        if let Some(net) = crate::bg_jobs::take_start_network() {
            if let Err(e) = net {
                self.show_chat_error(cx, format!("Network: {e}"));
            }
        }
        // While locked, finished jobs keep their results until the app is opened.
        if !self.ui_locked && !self.only_chat {
            self.take_job_results(cx);
        }
        // iOS tells of an opened link when the app is in front already, after `Resume`.
        #[cfg(target_os = "ios")]
        self.open_new_link(cx);
        if let Some(token) = host::take_window_raise() {
            // Read by patches/makepad/linux_raise_window.rs.patch. Without the patch nothing happens.
            *cx.global::<Option<std::ffi::OsString>>() = Some(token.into());
            self.open_new_link(cx);
        }
        let mut dirty = false;
        let mut wake_call = false;
        let mut wake_unlock = false;
        const MAX_HOST_POLL_PER_DRAIN: usize = 128;
        let mut polls = 0usize;
        while polls < MAX_HOST_POLL_PER_DRAIN {
            polls = polls.saturating_add(1);
            let Some(ev) = host::poll_event() else {
                break;
            };
            match ev.get("kind").and_then(|v| v.as_str()) {
                Some("incoming_call_wake") => wake_call = true,
                Some("unlock_wake") => wake_unlock = true,
                _ => dirty = true,
            }
        }
        if wake_unlock && self.session.is_none() {
            script_eval!(cx, {
                mod.state.screen = "identity"
                ui.identity_copy.render()
            });
            self.set_screen(cx, "identity");
        }
        if self.session.is_none() {
            return;
        }
        // Notification tap while Lock hid the hub — show the unlock face again.
        if wake_unlock && self.ui_locked && !self.call_covers_app() {
            script_eval!(cx, {
                mod.state.screen = "identity"
                ui.identity_copy.render()
            });
            self.set_screen(cx, "identity");
        }
        if wake_call || dirty {
            self.refresh_call_line(cx);
        }
        self.tick_call(cx);
        self.save_drafts_now_and_then(cx);
        if self.ui_locked {
            return;
        }
        // A reopened app asks for the password before it is marked as locked.
        if self.session.is_some() {
            self.open_tapped_chat(cx);
            #[cfg(phone)]
            self.take_picked_files(cx);
            self.ask_for_shared(cx);
        }
        self.draw_more_rows(cx);
        self.show_chosen_filters(cx);
        self.follow_account_block(cx);
        if self.page.is_empty() {
            // Roster only when contacts_version moved (refresh_roster no-ops otherwise).
            self.refresh_roster(cx);
            if !self.open_peer.is_empty() {
                // Transcript only when the open room's in-memory revision moved —
                // never full re-render every poll tick (that fought IME / scroll).
                let rev = host::transcript_revision(&self.namespace, &self.open_peer);
                if rev != self.chat_rev || self.painted_day != chat_time::today() {
                    self.refresh_transcript(cx);
                }
                self.maybe_autoload(cx);
                self.sync_newest_button(cx);
            }
        }
        self.sync_voice_bar(cx);
        self.sync_live(cx);
        self.paint_chat_notice(cx);
        self.refresh_qr_preview(cx);
        self.take_qr(cx);
        self.offer_fingerprint(cx);
        self.tell_about_permissions(cx);
        self.look_for_off_time(cx);
        self.tell_about_background(cx);
    }

    fn take_job_results(&mut self, cx: &mut Cx) {
        self.take_found_messages(cx);
        self.take_sent_letter(cx);
        if let Some(newer) = crate::bg_jobs::take_update() {
            self.newer = newer;
            self.show_update(cx);
            self.download_update_by_itself();
        }
        self.go_on_with_update(cx);
        if let Some(job) = crate::bg_jobs::take_accept_invite() {
            self.apply_invite_join_result(cx, job.result, Some(&job.raw));
        }
        if let Some(joined) = crate::bg_jobs::take_qr_picture_join() {
            match joined {
                Ok(pk) => {
                    let msg = join_accept_status_line(&pk);
                    if self.page == "scan" {
                        self.end_qr_scan_ui();
                        self.close_sheet(cx);
                    }
                    self.open_joined_peer_chat(cx, &pk);
                    self.show_call_line(cx, msg);
                }
                Err(e) => {
                    if self.page == "scan" {
                        let e = i18n::shown_error(&e);
                        script_eval!(cx, {
                            mod.state.sheet_body = #(e.clone())
                            ui.sheet_copy.render()
                        });
                        self.sync_sheet_body_text(cx, &e);
                    } else {
                        self.show_chat_error(cx, e);
                    }
                }
            }
        }
        #[cfg(phone)]
        self.take_kept_files(cx);
        if let Some(sent) = crate::bg_jobs::take_sent() {
            self.show_send_result(cx, sent);
        }
        if let Some(job) = crate::bg_jobs::take_attachment_fetch() {
            let note = match &job.result {
                Ok(text) => text.clone(),
                Err(e) => e.clone(),
            };
            if !note.is_empty() {
                if job.result.is_err() {
                    self.show_chat_error(cx, note);
                } else {
                    self.show_call_line(cx, note);
                    self.chat_rev = 0;
                    self.refresh_transcript(cx);
                }
            }
        }
        if let Some(state) = crate::bg_jobs::take_delivery_state()
            && self.page == "delivery"
        {
            let body = self.own_block_text().unwrap_or_else(|| delivery_text(state.connected, Some(state.waiting)));
            script_eval!(cx, {
                mod.state.sheet_body = #(body.clone())
                ui.sheet_copy.render()
            });
            self.sync_sheet_body_text(cx, &body);
        }
        if let Some(result) = crate::bg_jobs::take_password_change() {
            if result.is_ok() && self.page == "password" {
                host::password_change_told(&self.namespace);
                self.keep_new_password_for_offer();
                // Done: a second tap would say that the old password is wrong.
                self.empty_sheet_fields(cx);
            }
            // The switch in Settings, and "Forgot password?" here: a new password ended the fingerprint.
            self.push_settings_pane(cx);
            if self.page == "password" {
                self.show_forgot_here(cx, "password");
            }
            let msg = match result {
                Ok(m) => i18n::shown(&m),
                Err(e) => crate::chat_helpers::clamp_ui_display_line(&i18n::shown_error(&e)),
            };
            if self.page == "password" {
                script_eval!(cx, {
                    mod.state.sheet_body = #(msg.clone())
                    ui.sheet_copy.render()
                });
                self.sync_sheet_body_text(cx, &msg);
            }
        }
    }

    /// The camera has one user: a video call keeps it.
    pub(crate) fn start_qr_scan(&mut self) -> Result<(), String> {
        if self.call_open && self.call.view.video {
            return Err(i18n::tr("msg_camera_in_call"));
        }
        if self.ask_first(false, true, AfterQuestion::Scan) {
            return Ok(());
        }
        host::start_qr_scan()
    }

    /// The open scan page says what to do, or why there is no picture.
    pub(crate) fn show_scan(&mut self, cx: &mut Cx, started: Result<(), String>) {
        let msg = match started {
            Ok(()) => i18n::tr("msg_point_camera"),
            Err(e) => i18n::shown_error(&e),
        };
        script_eval!(cx, {
            mod.state.sheet_body = #(msg.clone())
            ui.sheet_copy.render()
        });
        self.sync_sheet_body_text(cx, &msg);
    }

    pub(crate) fn end_qr_scan_ui(&mut self) {
        host::set_qr_scan_ui_active(false);
        host::stop_qr_scan();
    }

    pub(crate) fn refresh_qr_preview(&mut self, cx: &mut Cx) {
        if self.page != "scan" {
            return;
        }
        let Some((w, h, rgba)) = host::take_qr_preview_rgba() else {
            return;
        };
        // Live path: raw BGRA texture, no PNG, no mipmaps. `load_png_from_data` on
        // Linux builds a mip chain per frame and skips redraw outside draw events —
        // that is why the camera log showed ~30fps while the UI looked frozen.
        let texture = rgba_to_bgra_texture(cx, w, h, &rgba);
        // Beside the page in a low window (`fit_sheet`), else within the width of the page.
        let (id, room) = match self.scan_room_beside(cx) {
            Some(room) => (ids!(scan_preview_beside), room),
            None => {
                let page = self.ui.widget(cx, ids!(scan_frame)).area().rect(cx).size.x - 24.0;
                (ids!(scan_preview), dvec2(if page > 0.0 { page.min(320.0) } else { 240.0 }, 320.0))
            }
        };
        self.ui.image(cx, id).set_texture(cx, Some(texture));
        // The shape of the camera's picture, upright on a phone.
        let DVec2 { x: width, y: height } = shape_within(room, dvec2(f64::from(w), f64::from(h)));
        let mut preview = self.ui.widget(cx, id);
        script_apply_eval!(cx, preview, { width: #(width) height: #(height) });
        // set_texture only auto-redraws inside a draw event; Signal polls need this.
        self.ui.widget(cx, id).redraw(cx);
    }

    /// The chat whose notice was tapped, whatever stands on the screen now.
    pub(crate) fn open_tapped_chat(&mut self, cx: &mut Cx) {
        if self.only_chat {
            return;
        }
        let Some(tapped) = host::take_tapped_notice(&self.namespace) else {
            return;
        };
        // First, or its new messages would count as read while the screen changes.
        if !matches!(&tapped, host::Tapped::Chat(peer) if peer_public_key_eq(peer, &self.open_peer)) {
            self.leave_open_chat(cx);
        }
        self.uncover_chats(cx);
        match tapped {
            host::Tapped::Chat(peer) => self.open_joined_peer_chat(cx, &peer),
            host::Tapped::Chats => self.show_chat_list(cx),
        }
    }

    /// Away with all that covers the chats: a page, a photo, the camera, files that were about to be
    /// sent, a menu. A call goes on as a small window.
    fn uncover_chats(&mut self, cx: &mut Cx) {
        // It has to be answered first, and the chat is behind it.
        let rings = self.call_covers_app() && self.call.view.phase == host::CallPhase::Incoming;
        if !self.page.is_empty() {
            self.close_sheet(cx);
        }
        self.set_chat_menu_open(cx, false);
        self.drop_files_to_send(cx);
        self.leave_call_that_is_over(cx);
        self.set_screen(cx, "hub");
        if rings {
            self.open_call(cx);
        }
    }

    fn show_chat_list(&mut self, cx: &mut Cx) {
        self.leave_open_chat(cx);
        self.set_hub_tab(cx, 0);
        script_eval!(cx, { mod.state.selected_pk = "" });
        self.sync_open_room(cx);
        self.narrow_show_room = false;
        self.roster_ver = u64::MAX;
        self.refresh_roster(cx);
        self.apply_shell_layout(cx);
        self.hub_history.replace_top(self.hub_snapshot());
    }

    /// Before another chat is opened from outside the list: showing the chats opens the one that was
    /// open last.
    fn leave_open_chat(&mut self, cx: &mut Cx) {
        if !self.open_peer.is_empty() {
            self.leave_messages(cx);
            self.change_draft(cx, "");
            self.set_open_peer(cx, String::new());
        }
    }

    /// Land on Chats with this room open: after an accepted invitation, or a tap on a notice.
    pub(crate) fn open_joined_peer_chat(&mut self, cx: &mut Cx, pk: &str) {
        if self.only_chat {
            return;
        }
        let pk = canonical_peer_key(pk);
        if pk != self.open_peer {
            self.leave_open_chat(cx);
        }
        self.set_hub_tab(cx, 0);
        script_eval!(cx, { mod.state.selected_pk = #(pk.clone()) });
        self.open_chat(cx, &pk);
    }

    pub(crate) fn take_qr(&mut self, cx: &mut Cx) {
        let Some(result) = host::take_qr_scan() else {
            return;
        };
        let ns = self.namespace.clone();
        match result {
            Ok(text) => {
                if crate::bg_jobs::invite_busy() {
                    return;
                }
                if crate::bg_jobs::start_accept_invite(ns, text) {
                    if self.page == "scan" {
                        script_eval!(cx, {
                            mod.state.sheet_body = "Joining…"
                            ui.sheet_copy.render()
                        });
                        self.sync_sheet_body_text(cx, "Joining…");
                    }
                } else {
                    self.show_chat_error(cx, "Could not start join.".into());
                }
            }
            Err(e) if e == "Scan stopped" => {
                // Back / leaving the sheet — not an error for the user.
            }
            Err(e) => {
                // Camera already stopped on Ready; offer Scan again on the sheet.
                if self.page == "scan" {
                    let e = i18n::shown_error(&e);
                    script_eval!(cx, {
                        mod.state.sheet_body = #(e.clone())
                        ui.sheet_copy.render()
                    });
                    self.sync_sheet_body_text(cx, &e);
                } else {
                    self.show_chat_error(cx, e);
                }
            }
        }
    }
}

/// User-facing line after accepting an invite (unit-tested).
pub(crate) fn join_accept_status_line(pk: &str) -> String {
    i18n::trf("msg_joined", &[("key", &short_key(pk))])
}

/// Skip a full transcript reload when the user re-taps the same open room.
pub(crate) fn should_refresh_transcript_on_open(
    peer_changed: bool,
    rev: u64,
    chat_rev: u64,
    painted_peer: &str,
    open_peer: &str,
) -> bool {
    peer_changed || rev != chat_rev || painted_peer != open_peer
}

#[cfg(test)]
mod join_flow_tests {
    use super::{join_accept_status_line, should_refresh_transcript_on_open};

    #[test]
    fn join_status_uses_short_key_not_full_hex() {
        let pk = "ab".repeat(32);
        let line = join_accept_status_line(&pk);
        assert!(line.starts_with("Joined "));
        assert!(!line.contains(&pk));
        assert!(line.len() < pk.len() + 8);
    }

    #[test]
    fn same_room_reselect_skips_transcript_reload() {
        let pk = "aa".repeat(32);
        assert!(!should_refresh_transcript_on_open(false, 5, 5, &pk, &pk));
    }

    #[test]
    fn peer_change_or_revision_bump_refreshes() {
        let pk = "aa".repeat(32);
        assert!(should_refresh_transcript_on_open(true, 5, 5, &pk, &pk));
        assert!(should_refresh_transcript_on_open(false, 6, 5, &pk, &pk));
        assert!(should_refresh_transcript_on_open(false, 5, 5, "other", &pk));
    }
}
