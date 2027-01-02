use super::chat_room_session::freeze_open_chat_room_session;
use super::notify::{drop_pending_call_invite, notify_dm_presence_wake};
use super::session::SessionState;
use super::types::{GossipChatEvent, OutboundCmd, READ_ACK_CATCHUP_THROTTLE_MS, SessionPeer};

/// `[algorithm:]public_key_hex`, as stored on contacts.
type ContactPk = String;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

static LIVE_FOREGROUND_PEER: OnceLock<RwLock<Option<ContactPk>>> = OnceLock::new();
static LAST_ROOM_PEER: OnceLock<RwLock<Option<ContactPk>>> = OnceLock::new();

#[inline]
pub(crate) fn platform_incoming_call_show(peer_pk: &str, call_id: &str) {
    // The open app rings too: only its notice is not needed.
    #[cfg(target_os = "android")]
    crate::incoming_call_android::start_ringing();
    if app_ui_visible() && !window_behind() {
        return;
    }
    crate::incoming_call_notify::show_incoming_call(peer_pk, call_id);
}

#[inline]
pub(crate) fn platform_incoming_call_dismiss() {
    crate::incoming_call_notify::dismiss_incoming_call();
}

pub(crate) fn on_local_call_signal_sent(call_id: &str, kind: crate::call_sig_v1::CallSigKind) {
    match kind {
        crate::call_sig_v1::CallSigKind::Hangup | crate::call_sig_v1::CallSigKind::Reject => {
            platform_incoming_call_dismiss();
            drop_pending_call_invite(call_id);
        }
        crate::call_sig_v1::CallSigKind::Accept => {
            platform_incoming_call_dismiss();
        }
        _ => {}
    }
}

fn live_foreground_peer_mx() -> &'static RwLock<Option<ContactPk>> {
    LIVE_FOREGROUND_PEER.get_or_init(|| RwLock::new(None))
}

pub(crate) fn last_room_peer_mx() -> &'static RwLock<Option<ContactPk>> {
    LAST_ROOM_PEER.get_or_init(|| RwLock::new(None))
}

pub fn last_room_peer() -> Option<ContactPk> {
    last_room_peer_mx().read().ok().and_then(|g| g.clone())
}

static FOREGROUND_PEER_CMD_GEN: AtomicU64 = AtomicU64::new(0);
static FOREGROUND_PEER_APPLIED_GEN: AtomicU64 = AtomicU64::new(0);

pub fn bump_foreground_peer_cmd_gen() -> u64 {
    FOREGROUND_PEER_CMD_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

/// Drop stale in-flight `SetForegroundPeer` after the UI switched rooms.
pub(crate) fn foreground_peer_cmd_apply(generation: u64) -> bool {
    let applied = FOREGROUND_PEER_APPLIED_GEN.load(Ordering::SeqCst);
    if generation <= applied {
        return false;
    }
    FOREGROUND_PEER_APPLIED_GEN.store(generation, Ordering::SeqCst);
    true
}

/// Clear read-gate + foreground snapshot after lock / node stop.
pub fn reset_live_session_ui_after_stop() {
    if let Ok(mut g) = live_foreground_peer_mx().write() {
        *g = None;
    }
    app_ack_read_enabled_mx().store(false, Ordering::SeqCst);
    app_ui_visible_mx().store(false, Ordering::SeqCst);
    FOREGROUND_PEER_APPLIED_GEN.store(0, Ordering::SeqCst);
    if let Ok(mut m) = read_catchup_throttle_mx().write() {
        m.clear();
    }
}

pub fn sync_foreground_peer_now(peer: Option<ContactPk>) {
    if let Ok(mut g) = live_foreground_peer_mx().write() {
        *g = peer.clone();
    }
    if let Some(p) = peer {
        if let Ok(mut last) = last_room_peer_mx().write() {
            *last = Some(p);
        }
    }
}

pub(crate) fn live_foreground_peer() -> Option<ContactPk> {
    live_foreground_peer_mx()
        .read()
        .ok()
        .and_then(|g| g.clone())
}

pub fn live_foreground_peer_pk() -> Option<ContactPk> {
    live_foreground_peer()
}

pub(crate) fn is_live_foreground_peer(peer: &SessionPeer) -> bool {
    live_foreground_peer().is_some_and(|pk| crate::public_key_util::same_contact_pk(&pk, peer))
}

pub(crate) fn emit_call_media(
    tx: &Option<std::sync::mpsc::Sender<GossipChatEvent>>,
    call_id: &str,
    peer_public_key_hex: &str,
    state: &str,
    reason: Option<&str>,
) {
    let Some(tx) = tx else {
        return;
    };
    let snap = crate::p2p::call_active::snapshot();
    let (camera_on, remote_video_on) = snap
        .as_ref()
        .filter(|s| s.call_id == call_id)
        .map(|s| (s.camera_on, s.remote_video_on))
        .unwrap_or((false, false));
    let _ = tx.send(GossipChatEvent::CallMedia {
        call_id: call_id.to_string(),
        peer_public_key_hex: peer_public_key_hex.trim().to_string(),
        state: state.to_string(),
        camera_on,
        remote_video_on,
        reason: reason.map(str::to_string),
    });
}

pub fn live_foreground_peer_for_catchup() -> Option<ContactPk> {
    live_foreground_peer()
}

static APP_ACK_READ_ENABLED: OnceLock<AtomicBool> = OnceLock::new();
static APP_UI_VISIBLE: OnceLock<AtomicBool> = OnceLock::new();

fn app_ui_visible_mx() -> &'static AtomicBool {
    APP_UI_VISIBLE.get_or_init(|| AtomicBool::new(false))
}

