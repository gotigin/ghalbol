//! Apply P2P DM events to contacts and the transcript. The app only displays the result.

use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::app_paths::{chat_transcript_v1_path, contacts_v1_path, storage_config_for_namespace};
use crate::chat_about::{About, AboutKind};
use crate::message_proof::Proof;
use crate::session_runtime::unlocked_identity_clone;
use crate::contacts_v1::{
    SavedContact, find_by_peer_id, find_by_public_key, is_valid_public_key_hex,
    merge_discovered_peer_id, record_inbound_preview, set_contact_availability_status,
    upsert_contact,
};
use crate::dm_transcript_store::{
    StoredChatLine, append_if_new, load_merged, patch_outgoing_delivery, patch_outgoing_received_at,
};
use crate::flow_log::{self, short_hex};
use crate::storage::base_data_dir;

struct HandlerState {
    app_namespace: String,
}

fn state_mx() -> &'static Mutex<Option<HandlerState>> {
    static S: OnceLock<Mutex<Option<HandlerState>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

pub fn set_p2p_handler_context(app_namespace: &str) {
    if let Ok(mut g) = state_mx().lock() {
        *g = Some(HandlerState {
            app_namespace: app_namespace.trim().to_string(),
        });
        let ns = app_namespace.trim();
        flow_log::info(
            "DM/store",
            format!("handler context set app_namespace={ns}"),
        );
        let cfg = storage_config_for_namespace(ns);
        if let Ok(base) = base_data_dir(&cfg) {
            flow_log::info("Storage", format!("base_data_dir={}", base.display()));
        }
        if let Ok(p) = contacts_v1_path(&cfg) {
            flow_log::info("Storage", format!("contacts_path={}", p.display()));
        }
        if let Ok(p) = chat_transcript_v1_path(&cfg) {
            flow_log::info("Storage", format!("transcript_path={}", p.display()));
        }
    }
}

pub fn clear_p2p_handler_context() {
    if let Ok(mut g) = state_mx().lock() {
        if g.is_some() {
            flow_log::info("DM/store", "handler context cleared");
        }
        *g = None;
    }
}

/// Active `app_namespace` from unlock / `p2p_start` (coord prefs, etc.).
pub fn active_app_namespace() -> Option<String> {
    state_mx()
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|s| s.app_namespace.clone()))
}

fn public_key_hex_from_event(ev: &Value) -> String {
    for key in ["sender_public_key_hex", "public_key_hex"] {
        let Some(s) = ev.get(key).and_then(|v| v.as_str()) else {
            continue;
        };
        let t = s.trim().to_lowercase();
        if is_valid_public_key_hex(&t) {
            return t;
        }
    }
    String::new()
}

fn conversation_key_from_event(ev: &Value) -> String {
    public_key_hex_from_event(ev)
}

/// Canonical transcript view key for poll/UI sync (identity wire when known).
pub fn transcript_poll_view_key(app_namespace: &str, ev: &Value) -> Option<String> {
    let kind = ev.get("kind")?.as_str()?;
    let raw = match kind {
        "dm_message" => {
            let pk = public_key_hex_from_event(ev);
            if is_valid_public_key_hex(&pk) {
                pk
            } else {
                let from = ev.get("from").and_then(|v| v.as_str()).unwrap_or("").trim();
                if from.is_empty() {
                    return None;
                }
                find_by_peer_id(app_namespace, from)
                    .ok()
                    .flatten()
                    .map(|c| {
                        if c.has_public_key() {
                            c.public_key_hex.trim().to_ascii_lowercase()
                        } else {
                            c.conversation_key()
                        }
                    })?
            }
        }
        "peer_identified" => {
            let pk = public_key_hex_from_event(ev);
            if !is_valid_public_key_hex(&pk) {
                return None;
            }
            pk
        }
        _ => return None,
    };
    let view = crate::dm_transcript_store::transcript_view_key(app_namespace, &raw);
    if view.is_empty() { None } else { Some(view) }
}

fn dm_ack_sender_matches(sender_pk: &str, contact: &SavedContact) -> bool {
    is_valid_public_key_hex(sender_pk)
        && contact.has_public_key()
        && crate::public_key_util::same_contact_pk(sender_pk, &contact.public_key_hex)
}

fn outbound_delivery_for_ack(msg_kind: &str) -> &'static str {
    match msg_kind.trim() {
        "ack_read" => "read",
        "ack_played" => "played",
        "attachment_complete" => "downloaded",
        _ => "delivered",
    }
}

/// Outbound rows can live under a peer-id bucket until identity merge — patch every lookup key.
fn patch_outgoing_delivery_merged(
    ns: &str,
    lookup_keys: &[String],
    ref_id: &str,
    delivery: &str,
) -> Result<bool, crate::dm_transcript_store::TranscriptStoreError> {
    let mut changed = false;
    for key in lookup_keys {
        if patch_outgoing_delivery(ns, key, ref_id, delivery)? {
            changed = true;
        }
    }
    Ok(changed)
}

fn patch_outgoing_received_at_merged(
    ns: &str,
    lookup_keys: &[String],
    ref_id: &str,
    received_at_ms: i64,
) -> Result<bool, crate::dm_transcript_store::TranscriptStoreError> {
    let mut changed = false;
    for key in lookup_keys {
        if patch_outgoing_received_at(ns, key, ref_id, received_at_ms)? {
            changed = true;
        }
    }
    Ok(changed)
}

/// Persist inbound text as soon as the DM stream delivers it (must not wait for UI poll).
/// On an error it is not saved and must not be confirmed; the same holds for the two below.
pub fn persist_inbound_text_on_wire(
    from_peer_id: &str,
    message_id: &str,
    text: &str,
    about: Option<&About>,
    proof: Option<&Proof>,
    sender_public_key_hex: &str,
    created_at_ms: i64,
    received_at_ms: i64,
) -> Result<bool, String> {
    let ev = serde_json::json!({
        "kind": "dm_message",
        "from": from_peer_id,
        "id": message_id,
        "msg_kind": "text",
        "text": text,
        "about": about.map(About::to_json),
        "proof": proof.map(Proof::to_json),
        "sender_public_key_hex": sender_public_key_hex,
        "created_at_ms": created_at_ms,
        "received_at_ms": received_at_ms,
    });
    try_apply_p2p_event_json(&ev)
}

/// Persist inbound voice as soon as the DM stream/delivery worker decrypts it.
pub fn persist_inbound_voice_on_wire(
    from_peer_id: &str,
    message_id: &str,
    duration_ms: u32,
    audio_path: &str,
    proof: Option<&Proof>,
    sender_public_key_hex: &str,
    created_at_ms: i64,
    received_at_ms: i64,
) -> Result<bool, String> {
    let preview = crate::voice_msg_v1::voice_preview(duration_ms);
    let ev = serde_json::json!({
        "kind": "dm_message",
        "from": from_peer_id,
        "id": message_id,
        "msg_kind": "voice",
        "text": preview,
        "duration_ms": duration_ms,
        "audio_path": audio_path,
        "proof": proof.map(Proof::to_json),
        "sender_public_key_hex": sender_public_key_hex,
        "created_at_ms": created_at_ms,
        "received_at_ms": received_at_ms,
    });
    try_apply_p2p_event_json(&ev)
}

/// Persist an inbound attachment as soon as the sealed DM is accepted.
/// When `local_path` is set (mailbox delivery / LAN inline), the file is already on disk.
pub fn persist_inbound_attachment_offer_on_wire(
    from_peer_id: &str,
    message_id: &str,
    file_name: &str,
    caption: &str,
    mime_type: &str,
    size_bytes: u64,
    proof: Option<&Proof>,
    sender_public_key_hex: &str,
    created_at_ms: i64,
    received_at_ms: i64,
    local_path: Option<&str>,
) -> Result<bool, String> {
    let mut ev = serde_json::json!({
        "kind": "dm_message",
        "from": from_peer_id,
        "id": message_id,
        "msg_kind": "attachment_offer",
        "file_name": file_name,
        "caption": caption,
        "mime_type": mime_type,
        "size_bytes": size_bytes,
        "proof": proof.map(Proof::to_json),
        "sender_public_key_hex": sender_public_key_hex,
        "created_at_ms": created_at_ms,
        "received_at_ms": received_at_ms,
    });
    if let Some(path) = local_path.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(obj) = ev.as_object_mut() {
            obj.insert("local_path".to_string(), serde_json::json!(path));
        }
    }
    try_apply_p2p_event_json(&ev)
}

/// Returns `true` when contacts or transcript were updated (UI should refresh).
pub fn apply_p2p_event_json(ev: &Value) -> bool {
    try_apply_p2p_event_json(ev).unwrap_or(false)
}

