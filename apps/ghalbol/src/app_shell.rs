//! App methods (Makepad shell).
use makepad_widgets::*;
use makepad_widgets::makepad_platform::event::{ScrollEvent, ScrollPhase, TouchState};
use ghalbol_core::host::{self};
use crate::App;
use crate::chat_helpers::*;
use crate::hub_history::*;
use crate::env_load::*;
use crate::i18n;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Visit-root double-Back-to-exit window (identity unlock + hub root).
const EXIT_BACK_SECS: u64 = 10;

/// Finger travel before a press on a strip's button becomes a drag of the strip.
const STRIP_DRAG_START: f64 = 8.0;

/// A horizontal button strip that drags from its buttons (see [`App::strip_pan`]).
struct Strip {
    /// The scroller, after the views it sits in: it is on screen only when all are visible.
    /// A hidden view keeps the area it was last drawn with, so the area alone cannot tell.
    path: &'static [&'static [LiveId]],
    /// Height under the buttons left to the scroll bar (the strip's bottom padding).
    bar_band: f64,
}

/// Beside a password: an eye, and one crossed out.
const SHOW_SIGN: &str = "\u{f06e}";
const HIDE_SIGN: &str = "\u{f070}";

const STRIPS: [Strip; 4] = [
    Strip {
        path: &[ids!(hub_view), ids!(contacts_pane), ids!(contacts_filters)],
        bar_band: 0.0,
    },
    Strip {
        path: &[ids!(hub_view), ids!(chats_pane), ids!(roster_col), ids!(roster_filters)],
        bar_band: 0.0,
    },
    Strip {
        path: &[ids!(hub_view), ids!(chats_pane), ids!(roster_col), ids!(roster_actions)],
        bar_band: 20.0,
    },
    Strip {
        path: &[ids!(identity_view), ids!(algo_row)],
        bar_band: 20.0,
    },
];

/// A touch that began on one of the [`STRIPS`].
pub(crate) struct StripTouch {
    strip: usize,
    uid: u64,
    start: DVec2,
    last_x: f64,
    panning: bool,
}

/// Sheets (backup, invite QR, language, …) and the unlock page share this width.
pub(crate) fn form_width(window_w: f64) -> f64 {
    (window_w - 48.0).clamp(240.0, 360.0)
}

fn is_sideways_drag(travel: DVec2) -> bool {
    travel.x.abs() >= STRIP_DRAG_START && travel.x.abs() > travel.y.abs()
}

fn exit_back_armed_at() -> &'static std::sync::Mutex<Option<Instant>> {
    static SLOT: OnceLock<std::sync::Mutex<Option<Instant>>> = OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

fn lock_mx<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

fn clear_exit_back_arm() {
    *lock_mx(exit_back_armed_at()) = None;
}

/// First Back at visit root → hint; second within [`EXIT_BACK_SECS`] → leave.
fn note_exit_back_press(cx: &mut Cx) -> Result<bool, ()> {
    let now = Instant::now();
    let mut armed = lock_mx(exit_back_armed_at());
    if let Some(prev) = *armed
        && now.duration_since(prev) < Duration::from_secs(EXIT_BACK_SECS)
    {
        *armed = None;
        drop(armed);
        #[cfg(target_os = "android")]
        {
            let _ = cx;
            return Ok(false);
        }
        #[cfg(not(target_os = "android"))]
        {
            cx.quit();
            return Err(());
        }
    }
    *armed = Some(now);
    drop(armed);
    Ok(true)
}

