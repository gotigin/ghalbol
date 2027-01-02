//! Text/voice/files, transcript, delivery, and network session.

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Value};

pub use crate::attach_v1::MAX_CAPTION_BYTES;
pub use crate::chat_about::{Question, Quote, Version};
pub use crate::file_transfer::{Action as FileAction, Standing as FileStanding};
use crate::chat_about::{About, AboutKind};
use crate::coord_runtime::parse_coord_urls;
use crate::p2p_runtime::{self, p2p_poll_event, p2p_start, p2p_sync_ui_session};
use crate::preferences_v1;

use super::contacts::note_outbound_trust;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
use super::identity::{keystore_exists, session_unlocked};
use super::{
    cfg, json_error, require_app_namespace, require_contact_pk, require_delivery_message_id,
};
use crate::contacts_v1;

pub fn fetch_attachment(peer_public_key_hex: &str, offer_id: &str) -> Result<String, String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let offer = require_delivery_message_id(offer_id)?;
    if let Some(ns) = crate::dm_event_handler::active_app_namespace() {
        if crate::file_transfer::act(&ns, &offer, FileAction::Resume).is_ok() {
            return Ok("Downloading".into());
        }
    }
    let v = p2p_runtime::p2p_attachment_fetch(&json!({
        "peer_public_key_hex": peer,
        "offer_id": offer,
        "start_grace_ms": 0,
    }));
    if v.get("downloading").and_then(|x| x.as_bool()) == Some(true) {
        return Ok("Downloading".into());
    }
    if v.get("ok").and_then(|x| x.as_bool()) == Some(false) {
        let err = v
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("could not download attachment");
        if err.contains("already in progress") {
            return Ok("Downloading".into());
        }
        return Err(err.to_string());
    }
    json_error(&v, "could not download attachment")?;
    Ok(v.get("local_path")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string())
}

fn validate_outbound_attachment_path(file_path: &str) -> Result<String, String> {
    let path = file_path.trim();
    if path.is_empty() || path.contains('\0') {
        return Err("file path is required".into());
    }
    if path.contains("..") {
        return Err("That file path is not allowed.".into());
    }
    if std::path::Path::new(path).is_dir() {
        return Err("attachment path must be a file".into());
    }
    let len = crate::local_media::len(&crate::local_media::active_config(), path)
        .ok_or("could not open attachment file")?;
    if len > crate::attach_v1::MAX_FILE_SIZE_BYTES && !crate::text_transport::delivery_primary_text() {
        return Err("attachment file is too large".into());
    }
    Ok(path.to_string())
}

/// Send a file with the text below it, empty for none.
pub fn send_attachment(peer_public_key_hex: &str, file_path: &str, caption: &str) -> Result<(), String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let path = validate_outbound_attachment_path(file_path)?;
    note_outbound_trust(&peer)?;
    if caption.trim().len() > MAX_CAPTION_BYTES {
        return Err("attachment caption too long".into());
    }
    let cfg = json!({ "file_path": path, "caption": caption });
    json_error(
        &p2p_runtime::p2p_send_attachment(&peer, &cfg),
        "could not send attachment",
    )
}

/// Pause, continue or cancel a large file on its way to or from the other person.
pub fn file_action(message_id: &str, action: FileAction) -> Result<(), String> {
    let mid = require_delivery_message_id(message_id)?;
    let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
    crate::file_transfer::act(&ns, &mid, action)
}

/// Every large file that is not finished, by the id of its message.
pub fn file_standings(app_namespace: &str) -> std::collections::HashMap<String, FileStanding> {
    crate::file_transfer::standings(app_namespace)
}

/// Name and size of a file that [`send_attachment`] could send, or `None` when it is gone.
pub fn file_to_send(path: &str) -> Option<(String, u64)> {
    let name = std::path::Path::new(path).file_name()?.to_string_lossy().into_owned();
    Some((name, crate::local_media::len(&crate::local_media::active_config(), path)?))
}

/// Android: keep a file picked as a `content://` URI, encrypted, in app storage, and give its path
/// for [`send_attachment`]. The picker gives access to it only for now, and the transcript keeps
/// the sender's local path for **Open**.
#[cfg(target_os = "android")]
pub fn keep_picked_file(app_namespace: &str, picked: &str) -> Result<String, String> {
    let (name, _, mut file) = crate::incoming_call_android::open_content_uri(picked)?;
    let path = crate::attach_v1::keep_to_send(app_namespace, &name, &mut file)?;
    Ok(path.display().to_string())
}

/// iPhone: the same for a file that the picker copied into the app's folder for passing files.
#[cfg(target_os = "ios")]
pub fn keep_picked_file(app_namespace: &str, picked: &str) -> Result<String, String> {
    let picked = std::path::Path::new(picked);
    let name = picked.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut file = std::fs::File::open(picked).map_err(|e| e.to_string())?;
    let kept = crate::attach_v1::keep_to_send(app_namespace, &name, &mut file);
    // The unencrypted copy has served.
    let _ = std::fs::remove_file(picked);
    Ok(kept?.display().to_string())
}

/// Remove a file that was kept for sending (a picked one on Android, a photo taken here) and is not
/// sent after all. Any other file is left alone.
pub fn drop_picked_file(app_namespace: &str, path: &str) {
    if let Err(e) = crate::attach_v1::drop_staged_file(app_namespace, path) {
        log_warning("Files", &format!("a file that was not sent is still kept: {e}"));
    }
}

