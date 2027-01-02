//! The app while nobody looks at it: how to notice that the device stood still, and what to save.
//!
//! A connection for messages and calls only helps if the app may run. Phones stop apps in two ways:
//! the processor sleeps (an arriving packet wakes it), or the phone pauses the app alone, although
//! its service runs. Both end without anybody telling us, and the connections may be dead by then.
//! [`watch`] notices it by the clocks and has them looked at.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// How often the clocks are compared.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// A step this much longer than planned did not come from a busy processor.
const STOOD_STILL: Duration = Duration::from_secs(15);

/// Counts every reason to doubt the connections: a stop, another network, the app in front again.
static DOUBTS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn doubts() -> u64 {
    DOUBTS.load(Ordering::SeqCst)
}

/// The connections may be dead without our knowing: ask them now, and don't wait before a retry.
pub(crate) fn doubt_connections() {
    DOUBTS.fetch_add(1, Ordering::SeqCst);
}

/// Counts the times when the connections are certainly or very probably dead: make new ones at once.
static DEAD: AtomicU64 = AtomicU64::new(0);

pub(crate) fn dead() -> u64 {
    DEAD.load(Ordering::SeqCst)
}

/// Networks forget a quiet connection, mobile ones sooner than others, and nobody tells us.
const CONNECTIONS_LAST_MS: i64 = 60 * 1000;
/// A signal and the clocks notice the same stop, in either order.
const SAME_STOP_MS: i64 = 10 * 1000;
/// A message that waited this long in the mailbox while the app stood still: the signal for it, which
/// the mailbox sends after three seconds, has not ended the stop.
const SIGNAL_IN_VAIN_MS: i64 = 5 * 60 * 1000;
/// Once may be a phone without a network.
const TOO_OFTEN_IN_VAIN: u8 = 2;

/// By the clock on the wall, because that one goes on while the processor sleeps.
struct Looks {
    /// The app ran last.
    last_ms: i64,
    /// The last long stop.
    from_ms: i64,
    to_ms: i64,
    /// For that stop the connections were given up, or a message was late.
    gave_up: bool,
    was_late: bool,
    in_vain: u8,
}

static LOOKS: Mutex<Looks> = Mutex::new(Looks::new());

impl Looks {
    const fn new() -> Self {
        Self { last_ms: 0, from_ms: 0, to_ms: 0, gave_up: false, was_late: false, in_vain: 0 }
    }

    fn look(&mut self, now_ms: i64) {
        if self.last_ms > 0 && now_ms - self.last_ms >= CONNECTIONS_LAST_MS {
            (self.from_ms, self.to_ms) = (self.last_ms, now_ms);
            (self.gave_up, self.was_late) = (false, false);
        }
        self.last_ms = now_ms;
    }

    /// A signal came. True if it ended a long stop: what it is for must not wait until a dead
    /// connection is found out, because a phone may pause the app again after five seconds.
    fn give_up_connections(&mut self, now_ms: i64) -> bool {
        self.look(now_ms);
        let just = self.to_ms > 0 && (0..SAME_STOP_MS).contains(&(now_ms - self.to_ms));
        just && !std::mem::replace(&mut self.gave_up, true)
    }

    /// A message came that is in the mailbox since `stored_ms`.
    fn mail(&mut self, stored_ms: i64, now_ms: i64) {
        self.look(now_ms);
        let waited = self.to_ms - stored_ms;
        if stored_ms >= self.from_ms && waited >= SIGNAL_IN_VAIN_MS && !std::mem::replace(&mut self.was_late, true) {
            self.in_vain = self.in_vain.saturating_add(1);
        }
    }
}

fn looks() -> std::sync::MutexGuard<'static, Looks> {
    LOOKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The wake-up signal: a message or a call waits for us.
#[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
pub(crate) fn woken() {
    if looks().give_up_connections(crate::call_state::now_ms()) {
        crate::flow_log::info("app", "connections from before the stop given up");
        crate::coord::forget_connections();
        DEAD.fetch_add(1, Ordering::SeqCst);
    }
    look_at_connections();
    crate::connect::notify_woken();
}

