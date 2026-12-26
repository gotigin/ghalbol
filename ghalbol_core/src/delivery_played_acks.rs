//! Delivery-server voice played receipts (`inbox.played` / `message.played_to_sender`).
//!
//! Fired once when inbound voice playback ends naturally (not user stop). No chat-room gate.
//! The delivery worker sends them on the session it already has; the caller never waits.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::contacts_v1::is_valid_public_key_hex;
use crate::delivery_client::DeliverySession;
use crate::dm_event_handler::active_app_namespace;
use crate::dm_transcript_store::{load_merged, patch_inbound_played_ack_sent_global};
use crate::p2p::native_log;

#[derive(Clone, Debug)]
struct PendingDeliveryPlayedAck {
    message_id: String,
    sender_wire: String,
    failed_tries: u32,
    /// Not before this time; 0 before the first try.
    next_try_at_ms: i64,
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
        failed_tries: 0,
        next_try_at_ms: 0,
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

fn mark_pending_failed(message_id: &str, sender_wire: &str) {
    let mid = message_id.trim();
    let sender = normalize_pk(sender_wire);
    if let Ok(mut q) = pending_mx().lock() {
        for p in q.iter_mut() {
            if p.message_id == mid && p.sender_wire == sender {
                p.next_try_at_ms = now_ms() + crate::delivery_client::receipt_retry_wait_ms(p.failed_tries);
                p.failed_tries += 1;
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

/// `Err`: the server refused it or the session is gone. It stays queued and waits longer each time.
async fn send_inbox_played(
    ident: &crate::DecryptedIdentity,
    session: &mut DeliverySession,
    message_id: &str,
    sender_pk: &str,
) -> Result<(), String> {
    if !claim_in_flight(message_id) {
        return Ok(());
    }
    let _guard = PlayedAckInFlightGuard {
        message_id: message_id.trim().to_string(),
    };
    if let Err(e) = session.inbox_played(ident, message_id, sender_pk).await {
        native_log::warn(
            "delivery_played",
            format!("inbox.played failed mid={message_id} sender={sender_pk}: {e}"),
        );
        mark_pending_failed(message_id, sender_pk);
        return Err(e);
    }
    if patch_played_ack_sent(message_id) {
        dequeue_pending(message_id, sender_pk);
        native_log::info(
            "delivery_played",
            format!("inbox.played sent mid={message_id} sender={sender_pk}"),
        );
    } else {
        native_log::warn(
            "delivery_played",
            format!(
                "inbox.played ok but transcript patch failed mid={message_id} sender={sender_pk}"
            ),
        );
        mark_pending_failed(message_id, sender_pk);
    }
    Ok(())
}

async fn drain_pending_played_acks(ident: &crate::DecryptedIdentity, session: &mut DeliverySession) {
    let pending: Vec<PendingDeliveryPlayedAck> = pending_mx()
        .lock()
        .ok()
        .map(|q| q.clone())
        .unwrap_or_default();
    let now = now_ms();
    for item in pending {
        if session.mail_waits() {
            return;
        }
        if now < item.next_try_at_ms {
            continue;
        }
        let Some(ns) = active_app_namespace() else {
            continue;
        };
        if patch_already_sent(&ns, &item.sender_wire, &item.message_id) {
            dequeue_pending(&item.message_id, &item.sender_wire);
            continue;
        }
        if send_inbox_played(ident, session, &item.message_id, &item.sender_wire)
            .await
            .is_err()
        {
            // The rest goes in the next pass, without the one that failed.
            return;
        }
    }
}

/// Sends queued `inbox.played` from the delivery worker loop (~1s).
pub async fn delivery_played_ack_upkeep(ident: &crate::DecryptedIdentity, session: &mut DeliverySession) {
    if !crate::delivery_runtime::delivery_mode_enabled() {
        return;
    }
    drain_pending_played_acks(ident, session).await;
}

/// Voice note finished naturally — delivery path (WAN) or native connect `ack_played`.
pub fn notify_voice_note_played(sender_pk: &str, message_id: &str) {
    let sender = normalize_pk(sender_pk);
    let mid = message_id.trim();
    if mid.is_empty() || !is_valid_public_key_hex(&sender) {
        return;
    }
    if let Some(ns) = active_app_namespace() {
        if crate::contacts_v1::is_blocked(&ns, &sender) || patch_already_sent(&ns, &sender, mid) {
            return;
        }
    }
    if crate::delivery_runtime::delivery_url().is_some() {
        enqueue_pending(mid, &sender);
        return;
    }
    let _ = crate::p2p_runtime::queue_played_ack(&sender, mid);
}