/// How the messages of this device stand, for a person to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeliveryState {
    pub connected: bool,
    /// Own messages that have not reached the other person yet.
    pub waiting: usize,
}

/// Reads all chats, so not on the UI thread.
pub fn delivery_state(app_namespace: &str) -> DeliveryState {
    let now = crate::call_state::now_ms();
    let contacts = crate::contacts_v1::list_contacts(app_namespace).unwrap_or_default();
    let waiting = match crate::dm_transcript_store::read_chats(app_namespace) {
        Ok(chats) => contacts
            .iter()
            .filter(|c| c.has_public_key() && !c.is_blocked)
            .flat_map(|c| {
                crate::dm_transcript_store::merged_lines(&chats, app_namespace, std::slice::from_ref(&c.public_key_hex), None)
            })
            .filter(|line| waits(line, now))
            .count(),
        Err(e) => {
            log_warning("Delivery", &format!("waiting messages not counted: {e}"));
            0
        }
    };
    DeliveryState { connected: delivery_connected(), waiting }
}

pub fn delivery_connected() -> bool {
    crate::delivery_runtime::delivery_connection_status()["connected"] == true
}

/// The mailbox keeps a message for 30 days. An older one without an answer waits nowhere.
const KEPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;

fn waits(line: &crate::dm_transcript_store::StoredChatLine, now_ms: i64) -> bool {
    line.outgoing
        && matches!(line.delivery.as_str(), "pending" | "sent")
        && matches!(line.msg_kind.as_str(), "" | "text" | "voice" | "attachment_offer")
        && line.created_at_ms.is_some_and(|at| now_ms - at < KEPT_MS)
}

/// Resend a failed/expired outbound text, voice note, or attachment as a **new** upload.
pub fn resend_failed(peer_public_key_hex: &str, old_message_id: &str) -> Result<(), String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let mid = require_delivery_message_id(old_message_id)?;
    let ns = crate::dm_event_handler::active_app_namespace()
        .ok_or_else(|| "not unlocked".to_string())?;
    let lines = crate::dm_transcript_store::load_merged(&ns, &[peer.clone()], None)
        .map_err(|e| e.to_string())?;
    let line = lines
        .iter()
        .find(|l| {
            l.outgoing
                && l.message_id.as_deref().unwrap_or("") == mid
                && (l.delivery == "failed" || l.delivery == "pending")
        })
        .cloned()
        .ok_or_else(|| "no failed message to resend".to_string())?;
    let kind = line.msg_kind.trim();
    if kind.is_empty() || kind == "text" {
        // A message that was edited before it got through goes out as it reads now.
        let newest = crate::chat_about::shown(lines)
            .lines
            .into_iter()
            .find(|l| l.line.message_id == line.message_id)
            .map(|l| l.line.text);
        let text = newest.as_deref().unwrap_or(&line.text).trim();
        if text.is_empty() {
            return Err("message body empty".into());
        }
        return send_about(&peer, text, line.about.as_ref());
    }
    if kind == "voice" {
        let path = line
            .audio_path
            .as_deref()
            .or(line.local_path.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "voice file missing for resend".to_string())?;
        let opus = crate::local_media::read(&crate::local_media::active_config(), path)
            .map_err(|e| format!("read voice: {e}"))?;
        let duration_ms = line.duration_ms.unwrap_or(1).max(1);
        return send_voice_note(&peer, duration_ms, opus);
    }
    if kind == "attachment_offer" {
        let path = line
            .local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "attachment file missing for resend".to_string())?;
        return send_attachment(&peer, path, line.caption.as_deref().unwrap_or_default());
    }
    Err(format!("cannot resend msg_kind={kind}"))
}

/// One-shot quota warning for the chat chrome (clears after read).
pub fn take_delivery_quota_warning() -> Option<String> {
    crate::delivery_runtime::take_quota_warning()
}

/// Short line for chat chrome while the mailbox cannot be reached, with the likely reason.
pub fn delivery_offline_hint() -> Option<String> {
    // Nobody tries any more; the app says instead that the account is blocked.
    if crate::account_block::mailbox_is_closed() {
        return None;
    }
    let status = crate::delivery_runtime::delivery_connection_status();
    let url = status.get("delivery_url").and_then(|v| v.as_str()).unwrap_or("").trim();
    if url.is_empty() || status.get("connected").and_then(|v| v.as_bool()) == Some(true) {
        return None;
    }
    let reach = reachability_status();
    match reach.get("certain").and_then(|v| v.as_bool()) {
        Some(true) => Some(crate::i18n::t("en", "call_say_hidden_route")),
        _ => Some(crate::i18n::t("en", "err_network")),
    }
}

/// A line of the app itself for the in-app log.
pub fn log_warning(tag: &str, message: &str) {
    crate::p2p::native_log::warn(tag, message);
}

pub fn app_log_text() -> String {
    let lines = crate::p2p::native_log::recent_lines(std::time::SystemTime::now());
    if lines.is_empty() {
        "No log lines yet.".into()
    } else {
        lines.join("\n")
    }
}

/// Android started the process without a window, and none has come since: nobody reads, and new
/// messages need their notice.
static NO_WINDOW: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
pub(super) fn note_no_window() {
    NO_WINDOW.store(true, Ordering::SeqCst);
}

