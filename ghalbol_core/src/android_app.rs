//! The Java VM and the activity on the screen now.
//!
//! `ndk_context` keeps what it was given first, and other crates read it there. The process can
//! outlive an activity: the background service keeps it when the person swipes the app away, and
//! opening the app again makes a new one. Our own calls (the opening link, permissions, the
//! fingerprint, other apps) need that one.

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};

static VM: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ACTIVITY: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

pub(crate) struct AndroidApp {
    vm: *mut c_void,
    activity: *mut c_void,
}

impl AndroidApp {
    pub(crate) fn vm(&self) -> *mut c_void {
        self.vm
    }

    pub(crate) fn context(&self) -> *mut c_void {
        self.activity
    }
}

/// `activity` is a global reference that is never deleted.
pub(crate) fn set(vm: *mut c_void, activity: *mut c_void) {
    VM.store(vm, Ordering::Release);
    ACTIVITY.store(activity, Ordering::Release);
}

/// Only after `call_media::android_p2p_context_ready()`.
pub(crate) fn current() -> AndroidApp {
    AndroidApp {
        vm: VM.load(Ordering::Acquire),
        activity: ACTIVITY.load(Ordering::Acquire),
    }
}
