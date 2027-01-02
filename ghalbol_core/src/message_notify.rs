//! New-message notifications: one per chat, replaced by each newer message and removed when
//! that chat is opened. Fired from `dm_event_handler` only when inbound mail bumps unread
//! (new, not a poll replay, and not read in the open room). The body names what arrived —
//! message text never leaves the app UI. A call nobody answered leaves one of its own beside it.
//! A tap on either opens the chat (`take_tapped_chat`). On a computer the title counts what came:
//! "Asha (3)".

/// What arrived, for the notification body.
#[derive(Clone, Copy)]
pub(crate) enum Arrived {
    Text,
    Voice,
    File,
}

impl Arrived {
    /// In the language the person chose (`i18n::set_current`).
    fn body(self) -> String {
        crate::i18n::tc(match self {
            Arrived::Text => "notify_new_message",
            Arrived::Voice => "notify_voice_message",
            Arrived::File => "notify_file",
        })
    }
}

/// `sender_pk` sent something the user has not seen yet.
pub(crate) fn notify_inbound(sender_pk: &str, arrived: Arrived) {
    let pk = sender_pk.trim();
    if pk.is_empty() {
        return;
    }
    if contact_of(pk).is_some_and(|c| c.is_muted()) {
        return;
    }
    #[cfg(test)]
    test_tally_inbound(pk);
    let title = crate::host::peer_display_name(pk);
    show(pk, &title, &arrived.body());
}

/// Held while a notice is built and shown, so that none with a field slips in after
/// [`take_replies`].
static SHOWING: Mutex<()> = Mutex::new(());

fn show(pk: &str, title: &str, body: &str) {
    let _one = SHOWING.lock().unwrap_or_else(|e| e.into_inner());
    imp::show(pk, title, body);
}

/// The app was locked or handed to somebody else, or an account was blocked: notices on the screen no longer offer
/// to answer.
/// What is typed there would be refused, but look as if it had gone.
pub(crate) fn take_replies() {
    let _one = SHOWING.lock().unwrap_or_else(|e| e.into_inner());
    imp::take_replies();
}

fn contact_of(pk: &str) -> Option<crate::contacts_v1::SavedContact> {
    let ns = crate::dm_event_handler::active_app_namespace()?;
    crate::contacts_v1::find_by_public_key(&ns, pk).ok().flatten()
}

/// Whether the notice of a message from `pk` offers to answer it: not while the app is locked or
/// somebody else holds the device.
#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
pub(crate) fn may_reply(pk: &str) -> bool {
    !crate::host::app_locked()
        && !crate::host::names_only_one()
        && contact_of(pk).is_some_and(|c| c.is_known)
        && crate::dm_event_handler::active_app_namespace().is_some_and(|ns| !crate::contacts_v1::is_blocked(&ns, pk))
}

/// The person typed `text` into the notice of the chat with `pk`.
#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
pub(crate) fn reply_from_notice(pk: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let sent = if may_reply(pk) { crate::host::send_text(pk, text) } else { Err("not unlocked".into()) };
    match sent {
        Ok(()) => clear_for_peer(pk),
        Err(e) => {
            crate::flow_log::warn("DM/notify", format!("not sent from the notice: {e}"));
            // The notice comes back, or it would look as if the answer had gone.
            show(pk, &crate::host::peer_display_name(pk), &Arrived::Text.body());
        }
    }
}

/// A call from `caller_pk` rang and was not answered.
pub(crate) fn notify_missed_call(caller_pk: &str, video: bool, at_ms: i64) {
    let pk = caller_pk.trim();
    if pk.is_empty() {
        return;
    }
    // On a phone the open chat is in front of the person and shows the call.
    #[cfg(target_os = "android")]
    if crate::connect::ui_session::app_ui_visible()
        && crate::p2p::live_foreground_peer_pk().is_some_and(|open| open.eq_ignore_ascii_case(pk))
    {
        return;
    }
    #[cfg(test)]
    test_tally_inbound(&missed_call_key(pk));
    let body = crate::i18n::tc(if video { "msg_call_missed_video" } else { "msg_call_missed_voice" });
    imp::show_missed_call(pk, &crate::host::peer_display_name(pk), &body, at_ms);
}

/// A missed call and a new message from the same person stand side by side.
#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
fn missed_call_key(pk: &str) -> String {
    format!("call:{pk}")
}

/// The chat whose notification was tapped, until the app opens it. That can be after the password.
/// Empty: a bundle with notifications of several chats.
static TAPPED: Mutex<Option<String>> = Mutex::new(None);

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
pub(crate) fn chat_tapped(peer_pk: &str) {
    *TAPPED.lock().unwrap_or_else(|e| e.into_inner()) = Some(peer_pk.trim().to_string());
}