/// Start native connect in this process and register saved contacts.
pub fn start_network(app_namespace: &str) -> Result<Value, String> {
    let app_namespace = require_app_namespace(app_namespace)?;
    let roster = contacts_v1::list_contacts(app_namespace).map_err(|e| e.to_string())?;
    let dm_peers: Vec<Value> = roster
        .into_iter()
        .filter(|c| c.has_public_key())
        .map(|c| json!({ "public_key_hex": c.public_key_hex }))
        .collect();
    let (coord_urls, insecure) = coord_for_namespace(app_namespace);
    let mut cfg = json!({
        "app_namespace": app_namespace,
        "bootstrap_peers": [],
        "dm_peers": dm_peers,
        "coord_base_urls": coord_urls,
        "coord_insecure_tls": insecure,
    });
    if let Some(url) = delivery_url_from_env() {
        cfg["delivery_url"] = Value::String(url);
    }
    let result = p2p_start(&cfg);
    if result.get("ok").and_then(|x| x.as_bool()) == Some(false) {
        let err = result
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("p2p_start failed");
        return Err(err.to_string());
    }
    let _ = p2p_sync_ui_session(!NO_WINDOW.load(Ordering::SeqCst), None);
    crate::background::start();
    #[cfg(target_os = "linux")]
    crate::linux_desktop_launch::install_user_autostart();
    #[cfg(target_os = "android")]
    {
        crate::android_network::hold_multicast_lock(true);
        crate::incoming_call_android::dismiss_unlock_prompt();
        crate::incoming_call_android::stay_online(true);
    }
    Ok(result)
}

/// Android: `set_open_room` must not force the native read gate on when the app is backgrounded.
/// Desktop: the hub never calls `set_app_visible`, so an open room implies visible.
fn ui_visible_for_open_room_sync(opening_room: bool) -> bool {
    #[cfg(not(target_os = "android"))]
    {
        let _ = opening_room;
        true
    }
    #[cfg(target_os = "android")]
    {
        let _ = opening_room;
        crate::p2p::app_ui_visible()
    }
}

/// First launch on the desktop: install login start, and ask for the password if a keystore exists.
pub fn desktop_session_start(app_namespace: &str) {
    #[cfg(target_os = "linux")]
    crate::linux_desktop_launch::install_user_autostart();
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "windows"))]
    crate::desktop_notice::listen();
    #[cfg(target_os = "macos")]
    {
        crate::mac_app::hear_links();
        crate::mac_app::run_while_hidden();
    }
    // An iPhone opens the account by itself, and its window asks.
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
    if keystore_exists(app_namespace)
        && !session_unlocked()
        && !(cfg!(target_os = "ios") && super::opens_by_itself(app_namespace))
    {
        crate::desktop_notice::notify_unlock_needed();
    }
    #[cfg(target_os = "android")]
    if keystore_exists(app_namespace) && !session_unlocked() {
        crate::incoming_call_android::notify_unlock_needed();
    }
    let _ = app_namespace;
}

pub fn set_open_room(public_key_hex: Option<&str>) {
    crate::voice_note::chat_opened(public_key_hex);
    if let Some(peer) = public_key_hex {
        // A call that ends opens its chat again, also behind another app or window: its notice must stay.
        if ui_visible_for_open_room_sync(true) && !crate::connect::ui_session::window_behind() {
            crate::message_notify::clear_for_peer(peer);
        }
        // Hub unread suppression keys off foreground pk even when the read gate is off
        // (Android background). `p2p_sync_ui_session` may skip `SetForegroundPeer` when invisible.
        crate::p2p::sync_foreground_peer_now(Some(peer.to_string()));
    }
    let opening = public_key_hex.is_some();
    let _ = p2p_sync_ui_session(ui_visible_for_open_room_sync(opening), public_key_hex);
}

/// Android background: the open room stays, and new read acks stop until the app is visible again.
/// Linux does not call this for a brief focus change.
pub fn set_app_visible(visible: bool) {
    let room = crate::p2p::live_foreground_peer_pk();
    if visible {
        NO_WINDOW.store(false, Ordering::SeqCst);
        if let Some(peer) = room.as_deref() {
            crate::message_notify::clear_for_peer(peer);
        }
        #[cfg(target_os = "android")]
        crate::incoming_call_android::dismiss_unlock_prompt();
    }
    #[cfg(target_os = "android")]
    match (visible, crate::session_runtime::session_unlocked()) {
        // Opened without a window, the account may have been refused the service that keeps the app.
        (true, true) => crate::incoming_call_android::stay_online(true),
        (false, false) => crate::incoming_call_android::left_closed(),
        _ => {}
    }
    super::calls::rest_call_camera(!visible);
    #[cfg(target_os = "android")]
    crate::call_media::app_in_front(visible);
    let _ = p2p_sync_ui_session(visible, room.as_deref());
}

#[derive(Clone, Debug)]
pub struct ChatLine {
    pub outgoing: bool,
    pub text: String,
    pub delivery: String,
    pub kind: String,
    pub duration_ms: u32,
    pub audio_path: String,
    pub local_path: String,
    pub message_id: String,
    /// What was written below a photo or file.
    pub caption: String,
    /// Attachment size when known (offer / downloaded), else 0.
    pub size_bytes: u64,
    /// Quoted message, when this one answers another.
    pub reply_to: Option<Quote>,
    pub my_reaction: String,
    pub their_reaction: String,
    /// Path of a picture that the app shows itself, else empty. A small copy until a large photo
    /// has arrived.
    pub photo: String,
    /// When it was sent, else 0.
    pub at_ms: i64,
    /// When the text shown was written, 0 when it was never edited.
    pub edited_ms: i64,
    /// What it said before it was edited, oldest first.
    pub earlier: Vec<Version>,
    /// What `resend_failed` takes: the message, or its last edit.
    pub resend_id: String,
    /// Nothing proves who wrote it, although the sender's app signs messages.
    pub unsigned: bool,
    /// How a large file stands that has not arrived yet.
    pub transfer: Option<FileStanding>,
    /// It asks for the old messages of this chat.
    pub question: Option<Question>,
}

