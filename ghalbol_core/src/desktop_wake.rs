//! What a tapped notice, or a second copy of the app, asks of the running app, until its next poll.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static CALL: AtomicBool = AtomicBool::new(false);
static UNLOCK: AtomicBool = AtomicBool::new(false);
static RAISE: Mutex<Option<String>> = Mutex::new(None);

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
pub(crate) fn call_tapped() {
    CALL.store(true, Ordering::Release);
}

pub(crate) fn take_incoming_call_wake() -> bool {
    CALL.swap(false, Ordering::AcqRel)
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
pub(crate) fn unlock_tapped() {
    UNLOCK.store(true, Ordering::Release);
}

pub(crate) fn take_unlock_wake() -> bool {
    UNLOCK.swap(false, Ordering::AcqRel)
}

/// `token` is the compositor's permission to come to the front, empty when there is none.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
pub(crate) fn raise_window(token: String) {
    #[cfg(target_os = "windows")]
    crate::windows_window::raise();
    #[cfg(target_os = "macos")]
    crate::mac_app::raise();
    *RAISE.lock().unwrap_or_else(|e| e.into_inner()) = Some(token);
}

pub(crate) fn take_window_raise() -> Option<String> {
    RAISE.lock().unwrap_or_else(|e| e.into_inner()).take()
}
