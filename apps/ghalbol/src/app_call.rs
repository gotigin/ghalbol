//! App methods for the call screen: when it shows, its buttons, and the small call window.
//!
//! The pictures themselves live in `call_stage.rs`.
use std::time::{Duration, Instant};

use ghalbol_core::host::{self, CallPhase, CallView, CallWay, DialEnd, DialStage, MissingPermissions};
use makepad_widgets::*;

use crate::App;
use crate::call_button::CallButtonWidgetRefExt;
use crate::call_stage::{CallStage, CallStageAction, Side};
use crate::app_shell::asks_for_password;
use crate::chat_helpers::*;
use crate::i18n;

/// The buttons of a video call slide away this long after the last touch.
const BUTTONS_STAY: Duration = Duration::from_secs(5);
const ERROR_STAYS: Duration = Duration::from_secs(6);
/// After Accept, End call comes up near the same place: a second tap must not hang up.
const ACCEPT_SETTLES: Duration = Duration::from_millis(800);
/// An answer that comes sooner is Android's own: it no longer asks the person.
const NOBODY_ANSWERS_SOONER: Duration = Duration::from_millis(700);
const SLIDE_SECS: f64 = 0.2;
/// Long enough to read what the way of the call means.
const EXPLAINED_FOR: Duration = Duration::from_secs(12);

/// What Android's question about the microphone or camera interrupted.
pub(crate) enum AfterQuestion {
    Dial { peer: String, video: bool },
    /// The call that was tapped: another one may have come in meanwhile.
    Accept { call_id: String },
    /// In that call, asked at this time.
    CallCamera { call_id: String, at: Instant },
    /// Asked again during a call, at this time.
    Microphone(Instant),
    Scan,
    Photo,
    VoiceNote,
}

/// The call screen's own state. A new call starts from the default.
#[derive(Default)]
pub(crate) struct CallScreen {
    pub(crate) view: CallView,
    /// Nobody answered our call. The screen says why for a moment, then it closes.
    over: Option<DialEnd>,
    /// Shrunk to a small window: the rest of the app is in use.
    pub(crate) small: bool,
    /// When our own call began.
    began: Option<Instant>,
    /// When the other side answered, as far as this window knows.
    answered: Option<Instant>,
    /// When Accept was pressed.
    accepted: Option<Instant>,
    /// The buttons go away at this time.
    hide_at: Option<Instant>,
    buttons_away: bool,
    /// Android keeps the microphone from this app, so the other person hears nothing.
    pub(crate) mic_refused: bool,
    /// How much of the bars shows now (0..1), sliding toward `!buttons_away`.
    bars_shown: f64,
    slide_at: f64,
    slide_frame: NextFrame,
    error: Option<(String, Instant)>,
    whole_screen: bool,
    /// The words about the way of the call show since then.
    explained: Option<Instant>,
}

/// `m:ss`, or `h:mm:ss` from an hour on.
fn call_clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Why nobody answered.
fn call_over_text(end: DialEnd, video: bool) -> String {
    let kind = i18n::tr(if video { "msg_call_video" } else { "msg_call_voice" });
    match end {
        DialEnd::Declined => i18n::trf("msg_call_declined", &[("kind", &kind)]),
        DialEnd::NoAnswer => i18n::trf("msg_call_no_answer", &[("kind", &kind)]),
        DialEnd::Unreachable => i18n::tr("call_unreachable"),
    }
}

/// One to three dots that take turns, so that a call that takes its time never looks dead.
fn moving_dots(line: &str, at: Duration) -> String {
    let dots = ".".repeat(1 + (at.as_millis() / 500 % 3) as usize);
    format!("{}{dots}", line.trim_end_matches(['…', '.', ' ']))
}

/// What the call screen says under the name.
fn call_state_text(view: &CallView, connecting: Option<&str>, secs: u64) -> String {
    match view.phase {
        CallPhase::None => String::new(),
        CallPhase::Incoming => host::incoming_call_title(view.video),
        CallPhase::Outgoing => match view.dial {
            // The name stands right above.
            DialStage::Connecting => {
                i18n::trf("msg_banner_connecting", &[("name", "")]).trim_end_matches([' ', '·']).to_string()
            }
            DialStage::Sent => i18n::tr("msg_calling"),
            DialStage::Ringing => i18n::tr("call_ringing"),
            DialStage::InOtherCall => i18n::tr("call_in_other"),
        },
        CallPhase::Connected => {
            if let Some(line) = connecting {
                return i18n::shown(line);
            }
            let kind = i18n::tr(if view.video { "msg_call_video" } else { "msg_call_voice" });
            let time = call_clock(secs);
            format!("\u{f023}  {}", i18n::trf("msg_call_duration", &[("kind", &kind), ("time", &time)]))
        }
    }
}