pub use crate::dm_transcript_store::{NewestLine, WindowEnd};

pub struct TranscriptPage {
    pub lines: Vec<ChatLine>,
    pub pinned: Option<Quote>,
    pub has_more: bool,
    /// The window ends before the newest message.
    pub has_newer: bool,
    pub newest: Option<NewestLine>,
}

/// Monotonic in-memory revision of the peer's transcript (bumped on every store
/// mutation: inbound text, outbound queue, acks). The UI compares this each poll
/// and reloads the open room only when it changed — cheap, and independent of
/// whether the originating event was surfaced through `poll_event`.
pub fn transcript_revision(app_namespace: &str, peer_public_key_hex: &str) -> u64 {
    let Ok(peer) = require_contact_pk(peer_public_key_hex) else {
        return 0;
    };
    crate::dm_transcript_store::thread_revision_for_keys(app_namespace, &[peer])
}

fn text_of(raw: &Value, key: &str) -> String {
    raw.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn quote_of(raw: &Value) -> Option<Quote> {
    Some(Quote {
        id: raw.get("id")?.as_str()?.to_string(),
        text: text_of(raw, "text"),
        outgoing: raw.get("outgoing").and_then(|x| x.as_bool()) == Some(true),
    })
}

fn versions_of(line: &Value) -> Vec<Version> {
    let earlier = line.get("earlier").and_then(|x| x.as_array()).map(Vec::as_slice).unwrap_or_default();
    earlier
        .iter()
        .map(|v| Version { text: text_of(v, "text"), at_ms: v.get("at_ms").and_then(|x| x.as_i64()).unwrap_or(0) })
        .collect()
}

/// Whether a [`ChatLine::photo`] is only the small copy of one that has not arrived yet.
pub fn is_small_copy(photo: &str) -> bool {
    crate::attach_v1::is_small_copy(photo)
}

/// The picture to show for a message.
fn photo_of(app_namespace: &str, line: &Value) -> String {
    if text_of(line, "msg_kind") != "attachment_offer" {
        return String::new();
    }
    let path = text_of(line, "local_path");
    if path.is_empty() {
        return crate::file_transfer::small_copy(app_namespace, &text_of(line, "message_id")).unwrap_or_default();
    }
    if crate::photo::is_photo_name(&path) { path } else { String::new() }
}

pub fn load_transcript(
    app_namespace: &str,
    peer_public_key_hex: &str,
    limit: usize,
) -> Result<TranscriptPage, String> {
    load_transcript_until(app_namespace, peer_public_key_hex, limit, None)
}

/// A window of `limit` messages that may end before the newest one.
pub fn load_transcript_until(
    app_namespace: &str,
    peer_public_key_hex: &str,
    limit: usize,
    end: Option<&WindowEnd>,
) -> Result<TranscriptPage, String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let cfg = json!({
        "app_namespace": app_namespace,
        "conversation_keys": [peer],
        "limit": limit.max(1),
        "window_end": end.map(|e| json!({ "message_id": e.message_id, "newer": e.newer })),
    });
    let v = p2p_runtime::p2p_transcript_load_merged(&cfg);
    if v.get("ok").and_then(|x| x.as_bool()) == Some(false) {
        let err = v
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("transcript load failed");
        return Err(err.to_string());
    }
    let lines = v
        .get("lines")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let has_more = v.get("has_more").and_then(|x| x.as_bool()).unwrap_or(false);
    let pinned = v.get("pinned").and_then(quote_of);
    let transfers = file_standings(app_namespace);
    Ok(TranscriptPage {
        has_more,
        has_newer: v.get("has_newer").and_then(|x| x.as_bool()).unwrap_or(false),
        newest: v.get("newest").filter(|n| n.is_object()).map(|n| NewestLine {
            message_id: text_of(n, "message_id"),
            outgoing: n.get("outgoing").and_then(|x| x.as_bool()).unwrap_or(false),
        }),
        pinned,
        lines: lines
            .into_iter()
            .map(|line| ChatLine {
                reply_to: line.get("reply_to").and_then(quote_of),
                my_reaction: text_of(&line, "my_reaction"),
                their_reaction: text_of(&line, "their_reaction"),
                photo: photo_of(app_namespace, &line),
                outgoing: line
                    .get("outgoing")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false),
                text: line
                    .get("text")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                delivery: line
                    .get("delivery")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                kind: line
                    .get("msg_kind")
                    .and_then(|x| x.as_str())
                    .unwrap_or("text")
                    .to_string(),
                duration_ms: line
                    .get("duration_ms")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0) as u32,
                audio_path: line
                    .get("audio_path")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                local_path: line
                    .get("local_path")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                message_id: line
                    .get("message_id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                caption: text_of(&line, "caption"),
                size_bytes: line.get("size_bytes").and_then(|x| x.as_u64()).unwrap_or(0),
                at_ms: line.get("created_at_ms").and_then(|x| x.as_i64()).unwrap_or(0),
                unsigned: line.get("unsigned").and_then(|x| x.as_bool()) == Some(true),
                question: match line.get("question").and_then(|x| x.as_str()) {
                    Some("open") => Some(Question::Open),
                    Some(_) => Some(Question::Answered),
                    None => None,
                },
                edited_ms: line.get("edited_ms").and_then(|x| x.as_i64()).unwrap_or(0),
                earlier: versions_of(&line),
                resend_id: text_of(&line, "resend_id"),
                transfer: transfers.get(&text_of(&line, "message_id")).copied(),
            })
            .collect(),
    })
}

