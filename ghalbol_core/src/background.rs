//! The app while nobody looks at it: how to notice that the device stood still, and what to save.
//!
//! A connection for messages and calls only helps if the app may run. Phones stop apps in two ways:
//! the processor sleeps (an arriving packet wakes it), or the phone pauses the app alone, although
//! its service runs. Both end without anybody telling us, and the connections may be dead by then.
//! [`watch`] notices it by the clocks and has them looked at.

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

/// From unlock to log out: notice stops, and on Android have an alarm end a long sleep.
pub(crate) fn start() {
    let mine = WATCH.load(Ordering::SeqCst) + 1;
    if mine % 2 == 0 || WATCH.compare_exchange(mine - 1, mine, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }
    let watching = std::thread::Builder::new().name("ghalbol_clocks".into()).spawn(move || {
        let mut alarm_set: Option<SystemTime> = None;
        while WATCH.load(Ordering::SeqCst) == mine {
            // Short sleeps count here, as they do for the alarm.
            if alarm_set.is_none_or(|at| at.elapsed().map_or(true, |t| t > PUT_OFF_ALARM)) {
                set_alarm(true);
                alarm_set = Some(SystemTime::now());
            }
            let (running, wall) = (Instant::now(), SystemTime::now());
            std::thread::sleep(LOOK_EVERY);
            // A clock that was set only makes us ask once too often.
            match stop_between(running.elapsed(), wall.elapsed().unwrap_or_default()) {
                None => continue,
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
    /// The same, on a phone whose maker is known to pause apps as soon as the screen is off.
    SavingStrict,
    /// The person or the phone forbade the app to run in the background.
    Forbidden,
}

fn phone_setting() -> PhoneSetting {
    #[cfg(target_os = "android")]
    let state = crate::incoming_call_android::battery_state();
    #[cfg(not(target_os = "android"))]
    let state = 1;
    // The bits of `GhalbolBattery.state`.
    match state {
        s if s & 2 != 0 => PhoneSetting::Forbidden,
        s if s & 1 != 0 => PhoneSetting::Free,
        s if s & 4 != 0 => PhoneSetting::SavingStrict,
        _ => PhoneSetting::Saving,
    }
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
        PhoneSetting::Saving | PhoneSetting::SavingStrict | PhoneSetting::Forbidden => Background::Limited,
    }
}

/// The step of telling that is due, as it is remembered afterwards. Only after a real stop, or before
/// the first one on a phone that is known for it: there no message comes while the screen is off. At
/// most once for Android's setting and once for the maker's.
fn step_due(setting: PhoneSetting, paused: u8, told: u8) -> Option<u8> {
    let step = match standing(setting, paused) {
        Background::Free => return None,
        Background::Limited if setting == PhoneSetting::Saving && paused == 0 => return None,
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
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    let Ok(told) = crate::preferences_v1::background_told_get(&cfg) else {
        return false;
    };
    let Some(step) = step_due(phone_setting(), paused, told) else {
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
    fn a_phone_known_for_pausing_apps_is_told_before_the_first_pause() {
        use PhoneSetting::*;
        assert_eq!(step_due(SavingStrict, 0, 0), Some(1), "at the first start");
        assert_eq!(step_due(SavingStrict, 0, 1), None, "once");
        assert_eq!(step_due(SavingStrict, 1, 1), None, "also when it then happens");
        assert_eq!(step_due(Free, 0, 0), None, "allowed already");
        assert_eq!(step_due(Free, 2, 1), Some(2), "allowed, and still paused");
        assert_eq!(standing(SavingStrict, 0), Background::Limited);
    }

    #[test]
    fn the_person_is_told_only_after_a_real_stop_and_at_most_twice() {
        use PhoneSetting::*;
        assert_eq!(step_due(Free, 0, 0), None);
        assert_eq!(step_due(Saving, 0, 0), None, "nothing happened yet");
        assert_eq!(step_due(Saving, 1, 0), Some(1));
        assert_eq!(step_due(Saving, 1, 1), None, "no nagging");
        assert_eq!(step_due(Free, 1, 1), None, "the person changed the setting");
        assert_eq!(step_due(Free, 2, 1), Some(2), "it did not help: the maker's page");
        assert_eq!(step_due(Free, 2, 2), None);
        assert_eq!(step_due(Forbidden, 0, 0), Some(1));
        assert_eq!(standing(Saving, 0), Background::Limited, "but the page in Settings says it");
    }
}