/// Like [`apply_p2p_event_json`]. An error means that a message is not saved, so whoever sent it
/// must not be told that it has arrived.
fn try_apply_p2p_event_json(ev: &Value) -> Result<bool, String> {
    let kind = ev.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let Ok(mut g) = state_mx().lock() else {
        return Err("handler context lost".into());
    };
    let Some(st) = g.as_mut() else {
        if kind == "dm_message" || kind == "peer_identified" {
            flow_log::warn(
                "DM/store",
                "event ignored: handler context not set (p2p_start?)",
            );
        }
        return Err("handler context not set".into());
    };
    let ns = st.app_namespace.clone();
    drop(g);

    match kind {
        "peer_identified" => {
            let pk = public_key_hex_from_event(ev);
            if is_valid_public_key_hex(&pk) {
                flow_log::info(
                    "DM/store",
                    format!("merge discovered pk={}", short_hex(&pk)),
                );
                let _ = merge_discovered_peer_id(&ns, &pk, "");
                return Ok(true);
            }
            flow_log::warn(
                "DM/store",
                format!(
                    "peer_identified skipped: pk_valid={}",
                    is_valid_public_key_hex(&pk)
                ),
            );
        }
        "dm_message" => {
            let msg_kind = ev.get("msg_kind").and_then(|v| v.as_str()).unwrap_or("");
            if msg_kind == "text" {
                return apply_inbound_text(&ns, ev);
            }
            if msg_kind == "voice" {
                return apply_inbound_voice(&ns, ev);
            }
            if msg_kind == "attachment_offer" {
                return apply_inbound_attachment_offer(&ns, ev);
            }
            if msg_kind == "availability_status" {
                return Ok(apply_inbound_availability_status(&ns, ev));
            }
            if msg_kind == "ack_received" || msg_kind == "ack_read" || msg_kind == "ack_played" {
                return Ok(apply_inbound_ack(&ns, ev, msg_kind));
            }
            if msg_kind == "attachment_complete" {
                return Ok(apply_inbound_ack(&ns, ev, msg_kind));
            }
            flow_log::warn(
                "DM/store",
                format!("dm_message ignored: unknown msg_kind={msg_kind}"),
            );
        }
        _ => {}
    }
    Ok(false)
}

/// Transcript keys for poll replay — pk + peer-id buckets (DESIGN.md § Transcript threads).
pub(crate) fn inbound_transcript_lookup_keys(
    ns: &str,
    conv_key: &str,
    sender_pk: &str,
    wire_peer_id: &str,
) -> Vec<String> {
    let mut keys = Vec::new();
    let mut push = |k: &str| {
        let t = k.trim();
        if !t.is_empty() && !keys.iter().any(|x| x == t) {
            keys.push(t.to_string());
        }
    };
    push(conv_key);
    if is_valid_public_key_hex(sender_pk) {
        push(sender_pk);
    }
    if !wire_peer_id.is_empty() {
        push(wire_peer_id);
    }
    if let Ok(Some(c)) = find_by_public_key(ns, sender_pk) {
        push(&c.conversation_key());
    }
    if let Ok(Some(c)) = find_by_peer_id(ns, wire_peer_id) {
        push(&c.conversation_key());
        if c.has_public_key() {
            push(&c.public_key_hex);
        }
    }
    keys
}

fn inbound_text_already_in_transcript(
    ns: &str,
    msg_id: &str,
    conv_key: &str,
    sender_pk: &str,
    wire_peer_id: &str,
) -> bool {
    if msg_id.is_empty() {
        return false;
    }
    let keys = inbound_transcript_lookup_keys(ns, conv_key, sender_pk, wire_peer_id);
    let rows = load_merged(ns, &keys, Some(wire_peer_id)).unwrap_or_default();
    rows.iter()
        .any(|r| !r.outgoing && r.message_id.as_deref().map(str::trim) == Some(msg_id))
}

fn contact_is_blocked(ns: &str, sender_pk: &str, from_key: &str) -> bool {
    if is_valid_public_key_hex(sender_pk) {
        return crate::contacts_v1::is_shut_out(ns, sender_pk);
    }
    if let Ok(Some(c)) = find_by_peer_id(ns, from_key) {
        return c.is_blocked;
    }
    false
}

fn apply_inbound_availability_status(ns: &str, ev: &Value) -> bool {
    let my_pk = unlocked_identity_clone()
        .ok()
        .map(|id| id.public_key_hex())
        .unwrap_or_default();
    let sender_pk = public_key_hex_from_event(ev);
    let status = ev
        .get("status")
        .or_else(|| ev.get("text"))
        .and_then(|v| v.as_str())
        .and_then(crate::preferences_v1::sanitize_peer_display_alias);
    if !is_valid_public_key_hex(&sender_pk) {
        return false;
    }
    if is_valid_public_key_hex(&my_pk) && sender_pk == my_pk {
        return false;
    }
    // Only of people in the list: a status adds nobody.
    if crate::contacts_v1::is_shut_out(ns, &sender_pk)
        || !matches!(find_by_public_key(ns, &sender_pk), Ok(Some(_)))
    {
        return false;
    }
    match set_contact_availability_status(ns, &sender_pk, status.as_deref()) {
        Ok(_) => true,
        Err(e) => {
            flow_log::warn(
                "DM/store",
                format!(
                    "availability_status skipped pk={}: {e}",
                    short_hex(&sender_pk)
                ),
            );
            false
        }
    }
}

/// The sender deleted this message before it got here, so there is nothing to announce.
fn already_deleted(ns: &str, conv_key: &str, message_id: &str) -> bool {
    load_merged(ns, &[conv_key.to_string()], None).unwrap_or_default().iter().any(|row| {
        let about = row.about.as_ref().filter(|a| a.kind == AboutKind::Delete);
        !row.outgoing && about.is_some_and(|a| a.id == message_id)
    })
}

/// The chat list must not keep showing a message that was deleted, or its old text.
pub(crate) fn refresh_preview(ns: &str, conv_key: &str, public_key_hex: &str) {
    let done = newest_message(ns, conv_key).and_then(|last| {
        let text = last.map_or(String::new(), |(text, _)| text);
        if text.is_empty() || text == crate::chat_about::DELETED_TEXT {
            crate::contacts_v1::set_your_turn(ns, public_key_hex, false).map_err(|e| e.to_string())?;
        }
        crate::contacts_v1::replace_preview(ns, public_key_hex, &text).map_err(|e| e.to_string())
    });
    if let Err(e) = done {
        flow_log::warn("DM/store", format!("preview not refreshed: {e}"));
    }
}

/// The newest message in the chat list, `unread` if the chat is not in sight. It may come into sight
/// right now: opening clears the count after the room is set, so looking again afterwards leaves none.
fn count_inbound(ns: &str, sender_pk: &str, from_key: &str, text: &str, unread: bool, at: i64) {
    let _ = record_inbound_preview(ns, sender_pk, text, unread, Some(at));
    if unread && crate::connect::ui_session::inbound_suppresses_hub_unread(sender_pk, from_key) {
        let _ = crate::contacts_v1::clear_unread(ns, sender_pk);
    }
}

/// The chat list shows the newest line this device has: after a call, or when a contact is added again.
/// `unread` counts it as news, as a missed call is.
pub(crate) fn restore_preview(ns: &str, public_key_hex: &str, unread: bool) {
    let done = newest_message(ns, public_key_hex).and_then(|last| {
        let Some((text, at)) = last else { return Ok(()) };
        crate::contacts_v1::record_thread_message_preview(ns, public_key_hex, &text, unread, at)
            .map_err(|e| e.to_string())
    });
    if let Err(e) = done {
        flow_log::warn("DM/store", format!("preview not restored: {e}"));
    }
}

/// [`restore_preview`] for many contacts at once, without unread messages.
pub(crate) fn restore_previews(ns: &str, public_keys_hex: &[&str]) {
    if public_keys_hex.is_empty() {
        return;
    }
    let chats = match crate::dm_transcript_store::read_chats(ns) {
        Ok(chats) => chats,
        Err(e) => return flow_log::warn("DM/store", format!("previews not restored: {e}")),
    };
    if chats.get(ns).and_then(Value::as_object).is_none_or(|chats| chats.is_empty()) {
        return;
    }
    let previews: Vec<_> = public_keys_hex
        .iter()
        .filter_map(|key| {
            let rows = crate::dm_transcript_store::merged_lines(&chats, ns, &[key.to_string()], None);
            let (text, at) = newest_of(rows)?;
            Some((*key, text, at.unwrap_or_else(crate::contacts_v1::now_ms)))
        })
        .collect();
    if let Err(e) = crate::contacts_v1::restore_previews(ns, &previews) {
        flow_log::warn("DM/store", format!("previews not restored: {e}"));
    }
}

/// What the chat list shows of a chat's newest message, and its time.
fn newest_message(ns: &str, conv_key: &str) -> Result<Option<(String, Option<i64>)>, String> {
    let rows = crate::dm_transcript_store::load_merged(ns, &[conv_key.to_string()], None).map_err(|e| e.to_string())?;
    Ok(newest_of(rows))
}

fn newest_of(rows: Vec<crate::dm_transcript_store::StoredChatLine>) -> Option<(String, Option<i64>)> {
    crate::chat_about::shown(rows).lines.pop().map(|l| {
        let text = match (l.line.msg_kind.as_str(), &l.line.file_name) {
            (crate::chat_about::DELETED, _) => crate::chat_about::DELETED_TEXT.to_string(),
            (_, Some(name)) => {
                crate::attach_v1::attachment_line(name, l.line.caption.as_deref().unwrap_or_default())
            }
            _ => l.line.text,
        };
        (text, l.line.created_at_ms)
    })
}

/// Keep one part of a chat that `sender` sends again because we asked. True if it was one.
pub(crate) fn persist_inbound_history(
    ns: &str,
    me: &str,
    sender: &str,
    message_id: &str,
    question: &str,
    rows: &[Value],
    now_ms: i64,
) -> Result<bool, String> {
    let sender = crate::public_key_util::normalize_contact_identity_wire(sender)?;
    let contact = find_by_public_key(ns, &sender).map_err(|e| e.to_string())?;
    let Some(contact) = contact.filter(|_| !crate::contacts_v1::is_shut_out(ns, &sender)) else {
        return Ok(false);
    };
    let peer = contact.public_key_hex.trim();
    let kept = crate::chat_resync::receive(ns, me, peer, message_id, question, rows, now_ms)?;
    if kept {
        refresh_preview(ns, &contact.conversation_key(), peer);
    }
    Ok(kept)
}