impl App {
    pub(crate) fn push_identity_copy(&mut self, cx: &mut Cx) {
        let exists = self.account_here();
        // Nothing but the accounts and "Back" shows then.
        let choosing = !self.accounts.is_empty();
        // The private key opens the identity on this device when the password is forgotten.
        let copy = !exists && self.has_copy_to_open();
        let key_file = self.key_file.is_some();
        let by_key = key_file || ((exists || copy) && self.use_key);
        // "Forgot password?" first says what is possible.
        let forgot = (exists || copy) && self.forgot && !by_key;
        let asks_same = exists && !by_key && !forgot && !choosing && !self.confirm_delete;
        let other = asks_same && self.other_account;
        // Not for somebody who was handed the phone with one chat open.
        let show_other = asks_same && !other && !self.only_chat && host::other_account_here(&self.namespace);
        // Deleting asks first: the private key must be saved, or nothing opens again.
        let deleting = exists && self.confirm_delete;
        // The account that Google gave back can be deleted as well, without its password.
        let from_google = matches!(self.copy_to_open(), Some(host::CopySource::Google));
        let deleting_copy = from_google && self.confirm_delete;
        let setup = !exists && !copy && !self.ui_locked;
        self.asks_new_password = setup && !key_file;
        let creating = setup && self.create_new && !key_file;
        let primary = i18n::tr(if deleting {
            "nav_show_key"
        } else if exists {
            "unlock"
        } else if creating {
            "copy_new_account"
        } else {
            "copy_open"
        });
        // A password that is chosen here, not one that must fit.
        let chosen = setup || by_key;
        // An account is being blocked by its key: that, and the way back, is all there is.
        let blocking = self.confirm_block;
        let mut hint = if blocking {
            i18n::tr("account_block_body")
        } else if choosing {
            i18n::tr("accounts_choose")
        } else if other {
            i18n::tr("other_account")
        } else if deleting {
            i18n::tr("delete_identity_warning")
        } else if deleting_copy {
            format!("{}\n\n{}", i18n::tr("old_delete_body"), crate::app_contacts_file::take_contacts_along())
        } else if forgot {
            let lines = [i18n::tr("no_reset"), i18n::tr("copy_settings_note"), i18n::tr("key_opens")];
            lines.join("\n\n")
        } else if creating {
            let new = format!("{} {}", i18n::tr("hint_create"), i18n::tr("no_reset"));
            let deletion = host::google_deletion(&self.namespace);
            let old = if self.left_an_old_one() { Some(format!("{}\n\n{}", i18n::tr("fresh_body"), crate::app_contacts_file::take_contacts_along())) } else { deletion.map(crate::app_copies::deletion_line) };
            old.map_or(new.clone(), |old| format!("{old}\n\n{new}"))
        } else if key_file {
            let mut lines = vec![i18n::tr("key_file_found")];
            if self.other_key {
                lines = vec![i18n::tr("msg_key_other_identity"), i18n::tr("fresh_body")];
            }
            if setup {
                lines.push(i18n::tr("key_no_copy"));
            }
            lines.join("\n\n")
        } else if chosen {
            i18n::tr("hint_import_key")
        } else if copy {
            self.copy_found_text()
        } else if exists && self.old_is_back {
            i18n::tr("fresh_body")
        } else if exists && host::password_change_untold(&self.namespace) {
            format!("{}\n\n{}", i18n::tr("msg_password_changed"), i18n::tr("hint_unlock"))
        } else {
            i18n::tr("hint_unlock_long")
        };
        if chosen && !blocking {
            hint = format!("{hint}\n\n{}", i18n::tr("msg_password_advice"));
        }
        // The account that was left just now comes back with "Back".
        let undo = creating && self.left_an_old_one();
        let mode = i18n::tr(if blocking || choosing || other || by_key || deleting || deleting_copy || forgot || undo {
            "back"
        } else if exists || copy {
            "forgot_password"
        } else if creating {
            "import_existing_key"
        } else {
            "copy_new_account"
        });
        let show_file = if choosing || blocking { false } else if exists { forgot && !self.only_chat } else { !by_key && !self.ui_locked && !deleting_copy };
        // Not for somebody who was handed the phone with one chat open.
        let show_new = !blocking && ((copy && !by_key && !deleting_copy) || (exists && forgot && !self.only_chat));
        // Somebody who was handed the phone with one chat open gets here with **Unlock**.
        let show_delete = !blocking && !choosing && !other && (exists || from_google) && !by_key && !forgot && !self.only_chat;
        let delete = i18n::tr(if from_google { "old_delete" } else { "delete_identity" });
        // Most people never need to know that there is a key, or an algorithm.
        let show_advanced = creating && !self.choose_algorithm;
        let show_mode = (setup && !show_advanced) || exists || copy || undo;
        let show_algo = ((setup && !show_advanced) || by_key) && !key_file;
        let show_secret = (by_key || (setup && !self.create_new)) && !key_file;
        let password_hint = i18n::tr(if chosen { "new_password" } else { "password_hint" });
        let show_biometric = self.fingerprint_opens();
        let algo_line = if show_algo {
            i18n::trf("msg_algorithm_line", &[("name", &self.algorithm)])
        } else {
            String::new()
        };
        self.list_accounts(cx);
        script_eval!(cx, {
            mod.state.hint = #(hint.clone())
            mod.state.primary = #(primary.clone())
            mod.state.algo_line = #(algo_line)
            ui.unlock_button.set_text(#(primary))
            ui.mode_button.set_text(#(mode))
            ui.mode_button.set_visible(#(show_mode))
            ui.secret_row.set_visible(#(show_secret))
            ui.advanced_button.set_text(#(i18n::tr("advanced")))
            ui.advanced_button.set_visible(#(show_advanced))
            ui.algo_row.set_visible(#(show_algo))
            ui.delete_button.set_text(#(delete))
            ui.delete_button.set_visible(#(show_delete))
            ui.use_file_button.set_visible(#(show_file))
            ui.new_account_button.set_visible(#(show_new))
            ui.terms_row.set_visible(#(setup && !blocking))
            ui.biometric_button.set_visible(#(show_biometric))
            ui.identity_copy.render()
        });
        for (id, shown) in [
            (ids!(password_row), !blocking && !forgot && !deleting_copy && !choosing),
            (ids!(again_row), chosen && !blocking),
            (ids!(unlock_button), !blocking && !forgot && !deleting_copy && !choosing),
            (ids!(own_key_button), forgot),
            // Whoever has the key may do it, without opening the account first.
            (ids!(block_by_key_button), (show_secret || key_file) && !choosing && !self.only_chat),
            (ids!(other_account_button), show_other),
            (ids!(delete_export_button), deleting && !self.only_chat),
        ] {
            self.ui.widget(cx, id).set_visible(cx, shown);
        }
        self.ui.button(cx, ids!(own_key_button)).set_text(cx, &i18n::tr("import_existing_key"));
        // A read-only Selectable bound to state can skip relayout; push the words.
        self.ui.text_input(cx, ids!(hint_label)).set_text(cx, &hint);
        self.ui.widget(cx, ids!(mode_button)).set_visible(cx, show_mode);
        // One "Back" at a time: here it leads back to the password.
        let can_leave = self.only_chat || self.account_file.is_some();
        self.ui.widget(cx, ids!(only_back_button)).set_visible(cx, can_leave && !by_key && !deleting && !forgot && !choosing && !other);
        self.ui.widget(cx, ids!(secret_row)).set_visible(cx, show_secret);
        self.ui.widget(cx, ids!(advanced_button)).set_visible(cx, show_advanced);
        self.ui.widget(cx, ids!(algo_row)).set_visible(cx, show_algo);
        self.ui.widget(cx, ids!(delete_button)).set_visible(cx, show_delete);
        self.ui.widget(cx, ids!(use_file_button)).set_visible(cx, show_file);
        self.ui.widget(cx, ids!(new_account_button)).set_visible(cx, show_new);
        self.ui.widget(cx, ids!(terms_row)).set_visible(cx, setup && !blocking);
        self.ui
            .widget(cx, ids!(biometric_button))
            .set_visible(cx, show_biometric);
        self.ui
            .text_input(cx, ids!(password_input))
            .set_empty_text(cx, password_hint);
        // Algo chips while creating or importing, or opening with the private key.
        if show_algo {
            self.mark_algorithm(cx);
            self.ui.widget(cx, ids!(algo_ed)).set_visible(cx, true);
            self.ui.widget(cx, ids!(algo_p256)).set_visible(cx, true);
        }
    }

    /// The screen for a new account, with the usual algorithm.
    pub(crate) fn begin_new_account(&mut self) {
        self.create_new = true;
        self.choose_algorithm = false;
        self.algorithm = "secp256k1".into();
    }

    pub(crate) fn mark_algorithm(&self, cx: &mut Cx) {
        let secp = if self.algorithm == "secp256k1" {
            "secp256k1  [on]"
        } else {
            "secp256k1"
        };
        let ed = if self.algorithm == "ed25519" {
            "ed25519  [on]"
        } else {
            "ed25519"
        };
        let p256 = if self.algorithm == "ecdsa-p256" {
            "ecdsa-p256  [on]"
        } else {
            "ecdsa-p256"
        };
        let algo_line = i18n::trf("msg_algorithm_line", &[("name", &self.algorithm)]);
        // Green chip on the active algo; Quiet white on the others.
        let (secp_on, ed_on, p256_on) = (
            self.algorithm == "secp256k1",
            self.algorithm == "ed25519",
            self.algorithm == "ecdsa-p256",
        );
        script_eval!(cx, {
            mod.state.algo_line = #(algo_line.clone())
            ui.algo_secp.set_text(#(secp))
            ui.algo_ed.set_text(#(ed))
            ui.algo_p256.set_text(#(p256))
            ui.identity_copy.render()
        });
        // Like `status_label`: a line that is already there keeps its old words.
        self.ui.text_input(cx, ids!(algo_label)).set_text(cx, &algo_line);
        self.style_algo_chip(cx, ids!(algo_secp), secp_on);
        self.style_algo_chip(cx, ids!(algo_ed), ed_on);
        self.style_algo_chip(cx, ids!(algo_p256), p256_on);
    }

    pub(crate) fn style_algo_chip(&self, cx: &mut Cx, path: &[LiveId], on: bool) {
        apply_algo_chip_style(cx, &mut self.ui.widget(cx, path), on);
    }

    /// Only this shows and hides the screens. A script can finish after the event it belongs to, and
    /// would undo what has been opened or closed meanwhile.
    pub(crate) fn set_screen(&mut self, cx: &mut Cx, screen: &str) {
        let screen = screen_allowed(self.ui_locked, self.only_chat, screen);
        self.hide_shown_key(cx);
        self.forget_typed_passwords(cx);
        self.close_photo(cx);
        self.close_camera_page(cx);
        self.close_message_menu(cx);
        if screen != "identity" && self.ui.widget(cx, ids!(identity_view)).visible() {
            self.send_keyboard_away(cx);
        }
        self.ui.widget(cx, ids!(identity_view)).set_visible(cx, screen == "identity");
        self.ui.widget(cx, ids!(hub_view)).set_visible(cx, screen == "hub");
        self.ui.widget(cx, ids!(sheet_view)).set_visible(cx, screen == "sheet");
        // Any other screen opened during a call has the call as a small window over it.
        if screen != "call" && self.call_open {
            self.call.small = true;
            if screen == "identity" {
                // Whoever types a password here is not looking at the call.
                host::turn_call_camera_off();
            }
        }
        self.show_call_layer(cx, screen == "call");
        self.show_files_to_send(cx, screen);
        if screen != "hub" {
            self.leave_search_field(cx);
        }
        if screen == "hub" {
            self.leave_secret_fields(cx);
            self.set_hub_tab(cx, self.hub_tab);
            if self.pin.is_some() {
                self.pin_chat_bottom(cx);
            }
        }
        // Only the screen that just became visible — redrawing all four roots
        // on every hop was the navigation stall, not APK size.
        let root = match screen {
            "identity" => ids!(identity_view),
            "hub" => ids!(hub_view),
            "sheet" => ids!(sheet_view),
            "call" => ids!(call_view),
            _ => return,
        };
        self.ui.widget(cx, root).redraw(cx);
    }

    /// Say what a button did, below it, until another pane is opened.
    pub(crate) fn pane_note(&mut self, cx: &mut Cx, label: &[LiveId], text: &str) {
        self.ui.text_input(cx, label).set_text(cx, text);
        self.ui.widget(cx, label).set_visible(cx, !text.is_empty());
    }

    pub(crate) fn set_hub_tab(&mut self, cx: &mut Cx, tab: u8) {
        let tab = if self.only_chat { 0 } else { tab };
        self.pane_note(cx, ids!(invite_note_lbl), "");
        self.pane_note(cx, ids!(settings_note_lbl), "");
        crate::bg_jobs::look_for_update();
        let prev = self.hub_tab;
        if !self.history_suppress && prev != tab {
            // Pin the UI we are leaving (room, sheet page, …) as the tip before pushing.
            self.hub_history.replace_top(self.hub_snapshot());
        }
        self.hub_tab = tab;
        if tab != 0 {
            self.leave_search_field(cx);
            self.narrow_show_room = false;
        }
        // 0 Chats · 1 Contacts · 2 Invite · 3 Settings (no More hub).
        let chats = tab == 0;
        self.ui.widget(cx, ids!(chats_pane)).set_visible(cx, chats);
        self.ui
            .widget(cx, ids!(contacts_pane))
            .set_visible(cx, tab == 1);
        self.ui
            .widget(cx, ids!(invite_pane))
            .set_visible(cx, tab == 2);
        self.ui
            .widget(cx, ids!(settings_pane))
            .set_visible(cx, tab == 3);
        self.paint_nav_tabs(cx);
        if !self.history_suppress && prev != tab {
            self.record_hub_nav();
        }
        self.apply_shell_layout(cx);
        if chats && prev != tab && self.pin.is_some() {
            self.pin_chat_bottom(cx);
        }
    }

    pub(crate) fn hub_snapshot(&self) -> HubHistoryEntry {
        HubHistoryEntry {
            hub_tab: self.hub_tab,
            narrow_show_room: self.narrow_show_room,
            conversation_key: self.open_peer.clone(),
            page: self.page.clone(),
        }
    }

    pub(crate) fn record_hub_nav(&mut self) {
        if self.history_suppress {
            return;
        }
        self.hub_history.record(self.hub_snapshot());
    }

    pub(crate) fn apply_hub_history(&mut self, cx: &mut Cx, entry: HubHistoryEntry) {
        self.history_suppress = true;
        let pk = canonical_peer_key(&entry.conversation_key);
        if pk != self.open_peer {
            self.leave_messages(cx);
            self.change_draft(cx, &pk);
        }
        self.set_open_peer(cx, pk.clone());
        script_eval!(cx, { mod.state.selected_pk = #(pk.clone()) });
        // Apply tab first (may clear narrow_show_room), then restore room flag.
        self.set_hub_tab(cx, entry.hub_tab);
        self.narrow_show_room = entry.narrow_show_room;
        if entry.hub_tab == 0
            && !pk.is_empty()
            && (entry.narrow_show_room || self.shell_split)
        {
            self.refresh_transcript(cx);
        }
        // Open-room wash + trust banner follow the restored room.
        self.roster_ver = u64::MAX;
        self.refresh_roster(cx);

        let want_page = entry.page.clone();
        if want_page.is_empty() {
            if !self.page.is_empty() {
                self.force_close_sheet(cx);
            } else if self.session.is_none() {
                self.set_screen(cx, "identity");
            }
        } else if want_page == "lang" {
            self.open_languages(cx);
        } else if want_page != self.page {
            self.open_page(cx, &want_page);
        }

        self.history_suppress = false;
        self.apply_shell_layout(cx);
    }

    /// Close sheet UI without the forced-backup re-prompt (history restore path).
    pub(crate) fn force_close_sheet(&mut self, cx: &mut Cx) {
        if self.page == "scan" {
            self.end_qr_scan_ui();
        }
        self.page.clear();
        let screen = if self.session.is_some() {
            "hub"
        } else {
            "identity"
        };
        let show_hub = screen == "hub";
        self.set_screen(cx, screen);
        if show_hub {
            self.refresh_roster(cx);
        }
    }

    /// One step of natural back (mouse side button, Android back/gesture, Escape, toolbar Back).
    ///
    /// Hub chrome uses a single browser-style history stack. Guards only for active call
    /// signalling and the forced first-time backup sheet. UI lock is dismissed as one step
    /// (not a hub history entry). Otherwise: `go_back` + apply. At root, `allow_quit` exits.
    pub(crate) fn navigate_back(&mut self, cx: &mut Cx, allow_quit: bool) -> bool {
        if self.back_while_held(cx) {
            return true;
        }
        // The Back key or gesture; the arrow on the screen goes back at once.
        if allow_quit && std::mem::take(&mut self.keyboard_up) {
            Self::close_keyboard(cx);
            return true;
        }
        if self.call_covers_app() {
            match host::call_back_nav() {
                host::CallBackNav::Block => {
                    self.shrink_call(cx);
                    return true;
                }
                host::CallBackNav::End => {
                    clear_exit_back_arm();
                    let _ = host::end_call();
                    self.refresh_call_line(cx);
                    return true;
                }
                host::CallBackNav::None => {
                    if self.leave_call_that_is_over(cx) {
                        return true;
                    }
                }
            }
        }
        // The menu covers the chat it belongs to, so it goes first.
        let menu = self.chat_menu_open;
        self.set_chat_menu_open(cx, false);
        if menu || self.close_photo(cx) || self.close_camera_page(cx) || self.drop_files_to_send(cx) || self.close_message_menu(cx) || self.set_reply(cx, None) {
            clear_exit_back_arm();
            return true;
        }
        // Back at an offer for a new account means "no, thanks".
        if self.must_choose_copies {
            self.skip_offer(cx);
            return true;
        }
        if self.use_key || self.key_file.is_some() || self.confirm_delete || self.forgot {
            clear_exit_back_arm();
            self.close_unlock_question(cx);
            return true;
        }
        if self.other_account || self.confirm_block || !self.accounts.is_empty() {
            clear_exit_back_arm();
            self.reset_unlock_screen(cx);
            return true;
        }
        if self.leave_account_file(cx) || self.bring_back_account(cx) {
            clear_exit_back_arm();
            return true;
        }
        if self.session.is_none() && std::mem::take(&mut self.start_new) {
            clear_exit_back_arm();
            self.reset_unlock_screen(cx);
            return true;
        }
        if self.only_chat && self.ui_locked {
            clear_exit_back_arm();
            self.back_to_only_chat(cx);
            return true;
        }
        if self.clear_search(cx) {
            clear_exit_back_arm();
            return true;
        }
        // Back never opens a locked app: there it only leaves the app.
        if !self.ui_locked && !self.only_chat && self.hub_history.can_go_back() {
            let before = self.hub_snapshot();
            if let Some(prev) = self.hub_history.go_back() {
                self.apply_hub_history(cx, prev);
                if self.hub_snapshot() != before {
                    clear_exit_back_arm();
                    return true;
                }
                // Duplicate / no-op entry — keep walking so Back still moves.
                for _ in 0..8 {
                    let before = self.hub_snapshot();
                    let Some(prev) = self.hub_history.go_back() else {
                        break;
                    };
                    self.apply_hub_history(cx, prev);
                    if self.hub_snapshot() != before {
                        clear_exit_back_arm();
                        return true;
                    }
                }
            }
        }
        if allow_quit {
            // Leaving would end the call that is still on in the small window.
            if self.call_open {
                return true;
            }
            match note_exit_back_press(cx) {
                Ok(true) => {
                    let msg = i18n::phrase(&self.lang, "press_back_again_exit");
                    if self.session.is_some() && !self.ui_locked {
                        self.show_call_line(cx, msg);
                    } else {
                        self.show_identity_status(cx, &msg);
                    }
                    return true;
                }
                Ok(false) => {
                    let _ = host::end_call();
                    return false;
                }
                Err(()) => {
                    let _ = host::end_call();
                    return true;
                }
            }
        }
        false
    }

    /// Mouse forward / Alt+Right / browser-style forward through hub history.
    pub(crate) fn navigate_forward(&mut self, cx: &mut Cx) -> bool {
        if self.call_covers_app() || self.ui_locked || self.only_chat || self.must_choose_copies {
            return false;
        }
        if self.session.is_none() {
            return false;
        }
        if let Some(next) = self.hub_history.go_forward() {
            self.apply_hub_history(cx, next);
            return true;
        }
        false
    }

    fn strip_widget(&self, cx: &mut Cx, strip: usize) -> WidgetRef {
        let path = STRIPS[strip].path;
        self.ui.widget(cx, path[path.len() - 1])
    }

    fn strip_on_screen(&self, cx: &mut Cx, strip: &Strip) -> bool {
        strip.path.iter().all(|id| self.ui.widget(cx, id).visible())
    }

    /// Drag a button strip ([`STRIPS`]) by touch even when the finger lands on a button.
    ///
    /// A Makepad scroll view only pans when *it* captures the touch, and the buttons fill
    /// the strip, so they capture it first. Once a touch that began on the strip moves sideways
    /// past the threshold, the press is cancelled (so the drag cannot also press the button) and
    /// the rest of the touch scrolls the strip. Returns the event to dispatch in place of
    /// `event`, or `None` to dispatch `event` unchanged.
    pub(crate) fn strip_pan(&mut self, cx: &mut Cx, event: &Event) -> Option<Event> {
        let Event::TouchUpdate(e) = event else {
            return None;
        };
        if let Some(touch) = &self.strip_touch
            && !self.strip_on_screen(cx, &STRIPS[touch.strip])
        {
            self.strip_touch = None;
        }
        for t in &e.touches {
            if !matches!(t.state, TouchState::Start) || self.strip_touch.is_some() {
                continue;
            }
            // The small call window lies over a strip: the finger is moving the window.
            if self.call_holds_pointer(cx, t.abs) {
                continue;
            }
            for (index, strip) in STRIPS.iter().enumerate() {
                if !self.strip_on_screen(cx, strip) {
                    continue;
                }
                let mut rect = self.strip_widget(cx, index).area().clipped_rect(cx);
                // The band under the buttons holds the scroll bar, which drags natively.
                rect.size.y -= strip.bar_band;
                if rect.contains(t.abs) {
                    self.strip_touch = Some(StripTouch {
                        strip: index,
                        uid: t.uid,
                        start: t.abs,
                        last_x: t.abs.x,
                        panning: false,
                    });
                    break;
                }
            }
        }
        let strip = self.strip_widget(cx, self.strip_touch.as_ref()?.strip);
        let touch = self.strip_touch.as_mut()?;
        let index = e.touches.iter().position(|t| t.uid == touch.uid)?;
        let point = &e.touches[index];
        let ended = matches!(point.state, TouchState::Stop);
        let mut out = e.clone();
        if touch.panning {
            // The strip owns this touch now; the widgets already saw it end.
            out.touches.remove(index);
        } else {
            // A press that began beside the buttons is panned by the scroll view itself.
            let native = cx.fingers.touch_capture_area(touch.uid) == Some(strip.area());
            if ended || native || !is_sideways_drag(point.abs - touch.start) {
                if ended {
                    self.strip_touch = None;
                }
                return None;
            }
            touch.panning = true;
            // End the press off the button so it resets without a click. Same x: an edge
            // swipe that began here must not read it as back / forward.
            out.touches[index].state = TouchState::Stop;
            out.touches[index].abs = dvec2(touch.start.x, -10_000.0);
        }
        let scroll = Event::Scroll(ScrollEvent {
            window_id: e.window_id,
            scroll: dvec2(touch.last_x - point.abs.x, 0.0),
            abs: touch.start,
            modifiers: e.modifiers,
            handled_x: Default::default(),
            handled_y: Default::default(),
            is_mouse: false,
            time: e.time,
            phase: ScrollPhase::None,
        });
        touch.last_x = point.abs.x;
        if ended {
            self.strip_touch = None;
        }
        strip.handle_event(cx, &scroll, &mut Scope::empty());
        Some(Event::TouchUpdate(out))
    }

    /// Left-edge swipe → back, right-edge → forward (64css edge, 56px travel).
    pub(crate) fn edge_swipe_pointer(&mut self, cx: &mut Cx, event: &Event) -> bool {
        #[derive(Clone, Copy)]
        enum Edge {
            Back,
            Forward,
        }
        static ORIGIN: OnceLock<std::sync::Mutex<Option<(DVec2, Edge)>>> = OnceLock::new();
        static TOUCH: OnceLock<std::sync::Mutex<Option<(u64, DVec2, Edge)>>> = OnceLock::new();
        let mouse = ORIGIN.get_or_init(|| std::sync::Mutex::new(None));
        let touch = TOUCH.get_or_init(|| std::sync::Mutex::new(None));
        let width = {
            let size = self.ui.window(cx, ids!(main_window)).get_inner_size(cx);
            if size.x > 1.0 {
                size.x
            } else {
                1024.0
            }
        };
        let go = |edge: Edge, start: DVec2, end: DVec2, app: &mut App, cx: &mut Cx| -> bool {
            let dx = end.x - start.x;
            let dy = (end.y - start.y).abs();
            match edge {
                Edge::Back if dx > 56.0 && dx > dy * 1.25 => app.navigate_back(cx, true),
                Edge::Forward if dx < -56.0 && (-dx) > dy * 1.25 => app.navigate_forward(cx),
                _ => false,
            }
        };
        match event {
            Event::MouseDown(e) if e.button.is_primary() => {
                let held = self.call_holds_pointer(cx, e.abs) || self.on_microphone(cx, e.abs) || self.on_talk_button(cx, e.abs);
                let mut o = lock_mx(mouse);
                if held {
                    *o = None;
                } else if e.abs.x < 64.0 {
                    *o = Some((e.abs, Edge::Back));
                } else if e.abs.x > width - 64.0 {
                    *o = Some((e.abs, Edge::Forward));
                } else {
                    *o = None;
                }
                false
            }
            Event::MouseUp(e) if e.button.is_primary() => {
                if let Some((start, edge)) = lock_mx(mouse).take() {
                    go(edge, start, e.abs, self, cx)
                } else {
                    false
                }
            }
            Event::TouchUpdate(e) => {
                let mut o = lock_mx(touch);
                let mut nav = None;
                let mut se = None;
                for t in &e.touches {
                    match t.state {
                        TouchState::Start => {
                            // A finger that was lost without a word.
                            if o.is_some_and(|(uid, ..)| uid == t.uid) {
                                *o = None;
                            }
                            if self.call_holds_pointer(cx, t.abs) 
                                || self.on_microphone(cx, t.abs)
                                || self.on_talk_button(cx, t.abs)
                            {
                                continue;
                            }
                            if t.abs.x < 64.0 {
                                *o = Some((t.uid, t.abs, Edge::Back));
                            } else if t.abs.x > width - 64.0 {
                                *o = Some((t.uid, t.abs, Edge::Forward));
                            }
                        }
                        TouchState::Stop => {
                            if let Some((uid, start, edge)) = *o
                                && uid == t.uid
                            {
                                se = Some((start, t.abs));
                                nav = Some(edge);
                                *o = None;
                            }
                        }
                        _ => {}
                    }
                }
                drop(o);
                match (nav, se) {
                    (Some(edge), Some((start, end))) => go(edge, start, end, self, cx),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Leave "Forgot password?" or the delete question for the plain password screen.
    pub(crate) fn close_unlock_question(&mut self, cx: &mut Cx) {
        self.use_key = false;
        self.key_file = None;
        self.forgot = false;
        self.confirm_delete = false;
        // Back to the account that was left for this key.
        if std::mem::take(&mut self.other_key) && self.bring_back_account(cx) {
            return;
        }
        self.reset_unlock_screen(cx);
    }

    /// Show the password screen again for the current question, with nothing typed.
    pub(crate) fn reset_unlock_screen(&mut self, cx: &mut Cx) {
        self.contacts_file.after_unlock = false;
        self.clear_unlock_fields(cx);
        self.show_identity_status(cx, "");
        if let Some(algorithm) = host::stored_algorithm(&self.namespace) {
            self.algorithm = algorithm;
        }
        self.push_identity_copy(cx);
    }

    /// On a phone the name has the row for itself, with the menu at its end; the menu has the calls.
    fn show_chat_bar(&mut self, cx: &mut Cx, chat_w: f64) {
        const WIDE_CHAT: f64 = 480.0;
        for (id, shown) in [
            (ids!(call_button), chat_w >= WIDE_CHAT),
            (ids!(video_button), chat_w >= WIDE_CHAT),
            (ids!(chat_menu_button), true),
        ] {
            let calls = id != ids!(chat_menu_button);
            self.ui.widget(cx, id).set_visible(cx, shown && !self.only_chat && !(calls && self.writes_to_nobody()));
        }
    }

    pub(crate) fn apply_shell_layout(&mut self, cx: &mut Cx) {
        // ≥720 → side rail + list + room; <720 → bottom tabs + stacked list/room.
        // Before the first WindowGeomChange, assume the Window design size (1180) so desktop
        // does not boot into the mobile chrome (missing sidebar).
        const DESIGN_DESKTOP_W: f64 = 1180.0;
        const SPLIT_BREAKPOINT: f64 = 720.0;
        let window_w = if self.window_w >= 1.0 {
            self.window_w
        } else {
            DESIGN_DESKTOP_W
        };
        let split = window_w >= SPLIT_BREAKPOINT;
        if self.shell_split && !split {
            // A phone turned upright: the chat beside the list takes the whole screen.
            self.narrow_show_room = self.hub_tab == 0 && !self.open_peer.is_empty();
        }
        self.shell_split = split;

        let on_hub = self.session.is_some() && !self.ui_locked;
        let chats = self.hub_tab == 0;
        let room_open = !self.open_peer.is_empty()
            && chats
            && (split || self.narrow_show_room || self.only_chat);
        let only = self.only_chat;
        let show_rail = on_hub && split && !only;
        let show_bottom = on_hub && !split && !only && !(chats && self.narrow_show_room);
        let show_roster = chats && !only && (split || !self.narrow_show_room);
        let show_chat = chats && room_open;
        let form_w = form_width(window_w);
        let rail = crate::rail::width(window_w);
        let roster_w = if split && show_chat && show_roster {
            crate::pane_divider::list_width(window_w, rail, self.chosen_list_w)
        } else {
            0.0
        };
        self.list_w = roster_w;
        self.fit_sheet(cx);
        self.rail_w = rail;
        // Cheap fingerprint — geom spam / no-op tab presses must not repaint hub+identity.
        let sig = (window_w as u64)
            ^ ((self.hub_tab as u64) << 40)
            ^ ((on_hub as u64) << 44)
            ^ ((show_rail as u64) << 45)
            ^ ((show_bottom as u64) << 46)
            ^ ((show_roster as u64) << 47)
            ^ ((show_chat as u64) << 48)
            ^ ((self.narrow_show_room as u64) << 49)
            ^ ((self.ui_locked as u64) << 50)
            ^ ((self.cramped as u64) << 51)
            ^ ((only as u64) << 52)
            ^ ((self.writes_to_nobody() as u64) << 63)
            ^ ((form_w as u64) << 8)
            ^ ((rail as u64) << 20)
            ^ ((roster_w as u64) << 28)
            // Only a low window is laid out by its height.
            ^ (if self.low_window() { self.window_height as u64 + 1 } else { 0 }) << 53;
        if sig == self.shell_layout_sig {
            return;
        }
        self.shell_layout_sig = sig;

        self.ui.view(cx, ids!(identity_column)).set_walk(
            cx,
            Walk {
                width: Size::Fixed(form_w),
                height: Size::fit(),
                ..Default::default()
            },
        );
        // Contacts / Invite / Settings: readable column on desk (not full-bleed HubDest slabs).
        let hub_form_w = if split {
            (window_w - rail - 48.0).clamp(280.0, 520.0)
        } else {
            (window_w - 16.0).clamp(240.0, 520.0)
        };
        for col in [ids!(contacts_column), ids!(invite_column), ids!(settings_column)] {
            self.ui.view(cx, col).set_walk(
                cx,
                Walk {
                    width: Size::Fixed(hub_form_w),
                    height: Size::fill(),
                    ..Default::default()
                },
            );
        }

        self.ui.widget(cx, ids!(nav_rail)).set_visible(cx, show_rail);
        self.ui.widget(cx, ids!(rail_divider)).set_visible(cx, show_rail);
        self.ui.widget(cx, ids!(bottom_nav)).set_visible(cx, show_bottom && !self.cramped);
        self.ui.widget(cx, ids!(roster_col)).set_visible(cx, show_roster);
        self.ui.widget(cx, ids!(chat_col)).set_visible(cx, show_chat);
        self.ui
            .widget(cx, ids!(chat_divider))
            .set_visible(cx, show_chat && show_roster);
        if !show_chat {
            self.release_composer_key_focus(cx);
        }
        self.ui.widget(cx, ids!(chat_back_button)).set_visible(cx, show_chat && !split && !only);
        let chat_w = if show_rail { window_w - rail - roster_w } else { window_w };
        self.show_chat_bar(cx, chat_w);
        // Flutter puts Lock in the list AppBar on narrow; the side rail owns it on wide.
        self.ui
            .widget(cx, ids!(hub_lock_button))
            .set_visible(cx, on_hub && !show_rail);

        let list_w = if roster_w > 0.0 { roster_w } else if show_rail { window_w - rail } else { window_w };
        self.fit_window_height(cx, list_w, show_rail);
        if show_rail {
            // Never use a skinny icon-only rail: peer labels ("Contacts", "Settings")
            // must fit with padding + nav marks. Wide windows get a roomier rail.
            self.ui.view(cx, ids!(nav_rail)).set_walk(
                cx,
                Walk {
                    width: Size::Fixed(rail),
                    height: Size::fill(),
                    ..Default::default()
                },
            );
            self.fit_rail_words(cx);
        }
        if show_roster {
            let width = if roster_w > 0.0 {
                Size::Fixed(roster_w)
            } else {
                Size::fill()
            };
            self.ui.view(cx, ids!(roster_col)).set_walk(
                cx,
                Walk {
                    width,
                    height: Size::fill(),
                    ..Default::default()
                },
            );
        }
        if show_chat {
            self.ui.view(cx, ids!(chat_col)).set_walk(
                cx,
                Walk {
                    width: Size::fill(),
                    height: Size::fill(),
                    ..Default::default()
                },
            );
        }
        if on_hub && !chats {
            let pane = match self.hub_tab {
                1 => ids!(contacts_pane),
                2 => ids!(invite_pane),
                _ => ids!(settings_pane),
            };
            self.ui.view(cx, pane).set_walk(
                cx,
                Walk {
                    width: Size::fill(),
                    height: Size::fill(),
                    ..Default::default()
                },
            );
        }
        self.ui.widget(cx, ids!(sheet_view)).redraw(cx);
        if on_hub {
            self.ui.widget(cx, ids!(hub_view)).redraw(cx);
        } else {
            self.ui.widget(cx, ids!(identity_view)).redraw(cx);
        }
    }

    pub(crate) fn pull_password(&mut self, cx: &mut Cx) {
        let live = self.ui.text_input(cx, ids!(password_input)).text();
        let live = live.trim();
        if !live.is_empty() {
            self.password = live.to_string();
        }
        let secret = self.ui.text_input(cx, ids!(secret_input)).text();
        let secret = secret.trim();
        if !secret.is_empty() {
            self.secret = secret.to_string();
        }
        self.sync_algorithm(cx);
    }

    /// The line under the title of the unlock screen.
    pub(crate) fn show_identity_status(&mut self, cx: &mut Cx, text: &str) {
        script_eval!(cx, {
            mod.state.problem = ""
            mod.state.status = #(text.to_string())
            ui.identity_copy.render()
        });
        // Like `hint_label`: a line that is already there keeps its old words.
        self.ui.text_input(cx, ids!(status_label)).set_text(cx, text);
    }

    /// Something is wrong with what was typed: in red, unlike [`Self::show_identity_status`].
    pub(crate) fn show_identity_error(&mut self, cx: &mut Cx, text: &str) {
        self.show_identity_status(cx, "");
        script_eval!(cx, {
            mod.state.problem = #(text.to_string())
            ui.identity_copy.render()
        });
        self.ui.text_input(cx, ids!(problem_label)).set_text(cx, text);
        // The private key that is shown stays there.
        if !self.key_shown {
            self.push_identity_copy(cx);
        }
    }

    /// What comes next is another page, and begins at its top.
    pub(crate) fn scroll_unlock_to_top(&self, cx: &mut Cx) {
        self.ui.view(cx, ids!(unlock_scroll)).set_scroll_pos(cx, dvec2(0.0, 0.0));
    }

    /// Forget the typed password and private key, on screen and in memory.
    pub(crate) fn clear_unlock_fields(&mut self, cx: &mut Cx) {
        self.accounts.clear();
        self.other_account = false;
        self.old_is_back = false;
        self.confirm_block = false;
        self.scroll_unlock_to_top(cx);
        self.password.clear();
        self.secret.clear();
        self.ui.text_input(cx, ids!(password_input)).set_text(cx, "");
        self.ui.text_input(cx, ids!(again_input)).set_text(cx, "");
        self.ui.text_input(cx, ids!(secret_input)).set_text(cx, "");
    }

    pub(crate) fn sync_algorithm(&mut self, cx: &mut Cx) {
        let gen_val = script_eval!(cx, { mod.state.algo_gen });
        let algo_n = splash_f64(cx, gen_val);
        if algo_n == self.seen_algo || algo_n == 0.0 {
            return;
        }
        self.seen_algo = algo_n;
        let code_val = script_eval!(cx, { mod.state.algo });
        let code = splash_string(cx, code_val);
        if !code.is_empty() {
            self.algorithm = code;
        }
        // The chips set their own marks; the "Algorithm:" line is translated here.
        self.mark_algorithm(cx);
    }

    pub(crate) fn submit_unlock(&mut self, cx: &mut Cx) {
        load_env_once();
        self.pull_password(cx);
        // The Google copy can arrive while a new password is typed. That is not the copy's password,
        // so say what was found instead of trying it.
        if self.asks_new_password && self.has_copy_to_open() {
            self.reset_unlock_screen(cx);
            return;
        }
        let password = self.password.clone();
        if password.is_empty() {
            self.show_identity_error(cx, &i18n::tr("msg_app_password_required"));
            return;
        }
        let again = self.ui.text_input(cx, ids!(again_input)).text();
        if self.ui.widget(cx, ids!(again_row)).visible() && again.trim() != password {
            self.show_identity_error(cx, &i18n::tr("msg_passwords_do_not_match"));
            return;
        }
        if crate::bg_jobs::unlock_busy() {
            self.show_identity_status(cx, &i18n::tr("still_unlocking"));
            return;
        }
        let relock_only = self.ui_locked && self.session.is_some();
        // What the app copies names the algorithm too, whatever is chosen here.
        if let Some((secret, algorithm)) = host::read_key_text(&self.secret) {
            (self.secret, self.algorithm) = (secret.to_string(), algorithm.wire_id().to_string());
        }
        let key = self.key_file.clone().or_else(|| self.use_key.then(|| (self.secret.clone(), self.algorithm.clone())));
        self.show_identity_status(cx, &i18n::tr("unlocking"));
        // From a file or a key: nothing on this device keeps a copy of it yet.
        self.arrives = !self.account_here() && !matches!(self.copy_to_open(), Some(host::CopySource::Google));
        if !relock_only && let Some(copy) = self.copy_to_open() {
            crate::bg_jobs::start_open_copy(self.namespace.clone(), copy, password, key, self.left_account);
            return;
        }
        let opens_what_is_here = key.is_some() && self.account_here();
        let (secret, algorithm) = key.unwrap_or_else(|| (self.secret.clone(), self.algorithm.clone()));
        if !crate::bg_jobs::start_unlock(
            self.namespace.clone(),
            password,
            self.create_new && self.key_file.is_none(),
            algorithm,
            secret,
            relock_only,
            opens_what_is_here,
            self.left_account,
            self.other_account,
        ) {
            self.show_identity_status(cx, &i18n::tr("still_unlocking"));
        }
    }

    /// Take the private key off the screen when another screen comes or the app goes to the
    /// background. Showing it again needs the password again.
    pub(crate) fn hide_shown_key(&mut self, cx: &mut Cx) {
        if !std::mem::take(&mut self.key_shown) {
            return;
        }
        host::secret_shown(false);
        self.key_text.clear();
        if self.confirm_delete {
            self.reset_unlock_screen(cx);
            return;
        }
        // Another page has put its own text there already.
        if !self.page.is_empty() && self.page != "key" {
            return;
        }
        let body = if self.page == "key" { i18n::tr("key_body") } else { String::new() };
        self.paste.clear();
        self.ui.text_input(cx, ids!(paste_input)).set_text(cx, "");
        script_eval!(cx, {
            mod.state.sheet_body = #(body.clone())
            ui.sheet_copy.render()
        });
        self.sync_sheet_body_text(cx, &body);
        self.show_key_box(cx);
        self.ui.widget(cx, ids!(paste_row)).set_visible(cx, self.page == "key");
        self.show_sheet_button(cx, self.keyboard_free);
    }

    /// Empty the sheet fields when a page that takes passwords gives way to another one: the
    /// other pages use the same fields, and opening the page again must ask again.
    fn forget_typed_passwords(&mut self, cx: &mut Cx) {
        if self.password_page.is_empty() || self.password_page == self.page {
            return;
        }
        self.password_page.clear();
        self.empty_sheet_fields(cx);
    }

    pub(crate) fn empty_sheet_fields(&mut self, cx: &mut Cx) {
        self.paste.clear();
        self.add_pk.clear();
        self.add_alias.clear();
        for id in [ids!(paste_input), ids!(pk_input), ids!(alias_input), ids!(contact_name_input)] {
            self.ui.text_input(cx, id).set_text(cx, "");
        }
    }

    /// "Show private key" on the delete question: the key and its algorithm in place of the
    /// warning, to save them before the identity goes.
    pub(crate) fn show_key_before_delete(&mut self, cx: &mut Cx) {
        self.pull_password(cx);
        match host::reveal_secret(&self.namespace, self.password.trim()) {
            Ok(text) => {
                let text = i18n::shown(&text);
                self.show_identity_status(cx, "");
                script_eval!(cx, {
                    mod.state.hint = #(text.clone())
                    ui.identity_copy.render()
                });
                self.ui.text_input(cx, ids!(hint_label)).set_text(cx, &text);
                self.key_shown = true;
                host::secret_shown(true);
                self.key_text = text;
                self.ui.button(cx, ids!(unlock_button)).set_text(cx, &i18n::tr("key_save"));
            }
            Err(e) => {
                let e = clamp_ui_display_line(&i18n::shown_error(&e));
                self.show_identity_error(cx, &e);
            }
        }
    }

    /// Apply a finished unlock job from [`crate::bg_jobs`] (Signal / poll).
    pub(crate) fn apply_unlock_outcome(&mut self, cx: &mut Cx) {
        let Some(mut outcome) = crate::bg_jobs::take_unlock_result() else {
            return;
        };
        if matches!(&outcome, crate::bg_jobs::UnlockOutcome::RelockOk { .. }) {
            let pk = self
                .session
                .as_ref()
                .map(|s| s.public_key_hex.clone())
                .unwrap_or_default();
            crate::bg_jobs::patch_relock_pk(&mut outcome, pk);
        }
        self.keep_password_for_offer(&outcome);
        if matches!(outcome, crate::bg_jobs::UnlockOutcome::RelockOk { .. } | crate::bg_jobs::UnlockOutcome::Session { .. }) {
            host::password_change_told(&self.namespace);
        }
        match outcome {
            // Back to the one open chat was pressed before the password was checked.
            crate::bg_jobs::UnlockOutcome::RelockOk { .. } if !self.ui_locked => {}
            crate::bg_jobs::UnlockOutcome::RelockOk { public_key_hex } => {
                self.ui_locked = false;
                host::opened_by_person(&self.namespace);
                self.set_only_chat(false);
                self.use_key = false;
                self.key_file = None;
                self.confirm_delete = false;
                self.clear_unlock_fields(cx);
                if !self.offer_for_new_account(cx, true) {
                    self.show_hub(cx, &public_key_hex, "");
                    self.export_after_unlock(cx);
                }
            }
            crate::bg_jobs::UnlockOutcome::Session {
                session,
                creating,
                net_status,
            } => {
                self.use_key = false;
                self.key_file = None;
                self.confirm_delete = false;
                self.account_file = None;
                self.start_new = false;
                self.left_account = false;
                self.clear_unlock_fields(cx);
                self.configure_secret_field(cx, ids!(password_input), ids!(password_eye), true);
                self.configure_secret_field(cx, ids!(again_input), ids!(again_eye), true);
                self.configure_secret_field(cx, ids!(secret_input), ids!(secret_eye), true);
                let pk = session.public_key_hex.clone();
                if self.session.as_ref().is_some_and(|old| old.public_key_hex != pk) {
                    self.forget_account(cx);
                }
                self.session = Some(session);
                self.ui_locked = false;
                self.set_only_chat(false);
                host::opened_by_person(&self.namespace);
                self.drafts = host::drafts(&self.namespace);
                self.drafts_saved = self.drafts.clone();
                self.use_saved_language(cx);
                if std::mem::take(&mut self.arrives) || creating {
                    host::copies_offer(&self.namespace, true);
                }
                if self.offer_for_new_account(cx, true) {
                    self.offer_password.clear();
                    return;
                }
                self.show_hub(cx, &pk, &net_status);
                self.export_after_unlock(cx);
            }
            crate::bg_jobs::UnlockOutcome::Err(e) => {
                let e = crate::chat_helpers::clamp_ui_display_line(&i18n::shown_error(&e));
                self.show_identity_error(cx, &e);
            }
            crate::bg_jobs::UnlockOutcome::Choose(accounts) => {
                self.accounts = accounts;
                self.show_identity_status(cx, "");
                self.push_identity_copy(cx);
            }
            crate::bg_jobs::UnlockOutcome::Kept(net_status) => self.show_kept_account(cx, net_status),
            crate::bg_jobs::UnlockOutcome::NoFingerprint(no) => self.show_no_fingerprint(cx, no),
        }
    }

    /// An invitation link was opened while the app runs.
    pub(crate) fn open_new_link(&mut self, cx: &mut Cx) {
        let Some(link) = host::take_view_invite() else { return };
        if self.session.is_some() && !self.ui_locked && !self.only_chat {
            self.ask_to_join(cx, &link);
        } else {
            self.pending_invite = link;
        }
    }

    /// Deep-link / argv invite waiting since before unlock.
    pub(crate) fn take_pending_invite_raw(&mut self) -> Option<String> {
        // Taken in any case: a link opened since then replaces it.
        let installed_from = host::take_install_invite();
        let raw = std::mem::take(&mut self.pending_invite);
        let raw = raw.trim();
        if raw.is_empty() {
            return installed_from;
        }
        Some(raw.to_string())
    }

    /// Apply a finished invite join from [`crate::bg_jobs`].
    pub(crate) fn apply_invite_join_result(
        &mut self,
        cx: &mut Cx,
        result: Result<String, String>,
        invite_raw: Option<&str>,
    ) {
        match result {
            Ok(pk) => {
                self.roster_ver = u64::MAX;
                if self.page == "join" {
                    self.close_sheet(cx);
                }
                if self.page == "scan" {
                    host::set_qr_scan_ui_active(false);
                    self.end_qr_scan_ui();
                    self.close_sheet(cx);
                }
                self.open_joined_peer_chat(cx, &pk);
                self.show_call_line(
                    cx,
                    crate::app_chat::join_accept_status_line(&pk),
                );
            }
            Err(e) if e == "Scan stopped" => {}
            Err(e) => self.surface_invite_join_error(cx, e, invite_raw),
        }
    }

    /// An invitation link opened from outside the app. Any web page or app can open one, and a
    /// contact may see this device's address in a call, so nobody is added before **Join**.
    pub(crate) fn ask_to_join(&mut self, cx: &mut Cx, invite: &str) {
        let body = match host::invite_preview(invite) {
            Ok((wire, _)) if host::is_own_key(&wire) => i18n::shown_error(host::OWN_INVITATION),
            Ok((wire, Some(name))) => format!("{name}\n{}", short_key(&wire)),
            Ok((wire, None)) => short_key(&wire),
            Err(e) => i18n::shown_error(&e),
        };
        self.show_join_sheet(cx, "join_someone", body, Some(invite));
    }

    /// Join failures while the chat column is hidden → Join sheet; otherwise chat strip.
    pub(crate) fn surface_invite_join_error(
        &mut self,
        cx: &mut Cx,
        err: String,
        invite: Option<&str>,
    ) {
        if invite_join_error_targets_chat(&self.open_peer, &self.page, self.ui_locked) {
            self.show_chat_error(cx, err);
            return;
        }
        let body = crate::chat_helpers::clamp_ui_display_line(&i18n::shown_error(&err));
        self.show_join_sheet(cx, "paste", body, invite);
    }

    fn show_join_sheet(&mut self, cx: &mut Cx, title: &str, body: String, invite: Option<&str>) {
        let lang = self.lang.clone();
        self.show_sheet(
            cx,
            "join",
            &i18n::phrase(&lang, title),
            body.clone(),
            &i18n::phrase(&lang, "join_go"),
        );
        if let Some(text) = invite {
            self.paste = text.to_string();
            self.ui
                .text_input(cx, ids!(paste_input))
                .set_text(cx, text);
        }
        self.sync_sheet_body_text(cx, &body);
    }

    /// Tell the engine which room is read, for read receipts and the unread count. A locked app
    /// reads none.
    pub(crate) fn show_hub(&mut self, cx: &mut Cx, public_key_hex: &str, status: &str) {
        // With only one chat open the invitation waits for the password.
        let pending_invite = if self.only_chat { None } else { self.take_pending_invite_raw() };
        let status = crate::chat_helpers::clamp_ui_display_line(&i18n::shown(status));
        let self_line = i18n::trf("you_key", &[("key", &short_key(public_key_hex))]);
        let roster = host::list_roster(&self.namespace).unwrap_or_else(|_| {
            // First hub paint after unlock — keep empty until poll can list contacts.
            Vec::new()
        });
        script_eval!(cx, {
            mod.state.screen = "hub"
            mod.state.status = #(status)
            mod.state.self_line = #(self_line)
            mod.state.transcript = ""
            mod.state.roster = []
            true
        });
        self.push_roster_rows(cx, roster);
        self.chosen_list_w = host::chat_list_width(&self.namespace);
        script_eval!(cx, {
            ui.roster_list.render()
            ui.chat_log.render()
        });
        self.push_settings_pane(cx);
        self.apply_language(cx);
        self.hub_tab = 0;
        crate::bg_jobs::look_for_update();
        self.narrow_show_room = self.only_chat;
        self.sync_only_chat(cx);
        self.hub_history.reset(self.hub_snapshot());
        self.set_screen(cx, "hub");
        self.paint_nav_tabs(cx);
        self.apply_shell_layout(cx);
        // Only a chat that was open before a lock is open here.
        self.refresh_transcript(cx);
        if let Some(raw) = pending_invite {
            // First, or it would close the question about the invitation.
            self.open_tapped_chat(cx);
            self.ask_to_join(cx, &raw);
        }
        self.read_open_chat_again(cx);
        self.asking_notices = host::ask_for_notices();
        self.look_at_permissions = !self.asking_notices;
    }

    /// A window that opens while the account is open: Android closed the last one, or the person
    /// swiped it away, and the app went on. It is as open or as locked as the last one was; a call
    /// that is on shows over its password screen.
    pub(crate) fn join_running_session(&mut self) {
        self.session = host::running_session(&self.namespace);
        self.ui_locked = self.session.is_some() && host::new_window_is_locked(&self.namespace);
        // The last window may have left with a chat open; nobody reads it now.
        self.close_room_of_window_before();
        if self.session.is_some() {
            self.drafts = host::drafts(&self.namespace);
            self.drafts_saved = self.drafts.clone();
        }
    }

    /// The page after an account is made or arrives: how to get it back. It comes again when the app
    /// was closed on it. `owner`: somebody has just opened the app with the password or the like.
    fn offer_for_new_account(&mut self, cx: &mut Cx, owner: bool) -> bool {
        let due = host::copies_offer_due(&self.namespace);
        if due {
            self.must_choose_copies = true;
            self.owner_here = owner;
            self.open_page(cx, "copies");
        }
        due
    }

    /// The first screen of a window that joined an open account.
    pub(crate) fn show_joined_session(&mut self, cx: &mut Cx) {
        if self.ui_locked {
            #[cfg(target_os = "android")]
            {
                self.forget_page_of_window_before();
                *android_pick::offer_left() = None;
            }
            return;
        }
        if let Some(key) = self.session.as_ref().map(|s| s.public_key_hex.clone()) {
            if self.offer_for_new_account(cx, false) {
                #[cfg(target_os = "android")]
                self.go_on_with_offer(cx);
            } else {
                self.show_hub(cx, &key, "");
                #[cfg(target_os = "android")]
                self.show_page_of_window_before(cx);
            }
        }
    }

    /// Lock: only the password screen may show until the password, key or fingerprint opens it
    /// (see [`Self::hold_lock`]), and what was readable leaves the screens' memory. The session
    /// stays, because messages and calls keep coming in.
    pub(crate) fn submit_lock(&mut self, cx: &mut Cx) {
        self.end_live();
        self.ui_locked = true;
        host::hold_lock(&self.namespace);
        self.offer_password.clear();
        // An offer that was open comes again after the password.
        self.must_choose_copies = false;
        self.owner_here = false;
        self.key_file_due = false;
        #[cfg(target_os = "android")]
        {
            drop(android_pick::take_to_save());
            *android_pick::offer_left() = None;
        }
        self.ask_fingerprint = true;
        self.forget_messages(cx);
        self.use_key = false;
        self.key_file = None;
        self.forgot = false;
        self.confirm_delete = false;
        host::remove_opened_copies();
        host::stop_voice_play();
        self.clear_unlock_fields(cx);
        self.release_composer_key_focus(cx);
        self.sync_open_room(cx);
        self.forget_voice_notes(cx);
        if self.page == "scan" {
            self.end_qr_scan_ui();
        }
        self.page.clear();
        self.set_chat_menu_open(cx, false);
        self.wipe_screens(cx);
        self.show_identity_status(cx, &i18n::tr("locked_hint"));
        self.push_identity_copy(cx);
        self.set_screen(cx, "identity");
    }

    /// Take chats, contacts and sheet texts out of the hidden screens. Unlocking loads them again.
    fn wipe_screens(&mut self, cx: &mut Cx) {
        self.clear_chat_notice();
        self.chat_rev = 0;
        self.chat_lines_peer.clear();
        self.chat_lines_len = 0;
        self.roster_ver = u64::MAX;
        self.roster_rows.clear();
        self.show_chat_title(cx);
        self.paste.clear();
        self.add_pk.clear();
        self.add_alias.clear();
        self.shared_name = None;
        self.contact_rows = None;
        self.forget_category_chips(cx);
        self.lists = Default::default();
        self.contacts_file = Default::default();
        self.search.clear();
        self.forget_search();
        script_eval!(cx, {
            mod.state.roster = []
            mod.state.lines = []
            mod.state.transcript = ""
            mod.state.sheet_title = ""
            mod.state.sheet_body = ""
            mod.state.people = []
            mod.state.contacts = []
            ui.contacts_list.render()
            ui.roster_list.render()
            ui.chat_log.render()
            ui.sheet_copy.render()
        });
        for id in [
            ids!(sheet_title),
            ids!(sheet_body),
            ids!(paste_input),
            ids!(pk_input),
            ids!(alias_input),
            ids!(contact_name_input),
            ids!(search_input),
            ids!(people_search),
            ids!(contact_hide_address_warning_lbl),
        ] {
            self.ui.text_input(cx, id).set_text(cx, "");
        }
    }

    /// Runs after every event. Whatever happened (a link, a finished job, a key, a call that
    /// ended), a locked app shows the password screen, or a call over it, and nothing else. With
    /// "Show only this chat" it is that chat instead of the password screen.
    pub(crate) fn hold_lock(&mut self, cx: &mut Cx) {
        let (never, own): (&[&[LiveId]], _) = if self.ui_locked {
            (&[ids!(hub_view), ids!(sheet_view)], "identity")
        } else if self.only_chat {
            (&[ids!(sheet_view)], "hub")
        } else {
            return;
        };
        if never.iter().any(|id| self.ui.widget(cx, id).visible()) {
            if !self.ui_locked {
                self.page.clear();
            }
            let screen = if self.call_covers_app() { "call" } else { own };
            self.set_screen(cx, screen);
        }
    }

    pub(crate) fn submit_logout(&mut self, cx: &mut Cx) {
        let _ = host::end_call();
        self.call_open = false;
        self.painted_call_strip = None;
        if self.page == "scan" {
            self.end_qr_scan_ui();
        }
        self.page.clear();
        self.end_live();
        self.save_drafts(cx);
        host::log_out(&self.namespace);
        self.session = None;
        self.ui_locked = false;
        self.forget_account(cx);
        self.offer_password.clear();
        self.pending_invite.clear();
        script_eval!(cx, {
            mod.state.screen = "identity"
        });
        self.show_identity_status(cx, "");
        self.page.clear();
        self.push_identity_copy(cx);
        self.set_screen(cx, "identity");
    }

    /// Nothing of the account that was open may show in the next one: its open chat, what was typed
    /// there, its people. For every way out of an account except the lock, which comes back to it.
    pub(crate) fn forget_account(&mut self, cx: &mut Cx) {
        self.forget_messages(cx);
        self.set_only_chat(false);
        self.forget_voice_notes(cx);
        self.set_open_peer(cx, String::new());
        self.composer.clear();
        self.drafts.clear();
        self.drafts_saved.clear();
        self.filter = Default::default();
        self.contact_rows = None;
        self.categories.contacts = None;
        self.forget_category_chips(cx);
        self.search.clear();
        self.forget_search();
        self.ui.text_input(cx, ids!(composer)).set_text(cx, "");
        self.password.clear();
        self.delivery_hint.clear();
        self.clear_chat_notice();
        self.chat_rev = 0;
        self.chat_lines_peer.clear();
        self.chat_lines_len = 0;
        self.roster_ver = u64::MAX;
        self.seen_open_gen = 0.0;
        script_eval!(cx, {
            mod.state.roster = []
            mod.state.selected_pk = ""
            mod.state.open_gen = 0
        });
    }

    /// Splash `text:` on read-only TextInput often skips relayout until resize.
    /// After `sheet_copy.render()`, push through `set_text` and redraw.
    pub(crate) fn sync_sheet_copy_text(&mut self, cx: &mut Cx, title: &str, body: &str) {
        let title = i18n::shown(title);
        self.ui.text_input(cx, ids!(sheet_title)).set_text(cx, &title);
        self.sync_sheet_body_text(cx, body);
    }

    pub(crate) fn sync_sheet_body_text(&mut self, cx: &mut Cx, body: &str) {
        let body = crate::chat_helpers::clamp_ui_display_line(&i18n::shown(body));
        self.ui.text_input(cx, ids!(sheet_body)).set_text(cx, &body);
        self.ui.widget(cx, ids!(sheet_body)).redraw(cx);
        self.ui.widget(cx, ids!(sheet_copy)).redraw(cx);
        self.ui.widget(cx, ids!(sheet_scroll)).redraw(cx);
        self.ui.widget(cx, ids!(sheet_view)).redraw(cx);
    }

    /// For a page that has just opened: it still draws its own words, from the state.
    pub(crate) fn say_on_new_page(&mut self, cx: &mut Cx, text: &str) {
        script_eval!(cx, {
            mod.state.sheet_body = #(text.to_string())
            ui.sheet_copy.render()
        });
        self.sync_sheet_body_text(cx, text);
    }

    /// Pages share one scroller: a short page after a long, scrolled one would look empty.
    pub(crate) fn start_sheet_page(&mut self, cx: &mut Cx, page: &str) {
        if self.page != page {
            self.ui.view(cx, ids!(sheet_scroll)).set_scroll_pos(cx, dvec2(0.0, 0.0));
            // Words marked on the last page would mark words of this one.
            for text in [ids!(sheet_title), ids!(sheet_body)] {
                self.ui.text_input(cx, text).set_selection(cx, Default::default());
            }
            self.lists.people = Default::default();
            // They share their fields too: "Paste invitation link" must not open with the own link
            // that "Show QR invitation" left there.
            self.empty_sheet_fields(cx);
        }
        self.page = page.to_string();
        self.fit_sheet(cx);
        // Here and not in show_sheet: the language page opens without that, and must not keep the
        // buttons of the fingerprint offer.
        for id in [ids!(keep_password_button), ids!(ask_here_button)] {
            self.ui.widget(cx, id).set_visible(cx, page == crate::app_fingerprint::PAGE);
        }
        self.ui.widget(cx, ids!(copies_none_button)).set_visible(cx, false);
    }

    pub(crate) fn show_sheet(&mut self, cx: &mut Cx, page: &str, title: &str, body: String, action: &str) {
        if self.shows_only_chat() {
            return;
        }
        if !self.history_suppress {
            // Pin hub/room under this sheet before page changes.
            self.hub_history.replace_top(self.hub_snapshot());
        }
        if self.page == "scan" && page != "scan" {
            self.end_qr_scan_ui();
        }
        self.start_sheet_page(cx, page);
        if page == "scan" {
            host::set_qr_scan_ui_active(true);
        }
        let title = i18n::shown(title);
        let body = i18n::shown(&body);
        let action = action.to_string();
        let stop = action.clone();
        let show_invite = crate::app_invite::is_page(page);
        let show_paste = matches!(
            page,
            "join" | "key" | "password" | "invite" | "biometric" | crate::app_contacts_file::OPEN | crate::app_account_block::PAGE
        );
        // Nothing is left to type once the account is blocked.
        let show_paste = show_paste && !(page == crate::app_account_block::PAGE && host::own_account_block(&self.namespace).is_some());
        let show_pk = matches!(page, "password" | crate::app_contacts_file::LOCK);
        let show_alias = matches!(page, "about" | "password" | "rename" | crate::app_contacts_file::LOCK | crate::app_categories::NAME);
        let [paste_secret, pk_secret, _] = secret_fields(page);
        let title_sync = title.clone();
        let body_sync = body.clone();
        script_eval!(cx, {
            mod.state.sheet_title = #(title)
            mod.state.sheet_body = #(body)
            mod.state.languages = []
            mod.state.asks = []
            mod.state.sounds = []
            mod.state.people = []
            mod.state.people_action = ""
            ui.sheet_action.set_text(#(action))
            ui.sheet_stop.set_text(#(stop))
            ui.status_row.set_visible(false)
            ui.invite_box.set_visible(#(show_invite))
            ui.paste_row.set_visible(#(show_paste))
            ui.pk_row.set_visible(#(show_pk))
            ui.alias_row.set_visible(#(show_alias))
            ui.sheet_copy.render()
        });
        self.sync_sheet_copy_text(cx, &title_sync, &body_sync);
        self.show_copies_box(cx, page);
        self.show_write_box(cx, page);
        self.show_key_box(cx);
        self.show_forgot_here(cx, page);
        self.show_sheet_button(cx, self.keyboard_free);
        self.ui.widget(cx, ids!(status_row)).set_visible(cx, false);
        self.ui.widget(cx, ids!(invite_box)).set_visible(cx, show_invite);
        // Here or beside the page.
        self.fit_sheet(cx);
        self.ui.widget(cx, ids!(paste_row)).set_visible(cx, show_paste);
        self.ui.widget(cx, ids!(pk_row)).set_visible(cx, show_pk);
        self.ui.widget(cx, ids!(alias_row)).set_visible(cx, show_alias);
        let list = page == crate::app_forward::PAGE || crate::app_categories::is_list(page);
        self.ui.widget(cx, ids!(people_search_row)).set_visible(cx, list);
        self.ui.widget(cx, ids!(people_title)).set_visible(cx, list);
        self.show_list_field_hint(cx, page);
        self.ui.widget(cx, ids!(category_box)).set_visible(cx, page == crate::app_categories::ONE);
        self.mask_page_fields(cx);
        if paste_secret {
            self.ui
                .text_input(cx, ids!(paste_input))
                .set_empty_text(cx, i18n::tr("current_password"));
        } else if page == "join" || page == "invite" {
            self.ui
                .text_input(cx, ids!(paste_input))
                .set_empty_text(cx, i18n::tr("invitation_link"));
        }
        if pk_secret {
            self.ui
                .text_input(cx, ids!(pk_input))
                .set_empty_text(cx, i18n::tr("new_password"));
            self.ui
                .text_input(cx, ids!(alias_input))
                .set_empty_text(cx, i18n::tr("confirm_new_password"));
        } else {
            if show_pk {
                self.ui
                    .text_input(cx, ids!(pk_input))
                    .set_empty_text(cx, i18n::tr("display_name"));
            }
            if show_alias && page != "about" {
                self.ui
                    .text_input(cx, ids!(alias_input))
                    .set_empty_text(cx, i18n::tr("display_name"));
            } else if show_alias {
                self.ui
                    .text_input(cx, ids!(alias_input))
                    .set_empty_text(cx, i18n::tr("custom_status"));
            }
        }
        self.set_screen(cx, "sheet");
        if paste_secret || pk_secret {
            self.password_page = page.to_string();
        }
        self.record_hub_nav();
    }

    /// The fields of the open page, each as a password or as ordinary text.
    fn mask_page_fields(&mut self, cx: &mut Cx) {
        let [paste, pk, alias] = secret_fields(&self.page);
        self.configure_secret_field(cx, ids!(paste_input), ids!(paste_eye), paste);
        self.configure_secret_field(cx, ids!(pk_input), ids!(pk_eye), pk);
        self.configure_secret_field(cx, ids!(alias_input), ids!(alias_eye), alias);
    }

    /// Makepad applies the screens anew when the device turns, and with them what they say about
    /// each field.
    pub(crate) fn mask_fields_again(&mut self, cx: &mut Cx) {
        self.configure_secret_field(cx, ids!(password_input), ids!(password_eye), true);
        self.configure_secret_field(cx, ids!(again_input), ids!(again_eye), true);
        self.configure_secret_field(cx, ids!(secret_input), ids!(secret_eye), true);
        self.mask_page_fields(cx);
    }

    /// Switches keep their choice when the screens are set anew, but are drawn as off.
    pub(crate) fn show_switches_again(&self, cx: &mut Cx) {
        for id in [
            ids!(hide_address_switch),
            ids!(call_voice_switch),
            ids!(update_switch),
            ids!(contact_hide_address_switch),
            ids!(google_switch),
            ids!(file_switch),
            ids!(key_switch),
            ids!(messages_switch),
            ids!(invite_name_switch),
            ids!(write_log_switch),
        ] {
            let switch = self.ui.check_box(cx, id);
            let on = switch.active(cx);
            switch.set_active(cx, on, Animate::No);
        }
    }

    /// Mask a field and show a Show/Hide control, or clear masking for ordinary text.
    pub(crate) fn configure_secret_field(
        &mut self,
        cx: &mut Cx,
        input: &[LiveId],
        eye: &[LiveId],
        secret: bool,
    ) {
        let field = self.ui.text_input(cx, input);
        field.set_is_password(cx, secret);
        self.ui.widget(cx, eye).set_visible(cx, secret);
        if secret {
            self.ui.button(cx, eye).set_text(cx, SHOW_SIGN);
        }
    }

    pub(crate) fn toggle_secret_field(&mut self, cx: &mut Cx, input: &[LiveId], eye: &[LiveId]) {
        let field = self.ui.text_input(cx, input);
        field.toggle_is_password(cx);
        // A sign, not a word: "Show" is so long in some languages that it left no room for the field.
        let sign = if field.is_password() { SHOW_SIGN } else { HIDE_SIGN };
        self.ui.button(cx, eye).set_text(cx, sign);
    }

    pub(crate) fn open_page(&mut self, cx: &mut Cx, page: &str) {
        if self.shows_only_chat() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let lang = self.lang.clone();
        match page {
            crate::app_invite::PAGE => self.open_invite_page(cx),
            crate::app_invite::CONTACT_PAGE => self.open_share_contact(cx),
            crate::app_contact::KEY_PAGE => self.show_contact_key(cx),
            "join" => self.show_sheet(
                cx,
                page,
                &i18n::phrase(&lang, "paste"),
                i18n::phrase(&lang, "paste_body"),
                &i18n::phrase(&lang, "join_go"),
            ),
            "scan" => {
                self.show_sheet(
                    cx,
                    page,
                    &i18n::phrase(&lang, "scan_qr"),
                    i18n::tr("msg_point_camera"),
                    &i18n::tr("scan_again"),
                );
                if let Some(png) = scan_placeholder_png() {
                    for picture in [ids!(scan_preview), ids!(scan_preview_beside)] {
                        let _ = self.ui.image(cx, picture).load_png_from_data(cx, &png);
                    }
                }
                let started = self.start_qr_scan();
                self.show_scan(cx, started);
            }
            "blocked" => self.show_blocked(cx),
            page if crate::app_categories::is_page(page) => self.open_category_page(cx, page),
            "delivery" => {
                // The number of waiting messages comes a moment later: `take_job_results`.
                crate::bg_jobs::start_delivery_state(self.namespace.clone());
                let body = self.own_block_text().unwrap_or_else(|| delivery_text(host::delivery_connected(), None));
                self.show_sheet(cx, page, &i18n::tr("delivery_short"), body, &i18n::tr("refresh"));
            }
            "log" => {
                self.show_sheet(cx, page, &i18n::phrase(&lang, "log"), host::app_log_text(), &i18n::phrase(&lang, "refresh"));
            }
            page if crate::app_write::is_page(page) => self.show_write_sheet(cx, page),
            "rename" | "remove_contact" | "block" => self.show_contact_sheet(cx, page),
            "log_out" => {
                let log_out = i18n::tr("log_out");
                self.show_sheet(cx, page, &log_out, i18n::tr("log_out_body"), &log_out);
            }
            "old_ask" | "old_send" => self.show_old_messages_sheet(cx, page),
            crate::app_account_block::PAGE => self.show_account_block(cx),
            "key" => self.show_sheet(
                cx,
                page,
                &i18n::phrase(&lang, "key"),
                i18n::phrase(&lang, "key_body"),
                &i18n::phrase(&lang, "show_key"),
            ),
            "copies" | "copies_kept" => self.open_copies_page(cx, page),
            page if crate::app_sounds::of_page(page).is_some() => self.show_sounds(cx, page),
            page if page.starts_with("contacts_") => self.open_contacts_file_page(cx, page),
            "background" => self.show_background_sheet(cx),
            crate::app_help::OFF_PAGE => self.show_off_sheet(cx),
            "allow" => self.show_allow_sheet(cx),
            "password" => self.show_sheet(
                cx,
                page,
                &i18n::phrase(&lang, "password"),
                format!(
                    "{}\n\n{}",
                    i18n::phrase(&lang, "password_body"),
                    i18n::phrase(&lang, "msg_password_advice")
                ),
                &i18n::phrase(&lang, "change"),
            ),
            "biometric" => self.show_sheet(
                cx,
                page,
                &i18n::tr("unlock_with_biometrics"),
                i18n::tr("biometric_body"),
                &i18n::tr("enable"),
            ),
            crate::app_fingerprint::PAGE => self.show_fingerprint_offer(cx),
            crate::app_ask_password::PAGE => self.show_ask_password(cx),
            "about" => {
                let status = host::availability_status();
                let status_line = if status.is_empty() {
                    i18n::phrase(&lang, "no_status")
                } else {
                    status.clone()
                };
                let body = format!(
                    "GhalBol\n{}\n\n{}\n\n{}",
                    i18n::phrase(&lang, "about_body"),
                    i18n::trf("you_key", &[("key", &short_key(&session.public_key_hex))]),
                    status_line
                );
                self.show_sheet(cx, page, &i18n::phrase(&lang, "about"), body, &i18n::phrase(&lang, "save_status"));
                self.add_alias = status;
                let custom = self.add_alias.clone();
                script_eval!(cx, { ui.status_row.set_visible(true) ui.sheet_copy.render() });
                self.ui.widget(cx, ids!(status_row)).set_visible(cx, true);
                self.ui.text_input(cx, ids!(alias_input)).set_text(cx, &custom);
            }
            _ => {}
        }
    }

    pub(crate) fn clear_chat_notice(&mut self) {
        self.chat_notice.clear();
        self.chat_notice_error = false;
        self.chat_notice_until = None;
        self.painted_call_strip = None;
    }

    fn show_chat_notice(&mut self, cx: &mut Cx, msg: String, is_error: bool) {
        self.chat_notice = crate::chat_helpers::clamp_ui_display_line(&msg);
        self.chat_notice_error = is_error;
        self.chat_notice_until = Some(std::time::Instant::now() + notice_time(&self.chat_notice));
        // The same words again are a new notice.
        self.painted_notice.clear();
        self.paint_chat_notice(cx);
    }

    /// Show the notice, and take it away when its time is over.
    pub(crate) fn paint_chat_notice(&mut self, cx: &mut Cx) {
        if self.chat_notice_until.is_some_and(|until| until <= std::time::Instant::now()) {
            self.chat_notice.clear();
            self.chat_notice_until = None;
        }
        if self.painted_notice == self.chat_notice {
            return;
        }
        self.painted_notice = self.chat_notice.clone();
        // Notices are written in English; read them in the chosen language here, at the screen.
        let line = if self.chat_notice_error {
            i18n::shown_error(&self.chat_notice)
        } else {
            i18n::shown(&self.chat_notice)
        };
        let shown = !line.is_empty();
        let error = self.chat_notice_error;
        // Less the room beside the box and beside its words.
        let most = (self.ui.widget(cx, ids!(chat_area)).area().rect(cx).size.x - 56.0).max(200.0).floor();
        for id in [ids!(notice_lbl), ids!(error_lbl)] {
            let mut label = self.ui.widget(cx, id);
            script_apply_eval!(cx, label, { width: mod.prelude.widgets.Fit{max: mod.prelude.widgets.FitBound.Abs(#(most))} });
        }
        // A label ends where its last letter does, and some, as in Hindi, are drawn a little wider.
        let line = format!("{line}\u{a0}");
        self.ui.label(cx, ids!(notice_lbl)).set_text(cx, &line);
        self.ui.label(cx, ids!(error_lbl)).set_text(cx, &line);
        self.ui.widget(cx, ids!(notice_box)).set_visible(cx, shown && !error);
        self.ui.widget(cx, ids!(error_box)).set_visible(cx, shown && error);
        self.ui.view(cx, ids!(chat_area)).redraw(cx);
    }

    /// The password and private key fields are off screen: none keeps the keyboard, and the phone
    /// stops treating the app as one that shows a password.
    fn leave_secret_fields(&mut self, cx: &mut Cx) {
        for id in [
            ids!(password_input),
            ids!(again_input),
            ids!(secret_input),
            ids!(paste_input),
            ids!(pk_input),
            ids!(alias_input),
        ] {
            if cx.has_key_focus(self.ui.text_input(cx, id).area()) {
                cx.set_key_focus(Area::Empty);
            }
        }
        host::leave_secret_fields();
    }

    pub(crate) fn release_composer_key_focus(&mut self, cx: &mut Cx) {
        let composer = self.ui.text_input(cx, ids!(composer));
        if cx.has_key_focus(composer.area()) {
            Self::close_keyboard(cx);
        }
    }

    /// Leave whichever field has the cursor and take the soft keyboard down.
    pub(crate) fn close_keyboard(cx: &mut Cx) {
        cx.set_key_focus(Area::Empty);
        // A field on a screen that is hidden in the same step never hears that it lost the
        // focus, and would leave the keyboard up.
        cx.hide_text_ime();
    }

    /// The page behind the password page gets the whole screen at once: while the keyboard slides
    /// down, the title and the bottom bar would otherwise be missing.
    fn send_keyboard_away(&mut self, cx: &mut Cx) {
        if !self.keyboard_up {
            return;
        }
        Self::close_keyboard(cx);
        let time = cx.seconds_since_app_start();
        self.on_event(cx, &Event::VirtualKeyboard(VirtualKeyboardEvent::DidHide { time }));
        self.keyboard_leaving = true;
    }

    /// What Android still reports about a keyboard that `send_keyboard_away` sent away. As soon as
    /// a field has the cursor, the reports count again.
    pub(crate) fn keyboard_already_left(&mut self, cx: &Cx, event: &Event) -> bool {
        let Event::VirtualKeyboard(change) = event else {
            return false;
        };
        let ignore = self.keyboard_leaving && cx.has_key_focus(Area::Empty);
        let still_sliding = matches!(
            change,
            VirtualKeyboardEvent::DidShow { .. } | VirtualKeyboardEvent::WillShow { .. }
        );
        self.keyboard_leaving = ignore && still_sliding;
        ignore
    }

    /// Status line above the transcript / call chrome.
    /// Error notices beat the call banner so mute/dial failures stay visible on poll.
    /// The line above the transcript: the call, or else what the mailbox reports.
    pub(crate) fn paint_chat_status_line(&mut self, cx: &mut Cx, call: &str) {
        let line = if call.is_empty() { self.delivery_hint.clone() } else { call.to_string() };
        if self.painted_call_strip.as_deref() == Some(line.as_str()) {
            return;
        }
        self.painted_call_strip = Some(line.clone());
        // Both are written in English; read them in the chosen language here, at the screen.
        let line = i18n::shown(&line);
        script_eval!(cx, {
            mod.state.call_line = #(line)
            ui.chat_log.render()
        });
    }

    /// What came of something the person did (attach / QR picture / join results).
    pub(crate) fn show_call_line(&mut self, cx: &mut Cx, msg: String) {
        self.show_chat_notice(cx, msg, false);
    }

    pub(crate) fn show_chat_error(&mut self, cx: &mut Cx, msg: String) {
        self.show_chat_notice(cx, msg, true);
    }

    /// `sent` holds what to say when it went well (a key of the language packs).
    pub(crate) fn show_send_result(&mut self, cx: &mut Cx, sent: Result<&'static str, String>) {
        match sent {
            Ok(note) => {
                self.show_call_line(cx, i18n::tr(note));
                self.refresh_transcript(cx);
            }
            Err(e) => self.show_chat_error(cx, e),
        }
    }

    /// Decode an invite QR from a picture (desktop path or Android `content://` URI) and join.
    pub(crate) fn join_from_qr_picture(&mut self, cx: &mut Cx, picked: &str) {
        let ns = self.namespace.clone();
        if crate::bg_jobs::qr_join_busy() {
            self.show_chat_error(cx, i18n::tr("msg_join_in_progress"));
            return;
        }
        if !crate::bg_jobs::start_qr_picture_join(ns, picked.to_string()) {
            self.show_chat_error(cx, i18n::tr("msg_could_not_start_join"));
            return;
        }
        if self.page == "scan" {
            let joining = i18n::tr("joining");
            script_eval!(cx, {
                mod.state.sheet_body = #(joining.clone())
                ui.sheet_copy.render()
            });
            self.sync_sheet_body_text(cx, &joining);
        }
    }

    /// Open `page` in a window that Android made in place of the one that showed it. Back leads to
    /// Settings, as before.
    pub(crate) fn open_settings_page_again(&mut self, cx: &mut Cx, page: &str) {
        if self.page.is_empty() {
            self.set_hub_tab(cx, 3);
        }
        self.open_page(cx, page);
    }

    /// Android closed the window that asked where the file goes. This one saves it all the same, says
    /// which file it was, and goes on to the next one if there was another to save.
    #[cfg(target_os = "android")]
    fn save_for_window_before(&mut self, cx: &mut Cx, id: LiveId, uri: &str, bytes: &[u8]) {
        let account = id == android_pick::ACCOUNT_FILE;
        let saved = host::write_picked_file(uri, bytes).and_then(|()| {
            if account { host::note_account_file_saved(&self.namespace) } else { Ok(()) }
        });
        let key_next = account && android_pick::KEY_FILE_NEXT.swap(false, std::sync::atomic::Ordering::Relaxed);
        let (name, page) = match id {
            android_pick::ACCOUNT_FILE => ("copy_file", if key_next { "key" } else { "copies_kept" }),
            android_pick::CONTACTS_FILE => ("contacts_export", crate::app_contacts_file::EXPORT),
            _ => ("key_file", "key"),
        };
        let text = saved.map_or_else(
            |e| i18n::shown_error(&e),
            |()| format!("{}: {}", i18n::tr(name), i18n::tr("saved_prefix")),
        );
        if self.page != "copies" {
            self.open_settings_page_again(cx, page);
        }
        self.say_on_new_page(cx, &text);
    }

    #[cfg(target_os = "android")]
    pub(crate) fn on_android_pick(&mut self, cx: &mut Cx, answer: android_pick::Answer) {
        use android_pick::Answer;
        if let Answer::SaveTo(id, uri) = &answer {
            // The dialog's own name field leaves its keyboard over the app.
            Self::close_keyboard(cx);
            // The window that asked is still there, or has taken this over.
            *android_pick::offer_left() = None;
            // Whoever was away too long can't take a file along.
            self.lock_after_long_away(cx);
            let asked = std::mem::take(&mut self.asked_where);
            if *id != android_pick::SAVED_FILE {
                let bytes = android_pick::take_to_save();
                // A new window asks for the password only after **Lock** or a long time away.
                if bytes.is_empty() || asks_for_password(self.session.is_some(), self.ui_locked) {
                    host::remove_document(uri);
                } else if asked {
                    match *id {
                        android_pick::CONTACTS_FILE => self.write_contacts_file(cx, uri),
                        android_pick::KEY_FILE => self.write_key_file(cx, uri, &bytes),
                        _ => self.write_account_file(cx, uri, &bytes),
                    }
                } else {
                    self.save_for_window_before(cx, *id, uri, &bytes);
                }
                return;
            }
            if self.ui_locked || self.attachment_to_save.is_empty() {
                host::remove_document(uri);
                return;
            }
        }
        match &answer {
            Answer::Cancelled(id) if *id == android_pick::ATTACHMENT => *android_pick::files_for() = None,
            Answer::Cancelled(_) => {
                drop(android_pick::take_to_save());
                *android_pick::offer_left() = None;
            }
            Answer::Several(uris) => {
                if let Some(files) = android_pick::files_for().as_mut() {
                    files.picked = uris.clone();
                }
                if !asks_for_password(self.session.is_some(), self.ui_locked) {
                    self.take_picked_files(cx);
                }
                return;
            }
            _ => {}
        }
        // "Forgot password?" on the locked screen asks for the account file.
        let opens_account = matches!(&answer, Answer::Picked(id, _) if *id == android_pick::ACCOUNT_FILE);
        if self.ui_locked && (self.only_chat || !opens_account) {
            return;
        }
        match answer {
            Answer::Picked(id, uri) if id == android_pick::ACCOUNT_FILE => {
                self.use_account_file(cx, &uri);
            }
            Answer::SaveTo(_, uri) => self.save_file_to(cx, &uri),
            Answer::Picked(id, uri) if id == android_pick::CONTACTS_FILE => self.use_contacts_file(cx, &uri),
            Answer::Picked(id, uri) if id == android_pick::RINGTONE => {
                self.use_sound_file(cx, crate::app_sounds::RINGTONE, &uri);
            }
            Answer::Picked(id, uri) if id == android_pick::MESSAGE_SOUND => {
                self.use_sound_file(cx, crate::app_sounds::MESSAGE, &uri);
            }
            Answer::Picked(id, uri) if id == android_pick::QR_PICTURE => {
                self.join_from_qr_picture(cx, &uri);
            }
            _ => {}
        }
    }
}

/// The screen to show for `screen`: a locked app has only the password screen and the call, and
/// one that shows only one chat has that chat instead of the password screen.
fn screen_allowed(ui_locked: bool, only_chat: bool, screen: &str) -> &str {
    match screen {
        "call" => screen,
        _ if ui_locked => "identity",
        _ if only_chat => "hub",
        _ => screen,
    }
}

/// The window shows the password screen, or a call over it.
pub(crate) fn asks_for_password(session: bool, ui_locked: bool) -> bool {
    !session || ui_locked
}

/// True when a join error should use the chat status strip (room visible).
pub(crate) fn invite_join_error_targets_chat(
    open_peer: &str,
    page: &str,
    ui_locked: bool,
) -> bool {
    !open_peer.is_empty() && page.is_empty() && !ui_locked
}

/// How long a notice stays: long enough to read it.
fn notice_time(words: &str) -> std::time::Duration {
    std::time::Duration::from_millis(3000 + 60 * words.chars().count() as u64)
}

/// Which fields of a page hold a password: `paste_input`, `pk_input`, `alias_input`.
fn secret_fields(page: &str) -> [bool; 3] {
    let changes_it = page == "password";
    let chosen = changes_it || page == crate::app_contacts_file::LOCK;
    [changes_it || matches!(page, "key" | "biometric" | crate::app_contacts_file::OPEN | crate::app_account_block::PAGE), chosen, chosen]
}

#[cfg(test)]
mod chat_status_tests {
    use super::{asks_for_password, invite_join_error_targets_chat, notice_time, screen_allowed};

    /// `self.ui.widget(cx, ids!(name))` returns the first widget of that name. A second one stays
    /// without its words and its taps, and nothing else reports it.
    #[test]
    fn every_name_on_the_screens_is_used_once() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut on_screens = std::collections::BTreeMap::<String, usize>::new();
        let mut elsewhere = std::collections::BTreeSet::new();
        for file in std::fs::read_dir(src).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let screens = path.ends_with("splash_ui.rs");
            for line in std::fs::read_to_string(&path).unwrap().lines() {
                let code = line.split("//").next().unwrap_or_default();
                let mut parts: Vec<&str> = code.split(":=").collect();
                parts.pop();
                for part in parts {
                    let word = |c: char| c.is_alphanumeric() || c == '_';
                    let name = part.trim_end().rsplit(|c| !word(c)).next().unwrap_or_default();
                    if name.is_empty() {
                        continue;
                    }
                    if screens {
                        *on_screens.entry(name.to_string()).or_default() += 1;
                    } else {
                        elsewhere.insert(name.to_string());
                    }
                }
            }
        }
        assert!(on_screens.len() > 100, "the names were not found: {}", on_screens.len());
        let twice: Vec<_> = on_screens
            .iter()
            .filter(|(name, count)| **count > 1 || elsewhere.contains(*name))
            .map(|(name, _)| name)
            .collect();
        assert!(twice.is_empty(), "give each its own name: {twice:?}");
    }

    /// One that is missing is drawn as off in a new window, although it is on.
    #[test]
    fn every_switch_is_shown_again() {
        let source = include_str!("app_shell.rs").split("fn show_switches_again").nth(1).unwrap();
        let shown_again = source.split("] {").next().unwrap();
        let switches = include_str!("splash_ui.rs").lines().filter_map(|l| l.split_once(" := Switch{"));
        let missing: Vec<_> = switches.map(|(name, _)| name.trim()).filter(|n| !shown_again.contains(&format!("({n})"))).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn a_locked_app_has_only_the_password_screen_and_the_call() {
        for screen in ["hub", "sheet", "identity"] {
            assert_eq!(screen_allowed(true, false, screen), "identity");
            assert_eq!(screen_allowed(true, true, screen), "identity");
            assert_eq!(screen_allowed(false, false, screen), screen);
            assert_eq!(screen_allowed(false, true, screen), "hub");
        }
        assert_eq!(screen_allowed(true, false, "call"), "call");
        assert_eq!(screen_allowed(false, true, "call"), "call");
    }

    #[test]
    fn a_window_is_locked_until_it_was_unlocked_here() {
        assert!(asks_for_password(false, false), "a new window, or none");
        assert!(asks_for_password(true, true), "locked, or joined to an account that is open");
        assert!(!asks_for_password(true, false));
    }

    #[test]
    fn join_error_uses_chat_strip_only_with_open_room() {
        assert!(invite_join_error_targets_chat("aa", "", false));
        assert!(!invite_join_error_targets_chat("", "", false));
        assert!(!invite_join_error_targets_chat("aa", "join", false));
        assert!(!invite_join_error_targets_chat("aa", "", true));
    }

    #[test]
    fn a_longer_notice_stays_longer() {
        assert!(notice_time("Added").as_secs() < 4);
        assert!(notice_time(&"word ".repeat(20)).as_secs() >= 9);
    }
}
