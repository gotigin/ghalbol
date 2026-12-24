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

const STRIPS: [Strip; 3] = [
    Strip {
        path: &[ids!(hub_view), ids!(chats_pane), ids!(roster_col), ids!(roster_actions)],
        bar_band: 20.0,
    },
    Strip {
        path: &[ids!(hub_view), ids!(bottom_nav), ids!(bottom_nav_scroll)],
        bar_band: 4.0,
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
        let exists = host::keystore_exists(&self.namespace);
        // The private key opens the identity on this device when the password is forgotten.
        let by_key = exists && self.use_key;
        // Deleting asks first: the private key must be saved, or nothing opens again.
        let deleting = exists && self.confirm_delete;
        let primary = i18n::tr(if deleting {
            "nav_show_key"
        } else if exists {
            "unlock"
        } else if self.create_new {
            "create_identity"
        } else {
            "import_identity"
        });
        let hint = i18n::tr(if deleting {
            "delete_identity_warning"
        } else if exists && !by_key {
            "hint_unlock_long"
        } else if self.create_new && !by_key {
            "hint_create"
        } else {
            "hint_import_key"
        });
        let hint = if exists && !by_key {
            hint
        } else {
            format!("{hint}\n\n{}", i18n::tr("msg_password_advice"))
        };
        let mode = i18n::tr(if by_key || deleting {
            "back"
        } else if exists {
            "forgot_password"
        } else if self.create_new {
            "import_existing_key"
        } else {
            "create_new_identity"
        });
        let setup = !exists && !self.ui_locked;
        let show_delete = exists && !by_key;
        let show_mode = setup || exists;
        let show_algo = setup || by_key;
        let show_secret = by_key || (setup && !self.create_new);
        let password_hint = i18n::tr(if by_key { "new_password" } else { "password_hint" });
        #[cfg(target_os = "android")]
        let show_biometric =
            exists && !by_key && !deleting && host::biometric_unlock_available(&self.namespace) && !self.ui_locked;
        #[cfg(not(target_os = "android"))]
        let show_biometric = false;
        let algo_line = if show_algo {
            i18n::trf("msg_algorithm_line", &[("name", &self.algorithm)])
        } else {
            String::new()
        };
        script_eval!(cx, {
            mod.state.hint = #(hint.clone())
            mod.state.primary = #(primary.clone())
            mod.state.algo_line = #(algo_line)
            ui.unlock_button.set_text(#(primary))
            ui.mode_button.set_text(#(mode))
            ui.mode_button.set_visible(#(show_mode))
            ui.secret_row.set_visible(#(show_secret))
            ui.algo_row.set_visible(#(show_algo))
            ui.delete_button.set_visible(#(show_delete))
            ui.import_backup_button.set_visible(#(setup))
            ui.terms_row.set_visible(#(setup))
            ui.biometric_button.set_visible(#(show_biometric))
            ui.identity_copy.render()
        });
        // A read-only Selectable bound to state can skip relayout; push the words.
        self.ui.text_input(cx, ids!(hint_label)).set_text(cx, &hint);
        self.ui.widget(cx, ids!(mode_button)).set_visible(cx, show_mode);
        self.ui.widget(cx, ids!(secret_row)).set_visible(cx, show_secret);
        self.ui.widget(cx, ids!(algo_row)).set_visible(cx, show_algo);
        self.ui.widget(cx, ids!(delete_button)).set_visible(cx, show_delete);
        self.ui.widget(cx, ids!(import_backup_button)).set_visible(cx, setup);
        self.ui.widget(cx, ids!(terms_row)).set_visible(cx, setup);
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

    pub(crate) fn set_screen(&mut self, cx: &mut Cx, screen: &str) {
        let screen = screen_allowed(self.ui_locked, screen);
        self.hide_shown_key(cx);
        self.forget_typed_passwords(cx);
        self.close_photo(cx);
        self.close_message_menu(cx);
        self.ui.widget(cx, ids!(identity_view)).set_visible(cx, screen == "identity");
        self.ui.widget(cx, ids!(hub_view)).set_visible(cx, screen == "hub");
        self.ui.widget(cx, ids!(sheet_view)).set_visible(cx, screen == "sheet");
        // Any other screen opened during a call has the call as a small window over it.
        if screen != "call" && self.call_open {
            self.call.small = true;
        }
        self.show_call_layer(cx, screen == "call");
        if screen == "hub" {
            self.leave_secret_fields(cx);
            self.set_hub_tab(cx, self.hub_tab);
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
            self.narrow_show_room = false;
            if !self.shell_split {
                host::set_open_room(None);
            }
        } else if self.shell_split && !self.open_peer.is_empty() {
            self.enter_room(&self.open_peer);
        } else if !self.shell_split && self.narrow_show_room && !self.open_peer.is_empty() {
            self.enter_room(&self.open_peer);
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
        self.set_open_peer(cx, pk.clone());
        let title = if pk.is_empty() {
            "Select a chat".to_string()
        } else {
            // Roster display name when known (Flutter showed the alias, not the key).
            roster_title_for_key(&self.roster_rows, &pk).unwrap_or_else(|| short_key(&pk))
        };
        let pk_script = pk.clone();
        let title_script = title.clone();
        script_eval!(cx, {
            mod.state.selected_pk = #(pk_script)
            mod.state.selected_title = #(title_script)
            ui.chat_title_label.set_text(#(title))
        });
        // Apply tab first (may clear narrow_show_room), then restore room flag.
        self.set_hub_tab(cx, entry.hub_tab);
        self.narrow_show_room = entry.narrow_show_room;
        if entry.hub_tab == 0
            && !pk.is_empty()
            && (entry.narrow_show_room || self.shell_split)
        {
            self.enter_room(&pk);
            self.refresh_transcript(cx);
        } else {
            host::set_open_room(None);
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
        } else if want_page == "import_backup" {
            self.open_import_backup_sheet(cx);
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
        script_eval!(cx, {
            ui.sheet_view.set_visible(false)
            ui.call_view.set_visible(false)
            ui.hub_view.set_visible(#(show_hub))
            ui.identity_view.set_visible(#(!show_hub))
        });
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
                host::CallBackNav::None => {}
            }
        }
        if self.close_photo(cx) || self.close_message_menu(cx) || self.set_reply(cx, None) {
            clear_exit_back_arm();
            return true;
        }
        // First-time backup is required — back cannot leave until Save succeeds.
        if self.needs_backup {
            return true;
        }
        if self.use_key || self.confirm_delete {
            clear_exit_back_arm();
            self.close_unlock_question(cx);
            return true;
        }
        // Back never opens a locked app: there it only leaves the app.
        if !self.ui_locked && self.hub_history.can_go_back() {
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
        if self.call_covers_app() || self.ui_locked || self.needs_backup {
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
                let held = self.call_holds_pointer(cx, e.abs);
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
                            if self.call_holds_pointer(cx, t.abs) {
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
        self.confirm_delete = false;
        self.reset_unlock_screen(cx);
    }

    /// Show the password screen again for the current question, with nothing typed.
    pub(crate) fn reset_unlock_screen(&mut self, cx: &mut Cx) {
        self.clear_unlock_fields(cx);
        self.show_identity_status(cx, "");
        if let Some(algorithm) = host::stored_algorithm(&self.namespace) {
            self.algorithm = algorithm;
        }
        self.push_identity_copy(cx);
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
            self.narrow_show_room = false;
            host::set_open_room(None);
        }
        if !self.shell_split && split && !self.open_peer.is_empty() {
            self.enter_room(&self.open_peer);
        }
        self.shell_split = split;

        let on_hub = self.session.is_some() && !self.ui_locked;
        let chats = self.hub_tab == 0;
        let room_open = !self.open_peer.is_empty()
            && chats
            && (split || self.narrow_show_room);
        let show_rail = on_hub && split;
        let show_bottom = on_hub && !split && !(chats && self.narrow_show_room);
        let show_roster = chats && (split || !self.narrow_show_room);
        let show_chat = chats && room_open;
        let form_w = (window_w - 48.0).clamp(240.0, 360.0);
        let rail = if window_w >= 1100.0 { 220.0 } else { 176.0 };
        let roster_w = if split && show_chat {
            crate::pane_divider::list_width(window_w, rail, self.chosen_list_w)
        } else {
            0.0
        };
        self.list_w = roster_w;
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
            ^ ((form_w as u64) << 8)
            ^ ((rail as u64) << 20)
            ^ ((roster_w as u64) << 28);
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
        // Sheets (backup, invite QR, language, …) share the same ≤360 form width.
        self.ui.view(cx, ids!(sheet_column)).set_walk(
            cx,
            Walk {
                width: Size::Fixed(form_w),
                height: Size::fill(),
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
        self.ui.widget(cx, ids!(bottom_nav)).set_visible(cx, show_bottom);
        self.ui.widget(cx, ids!(roster_col)).set_visible(cx, show_roster);
        self.ui.widget(cx, ids!(chat_col)).set_visible(cx, show_chat);
        self.ui
            .widget(cx, ids!(chat_divider))
            .set_visible(cx, show_chat && show_roster);
        if !show_chat {
            self.release_composer_key_focus(cx);
        }
        self.ui.widget(cx, ids!(chat_back_button)).set_visible(cx, show_chat && !split);
        // Flutter puts Lock in the list AppBar on narrow; the side rail owns it on wide.
        self.ui
            .widget(cx, ids!(hub_lock_button))
            .set_visible(cx, on_hub && !show_rail);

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
            mod.state.status = #(text.to_string())
            ui.identity_copy.render()
        });
        // Like `hint_label`: a line that is already there keeps its old words.
        self.ui.text_input(cx, ids!(status_label)).set_text(cx, text);
    }

    /// Forget the typed password and private key, on screen and in memory.
    pub(crate) fn clear_unlock_fields(&mut self, cx: &mut Cx) {
        self.password.clear();
        self.secret.clear();
        self.ui.text_input(cx, ids!(password_input)).set_text(cx, "");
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

    pub(crate) fn submit_biometric_unlock(&mut self, cx: &mut Cx) {
        if crate::bg_jobs::unlock_busy() {
            self.show_identity_status(cx, &i18n::tr("still_unlocking"));
            return;
        }
        if !crate::bg_jobs::start_biometric_unlock(self.namespace.clone()) {
            self.show_identity_status(cx, &i18n::tr("still_unlocking"));
            return;
        }
        self.show_identity_status(cx, &i18n::tr("waiting_for_biometrics"));
    }

    pub(crate) fn submit_unlock(&mut self, cx: &mut Cx) {
        load_env_once();
        self.pull_password(cx);
        let password = self.password.clone();
        if password.is_empty() {
            self.show_identity_status(cx, &i18n::tr("msg_app_password_required"));
            return;
        }
        if crate::bg_jobs::unlock_busy() {
            self.show_identity_status(cx, &i18n::tr("still_unlocking"));
            return;
        }
        let relock_only = self.ui_locked && self.session.is_some();
        self.show_identity_status(cx, &i18n::tr("unlocking"));
        if !crate::bg_jobs::start_unlock(
            self.namespace.clone(),
            password,
            self.create_new,
            self.algorithm.clone(),
            self.secret.clone(),
            relock_only,
            self.use_key,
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
    }

    /// Empty the sheet fields when a page that takes passwords gives way to another one: the
    /// other pages use the same fields, and opening the page again must ask again.
    fn forget_typed_passwords(&mut self, cx: &mut Cx) {
        if self.password_page.is_empty() || self.password_page == self.page {
            return;
        }
        self.password_page.clear();
        self.paste.clear();
        self.add_pk.clear();
        self.add_alias.clear();
        for id in [ids!(paste_input), ids!(pk_input), ids!(alias_input)] {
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
            }
            Err(e) => {
                let e = clamp_ui_display_line(&i18n::shown_error(&e));
                self.show_identity_status(cx, &e);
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
        match outcome {
            crate::bg_jobs::UnlockOutcome::RelockOk { public_key_hex } => {
                self.ui_locked = false;
                self.use_key = false;
                self.confirm_delete = false;
                self.clear_unlock_fields(cx);
                self.show_hub(cx, &public_key_hex, "");
            }
            crate::bg_jobs::UnlockOutcome::Session {
                session,
                creating,
                net_status,
            } => {
                self.use_key = false;
                self.confirm_delete = false;
                self.clear_unlock_fields(cx);
                self.configure_secret_field(cx, ids!(password_input), ids!(password_eye), true);
                self.configure_secret_field(cx, ids!(secret_input), ids!(secret_eye), true);
                let pk = session.public_key_hex.clone();
                self.session = Some(session);
                if creating {
                    self.needs_backup = true;
                    self.show_sheet(
                        cx,
                        "backup",
                        &i18n::tr("save_backup"),
                        i18n::tr("save_backup_first_body"),
                        &i18n::tr("save"),
                    );
                    return;
                }
                self.show_hub(cx, &pk, &net_status);
            }
            crate::bg_jobs::UnlockOutcome::Err(e) => {
                let e = crate::chat_helpers::clamp_ui_display_line(&i18n::shown_error(&e));
                self.show_identity_status(cx, &e);
            }
        }
    }

    /// Deep-link / argv invite waiting since before unlock.
    pub(crate) fn take_pending_invite_raw(&mut self) -> Option<String> {
        let raw = std::mem::take(&mut self.pending_invite);
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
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
        if let Some(text) = invite {
            self.paste = text.to_string();
        }
        self.show_sheet(
            cx,
            "join",
            &i18n::phrase(&lang, title),
            body.clone(),
            &i18n::phrase(&lang, "join_go"),
        );
        if let Some(text) = invite {
            self.ui
                .text_input(cx, ids!(paste_input))
                .set_text(cx, text);
        }
        self.sync_sheet_body_text(cx, &body);
    }

    /// Tell the engine which room is read, for read receipts and the unread count. A locked app
    /// reads none.
    pub(crate) fn enter_room(&self, peer: &str) {
        if !self.ui_locked {
            host::set_open_room(Some(peer));
            host::clear_unread(&self.namespace, peer);
        }
    }

    fn reopen_read_gate_if_needed(&mut self) {
        if self.ui_locked
            || self.open_peer.is_empty()
            || !self.page.is_empty()
            || self.hub_tab != 0
            || !(self.shell_split || self.narrow_show_room)
        {
            return;
        }
        self.enter_room(&self.open_peer);
    }

    pub(crate) fn show_hub(&mut self, cx: &mut Cx, public_key_hex: &str, status: &str) {
        let pending_invite = self.take_pending_invite_raw();
        let status = crate::chat_helpers::clamp_ui_display_line(&i18n::shown(status));
        let self_line = i18n::trf("you_key", &[("key", &short_key(public_key_hex))]);
        let roster = host::list_roster(&self.namespace).unwrap_or_else(|_| {
            // First hub paint after unlock — keep empty until poll can list contacts.
            Vec::new()
        });
        // After a lock the same chat opens again.
        let select_chat = if self.open_peer.is_empty() {
            i18n::tr("select_a_chat")
        } else {
            roster
                .iter()
                .find(|r| peer_public_key_eq(&r.public_key_hex, &self.open_peer))
                .map_or_else(|| short_key(&self.open_peer), |r| r.title.clone())
        };
        let select_chat_label = select_chat.clone();
        script_eval!(cx, {
            mod.state.screen = "hub"
            mod.state.status = #(status)
            mod.state.self_line = #(self_line)
            mod.state.selected_title = #(select_chat)
            mod.state.transcript = ""
            mod.state.roster = []
            ui.identity_view.set_visible(false)
            ui.sheet_view.set_visible(false)
            ui.hub_view.set_visible(true)
            true
        });
        self.push_roster_rows(cx, roster);
        self.chosen_list_w = host::chat_list_width(&self.namespace);
        script_eval!(cx, {
            ui.roster_list.render()
            ui.chat_log.render()
            ui.chat_title_label.set_text(#(select_chat_label))
        });
        self.push_settings_pane(cx);
        self.apply_language(cx);
        self.hub_tab = 0;
        crate::bg_jobs::look_for_update();
        self.narrow_show_room = false;
        self.hub_history.reset(self.hub_snapshot());
        self.set_screen(cx, "hub");
        self.paint_nav_tabs(cx);
        self.apply_shell_layout(cx);
        // Only a chat that was open before a lock is open here.
        self.refresh_transcript(cx);
        if let Some(raw) = pending_invite {
            self.ask_to_join(cx, &raw);
        }
        self.reopen_read_gate_if_needed();
        host::ask_for_notices();
    }

    /// Lock: only the password screen may show until the password, key or fingerprint opens it
    /// (see [`Self::hold_lock`]), and what was readable leaves the screens' memory. The session
    /// stays, because messages and calls keep coming in.
    pub(crate) fn submit_lock(&mut self, cx: &mut Cx) {
        self.ui_locked = true;
        self.forget_messages(cx);
        self.use_key = false;
        self.confirm_delete = false;
        host::remove_opened_copies();
        host::stop_voice_play();
        self.clear_unlock_fields(cx);
        self.release_composer_key_focus(cx);
        host::set_open_room(None);
        if self.recording_ui || self.voice_hold_active || host::voice_note_recording() {
            self.voice_hold_active = false;
            let _ = host::voice_note_cancel();
            self.sync_recording_bar(cx);
        }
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
        self.paste.clear();
        self.add_pk.clear();
        self.add_alias.clear();
        self.search.clear();
        script_eval!(cx, {
            mod.state.roster = []
            mod.state.lines = []
            mod.state.transcript = ""
            mod.state.selected_title = ""
            mod.state.sheet_title = ""
            mod.state.sheet_body = ""
            ui.chat_title_label.set_text("")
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
            ids!(search_input),
            ids!(contact_hide_address_warning_lbl),
        ] {
            self.ui.text_input(cx, id).set_text(cx, "");
        }
    }

    /// Runs after every event. Whatever happened (a link, a finished job, a key, a call that
    /// ended), a locked app shows the password screen, or a call over it, and nothing else.
    pub(crate) fn hold_lock(&mut self, cx: &mut Cx) {
        if !self.ui_locked {
            return;
        }
        let open = [ids!(hub_view), ids!(sheet_view)]
            .into_iter()
            .any(|id| self.ui.widget(cx, id).visible());
        if open {
            let screen = if self.call_covers_app() { "call" } else { "identity" };
            self.set_screen(cx, screen);
        }
    }

    pub(crate) fn submit_logout(&mut self, cx: &mut Cx) {
        let _ = host::end_call();
        self.call_open = false;
        self.painted_call_strip.clear();
        self.painted_call_strip_error = false;
        if self.page == "scan" {
            self.end_qr_scan_ui();
        }
        self.page.clear();
        host::lock();
        self.forget_messages(cx);
        self.session = None;
        self.ui_locked = false;
        self.set_open_peer(cx, String::new());
        self.composer.clear();
        self.drafts.clear();
        self.ui.text_input(cx, ids!(composer)).set_text(cx, "");
        self.password.clear();
        self.delivery_hint.clear();
        self.clear_chat_notice();
        self.chat_rev = 0;
        self.chat_lines_peer.clear();
        self.chat_lines_len = 0;
        self.roster_ver = u64::MAX;
        self.pending_invite.clear();
        script_eval!(cx, {
            mod.state.screen = "identity"
            mod.state.roster = []
            mod.state.selected_pk = ""
            mod.state.open_gen = 0
            ui.hub_view.set_visible(false)
            ui.sheet_view.set_visible(false)
            ui.identity_view.set_visible(true)
        });
        self.show_identity_status(cx, "");
        self.seen_open_gen = 0.0;
        self.page.clear();
        self.push_identity_copy(cx);
        self.set_screen(cx, "identity");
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

    pub(crate) fn show_sheet(&mut self, cx: &mut Cx, page: &str, title: &str, body: String, action: &str) {
        if !self.history_suppress {
            // Pin hub/room under this sheet before page changes.
            self.hub_history.replace_top(self.hub_snapshot());
        }
        if self.page == "scan" && page != "scan" {
            self.end_qr_scan_ui();
        }
        self.page = page.to_string();
        if page == "scan" {
            host::set_qr_scan_ui_active(true);
        }
        let title = i18n::shown(title);
        let body = i18n::shown(&body);
        let action = action.to_string();
        let show_invite = page == "invite";
        let show_scan = page == "scan";
        let show_paste = matches!(
            page,
            "join" | "key" | "password" | "invite" | "import_backup" | "delivery" | "biometric"
        );
        let show_pk = matches!(page, "blocked" | "password");
        let show_alias = matches!(page, "about" | "password" | "contacts");
        let [paste_secret, pk_secret, _] = secret_fields(page);
        let title_sync = title.clone();
        let body_sync = body.clone();
        script_eval!(cx, {
            mod.state.sheet_title = #(title)
            mod.state.sheet_body = #(body)
            mod.state.languages = []
            ui.sheet_action.set_text(#(action))
            ui.status_row.set_visible(false)
            ui.invite_frame.set_visible(#(show_invite))
            ui.scan_frame.set_visible(#(show_scan))
            ui.paste_row.set_visible(#(show_paste))
            ui.pk_row.set_visible(#(show_pk))
            ui.alias_row.set_visible(#(show_alias))
            ui.hub_view.set_visible(false)
            ui.sheet_view.set_visible(true)
            ui.sheet_copy.render()
        });
        self.sync_sheet_copy_text(cx, &title_sync, &body_sync);
        self.ui.widget(cx, ids!(sheet_action)).set_visible(cx, true);
        self.ui.widget(cx, ids!(status_row)).set_visible(cx, false);
        self.ui.widget(cx, ids!(invite_frame)).set_visible(cx, show_invite);
        self.ui.widget(cx, ids!(scan_frame)).set_visible(cx, show_scan);
        self.ui.widget(cx, ids!(paste_row)).set_visible(cx, show_paste);
        self.ui.widget(cx, ids!(pk_row)).set_visible(cx, show_pk);
        self.ui.widget(cx, ids!(alias_row)).set_visible(cx, show_alias);
        self.mask_page_fields(cx);
        if paste_secret {
            self.ui
                .text_input(cx, ids!(paste_input))
                .set_empty_text(cx, i18n::tr("current_password"));
        } else if page == "join" || page == "invite" {
            self.ui
                .text_input(cx, ids!(paste_input))
                .set_empty_text(cx, i18n::tr("invitation_link"));
        } else if page == "import_backup" {
            self.ui
                .text_input(cx, ids!(paste_input))
                .set_empty_text(cx, i18n::tr("paste_keystore_backup"));
        }
        if pk_secret {
            self.ui
                .text_input(cx, ids!(pk_input))
                .set_empty_text(cx, i18n::tr("confirm_new_password"));
            self.ui
                .text_input(cx, ids!(alias_input))
                .set_empty_text(cx, i18n::tr("new_password"));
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
        if paste_secret {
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
        self.configure_secret_field(cx, ids!(secret_input), ids!(secret_eye), true);
        self.mask_page_fields(cx);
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
            self.ui.button(cx, eye).set_text(cx, &i18n::tr("show"));
        }
    }

    pub(crate) fn toggle_secret_field(&mut self, cx: &mut Cx, input: &[LiveId], eye: &[LiveId]) {
        let field = self.ui.text_input(cx, input);
        field.toggle_is_password(cx);
        let label = i18n::tr(if field.is_password() { "show" } else { "hide" });
        self.ui.button(cx, eye).set_text(cx, &label);
    }

    pub(crate) fn open_page(&mut self, cx: &mut Cx, page: &str) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let lang = self.lang.clone();
        let roster = host::list_roster(&self.namespace).unwrap_or_default();
        match page {
            "invite" => {
                let alias = host::local_display_name(&self.namespace);
                let links = host::invite_links(
                    &session.public_key_hex,
                    if alias.is_empty() {
                        None
                    } else {
                        Some(alias.as_str())
                    },
                )
                .unwrap_or_default();
                self.show_sheet(
                    cx,
                    page,
                    &i18n::tr("your_qr_invitation"),
                    String::new(),
                    &i18n::tr("copy_link"),
                );
                self.paste = links.0.clone();
                self.ui.text_input(cx, ids!(paste_input)).set_text(cx, &links.0);
                if let Some(png) = qr_png(&links.0) {
                    let _ = self
                        .ui
                        .image(cx, ids!(invite_qr))
                        .load_png_from_data(cx, &png);
                }
            }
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
                    let _ = self
                        .ui
                        .image(cx, ids!(scan_preview))
                        .load_png_from_data(cx, &png);
                }
                let started = self.start_qr_scan();
                self.show_scan(cx, started);
            }
            "contacts" => {
                let body = roster
                    .iter()
                    .filter(|r| !r.is_blocked)
                    .map(|r| r.title.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                let body = if body.is_empty() {
                    i18n::phrase(&lang, "none")
                } else {
                    body
                };
                self.sheet_peer = self.open_peer.clone();
                let target = roster_title_for_key(&self.roster_rows, &self.sheet_peer)
                    .unwrap_or_else(|| short_key(&self.sheet_peer));
                let body = if self.sheet_peer.is_empty() {
                    format!("{body}\n\n{}", i18n::tr("contacts_help_no_chat"))
                } else {
                    format!(
                        "{body}\n\n{}",
                        i18n::trf("contacts_help_open_chat", &[("key", &target)])
                    )
                };
                self.show_sheet(
                    cx,
                    page,
                    &i18n::phrase(&lang, "contacts"),
                    body,
                    &i18n::tr("save_short"),
                );
            }
            "blocked" => {
                let body = roster
                    .iter()
                    .filter(|r| r.is_blocked)
                    .map(|r| r.title.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                let body = if body.is_empty() {
                    i18n::phrase(&lang, "blocked_empty")
                } else {
                    body
                };
                self.show_sheet(cx, page, &i18n::phrase(&lang, "blocked"), body, &i18n::phrase(&lang, "toggle"));
            }
            "delivery" => {
                let body = if crate::bg_jobs::delivery_busy() {
                    i18n::tr("loading_delivery_mailbox")
                } else {
                    let _ = crate::bg_jobs::start_delivery_summary();
                    i18n::tr("loading_delivery_mailbox")
                };
                self.show_sheet(
                    cx,
                    page,
                    &i18n::phrase(&lang, "delivery"),
                    body,
                    &i18n::phrase(&lang, "refresh"),
                );
                // Paste a message_id then Save to extend TTL (+7 days) while still queued.
            }
            "log" => {
                self.show_sheet(cx, page, &i18n::phrase(&lang, "log"), host::app_log_text(), &i18n::phrase(&lang, "refresh"));
            }
            "report" | "problem" => self.show_mail_sheet(cx, page),
            "key" => self.show_sheet(
                cx,
                page,
                &i18n::phrase(&lang, "key"),
                i18n::phrase(&lang, "key_body"),
                &i18n::phrase(&lang, "show_key"),
            ),
            "backup" => self.show_sheet(
                cx,
                page,
                &i18n::phrase(&lang, "backup"),
                i18n::phrase(&lang, "backup_body"),
                &i18n::phrase(&lang, "save"),
            ),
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
                &i18n::tr("biometric_unlock"),
                i18n::tr("biometric_body"),
                &i18n::tr("enable"),
            ),
            "about" => {
                let status = host::availability_status();
                let status_line = if status.is_empty() {
                    i18n::phrase(&lang, "no_status")
                } else {
                    status.clone()
                };
                let body = format!(
                    "Ghal Bol\n{}\n\n{}\n\n{}",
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

    pub(crate) fn save_backup(&self) -> Result<String, String> {
        let json = host::export_keystore(&self.namespace)?;
        #[cfg(target_os = "android")]
        {
            return host::android_save_backup_json(&json);
        }
        #[cfg(not(target_os = "android"))]
        {
            let lang = self.lang.clone();
            let Some(path) = rfd::FileDialog::new()
                .set_file_name("ghalbol-keystore.json")
                .save_file()
            else {
                return Err(i18n::phrase(&lang, "must_save"));
            };
            std::fs::write(&path, json).map_err(|e| e.to_string())?;
            Ok(i18n::trf("msg_backup_saved_path", &[("path", &path.display().to_string())]))
        }
    }

    pub(crate) fn finish_backup(&mut self, cx: &mut Cx, msg: String) {
        if !self.needs_backup {
            script_eval!(cx, {
                mod.state.sheet_body = #(msg.clone())
                ui.sheet_copy.render()
            });
            self.sync_sheet_body_text(cx, &msg);
            return;
        }
        self.needs_backup = false;
        let ns = self.namespace.clone();
        let pk = self
            .session
            .as_ref()
            .map(|s| s.public_key_hex.clone())
            .unwrap_or_default();
        self.page.clear();
        self.show_hub(cx, &pk, &msg);
        let _ = crate::bg_jobs::start_network_bg(ns);
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn import_backup(&mut self) -> Result<host::UnlockedSession, String> {
        let lang = self.lang.clone();
        if self.password.is_empty() {
            return Err(i18n::phrase(&lang, "enter_password"));
        }
        let Some(path) = rfd::FileDialog::new().pick_file() else {
            return Err(i18n::phrase(&lang, "choose_file"));
        };
        let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
        if meta.len() > host::MAX_PICKED_BACKUP_BYTES as u64 {
            return Err(i18n::trf(
                "msg_backup_file_too_large",
                &[("mb", &(host::MAX_PICKED_BACKUP_BYTES / (1024 * 1024)).to_string())],
            ));
        }
        let json = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        host::import_keystore(&self.namespace, &self.password, &json)
    }

    pub(crate) fn import_backup_from_paste(&mut self) -> Result<host::UnlockedSession, String> {
        let lang = self.lang.clone();
        if self.password.is_empty() {
            return Err(i18n::phrase(&lang, "enter_password"));
        }
        let json = self.paste.trim();
        if json.is_empty() {
            return Err(i18n::tr("msg_paste_keystore_backup"));
        }
        if json.len() > host::MAX_PICKED_BACKUP_BYTES {
            return Err(i18n::trf(
                "msg_backup_paste_too_large",
                &[("mb", &(host::MAX_PICKED_BACKUP_BYTES / (1024 * 1024)).to_string())],
            ));
        }
        if !(json.starts_with('{') && json.contains("identity_ciphertext")) {
            return Err(i18n::tr("msg_not_a_backup_json"));
        }
        host::import_keystore(&self.namespace, &self.password, json)
    }

    pub(crate) fn clear_chat_notice(&mut self) {
        self.chat_notice.clear();
        self.chat_notice_error = false;
        self.painted_call_strip.clear();
        self.painted_call_strip_error = false;
    }

    pub(crate) fn set_chat_notice(&mut self, msg: String, is_error: bool) {
        self.chat_notice = crate::chat_helpers::clamp_ui_display_line(&msg);
        self.chat_notice_error = is_error;
    }

    /// The password and private key fields are off screen: none keeps the keyboard, and the phone
    /// stops treating the app as one that shows a password.
    fn leave_secret_fields(&mut self, cx: &mut Cx) {
        for id in [
            ids!(password_input),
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

    /// Status line above the transcript / call chrome.
    /// Error notices beat the call banner so mute/dial failures stay visible on poll.
    pub(crate) fn chat_status_text(&self, call: &str) -> (String, bool) {
        resolve_chat_status_line(
            call,
            &self.chat_notice,
            self.chat_notice_error,
            &self.delivery_hint,
        )
    }

    pub(crate) fn paint_chat_status_line(&mut self, cx: &mut Cx, call: &str) {
        let (line, is_error) = self.chat_status_text(call);
        if line == self.painted_call_strip && is_error == self.painted_call_strip_error {
            return;
        }
        self.painted_call_strip = line.clone();
        self.painted_call_strip_error = is_error;
        let err_flag = if is_error { "1" } else { "0" };
        // Engine banners and notices are written in English; read them in
        // the chosen language here, at the screen.
        let line = if is_error {
            i18n::shown_error(&line)
        } else {
            i18n::shown(&line)
        };
        script_eval!(cx, {
            mod.state.call_line = #(line)
            mod.state.call_line_is_error = #(err_flag)
            ui.chat_log.render()
        });
    }

    /// Status line above the transcript (attach / QR picture / join results).
    pub(crate) fn show_call_line(&mut self, cx: &mut Cx, msg: String) {
        self.set_chat_notice(msg, false);
        self.paint_chat_status_line(cx, &host::call_banner());
    }

    pub(crate) fn show_chat_error(&mut self, cx: &mut Cx, msg: String) {
        self.set_chat_notice(msg, true);
        self.paint_chat_status_line(cx, &host::call_banner());
    }

    pub(crate) fn show_attach_result(&mut self, cx: &mut Cx, sent: Result<(), String>) {
        let queued = sent.is_ok();
        match sent {
            Ok(()) => self.show_call_line(cx, i18n::tr("msg_file_queued")),
            Err(e) => self.show_chat_error(cx, e),
        }
        if queued {
            self.refresh_transcript(cx);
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

    #[cfg(target_os = "android")]
    pub(crate) fn on_android_pick(&mut self, cx: &mut Cx, answer: android_pick::Answer) {
        if self.ui_locked {
            return;
        }
        use android_pick::Answer;
        match answer {
            Answer::Picked(id, uri) if id == android_pick::ATTACHMENT => {
                let peer = android_pick::take_attach_peer();
                let sent = host::send_picked_attachment(&self.namespace, &peer, &uri);
                self.show_attach_result(cx, sent);
            }
            Answer::Picked(id, uri) if id == android_pick::BACKUP => {
                let imported = host::read_picked_file(&uri, host::MAX_PICKED_BACKUP_BYTES)
                    .and_then(|(_, bytes)| {
                        String::from_utf8(bytes)
                            .map_err(|_| i18n::tr("msg_not_a_backup_file"))
                    })
                    .and_then(|json| {
                        self.paste = json;
                        self.import_backup_from_paste()
                    });
                match imported {
                    Ok(session) => self.finish_import_backup(cx, session),
                    Err(e) => {
                        let e = crate::chat_helpers::clamp_ui_display_line(&i18n::shown_error(&e));
                        self.show_identity_status(cx, &e);
                    }
                }
            }
            Answer::Picked(id, uri) if id == android_pick::QR_PICTURE => {
                self.join_from_qr_picture(cx, &uri);
            }
            // No file chosen: offer pasting the backup JSON instead.
            Answer::Cancelled(id) if id == android_pick::BACKUP => {
                self.open_import_backup_sheet(cx);
            }
            Answer::Cancelled(id) if id == android_pick::ATTACHMENT => {
                let _ = android_pick::take_attach_peer();
            }
            _ => {}
        }
    }
}

/// The screen to show for `screen`: a locked app has only the password screen and the call.
fn screen_allowed(ui_locked: bool, screen: &str) -> &str {
    if ui_locked && screen != "call" { "identity" } else { screen }
}

/// True when a join error should use the chat status strip (room visible).
pub(crate) fn invite_join_error_targets_chat(
    open_peer: &str,
    page: &str,
    ui_locked: bool,
) -> bool {
    !open_peer.is_empty() && page.is_empty() && !ui_locked
}

/// Pure priority for the chat/call status strip (unit-tested).
pub(crate) fn resolve_chat_status_line(
    call: &str,
    notice: &str,
    notice_error: bool,
    delivery_hint: &str,
) -> (String, bool) {
    if notice_error && !notice.is_empty() {
        return (notice.to_string(), true);
    }
    if !call.is_empty() {
        return (call.to_string(), false);
    }
    if !notice.is_empty() {
        return (notice.to_string(), false);
    }
    if !delivery_hint.is_empty() {
        return (delivery_hint.to_string(), false);
    }
    (String::new(), false)
}

/// Which fields of a page hold a password: `paste_input`, `pk_input`, `alias_input`.
fn secret_fields(page: &str) -> [bool; 3] {
    let changes_it = page == "password";
    [changes_it || matches!(page, "key" | "biometric"), changes_it, changes_it]
}

#[cfg(test)]
mod chat_status_tests {
    use super::{invite_join_error_targets_chat, resolve_chat_status_line, screen_allowed};

    #[test]
    fn a_locked_app_has_only_the_password_screen_and_the_call() {
        for screen in ["hub", "sheet", "identity"] {
            assert_eq!(screen_allowed(true, screen), "identity");
            assert_eq!(screen_allowed(false, screen), screen);
        }
        assert_eq!(screen_allowed(true, "call"), "call");
    }

    #[test]
    fn join_error_uses_chat_strip_only_with_open_room() {
        assert!(invite_join_error_targets_chat("aa", "", false));
        assert!(!invite_join_error_targets_chat("", "", false));
        assert!(!invite_join_error_targets_chat("aa", "join", false));
        assert!(!invite_join_error_targets_chat("aa", "", true));
    }

    #[test]
    fn error_notice_beats_call_banner() {
        let (line, err) = resolve_chat_status_line(
            "Connected",
            "Microphone unavailable",
            true,
            "",
        );
        assert!(err);
        assert_eq!(line, "Microphone unavailable");
    }

    #[test]
    fn call_banner_beats_success_notice_and_hint() {
        let (line, err) = resolve_chat_status_line("Calling…", "File queued", false, "Offline");
        assert!(!err);
        assert_eq!(line, "Calling…");
    }

    #[test]
    fn notice_beats_delivery_hint_without_call() {
        let (line, err) = resolve_chat_status_line("", "Added", false, "Mailbox down");
        assert!(!err);
        assert_eq!(line, "Added");
    }

    #[test]
    fn delivery_hint_when_nothing_else() {
        let (line, err) = resolve_chat_status_line("", "", false, "Queued until online");
        assert!(!err);
        assert_eq!(line, "Queued until online");
    }
}
