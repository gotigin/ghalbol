//! Voice/video calls, speaker, mic, and call chrome helpers.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::call_state;
use crate::p2p_runtime;

use super::{json_error, require_contact_pk};
use super::contacts::{may_reach, peer_display_name};

pub fn start_voice_call(peer_public_key_hex: &str) -> Result<String, String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    may_reach(&peer)?;
    let call_id = format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let cfg = json!({
        "recipient_public_key_hex": peer,
        "call_id": call_id,
        "signal": "invite",
        "payload": {
            "media": "audio",
            "voice_engine": "native_v2",
            "video_engine": "native_v1",
        },
    });
    json_error(&p2p_runtime::p2p_call_signal(&cfg), "could not start call")?;
    crate::wake::call(&peer);
    // Somebody whose messages don't get through often calls next: look at that connection now.
    crate::background::doubt_connections();
    if let Ok(mut g) = active_call().lock() {
        *g = Some((call_id.clone(), peer));
    }
    crate::call_media::begin_call(false);
    let _ = start_call_media();
    Ok(call_id)
}

/// Tell the caller that the call is answered.
pub(crate) fn send_answer(peer: &str, call_id: &str) -> serde_json::Value {
    p2p_runtime::p2p_call_signal(&json!({
        "recipient_public_key_hex": peer,
        "call_id": call_id,
        "signal": "accept",
        "payload": {
            "media": "audio",
            "voice_engine": "native_v2",
            "video_engine": "native_v1",
        },
    }))
}