/// Somebody who wrote or called without being in the contacts.
fn sender_not_added(public_key_hex: &str) -> SavedContact {
    SavedContact {
        public_key_hex: public_key_hex.to_string(),
        display_alias: None,
        availability_status: None,
        last_message_preview: None,
        last_message_at_ms: None,
        unread_count: 0,
        created_at_ms: None,
        updated_at_ms: None,
        is_known: false,
        is_blocked: false,
        chat_room_exit_at_ms: None,
        hide_address: false,
        your_turn: false,
        muted_until_ms: None,
        categories: Vec::new(),
        imported: false,
    }
}

/// `sender` called while this device could not be reached. True when the chat has a new line for it.
pub(crate) fn persist_missed_call(
    sender: &str,
    call: &crate::call_history::MissedCall,
) -> Result<bool, String> {
    let ns = active_app_namespace().ok_or("app namespace not set")?;
    let sender = crate::public_key_util::normalize_contact_identity_wire(sender)?;
    if crate::contacts_v1::is_shut_out(&ns, &sender) {
        return Ok(false);
    }
    let peer = match find_by_public_key(&ns, &sender).map_err(|e| e.to_string())? {
        Some(contact) => contact.public_key_hex,
        None => upsert_contact(&ns, sender_not_added(&sender)).map_err(|e| e.to_string())?.public_key_hex,
    };
    crate::call_history::record_missed_while_away(peer.trim(), call)
}

fn apply_inbound_text(ns: &str, ev: &Value) -> Result<bool, String> {
    let my_pk = unlocked_identity_clone()
        .ok()
        .map(|id| id.public_key_hex())
        .unwrap_or_default();
    let sender_pk = public_key_hex_from_event(ev);
    let from_key = conversation_key_from_event(ev);
    let wire_peer_id = ev.get("from").and_then(|v| v.as_str()).unwrap_or("").trim();
    let text = ev.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let msg_id = ev.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
    let about = ev.get("about").and_then(About::from_json);
    let is_message = crate::chat_about::is_message(about.as_ref());
    if (text.is_empty() && is_message) || from_key.is_empty() {
        flow_log::warn(
            "DM/store",
            format!("inbound text dropped: empty text or from (id={msg_id})"),
        );
        return Ok(false);
    }
    if is_valid_public_key_hex(&my_pk) && sender_pk == my_pk {
        flow_log::info(
            "DM/store",
            format!("inbound text ignored: own message id={msg_id}"),
        );
        return Ok(false);
    }
    if contact_is_blocked(ns, &sender_pk, wire_peer_id) {
        flow_log::info(
            "DM/store",
            format!(
                "inbound text ignored: blocked sender pk={}",
                short_hex(&sender_pk)
            ),
        );
        return Ok(false);
    }

    let mut skip_unread =
        crate::connect::ui_session::inbound_suppresses_hub_unread(&sender_pk, &from_key);

    let contact = if is_valid_public_key_hex(&sender_pk) {
        find_by_public_key(ns, &sender_pk).ok().flatten()
    } else {
        None
    }
    .or_else(|| find_by_peer_id(ns, &from_key).ok().flatten());
    let conv_key = contact
        .as_ref()
        .map(|c| c.conversation_key())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| {
            if is_valid_public_key_hex(&sender_pk) {
                sender_pk.clone()
            } else {
                from_key.clone()
            }
        });

    // Wire persists on receive; poll replays the same event — bump unread/append only once per id.
    let poll_replay =
        inbound_text_already_in_transcript(ns, msg_id, &conv_key, &sender_pk, wire_peer_id);
    if poll_replay {
        skip_unread = true;
    }
    if poll_replay {
        flow_log::info(
            "DM/store",
            format!("inbound text replay id={msg_id} conv={conv_key} — skip unread/append"),
        );
    }

    let mut changed = false;
    let deleted = already_deleted(ns, &conv_key, msg_id);
    let created_at_ms = ev
        .get("created_at_ms")
        .and_then(|v| v.as_i64())
        .filter(|&t| t > 0)
        .unwrap_or_else(now_ms);
    let received_at_ms = ev
        .get("received_at_ms")
        .and_then(|v| v.as_i64())
        .filter(|&t| t > 0)
        .unwrap_or_else(now_ms);
    let local_id = format!("bg-{created_at_ms}-{}", from_key.len());
    let line_from = if !wire_peer_id.is_empty() {
        wire_peer_id.to_string()
    } else {
        from_key.clone()
    };
    let line = StoredChatLine {
        local_id,
        text: text.to_string(),
        outgoing: false,
        from: Some(line_from.clone()),
        message_id: ev.get("id").and_then(|v| v.as_str()).map(str::to_string),
        delivery: "pending".to_string(),
        created_at_ms: Some(created_at_ms),
        received_at_ms: Some(received_at_ms),
        read_ack_sent: false,
        played_ack_sent: false,
        no_proof: false,
        proof: ev.get("proof").and_then(Proof::from_json),
        receipt: None,
        about: about.clone(),
        msg_kind: "text".to_string(),
        duration_ms: None,
        audio_path: None,
        file_name: None,
        caption: None,
        mime_type: None,
        size_bytes: None,
        local_path: None,
    };
    // First of all: who is told about a message must find it, and an error keeps it in the mailbox.
    if !poll_replay {
        match append_if_new(ns, &conv_key, line) {
            Ok(_) => {
                flow_log::info(
                    "DM/store",
                    format!(
                        "transcript append inbound id={msg_id} conv={conv_key} from={line_from} len={}",
                        text.len()
                    ),
                );
                changed = true;
            }
            Err(e) => {
                flow_log::warn(
                    "DM/store",
                    format!("transcript append failed id={msg_id} conv={conv_key}: {e}"),
                );
                return Err(e.to_string());
            }
        }
    }
    if is_valid_public_key_hex(&sender_pk) {
        if find_by_public_key(ns, &sender_pk).ok().flatten().is_none() {
            flow_log::info(
                "DM/store",
                format!(
                    "auto-create contact from inbound text pk={}",
                    short_hex(&sender_pk)
                ),
            );
            let _ = upsert_contact(ns, sender_not_added(&sender_pk));
        }
        let at = ev
            .get("created_at_ms")
            .and_then(|v| v.as_i64())
            .filter(|&t| t > 0)
            .unwrap_or_else(now_ms);
        let show = is_message && !deleted;
        if !poll_replay && show {
            let bump_unread = !skip_unread;
            count_inbound(ns, &sender_pk, &from_key, text, bump_unread, at);
            if bump_unread || crate::connect::ui_session::window_behind() {
                crate::message_notify::notify_inbound(
                    &sender_pk,
                    crate::message_notify::Arrived::Text,
                );
            }
            changed = true;
        }
    }
    if !poll_replay
        && about.is_some_and(|a| matches!(a.kind, AboutKind::Delete | AboutKind::Edit))
    {
        refresh_preview(ns, &conv_key, &sender_pk);
    }
    Ok(changed)
}

fn apply_inbound_voice(ns: &str, ev: &Value) -> Result<bool, String> {
    let my_pk = unlocked_identity_clone()
        .ok()
        .map(|id| id.public_key_hex())
        .unwrap_or_default();
    let sender_pk = public_key_hex_from_event(ev);
    let from_key = conversation_key_from_event(ev);
    let wire_peer_id = ev.get("from").and_then(|v| v.as_str()).unwrap_or("").trim();
    let msg_id = ev.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
    let duration_ms = ev
        .get("duration_ms")
        .and_then(|v| v.as_u64())
        .map(|n| n as u32);
    let audio_path = ev
        .get("audio_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if !msg_id.is_empty() && audio_path.is_empty() {
        // Poll replay after wire persistence carries metadata only; transcript already has the path.
        return Ok(false);
    }
    if msg_id.is_empty() || from_key.is_empty() {
        flow_log::warn(
            "DM/store",
            format!("inbound voice dropped: missing id/from/audio_path (id={msg_id})"),
        );
        return Ok(false);
    }
    if is_valid_public_key_hex(&my_pk) && sender_pk == my_pk {
        flow_log::info(
            "DM/store",
            format!("inbound voice ignored: own message id={msg_id}"),
        );
        return Ok(false);
    }
    if contact_is_blocked(ns, &sender_pk, wire_peer_id) {
        flow_log::info(
            "DM/store",
            format!(
                "inbound voice ignored: blocked sender pk={}",
                short_hex(&sender_pk)
            ),
        );
        return Ok(false);
    }

    let mut skip_unread =
        crate::connect::ui_session::inbound_suppresses_hub_unread(&sender_pk, &from_key);

    let contact = if is_valid_public_key_hex(&sender_pk) {
        find_by_public_key(ns, &sender_pk).ok().flatten()
    } else {
        None
    }
    .or_else(|| find_by_peer_id(ns, &from_key).ok().flatten());
    let conv_key = contact
        .as_ref()
        .map(|c| c.conversation_key())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| {
            if is_valid_public_key_hex(&sender_pk) {
                sender_pk.clone()
            } else {
                from_key.clone()
            }
        });

    let poll_replay =
        inbound_text_already_in_transcript(ns, msg_id, &conv_key, &sender_pk, wire_peer_id);
    if poll_replay {
        skip_unread = true;
        flow_log::info(
            "DM/store",
            format!("inbound voice replay id={msg_id} conv={conv_key} — skip unread/append"),
        );
    }

    let preview = ev
        .get("text")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::voice_msg_v1::voice_preview(duration_ms.unwrap_or(1)));

    let mut changed = false;
    let deleted = already_deleted(ns, &conv_key, msg_id);
    let created_at_ms = ev
        .get("created_at_ms")
        .and_then(|v| v.as_i64())
        .filter(|&t| t > 0)
        .unwrap_or_else(now_ms);
    let received_at_ms = ev
        .get("received_at_ms")
        .and_then(|v| v.as_i64())
        .filter(|&t| t > 0)
        .unwrap_or_else(now_ms);
    let local_id = format!("bg-{created_at_ms}-{}", from_key.len());
    let line_from = if !wire_peer_id.is_empty() {
        wire_peer_id.to_string()
    } else {
        from_key.clone()
    };
    let line = StoredChatLine {
        local_id,
        text: preview.clone(),
        outgoing: false,
        from: Some(line_from.clone()),
        message_id: Some(msg_id.to_string()),
        delivery: "pending".to_string(),
        created_at_ms: Some(created_at_ms),
        received_at_ms: Some(received_at_ms),
        read_ack_sent: false,
        played_ack_sent: false,
        no_proof: false,
        proof: ev.get("proof").and_then(Proof::from_json),
        receipt: None,
        about: None,
        msg_kind: "voice".to_string(),
        duration_ms,
        audio_path: Some(audio_path.to_string()),
        file_name: None,
        caption: None,
        mime_type: Some("audio/opus".to_string()),
        size_bytes: None,
        local_path: Some(audio_path.to_string()),
    };
    // First of all: who is told about a message must find it, and an error keeps it in the mailbox.
    if !poll_replay {
        match append_if_new(ns, &conv_key, line) {
            Ok(_) => {
                flow_log::info(
                    "DM/store",
                    format!(
                        "transcript append inbound voice id={msg_id} conv={conv_key} from={line_from}"
                    ),
                );
                changed = true;
            }
            Err(e) => {
                flow_log::warn(
                    "DM/store",
                    format!("transcript append voice failed id={msg_id} conv={conv_key}: {e}"),
                );
                return Err(e.to_string());
            }
        }
    }
    if is_valid_public_key_hex(&sender_pk) {
        if find_by_public_key(ns, &sender_pk).ok().flatten().is_none() {
            flow_log::info(
                "DM/store",
                format!(
                    "auto-create contact from inbound voice pk={}",
                    short_hex(&sender_pk)
                ),
            );
            let _ = upsert_contact(ns, sender_not_added(&sender_pk));
        }
        let at = ev
            .get("created_at_ms")
            .and_then(|v| v.as_i64())
            .filter(|&t| t > 0)
            .unwrap_or_else(now_ms);
        if !poll_replay && !deleted {
            let bump_unread = !skip_unread;
            count_inbound(ns, &sender_pk, &from_key, &preview, bump_unread, at);
            if bump_unread || crate::connect::ui_session::window_behind() {
                crate::message_notify::notify_inbound(
                    &sender_pk,
                    crate::message_notify::Arrived::Voice,
                );
            }
            changed = true;
        }
    }
    Ok(changed)
}

