//! How often this device asks for the password (`kept_open.rs`), and who has locked it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

pub use crate::kept_open::AskPassword;
use crate::kept_open::{self, Left};

use super::{UnlockedSession, cfg};

/// [`AskPassword::Away`] asks after this time.
const AWAY: Duration = Duration::from_secs(5 * 60);

/// The person tapped **Lock** and has not opened the app since.
static LOCKED: AtomicBool = AtomicBool::new(false);

/// When the app left the screen. The first clock stands still while a phone sleeps, the second can
/// be set by hand: the one that says more counts.
static LEFT_AT: Mutex<Option<(Instant, SystemTime)>> = Mutex::new(None);

pub fn ask_password(app_namespace: &str) -> AskPassword {
    kept_open::ask(&cfg(app_namespace))
}

/// Whether the account opens by itself when the app starts; its window may still ask.
pub fn opens_by_itself(app_namespace: &str) -> bool {
    kept_open::opens_by_itself(ask_password(app_namespace))
}

/// The system's key store can ask the person something: not on the thread that draws.
pub fn set_ask_password(app_namespace: &str, ask: AskPassword) -> Result<(), String> {
    let id = crate::session_runtime::unlocked_identity_clone()?;
    kept_open::set_ask(&cfg(app_namespace), app_namespace, ask, &id)
}

/// **Lock** holds until the password, the key or the fingerprint opens the app, also when its window
/// is closed or the app ends meanwhile.
pub fn hold_lock(app_namespace: &str) {
    LOCKED.store(true, Ordering::SeqCst);
    super::note_used(app_namespace);
    kept_open::leave(&cfg(app_namespace), Left::Locked);
}

/// Somebody else may hold the device: should the app end now, the next window asks.
pub(super) fn hold_next_window(app_namespace: &str) {
    kept_open::leave(&cfg(app_namespace), Left::Locked);
}

/// The person has just opened the app with the password, the key or the fingerprint.
pub fn opened_by_person(app_namespace: &str) {
    LOCKED.store(false, Ordering::SeqCst);
    super::note_used(app_namespace);
    let cfg = cfg(app_namespace);
    kept_open::leave(&cfg, Left::Open);
    if !kept_open::opens_by_itself(kept_open::ask(&cfg)) {
        return;
    }
    let Ok(id) = crate::session_runtime::unlocked_identity_clone() else { return };
    let namespace = app_namespace.to_string();
    std::thread::spawn(move || kept_open::mend(&cfg, &namespace, &id));
}

/// No account is open any more.
pub(super) fn forget_lock() {
    LOCKED.store(false, Ordering::SeqCst);
}

/// Nothing reaches this device until the password is typed, also after a restart.
pub fn log_out(app_namespace: &str) {
    kept_open::leave(&cfg(app_namespace), Left::LoggedOut);
    super::lock();
}

/// The app starts: open the account if its key is kept here. [`new_window_is_locked`] tells then
/// whether the window still does.
pub fn open_without_password(app_namespace: &str) -> Option<UnlockedSession> {
    if let Some(running) = super::running_session(app_namespace) {
        return Some(running);
    }
    let (id, left) = kept_open::open(&cfg(app_namespace), app_namespace)?;
    let session = super::identity::install_unlocked(app_namespace, id);
    LOCKED.store(left == Left::Locked, Ordering::SeqCst);
    session.inspect_err(|e| crate::flow_log::warn("Storage", format!("not opened: {e}"))).ok()
}

/// The app leaves the screen.
pub fn note_away() {
    *left_at() = Some((Instant::now(), SystemTime::now()));
}

/// The app is back. True if it was away for so long that this device asks for the password.
pub fn back_from_away(app_namespace: &str) -> bool {
    let long = left_at().take().is_some_and(|(at, clock)| {
        at.elapsed().max(clock.elapsed().unwrap_or_default()) >= AWAY
    });
    long && ask_password(app_namespace) == AskPassword::Away
}

fn left_at() -> std::sync::MutexGuard<'static, Option<(Instant, SystemTime)>> {
    LEFT_AT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a new window of the running app asks for the password. Not because Android closed the