/// What this device lacks for the call. Without the permission for the microphone, the call screen
/// says that instead.
fn missing_sound_text(view: &CallView, mic_refused: bool) -> Option<String> {
    let missing: Vec<String> = [
        (view.no_speaker, "call_no_speaker"),
        (view.no_mic && !mic_refused, "call_no_microphone"),
    ]
    .into_iter()
    .filter_map(|(missing, key)| missing.then(|| i18n::tr(key)))
    .collect();
    (!missing.is_empty()).then(|| missing.join("\n"))
}

/// Sign, name and explanation of the way a call goes.
fn way_face(way: CallWay) -> (&'static str, &'static str, &'static str) {
    match way {
        CallWay::Direct => ("\u{f0ec}", "call_direct", "call_direct_about"),
        CallWay::Server => ("\u{f233}", "call_by_server", "call_by_server_about"),
        CallWay::HiddenRoute => ("\u{f4d7}", "call_by_hidden_route", "call_by_hidden_route_about"),
    }
}

/// Sign and word of the camera button. In a voice call it says what a tap does, because there is
/// no camera yet that could be on or off.
fn camera_face(view: &CallView) -> (&'static str, &'static str) {
    match (view.video, view.camera_on) {
        (false, _) => ("\u{f03d}", "video_call"),
        (true, true) => ("\u{f03d}", "camera_on"),
        (true, false) => ("\u{f4e2}", "camera_off"),
    }
}

/// The buttons may slide away only when there is a live picture to look at, and no
/// warning that one of the two can't hear the other.
fn buttons_may_hide(view: &CallView) -> bool {
    view.phase == CallPhase::Connected && view.video && !view.quiet && !view.no_mic && !view.no_speaker
}

impl App {
    fn stage<R>(&self, cx: &mut Cx, run: impl FnOnce(&mut CallStage, &mut Cx) -> R) -> Option<R> {
        let widget = self.ui.widget(cx, ids!(call_stage));
        let mut stage = widget.borrow_mut::<CallStage>()?;
        Some(run(&mut stage, cx))
    }