pub fn set_app_ui_visible(visible: bool) {
    let was = app_ui_visible_mx().swap(visible, Ordering::SeqCst);
    if visible {
        // The call screen takes over from the notice. On a phone it rings on until the answer.
        // Behind another window nobody sees that screen.
        #[cfg(target_os = "android")]
        crate::incoming_call_android::hide_notice();
        #[cfg(target_os = "ios")]
        crate::ios_wake::take_plain_notice_away();
        #[cfg(not(target_os = "android"))]
        if !window_behind() {
            platform_incoming_call_dismiss();
        }
        if !was {
            notify_dm_presence_wake();
            crate::background::doubt_connections();
        }
    } else if was {
        freeze_open_chat_room_session();
        // A call that rings in the open app rings on behind another one: there it needs its notice.
        #[cfg(any(target_os = "android", target_os = "ios"))]
        if let Some((peer, call_id)) = crate::call_state::first_incoming_ringing() {
            crate::incoming_call_notify::show_incoming_call(&peer, &call_id);
        }
    }
}

static WINDOW_BEHIND: AtomicBool = AtomicBool::new(false);

/// Desktop: another window is in front, or this one is minimized. Only notices ask for it: a room
/// stays open and read while its window is behind.
pub(crate) fn window_behind() -> bool {
    WINDOW_BEHIND.load(Ordering::SeqCst)
}

pub(crate) fn set_window_behind(behind: bool) {
    WINDOW_BEHIND.store(behind, Ordering::SeqCst);
    if !behind {
        platform_incoming_call_dismiss();
        if let Some(peer) = live_foreground_peer() {
            crate::message_notify::clear_for_peer(&peer);
        }
    } else if let Some((peer, call_id)) = crate::call_state::first_incoming_ringing() {
        crate::incoming_call_notify::show_incoming_call(&peer, &call_id);
        // It can have ended in between.
        if crate::call_state::first_incoming_ringing().is_none() {
            platform_incoming_call_dismiss();
        }
    }
}

pub fn app_ui_visible() -> bool {
    app_ui_visible_mx().load(Ordering::SeqCst)
}

fn app_ack_read_enabled_mx() -> &'static AtomicBool {
    APP_ACK_READ_ENABLED.get_or_init(|| AtomicBool::new(false))
}

pub fn may_send_read_ack_for_contact_pk(sender_pk: &str) -> bool {
    app_ui_visible()
        && app_ack_read_enabled()
        && live_foreground_peer()
            .is_some_and(|f| crate::public_key_util::same_contact_pk(&f, sender_pk))
        && !crate::dm_event_handler::active_app_namespace()
            .is_some_and(|ns| crate::contacts_v1::is_blocked(&ns, sender_pk))
}