pub fn send_voice_note(
    peer_public_key_hex: &str,
    duration_ms: u32,
    opus: Vec<u8>,
) -> Result<(), String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    if opus.is_empty() {
        return Err("voice note is empty".into());
    }
    if duration_ms == 0 || duration_ms > crate::voice_msg_v1::VOICE_MAX_DURATION_MS {
        return Err(format!(
            "voice duration must be 1..={}",
            crate::voice_msg_v1::VOICE_MAX_DURATION_MS
        ));
    }
    note_outbound_trust(&peer)?;
    let v = p2p_runtime::p2p_send_voice_dm(&peer, duration_ms, opus);
    if v.get("ok").and_then(|x| x.as_bool()) == Some(false) {
        let err = v
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("voice send failed");
        return Err(err.to_string());
    }
    Ok(())
}

pub fn voice_note_recording() -> bool {
    crate::voice_note::voice_note_recording()
}

/// Elapsed ms of the in-progress recording, or `None` when idle.
pub fn voice_note_elapsed_ms() -> Option<u32> {
    crate::voice_note::voice_note_elapsed_ms()
}

/// Drop the in-progress recording without sending.
pub fn voice_note_cancel() -> Result<(), String> {
    crate::voice_note::voice_note_cancel()
}

/// `Ok(None)` means recording started. `Ok(Some)` is the finished note.
pub fn voice_note_toggle() -> Result<Option<(u32, Vec<u8>)>, String> {
    crate::voice_note::voice_note_toggle()
}

/// End other apps' access to the file given to them by [`open_local_file`]. Needs no password, so
/// the app calls it when it starts and when it is locked.
pub fn remove_opened_copies() {
    crate::local_media::remove_open_copies();
}

/// The name to offer in the system's save dialog, if [`save_attachment`] cannot write to Downloads:
/// Android 9 and older allow that only to apps that may read all files.
#[cfg(target_os = "android")]
pub fn name_for_save_dialog(local_path: &str) -> Option<String> {
    crate::incoming_call_android::sdk_int()
        .is_ok_and(|sdk| sdk < 29)
        .then(|| crate::local_media::viewer_name(local_path))
}

/// An iPhone has no folder for downloads: the share sheet offers "Save to Files" and the photos.
#[cfg(target_os = "ios")]
pub fn share_attachment(local_path: &str) -> Result<(), String> {
    let copy = crate::local_media::copy_for_viewer(&crate::local_media::active_config(), local_path)
        .map_err(|_| "Attachment file is missing".to_string())?;
    crate::ios_app::share(None, vec![copy]);
    Ok(())
}

/// Copy a downloaded attachment to `document`, which the system's save dialog made or named.
#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn save_attachment_to(local_path: &str, document: &str) -> Result<(), String> {
    // Read it inside: the empty document exists already, and goes again if this fails.
    let content = |out: &mut dyn std::io::Write| {
        crate::local_media::own_source(&crate::local_media::active_config(), local_path)
            .map_err(|_| "Attachment file is missing".to_string())?
            .copy_to(out)
    };
    #[cfg(target_os = "ios")]
    return std::fs::File::create(document).map_err(|e| e.to_string()).and_then(|mut file| content(&mut file));
    #[cfg(target_os = "android")]
    crate::incoming_call_android::save_file_to_document(&content, document)
}

/// Copy a downloaded attachment into the user's Downloads folder.
/// Returns a short status string suitable for the chat status line.
pub fn save_attachment(local_path: &str) -> Result<String, String> {
    let content = crate::local_media::own_source(&crate::local_media::active_config(), local_path)
        .map_err(|_| "Attachment file is missing".to_string())?;
    let name = crate::local_media::viewer_name(local_path);
    #[cfg(target_os = "android")]
    {
        return crate::incoming_call_android::save_file_to_downloads(&|out| content.copy_to(out), &name);
    }
    #[cfg(not(target_os = "android"))]
    {
        let dest_dir = {
            #[cfg(target_os = "windows")]
            {
                std::env::var_os("USERPROFILE")
                    .map(std::path::PathBuf::from)
                    .map(|p| p.join("Downloads"))
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .map(|h| std::path::PathBuf::from(h).join("Downloads"))
                    })
                    .ok_or_else(|| "USERPROFILE/HOME unset".to_string())?
            }
            #[cfg(not(target_os = "windows"))]
            {
                let home = std::env::var_os("HOME").ok_or_else(|| "HOME unset".to_string())?;
                std::path::PathBuf::from(home).join("Downloads")
            }
        };
        std::fs::create_dir_all(&dest_dir).map_err(|e| format!("Downloads: {e}"))?;
        let mut dest = dest_dir.join(&name);
        if dest.exists() {
            let stem = dest
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("attachment");
            let ext = dest
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{e}"))
                .unwrap_or_default();
            for i in 1..1000 {
                let candidate = dest_dir.join(format!("{stem}-{i}{ext}"));
                if !candidate.exists() {
                    dest = candidate;
                    break;
                }
            }
        }
        let saved = std::fs::File::create(&dest)
            .map_err(|e| e.to_string())
            .and_then(|mut file| content.copy_to(&mut file));
        if let Err(e) = saved {
            // Half a file would look like the whole one.
            let _ = std::fs::remove_file(&dest);
            return Err(format!("Could not save attachment: {e}"));
        }
        Ok(format!("Saved to {}", dest.display()))
    }
}