pub fn accept_incoming_call() -> Result<(), String> {
    let _accept_guard = accept_incoming_once()
        .lock()
        .map_err(|_| "accept in progress".to_string())?;
    let status = p2p_runtime::p2p_call_status(&json!({}));
    if !call_is_incoming_ringing() {
        return Err("No incoming call".into());
    }
    let call_id = status
        .get("call_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let peer = status
        .get("peer_public_key_hex")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if call_id.is_empty() || peer.is_empty() {
        return Err("No incoming call".into());
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
    crate::incoming_call_notify::dismiss_incoming_call();
    let video = call_state::peer_call_video_enabled(&peer);
    json_error(&send_answer(&peer, &call_id), "could not accept call")?;
    if let Ok(mut g) = active_call().lock() {
        *g = Some((call_id.clone(), peer.clone()));
    }
    crate::call_media::begin_call(video);
    let _ = start_call_media();
    if video {
        let _ = p2p_runtime::p2p_call_video(&answer_with_video(&call_id, &peer));
    }
    Ok(())
}

/// True until a window says that the app is open, and again whenever it is locked or has no window.
static APP_LOCKED: AtomicBool = AtomicBool::new(true);

/// The window says whether it asks for the password. Locking turns the camera of a call off; the
/// person turns it on again on the call screen.
pub fn set_app_locked(locked: bool) {
    if APP_LOCKED.load(Ordering::SeqCst) == locked {
        return;
    }
    // Not between the two halves of an answer: its camera would come on after this.
    let _answering = accept_incoming_once().lock().unwrap_or_else(|e| e.into_inner());
    APP_LOCKED.store(locked, Ordering::SeqCst);
    if locked {
        turn_call_camera_off();
        crate::message_notify::take_replies();
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
pub(crate) fn app_locked() -> bool {
    APP_LOCKED.load(Ordering::SeqCst)
}

/// The call whose camera is off only because the app is not on the screen.
static CAMERA_RESTS: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Android takes the camera away from an app that leaves the screen, or when the screen goes dark.
/// The other side would keep looking at the last picture: tell it that the camera is off, and turn
/// it on again with the app. A lock in between leaves it off, see [`set_app_locked`].
pub(crate) fn rest_call_camera(rest: bool) {
    // The app may come back with a new window.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    SCREEN_KEPT_ON.store(false, Ordering::SeqCst);
    let mut resting = CAMERA_RESTS.lock().unwrap_or_else(|e| e.into_inner());
    if rest {
        let on = crate::p2p::call_active::snapshot().filter(|s| s.camera_on);
        if let Some(call) = on {
            turn_call_camera_off();
            *resting = Some(call.call_id);
        }
        return;
    }
    let Some(call_id) = resting.take() else {
        return;
    };
    if camera_comes_back(&call_id) {
        let _ = set_call_camera_enabled(true);
    }
}

fn camera_comes_back(call_id: &str) -> bool {
    call_is_live(call_id) && !APP_LOCKED.load(Ordering::SeqCst)
}

#[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
static SCREEN_KEPT_ON: AtomicBool = AtomicBool::new(false);

/// A phone or a Mac must not go dark while someone looks at a video call. Call it as often as you like.
#[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
pub fn keep_screen_on(on: bool) {
    if SCREEN_KEPT_ON.swap(on, Ordering::SeqCst) != on {
        #[cfg(target_os = "ios")]
        crate::ios_app::keep_screen_on(on);
        #[cfg(target_os = "android")]
        crate::incoming_call_android::keep_screen_on(on);
        #[cfg(target_os = "macos")]
        crate::mac_app::keep_screen_on(on);
    }
}

/// Off, whatever the call was doing with it. Nothing happens without a video call.
pub fn turn_call_camera_off() {
    if let Some(cfg) = camera_off_command() {
        let _ = p2p_runtime::p2p_call_video(&cfg);
    }
}

fn camera_off_command() -> Option<Value> {
    let (call_id, peer) = current_call().ok()?;
    // Without a record yet the answer is still on its way, and the camera may follow it.
    let voice_only = crate::p2p::call_active::snapshot().is_some_and(|s| {
        s.call_id == call_id && !s.camera_on && !s.video_active && !call_state::peer_call_video_enabled(&peer)
    });
    (!voice_only).then(|| json!({ "action": "set_camera_enabled", "call_id": call_id, "enabled": false }))
}

/// Answering a video call turns our camera on, as dialing one does. In a locked app it stays off
/// until the person turns it on.
fn answer_with_video(call_id: &str, peer: &str) -> Value {
    json!({
        "action": "start",
        "call_id": call_id,
        "recipient_public_key_hex": peer,
        "camera_enabled": !APP_LOCKED.load(Ordering::SeqCst),
    })
}

pub fn start_video_call(peer_public_key_hex: &str) -> Result<String, String> {
    let dial_peer = require_contact_pk(peer_public_key_hex)?;
    may_reach(&dial_peer)?;
    // Mid-call upgrade: if we already have this peer on the line, only start video.
    if let Ok((call_id, peer)) = current_call() {
        if call_is_live(&call_id) && crate::public_key_util::same_contact_pk(&peer, &dial_peer) {
            let cfg = json!({
                "action": "start",
                "call_id": call_id,
                "recipient_public_key_hex": peer,
                "camera_enabled": true,
            });
            json_error(&p2p_runtime::p2p_call_video(&cfg), "could not start video")?;
            loud_for_video();
            return Ok(call_id);
        }
    }
    // Fresh video dial: invite advertises audio_video + engine tags (GHALBOL_VOICE_V1).
    let call_id = format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let cfg = json!({
        "recipient_public_key_hex": dial_peer,
        "call_id": call_id,
        "signal": "invite",
        "payload": {
            "media": "audio_video",
            "voice_engine": "native_v2",
            "video_engine": "native_v1",
        },
    });
    json_error(&p2p_runtime::p2p_call_signal(&cfg), "could not start call")?;
    crate::wake::call(&dial_peer);
    crate::background::doubt_connections();
    if let Ok(mut g) = active_call().lock() {
        *g = Some((call_id.clone(), dial_peer.clone()));
    }
    crate::call_media::begin_call(true);
    let _ = start_call_media();
    let cfg = json!({
        "action": "start",
        "call_id": call_id,
        "recipient_public_key_hex": dial_peer,
        "camera_enabled": true,
    });
    json_error(&p2p_runtime::p2p_call_video(&cfg), "could not start video")?;
    Ok(call_id)
}

/// Turn the local camera on or off during an active video session (sends `video_on`/`video_off`).
pub fn set_call_camera_enabled(enabled: bool) -> Result<(), String> {
    let (call_id, _) = current_call()?;
    let cfg = json!({
        "action": "set_camera_enabled",
        "call_id": call_id,
        "enabled": enabled,
    });
    json_error(&p2p_runtime::p2p_call_video(&cfg), "could not change camera")?;
    if enabled {
        loud_for_video();
    }
    Ok(())
}

/// Our camera is on: the device is held in front of us now, not at the ear. The other side's camera
/// alone changes nothing, or it would be loud right at the ear.
fn loud_for_video() {
    if crate::call_media::call_has_video() {
        route_call_sound();
    }
}

/// Asks the phone, which takes a moment: not on the thread that draws.
fn route_call_sound() {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    std::thread::spawn(crate::call_media::reroute_call);
}

/// Which call the microphone is muted in: a new window of the app has to show what the last one set.
static MUTED_IN: Mutex<Option<String>> = Mutex::new(None);

/// The microphone is muted in the call that is on.
pub fn mic_muted() -> bool {
    let muted_in = MUTED_IN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    muted_in.is_some() && current_call().ok().map(|(call_id, _)| call_id) == muted_in
}

/// The call is heard from the loudspeaker, or on a computer: it is heard.
pub fn speaker_on() -> bool {
    crate::call_media::loudspeaker_on()
}

/// False on a tablet without an earpiece and without a headset: the button could do nothing.
pub fn speaker_has_a_choice() -> bool {
    crate::call_media::loudspeaker_is_a_choice()
}

/// At the end of a window: it takes the call along, unless Android closed it to make the next one.
pub fn window_ends_call() -> bool {
    #[cfg(target_os = "android")]
    return crate::android_biometric::activity_finishing().unwrap_or(true);
    #[cfg(not(target_os = "android"))]
    true
}

pub fn set_speaker(on: bool) {
    crate::call_media::choose_loudspeaker(on);
    route_call_sound();
}

pub fn set_mic_muted(muted: bool) -> Result<(), String> {
    let (call_id, _) = current_call()?;
    let cfg = json!({
        "action": "set_mic_muted",
        "call_id": call_id,
        "muted": muted,
    });
    json_error(&p2p_runtime::p2p_call_media(&cfg), "could not change mute")?;
    *MUTED_IN.lock().unwrap_or_else(|e| e.into_inner()) = muted.then_some(call_id);
    Ok(())
}

fn current_call() -> Result<(String, String), String> {
    active_call()
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .ok_or_else(|| "No active call".to_string())
}

/// The host snapshot outlives a call that the peer ended or the network dropped; the native
/// record does not. Without this check a redial "upgrades" the dead call and never rings.
fn call_is_live(call_id: &str) -> bool {
    crate::p2p::call_active::snapshot().is_some_and(|s| s.call_id == call_id)
}

fn start_call_media() -> Result<(), String> {
    let (call_id, peer) = current_call()?;
    let cfg = json!({
        "action": "start",
        "call_id": call_id,
        "recipient_public_key_hex": peer,
    });
    json_error(&p2p_runtime::p2p_call_media(&cfg), "could not start call audio")
}

pub fn end_call() -> Result<(), String> {
    let declining = call_is_incoming_ringing();
    let Some((call_id, peer)) = resolve_end_call_target() else {
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
        crate::incoming_call_notify::dismiss_incoming_call();
        let _ = p2p_runtime::p2p_force_end_active_call("ui_hangup");
        if let Ok(mut g) = active_call().lock() {
            *g = None;
        }
        return Err("No active call".into());
    };
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
    crate::incoming_call_notify::dismiss_incoming_call();
    let signal = if declining { "reject" } else { "hangup" };
    let reason = if declining { "rejected" } else { "ui_hangup" };
    let cfg = json!({
        "recipient_public_key_hex": peer,
        "call_id": call_id,
        "signal": signal,
        "payload": {},
    });
    let _ = p2p_runtime::p2p_call_signal(&cfg);
    let _ = p2p_runtime::p2p_call_media(&json!({ "action": "stop", "call_id": call_id }));
    let _ = p2p_runtime::p2p_call_video(&json!({ "action": "stop", "call_id": call_id }));
    if declining {
        let video = call_state::peer_call_video_enabled(&peer)
            || crate::p2p::call_active::snapshot()
                .map(|s| s.video_active || s.camera_on || s.remote_video_on)
                .unwrap_or(false);
        crate::call_history::record_ring_outcome(&call_id, &peer, video, reason);
    } else {
        crate::call_history::record_from_active(reason);
    }
    let _ = p2p_runtime::p2p_force_end_active_call(reason);
    if let Ok(mut g) = active_call().lock() {
        *g = None;
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
    crate::call_pictures::clear_call_pictures();
    Ok(())
}

/// End the call with one person, whether it rings or runs. A call with somebody else goes on.
pub(crate) fn end_call_with(peer_public_key_hex: &str) {
    let same = |pk: &str| crate::public_key_util::same_contact_pk(pk, peer_public_key_hex);
    let media = crate::p2p::call_active::snapshot().filter(|s| same(&s.peer_public_key_hex));
    let mut calls: Vec<(String, String)> = call_state::store_for_teardown()
        .unwrap_or_default()
        .into_iter()
        .filter(|(pk, _)| same(pk))
        .collect();
    if let Some(s) = &media {
        if !calls.iter().any(|(_, id)| *id == s.call_id) {
            calls.push((s.peer_public_key_hex.clone(), s.call_id.clone()));
        }
    }
    for (peer, call_id) in calls {
        let ringing = call_state::peer_call_phase(&peer) == call_state::CallPhase::IncomingRinging;
        if ringing {
            crate::incoming_call_notify::dismiss_incoming_call();
        }
        let video = call_state::peer_call_video_enabled(&peer);
        let _ = p2p_runtime::p2p_call_signal(&json!({
            "recipient_public_key_hex": peer,
            "call_id": call_id,
            "signal": if ringing { "reject" } else { "hangup" },
            "payload": {},
        }));
        if media.as_ref().is_some_and(|s| s.call_id == call_id) {
            crate::call_history::record_from_active("ui_hangup");
            let _ = p2p_runtime::p2p_call_media(&json!({ "action": "stop", "call_id": call_id }));
            let _ = p2p_runtime::p2p_call_video(&json!({ "action": "stop", "call_id": call_id }));
            let _ = crate::p2p::call_active::take_if_call(&call_id);
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
            crate::call_pictures::clear_call_pictures();
        } else {
            let reason = if ringing { "rejected" } else { "ui_hangup" };
            crate::call_history::record_ring_outcome(&call_id, &peer, video, reason);
        }
        if let Ok(mut g) = active_call().lock() {
            if g.as_ref().is_some_and(|(id, _)| *id == call_id) {
                *g = None;
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
pub use crate::call_state::incoming_title as incoming_call_title;
pub use crate::call_dial::{DialEnd, DialStage};
pub use crate::call_way::CallWay;
pub use crate::call_history::is_missed_call;
pub use crate::call_pictures::{CallPictureFrame, on_call_picture};

/// Local / remote camera pictures of the current call that are newer than the last ones taken.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
pub fn call_pictures() -> (Option<CallPictureFrame>, Option<CallPictureFrame>) {
    match current_call() {
        Ok((call_id, _)) => crate::call_pictures::call_pictures(&call_id),
        Err(_) => (None, None),
    }
}

pub fn call_banner() -> String {
    let status = p2p_runtime::p2p_call_status(&json!({}));
    let peer = status
        .get("peer_public_key_hex")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let peer_label = peer_display_name(peer);
    // Incoming ring only — never treat the caller's outbound dial as Accept UI.
    if status.get("incoming").and_then(|v| v.as_bool()) == Some(true)
        || (status.get("ringing").and_then(|v| v.as_bool()) == Some(true)
            && status.get("phase").and_then(|v| v.as_str()) == Some("incoming_ringing"))
    {
        return format!("Incoming call · {peer_label}");
    }
    if status.get("phase").and_then(|v| v.as_str()) == Some("outgoing_ringing") {
        return format!("Calling {peer_label}…");
    }
    if status.get("active").and_then(|v| v.as_bool()) == Some(true) {
        let voice = status.get("voice_active").and_then(|v| v.as_bool()) == Some(true);
        let video = call_shows_video_from(&status);
        let e2e = " · End-to-end encrypted";
        let quiet = crate::p2p::call_active::snapshot().is_some_and(|s| s.quiet());
        return if quiet {
            format!("Connecting · {peer_label}")
        } else if video {
            format!("Video call · {peer_label}{e2e}")
        } else if voice {
            format!("Voice call · {peer_label}{e2e}")
        } else {
            format!("Connecting · {peer_label}")
        };
    }
    String::new()
}

/// Peer display name for the open call (alias, else short key).
pub fn call_peer_label() -> String {
    let status = p2p_runtime::p2p_call_status(&json!({}));
    let peer = status
        .get("peer_public_key_hex")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if peer.is_empty() {
        String::new()
    } else {
        peer_display_name(peer)
    }
}

/// True when local/remote video should be shown (not on plain voice dials).
pub fn call_shows_video() -> bool {
    let status = p2p_runtime::p2p_call_status(&json!({}));
    call_shows_video_from(&status)
}

fn call_shows_video_from(status: &Value) -> bool {
    let on = |key: &str| status.get(key).and_then(|v| v.as_bool()) == Some(true);
    // In a call the cameras decide, which both sides know. After both are off, one device may
    // still hold its video session open, and the two would show different screens.
    let connected = status.get("phase").and_then(|v| v.as_str()) == Some("connected");
    // A call that rings is what its invitation says: news of the caller's camera can come later or
    // get lost, and whoever answers a "voice call" must not find their own camera on.
    on("camera_on") || on("remote_video_on") || (!connected && (on("video_active") || on("invited_video")))
}

#[cfg(test)]
mod shows_video_tests {
    use super::*;

    #[test]
    fn a_connected_call_shows_video_while_a_camera_is_on() {
        let shows = |phase: &str, camera: bool, remote: bool| {
            call_shows_video_from(&json!({
                "phase": phase, "video_active": true, "camera_on": camera, "remote_video_on": remote,
            }))
        };
        assert!(shows("connected", true, false));
        assert!(shows("connected", false, true));
        assert!(!shows("connected", false, false));
        assert!(shows("incoming_ringing", false, false));
    }

    #[test]
    fn a_ringing_call_is_what_its_invitation_says() {
        const PK: &str = "0325b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        let _lock = call_state::lock_call_state_tests();
        call_state::clear_all_calls();
        for video in [true, false] {
            call_state::clear_peer(PK);
            call_state::apply_inbound_ex(PK, "ring-v", crate::call_sig_v1::CallSigKind::Invite, video).unwrap();
            // Nothing has been heard of the caller's camera yet.
            assert_eq!(call_view().video, video);
        }
        call_state::clear_peer(PK);
    }
}

/// True only while this device is the **callee** with an unanswered invite.
/// The caller's dial must never show Accept.
pub fn call_is_incoming_ringing() -> bool {
    let status = p2p_runtime::p2p_call_status(&json!({}));
    status.get("incoming").and_then(|v| v.as_bool()) == Some(true)
        || (status.get("ringing").and_then(|v| v.as_bool()) == Some(true)
            && status.get("phase").and_then(|v| v.as_str()) == Some("incoming_ringing"))
}

/// What mouse / Android / Escape back should do while call chrome is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallBackNav {
    /// No call to handle.
    None,
    /// Dialing or connected — consume back; do not hang up.
    Block,
    /// Incoming ring — decline / hang up.
    End,
}

pub fn call_back_nav() -> CallBackNav {
    if call_is_incoming_ringing() {
        return CallBackNav::End;
    }
    let status = p2p_runtime::p2p_call_status(&json!({}));
    if status.get("phase").and_then(|v| v.as_str()) == Some("outgoing_ringing")
        || status.get("active").and_then(|v| v.as_bool()) == Some(true)
    {
        return CallBackNav::Block;
    }
    CallBackNav::None
}

/// Where a call stands, for the call screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallPhase {
    #[default]
    None,
    /// Someone is calling us.
    Incoming,
    /// We are calling and they have not answered.
    Outgoing,
    Connected,
}

/// One look at the current call: what the call screen draws from.
#[derive(Clone, Debug, Default)]
pub struct CallView {
    pub phase: CallPhase,
    pub call_id: String,
    pub video: bool,
    pub camera_on: bool,
    pub remote_video_on: bool,
    /// The way of the media at the moment. Means something only while connected.
    pub way: CallWay,
    /// Nothing has arrived from the other device for a moment.
    pub quiet: bool,
    /// No speaker or microphone of this device works. The call goes on without.
    pub no_speaker: bool,
    pub no_mic: bool,
    /// Our own picture is from the camera that faces us: it is shown as in a mirror.
    pub mirror_own: bool,
    /// How far our own unanswered call has come.
    pub dial: DialStage,
    /// Wall-clock ms when the call was answered.
    pub answered_at_ms: Option<i64>,
}

/// Why our own call ended without an answer, for as long as the call screen says so.
pub fn unanswered(call_id: &str) -> Option<DialEnd> {
    crate::call_dial::end_of(call_id, std::time::Duration::from_secs(3))
}

pub fn call_view() -> CallView {
    let status = p2p_runtime::p2p_call_status(&json!({}));
    let flag = |key: &str| status.get(key).and_then(|v| v.as_bool()) == Some(true);
    let phase = match status.get("phase").and_then(|v| v.as_str()) {
        Some("incoming_ringing") => CallPhase::Incoming,
        Some("outgoing_ringing") => CallPhase::Outgoing,
        Some("connected") => CallPhase::Connected,
        _ => return CallView::default(),
    };
    let call_id = status.get("call_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let media = crate::p2p::call_active::snapshot().filter(|s| s.call_id == call_id);
    let (no_speaker, no_mic) = crate::call_media::missing_sound::of(&call_id);
    CallView {
        no_speaker,
        no_mic,
        quiet: media.as_ref().is_some_and(|s| s.quiet()),
        phase,
        video: call_shows_video_from(&status),
        camera_on: flag("camera_on"),
        remote_video_on: flag("remote_video_on"),
        way: media.as_ref().map(|s| crate::call_way::of(&call_id, &s.peer_public_key_hex)).unwrap_or_default(),
        #[cfg(any(target_os = "android", target_os = "ios"))]
        mirror_own: crate::call_video::front_camera(),
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        mirror_own: true,
        dial: crate::call_dial::stage(&call_id),
        answered_at_ms: call_state::call_facts(&call_id).and_then(|f| f.answered_at_ms),
        call_id,
    }
}

/// Turn the camera on in a voice call: it becomes a video call.
pub fn add_call_video() -> Result<(), String> {
    let (_, peer) = current_call()?;
    start_video_call(&peer).map(|_| ())
}

/// The voice call that is to become a video call as soon as the app's call screen is there.
#[cfg(any(test, target_os = "android", target_os = "ios"))]
static VIDEO_WANTED: Mutex<Option<String>> = Mutex::new(None);

/// "Video call" on Android's call page over the lock screen, once the phone is unlocked. The app
/// does the rest: Android gives the camera, and asks for it, only while the app is on the screen.
#[cfg(any(test, target_os = "android"))]
pub(crate) fn want_call_video() {
    *VIDEO_WANTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(call_view().call_id);
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn app_on_screen() -> bool {
    crate::p2p::app_ui_visible()
}

/// True once for each such wish, and only for the call it was meant for.
#[cfg(any(test, target_os = "android", target_os = "ios"))]
pub fn take_call_video_wanted(call: &CallView) -> bool {
    if call.phase != CallPhase::Connected {
        return false;
    }
    let wanted = VIDEO_WANTED.lock().unwrap_or_else(|e| e.into_inner()).take();
    !call.video && wanted.is_some_and(|id| id == call.call_id)
}

/// Flip the in-call camera (front ↔ back on a phone; no-op elsewhere when unsupported).
pub fn flip_call_camera() -> Result<(), String> {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        return crate::call_video::flip_camera();
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        Err("Camera flip is only available on a phone during a video call".into())
    }
}

fn active_call() -> &'static std::sync::Mutex<Option<(String, String)>> {
    static CALL: std::sync::OnceLock<std::sync::Mutex<Option<(String, String)>>> =
        std::sync::OnceLock::new();
    CALL.get_or_init(|| std::sync::Mutex::new(None))
}

fn accept_incoming_once() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

/// UI hangup target. The call as it is now comes first: the host's own note outlives a call that
/// the other side ended, and would make Decline answer that old call instead of the ringing one.
fn resolve_end_call_target() -> Option<(String, String)> {
    let status = p2p_runtime::p2p_call_status(&json!({}));
    let field = |key: &str| {
        let text = status.get(key).and_then(|v| v.as_str()).map(str::trim)?;
        (!text.is_empty()).then(|| text.to_string())
    };
    if let (Some(call_id), Some(peer)) = (field("call_id"), field("peer_public_key_hex")) {
        return Some((call_id, peer));
    }
    active_call().lock().ok().and_then(|g| g.clone())
}

#[cfg(test)]
mod locked_app_tests {
    use super::*;
    use crate::call_sig_v1::CallSigKind;

    const PK: &str = "03d5b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";

    fn hold(call_id: &str) {
        call_state::clear_all_calls();
        crate::p2p::call_active::clear();
        *active_call().lock().unwrap() = Some((call_id.into(), PK.into()));
    }

    fn let_go() {
        call_state::clear_all_calls();
        crate::p2p::call_active::clear();
        *active_call().lock().unwrap() = None;
        set_app_locked(true);
    }

    #[test]
    fn an_answer_in_a_locked_app_leaves_the_camera_off() {
        let _lock = call_state::lock_call_state_tests();
        set_app_locked(false);
        assert_eq!(answer_with_video("c", PK)["camera_enabled"], true);
        set_app_locked(true);
        assert_eq!(answer_with_video("c", PK)["camera_enabled"], false);
    }

    #[test]
    fn locking_reaches_the_camera_of_every_video_call() {
        let _lock = call_state::lock_call_state_tests();
        let off = || camera_off_command().is_some_and(|c| c["call_id"] == "v" && c["enabled"] == false);
        hold("v");
        assert!(off(), "answered a moment ago, nothing has started yet");
        crate::p2p::call_active::on_voice_start("v", PK);
        crate::p2p::call_active::on_video_start("v", PK, true);
        assert!(off(), "the camera is on");
        hold("v");
        crate::p2p::call_active::on_voice_start("v", PK);
        call_state::apply_inbound_ex(PK, "v", CallSigKind::Invite, true).unwrap();
        assert!(off(), "the sound has started and the camera has not");
        let_go();
    }

    #[test]
    fn a_camera_that_rests_comes_back_only_in_the_same_call_and_an_open_app() {
        let _lock = call_state::lock_call_state_tests();
        let resting = || CAMERA_RESTS.lock().unwrap().clone();
        APP_LOCKED.store(false, Ordering::SeqCst);
        hold("r");
        crate::p2p::call_active::on_video_start("r", PK, false);
        rest_call_camera(true);
        assert_eq!(resting(), None, "the person had it off");
        crate::p2p::call_active::set_camera_on("r", true);
        rest_call_camera(true);
        assert_eq!(resting().as_deref(), Some("r"));
        assert!(camera_comes_back("r"));
        assert!(!camera_comes_back("other"));
        APP_LOCKED.store(true, Ordering::SeqCst);
        assert!(!camera_comes_back("r"));
        rest_call_camera(false);
        assert_eq!(resting(), None, "the person turns it on after a lock");
        let_go();
        assert!(!camera_comes_back("r"));
    }

    #[test]
    fn video_wanted_on_the_lock_screen_counts_once_and_for_that_call_only() {
        let _lock = call_state::lock_call_state_tests();
        let view = |id: &str, phase, video| CallView {
            phase,
            call_id: id.into(),
            video,
            ..CallView::default()
        };
        let want = |id: &str| *VIDEO_WANTED.lock().unwrap() = Some(id.into());
        want("w");
        assert!(!take_call_video_wanted(&view("w", CallPhase::None, false)), "it waits for the call");
        assert!(take_call_video_wanted(&view("w", CallPhase::Connected, false)));
        assert!(!take_call_video_wanted(&view("w", CallPhase::Connected, false)), "once");
        want("w");
        assert!(!take_call_video_wanted(&view("next", CallPhase::Connected, false)));
        assert!(!take_call_video_wanted(&view("w", CallPhase::Connected, false)), "forgotten");
        want("w");
        assert!(!take_call_video_wanted(&view("w", CallPhase::Connected, true)), "it has video already");
        hold("h");
        crate::p2p::call_active::on_voice_start("h", PK);
        want_call_video();
        assert!(take_call_video_wanted(&call_view()));
        let_go();
    }

    #[test]
    fn locking_says_nothing_about_a_camera_in_a_voice_call() {
        let _lock = call_state::lock_call_state_tests();
        hold("a");
        crate::p2p::call_active::on_voice_start("a", PK);
        assert!(camera_off_command().is_none());
        let_go();
        assert!(camera_off_command().is_none(), "no call");
    }
}

#[cfg(test)]
mod call_end_tests {
    use super::*;

    const PK: &str = "03b5b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";

    #[test]
    fn blocking_ends_the_call_with_that_person_only() {
        use crate::call_sig_v1::CallSigKind;
        const OTHER: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        let _lock = call_state::lock_call_state_tests();
        call_state::clear_all_calls();
        call_state::apply_inbound_ex(PK, "running", CallSigKind::Invite, false).unwrap();
        call_state::apply_outbound_ex(PK, "running", CallSigKind::Accept, false).unwrap();
        crate::p2p::call_active::on_voice_start("running", PK);
        call_state::apply_inbound_ex(OTHER, "ringing", CallSigKind::Invite, false).unwrap();

        end_call_with(OTHER);
        assert_eq!(call_state::phase_for_peer(OTHER), call_state::CallPhase::Idle);
        assert!(call_is_live("running"));
        end_call_with(PK);
        assert_eq!(call_state::phase_for_peer(PK), call_state::CallPhase::Idle);
        assert!(!call_is_live("running"));
        assert!(crate::p2p::call_active::snapshot().is_none());
    }

    #[test]
    fn call_ended_by_peer_is_not_live() {
        let _lock = call_state::lock_call_state_tests();
        crate::p2p::call_active::on_voice_start("live-1", PK);
        assert!(call_is_live("live-1"));
        assert!(!call_is_live("older-call"));
        let _ = crate::p2p::call_active::take_if_call("live-1");
        assert!(!call_is_live("live-1"));
    }

    #[test]
    fn resolve_end_call_from_ringing_store_without_host_snapshot() {
        let _lock = call_state::lock_call_state_tests();
        call_state::clear_all_calls();
        if let Ok(mut g) = active_call().lock() {
            *g = None;
        }
        call_state::apply_inbound_ex(PK, "ring-1", crate::call_sig_v1::CallSigKind::Invite, false)
            .unwrap();
        let resolved = resolve_end_call_target().expect("ringing call");
        assert_eq!(resolved.0, "ring-1");
        assert_eq!(resolved.1, PK);
        call_state::clear_all_calls();
    }

    #[test]
    fn decline_answers_the_ringing_call_not_an_earlier_one() {
        let _lock = call_state::lock_call_state_tests();
        call_state::clear_all_calls();
        crate::p2p::call_active::clear();
        // Left over from a call that the other side ended.
        *active_call().lock().unwrap() = Some(("earlier".into(), PK.into()));
        call_state::apply_inbound_ex(PK, "ring-2", crate::call_sig_v1::CallSigKind::Invite, false)
            .unwrap();
        assert_eq!(resolve_end_call_target(), Some(("ring-2".into(), PK.into())));
        call_state::clear_all_calls();
        *active_call().lock().unwrap() = None;
    }
}

/// The call line as it is on screen: a computer rings for an incoming call, and drops the notice of
/// one that is over. A phone rings by itself, and what a caller hears is part of the call's sound.
pub fn note_call_banner(line: &str) {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static RANG: AtomicBool = AtomicBool::new(false);
        let rings = line.starts_with("Incoming");
        #[cfg(target_os = "ios")]
        {
            if rings && !RANG.load(Ordering::Relaxed) {
                crate::ios_calls::ring_in_front();
            }
            // While Apple's page is up, it rings.
            crate::call_tones::ring(rings && !crate::ios_calls::is_up());
        }
        #[cfg(not(target_os = "ios"))]
        crate::call_tones::ring(rings);
        if RANG.swap(rings, Ordering::Relaxed) && !rings {
            crate::incoming_call_notify::dismiss_incoming_call();
        }
    }
    let _ = line;
}