pub(crate) fn mail_came(stored_ms: i64) {
    looks().mail(stored_ms, crate::call_state::now_ms());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// The processor slept, with everything on the device.
    Asleep(Duration),
    /// Only this app stood still: the phone paused it.
    Paused(Duration),
}

/// `running` leaves out the time in which the processor slept, `wall` counts it.
fn stop_between(running: Duration, wall: Duration) -> Option<Stop> {
    let paused = running.saturating_sub(LOOK_EVERY);
    if paused >= STOOD_STILL {
        return Some(Stop::Paused(paused));
    }
    let asleep = wall.saturating_sub(running);
    (asleep >= STOOD_STILL).then_some(Stop::Asleep(asleep))
}

/// Odd while [`start`] is in force. A thread of an earlier one sees another number and ends.
static WATCH: AtomicU64 = AtomicU64::new(0);

/// While the app runs, the alarm is put off before it rings: it is for a phone that sleeps.
const PUT_OFF_ALARM: Duration = Duration::from_secs(5 * 60);

fn set_alarm(on: bool) {
    #[cfg(target_os = "android")]
    crate::incoming_call_android::set_alarm(on);
    #[cfg(not(target_os = "android"))]
    let _ = on;
}

/// So many looks without the mailbox, while the app runs, and the lasting notice no longer says "on":
/// three minutes, longer than a change of the network or the way around a block usually takes.
const LOOKS_WITHOUT: u32 = 90;

#[derive(Default)]
struct Connection {
    without: u32,
}

impl Connection {
    /// Something to show only when it changes.
    fn look(&mut self, connected: bool) -> Option<bool> {
        if connected {
            return (std::mem::take(&mut self.without) >= LOOKS_WITHOUT).then_some(true);
        }
        self.without = self.without.saturating_add(1);
        (self.without == LOOKS_WITHOUT).then_some(false)
    }
}

fn show_connected(connected: bool) {
    #[cfg(target_os = "android")]
    crate::incoming_call_android::show_connected(connected);
    #[cfg(not(target_os = "android"))]
    let _ = connected;
}

// ---- The time without the app ----

/// A shorter one is a restart that the person saw, and callers try again.
const WORTH_TELLING_MS: i64 = 10 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyOff {
    /// The phone ended the app, or somebody did in the phone's settings.
    Closed,
    /// The phone was restarted, or the app updated.
    Restart,
    /// A failure of the app.
    Problem,
}

/// The app was not running although nobody had logged out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OffTime {
    pub from_ms: i64,
    pub to_ms: i64,
    pub why: WhyOff,
}

static OFF_TIME: Mutex<Option<OffTime>> = Mutex::new(None);