pub fn play_voice_file(path: &str) -> Result<String, String> {
    if crate::voice_note::play_opus_file(path)? {
        Ok("Playing".into())
    } else {
        Ok("Stopped".into())
    }
}

pub fn play_voice_note(
    peer_public_key_hex: &str,
    message_id: &str,
    path: &str,
) -> Result<String, String> {
    if crate::voice_note::play_voice_note(peer_public_key_hex, message_id, path)? {
        Ok("Playing".into())
    } else {
        Ok("Stopped".into())
    }
}

/// The longest voice note. Nothing after it is recorded.
pub const VOICE_LONGEST_MS: u32 = crate::voice_msg_v1::VOICE_MAX_DURATION_MS;

/// What [`voice_play_progress`] calls a recording that is not sent yet.
pub const VOICE_DRAFT: &str = "draft";

/// Play a recording that is not sent yet, or stop it when it plays. It stays in memory: nothing
/// is written to the device, and nobody is told.
pub fn play_voice_draft(opus: &[u8]) -> Result<bool, String> {
    crate::voice_note::play_opus_bytes(VOICE_DRAFT, opus)
}

/// Text written and not sent yet, by contact key.
pub fn drafts(app_namespace: &str) -> std::collections::HashMap<String, String> {
    crate::drafts::load(&cfg(app_namespace)).unwrap_or_else(|e| {
        crate::flow_log::warn("Storage", format!("drafts: {e}"));
        Default::default()
    })
}

pub fn save_drafts(
    app_namespace: &str,
    drafts: &std::collections::HashMap<String, String>,
) -> Result<(), String> {
    crate::drafts::save(&cfg(app_namespace), drafts)
}

/// Like [`save_drafts`], in the background: for the window, which must not wait for the disk.
pub fn save_drafts_soon(
    app_namespace: &str,
    drafts: std::collections::HashMap<String, String>,
) -> Result<(), String> {
    crate::drafts::save_soon(&cfg(app_namespace), drafts)
}

/// The line for a voice note of this length, in the chat list and in the chat.
pub fn voice_line(duration_ms: u32) -> String {
    crate::voice_msg_v1::voice_preview(duration_ms)
}

/// Active voice-note playback `(path, elapsed_ms, duration_ms)`, if any.
pub fn voice_play_progress() -> Option<(String, u32, u32)> {
    crate::voice_note::voice_play_progress()
}

/// How much of this voice note is behind, 0 to 1, and whether it plays now.
pub fn voice_play_place(path: &str) -> (f32, bool) {
    crate::voice_note::voice_play_place(path)
}

/// Go to this place in a voice note, 0 to 1.
pub fn voice_play_seek(path: &str, part: f32) {
    crate::voice_note::voice_play_seek(path, part);
}

/// How fast voice notes play, in percent.
pub fn voice_speed() -> u32 {
    crate::voice_note::voice_speed()
}

pub fn voice_speed_next() -> u32 {
    crate::voice_note::voice_speed_next()
}

/// Whether the voice note that plays is heard at the ear. `None` when there is no choice: without an
/// earpiece, or with headphones.
pub fn voice_play_at_ear() -> Option<bool> {
    crate::voice_note::voice_play_at_ear()
}

/// Move the voice note that plays to the ear, or back to the loudspeaker. Holds for this chat.
pub fn voice_play_switch_ear() {
    crate::voice_note::voice_play_switch_ear();
}

pub fn stop_voice_play() {
    crate::voice_note::stop_voice_play();
}

