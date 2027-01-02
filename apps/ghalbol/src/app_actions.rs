//! MatchEvent / action routing for the Makepad shell.
use crate::nav_bar::NavBarWidgetRefExt;
use makepad_widgets::*;
use ghalbol_core::host;
use crate::App;
use crate::chat_helpers::*;
use crate::i18n;
use crate::menu_row::MenuRowWidgetRefExt;

impl MatchEvent for App {
    fn handle_back_pressed(&mut self, cx: &mut Cx) -> bool {
        self.navigate_back(cx, true)
    }

    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        #[cfg(phone)]
        for action in actions {
            if let Some(answer) = android_pick::answer(action) {
                self.on_android_pick(cx, answer);
            }
        }
        self.on_photo_actions(cx, actions);
        self.on_files_to_send_actions(cx, actions);
        self.on_camera_actions(cx, actions);
        self.on_voice_actions(cx, actions);
        self.on_emoji_actions(cx, actions);
        self.on_message_actions(cx, actions);
        self.on_help_actions(cx, actions);
        self.on_write_actions(cx, actions);
        self.on_old_messages_actions(cx, actions);
        self.on_only_chat_actions(cx, actions);
        self.on_live_actions(cx, actions);
        self.on_copies_actions(cx, actions);
        self.on_key_file_actions(cx, actions);
        self.on_contacts_file_actions(cx, actions);
        self.on_invite_actions(cx, actions);
        self.on_contact_actions(cx, actions);
        self.on_forward_actions(cx, actions);
        self.on_category_actions(cx, actions);
        self.on_language_actions(cx, actions);
        self.on_chat_list_actions(cx, actions);
        self.sync_algorithm(cx);
        if let Some(text) = self.ui.text_input(cx, ids!(password_input)).changed(actions) {
            self.password = text;
        }
        if let Some(text) = self.ui.text_input(cx, ids!(composer)).changed(actions) {
            self.composer = text;
            self.sync_live(cx);
        }
        let twice = self.ui.widget(cx, ids!(again_row)).visible();
        let typed = self.ui.text_input(cx, ids!(password_input)).returned(actions).is_some();
        if typed && twice {
            self.ui.text_input(cx, ids!(again_input)).set_key_focus(cx);
        }
        let unlock = self.ui.button(cx, ids!(unlock_button)).clicked(actions)
            || (typed && !twice)
            || self.ui.text_input(cx, ids!(again_input)).returned(actions).is_some();
        if unlock {
            if let Some((text, _)) = self
                .ui
                .text_input(cx, ids!(password_input))
                .returned(actions)
            {
                self.password = text;
            }
            if self.confirm_delete && self.key_shown {
                self.save_shown_key(cx);
            } else if self.confirm_delete {
                self.show_key_before_delete(cx);
            } else {
                self.submit_unlock(cx);
            }
        }
        if self.ui.button(cx, ids!(biometric_button)).clicked(actions) {
            self.submit_biometric_unlock(cx);
        }
        if let Some(text) = self.ui.text_input(cx, ids!(secret_input)).changed(actions) {
            self.secret = text;
        }
        if self.ui.button(cx, ids!(password_eye)).clicked(actions) {
            self.toggle_secret_field(cx, ids!(password_input), ids!(password_eye));
        }
        if self.ui.button(cx, ids!(again_eye)).clicked(actions) {
            self.toggle_secret_field(cx, ids!(again_input), ids!(again_eye));
        }
        if self.ui.button(cx, ids!(secret_eye)).clicked(actions) {
            self.toggle_secret_field(cx, ids!(secret_input), ids!(secret_eye));
        }
        if self.ui.button(cx, ids!(paste_eye)).clicked(actions) {
            self.toggle_secret_field(cx, ids!(paste_input), ids!(paste_eye));
        }
        if self.ui.button(cx, ids!(pk_eye)).clicked(actions) {
            self.toggle_secret_field(cx, ids!(pk_input), ids!(pk_eye));
        }
        if self.ui.button(cx, ids!(alias_eye)).clicked(actions) {
            self.toggle_secret_field(cx, ids!(alias_input), ids!(alias_eye));
        }
        if let Some(text) = self.ui.text_input(cx, ids!(search_input)).changed(actions) {
            self.search = text;
            // Also when its last letter goes: the field stays while somebody writes in it.
            self.search_open = self.search_folded;
            if self.page.is_empty() && self.session.is_some() {
                self.refresh_roster(cx);
            }
        }
        if self.ui.button(cx, ids!(search_clear)).clicked(actions) {
            self.clear_search(cx);
        }
        if self.ui.button(cx, ids!(low_search)).clicked(actions) {
            self.open_search(cx);
        }
        if let Some(text) = self.ui.text_input(cx, ids!(paste_input)).changed(actions) {
            self.paste = text;
        }
        if let Some(text) = self.ui.text_input(cx, ids!(pk_input)).changed(actions) {
            self.add_pk = text;
        }
        if let Some(text) = self.ui.text_input(cx, ids!(alias_input)).changed(actions) {
            self.add_alias = text;
        }
        if self.ui.button(cx, ids!(mode_button)).clicked(actions) {
            if self.other_account || self.confirm_block || !self.accounts.is_empty() {
                self.reset_unlock_screen(cx);
            } else if self.key_file.is_none() && self.create_new && !self.has_copy_to_open() && (self.bring_back_account(cx) || self.bring_back_copy(cx)) {
                // It asks for its password again.
            } else if self.key_file.is_some() || self.account_here() || self.has_copy_to_open() {
                if self.use_key || self.key_file.is_some() || self.confirm_delete || self.forgot {
                    self.close_unlock_question(cx);
                } else {
                    self.forgot = true;
                    self.reset_unlock_screen(cx);
                }
            } else {
                if self.create_new {
                    self.create_new = false;
                } else {
                    self.begin_new_account();
                }
                self.scroll_unlock_to_top(cx);
                self.show_identity_status(cx, "");
                self.push_identity_copy(cx);
            }
        }
        if self.ui.button(cx, ids!(other_account_button)).clicked(actions) {
            self.ask_for_other_account(cx);
        }
        if self.ui.button(cx, ids!(own_key_button)).clicked(actions) {
            self.use_key = true;
            self.reset_unlock_screen(cx);
        }
        if self.ui.button(cx, ids!(block_by_key_button)).clicked(actions) {
            self.tap_block_by_key(cx);
        }
        if self.ui.button(cx, ids!(advanced_button)).clicked(actions) {
            self.choose_algorithm = true;
            self.push_identity_copy(cx);
        }
        if self.ui.button(cx, ids!(algo_secp)).clicked(actions) {
            self.algorithm = "secp256k1".into();
            self.mark_algorithm(cx);
        }
        if self.ui.button(cx, ids!(algo_ed)).clicked(actions) {
            self.algorithm = "ed25519".into();
            self.mark_algorithm(cx);
        }
        if self.ui.button(cx, ids!(algo_p256)).clicked(actions) {
            self.algorithm = "ecdsa-p256".into();
            self.mark_algorithm(cx);
        }
        let delete = !self.only_chat && self.ui.button(cx, ids!(delete_button)).clicked(actions);
        if delete && !self.confirm_delete {
            // The first tap only asks; the same button on that question deletes.
            self.confirm_delete = true;
            self.reset_unlock_screen(cx);
        } else if delete && !self.account_here() {
            self.delete_old_account(cx);
        } else if delete {
            self.pull_password(cx);
            let _ = host::end_call();
            self.refresh_call_line(cx);
            match host::delete_identity(&self.namespace, &self.password) {
                Ok(()) => {
                    self.session = None;
                    self.ui_locked = false;
                    self.call_open = false;
                    self.forget_account(cx);
                    self.clear_unlock_fields(cx);
                    self.confirm_delete = false;
                    self.begin_new_account();
                    self.old_is_back = self.account_here();
                    script_eval!(cx, {
                        mod.state.screen = "identity"
                    });
                    self.show_identity_status(cx, &i18n::tr("msg_identity_deleted"));
                    self.set_screen(cx, "identity");
                    self.push_identity_copy(cx);
                }
                Err(e) => {
                    let e = clamp_ui_display_line(&i18n::shown_error(&e));
                    self.show_identity_error(cx, &e);
                }
            }
        }
        if self.shortcut_clicked(cx, ids!(new_chat_button), actions) {
            // The people one knows, and "Add contact" for everybody else.
            self.set_hub_tab(cx, 1);
        }
        let bottom = self.ui.nav_bar(cx, ids!(bottom_nav_bar)).chosen(actions);
        if self.ui.button(cx, ids!(tab_chats)).clicked(actions)
            || self.ui.button(cx, ids!(tab_chats_on)).clicked(actions)
            || bottom == Some(0)
        {
            self.set_hub_tab(cx, 0);
        }
        if self.ui.button(cx, ids!(tab_contacts)).clicked(actions)
            || self.ui.button(cx, ids!(tab_contacts_on)).clicked(actions)
            || bottom == Some(1)
        {
            self.set_hub_tab(cx, 1);
        }
        if self.ui.button(cx, ids!(tab_invite)).clicked(actions)
            || self.ui.button(cx, ids!(tab_invite_on)).clicked(actions)
            || bottom == Some(2)
        {
            self.set_hub_tab(cx, 2);
        }
        if self.ui.button(cx, ids!(tab_settings)).clicked(actions)
            || self.ui.button(cx, ids!(tab_settings_on)).clicked(actions)
            || bottom == Some(3)
        {
            self.push_settings_pane(cx);
            self.set_hub_tab(cx, 3);
        }
        if self.ui.button(cx, ids!(chat_back_button)).clicked(actions) {
            let _ = self.navigate_back(cx, false);
        }
        if self.shortcut_clicked(cx, ids!(invite_button), actions) {
            self.open_page(cx, "invite");
        }
        if self.ui.button(cx, ids!(invite_button_id)).clicked(actions) {
            self.open_page(cx, "invite");
        }
        if self.ui.button(cx, ids!(key_copy_button)).clicked(actions) {
            if let Some(session) = self.session.clone() {
                let msg = match copy_to_clipboard(cx, &session.identity_wire) {
                    Ok(()) => i18n::tr("msg_public_key_copied"),
                    Err(e) => i18n::shown_error(&e),
                };
                self.pane_note(cx, ids!(settings_note_lbl), &msg);
            }
        }
        if self.shortcut_clicked(cx, ids!(join_button), actions)
            || self.ui.button(cx, ids!(join_nav_button)).clicked(actions)
        {
            self.open_page(cx, "join");
        }
        if self.ui.button(cx, ids!(add_contact_button)).clicked(actions) {
            self.set_hub_tab(cx, 2);
        }
        if self.ui.button(cx, ids!(delivery_nav_button)).clicked(actions) {
            self.open_page(cx, "delivery");
        }
        if self.shortcut_clicked(cx, ids!(scan_button), actions)
            || self.ui.button(cx, ids!(scan_nav_button)).clicked(actions)
        {
            self.open_page(cx, "scan");
        }
        if self.ui.button(cx, ids!(scan_file_button)).clicked(actions) {
            #[cfg(phone)]
            android_pick::open(
                cx,
                android_pick::QR_PICTURE,
                &i18n::tr("choose_qr_picture"),
                Some((&i18n::tr("pictures"), &["png", "jpg", "jpeg"])),
            );
            #[cfg(not(phone))]
            match rfd::FileDialog::new()
                .add_filter(i18n::tr("pictures"), &["png", "jpg", "jpeg"])
                .pick_file()
            {
                Some(path) => self.join_from_qr_picture(cx, &path.display().to_string()),
                None => self.show_chat_error(cx, "No picture chosen".into()),
            }
        }
        if self.ui.button(cx, ids!(blocked_button)).clicked(actions) {
            self.open_page(cx, "blocked");
        }
        if self.ui.button(cx, ids!(about_button)).clicked(actions) {
            self.open_page(cx, "about");
        }
        if self.ui.button(cx, ids!(back_button)).clicked(actions) {
            let _ = self.navigate_back(cx, false);
        }
        if self.ui.button(cx, ids!(sheet_action)).clicked(actions)
            || self.ui.button(cx, ids!(sheet_stop)).clicked(actions)
        {
            self.sheet_go(cx);
        }
        if self.shortcut_clicked(cx, ids!(delivery_button), actions) {
            self.open_page(cx, "delivery");
        }
        if self.ui.button(cx, ids!(log_button)).clicked(actions) {
            self.open_page(cx, "log");
        }
        if self.ui.button(cx, ids!(video_button)).clicked(actions) {
            self.dial(cx, true);
        }
        if self.ui.button(cx, ids!(call_button)).clicked(actions) {
            self.dial(cx, false);
        }
        self.handle_call_actions(cx, actions);
        if self.ui.button(cx, ids!(status_available)).clicked(actions) {
            self.apply_status_preset(cx, "Available");
        }
        if self.ui.button(cx, ids!(status_busy)).clicked(actions) {
            self.apply_status_preset(cx, "Busy");
        }
        if self.ui.button(cx, ids!(status_away)).clicked(actions) {
            self.apply_status_preset(cx, "Away");
        }
        if self.ui.button(cx, ids!(status_call)).clicked(actions) {
            self.apply_status_preset(cx, "In a call");
        }
        if self.ui.button(cx, ids!(status_clear)).clicked(actions) {
            self.apply_status_preset(cx, "");
        }
        if self.ui.button(cx, ids!(trust_add_button)).clicked(actions)
            || self.ui.menu_row(cx, ids!(menu_add_button)).clicked(actions)
        {
            self.set_chat_menu_open(cx, false);
            let peer = self.open_peer.clone();
            if peer.is_empty() {
                self.show_chat_error(cx, "Select a chat first".into());
            } else {
                match host::mark_known(&self.namespace, &peer) {
                    Ok(()) => self.show_call_line(cx, "Added".into()),
                    Err(e) => self.show_chat_error(cx, e),
                }
            }
            self.roster_ver = u64::MAX;
            self.refresh_roster(cx);
        }
        if self.ui.button(cx, ids!(trust_block_button)).clicked(actions)
            || self.ui.menu_row(cx, ids!(menu_block_button)).clicked(actions)
        {
            self.set_chat_menu_open(cx, false);
            self.open_page(cx, "block");
        }
        if self.ui.button(cx, ids!(chat_menu_button)).clicked(actions) {
            let open = !self.chat_menu_open;
            self.set_chat_menu_open(cx, open);
        }
        if self.ui.menu_row(cx, ids!(menu_call_button)).clicked(actions) {
            self.set_chat_menu_open(cx, false);
            self.dial(cx, false);
        }
        if self.ui.menu_row(cx, ids!(menu_video_button)).clicked(actions) {
            self.set_chat_menu_open(cx, false);
            self.dial(cx, true);
        }
        if self.ui.menu_row(cx, ids!(menu_lock_button)).clicked(actions)
            || self.shortcut_clicked(cx, ids!(hub_lock_button), actions)
        {
            self.set_chat_menu_open(cx, false);
            self.submit_lock(cx);
        }
        self.on_voice_note_actions(cx, actions);
        if self.ui.button(cx, ids!(choose_file_button)).clicked(actions) {
            let peer = self.open_peer.clone();
            if peer.is_empty() {
                self.show_chat_error(cx, "Select a chat first".into());
            } else {
                self.pick_files_to_send(cx, vec![peer]);
            }
        }
        if self.ui.button(cx, ids!(key_button)).clicked(actions) {
            self.open_page(cx, "key");
        }
        if self.ui.button(cx, ids!(account_block_button)).clicked(actions) {
            self.open_page(cx, crate::app_account_block::PAGE);
        }
        if self.ui.button(cx, ids!(password_button)).clicked(actions) {
            self.open_page(cx, "password");
        }
        if self.ui.button(cx, ids!(biometric_enable_button)).clicked(actions) {
            self.open_page(cx, "biometric");
        }
        if self.ui.button(cx, ids!(forgot_here_button)).clicked(actions) {
            crate::bg_jobs::start_password_by_fingerprint(self.namespace.clone());
        }
        if self.ui.button(cx, ids!(keep_password_button)).clicked(actions) {
            self.close_sheet(cx);
        }
        if self.ui.button(cx, ids!(ask_button)).clicked(actions)
            || self.ui.button(cx, ids!(ask_here_button)).clicked(actions)
        {
            self.open_page(cx, crate::app_ask_password::PAGE);
        }
        if self.ui.button(cx, ids!(biometric_disable_button)).clicked(actions) {
            // Whoever switches it off is not asked again.
            host::note_fingerprint_offered();
            host::disable_biometric_unlock(&self.namespace);
            self.push_settings_pane(cx);
        }
        if self.ui.button(cx, ids!(save_display_name_button)).clicked(actions) {
            let name = self.ui.text_input(cx, ids!(display_name_input)).text();
            let msg = match host::set_local_display_name(&self.namespace, &name) {
                Ok(()) => {
                    if name.trim().is_empty() {
                        i18n::tr("msg_display_name_cleared")
                    } else {
                        i18n::tr("msg_display_name_saved")
                    }
                }
                Err(e) => i18n::shown_error(&e),
            };
            self.pane_note(cx, ids!(settings_note_lbl), &msg);
        }
        if let Some(hide) = self.ui.check_box(cx, ids!(hide_address_switch)).changed(actions) {
            if let Err(e) = host::set_hide_address(&self.namespace, hide) {
                let msg = i18n::shown_error(&e);
                self.push_settings_pane(cx);
                self.pane_note(cx, ids!(settings_note_lbl), &msg);
            }
        }
        if let Some(on) = self.ui.check_box(cx, ids!(call_voice_switch)).changed(actions) {
            if let Err(e) = host::set_call_voice(&self.namespace, on) {
                let msg = i18n::shown_error(&e);
                self.push_settings_pane(cx);
                self.pane_note(cx, ids!(settings_note_lbl), &msg);
            }
        }
        if let Some(on) = self.ui.check_box(cx, ids!(update_switch)).changed(actions) {
            match host::set_updates_by_themselves(&self.namespace, on) {
                Ok(()) => self.download_update_by_itself(),
                Err(e) => {
                    let msg = i18n::shown_error(&e);
                    self.push_settings_pane(cx);
                    self.pane_note(cx, ids!(settings_note_lbl), &msg);
                }
            }
        }
        if let Some(hide) = self.ui.check_box(cx, ids!(contact_hide_address_switch)).changed(actions) {
            if let Err(e) =
                host::set_contact_hide_address(&self.namespace, &self.open_peer, hide)
            {
                self.sync_contact_rows(cx);
                self.show_chat_error(cx, e);
            }
        }
        if self.ui.button(cx, ids!(lock_button)).clicked(actions) {
            self.submit_lock(cx);
        }
        if self.ui.button(cx, ids!(logout_button)).clicked(actions) {
            self.open_page(cx, "log_out");
        }
        // Apple wants this in the settings. The question itself is on the password screen, because
        // deleting needs the password.
        if self.ui.button(cx, ids!(settings_delete_button)).clicked(actions) {
            self.submit_lock(cx);
            self.confirm_delete = true;
            self.reset_unlock_screen(cx);
        }
        if self.ui.button(cx, ids!(ringtone_button)).clicked(actions) {
            self.open_page(cx, crate::app_sounds::RINGTONE);
        }
        if self.ui.button(cx, ids!(message_sound_button)).clicked(actions) {
            self.open_page(cx, crate::app_sounds::MESSAGE);
        }
        if self.ui.button(cx, ids!(language_button)).clicked(actions) {
            self.open_languages(cx);
        }
        if self.ui.button(cx, ids!(older_button)).clicked(actions) {
            if self.has_more {
                self.load_older(cx);
            }
        }
        // Send on Pressed (finger-down), not Clicked: with the IME up, Android
        // reflow can move the button before FingerUp so Clicked never fires.
        // IconGo keeps grab_key_focus false so this press does not dismiss IME
        // and wipe the composer. Soft-keyboard Send / desktop Enter use Returned.
        let send = self.ui.button(cx, ids!(send_button)).pressed(actions)
            || self
                .ui
                .text_input(cx, ids!(composer))
                .returned(actions)
                .is_some();
        if send {
            if let Some((text, _)) = self.ui.text_input(cx, ids!(composer)).returned(actions) {
                self.composer = text;
                // Enter takes the cursor out of the field; the next message is typed right away.
                self.ui.text_input(cx, ids!(composer)).set_key_focus(cx);
            }
            self.submit_send(cx);
        }
        self.sync_open_chat(cx);
        self.sync_message_option(cx);
        self.sync_play(cx);
        self.sync_language(cx);
    }
}
