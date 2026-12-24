//! Delivery-server voice played receipts (`inbox.played` / `message.played_to_sender`).
//!
//! Fired once when inbound voice playback ends naturally (not user stop). No chat-room gate.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::contacts_v1::is_valid_public_key_hex;
use crate::delivery_client::blocking_inbox_played;
use crate::dm_event_handler::active_app_namespace;
use crate::dm_transcript_store::{load_merged, patch_inbound_played_ack_sent_global};
use crate::p2p::native_log;

#[derive(Clone, Debug)]
struct PendingDeliveryPlayedAck {
    message_id: String,
    sender_wire: String,
    queued_at_ms: i64,
}

fn pending_mx() -> &'static Mutex<Vec<PendingDeliveryPlayedAck>> {
    static M: OnceLock<Mutex<Vec<PendingDeliveryPlayedAck>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Vec::new()))
}

fn in_flight_mx() -> &'static Mutex<HashSet<String>> {
    static M: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashSet::new()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn normalize_pk(pk: &str) -> String {
    pk.trim().to_ascii_lowercase()
}

const MAX_PENDING_DELIVERY_PLAYED_ACKS: usize = 512;

fn enqueue_pending(message_id: &str, sender_wire: &str) {
    let mid = message_id.trim();
    let sender = normalize_pk(sender_wire);
    if mid.is_empty() || !is_valid_public_key_hex(&sender) {
        return;
    }
    let Ok(mut q) = pending_mx().lock() else {
        return;
    };
    if q.iter()
        .any(|p| p.message_id == mid && p.sender_wire == sender)
    {
        return;
    }
    while q.len() >= MAX_PENDING_DELIVERY_PLAYED_ACKS {
        q.remove(0);
    }
    q.push(PendingDeliveryPlayedAck {
        message_id: mid.to_string(),
        sender_wire: sender,
        queued_at_ms: now_ms(),
    });
}

fn dequeue_pending(message_id: &str, sender_wire: &str) {
    let mid = message_id.trim();
    let sender = normalize_pk(sender_wire);
    let Ok(mut q) = pending_mx().lock() else {
        return;
    };
    q.retain(|p| !(p.message_id == mid && p.sender_wire == sender));
}

fn claim_in_flight(message_id: &str) -> bool {
    let Ok(mut g) = in_flight_mx().lock() else {
        return false;
    };
    g.insert(message_id.trim().to_string())
}

fn release_in_flight(message_id: &str) {
    if let Ok(mut g) = in_flight_mx().lock() {
        g.remove(message_id.trim());
    }
}

pub(crate) fn clear_delivery_played_ack_in_flight() {
    if let Ok(mut g) = in_flight_mx().lock() {
        g.clear();
    }
}

fn bump_pending_retry_timestamp(message_id: &str, sender_wire: &str) {
    let mid = message_id.trim();
    let sender = normalize_pk(sender_wire);
    if let Ok(mut q) = pending_mx().lock() {
        for p in q.iter_mut() {
            if p.message_id == mid && p.sender_wire == sender {
                p.queued_at_ms = now_ms();
            }
        }
    }
}

struct PlayedAckInFlightGuard {
    message_id: String,
}

impl Drop for PlayedAckInFlightGuard {
    fn drop(&mut self) {
        release_in_flight(&self.message_id);
    }
}

fn patch_played_ack_sent(message_id: &str) -> bool {
    let Some(ns) = active_app_namespace() else {
        return false;
    };
    patch_inbound_played_ack_sent_global(&ns, message_id).is_ok()
}

fn lookup_keys_for_sender(ns: &str, sender_pk: &str) -> Vec<String> {
    crate::dm_event_handler::inbound_transcript_lookup_keys(ns, sender_pk, sender_pk, sender_pk)
}

fn patch_already_sent(ns: &str, sender_pk: &str, message_id: &str) -> bool {
    let keys = lookup_keys_for_sender(ns, sender_pk);
    let Ok(rows) = load_merged(ns, &keys, None) else {
        return false;
    };
    rows.iter().any(|r| {
        !r.outgoing
            && r.played_ack_sent
            && r.message_id.as_deref().map(str::trim) == Some(message_id.trim())
    })
}

fn send_inbox_played(ws_url: &str, message_id: &str, sender_pk: &str) -> bool {
    if !claim_in_flight(message_id) {
        return false;
    }
    let _guard = PlayedAckInFlightGuard {
        message_id: message_id.trim().to_string(),
    };
    match blocking_inbox_played(ws_url, message_id, sender_pk) {
        Ok(()) => {
            if !patch_played_ack_sent(message_id) {
                native_log::warn(
                    "delivery_played",
                    format!(
                        "inbox.played ok but transcript patch failed mid={message_id} sender={sender_pk}"
                    ),
                );
                bump_pending_retry_timestamp(message_id, sender_pk);
                return false;
            }
            dequeue_pending(message_id, sender_pk);
            native_log::info(
                "delivery_played",
                format!("inbox.played sent mid={message_id} sender={sender_pk}"),
            );
            true
        }
        Err(e) => {
            native_log::warn(
                "delivery_played",
                format!("inbox.played failed mid={message_id} sender={sender_pk}: {e}"),
            );
            bump_pending_retry_timestamp(message_id, sender_pk);
            false
        }
    }
}

fn drain_pending_played_acks(force: bool) {
    let Some(url) = crate::delivery_runtime::delivery_url() else {
        return;
    };
    let ws_url = crate::delivery_client::ws_url_from_base(&url);
    let pending: Vec<PendingDeliveryPlayedAck> = pending_mx()
        .lock()
        .ok()
        .map(|q| q.clone())
        .unwrap_or_default();
    let now = now_ms();
    const RETRY_MS: i64 = 1000;
    for item in pending {
        if !force && now.saturating_sub(item.queued_at_ms) < RETRY_MS {
            continue;
        }
        let Some(ns) = active_app_namespace() else {
            continue;
        };
        if patch_already_sent(&ns, &item.sender_wire, &item.message_id) {
            dequeue_pending(&item.message_id, &item.sender_wire);
            continue;
        }
        let _ = send_inbox_played(&ws_url, &item.message_id, &item.sender_wire);
    }
}

/// Retries pending `inbox.played` from the delivery worker loop.
pub fn delivery_played_ack_upkeep() {
    if !crate::delivery_runtime::delivery_mode_enabled() {
        return;
    }
    drain_pending_played_acks(false);
}

/// Voice note finished naturally — delivery path (WAN) or native connect `ack_played`.
pub fn notify_voice_note_played(sender_pk: &str, message_id: &str) {
    let sender = normalize_pk(sender_pk);
    let mid = message_id.trim();
    if mid.is_empty() || !is_valid_public_key_hex(&sender) {
        return;
    }
    if let Some(ns) = active_app_namespace() {
        if patch_already_sent(&ns, &sender, mid) {
            return;
        }
    }
    if crate::delivery_runtime::delivery_url().is_some() {
        enqueue_pending(mid, &sender);
        drain_pending_played_acks(true);
        return;
    }
    let _ = crate::p2p_runtime::queue_played_ack(&sender, mid);
}