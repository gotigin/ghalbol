//! What a tapped notice asks of the running app, until its next poll.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static CALL: AtomicBool = AtomicBool::new(false);
static UNLOCK: AtomicBool = AtomicBool::new(false);
static RAISE: Mutex<Option<String>> = Mutex::new(None);

#[cfg(target_os = "linux")]
pub(crate) fn call_tapped() {
    CALL.store(true, Ordering::Release);
}

pub(crate) fn take_incoming_call_wake() -> bool {
    CALL.swap(false, Ordering::AcqRel)
}

#[cfg(target_os = "linux")]
pub(crate) fn unlock_tapped() {
    UNLOCK.store(true, Ordering::Release);
}

pub(crate) fn take_unlock_wake() -> bool {
    UNLOCK.swap(false, Ordering::AcqRel)
}

/// `token` is the compositor's permission to come to the front, empty when there is none.
#[cfg(target_os = "linux")]
pub(crate) fn raise_window(token: String) {
    *RAISE.lock().unwrap_or_else(|e| e.into_inner()) = Some(token);
}

pub(crate) fn take_window_raise() -> Option<String> {
    RAISE.lock().unwrap_or_else(|e| e.into_inner()).take()
}