/// To tell the person, until they put it aside.
pub fn off_time() -> Option<OffTime> {
    *OFF_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn put_off_time_aside() {
    *OFF_TIME.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The answer of `GhalbolOff.opened`.
fn off_time_of(answer: &str) -> Option<OffTime> {
    let mut parts = answer.split('\t');
    let from_ms = parts.next()?.parse().ok()?;
    let to_ms: i64 = parts.next()?.parse().ok()?;
    let why = match parts.next()? {
        "problem" => WhyOff::Problem,
        "restart" => WhyOff::Restart,
        _ => WhyOff::Closed,
    };
    (to_ms.saturating_sub(from_ms) >= WORTH_TELLING_MS).then_some(OffTime { from_ms, to_ms, why })
}

fn note_opened() {
    #[cfg(target_os = "android")]
    let answer = crate::incoming_call_android::account_opened();
    #[cfg(not(target_os = "android"))]
    let answer = String::new();
    if let Some(off) = off_time_of(&answer) {
        let minutes = (off.to_ms - off.from_ms) / 60_000;
        crate::flow_log::warn("app", format!("the app was off for {minutes} min: {:?}", off.why));
        *OFF_TIME.lock().unwrap_or_else(|e| e.into_inner()) = Some(off);
    }
}

/// From unlock to log out: notice stops, and on Android have an alarm end a long sleep.
pub(crate) fn start() {
    let mine = WATCH.load(Ordering::SeqCst) + 1;
    if mine % 2 == 0 || WATCH.compare_exchange(mine - 1, mine, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }
    let watching = std::thread::Builder::new().name("ghalbol_clocks".into()).spawn(move || {
        // Before the first alarm, which notes that the app runs.
        note_opened();
        let mut alarm_set: Option<SystemTime> = None;
        let mut connection = Connection::default();
        // The time without the app, or without the account, is no stop.
        *looks() = Looks::new();
        while WATCH.load(Ordering::SeqCst) == mine {
            // Short sleeps count here, as they do for the alarm.
            if alarm_set.is_none_or(|at| at.elapsed().map_or(true, |t| t > PUT_OFF_ALARM)) {
                set_alarm(true);
                alarm_set = Some(SystemTime::now());
            }
            let (running, wall) = (Instant::now(), SystemTime::now());
            std::thread::sleep(LOOK_EVERY);
            looks().look(crate::call_state::now_ms());
            // A clock that was set only makes us ask once too often.
            match stop_between(running.elapsed(), wall.elapsed().unwrap_or_default()) {
                None => {
                    if let Some(connected) = connection.look(crate::host::delivery_offline_hint().is_none()) {
                        show_connected(connected);
                    }
                    continue;
                }
                Some(Stop::Asleep(t)) => {
                    crate::flow_log::info("app", format!("the device slept for {} s", t.as_secs()))
                }
                Some(Stop::Paused(t)) => {
                    crate::flow_log::warn("app", format!("the phone paused the app for {} s", t.as_secs()));
                    remember_pause(phone_setting());
                }
            }
            alarm_set = None;
            look_at_connections();
        }
        show_connected(true);
        // Log out may have come just before the alarm was set.
        if WATCH.load(Ordering::SeqCst) % 2 == 0 {
            set_alarm(false);
        }
    });
    if let Err(e) = watching {
        crate::flow_log::warn("app", format!("clock thread: {e}"));
    }
}

pub(crate) fn stop() {
    let now = WATCH.load(Ordering::SeqCst);
    if now % 2 == 1 {
        let _ = WATCH.compare_exchange(now, now + 1, Ordering::SeqCst, Ordering::SeqCst);
    }
    set_alarm(false);
}

/// Awake until a mailbox that does not answer is given up. It is asked up to a second after the
/// doubt and looked at once a second. With less the phone sleeps again just before the end, and the
/// next stop begins the question anew.
const ASKING: Duration = Duration::from_secs(crate::delivery_runtime::PULSE_WAIT.as_secs() + 3);

/// After a stop: long enough awake to ask, and the asking.
pub(crate) fn look_at_connections() {
    keep_awake(ASKING);
    crate::connect::ask_for_calls_again();
    doubt_connections();
}

/// Nobody looks at the app and nothing runs that needs speed: upkeep can come less often. A phone
/// also stops apps that work a lot in the background.
pub fn at_rest() -> bool {
    cfg!(target_os = "android")
        && !crate::connect::ui_session::app_ui_visible()
        && crate::p2p::call_active::snapshot().is_none()
        && crate::call_state::first_incoming_ringing().is_none()
}

/// Keep the processor on until what arrived is dealt with. A packet wakes it only for a moment.
pub(crate) fn keep_awake(time: Duration) {
    #[cfg(target_os = "android")]
    crate::incoming_call_android::keep_awake(time);
    #[cfg(not(target_os = "android"))]
    let _ = time;
}

// ---- What the person can do about it ----

/// What Android tells about the app in the background. The makers' own power saving stays unknown:
/// only a pause shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PhoneSetting {
    /// Android leaves the app out of its battery saving.
    Free,
    Saving,
    /// The person or the phone forbade the app to run in the background.
    Forbidden,
}

/// The bits of `GhalbolBattery.state`.
fn phone_state() -> i32 {
    #[cfg(target_os = "android")]
    return crate::incoming_call_android::battery_state();
    #[cfg(not(target_os = "android"))]
    1
}

fn setting_of(state: i32) -> PhoneSetting {
    match state {
        s if s & 2 != 0 => PhoneSetting::Forbidden,
        s if s & 1 != 0 => PhoneSetting::Free,
        _ => PhoneSetting::Saving,
    }
}

/// Google's signal ends a pause when a message or a call waits (`GhalbolWake.java`).
fn signal_wakes(state: i32) -> bool {
    state & 4 == 0
}

fn phone_setting() -> PhoneSetting {
    setting_of(phone_state())
}

/// A pause since the app was opened: 1 with Android's own battery saving on, 2 without it. The
/// second can only come from the maker's.
static PAUSED: AtomicU8 = AtomicU8::new(0);

fn remember_pause(setting: PhoneSetting) {
    PAUSED.fetch_max(if setting == PhoneSetting::Free { 2 } else { 1 }, Ordering::SeqCst);
}

/// What stands in the way of messages and calls while nobody looks at the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    /// Nothing that is known.
    Free,
    /// Android's battery saving, or the background is forbidden.
    Limited,
    /// Android lets the app run, but it was paused: the power saving of the phone's maker.
    Maker,
}

