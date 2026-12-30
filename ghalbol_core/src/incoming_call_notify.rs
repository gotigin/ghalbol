//! The notice of an incoming call: one per call, gone when it is answered, declined or over.

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod desktop {
    use crate::desktop_notice::{self, Click, Kind, Notice};
    use std::sync::Mutex;

    const SLOT: &str = "call";
    /// The call whose notice is up.
    static ACTIVE: Mutex<Option<String>> = Mutex::new(None);

    /// False for a call that has its notice already.
    pub(super) fn is_new(call_id: &str, active: &mut Option<String>) -> bool {
        let call_id = call_id.trim();
        if call_id.is_empty() || active.as_deref() == Some(call_id) {
            return false;
        }
        *active = Some(call_id.to_string());
        true
    }

    pub fn show(peer_public_key_hex: &str, call_id: &str) {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if !is_new(call_id, &mut active) {
            return;
        }
        let name = crate::host::peer_display_name(peer_public_key_hex);
        desktop_notice::show(
            SLOT.into(),
            Notice {
                kind: Kind::Call,
                title: crate::call_state::incoming_title(crate::call_state::peer_call_video_enabled(peer_public_key_hex)),
                body: crate::i18n::tfc("notify_calling_tap_desktop", &[("name", &name)]),
                click: Click::Call,
                reply: None,
            },
        );
    }

    pub fn dismiss() {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if active.take().is_some() {
            desktop_notice::close(SLOT);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn show_incoming_call(peer_public_key_hex: &str, call_id: &str) {
    desktop::show(peer_public_key_hex, call_id);
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn dismiss_incoming_call() {
    desktop::dismiss();
}

#[cfg(target_os = "ios")]
pub fn show_incoming_call(peer_public_key_hex: &str, call_id: &str) {
    crate::ios_calls::show(peer_public_key_hex, call_id);
}

/// Apple's page stays while the call goes on; it looks what became of it.
#[cfg(target_os = "ios")]
pub fn dismiss_incoming_call() {
    crate::ios_calls::look();
}

#[cfg(target_os = "android")]
pub fn show_incoming_call(peer_public_key_hex: &str, call_id: &str) {
    crate::incoming_call_android::show(peer_public_key_hex, call_id);
}

#[cfg(target_os = "android")]
pub fn dismiss_incoming_call() {
    crate::incoming_call_android::dismiss();
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android")))]
pub fn show_incoming_call(_peer_public_key_hex: &str, _call_id: &str) {}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android")))]
pub fn dismiss_incoming_call() {}

#[cfg(all(test, any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod tests {
    use super::desktop::is_new;

    #[test]
    fn a_call_has_one_notice() {
        let mut active = None;
        assert!(!is_new("  ", &mut active));
        assert!(is_new("call-abc", &mut active));
        assert!(!is_new("call-abc", &mut active));
        assert!(is_new("call-xyz", &mut active));
    }
}