/// File types that can run as a program on a computer when they are opened. **Open** never starts
/// them; the person can still save such a file and decide outside the app.
pub fn file_can_run(path: &str) -> bool {
    if cfg!(target_os = "android") {
        // Android asks before it installs anything.
        return false;
    }
    const EXTENSIONS: &[&str] = &[
        // Windows
        "exe", "com", "scr", "pif", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf",
        "wsh", "hta", "msi", "msp", "msix", "msixbundle", "appx", "appxbundle", "appinstaller",
        "application", "appref-ms", "cpl", "msc", "lnk", "url", "reg", "inf", "scf", "chm", "hlp",
        "gadget", "settingcontent-ms", "library-ms", "search-ms", "diagcab", "iso", "img", "vhd",
        "vhdx", "xll", "rdp",
        // Linux and macOS
        "desktop", "appimage", "sh", "bash", "run", "bin", "deb", "rpm", "flatpakref", "command",
        "app", "pkg", "dmg", "workflow", "terminal", "scpt", "applescript", "webloc", "inetloc",
        "fileloc", "ftploc", "afploc", "tool", "mpkg", "mobileconfig", "action", "shortcut", "zsh",
        "csh", "ksh",
        // Any
        "jar", "jnlp", "py", "pyw", "pyz", "pl", "rb",
    ];
    std::path::Path::new(path.trim())
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Show a photo or file in another app.
#[cfg(target_os = "android")]
pub fn open_local_file(path: &str) -> Result<(), String> {
    crate::local_media::open_in_viewer(&crate::local_media::active_config(), path)
}

/// Show a photo or file in another app.
#[cfg(not(target_os = "android"))]
pub fn open_local_file(path: &str) -> Result<(), String> {
    if file_can_run(path) {
        return Err("That file path is not allowed.".into());
    }
    let path = crate::local_media::copy_for_viewer(&crate::local_media::active_config(), path)
        .map_err(|_| "That file is not on this device yet.".to_string())?;
    #[cfg(target_os = "ios")]
    {
        crate::ios_app::open_file(path);
        Ok(())
    }
    #[cfg(target_os = "macos")]
    return crate::mac_app::open(&path.to_string_lossy());
    #[cfg(not(target_vendor = "apple"))]
    {
        #[cfg(target_os = "windows")]
        // Not `cmd /C start`: the sender chose the file name, and cmd would run what follows an `&`.
        let mut opener = std::process::Command::new("explorer.exe");
        #[cfg(not(target_os = "windows"))]
        let mut opener = std::process::Command::new("xdg-open");
        opener.arg(path).spawn().map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Soft UI/API ceiling — sealed delivery blobs stay well under the 4 MiB ciphertext cap.
pub const MAX_TEXT_DM_BYTES: usize = 64 * 1024;

pub fn send_text(peer_public_key_hex: &str, text: &str) -> Result<(), String> {
    send_about(&require_contact_pk(peer_public_key_hex)?, text, None)
}

/// Send a text that answers the message `reply_to`.
pub fn send_reply(peer_public_key_hex: &str, text: &str, reply_to: &str) -> Result<(), String> {
    send_change(peer_public_key_hex, text, AboutKind::Reply, reply_to)
}

/// Give one of our own texts a new version; both people can still see the earlier ones.
pub fn edit_message(peer_public_key_hex: &str, message_id: &str, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("message is empty".into());
    }
    send_change(peer_public_key_hex, text, AboutKind::Edit, message_id)?;
    refresh_preview(peer_public_key_hex)
}

/// Put `emoji` on a message, in place of an earlier reaction. Empty takes it back.
pub fn react(peer_public_key_hex: &str, message_id: &str, emoji: &str) -> Result<(), String> {
    send_change(peer_public_key_hex, emoji, AboutKind::React, message_id)?;
    if !emoji.is_empty() {
        // That is an answer too.
        let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
        super::no_reply_needed(&ns, peer_public_key_hex)?;
    }
    Ok(())
}

/// Pin a message at the top of the chat for both people, or take the pin away.
pub fn pin_message(peer_public_key_hex: &str, message_id: &str, pinned: bool) -> Result<(), String> {
    let (kind, text) = if pinned { (AboutKind::Pin, "📌") } else { (AboutKind::Unpin, "") };
    send_change(peer_public_key_hex, text, kind, message_id)
}

/// Remove one of our own messages here and on the other person's device. What the other device does
/// not have yet is taken out of the mailbox, so that nobody there learns of it.
pub fn delete_for_everyone(peer_public_key_hex: &str, message_id: &str) -> Result<(), String> {
    send_change(peer_public_key_hex, "", AboutKind::Delete, message_id)?;
    refresh_preview(peer_public_key_hex)
}

/// Whether the other device has this own message, as far as its receipts say.
pub fn has_arrived(peer_public_key_hex: &str, message_id: &str) -> bool {
    let rows = require_contact_pk(peer_public_key_hex).ok().and_then(|peer| {
        let ns = crate::dm_event_handler::active_app_namespace()?;
        crate::dm_transcript_store::load_merged(&ns, &[peer], None).ok()
    });
    let row = rows.into_iter().flatten().find(|l| l.message_id.as_deref() == Some(message_id));
    row.is_none_or(|l| !l.outgoing || !matches!(l.delivery.as_str(), "pending" | "failed" | "sent"))
}

/// Remove a message on this device only.
pub fn delete_for_me(peer_public_key_hex: &str, message_id: &str) -> Result<(), String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
    crate::dm_transcript_store::hide_message(&ns, &peer, message_id).map_err(|e| e.to_string())?;
    refresh_preview(&peer)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Ask the other person for the messages of this chat, with `text` as what they read.
pub fn ask_for_old_messages(peer_public_key_hex: &str, text: &str) -> Result<(), String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
    if crate::chat_resync::is_waiting(&ns, &peer, now_ms())? {
        return Err("Waiting for the answer".into());
    }
    let about = About::new(AboutKind::AskHistory, "chat").ok_or("message id invalid")?;
    send_about(&peer, text, Some(&about))
}

/// Send the messages of this chat to the person who asked for them with message `question`.
pub fn send_old_messages(peer_public_key_hex: &str, question: &str) -> Result<(), String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
    crate::chat_resync::answer(&ns, &peer, question, now_ms())?;
    crate::delivery_runtime::delivery_outbox_upkeep();
    Ok(())
}

fn refresh_preview(peer_public_key_hex: &str) -> Result<(), String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
    crate::dm_event_handler::refresh_preview(&ns, &peer, &peer);
    Ok(())
}