fn standing(setting: PhoneSetting, paused: u8) -> Background {
    match setting {
        PhoneSetting::Free if paused < 2 => Background::Free,
        PhoneSetting::Free => Background::Maker,
        PhoneSetting::Saving | PhoneSetting::Forbidden => Background::Limited,
    }
}

/// The step of telling that is due, as it is remembered afterwards. Only where a pause keeps messages
/// and calls away: the background is forbidden, or no signal can end the pause or has done so. At most once for
/// Android's setting and once for the maker's.
fn step_due(setting: PhoneSetting, signal_wakes: bool, paused: u8, told: u8) -> Option<u8> {
    if signal_wakes && setting != PhoneSetting::Forbidden {
        return None;
    }
    let step = match standing(setting, paused) {
        Background::Free => return None,
        Background::Limited => 1,
        Background::Maker => 2,
    };
    (told < step).then_some(step)
}

/// For the page in Settings.
pub fn background() -> Background {
    standing(phone_setting(), PAUSED.load(Ordering::SeqCst))
}

/// Whether to show that page now by itself. True once: then it counts as shown.
pub fn take_background_notice(app_namespace: &str) -> bool {
    // iOS pauses every app, no setting changes that, and a signal wakes this one (`ios_wake`).
    if cfg!(target_os = "ios") {
        return false;
    }
    let paused = PAUSED.load(Ordering::SeqCst);
    let state = phone_state();
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    let Ok(told) = crate::preferences_v1::background_told_get(&cfg) else {
        return false;
    };
    let Some(step) = step_due(setting_of(state), signal_wakes(state) && looks().in_vain < TOO_OFTEN_IN_VAIN, paused, told) else {
        return false;
    };
    // Not remembered means it would come again each time: then rather not at all.
    crate::preferences_v1::background_told_set(&cfg, step)
        .inspect_err(|e| crate::flow_log::warn("app", format!("background notice: {e}")))
        .is_ok()
}