    /// The screen under the call.
    fn base_screen(&self) -> &'static str {
        if asks_for_password(self.session.is_some(), self.ui_locked) {
            "identity"
        } else if self.page.is_empty() {
            "hub"
        } else {
            "sheet"
        }
    }

    /// A finger here moves a call picture (see `edge_swipe_pointer`, `in_chat_log`).
    pub(crate) fn call_holds_pointer(&self, cx: &mut Cx, abs: DVec2) -> bool {
        self.call_open && self.stage(cx, |stage, cx| stage.holds(cx, abs)) == Some(true)
    }

    /// The call covers the app (it is open and not shrunk).
    pub(crate) fn call_covers_app(&self) -> bool {
        self.call_open && !self.call.small
    }

    /// Draw the newest camera pictures of a call.
    pub(crate) fn refresh_pictures(&mut self, cx: &mut Cx) {
        if !self.call_open {
            return;
        }
        let (local, remote) = host::call_pictures();
        let mut first = false;
        self.stage(cx, |stage, cx| {
            for (side, frame) in [(Side::Me, local), (Side::Them, remote)] {
                if let Some(frame) = frame {
                    first |= !stage.has_picture(side);
                    stage.show(cx, side, &frame);
                }
            }
        });
        if first {
            self.paint_call(cx);
        }
    }

    /// Shrink the call to a small window over the app.
    pub(crate) fn shrink_call(&mut self, cx: &mut Cx) {
        if !self.call_open || self.call.small || self.call.view.phase == CallPhase::Incoming {
            return;
        }
        self.set_whole_screen(cx, false);
        self.call.small = true;
        let base = self.base_screen();
        self.set_screen(cx, base);
        self.paint_call(cx);
    }

    /// Back from the small window to the call screen.
    pub(crate) fn open_call(&mut self, cx: &mut Cx) {
        if !self.call_open {
            return;
        }
        self.call.small = false;
        Self::close_keyboard(cx);
        self.show_call_buttons(cx);
        self.set_screen(cx, "call");
        self.paint_call(cx);
    }

    /// Show the buttons, and hide them again when they are not used.
    fn show_call_buttons(&mut self, cx: &mut Cx) {
        self.call.hide_at = Some(Instant::now() + BUTTONS_STAY);
        self.set_buttons_away(cx, false);
    }

    fn set_buttons_away(&mut self, cx: &mut Cx, away: bool) {
        if self.call.buttons_away == away {
            return;
        }
        self.call.buttons_away = away;
        self.call.slide_at = cx.seconds_since_app_start();
        self.call.slide_frame = cx.new_next_frame();
        // On a phone the system bars leave with the buttons. A desktop window changes only
        // when asked to, with its own button.
        if cfg!(target_os = "android") {
            self.set_whole_screen(cx, away);
        }
    }

    fn set_whole_screen(&mut self, cx: &mut Cx, on: bool) {
        if self.call.whole_screen == on {
            return;
        }
        self.call.whole_screen = on;
        let window = self.ui.window(cx, ids!(main_window));
        // Windows and macOS know this as maximize; the others have a state of its own.
        if cfg!(any(target_os = "windows", target_os = "macos")) {
            window.set_chromeless_when_maximized(cx, on);
            if on {
                window.maximize(cx);
            } else {
                window.restore(cx);
            }
        } else if on {
            window.fullscreen(cx);
        } else {
            window.disable_fullscreen(cx);
        }
    }

    /// Move the bars one frame along (`Event::NextFrame`).
    pub(crate) fn slide_call_bars(&mut self, cx: &mut Cx, event: &Event) {
        if self.call.slide_frame.is_event(event).is_none() {
            return;
        }
        let now = cx.seconds_since_app_start();
        let step = ((now - self.call.slide_at) / SLIDE_SECS).clamp(0.0, 1.0);
        self.call.slide_at = now;
        let end = if self.call.buttons_away { 0.0 } else { 1.0 };
        let shown = self.call.bars_shown;
        self.call.bars_shown = if end > shown { (shown + step).min(end) } else { (shown - step).max(end) };
        if self.call.bars_shown != end {
            self.call.slide_frame = cx.new_next_frame();
        }
        self.place_call_bars(cx);
    }

    fn place_call_bars(&mut self, cx: &mut Cx) {
        let shown = self.call.bars_shown;
        let eased = shown * shown * (3.0 - 2.0 * shown);
        let mut bars = dvec2(0.0, 0.0);
        for (id, top) in [(ids!(call_top), true), (ids!(call_bottom), false)] {
            let widget = self.ui.widget(cx, id);
            let height = widget.area().rect(cx).size.y;
            if let Some(mut view) = widget.borrow_mut::<View>() {
                let away = -height * (1.0 - eased);
                if top {
                    bars.x = height;
                    view.walk.margin.top = away;
                } else {
                    bars.y = height;
                    view.walk.margin.bottom = away;
                }
            }
        }
        self.ui.widget(cx, ids!(call_bars)).redraw(cx);
        self.stage(cx, |stage, cx| stage.set_bars(cx, bars, eased));
    }

    /// Red words on the call screen, already in the person's language; they leave by themselves.
    fn show_call_error(&mut self, cx: &mut Cx, words: String) {
        self.call.error = Some((words, Instant::now() + ERROR_STAYS));
        self.show_call_buttons(cx);
        self.paint_call(cx);
    }

    /// Everything on the call screen that follows the call: words, buttons, who has a picture.
    fn paint_call(&mut self, cx: &mut Cx) {
        let view = self.call.view.clone();
        let incoming = view.phase == CallPhase::Incoming;
        let connected = view.phase == CallPhase::Connected;
        let banner = host::call_banner();
        let secs = self.call.answered.map_or(0, |t| t.elapsed().as_secs());
        let connecting = banner.starts_with("Connecting").then_some(banner.as_str());
        let over = self.call.over;
        let (name, line) = if let Some(end) = over {
            (self.ui.label(cx, ids!(call_peer_name)).text(), call_over_text(end, view.video))
        } else {
            let name = host::call_peer_label();
            let mut line = call_state_text(&view, connecting, secs);
            if view.phase == CallPhase::Outgoing {
                line = moving_dots(&line, self.call.began.get_or_insert_with(Instant::now).elapsed());
            }
            (name, line)
        };
        // Not while it reconnects: the way is just being looked for.
        let way = (connected && connecting.is_none() && over.is_none()).then(|| way_face(view.way));
        let note = match way {
            Some((sign, ..)) => format!("{sign}  {}", call_clock(secs)),
            None => "\u{f095}".into(),
        };
        let error = self.call.error.as_ref().map(|(words, _)| words.clone());
        let initial = call_avatar_initial(&name);

        // While it rings, our own picture is the only one there can be.
        let own = self.stage(cx, |stage, _| stage.has_picture(Side::Me)) == Some(true);
        let video = view.video && (connected || own) && over.is_none();
        let camera = [view.remote_video_on && connected, view.camera_on];
        let (equal, filled) = self.stage(cx, |stage, cx| {
            stage.set_call(cx, video, !connected, camera, &initial);
            stage.set_mirror(cx, view.mirror_own);
            stage.set_note(cx, &note);
            (stage.is_equal(), stage.is_filled())
        }).unwrap_or_default();
        if self.call.small {
            return;
        }
        for (id, text) in [
            (ids!(call_initial), &initial),
            (ids!(call_peer_name), &name),
            (ids!(call_state_line), &line),
        ] {
            let label = self.ui.label(cx, id);
            if label.text() != *text {
                label.set_text(cx, text);
            }
        }
        if let Some(error) = &error {
            self.ui.label(cx, ids!(call_error_line)).set_text(cx, error);
        }
        if let Some((sign, name, about)) = way {
            let words = format!("{sign}  {}  \u{f05a}", i18n::tr(name));
            let button = self.ui.button(cx, ids!(call_way_button));
            if button.text() != words {
                button.set_text(cx, &words);
            }
            let (label, about) = (self.ui.label(cx, ids!(call_way_about)), i18n::tr(about));
            if label.text() != about {
                label.set_text(cx, &about);
            }
        }
        let missing = (!incoming && over.is_none())
            .then(|| missing_sound_text(&view, self.call.mic_refused))
            .flatten();
        if let Some(words) = &missing {
            let label = self.ui.label(cx, ids!(call_missing_sound_text));
            if label.text() != *words {
                label.set_text(cx, words);
            }
        }
        let desktop = !cfg!(target_os = "android");
        for (id, shown) in [
            (ids!(call_missing_sound), missing.is_some()),
            (ids!(call_way_button), way.is_some()),
            (ids!(call_way_about), way.is_some() && self.call.explained.is_some()),
            (ids!(call_error_line), error.is_some()),
            (ids!(call_state_line), error.is_none()),
            (ids!(call_peer_block), !video),
            (ids!(call_shrink_button), !incoming && over.is_none()),
            (ids!(call_line_inset), !incoming && over.is_none()),
            (ids!(call_layout_button), video && connected),
            (ids!(call_full_button), video && (desktop || filled.is_some())),
            (ids!(flip_camera_button), video && !desktop && view.camera_on && over.is_none()),
            (ids!(accept_call_button), incoming),
            (ids!(call_not_heard_button), !incoming && self.call.mic_refused && over.is_none()),
            (ids!(mute_button), !incoming && over.is_none()),
            (ids!(call_camera_button), !incoming && over.is_none()),
            (ids!(speaker_button), !incoming && over.is_none() && host::speaker_has_a_choice()),
        ] {
            let widget = self.ui.widget(cx, id);
            if widget.visible() != shown {
                widget.set_visible(cx, shown);
            }
        }
        // The other arrangement: two halves, or one big and one small.
        let sign = if equal { "\u{f2d2}" } else { "\u{f0db}" };
        let layout = self.ui.button(cx, ids!(call_layout_button));
        if layout.text() != sign {
            layout.set_text(cx, sign);
        }
        // On the desktop it is about the window, on a phone or tablet about the big picture.
        let full = if desktop { self.call.whole_screen } else { filled == Some(true) };
        let sign = if full { "\u{f066}" } else { "\u{f065}" };
        let button = self.ui.button(cx, ids!(call_full_button));
        if button.text() != sign {
            button.set_text(cx, sign);
        }
        let refused = self.call.mic_refused;
        if refused {
            self.ui.button(cx, ids!(call_not_heard_button)).set_text(cx, &i18n::tr("call_not_heard"));
        }
        let speaker_on = host::speaker_on();
        let buttons = [
            (ids!(mute_button), if self.mic_muted || refused { ("\u{f131}", "unmute") } else { ("\u{f130}", "mute") }, self.mic_muted || refused),
            (ids!(call_camera_button), camera_face(&view), view.video && !view.camera_on),
            (ids!(speaker_button), if speaker_on { ("\u{f028}", "speaker") } else { ("\u{f6a9}", "speaker_off") }, !speaker_on),
            (ids!(end_call_button), if over.is_some() { ("\u{f060}", "back") } else { ("\u{f3dd}", if incoming { "decline" } else { "end_call" }) }, false),
            (ids!(accept_call_button), (if view.video { "\u{f03d}" } else { "\u{f095}" }, "accept"), false),
        ];
        // People swipe an incoming call as often as they tap it. End call is only tapped.
        self.ui.call_button(cx, ids!(accept_call_button)).set_swipes(cx, incoming);
        self.ui.call_button(cx, ids!(end_call_button)).set_swipes(cx, incoming);
        for (id, (sign, word), on) in buttons {
            self.ui.call_button(cx, id).set(cx, sign, &i18n::tr(word), on);
        }
    }

    /// Runs with every UI poll during a call: the clock, a camera the other side switched, and
    /// the time to hide the buttons.
    pub(crate) fn tick_call(&mut self, cx: &mut Cx) {
        if !self.call_open {
            return;
        }
        let said_why = self.call.over.is_some();
        self.read_call();
        if said_why && self.call.over.is_none() && self.call.view.phase == CallPhase::None {
            // It has been on the screen long enough.
            self.close_call(cx);
            return;
        }
        // Not behind the lock screen or another app: there is no camera there.
        #[cfg(target_os = "android")]
        if host::app_on_screen() && host::take_call_video_wanted(&self.call.view) {
            self.ask_then_camera_on(cx);
        }
        let now = Instant::now();
        if self.call.error.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.call.error = None;
        }
        if !self.call.small {
            self.call.explained.take_if(|since| since.elapsed() >= EXPLAINED_FOR);
            let reading = self.call.error.is_some()
                || self.call.explained.is_some()
                || self.call.mic_refused;
            if !buttons_may_hide(&self.call.view) || reading {
                self.show_call_buttons(cx);
            } else if self.call.hide_at.is_some_and(|at| now >= at) {
                self.set_buttons_away(cx, true);
            }
            // The bars' height follows the window and the words in them.
            self.place_call_bars(cx);
        }
        self.paint_call(cx);
    }

    fn read_call(&mut self) {
        let view = host::call_view();
        self.call.over = match view.phase {
            CallPhase::None => host::unanswered(&self.call.view.call_id),
            _ => None,
        };
        if self.call.over.is_some() {
            return;
        }
        self.call.view = view;
        #[cfg(target_os = "android")]
        host::keep_screen_on(self.call.view.video);
        if self.call.view.phase == CallPhase::Connected && self.call.answered.is_none() {
            // The same moment the chat's line counts from, also when the app was reopened.
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64);
            let age = self.call.view.answered_at_ms.map_or(0, |at| (now - at).max(0) as u64);
            let now = Instant::now();
            self.call.answered = Some(now.checked_sub(Duration::from_millis(age)).unwrap_or(now));
        }
    }

    pub(crate) fn refresh_call_line(&mut self, cx: &mut Cx) {
        let call = host::call_banner();
        host::note_call_banner(&call);
        let calling = !call.is_empty();
        if let Some(qw) = host::take_delivery_quota_warning() {
            self.delivery_hint = qw;
        } else {
            self.delivery_hint = host::delivery_offline_hint().map(|h| i18n::shown_error(&h)).unwrap_or_default();
        }
        self.paint_chat_status_line(cx, &call);
        // One call can follow another between two looks: it must not inherit the first one's state.
        let id = if calling { host::call_view().call_id } else { String::new() };
        let next = calling && self.call_open && id != self.call.view.call_id;
        if calling && (!self.call_open || next) {
            self.set_whole_screen(cx, false);
            self.call = CallScreen { bars_shown: 1.0, ..CallScreen::default() };
            self.mic_muted = host::mic_muted();
            self.stage(cx, |stage, cx| stage.reset(cx));
            self.call_open = true;
            // The microphone and the speaker are the call's now.
            self.keep_recording(cx);
            self.stop_live_talk(cx);
            host::stop_voice_play();
            self.call.mic_refused = host::microphone_refused();
            self.read_call();
            self.open_call(cx);
            return;
        }
        if calling {
            self.read_call();
            self.paint_call(cx);
            return;
        }
        if !self.call_open && !needs_call_shell_reconcile(calling, self.call_view_visible) {
            return;
        }
        if self.call_open && !self.call.small {
            self.read_call();
            if self.call.over.is_some() {
                self.show_call_buttons(cx);
                self.paint_call(cx);
                return;
            }
        }
        self.close_call(cx);
    }

    fn close_call(&mut self, cx: &mut Cx) {
        let covered = !self.call.small;
        self.set_whole_screen(cx, false);
        #[cfg(target_os = "android")]
        host::keep_screen_on(false);
        self.call_open = false;
        self.call = CallScreen::default();
        if covered {
            let base = self.base_screen();
            self.set_screen(cx, base);
        } else {
            // The app below stays as it is; only the small window goes.
            self.show_call_layer(cx, false);
        }
    }

    /// Back, while the screen only says why nobody answered.
    pub(crate) fn leave_call_that_is_over(&mut self, cx: &mut Cx) -> bool {
        let over = self.call_open && self.call.over.is_some();
        if over {
            self.close_call(cx);
        }
        over
    }

    /// Show the call over whichever screen is set, whole or small.
    pub(crate) fn show_call_layer(&mut self, cx: &mut Cx, whole: bool) {
        let small = self.call_open && !whole;
        self.call_view_visible = whole;
        self.ui.widget(cx, ids!(call_view)).set_visible(cx, whole || small);
        self.ui.widget(cx, ids!(call_front)).set_visible(cx, whole);
        self.stage(cx, |stage, cx| stage.set_small(cx, small));
    }

    /// Dial the open chat, or go back to the call that is on.
    pub(crate) fn dial(&mut self, cx: &mut Cx, video: bool) {
        let peer = self.open_peer.clone();
        if peer.is_empty() {
            self.show_chat_error(cx, "Select a chat first".into());
            return;
        }
        if self.call_open {
            self.open_call(cx);
            return;
        }
        if !self.ask_first(true, video, AfterQuestion::Dial { peer: peer.clone(), video }) {
            self.dial_now(cx, &peer, video);
        }
    }

    fn dial_now(&mut self, cx: &mut Cx, peer: &str, video: bool) {
        let dialed = if video {
            host::start_video_call(peer)
        } else {
            host::start_voice_call(peer)
        };
        match dialed {
            // Open the call screen now, not at a later poll.
            Ok(_) => self.refresh_call_line(cx),
            Err(e) => self.show_chat_error(cx, e),
        }
    }

    pub(crate) fn handle_call_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if !self.call_open {
            return;
        }
        let stage = self.ui.widget(cx, ids!(call_stage)).widget_uid();
        for action in actions.filter_widget_actions(stage) {
            match action.cast::<CallStageAction>() {
                CallStageAction::None => {}
                CallStageAction::Tapped => {
                    if self.call.buttons_away || !buttons_may_hide(&self.call.view) {
                        self.show_call_buttons(cx);
                    } else {
                        self.call.explained = None;
                        self.set_buttons_away(cx, true);
                    }
                }
                CallStageAction::Used => {
                    self.show_call_buttons(cx);
                    self.paint_call(cx);
                }
                CallStageAction::PulledDown => self.shrink_call(cx),
                CallStageAction::Opened => self.open_call(cx),
            }
        }
        if self.call.small {
            return;
        }
        if self.ui.button(cx, ids!(call_shrink_button)).clicked(actions) {
            self.shrink_call(cx);
            return;
        }
        if self.ui.button(cx, ids!(call_way_button)).clicked(actions) {
            self.call.explained = if self.call.explained.is_some() { None } else { Some(Instant::now()) };
            self.show_call_buttons(cx);
            self.paint_call(cx);
        }
        if self.ui.button(cx, ids!(call_layout_button)).clicked(actions) {
            self.stage(cx, |stage, cx| stage.toggle_equal(cx));
            self.show_call_buttons(cx);
            self.paint_call(cx);
        }
        if self.ui.button(cx, ids!(call_full_button)).clicked(actions) {
            if cfg!(target_os = "android") {
                // The app has the whole device already: here it is about the picture.
                self.stage(cx, |stage, cx| stage.toggle_fill(cx));
            } else {
                let on = !self.call.whole_screen;
                self.set_whole_screen(cx, on);
            }
            self.show_call_buttons(cx);
            self.paint_call(cx);
        }
        if self.ui.button(cx, ids!(flip_camera_button)).clicked(actions) {
            let done = host::flip_call_camera();
            self.after_call_button(cx, done);
        }
        let mute = self.ui.call_button(cx, ids!(mute_button)).clicked(actions);
        if self.call.mic_refused {
            if mute || self.ui.button(cx, ids!(call_not_heard_button)).clicked(actions) {
                let asked = AfterQuestion::Microphone(Instant::now());
                if !self.ask_first(true, false, asked) {
                    self.look_at_microphone(cx);
                }
            }
        } else if mute {
            let muted = !self.mic_muted;
            let done = host::set_mic_muted(muted).map(|()| self.mic_muted = muted);
            self.after_call_button(cx, done);
        }
        if self.ui.call_button(cx, ids!(speaker_button)).clicked(actions) {
            host::set_speaker(!host::speaker_on());
            self.after_call_button(cx, Ok(()));
        }
        if self.ui.call_button(cx, ids!(call_camera_button)).clicked(actions) {
            if self.call.view.video && self.call.view.camera_on {
                let done = host::set_call_camera_enabled(false);
                self.after_call_button(cx, done);
            } else {
                self.ask_then_camera_on(cx);
            }
        }
        if self.ui.call_button(cx, ids!(accept_call_button)).clicked(actions) {
            let (video, call_id) = (self.call.view.video, self.call.view.call_id.clone());
            if !self.ask_first(true, video, AfterQuestion::Accept { call_id }) {
                self.accept_call(cx);
            }
        }
        let settled = self.call.accepted.is_none_or(|at| at.elapsed() >= ACCEPT_SETTLES);
        if settled && self.ui.call_button(cx, ids!(end_call_button)).clicked(actions) {
            if self.leave_call_that_is_over(cx) {
                return;
            }
            if let Err(e) = host::end_call() {
                self.show_chat_error(cx, e);
            }
            self.refresh_call_line(cx);
        }
    }

    fn accept_call(&mut self, cx: &mut Cx) {
        self.call.accepted = Some(Instant::now());
        let done = host::accept_incoming_call();
        self.after_call_button(cx, done);
        self.refresh_call_line(cx);
    }

    fn ask_then_camera_on(&mut self, cx: &mut Cx) {
        let call_id = self.call.view.call_id.clone();
        if !self.ask_first(false, true, AfterQuestion::CallCamera { call_id, at: Instant::now() }) {
            self.call_camera_on(cx);
        }
    }

    /// Also what turns a voice call into a video call.
    fn call_camera_on(&mut self, cx: &mut Cx) {
        let done = host::add_call_video();
        self.after_call_button(cx, done);
    }

    /// True when Android is asking the person about the microphone or camera: `then` goes on
    /// after the answer.
    pub(crate) fn ask_first(&mut self, microphone: bool, camera: bool, then: AfterQuestion) -> bool {
        if !host::ask_for_media(microphone, camera) {
            return false;
        }
        self.after_question = Some(then);
        true
    }

    /// Go on whatever was allowed: without a microphone or camera the call still brings the
    /// other person's sound and picture. What cannot go on says what is missing.
    pub(crate) fn question_answered(&mut self, cx: &mut Cx) {
        self.look_at_microphone(cx);
        self.sync_allow_row(cx);
        let missing = MissingPermissions::now();
        self.read_call();
        let same = |id: &str| self.call_open && self.call.view.call_id == id;
        match self.after_question.take() {
            Some(AfterQuestion::Dial { peer, video }) if !self.call_open => {
                self.dial_now(cx, &peer, video)
            }
            Some(AfterQuestion::Accept { call_id }) if same(&call_id) => self.accept_call(cx),
            Some(AfterQuestion::CallCamera { call_id, at }) if same(&call_id) => {
                if !missing.has(MissingPermissions::CAMERA) {
                    self.call_camera_on(cx);
                } else if at.elapsed() < NOBODY_ANSWERS_SOONER {
                    host::open_app_settings();
                } else {
                    self.show_call_error(
                        cx,
                        format!("{}: {}", i18n::tr("allow_title"), i18n::tr("allow_camera")),
                    );
                }
            }
            Some(AfterQuestion::Microphone(at)) => {
                if self.call.mic_refused && at.elapsed() < NOBODY_ANSWERS_SOONER {
                    host::open_app_settings();
                }
            }
            Some(AfterQuestion::Scan) if self.page == "scan" => {
                if missing.has(MissingPermissions::CAMERA) {
                    // Closed first: Back must not lead to a scan without a camera.
                    self.close_sheet(cx);
                    self.open_allow_page(cx, MissingPermissions::CAMERA);
                    return;
                }
                self.show_scan(cx, host::start_qr_scan())
            }
            Some(AfterQuestion::Photo) => self.open_camera_page(cx),
            Some(AfterQuestion::VoiceNote) if missing.has(MissingPermissions::MICROPHONE) => {
                self.open_allow_page(cx, MissingPermissions::MICROPHONE);
            }
            // The call ended or the page was closed meanwhile. A voice note starts with a new
            // press, because the finger has left the button.
            _ => {}
        }
    }

    /// After an answer, and when the app comes back from Android's settings.
    pub(crate) fn look_at_microphone(&mut self, cx: &mut Cx) {
        let refused = self.call_open && host::microphone_refused();
        if self.call.mic_refused && !refused && self.call_open {
            host::microphone_allowed_in_call();
        }
        if self.call.mic_refused != refused {
            self.call.mic_refused = refused;
            self.paint_call(cx);
        }
    }

    fn after_call_button(&mut self, cx: &mut Cx, done: Result<(), String>) {
        self.read_call();
        match done {
            Ok(()) => {
                self.show_call_buttons(cx);
                self.paint_call(cx);
            }
            Err(e) => self.show_call_error(cx, i18n::shown_error(&e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As in `splash_ui.rs`: `call_way_button`.
    const WAY_EDGE: f32 = 10.0;
    const WAY_SIZE: f32 = 10.0;

    #[test]
    fn clock_reads_like_a_phone() {
        assert_eq!(call_clock(0), "0:00");
        assert_eq!(call_clock(75), "1:15");
        assert_eq!(call_clock(3_725), "1:02:05");
    }

    #[test]
    fn every_way_has_its_own_words_that_never_say_tor() {
        let faces = [CallWay::Direct, CallWay::Server, CallWay::HiddenRoute].map(way_face);
        let mut names: Vec<_> = faces.iter().map(|(_, name, _)| i18n::tr(name)).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 3);
        for (_, name, about) in faces {
            for (code, words) in [name, about].into_iter().flat_map(crate::word_room::in_all_languages) {
                assert!(!words.split(|c: char| !c.is_alphanumeric()).any(|w| w == "Tor"), "{code}: {words}");
            }
        }
    }

    #[test]
    fn the_way_fits_the_narrowest_phone_in_every_language() {
        let mut ruler = crate::word_room::Ruler::new();
        // What the call screen leaves beside the button in the corner, and the button's own edges.
        let room = crate::word_room::NARROWEST - 20.0 - 49.0 - 5.0 - 4.0 - 2.0 * WAY_EDGE;
        let mut wrong = Vec::new();
        for way in [CallWay::Direct, CallWay::Server, CallWay::HiddenRoute] {
            let (sign, name, about) = way_face(way);
            for (code, words) in crate::word_room::in_all_languages(name) {
                let width = ruler.width(&format!("{sign}  {words}  \u{f05a}"), WAY_SIZE);
                if width > room {
                    wrong.push(format!("{code}: {width} of {room}: {words}"));
                }
            }
            for (code, words) in crate::word_room::in_all_languages(about) {
                let rows = ruler.rows(&words, WAY_SIZE, room);
                if rows > 6 {
                    wrong.push(format!("{code}: {rows} rows: {words}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_dial_keeps_moving() {
        let at = |ms| moving_dots("Ringing…", Duration::from_millis(ms));
        assert_eq!([at(0), at(600), at(1200), at(1700)], ["Ringing.", "Ringing..", "Ringing...", "Ringing."]);
        assert_eq!(moving_dots("In a call", Duration::ZERO), "In a call.");
    }

    #[test]
    fn a_dial_says_how_far_it_has_come() {
        let line = |dial| {
            let view = CallView { phase: CallPhase::Outgoing, dial, ..CallView::default() };
            call_state_text(&view, None, 0)
        };
        let stages =
            [DialStage::Connecting, DialStage::Sent, DialStage::Ringing, DialStage::InOtherCall];
        let mut lines: Vec<String> = stages.into_iter().map(line).collect();
        lines.extend(
            [DialEnd::Declined, DialEnd::NoAnswer, DialEnd::Unreachable].map(|e| call_over_text(e, true)),
        );
        assert!(lines.iter().all(|l| !l.contains('{') && !l.is_empty()), "{lines:?}");
        lines.sort();
        lines.dedup();
        assert_eq!(lines.len(), 7);
        assert!(!line(DialStage::Connecting).ends_with(['·', ' ']));
    }

    #[test]
    fn a_call_says_which_sound_is_missing() {
        let mut view = CallView::default();
        let lines = |view: &CallView, refused| {
            missing_sound_text(view, refused).map_or(0, |words| words.lines().count())
        };
        assert_eq!(lines(&view, false), 0);
        view.no_mic = true;
        assert_eq!((lines(&view, false), lines(&view, true)), (1, 0));
        view.no_speaker = true;
        assert_eq!((lines(&view, false), lines(&view, true)), (2, 1));
    }

    #[test]
    fn a_voice_call_offers_video() {
        let mut view = CallView { phase: CallPhase::Connected, ..CallView::default() };
        assert_eq!(camera_face(&view).1, "video_call");
        view.video = true;
        assert_eq!(camera_face(&view).1, "camera_off");
        view.camera_on = true;
        assert_eq!(camera_face(&view).1, "camera_on");
    }

    #[test]
    fn buttons_stay_while_ringing_and_on_a_voice_call() {
        let mut view = CallView { phase: CallPhase::Outgoing, video: true, ..CallView::default() };
        assert!(!buttons_may_hide(&view));
        view.phase = CallPhase::Connected;
        assert!(buttons_may_hide(&view));
        view.quiet = true;
        assert!(!buttons_may_hide(&view), "the line that says it is reconnecting stays in sight");
        view.quiet = false;
        view.no_mic = true;
        assert!(!buttons_may_hide(&view), "a warning stays in sight");
        view.no_mic = false;
        view.video = false;
        assert!(!buttons_may_hide(&view));
    }
}