pub(crate) fn may_send_in_room_read_ack(_session: &SessionState, peer: &SessionPeer) -> bool {
    is_live_foreground_peer(peer) && may_send_read_ack_for_contact_pk(peer)
}

pub(crate) fn inbound_suppresses_hub_unread(sender_pk: &str, from_key: &str) -> bool {
    if !app_ui_visible() || !app_ack_read_enabled() {
        return false;
    }
    let Some(live) = live_foreground_peer() else {
        return false;
    };
    crate::public_key_util::same_contact_pk(&live, from_key)
        || crate::public_key_util::same_contact_pk(&live, sender_pk)
}

pub fn set_app_ack_read_enabled(enabled: bool) {
    app_ack_read_enabled_mx().store(enabled, Ordering::SeqCst);
}

pub fn queue_read_ack_catchup(out_tx: &std::sync::mpsc::Sender<OutboundCmd>, peer: ContactPk) {
    if !app_ui_visible()
        || !app_ack_read_enabled()
        || !live_foreground_peer().is_some_and(|f| f == peer)
    {
        return;
    }
    let _ = out_tx.send(OutboundCmd::RunReadAckCatchup {
        identity_wire: peer,
    });
}

fn read_catchup_throttle_mx() -> &'static RwLock<HashMap<String, i64>> {
    static M: OnceLock<RwLock<HashMap<String, i64>>> = OnceLock::new();
    M.get_or_init(|| RwLock::new(HashMap::new()))
}

const MAX_READ_CATCHUP_THROTTLE_ENTRIES: usize = 4_096;

pub(crate) fn read_ack_catchup_throttled(peer: &SessionPeer, now_ms: i64) -> bool {
    let Ok(mut m) = read_catchup_throttle_mx().write() else {
        return false;
    };
    let last = m.get(peer).copied().unwrap_or(0);
    if now_ms.saturating_sub(last) < READ_ACK_CATCHUP_THROTTLE_MS {
        return true;
    }
    m.insert(peer.clone(), now_ms);
    if m.len() > MAX_READ_CATCHUP_THROTTLE_ENTRIES {
        m.retain(|_, ts| now_ms.saturating_sub(*ts) < READ_ACK_CATCHUP_THROTTLE_MS * 8);
    }
    while m.len() > MAX_READ_CATCHUP_THROTTLE_ENTRIES {
        let Some(oldest) = m.keys().next().cloned() else {
            break;
        };
        m.remove(&oldest);
    }
    false
}

pub(crate) fn app_ack_read_enabled() -> bool {
    app_ack_read_enabled_mx().load(Ordering::SeqCst)
}

#[cfg(test)]
mod read_catchup_throttle_tests {
    use super::*;
    use crate::connect::session::chrono_now_ms;

    #[test]
    fn read_ack_catchup_throttle_map_stays_capped() {
        let now = chrono_now_ms();
        for i in 0..MAX_READ_CATCHUP_THROTTLE_ENTRIES + 64 {
            let peer = format!("{:064x}", i);
            let _ = read_ack_catchup_throttled(&peer, now + i as i64);
        }
        let guard = read_catchup_throttle_mx().read().unwrap();
        assert!(guard.len() <= MAX_READ_CATCHUP_THROTTLE_ENTRIES);
    }
}

#[cfg(test)]
mod foreground_gen_tests {
    use super::*;

    const PEER_A: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
    const PEER_B: &str = "0205b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21785";

    #[test]
    fn stale_foreground_peer_cmd_is_ignored() {
        reset_live_session_ui_after_stop();
        assert!(foreground_peer_cmd_apply(1));
        sync_foreground_peer_now(Some(PEER_A.into()));
        assert!(!foreground_peer_cmd_apply(1));
        assert!(foreground_peer_cmd_apply(2));
        sync_foreground_peer_now(Some(PEER_B.into()));
        assert!(!foreground_peer_cmd_apply(1));
        assert!(foreground_peer_cmd_apply(3));
        reset_live_session_ui_after_stop();
        assert!(live_foreground_peer().is_none());
        assert!(!app_ack_read_enabled());
        assert!(foreground_peer_cmd_apply(1));
    }
}