/// last one: only after **Lock**, a long time away, or while somebody else may hold the device.
pub fn new_window_is_locked(app_namespace: &str) -> bool {
    if back_from_away(app_namespace) {
        hold_lock(app_namespace);
    }
    LOCKED.load(Ordering::SeqCst) || super::names_only_one()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::tests::Isolate;
    use crate::host::*;

    /// As if the process had ended.
    fn restart(ns: &str) -> Option<UnlockedSession> {
        lock();
        name_only(None);
        assert!(!session_unlocked());
        open_without_password(ns)
    }

    #[test]
    fn a_new_window_asks_only_after_a_lock_or_a_long_time_away() {
        let _iso = Isolate::new();
        let ns = "test.host.window";
        unlock_with_options(ns, "river lamp", None, None).unwrap();
        note_away();
        assert!(!new_window_is_locked(ns));
        hold_lock(ns);
        assert!(new_window_is_locked(ns));
        opened_by_person(ns);
        name_only(Some("ab"));
        assert!(new_window_is_locked(ns), "somebody else may hold the device");
        name_only(None);

        let long_ago = || *left_at() = Some((Instant::now(), SystemTime::now() - AWAY));
        long_ago();
        assert!(!new_window_is_locked(ns), "only for who chose it");
        set_ask_password(ns, AskPassword::Away).unwrap();
        note_away();
        assert!(!new_window_is_locked(ns));
        long_ago();
        assert!(new_window_is_locked(ns));
        assert!(new_window_is_locked(ns), "until somebody opens it");
        opened_by_person(ns);
        assert!(!new_window_is_locked(ns));
    }

    #[test]
    fn a_device_asks_unless_the_person_said_no() {
        let _iso = Isolate::new();
        let ns = "test.host.never";
        let me = unlock_with_options(ns, "river lamp", Some("ed25519"), None).unwrap().identity_wire;
        assert_eq!(ask_password(ns), AskPassword::Start);
        assert!(restart(ns).is_none(), "the key is kept from the first opening on");
        unlock(ns, "river lamp").unwrap();
        for ask in [AskPassword::Start, AskPassword::Away] {
            set_ask_password(ns, ask).unwrap();
            opened_by_person(ns);
            assert_eq!(restart(ns).unwrap().identity_wire, me, "messages and calls arrive");
            assert!(new_window_is_locked(ns), "and the window asks");
            opened_by_person(ns);
            assert!(!new_window_is_locked(ns));
        }
        set_ask_password(ns, AskPassword::Never).unwrap();
        assert_eq!(restart(ns).unwrap().identity_wire, me);
        assert!(!new_window_is_locked(ns));

        // A new password changes nothing about it.
        change_password(ns, "river lamp", "sea").unwrap();
        assert!(restart(ns).is_some());

        hold_lock(ns);
        assert!(restart(ns).is_some(), "messages arrive");
        assert!(new_window_is_locked(ns), "and the window asks");
        opened_by_person(ns);
        assert!(restart(ns).is_some());
        assert!(!new_window_is_locked(ns));

        // Handed to somebody with one chat open.
        name_only(Some("ab"));
        assert!(restart(ns).is_some());
        assert!(new_window_is_locked(ns));
        opened_by_person(ns);

        log_out(ns);
        assert!(restart(ns).is_none());
        unlock(ns, "sea").unwrap();
        opened_by_person(ns);
        assert!(restart(ns).is_some());

        set_ask_password(ns, AskPassword::Start).unwrap();
        log_out(ns);
        assert!(restart(ns).is_none(), "off because the person wants it so");
    }

    #[test]
    fn the_same_account_from_its_file_keeps_the_choice() {
        let _iso = Isolate::new();
        let ns = "test.host.same";
        unlock_with_options(ns, "one", None, None).unwrap();
        let file = std::fs::read_to_string(crate::storage::keystore_v1_path(&cfg(ns)).unwrap()).unwrap();
        for ask in [AskPassword::Away, AskPassword::Never] {
            set_ask_password(ns, ask).unwrap();
            start_over(ns, || import_keystore(ns, "one", &file)).unwrap();
            assert_eq!(ask_password(ns), ask);
        }
        assert!(restart(ns).is_some());
        start_over(ns, || unlock_with_options(ns, "two", None, None)).unwrap();
        assert_eq!(ask_password(ns), AskPassword::Start);
    }

    #[test]
    fn a_kept_key_opens_only_its_own_account_and_is_kept_anew_when_lost() {
        let _iso = Isolate::new();
        let ns = "test.host.kept";
        unlock_with_options(ns, "one", None, None).unwrap();
        set_ask_password(ns, AskPassword::Never).unwrap();

        crate::device_key::lose_for_test(ns);
        assert!(restart(ns).is_none());
        unlock(ns, "one").unwrap();
        let id = crate::session_runtime::unlocked_identity_clone().unwrap();
        kept_open::mend(&cfg(ns), ns, &id);
        assert!(restart(ns).is_some());

        // Another account in its place.
        let old = std::fs::read(crate::storage::keystore_v1_path(&cfg(ns)).unwrap()).unwrap();
        start_over(ns, || unlock_with_options(ns, "two", None, None)).unwrap();
        assert_eq!(ask_password(ns), AskPassword::Start);
        assert!(restart(ns).is_none());
        unlock(ns, "two").unwrap();
        set_ask_password(ns, AskPassword::Never).unwrap();
        std::fs::write(crate::storage::keystore_v1_path(&cfg(ns)).unwrap(), old).unwrap();
        assert!(restart(ns).is_none());
        unlock(ns, "one").unwrap();
        delete_identity(ns, "one").unwrap();
        assert!(restart(ns).is_none());
        assert_eq!(ask_password(ns), AskPassword::Start);
    }
}
