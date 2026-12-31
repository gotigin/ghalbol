//! What the call on this device has to do without: a speaker, a microphone or both.
//!
//! A call goes on without them, because both people can still see each other, and a device may be
//! connected at any time. The call screen says what is missing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Side {
    /// No device opens, or the one that did stays silent.
    failed: AtomicBool,
    /// The sound system has no device and swallows the sound itself.
    only_dummy: AtomicBool,
}

impl Side {
    fn missing(&self) -> bool {
        self.failed.load(Ordering::Relaxed) || self.only_dummy.load(Ordering::Relaxed)
    }
}

/// Filled in by the threads that own a call's devices.
#[derive(Default)]
pub struct MissingSound {
    speaker: Side,
    mic: Side,
}

impl MissingSound {
    pub(super) fn speaker_failed(&self, failed: bool) {
        self.speaker.failed.store(failed, Ordering::Relaxed);
    }

    pub(super) fn mic_failed(&self, failed: bool) {
        self.mic.failed.store(failed, Ordering::Relaxed);
    }

    #[cfg(any(test, target_os = "linux"))]
    pub(super) fn only_dummies(&self, speaker: bool, mic: bool) {
        self.speaker.only_dummy.store(speaker, Ordering::Relaxed);
        self.mic.only_dummy.store(mic, Ordering::Relaxed);
    }

    pub fn speaker(&self) -> bool {
        self.speaker.missing()
    }

    pub fn mic(&self) -> bool {
        self.mic.missing()
    }
}

/// The newest call. One call's devices may still be closing while the next one opens them.
static CALL: Mutex<Option<(String, Arc<MissingSound>)>> = Mutex::new(None);

pub(crate) fn begin(call_id: &str, missing: Arc<MissingSound>) {
    *CALL.lock().unwrap_or_else(|e| e.into_inner()) = Some((call_id.to_string(), missing));
}

/// What is missing in this call: a speaker, a microphone.
pub(crate) fn of(call_id: &str) -> (bool, bool) {
    let call = CALL.lock().unwrap_or_else(|e| e.into_inner());
    call.as_ref()
        .filter(|(id, _)| id == call_id)
        .map_or((false, false), |(_, missing)| (missing.speaker(), missing.mic()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_call_is_told() {
        let first = Arc::new(MissingSound::default());
        begin("missing-1", Arc::clone(&first));
        first.speaker_failed(true);
        assert_eq!(of("missing-1"), (true, false));
        begin("missing-2", Arc::default());
        assert_eq!(of("missing-1"), (false, false));
        assert_eq!(of("missing-2"), (false, false));
    }

    #[test]
    fn a_dummy_and_a_device_that_fails_are_separate() {
        let missing = MissingSound::default();
        missing.only_dummies(true, true);
        missing.speaker_failed(true);
        missing.speaker_failed(false);
        assert!(missing.speaker() && missing.mic());
        missing.only_dummies(false, false);
        assert!(!missing.speaker() && !missing.mic());
    }
}