/// The page where the phone lets the app run: Android's, or the maker's when Android's is fine.
pub fn open_background_settings() {
    #[cfg(target_os = "android")]
    crate::incoming_call_android::open_battery_settings(phone_setting() == PhoneSetting::Free);
    // What was measured before says nothing about the new setting.
    PAUSED.store(0, Ordering::SeqCst);
    looks().in_vain = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_is_told_from_a_sleeping_processor() {
        let s = Duration::from_secs;
        assert_eq!(stop_between(s(2), s(2)), None);
        assert_eq!(stop_between(s(9), s(9)), None, "a busy device");
        assert_eq!(stop_between(s(62), s(62)), Some(Stop::Paused(s(60))));
        assert_eq!(stop_between(s(2), s(302)), Some(Stop::Asleep(s(300))));
        assert_eq!(stop_between(s(32), s(302)), Some(Stop::Paused(s(30))), "both");
        assert_eq!(stop_between(s(2), Duration::ZERO), None, "the clock was set back");
    }

    #[test]
    fn a_signal_after_a_long_stop_gives_the_old_connections_up_once() {
        let s = |s: i64| 1_000_000 + s * 1000;
        let mut looks = Looks::new();
        assert!(!looks.give_up_connections(s(0)), "just opened");
        looks.look(s(2));
        assert!(!looks.give_up_connections(s(40)), "a short stop: they may live");
        assert!(looks.give_up_connections(s(1000)), "the signal comes before the clocks");
        looks.look(s(1001));
        assert!(!looks.give_up_connections(s(1005)), "the next signal leaves the new ones alone");
        looks.look(s(2000));
        assert!(looks.give_up_connections(s(2001)), "the clocks noticed the stop first");
        looks.look(s(3000));
        for t in 3001..3030 {
            looks.look(s(t));
        }
        assert!(!looks.give_up_connections(s(3030)), "the app runs since half a minute");
        looks.look(s(10));
        assert!(!looks.give_up_connections(s(11)), "the clock was set back");
    }

    #[test]
    fn messages_that_no_signal_brought_are_counted_once_for_each_stop() {
        let s = |s: i64| 1_000_000 + s * 1000;
        let mut looks = Looks::new();
        looks.look(s(0));
        looks.mail(s(890), s(900));
        assert_eq!(looks.in_vain, 0, "the signal brought it after ten seconds");
        looks.look(s(902));
        looks.mail(s(1000), s(2000));
        looks.mail(s(1001), s(2001));
        assert_eq!(looks.in_vain, 1);
        looks.look(s(2002));
        looks.mail(s(700), s(3000));
        assert_eq!(looks.in_vain, 1, "it waited since before the stop");
        looks.look(s(3002));
        looks.mail(s(3100), s(4000));
        assert_eq!(looks.in_vain, TOO_OFTEN_IN_VAIN);
    }

    #[test]
    fn a_long_time_without_the_app_is_told_with_its_reason() {
        let told = |answer: &str| off_time_of(answer).map(|off| off.why);
        assert_eq!(told(""), None, "first start, or after a log out");
        assert_eq!(told("1000\t2000\tclosed"), None, "a moment");
        assert_eq!(told("0\t600000\tclosed"), Some(WhyOff::Closed));
        assert_eq!(told("0\t600000\trestart"), Some(WhyOff::Restart));
        assert_eq!(told("0\t600000\tproblem"), Some(WhyOff::Problem));
        assert_eq!(told("600000\t0\tclosed"), None, "the clock was set back");
    }

    #[test]
    fn the_lasting_notice_changes_after_three_minutes_without_a_connection_and_back_at_once() {
        let mut connection = Connection::default();
        for _ in 1..LOOKS_WITHOUT {
            assert_eq!(connection.look(false), None);
        }
        assert_eq!(connection.look(false), Some(false));
        assert_eq!(connection.look(false), None, "once");
        assert_eq!(connection.look(true), Some(true));
        assert_eq!(connection.look(true), None);
        assert_eq!(connection.look(false), None);
        assert_eq!(connection.look(true), None, "a short gap shows nothing");
    }

    #[test]
    fn nobody_is_asked_about_the_battery_where_a_signal_ends_the_pause() {
        use PhoneSetting::*;
        for paused in 0..3 {
            assert_eq!(step_due(Free, true, paused, 0), None);
            assert_eq!(step_due(Saving, true, paused, 0), None);
        }
        assert_eq!(step_due(Forbidden, true, 0, 0), Some(1), "no signal helps against that");
        assert_eq!(standing(Saving, 0), Background::Limited, "but the page in Settings says it");
    }

    #[test]
    fn without_the_signal_the_person_is_told_at_most_twice() {
        use PhoneSetting::*;
        assert_eq!(step_due(Saving, false, 0, 0), Some(1), "at the first start");
        assert_eq!(step_due(Saving, false, 1, 1), None, "no nagging");
        assert_eq!(step_due(Free, false, 0, 0), None, "allowed already");
        assert_eq!(step_due(Free, false, 1, 1), None, "the person changed the setting");
        assert_eq!(step_due(Free, false, 2, 1), Some(2), "it did not help: the maker's page");
        assert_eq!(step_due(Free, false, 2, 2), None);
    }

    #[test]
    fn the_bits_of_the_phone_are_read() {
        assert_eq!(setting_of(0), PhoneSetting::Saving);
        assert_eq!(setting_of(1), PhoneSetting::Free);
        assert_eq!(setting_of(3), PhoneSetting::Forbidden);
        assert!(signal_wakes(1));
        assert!(!signal_wakes(4));
    }
}
