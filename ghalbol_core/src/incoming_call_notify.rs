//! The notice of an incoming call: one per call, gone when it is answered, declined or over.

#[cfg(target_os = "linux")]
mod linux {
    use crate::linux_notice::{self, Click, Notice};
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
        linux_notice::show(
            SLOT.into(),
            Notice {
                title: crate::i18n::tc("notify_incoming_call"),
                body: crate::i18n::tfc("notify_calling_tap_desktop", &[("name", &name)]),
                urgent: true,
                counted: false,
                sound: Some("phone-incoming-call"),
                category: "call.incoming",
                click: Click::Call,
                reply: None,
            },
        );
    }

    pub fn dismiss() {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if active.take().is_some() {
            linux_notice::close(SLOT);
        }
    }
}

#[cfg(target_os = "linux")]
pub fn show_incoming_call(peer_public_key_hex: &str, call_id: &str) {
    linux::show(peer_public_key_hex, call_id);
}

#[cfg(target_os = "linux")]
pub fn dismiss_incoming_call() {
    linux::dismiss();
}

#[cfg(target_os = "android")]
pub fn show_incoming_call(peer_public_key_hex: &str, call_id: &str) {
    crate::incoming_call_android::show(peer_public_key_hex, call_id);
}

#[cfg(target_os = "android")]
pub fn dismiss_incoming_call() {
    crate::incoming_call_android::dismiss();
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn show_incoming_call(_peer_public_key_hex: &str, _call_id: &str) {}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn dismiss_incoming_call() {}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::linux::is_new;

    #[test]
    fn a_call_has_one_notice() {
        let mut active = None;
        assert!(!is_new("  ", &mut active));
        assert!(is_new("call-abc", &mut active));
        assert!(!is_new("call-abc", &mut active));
        assert!(is_new("call-xyz", &mut active));
    }
}