fn apply_inbound_attachment_offer(ns: &str, ev: &Value) -> Result<bool, String> {
    let my_pk = unlocked_identity_clone()
        .ok()
        .map(|id| id.public_key_hex())
        .unwrap_or_default();
    let sender_pk = public_key_hex_from_event(ev);
    let from_key = conversation_key_from_event(ev);
    let wire_peer_id = ev.get("from").and_then(|v| v.as_str()).unwrap_or("").trim();
    let msg_id = ev.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
    let file_name = ev
        .get("file_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("file");
    let mime_type = ev
        .get("mime_type")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("application/octet-stream");
    let size_bytes = ev.get("size_bytes").and_then(|v| v.as_u64());
    if msg_id.is_empty() || from_key.is_empty() {
        flow_log::warn(
            "DM/store",
            format!("inbound attachment dropped: missing id/from (id={msg_id})"),
        );
        return Ok(false);
    }
    if is_valid_public_key_hex(&my_pk) && sender_pk == my_pk {
        return Ok(false);
    }
    if contact_is_blocked(ns, &sender_pk, wire_peer_id) {
        flow_log::info(
            "DM/store",
            format!(
                "inbound attachment ignored: blocked sender pk={}",
                short_hex(&sender_pk)
            ),
        );
        return Ok(false);
    }
    let mut skip_unread =
        crate::connect::ui_session::inbound_suppresses_hub_unread(&sender_pk, &from_key);
    let contact = if is_valid_public_key_hex(&sender_pk) {
        find_by_public_key(ns, &sender_pk).ok().flatten()
    } else {
        None
    }
    .or_else(|| find_by_peer_id(ns, &from_key).ok().flatten());
    let conv_key = contact
        .as_ref()
        .map(|c| c.conversation_key())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| {
            if is_valid_public_key_hex(&sender_pk) {
                sender_pk.clone()
            } else {
                from_key.clone()
            }
        });
    let poll_replay =
        inbound_text_already_in_transcript(ns, msg_id, &conv_key, &sender_pk, wire_peer_id);
    if poll_replay {
        skip_unread = true;
    }
    let caption = ev
        .get("caption")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty() && s.len() <= crate::attach_v1::MAX_CAPTION_BYTES);
    let preview = crate::attach_v1::attachment_line(file_name, caption.unwrap_or_default());
    let mut changed = false;
    let deleted = already_deleted(ns, &conv_key, msg_id);
    let created_at_ms = ev
        .get("created_at_ms")
        .and_then(|v| v.as_i64())
        .filter(|&t| t > 0)
        .unwrap_or_else(now_ms);
    let received_at_ms = ev
        .get("received_at_ms")
        .and_then(|v| v.as_i64())
        .filter(|&t| t > 0)
        .unwrap_or_else(now_ms);
    let line_from = if !wire_peer_id.is_empty() {
        wire_peer_id.to_string()
    } else {
        from_key.clone()
    };
    let line = StoredChatLine {
        local_id: format!("bg-{created_at_ms}-{}", from_key.len()),
        text: crate::attach_v1::attachment_preview(file_name),
        outgoing: false,
        from: Some(line_from.clone()),
        message_id: Some(msg_id.to_string()),
        delivery: "pending".to_string(),
        created_at_ms: Some(created_at_ms),
        received_at_ms: Some(received_at_ms),
        read_ack_sent: false,
        played_ack_sent: false,
        no_proof: false,
        proof: ev.get("proof").and_then(Proof::from_json),
        receipt: None,
        about: None,
        msg_kind: "attachment_offer".to_string(),
        duration_ms: None,
        audio_path: None,
        file_name: Some(file_name.to_string()),
        caption: caption.map(str::to_string),
        mime_type: Some(mime_type.to_string()),
        size_bytes,
        local_path: ev
            .get("local_path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    };
    // First of all: who is told about a message must find it, and an error keeps it in the mailbox.
    if !poll_replay {
        match append_if_new(ns, &conv_key, line) {
            Ok(_) => {
                flow_log::info(
                    "DM/store",
                    format!("transcript append inbound attachment id={msg_id} conv={conv_key}"),
                );
                changed = true;
            }
            Err(e) => {
                flow_log::warn(
                    "DM/store",
                    format!("transcript append attachment failed id={msg_id} conv={conv_key}: {e}"),
                );
                return Err(e.to_string());
            }
        }
    }
    if is_valid_public_key_hex(&sender_pk) {
        if find_by_public_key(ns, &sender_pk).ok().flatten().is_none() {
            let _ = upsert_contact(ns, sender_not_added(&sender_pk));
        }
        let at = ev
            .get("created_at_ms")
            .and_then(|v| v.as_i64())
            .filter(|&t| t > 0)
            .unwrap_or_else(now_ms);
        if !poll_replay && !deleted {
            count_inbound(ns, &sender_pk, &from_key, &preview, !skip_unread, at);
            if !skip_unread || crate::connect::ui_session::window_behind() {
                crate::message_notify::notify_inbound(
                    &sender_pk,
                    crate::message_notify::Arrived::File,
                );
            }
            changed = true;
        }
    }
    Ok(changed)
}

fn outbound_row_message_id_matches(row: &StoredChatLine, ref_id: &str) -> bool {
    row.message_id
        .as_deref()
        .map(str::trim)
        == Some(ref_id.trim())
}

fn apply_inbound_ack(ns: &str, ev: &Value, msg_kind: &str) -> bool {
    let ref_id = ev
        .get("ref_id")
        .and_then(|v| v.as_str())
        .or_else(|| ev.get("id").and_then(|v| v.as_str()))
        .unwrap_or("")
        .trim();
    let from_key = conversation_key_from_event(ev);
    let sender_pk = public_key_hex_from_event(ev);
    let wire_peer_id = ev.get("from").and_then(|v| v.as_str()).unwrap_or("").trim();
    if ref_id.is_empty()
        || (!is_valid_public_key_hex(&sender_pk) && from_key.is_empty() && wire_peer_id.is_empty())
    {
        flow_log::warn("DM/store", "inbound ack dropped: missing ref_id or from");
        return false;
    }

    let contact = if is_valid_public_key_hex(&sender_pk) {
        find_by_public_key(ns, &sender_pk).ok().flatten()
    } else {
        None
    }
    .or_else(|| find_by_peer_id(ns, &from_key).ok().flatten())
    .or_else(|| {
        if wire_peer_id.is_empty() {
            None
        } else {
            find_by_peer_id(ns, wire_peer_id).ok().flatten()
        }
    });

    let conv = if let Some(c) = &contact {
        if !dm_ack_sender_matches(&sender_pk, c) {
            flow_log::warn(
                "DM/store",
                format!(
                    "inbound ack rejected: sender pk={} does not match contact ref={ref_id}",
                    short_hex(&sender_pk)
                ),
            );
            return false;
        }
        c.conversation_key()
    } else if is_valid_public_key_hex(&sender_pk)
        && crate::public_key_util::same_contact_pk(&sender_pk, &from_key)
    {
        // Delivery ticks may land with transcript-only state — `is_known` / `is_blocked` do not gate acks.
        crate::public_key_util::normalize_contact_identity_wire(&sender_pk)
            .unwrap_or_else(|_| sender_pk.trim().to_lowercase())
    } else {
        flow_log::warn(
            "DM/store",
            format!(
                "inbound ack ignored: no contact for from={from_key} ref={ref_id} kind={msg_kind}"
            ),
        );
        return false;
    };

    if is_valid_public_key_hex(&sender_pk) {
        let _ = merge_discovered_peer_id(ns, &sender_pk, "");
    }
    let lookup_keys = inbound_transcript_lookup_keys(ns, &conv, &sender_pk, wire_peer_id);
    let rows = load_merged(ns, &lookup_keys, Some(wire_peer_id)).unwrap_or_default();
    let has_outgoing = rows
        .iter()
        .any(|r| r.outgoing && outbound_row_message_id_matches(r, ref_id));
    let has_inbound = rows
        .iter()
        .any(|r| !r.outgoing && outbound_row_message_id_matches(r, ref_id));

    if (msg_kind == "ack_read" || msg_kind == "ack_played" || msg_kind == "attachment_complete")
        && has_outgoing
    {
        let delivery = outbound_delivery_for_ack(msg_kind);
        match patch_outgoing_delivery_merged(ns, &lookup_keys, ref_id, delivery) {
            Ok(true) => {
                flow_log::info(
                    "DM/store",
                    format!("patch outbound delivery={delivery} ref={ref_id} conv={conv}"),
                );
                return true;
            }
            Ok(false) => return false,
            Err(e) => {
                flow_log::warn(
                    "DM/store",
                    format!("patch outbound read failed ref={ref_id}: {e}"),
                );
                return false;
            }
        }
    }

    if msg_kind == "ack_received" {
        if has_outgoing {
            let peer_received_at = ev
                .get("received_at_ms")
                .and_then(|v| v.as_i64())
                .filter(|&t| t > 0);
            let mut changed = false;
            match patch_outgoing_delivery_merged(ns, &lookup_keys, ref_id, "delivered") {
                Ok(true) => {
                    flow_log::info(
                        "DM/store",
                        format!("patch outbound delivered ref={ref_id} conv={conv}"),
                    );
                    changed = true;
                }
                Ok(false) => {}
                Err(e) => {
                    flow_log::warn(
                        "DM/store",
                        format!("patch outbound delivered failed ref={ref_id}: {e}"),
                    );
                    return false;
                }
            }
            if let Some(at) = peer_received_at {
                match patch_outgoing_received_at_merged(ns, &lookup_keys, ref_id, at) {
                    Ok(true) => changed = true,
                    Ok(false) => {}
                    Err(e) => {
                        flow_log::warn(
                            "DM/store",
                            format!("patch outbound received_at_ms failed ref={ref_id}: {e}"),
                        );
                    }
                }
            }
            return changed;
        }
        // Inbound read-receipt confirm is owned by the wire path (`mark_read_ack_confirmed`
        // after `has_pending_read_ack`). Poll replay must not set `read_ack_sent` alone.
        if has_inbound && !has_outgoing {
            return false;
        }
    }
    flow_log::warn(
        "DM/store",
        format!(
            "inbound ack no matching row: kind={msg_kind} ref={ref_id} conv={conv} has_out={has_outgoing} has_in={has_inbound}"
        ),
    );
    false
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app_paths::configure_android_data_directory;
    use crate::contacts_v1::find_by_public_key;
    use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
    use serde_json::json;
    use tempfile::TempDir;

    const PK_A: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";

    pub(crate) struct IsolatedStore {
        _temp: TempDir,
        // Held for the whole test: the data dir + handler-context namespace are
        // process-global, so two of these tests running in parallel would clobber
        // each other's store (flaky unread counts). Serialize them.
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    pub(crate) fn isolated_store(ns: &str) -> IsolatedStore {
        let guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let temp = TempDir::new().unwrap();
        configure_android_data_directory(temp.path().to_str().unwrap());
        let cfg = StorageConfig::new(ns).with_override_data_dir(temp.path());
        let _ = create_or_unlock_identity_v1(&cfg, "pw");
        set_p2p_handler_context(ns);
        IsolatedStore {
            _temp: temp,
            _guard: guard,
        }
    }

    #[test]
    fn conversation_key_from_event_uses_sender_pk_not_libp2p_from() {
        let ev = json!({
            "sender_public_key_hex": PK_A,
            "from": "12D3KooWMustNotBecomeConversationKey"
        });
        assert_eq!(conversation_key_from_event(&ev), PK_A);
    }

    #[test]
    fn conversation_key_empty_when_only_peer_id_present() {
        let ev = json!({
            "from": "12D3KooWOnlyWireId",
            "peer_id": "12D3KooWOnlyWireId"
        });
        assert!(conversation_key_from_event(&ev).is_empty());
    }

    fn inbound_about(id: &str, text: &str, kind: &str, target: &str, at: i64) -> Value {
        json!({
            "kind": "dm_message",
            "msg_kind": "text",
            "id": id,
            "text": text,
            "about": { "kind": kind, "id": target },
            "sender_public_key_hex": PK_A,
            "created_at_ms": at
        })
    }

    #[test]
    fn deletion_erases_the_message_whichever_arrives_first() {
        const NS: &str = "test.about.delete";
        let _store = isolated_store(NS);
        let message = |id: &str, text: &str, at: i64| {
            let mut ev = inbound_about(id, text, "", "", at);
            ev["about"] = Value::Null;
            ev
        };
        assert!(apply_p2p_event_json(&message("m1", "secret one", 1000)));
        assert!(apply_p2p_event_json(&inbound_about("d1", "", "delete", "m1", 2000)));
        assert!(apply_p2p_event_json(&inbound_about("d2", "", "delete", "m2", 4000)));
        assert!(apply_p2p_event_json(&message("m2", "secret two", 3000)));

        let raw = crate::dm_transcript_store::load_merged(NS, &[PK_A.to_string()], None).unwrap();
        assert!(raw.iter().all(|l| l.text.is_empty()), "{raw:?}");
        let view = crate::dm_transcript_store::thread_view_limited(NS, &[PK_A.to_string()], None, None);
        let kinds: Vec<String> = view.unwrap().lines.into_iter().map(|l| l.line.msg_kind).collect();
        assert_eq!(kinds, [crate::chat_about::DELETED, crate::chat_about::DELETED]);
        // The resent original does not come back.
        apply_p2p_event_json(&message("m1", "secret one", 1000));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!(c.last_message_preview.as_deref(), Some(crate::chat_about::DELETED_TEXT));
        clear_p2p_handler_context();
    }

    #[test]
    fn somebody_blocked_can_neither_ask_for_old_messages_nor_send_any() {
        const NS: &str = "test.history.blocked";
        const ME: &str = "ed25519:aa";
        let _store = isolated_store(NS);
        let mut asked = inbound_about("m1", "hello", "", "", 1000);
        asked["about"] = Value::Null;
        assert!(apply_p2p_event_json(&asked));
        let ours = json!({ "local_id": "q1", "message_id": "q1", "text": "Please", "outgoing": true,
            "delivery": "sent", "created_at_ms": 2000, "about": { "kind": "ask_history", "id": "chat" } });
        append_if_new(NS, PK_A, StoredChatLine::from_json(&ours).unwrap()).unwrap();
        let old = [json!({ "local_id": "o1", "message_id": "o1", "text": "before", "outgoing": true, "msg_kind": "text", "created_at_ms": 10 })];
        let count = || load_merged(NS, &[PK_A.to_string()], None).unwrap().len();

        crate::host::set_blocked(NS, PK_A, true).unwrap();
        assert!(!apply_p2p_event_json(&inbound_about("q2", "Send me our chat", "ask_history", "chat", 3000)));
        assert!(!persist_inbound_history(NS, ME, PK_A, "p1", "q1", &old, 4000).unwrap());
        assert_eq!(count(), 2);
        crate::host::set_blocked(NS, PK_A, false).unwrap();
        assert!(persist_inbound_history(NS, ME, PK_A, "p1", "q1", &old, 4000).unwrap());
        assert_eq!(count(), 4, "the old message and the note that the answer came");
        clear_p2p_handler_context();
    }

    #[test]
    fn edited_message_is_not_unread_again_and_its_deletion_takes_every_version() {
        const NS: &str = "test.about.edit";
        let _store = isolated_store(NS);
        let mut first = inbound_about("m1", "at noon", "", "", 1000);
        first["about"] = Value::Null;
        assert!(apply_p2p_event_json(&first));
        assert!(apply_p2p_event_json(&inbound_about("e1", "at one", "edit", "m1", 2000)));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!((c.unread_count, c.last_message_preview.as_deref()), (1, Some("at one")));

        let keys = [PK_A.to_string()];
        let view = || crate::dm_transcript_store::thread_view_limited(NS, &keys, None, None).unwrap().lines;
        assert_eq!(view()[0].earlier[0].text, "at noon");

        assert!(apply_p2p_event_json(&inbound_about("d1", "", "delete", "m1", 4000)));
        // An edit that comes after the deletion.
        assert!(apply_p2p_event_json(&inbound_about("e2", "at two", "edit", "m1", 3000)));
        let raw = crate::dm_transcript_store::load_merged(NS, &keys, None).unwrap();
        assert!(raw.iter().all(|l| l.text.is_empty()), "{raw:?}");
        assert_eq!((view().len(), view()[0].earlier.len()), (1, 0));
        clear_p2p_handler_context();
    }

    #[test]
    fn signatures_are_kept_for_every_version_and_go_with_a_deletion() {
        use crate::chat_about::text_inner;
        use crate::message_proof::{Content, row_is_proven};
        const NS: &str = "test.proof.kept";
        let _store = isolated_store(NS);
        let (_, own) = crate::create_keystore_v1("pw", None).unwrap();
        let me = own.identity_wire();
        crate::session_runtime::install_unlocked_identity(own).unwrap();
        let (_, peer) = crate::create_keystore_v1("pw2", None).unwrap();
        let peer_wire = peer.identity_wire();
        let from_peer = |id: &str, text: &str, about: Option<About>, at: i64| {
            let said = Content::text(text, about.as_ref());
            let proof = Proof::sign(&peer, &me, id, at, &said).unwrap();
            let sealed = proof.add_to(text_inner(text, about.as_ref()).to_string().into_bytes()).unwrap();
            let inner: Value = serde_json::from_slice(&sealed).unwrap();
            let kept = Proof::of_inbound(&inner, &peer_wire, &me, id, &said).unwrap();
            assert!(persist_inbound_text_on_wire("", id, text, about.as_ref(), kept.as_ref(), &peer_wire, at + 9, at + 10).unwrap());
        };
        let keys = [peer_wire.clone()];
        let rows = || crate::dm_transcript_store::load_merged(NS, &keys, None).unwrap();
        from_peer("m1", "at noon", None, 1000);
        from_peer("e1", "at one", About::new(AboutKind::Edit, "m1"), 2000);
        crate::delivery_runtime::append_outbound_transcript(NS, &peer_wire, "o1", "fine", None).unwrap();
        crate::delivery_runtime::append_outbound_voice_transcript(NS, &peer_wire, "v1", 700, b"opus").unwrap();
        assert_eq!(rows().len(), 4);
        for row in rows() {
            let (from, to) = if row.outgoing { (&me, &peer_wire) } else { (&peer_wire, &me) };
            assert!(row_is_proven(&row, from, to), "{row:?}");
            assert!(!row_is_proven(&row, to, from));
            let changed = StoredChatLine { text: "other".into(), duration_ms: Some(1), ..row };
            assert!(!row_is_proven(&changed, from, to));
        }

        from_peer("d1", "", About::new(AboutKind::Delete, "m1"), 3000);
        for row in rows().into_iter().filter(|r| !r.outgoing) {
            let is_deletion = row.message_id.as_deref() == Some("d1");
            assert_eq!(row.proof.is_some(), is_deletion, "{row:?}");
            assert_eq!(row_is_proven(&row, &peer_wire, &me), is_deletion);
        }
        crate::session_runtime::lock_identity();
        clear_p2p_handler_context();
    }

    #[test]
    fn peer_cannot_delete_our_message() {
        const NS: &str = "test.about.foreign";
        let _store = isolated_store(NS);
        let ours = json!({
            "local_id": "o1", "message_id": "o1", "text": "ours", "outgoing": true, "delivery": "sent"
        });
        append_if_new(NS, PK_A, StoredChatLine::from_json(&ours).unwrap()).unwrap();
        apply_p2p_event_json(&inbound_about("d1", "", "delete", "o1", 2000));
        let raw = crate::dm_transcript_store::load_merged(NS, &[PK_A.to_string()], None).unwrap();
        assert!(raw.iter().any(|l| l.text == "ours"));
        clear_p2p_handler_context();
    }

    #[test]
    fn reaction_is_not_counted_as_an_unread_message() {
        const NS: &str = "test.about.unread";
        let _store = isolated_store(NS);
        assert!(apply_p2p_event_json(&inbound_about("r1", "👍", "react", "o1", 2000)));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!((c.unread_count, c.last_message_preview), (0, None));
        assert!(apply_p2p_event_json(&inbound_about("a1", "yes", "reply", "o1", 3000)));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!((c.unread_count, c.last_message_preview.as_deref()), (1, Some("yes")));
        clear_p2p_handler_context();
    }

    #[test]
    fn message_deleted_here_only_stays_away_when_resent() {
        const NS: &str = "test.about.hide";
        let _store = isolated_store(NS);
        let mut ev = inbound_about("m1", "go away", "", "", 1000);
        ev["about"] = Value::Null;
        assert!(apply_p2p_event_json(&ev));
        assert!(crate::dm_transcript_store::hide_message(NS, PK_A, "m1").unwrap());
        apply_p2p_event_json(&ev);
        let keys = [PK_A.to_string()];
        let view = crate::dm_transcript_store::thread_view_limited(NS, &keys, None, None).unwrap();
        assert!(view.lines.is_empty());
        clear_p2p_handler_context();
    }

    #[test]
    fn apply_inbound_text_poll_replay_peer_id_bucket_no_double_unread() {
        const NS: &str = "test.unread.peer_id_bucket";
        let _store = isolated_store(NS);
        const PEER_ID: &str = "16Uiu2HAmTestPeerIdBucketReplay";
        let line = StoredChatLine {
            local_id: "bg-1".to_string(),
            text: "hello".to_string(),
            outgoing: false,
            from: Some(PEER_ID.to_string()),
            message_id: Some("peer-bucket-1".to_string()),
            delivery: "pending".to_string(),
            created_at_ms: Some(1000),
            received_at_ms: Some(1000),
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        append_if_new(NS, PEER_ID, line).unwrap();
        let ev = json!({
            "kind": "dm_message",
            "msg_kind": "text",
            "id": "peer-bucket-1",
            "from": PEER_ID,
            "text": "hello",
            "sender_public_key_hex": PK_A,
            "created_at_ms": 1000
        });
        assert!(!apply_p2p_event_json(&ev));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!(c.unread_count, 0);
        clear_p2p_handler_context();
    }

    #[test]
    fn apply_inbound_text_poll_replay_does_not_double_unread() {
        const NS: &str = "test.unread.wire.poll";
        let _store = isolated_store(NS);
        let ev = json!({
            "kind": "dm_message",
            "msg_kind": "text",
            "id": "wire-poll-1",
            "text": "hello",
            "sender_public_key_hex": PK_A,
            "created_at_ms": 1000
        });
        // Host had zero contacts — first inbound auto-creates contact + transcript.
        assert!(apply_p2p_event_json(&ev));
        assert!(!apply_p2p_event_json(&ev));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!(c.unread_count, 1);
        clear_p2p_handler_context();
    }

    /// Nobody may be told that a message has arrived which is not saved: the mailbox deletes it then.
    #[test]
    fn a_message_that_cannot_be_saved_is_an_error_and_comes_again() {
        const NS: &str = "test.inbound.not_saved";
        let _store = isolated_store(NS);
        // A folder where the chats belong: nothing can be written, as on a full disk.
        let chats = crate::dm_transcript_store::block_saving(NS);
        let text = |id: &str| persist_inbound_text_on_wire("", id, "hello", None, None, PK_A, 1000, 1001);
        let voice = || persist_inbound_voice_on_wire("", "v1", 900, "/x", None, PK_A, 1000, 1001);
        let file = || {
            persist_inbound_attachment_offer_on_wire("", "f1", "a.txt", "", "text/plain", 1, None, PK_A, 1000, 1001, None)
        };
        assert!(text("t1").is_err());
        assert!(voice().is_err());
        assert!(file().is_err());
        assert!(find_by_public_key(NS, PK_A).unwrap().is_none(), "announced, but not saved");
        std::fs::remove_dir(&chats).unwrap();
        assert!(text("t1").unwrap());
        assert!(voice().unwrap());
        assert!(file().unwrap());
        assert!(!text("t1").unwrap(), "saved already: may be confirmed again");
        assert_eq!(find_by_public_key(NS, PK_A).unwrap().unwrap().unread_count, 3);
        clear_p2p_handler_context();
        assert!(text("t2").is_err(), "nobody is there to save it");
    }

    #[test]
    fn apply_inbound_text_out_of_order_still_counts_three_unread() {
        const NS: &str = "test.unread.order";
        let _store = isolated_store(NS);
        for (id, at, text) in [
            ("m3", 3000, "third"),
            ("m1", 1000, "first"),
            ("m2", 2000, "second"),
        ] {
            let ev = json!({
                "kind": "dm_message",
                "msg_kind": "text",
                "id": id,
                "text": text,
                "sender_public_key_hex": PK_A,
                "created_at_ms": at
            });
            assert!(apply_p2p_event_json(&ev));
        }
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!(c.unread_count, 3);
        assert_eq!(c.last_message_preview.as_deref(), Some("third"));
        clear_p2p_handler_context();
    }

    /// Whether the chat is in sight is asked first and counted last: it may come into sight between them.
    #[test]
    fn a_chat_that_comes_into_sight_while_a_message_arrives_has_no_unread_message() {
        const NS: &str = "test.unread.opened_meanwhile";
        let _store = isolated_store(NS);
        crate::p2p::set_app_ui_visible(true);
        crate::p2p::set_app_ack_read_enabled(true);
        crate::p2p::sync_foreground_peer_now(None);
        let ev = json!({
            "kind": "dm_message",
            "msg_kind": "text",
            "id": "before",
            "text": "hi",
            "sender_public_key_hex": PK_A,
            "created_at_ms": 1000
        });
        assert!(apply_p2p_event_json(&ev));
        let unread = || find_by_public_key(NS, PK_A).unwrap().unwrap().unread_count;
        assert_eq!(unread(), 1);
        crate::p2p::sync_foreground_peer_now(Some(PK_A.to_string()));
        count_inbound(NS, PK_A, PK_A, "hi again", true, 2000);
        assert_eq!(unread(), 0);
        clear_p2p_handler_context();
        crate::p2p::sync_foreground_peer_now(None);
    }

    #[test]
    fn apply_inbound_text_bumps_unread_when_room_open_but_read_gate_off() {
        const NS: &str = "test.unread.inactive_room";
        let _store = isolated_store(NS);
        crate::p2p::sync_foreground_peer_now(Some(PK_A.to_string()));
        crate::p2p::set_app_ui_visible(false);
        crate::p2p::set_app_ack_read_enabled(false);
        let ev = json!({
            "kind": "dm_message",
            "msg_kind": "text",
            "id": "bg-inactive-1",
            "text": "while backgrounded",
            "sender_public_key_hex": PK_A,
            "created_at_ms": 1000
        });
        assert!(apply_p2p_event_json(&ev));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!(c.unread_count, 1);
        clear_p2p_handler_context();
        crate::p2p::sync_foreground_peer_now(None);
        crate::p2p::set_app_ui_visible(true);
        crate::p2p::set_app_ack_read_enabled(false);
    }

    #[test]
    fn apply_inbound_ack_read_before_received_preserves_read_delivery() {
        const NS: &str = "test.ack.read_before_received";
        let _store = isolated_store(NS);
        let _ = crate::contacts_v1::upsert_contact(
            NS,
            crate::contacts_v1::SavedContact {
                public_key_hex: PK_A.to_string(),
                display_alias: None,
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        );
        append_if_new(
            NS,
            PK_A,
            StoredChatLine {
                local_id: "out-read-first".to_string(),
                text: "sent".to_string(),
                outgoing: true,
                from: None,
                message_id: Some("ack-ref-read-first".to_string()),
                delivery: "pending".to_string(),
                created_at_ms: Some(1000),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let read = json!({
            "kind": "dm_message",
            "msg_kind": "ack_read",
            "ref_id": "ack-ref-read-first",
            "sender_public_key_hex": PK_A,
        });
        assert!(apply_p2p_event_json(&read));
        let received = json!({
            "kind": "dm_message",
            "msg_kind": "ack_received",
            "ref_id": "ack-ref-read-first",
            "sender_public_key_hex": PK_A,
            "received_at_ms": 2000
        });
        assert!(apply_p2p_event_json(&received));
        let rows = load_merged(NS, &[PK_A.to_string()], None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].delivery, "read");
        assert_eq!(rows[0].received_at_ms, Some(2000));
        clear_p2p_handler_context();
    }

    #[test]
    fn apply_inbound_ack_read_then_received_preserves_read_delivery() {
        const NS: &str = "test.ack.read_then_received";
        let _store = isolated_store(NS);
        let _ = crate::contacts_v1::upsert_contact(
            NS,
            crate::contacts_v1::SavedContact {
                public_key_hex: PK_A.to_string(),
                display_alias: None,
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        );
        let line = StoredChatLine {
            local_id: "out-1".to_string(),
            text: "sent".to_string(),
            outgoing: true,
            from: None,
            message_id: Some("ack-ref-1".to_string()),
            delivery: "pending".to_string(),
            created_at_ms: Some(1000),
            received_at_ms: None,
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        append_if_new(NS, PK_A, line).unwrap();
        let received = json!({
            "kind": "dm_message",
            "msg_kind": "ack_received",
            "ref_id": "ack-ref-1",
            "sender_public_key_hex": PK_A,
            "received_at_ms": 2000
        });
        assert!(apply_p2p_event_json(&received));
        let read = json!({
            "kind": "dm_message",
            "msg_kind": "ack_read",
            "ref_id": "ack-ref-1",
            "sender_public_key_hex": PK_A,
        });
        assert!(apply_p2p_event_json(&read));
        let rows = load_merged(NS, &[PK_A.to_string()], None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].delivery, "read");
        assert_eq!(rows[0].received_at_ms, Some(2000));
        clear_p2p_handler_context();
    }

    #[test]
    fn apply_inbound_ack_patches_outbound_in_peer_id_transcript_bucket() {
        const NS: &str = "test.ack.peer_id_bucket";
        let _store = isolated_store(NS);
        const PEER_ID: &str = "16Uiu2HAmAckPeerIdBucket";
        let _ = crate::contacts_v1::upsert_contact(
            NS,
            crate::contacts_v1::SavedContact {
                public_key_hex: PK_A.to_string(),
                display_alias: None,
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        );
        append_if_new(
            NS,
            PEER_ID,
            StoredChatLine {
                local_id: "out-peer-bucket".to_string(),
                text: "sent".to_string(),
                outgoing: true,
                from: None,
                message_id: Some("out-peer-mid".to_string()),
                delivery: "pending".to_string(),
                created_at_ms: Some(1000),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let ev_ack = json!({
            "kind": "dm_message",
            "msg_kind": "ack_received",
            "ref_id": "out-peer-mid",
            "from": PEER_ID,
            "sender_public_key_hex": PK_A,
            "received_at_ms": 1500
        });
        assert!(apply_p2p_event_json(&ev_ack));
        let rows = load_merged(NS, &[PK_A.to_string(), PEER_ID.to_string()], Some(PEER_ID)).unwrap();
        let row = rows
            .iter()
            .find(|r| r.outgoing && r.message_id.as_deref() == Some("out-peer-mid"))
            .expect("outbound row");
        assert_eq!(row.delivery, "delivered");
        clear_p2p_handler_context();
    }

    #[test]
    fn apply_inbound_ack_received_unknown_contact_case_insensitive_pk() {
        const NS: &str = "test.ack.unknown_case";
        let _store = isolated_store(NS);
        let ev_in = json!({
            "kind": "dm_message",
            "msg_kind": "text",
            "id": "in-1",
            "text": "hello",
            "sender_public_key_hex": PK_A,
            "created_at_ms": 1000
        });
        assert!(apply_p2p_event_json(&ev_in));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert!(!c.is_known);
        append_if_new(
            NS,
            PK_A,
            StoredChatLine {
                local_id: "loc-1".to_string(),
                text: "hello".to_string(),
                outgoing: true,
                from: None,
                message_id: Some("out-ack-1".to_string()),
                delivery: "pending".to_string(),
                created_at_ms: Some(1000),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let upper = PK_A.to_ascii_uppercase();
        let ev_ack = json!({
            "kind": "dm_message",
            "msg_kind": "ack_received",
            "ref_id": "out-ack-1",
            "id": "ack_received:out-ack-1",
            "sender_public_key_hex": upper,
            "public_key_hex": upper,
            "received_at_ms": 2000
        });
        assert!(apply_p2p_event_json(&ev_ack));
        let rows = load_merged(NS, &[PK_A.to_string()], None).unwrap();
        let row = rows
            .iter()
            .find(|r| r.outgoing && r.message_id.as_deref() == Some("out-ack-1"))
            .expect("outbound row");
        assert_eq!(row.delivery, "delivered");
        clear_p2p_handler_context();
    }

    #[test]
    fn apply_inbound_text_poll_replay_fires_notify_once() {
        const NS: &str = "test.notify.poll_replay";
        let _store = isolated_store(NS);
        crate::message_notify::test_reset_inbound_notify_counts();
        let ev = json!({
            "kind": "dm_message",
            "msg_kind": "text",
            "id": "wire-notify-1",
            "text": "ping",
            "sender_public_key_hex": PK_A,
            "created_at_ms": 1000
        });
        assert!(apply_p2p_event_json(&ev));
        assert!(!apply_p2p_event_json(&ev));
        assert_eq!(crate::message_notify::test_inbound_notify_count(PK_A), 1);
        clear_p2p_handler_context();
        crate::message_notify::test_reset_inbound_notify_counts();
    }

    #[test]
    fn apply_inbound_ack_matches_outbound_message_id_with_surrounding_whitespace() {
        const NS: &str = "test.ack.mid_whitespace";
        let _store = isolated_store(NS);
        let _ = crate::contacts_v1::upsert_contact(
            NS,
            crate::contacts_v1::SavedContact {
                public_key_hex: PK_A.to_string(),
                display_alias: None,
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        );
        append_if_new(
            NS,
            PK_A,
            StoredChatLine {
                local_id: "out-ws".to_string(),
                text: "sent".to_string(),
                outgoing: true,
                from: None,
                message_id: Some("  ws-mid  ".to_string()),
                delivery: "pending".to_string(),
                created_at_ms: Some(1000),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let ev_ack = json!({
            "kind": "dm_message",
            "msg_kind": "ack_received",
            "ref_id": "ws-mid",
            "sender_public_key_hex": PK_A,
            "received_at_ms": 2000
        });
        assert!(apply_p2p_event_json(&ev_ack));
        let rows = load_merged(NS, &[PK_A.to_string()], None).unwrap();
        let row = rows
            .iter()
            .find(|r| r.outgoing)
            .expect("outbound row");
        assert_eq!(row.delivery, "delivered");
        clear_p2p_handler_context();
    }

    #[test]
    fn a_status_counts_only_from_contacts_who_are_not_blocked() {
        const NS: &str = "test.status.who";
        let _store = isolated_store(NS);
        let says = |text: &str| {
            apply_p2p_event_json(&json!({
                "kind": "dm_message",
                "msg_kind": "availability_status",
                "id": text,
                "status": text,
                "sender_public_key_hex": PK_A,
            }))
        };
        let shown = || {
            find_by_public_key(NS, PK_A).unwrap().map(|c| c.availability_status.unwrap_or_default())
        };
        assert!(!says("stranger"));
        assert_eq!(shown(), None);
        crate::host::add_contact(NS, PK_A, None).unwrap();
        assert!(says("at home"));
        crate::host::set_blocked(NS, PK_A, true).unwrap();
        assert!(!says("blocked"));
        assert_eq!(shown().as_deref(), Some("at home"));
        clear_p2p_handler_context();
    }

    #[test]
    fn a_muted_chat_counts_messages_but_shows_no_notice() {
        use crate::host::{Mute, list_roster, set_muted};
        const NS: &str = "test.notify.muted";
        let _store = isolated_store(NS);
        crate::message_notify::test_reset_inbound_notify_counts();
        crate::host::add_contact(NS, PK_A, None).unwrap();
        let mut arrived = 0;
        let mut one_more = || {
            arrived += 1;
            assert!(apply_p2p_event_json(&json!({
                "kind": "dm_message",
                "msg_kind": "text",
                "id": format!("wire-muted-{arrived}"),
                "text": "ping",
                "sender_public_key_hex": PK_A,
                "created_at_ms": 1000 + arrived
            })));
            crate::message_notify::test_inbound_notify_count(PK_A)
        };
        for mute in [Mute::EightHours, Mute::Week, Mute::Always] {
            set_muted(NS, PK_A, mute).unwrap();
            assert_eq!(one_more(), 0);
        }
        let row = || list_roster(NS).unwrap().remove(0);
        assert_eq!((row().muted, row().unread), (true, 3));
        // The time is over.
        crate::contacts_v1::set_contact_muted(NS, PK_A, Some(5)).unwrap();
        assert!(!row().muted);
        assert_eq!(one_more(), 1);
        set_muted(NS, PK_A, Mute::Off).unwrap();
        assert_eq!(one_more(), 2);
        clear_p2p_handler_context();
    }

    #[test]
    fn a_missed_call_is_announced_once_and_never_after_decline_or_for_blocked_people() {
        use crate::call_history::record_ring_outcome;
        let _store = isolated_store("test.missed.call");
        crate::message_notify::test_reset_inbound_notify_counts();
        let shown = || crate::message_notify::test_inbound_notify_count(&format!("call:{PK_A}"));
        record_ring_outcome("rang-out", PK_A, false, "missed");
        record_ring_outcome("rang-out", PK_A, false, "remote_hangup");
        assert_eq!(shown(), 1);
        record_ring_outcome("they-hung-up", PK_A, true, "remote_hangup");
        assert_eq!(shown(), 2);
        record_ring_outcome("declined", PK_A, false, "rejected");
        record_ring_outcome("declined", PK_A, false, "remote_hangup");
        record_ring_outcome("mine", PK_A, false, "no_answer");
        assert_eq!(shown(), 2);
        crate::host::add_contact("test.missed.call", PK_A, None).unwrap();
        crate::host::set_blocked("test.missed.call", PK_A, true).unwrap();
        record_ring_outcome("blocked", PK_A, false, "missed");
        assert_eq!(shown(), 2);
        crate::message_notify::test_reset_inbound_notify_counts();
        clear_p2p_handler_context();
    }

    #[test]
    fn missed_calls_of_a_closed_account_stand_at_their_own_time() {
        use crate::call_history::{record_ring_outcome, record_ring_told};
        const NS: &str = "test.missed.call.late";
        let _store = isolated_store(NS);
        crate::host::add_contact(NS, PK_A, None).unwrap();
        let now = crate::call_state::now_ms();
        record_ring_outcome("mine", PK_A, false, "no_answer");
        for (id, minutes) in [("second", 10), ("first", 70)] {
            record_ring_told(id, PK_A, false, "remote_hangup", Some(now - minutes * 60_000));
        }
        let rows = crate::dm_transcript_store::load_merged(NS, &[PK_A.to_string()], None).unwrap();
        let rows: Vec<_> = rows.iter().map(|r| (r.message_id.as_deref().unwrap(), r.created_at_ms.unwrap())).collect();
        assert_eq!(rows[..2], [("call-first", now - 70 * 60_000), ("call-second", now - 10 * 60_000)]);
        assert_eq!(rows[2].0, "call-mine");
        let row = crate::host::list_roster(NS).unwrap().remove(0);
        assert_eq!((row.unread, crate::host::is_missed_call(&row.preview)), (2, false), "the newest stays on top");
        clear_p2p_handler_context();
    }

    #[test]
    fn a_call_told_through_the_mailbox_is_missed_once_whatever_else_says_so() {
        use crate::call_history::{MissedCall, record_ring_outcome, record_ring_told};
        use crate::call_sig_v1::CallSigKind;
        use crate::call_state::{apply_inbound_ex, apply_outbound_ex, clear_all_calls};
        const NS: &str = "test.missed.call.told";
        let _store = isolated_store(NS);
        let _calls = crate::call_state::lock_call_state_tests();
        clear_all_calls();
        crate::message_notify::test_reset_inbound_notify_counts();
        let shown = || crate::message_notify::test_inbound_notify_count(&format!("call:{PK_A}"));
        let at_ms = crate::call_state::now_ms() - 3_600_000;
        let told = |id: &str| {
            persist_missed_call(PK_A, &MissedCall { call_id: id.into(), video: true, at_ms }).unwrap()
        };
        // The late signal after the note, and the other way round. They need not be in the contacts.
        assert!(told("t-note-first"));
        record_ring_told("t-note-first", PK_A, false, "remote_hangup", Some(at_ms + 5));
        assert!(!told("t-note-first"));
        record_ring_told("t-signal-first", PK_A, false, "remote_hangup", Some(at_ms));
        assert!(!told("t-signal-first"));
        assert_eq!(shown(), 2);
        let row = crate::host::list_roster(NS).unwrap().remove(0);
        assert_eq!((row.unread, crate::host::is_missed_call(&row.preview)), (2, true));
        let rows = load_merged(NS, &[PK_A.to_string()], None).unwrap();
        let note = rows.iter().find(|r| r.message_id.as_deref() == Some("call-t-note-first")).unwrap();
        assert_eq!((note.text.as_str(), note.created_at_ms, note.outgoing), ("Missed video call", Some(at_ms), false));

        record_ring_outcome("t-declined", PK_A, false, "rejected");
        assert!(!told("t-declined"));
        apply_inbound_ex(PK_A, "t-ringing", CallSigKind::Invite, false).unwrap();
        assert!(!told("t-ringing"), "it gets its line when the ringing ends");
        apply_outbound_ex(PK_A, "t-ringing", CallSigKind::Accept, false).unwrap();
        assert!(!told("t-ringing"));
        apply_inbound_ex(PK_A, "t-ringing", CallSigKind::Hangup, false).unwrap();
        assert!(!told("t-ringing"), "answered");
        apply_outbound_ex(PK_A, "t-ours", CallSigKind::Invite, false).unwrap();
        clear_all_calls();
        assert!(!told("t-ours"), "nobody else can name a call of ours");
        assert!(!told(""));
        assert!(!told(&"c".repeat(200)));

        crate::host::set_blocked(NS, PK_A, true).unwrap();
        assert!(!told("t-blocked"));
        assert_eq!(shown(), 2);
        crate::message_notify::test_reset_inbound_notify_counts();
        clear_p2p_handler_context();
    }

    #[test]
    fn only_a_missed_call_counts_as_unread_and_not_in_the_open_chat() {
        use crate::call_history::{is_missed_call, record_ring_outcome};
        const NS: &str = "test.missed.call.unread";
        let _store = isolated_store(NS);
        crate::host::add_contact(NS, PK_A, None).unwrap();
        let row = || crate::host::list_roster(NS).unwrap().remove(0);
        record_ring_outcome("declined", PK_A, false, "rejected");
        record_ring_outcome("mine", PK_A, false, "no_answer");
        assert_eq!((row().unread, is_missed_call(&row().preview)), (0, false));
        record_ring_outcome("missed", PK_A, true, "missed");
        record_ring_outcome("missed", PK_A, true, "remote_hangup");
        assert_eq!((row().unread, is_missed_call(&row().preview)), (1, true));
        crate::host::clear_unread(NS, PK_A);
        crate::p2p::sync_foreground_peer_now(Some(PK_A.to_string()));
        crate::p2p::set_app_ui_visible(true);
        crate::p2p::set_app_ack_read_enabled(true);
        record_ring_outcome("beside the open chat", PK_A, false, "missed");
        assert_eq!((row().unread, is_missed_call(&row().preview)), (0, true));
        crate::p2p::sync_foreground_peer_now(None);
        crate::p2p::set_app_ack_read_enabled(false);
        clear_p2p_handler_context();
    }

    #[test]
    fn apply_inbound_ack_dropped_when_ref_id_blank() {
        const NS: &str = "test.ack.blank_ref";
        let _store = isolated_store(NS);
        let ev = json!({
            "kind": "dm_message",
            "msg_kind": "ack_received",
            "ref_id": "   ",
            "sender_public_key_hex": PK_A,
        });
        assert!(!apply_p2p_event_json(&ev));
        clear_p2p_handler_context();
    }

    #[test]
    fn apply_inbound_text_skips_unread_when_read_gate_open_for_foreground_peer() {
        const NS: &str = "test.unread.active_room";
        let _store = isolated_store(NS);
        crate::p2p::sync_foreground_peer_now(Some(PK_A.to_string()));
        crate::p2p::set_app_ui_visible(true);
        crate::p2p::set_app_ack_read_enabled(true);
        let ev = json!({
            "kind": "dm_message",
            "msg_kind": "text",
            "id": "in-room-1",
            "text": "while viewing chat",
            "sender_public_key_hex": PK_A,
            "created_at_ms": 1000
        });
        assert!(apply_p2p_event_json(&ev));
        let c = find_by_public_key(NS, PK_A).unwrap().unwrap();
        assert_eq!(c.unread_count, 0);
        assert!(!c.is_known, "first inbound must stay unknown until Add or an outbound send");
        clear_p2p_handler_context();
        crate::p2p::sync_foreground_peer_now(None);
        crate::p2p::set_app_ack_read_enabled(false);
    }
}