pub(crate) fn take_tapped_chat() -> Option<String> {
    TAPPED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// What another app handed over, until the app asks who gets it. That can be after the password.
static SHARED: Mutex<Option<crate::host::Shared>> = Mutex::new(None);

#[cfg(target_os = "android")]
pub(crate) fn shared_with_us(shared: crate::host::Shared) {
    *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = Some(shared);
}

pub(crate) fn take_shared() -> Option<crate::host::Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

#[cfg(test)]
use std::collections::HashMap;
use std::sync::Mutex;
#[cfg(test)]
use std::sync::OnceLock;

#[cfg(test)]
static TEST_INBOUND_NOTIFY: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();

#[cfg(test)]
fn test_inbound_notify_mx() -> &'static Mutex<HashMap<String, u32>> {
    TEST_INBOUND_NOTIFY.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(test)]
fn test_tally_inbound(pk: &str) {
    let key = pk.to_ascii_lowercase();
    if let Ok(mut g) = test_inbound_notify_mx().lock() {
        *g.entry(key).or_insert(0) += 1;
    }
}

#[cfg(test)]
pub(crate) fn test_inbound_notify_count(pk: &str) -> u32 {
    let key = pk.trim().to_ascii_lowercase();
    test_inbound_notify_mx()
        .lock()
        .ok()
        .and_then(|g| g.get(&key).copied())
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn test_reset_inbound_notify_counts() {
    if let Ok(mut g) = test_inbound_notify_mx().lock() {
        g.clear();
    }
}

/// The chat with `peer_pk` is open: its notification is no longer news.
pub(crate) fn clear_for_peer(peer_pk: &str) {
    let pk = peer_pk.trim();
    if !pk.is_empty() {
        imp::clear(pk);
    }
}

/// Android `NotificationManager.notify` id for one chat (stable FNV-1a).
#[cfg(any(test, target_os = "android"))]
pub(crate) fn android_message_notification_id(pk: &str) -> i32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in pk.trim().to_ascii_lowercase().bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    72_000 + (h % 10_000) as i32
}

/// The same for the missed call from this person.
#[cfg(any(test, target_os = "android"))]
pub(crate) fn android_missed_call_notification_id(pk: &str) -> i32 {
    android_message_notification_id(pk) + 10_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missed_call_does_not_replace_a_message() {
        let pk = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        assert_ne!(android_message_notification_id(pk), android_missed_call_notification_id(pk));
        assert!((82_000..92_000).contains(&android_missed_call_notification_id(pk)));
    }

    #[test]
    fn android_message_id_is_case_insensitive_and_stable() {
        let pk = "0305B1B0D27745E0A38A7254EA100ABC38857B51DED2AC7EA88D3063FB8DA21784";
        let a = android_message_notification_id(pk);
        let b = android_message_notification_id(&pk.to_ascii_lowercase());
        assert_eq!(a, b);
        assert!((72_000..82_000).contains(&a));
        assert_ne!(
            android_message_notification_id(pk),
            android_message_notification_id(
                "0200000000000000000000000000000000000000000000000000000000000001"
            )
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
mod imp {
    use crate::desktop_notice::{self, Click, Kind, Notice};

    fn key(pk: &str) -> String {
        pk.to_ascii_lowercase()
    }

    pub fn show(pk: &str, title: &str, body: &str) {
        show_as(key(pk), pk, title, body, Kind::Message);
    }

    pub fn show_missed_call(pk: &str, title: &str, body: &str, _at_ms: i64) {
        show_as(super::missed_call_key(&key(pk)), pk, title, body, Kind::MissedCall);
    }

    fn show_as(slot: String, pk: &str, title: &str, body: &str, kind: Kind) {
        let reply = (kind == Kind::Message && super::may_reply(pk)).then(|| crate::i18n::tc("reply"));
        desktop_notice::show(
            slot,
            Notice {
                kind,
                title: title.to_string(),
                body: body.to_string(),
                click: Click::Chat(key(pk)),
                reply,
            },
        );
    }

    pub fn clear(pk: &str) {
        desktop_notice::close(&key(pk));
        desktop_notice::close(&super::missed_call_key(&key(pk)));
    }

    pub fn take_replies() {
        desktop_notice::take_replies();
    }
}

#[cfg(all(target_os = "android", not(test)))]
mod imp {
    pub fn show(pk: &str, title: &str, body: &str) {
        if let Err(e) = crate::incoming_call_android::post_message(pk, title, body) {
            crate::flow_log::warn("DM/notify", format!("android message notify failed: {e}"));
        }
    }

    pub fn show_missed_call(pk: &str, title: &str, body: &str, at_ms: i64) {
        if let Err(e) = crate::incoming_call_android::post_missed_call(pk, title, body, at_ms) {
            crate::flow_log::warn("call", format!("android missed call notify failed: {e}"));
        }
    }

    pub fn clear(pk: &str) {
        crate::incoming_call_android::cancel_chat(pk);
    }

    pub fn take_replies() {
        if let Err(e) = crate::incoming_call_android::take_replies() {
            crate::flow_log::warn("DM/notify", format!("notices still offer an answer: {e}"));
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", all(target_os = "android", not(test)))))]
mod imp {
    pub fn show(_pk: &str, _title: &str, _body: &str) {}

    pub fn show_missed_call(_pk: &str, _title: &str, _body: &str, _at_ms: i64) {}

    pub fn clear(_pk: &str) {}

    pub fn take_replies() {}
}