fn send_change(
    peer_public_key_hex: &str,
    text: &str,
    kind: AboutKind,
    message_id: &str,
) -> Result<(), String> {
    let peer = require_contact_pk(peer_public_key_hex)?;
    let about = About::new(kind, message_id).ok_or("message id invalid")?;
    let ns = crate::dm_event_handler::active_app_namespace().ok_or("not unlocked")?;
    let target = crate::dm_transcript_store::load_merged(&ns, &[peer.clone()], None)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|l| l.message_id.as_deref() == Some(about.id.as_str()))
        .ok_or("That message is no longer here")?;
    if kind == AboutKind::Delete && !target.outgoing {
        return Err("Only your own message can be deleted for everyone".into());
    }
    if kind == AboutKind::Edit && !(target.outgoing && crate::chat_about::is_text(&target)) {
        return Err("Only your own text can be edited".into());
    }
    if kind == AboutKind::Delete {
        // Before the deletion is stored: that one makes a message here say that it was deleted.
        let ids = crate::dm_transcript_store::take_back(&ns, &peer, &about.id).map_err(|e| e.to_string())?;
        if !ids.is_empty() {
            crate::delivery_runtime::taken_back(&peer, &ids);
        }
    }
    send_about(&peer, text, Some(&about))
}

fn send_about(peer: &str, text: &str, about: Option<&About>) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() && crate::chat_about::is_message(about) {
        return Err("message is empty".into());
    }
    if text.len() > MAX_TEXT_DM_BYTES {
        return Err(format!("message longer than {MAX_TEXT_DM_BYTES} bytes"));
    }
    note_outbound_trust(peer)?;
    let v = p2p_runtime::p2p_send_text_dm(peer, text, about);
    if v.get("ok").and_then(|x| x.as_bool()) == Some(false) {
        let err = v
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("send failed");
        return Err(err.to_string());
    }
    Ok(())
}

/// Desktop: the window came to the front or went behind another one. It decides about notices only.
pub fn set_window_focused(focused: bool) {
    crate::connect::ui_session::set_window_behind(!focused);
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
    if focused {
        crate::desktop_notice::close_unlock_notice();
    }
}

/// A notice was tapped: bring the window to the front, with this token of the compositor.
pub fn take_window_raise() -> Option<String> {
    crate::desktop_wake::take_window_raise()
}

/// The app exits: nobody would answer its notices.
pub fn close_notices() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
    crate::desktop_notice::close_all();
}

pub fn poll_event() -> Option<Value> {
    if crate::desktop_wake::take_incoming_call_wake() {
        return Some(json!({ "kind": "incoming_call_wake" }));
    }
    if crate::desktop_wake::take_unlock_wake() {
        return Some(json!({ "kind": "unlock_wake" }));
    }
    p2p_poll_event()
}

/// Where our servers are, for what runs before an account is open.
pub(crate) fn set_servers(app_namespace: &str) {
    let (urls, insecure) = coord_for_namespace(app_namespace);
    crate::coord_runtime::set_coord_base_urls(&urls, insecure);
    crate::delivery_runtime::set_delivery_url(delivery_url_from_env().as_deref());
}

/// Delivery mailbox URL for `start_network`. `GHALBOL_DELIVERY_URL_LOCAL` is a development-only
/// override; whichever URL is picked must pass the build profile's endpoint policy.
fn delivery_url_from_env() -> Option<String> {
    use crate::endpoint_policy::EndpointKind;
    let local = crate::endpoint_guard::override_env("GHALBOL_DELIVERY_URL_LOCAL");
    let baked = std::env::var("GHALBOL_DELIVERY_URL")
        .ok()
        .map(|raw| raw.trim().to_string())
        .filter(|t| !t.is_empty());
    for (key, url) in [
        ("GHALBOL_DELIVERY_URL_LOCAL", local),
        ("GHALBOL_DELIVERY_URL", baked),
    ] {
        let Some(url) = url else {
            continue;
        };
        match crate::endpoint_guard::allows(EndpointKind::Delivery, &url) {
            Ok(()) => return Some(url),
            Err(e) => {
                crate::flow_log::warn("policy", format!("ignored delivery URL from {key}: {e}"))
            }
        }
    }
    None
}

/// Coord URLs: `GHALBOL_COORD_URLS`, else the stored coord settings — each filtered by the build
/// profile's endpoint policy (a stored setting from another build never reaches production).
fn coord_for_namespace(app_namespace: &str) -> (Vec<String>, bool) {
    use crate::endpoint_guard::{filter_coord_urls, override_env};
    let insecure_env = override_env("GHALBOL_COORD_INSECURE_TLS")
        .is_some_and(|t| t == "1" || t.eq_ignore_ascii_case("true"));
    if let Ok(raw) = std::env::var("GHALBOL_COORD_URLS") {
        let urls = filter_coord_urls(parse_coord_urls(raw.trim()), "GHALBOL_COORD_URLS");
        if !urls.is_empty() {
            return (urls, insecure_env);
        }
    }
    let cfg = cfg(app_namespace);
    if let Ok((url, insecure_pref)) = preferences_v1::coord_settings_get(&cfg) {
        if let Some(url) = url {
            let urls = filter_coord_urls(parse_coord_urls(&url), "stored coord settings");
            if !urls.is_empty() {
                let insecure_pref = insecure_pref && !crate::endpoint_guard::is_production();
                return (urls, insecure_env || insecure_pref);
            }
        }
    }
    (Vec::new(), insecure_env)
}

/// How the mailbox is reached (`direct`, `unnamed`, `tor`) and why it last failed.
pub fn reachability_status() -> Value {
    let url = crate::delivery_runtime::delivery_url().unwrap_or_default();
    let host = crate::endpoint_policy::url_scheme_host(&url).map(|(_, host)| host).unwrap_or_default();
    crate::reachability::status_json(&host)
}
