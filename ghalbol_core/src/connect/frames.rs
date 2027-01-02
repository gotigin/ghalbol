//! Channel 0 frame dispatch + outbound frame builders.

use std::sync::Arc;

use super::channel_mux::{CHANNEL_ATTACH, CHANNEL_CALL_AUDIO, CHANNEL_CALL_VIDEO, CHANNEL_MSG};
use super::notify::drop_pending_call_invite;
use super::outbox_acks::{
    flush_pending_call_signals, maybe_send_transport_kem_hello, resync_outbox_burst_for_peer,
    resync_pending_outbox, run_ack_upkeep_burst, send_ack_frame, send_inbound_delivery_ack,
    send_inbound_read_ack_if_possible,
};
use super::peer_session::{
    SessionWriters, queue_frame_for_peer, queue_mux_for_peer, queue_video_for_peer, writer_open_for_peer,
};
use super::prelude::*;
use crate::call_dial::DialStage;
use super::session::{SessionState, chrono_now_ms};
use super::types::{GossipChatEvent, PendingCallSignal, PendingOutbound, SessionPeer};
use super::ui_session::{
    emit_call_media, may_send_in_room_read_ack, platform_incoming_call_dismiss,
    platform_incoming_call_show,
};

pub(crate) struct WireDispatchCtx {
    pub session: Arc<SessionState>,
    pub events_tx: Option<std::sync::mpsc::Sender<GossipChatEvent>>,
    pub peer: SessionPeer,
    pub writers: SessionWriters,
}

pub(crate) async fn dispatch_mux_payload(channel: u32, payload: &[u8], ctx: &WireDispatchCtx) {
    // A session from before the block may still be open.
    if ctx.session.is_blocked(&ctx.peer) {
        native_log::debug("connect", format!("drop frame of blocked {}", ctx.peer));
        return;
    }
    match channel {
        CHANNEL_MSG => handle_channel0_frame(payload, ctx).await,
        CHANNEL_CALL_AUDIO => handle_call_media_payload(payload, ctx, false).await,
        CHANNEL_CALL_VIDEO => handle_call_media_payload(payload, ctx, true).await,
        CHANNEL_ATTACH => handle_attachment_payload(payload, ctx).await,
        _ => {}
    }
}

/// Length-prefixed DM mux frame on channel 0 (`msg_v1` body cap, exact size — no trailing junk).
pub(crate) fn channel0_dm_frame_body_ok(frame: &[u8]) -> bool {
    if frame.len() < 4 {
        return false;
    }
    let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    len <= crate::msg_v1::MAX_MSG_FRAME_BODY_BYTES && frame.len() == 4 + len
}

/// Max JSON on the attachment mux channel (small control messages only).
const MAX_ATTACH_MUX_JSON_BYTES: usize = 64 * 1024;

async fn handle_channel0_frame(payload: &[u8], ctx: &WireDispatchCtx) {
    if call_signal_frame_body_ok(payload) {
        if let Ok(share) = frame_wire_share(payload) {
            if share == CALL_SHARE {
                handle_inbound_call_frame(payload, ctx).await;
                return;
            }
        }
    }
    if !channel0_dm_frame_body_ok(payload) {
        native_log::warn(
            "connect",
            format!("drop malformed channel0 frame from {}", ctx.peer),
        );
        return;
    }
    let env = match frame_bytes_to_envelope(payload) {
        Ok(e) => e,
        Err(_) => return,
    };
    if env.wire_share != MSG_SHARE {
        return;
    }
    let identity = ctx.session.identity.clone();
    let keys = ctx.session.transport_keys(env.sender_public_key_hex.trim());
    let open_transport = keys.as_ref().map(|k| DmOpenTransportCtx {
        local_sk: k.local_sk,
        peer_pk: &k.peer_pk,
    });
    let parsed = match parse_envelope_with_transport(&env, &identity, open_transport) {
        Ok(p) => p,
        Err(e) => {
            native_log::warn("connect", format!("drop frame from {}: {e}", ctx.peer));
            return;
        }
    };
    match parsed {
        ParsedMsg::TransportKemHello => {
            native_log::info(
                "connect",
                format!("transport kem hello from {} — flushing deferred", ctx.peer),
            );
            // Ensure our hello is on the wire too (initiator often never saw responder hello).
            maybe_send_transport_kem_hello(ctx.session.as_ref(), &ctx.peer, &ctx.writers).await;
            flush_pending_call_signals(
                Arc::clone(&ctx.session),
                Arc::clone(&ctx.writers),
                vec![ctx.peer.clone()],
                ctx.events_tx.clone(),
            )
            .await;
            resync_outbox_burst_for_peer(
                Arc::clone(&ctx.session),
                Arc::clone(&ctx.writers),
                ctx.peer.clone(),
                ctx.events_tx.clone(),
            )
            .await;
        }
        ParsedMsg::Text(t) => {
            if !sender_matches_peer(&t.sender_public_key_hex, &ctx.peer) {
                native_log::warn(
                    "connect",
                    format!("drop text from {}: signing key mismatch", ctx.peer),
                );
                return;
            }
            native_log::info(
                "connect",
                format!(
                    "inbound text from {} id={} len={}",
                    ctx.peer,
                    t.id,
                    t.text.len()
                ),
            );
            let is_new = ctx.session.mark_seen_inbound(&t.id, chrono_now_ms());
            ctx.session.register_dm_peer_key(&t.sender_public_key_hex);
            let mut persisted_on_wire = false;
            if is_new {
                let received_at_ms = chrono_now_ms();
                let saved = crate::dm_event_handler::persist_inbound_text_on_wire(
                    &ctx.peer,
                    &t.id,
                    &t.text,
                    t.about.as_ref(),
                    t.proof.as_ref(),
                    &t.sender_public_key_hex,
                    t.created_at_ms,
                    received_at_ms,
                );
                persisted_on_wire = match saved {
                    Ok(updated) => updated,
                    // Not confirmed, so it is sent again.
                    Err(e) => {
                        native_log::warn("connect", format!("text not kept id={}: {e}", t.id));
                        ctx.session.forget_seen_inbound(&t.id);
                        return;
                    }
                };
                if persisted_on_wire {
                    if let Some(tx) = &ctx.events_tx {
                        let _ = tx.send(GossipChatEvent::DmMessage {
                            from: ctx.peer.clone(),
                            id: t.id.clone(),
                            msg_kind: "text".to_string(),
                            text: Some(t.text.clone()),
                            ref_id: None,
                            sender_public_key_hex: t.sender_public_key_hex.clone(),
                            created_at_ms: t.created_at_ms,
                            received_at_ms: Some(received_at_ms),
                            duration_ms: None,
                        });
                    }
                }
            } else {
                ctx.session.clear_delivery_ack_sent(&t.id);
            }
            send_inbound_delivery_ack(
                &ctx.peer,
                &t.id,
                &t.sender_public_key_hex,
                ctx.session.as_ref(),
                &ctx.writers,
            )
            .await;
            let may_read = may_send_in_room_read_ack(ctx.session.as_ref(), &ctx.peer)
                && !ctx.session.is_read_ack_confirmed(&t.id)
                && (!is_new || persisted_on_wire);
            if may_read {
                send_inbound_read_ack_if_possible(
                    &ctx.peer,
                    &t.id,
                    &t.sender_public_key_hex,
                    ctx.session.as_ref(),
                    &ctx.writers,
                )
                .await;
            }
        }
        ParsedMsg::Voice(v) => {
            if !sender_matches_peer(&v.sender_public_key_hex, &ctx.peer) {
                native_log::warn(
                    "connect",
                    format!("drop voice from {}: signing key mismatch", ctx.peer),
                );
                return;
            }
            native_log::info(
                "connect",
                format!(
                    "inbound voice from {} id={} opus_len={} duration_ms={}",
                    ctx.peer,
                    v.id,
                    v.opus_blob.len(),
                    v.duration_ms
                ),
            );
            let is_new = ctx.session.mark_seen_inbound(&v.id, chrono_now_ms());
            ctx.session.register_dm_peer_key(&v.sender_public_key_hex);
            let mut persisted_on_wire = false;
            if is_new {
                let received_at_ms = chrono_now_ms();
                let Some(ns) = crate::dm_event_handler::active_app_namespace() else {
                    native_log::warn("connect", "drop voice: handler namespace not set");
                    ctx.session.forget_seen_inbound(&v.id);
                    return;
                };
                let audio_path =
                    match crate::voice_msg_v1::write_voice_audio_file(&ns, &v.id, &v.opus_blob) {
                        Ok(p) => p,
                        Err(e) => {
                            native_log::warn(
                                "connect",
                                format!("drop voice: persist audio failed: {e}"),
                            );
                            ctx.session.forget_seen_inbound(&v.id);
                            return;
                        }
                    };
                let saved = crate::dm_event_handler::persist_inbound_voice_on_wire(
                    &ctx.peer,
                    &v.id,
                    v.duration_ms,
                    &audio_path,
                    v.proof.as_ref(),
                    &v.sender_public_key_hex,
                    v.created_at_ms,
                    received_at_ms,
                );
                persisted_on_wire = match saved {
                    Ok(updated) => updated,
                    // Not confirmed, so it is sent again.
                    Err(e) => {
                        native_log::warn("connect", format!("voice not kept id={}: {e}", v.id));
                        ctx.session.forget_seen_inbound(&v.id);
                        return;
                    }
                };
                if persisted_on_wire {
                    if let Some(tx) = &ctx.events_tx {
                        let _ = tx.send(GossipChatEvent::DmMessage {
                            from: ctx.peer.clone(),
                            id: v.id.clone(),
                            msg_kind: "voice".to_string(),
                            text: Some(crate::voice_msg_v1::voice_preview(v.duration_ms)),
                            ref_id: None,
                            sender_public_key_hex: v.sender_public_key_hex.clone(),
                            created_at_ms: v.created_at_ms,
                            received_at_ms: Some(received_at_ms),
                            duration_ms: Some(v.duration_ms),
                        });
                    }
                }
            } else {
                ctx.session.clear_delivery_ack_sent(&v.id);
            }
            send_inbound_delivery_ack(
                &ctx.peer,
                &v.id,
                &v.sender_public_key_hex,
                ctx.session.as_ref(),
                &ctx.writers,
            )
            .await;
            let may_read = may_send_in_room_read_ack(ctx.session.as_ref(), &ctx.peer)
                && !ctx.session.is_read_ack_confirmed(&v.id)
                && (!is_new || persisted_on_wire);
            if may_read {
                send_inbound_read_ack_if_possible(
                    &ctx.peer,
                    &v.id,
                    &v.sender_public_key_hex,
                    ctx.session.as_ref(),
                    &ctx.writers,
                )
                .await;
            }
        }
        ParsedMsg::AttachmentOffer(a) => {
            if !sender_matches_peer(&a.sender_public_key_hex, &ctx.peer) {
                native_log::warn(
                    "connect",
                    format!(
                        "drop attachment offer from {}: signing key mismatch",
                        ctx.peer
                    ),
                );
                return;
            }
            let local_path = if let Some(plain) = a.file_plain.as_ref() {
                native_log::info(
                    "attach",
                    format!(
                        "inbound mailbox attachment from {} id={} bytes={}",
                        ctx.peer, a.id, a.size_plaintext
                    ),
                );
                let written = ctx.session.app_namespace.as_deref().map(|ns| {
                    crate::attach_v1::write_attachment_file(ns, &a.id, &a.file_name, plain)
                });
                match written.transpose() {
                    Ok(path) => path,
                    // Not confirmed, so it is sent again.
                    Err(e) => {
                        native_log::warn("connect", format!("attachment not kept id={}: {e}", a.id));
                        return;
                    }
                }
            } else {
                native_log::info(
                    "attach",
                    format!(
                        "inbound LAN mux attachment offer from {} id={} blob={} bytes={}",
                        ctx.peer, a.id, a.blob_id, a.size_plaintext
                    ),
                );
                crate::attach_v1::remember_offer(crate::attach_v1::AttachmentOfferMeta {
                    id: a.id.clone(),
                    sender_public_key_hex: a.sender_public_key_hex.clone(),
                    blob_id: a.blob_id.clone(),
                    file_name: a.file_name.clone(),
                    mime_type: a.mime_type.clone(),
                    size_plaintext: a.size_plaintext,
                    sha256_plaintext: a.sha256_plaintext.clone(),
                    content_key_b64: a.content_key_b64.clone(),
                    expires_at_ms: a.expires_at_ms,
                });
                None
            };
            let is_new = ctx.session.mark_seen_inbound(&a.id, chrono_now_ms());
            ctx.session.register_dm_peer_key(&a.sender_public_key_hex);
            let mut persisted_on_wire = false;
            if is_new {
                let received_at_ms = chrono_now_ms();
                let saved = crate::dm_event_handler::persist_inbound_attachment_offer_on_wire(
                    &ctx.peer,
                    &a.id,
                    &a.file_name,
                    &a.caption,
                    &a.mime_type,
                    a.size_plaintext,
                    a.proof.as_ref(),
                    &a.sender_public_key_hex,
                    a.created_at_ms,
                    received_at_ms,
                    local_path.as_deref(),
                );
                persisted_on_wire = match saved {
                    Ok(updated) => updated,
                    // Not confirmed, so it is sent again.
                    Err(e) => {
                        native_log::warn("connect", format!("attachment not kept id={}: {e}", a.id));
                        ctx.session.forget_seen_inbound(&a.id);
                        return;
                    }
                };
                if persisted_on_wire {
                    if let Some(tx) = &ctx.events_tx {
                        let _ = tx.send(GossipChatEvent::DmMessage {
                            from: ctx.peer.clone(),
                            id: a.id.clone(),
                            msg_kind: "attachment_offer".to_string(),
                            text: Some(crate::attach_v1::attachment_line(&a.file_name, &a.caption)),
                            ref_id: None,
                            sender_public_key_hex: a.sender_public_key_hex.clone(),
                            created_at_ms: a.created_at_ms,
                            received_at_ms: Some(received_at_ms),
                            duration_ms: None,
                        });
                    }
                }
            } else {
                ctx.session.clear_delivery_ack_sent(&a.id);
            }
            send_inbound_delivery_ack(
                &ctx.peer,
                &a.id,
                &a.sender_public_key_hex,
                ctx.session.as_ref(),
                &ctx.writers,
            )
            .await;
            let may_read = may_send_in_room_read_ack(ctx.session.as_ref(), &ctx.peer)
                && !ctx.session.is_read_ack_confirmed(&a.id)
                && (!is_new || persisted_on_wire);
            if may_read {
                send_inbound_read_ack_if_possible(
                    &ctx.peer,
                    &a.id,
                    &a.sender_public_key_hex,
                    ctx.session.as_ref(),
                    &ctx.writers,
                )
                .await;
            }
        }
        ParsedMsg::AvailabilityStatus(s) => {
            if !sender_matches_peer(&s.sender_public_key_hex, &ctx.peer) {
                native_log::warn(
                    "connect",
                    format!(
                        "drop availability_status from {}: signing key mismatch",
                        ctx.peer
                    ),
                );
                return;
            }
            ctx.session.register_dm_peer_key(&s.sender_public_key_hex);
            let changed = crate::dm_event_handler::apply_p2p_event_json(&serde_json::json!({
                "kind": "dm_message",
                "from": ctx.peer.clone(),
                "id": s.id,
                "msg_kind": "availability_status",
                "sender_public_key_hex": s.sender_public_key_hex,
                "created_at_ms": s.created_at_ms,
                "updated_at_ms": s.updated_at_ms,
                "status": s.status.as_deref().unwrap_or_default(),
            }));
            native_log::info(
                "connect",
                format!("availability_status from {} changed={changed}", ctx.peer),
            );
            if changed {
                if let Some(tx) = &ctx.events_tx {
                    let status_text = s.status.clone().unwrap_or_default();
                    let _ = tx.send(GossipChatEvent::DmMessage {
                        from: ctx.peer.clone(),
                        id: format!("status-{}", chrono_now_ms()),
                        msg_kind: "availability_status".to_string(),
                        text: Some(status_text),
                        ref_id: None,
                        sender_public_key_hex: ctx.peer.clone(),
                        created_at_ms: chrono_now_ms(),
                        received_at_ms: None,
                        duration_ms: None,
                    });
                }
            }
        }
        ParsedMsg::Ack(a) => {
            if !sender_matches_peer(&a.sender_public_key_hex, &ctx.peer) {
                return;
            }
            if a.kind == MsgKind::AckRequest {
                return;
            }
            if a.kind == MsgKind::AttachmentComplete {
                let _ = crate::attach_v1::complete_serve(&a.ref_id, &ctx.peer);
                ctx.session.finalize_outbound_ack(&a.ref_id);
            }
            if a.kind == MsgKind::AckReceived {
                if ctx.session.has_pending_read_ack(&a.ref_id) {
                    ctx.session.mark_read_ack_confirmed(&a.ref_id);
                    return;
                }
                if ctx.session.has_pending_played_ack(&a.ref_id) {
                    ctx.session.mark_played_ack_confirmed(&a.ref_id);
                    return;
                }
                ctx.session.finalize_outbound_ack(&a.ref_id);
            }
            if a.kind == MsgKind::AckRead {
                ctx.session.finalize_outbound_ack(&a.ref_id);
                let _ = send_ack_frame(
                    &ctx.peer,
                    &a.sender_public_key_hex,
                    &a.ref_id,
                    MsgKind::AckReceived,
                    ctx.session.as_ref(),
                    &ctx.writers,
                    None,
                )
                .await;
            }
            if a.kind == MsgKind::AckPlayed {
                ctx.session.finalize_outbound_ack(&a.ref_id);
                let _ = send_ack_frame(
                    &ctx.peer,
                    &a.sender_public_key_hex,
                    &a.ref_id,
                    MsgKind::AckReceived,
                    ctx.session.as_ref(),
                    &ctx.writers,
                    None,
                )
                .await;
            }
            let kind = match a.kind {
                MsgKind::AckReceived => "ack_received",
                MsgKind::AckRead => "ack_read",
                MsgKind::AckPlayed => "ack_played",
                MsgKind::AttachmentComplete => "attachment_complete",
                _ => return,
            };
            native_log::info(
                "connect",
                format!("{kind} from {} ref={}", ctx.peer, a.ref_id),
            );
            if let Some(tx) = &ctx.events_tx {
                let _ = tx.send(GossipChatEvent::DmMessage {
                    from: ctx.peer.clone(),
                    id: a.id.clone(),
                    msg_kind: kind.to_string(),
                    text: None,
                    ref_id: Some(a.ref_id.clone()),
                    sender_public_key_hex: a.sender_public_key_hex.clone(),
                    created_at_ms: a.created_at_ms,
                    received_at_ms: a.received_at_ms,
                    duration_ms: None,
                });
            }
        }
    }
}

async fn handle_attachment_payload(payload: &[u8], ctx: &WireDispatchCtx) {
    if crate::file_transfer::is_message(payload) {
        if let Some(files) = ctx.session.files() {
            files.on_session_message(&ctx.peer, payload);
        }
        return;
    }
    if payload.len() > MAX_ATTACH_MUX_JSON_BYTES {
        native_log::warn(
            "attach",
            format!(
                "drop oversized attachment mux json from {} ({} bytes)",
                ctx.peer,
                payload.len()
            ),
        );
        return;
    }
    let action = serde_json::from_slice::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| v.get("action").and_then(|x| x.as_str()).map(str::to_string))
        .unwrap_or_default();
    if action == "fetch" {
        let blob_id = serde_json::from_slice::<serde_json::Value>(payload)
            .ok()
            .and_then(|v| {
                v.get("blob_id")
                    .and_then(|x| x.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let offset = serde_json::from_slice::<serde_json::Value>(payload)
            .ok()
            .and_then(|v| v.get("offset").and_then(|x| x.as_u64()))
            .unwrap_or(0);
        for frame in crate::attach_v1::serve_fetch_frames(&ctx.peer, &blob_id, offset) {
            let _ = queue_mux_for_peer(&ctx.writers, &ctx.peer, CHANNEL_ATTACH, frame);
        }
        return;
    }
    if let Some((offer_id, local_path)) =
        crate::attach_v1::handle_fetch_response(&ctx.peer, payload)
    {
        native_log::info(
            "attach",
            format!("attachment fetch complete offer={offer_id} path={local_path}"),
        );
        if let Some(ns) = ctx.session.app_namespace.as_deref() {
            let _ = crate::dm_transcript_store::patch_attachment_local_path(
                ns,
                &ctx.peer,
                &offer_id,
                &local_path,
            );
        }
        send_ack_frame(
            &ctx.peer,
            &ctx.peer,
            &offer_id,
            MsgKind::AttachmentComplete,
            ctx.session.as_ref(),
            &ctx.writers,
            None,
        )
        .await;
        if let Some(tx) = &ctx.events_tx {
            let _ = tx.send(GossipChatEvent::DmMessage {
                from: ctx.peer.clone(),
                id: format!("attachment_complete:{offer_id}"),
                msg_kind: "attachment_complete".to_string(),
                text: None,
                ref_id: Some(offer_id),
                sender_public_key_hex: ctx.peer.clone(),
                created_at_ms: chrono_now_ms(),
                received_at_ms: None,
                duration_ms: None,
            });
        }
    }
}

pub(crate) fn call_signal_frame_body_ok(frame: &[u8]) -> bool {
    if frame.len() < 4 {
        return false;
    }
    let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    len <= crate::call_sig_v1::MAX_CALL_SIGNAL_FRAME_BODY_BYTES && frame.len() == 4 + len
}

async fn handle_inbound_call_frame(frame: &[u8], ctx: &WireDispatchCtx) {
    if !call_signal_frame_body_ok(frame) {
        native_log::warn(
            "call",
            format!("drop malformed call frame from {}", ctx.peer),
        );
        return;
    }
    let env = match call_envelope_from_frame(frame) {
        Ok(e) if e.wire_share == CALL_SHARE => e,
        Ok(_) => {
            native_log::warn(
                "call",
                format!("drop call frame with wrong share from {}", ctx.peer),
            );
            return;
        }
        Err(e) => {
            native_log::warn(
                "call",
                format!("drop call frame from {}: {e}", ctx.peer),
            );
            return;
        }
    };
    let identity = ctx.session.identity.clone();
    let keys = ctx.session.transport_keys(env.sender_public_key_hex.trim());
    let parsed = match parse_call_envelope_with_transport(
        &env,
        &identity,
        keys.as_ref().map(|k| crate::call_sig_v1::CallOpenTransportCtx {
            local_sk: k.local_sk,
            peer_pk: &k.peer_pk,
        }),
    ) {
        Ok(p) => p,
        Err(e) => {
            native_log::warn("call", format!("drop call frame from {}: {e}", ctx.peer));
            return;
        }
    };
    if !sender_matches_peer(&parsed.sender_public_key_hex, &ctx.peer) {
        return;
    }
    if matches!(parsed.kind, CallSigKind::Invite) {
        let now_ms = chrono_now_ms();
        if !call_invite_is_live(parsed.created_at_ms, now_ms) {
            native_log::info(
                "call",
                format!(
                    "drop stale invite call_id={} age_ms={}",
                    parsed.call_id,
                    now_ms.saturating_sub(parsed.created_at_ms)
                ),
            );
            call_state::note_late_invite(
                &parsed.call_id,
                call_state::invite_payload_wants_video(&parsed.payload),
            );
            drop_pending_call_invite(&parsed.call_id);
            call_state::clear_peer(&parsed.sender_public_key_hex);
            platform_incoming_call_dismiss();
            return;
        }
    }
    // A late end of an earlier call must not end the one that rings or runs now.
    if matches!(parsed.kind, CallSigKind::Hangup | CallSigKind::Reject)
        && call_state::peer_in_other_call(&parsed.sender_public_key_hex, &parsed.call_id)
        && !crate::p2p::call_active::snapshot().is_some_and(|s| s.call_id == parsed.call_id)
    {
        native_log::info(
            "call",
            format!("ignore {} of an earlier call_id={}", parsed.kind.wire_name(), parsed.call_id),
        );
        drop_pending_call_invite(&parsed.call_id);
        return;
    }
    let invite_video = call_state::invite_payload_wants_video(&parsed.payload);
    // Capture before Hangup/Reject clears peer call state.
    let prior_video = call_state::peer_call_video_enabled(&parsed.sender_public_key_hex)
        || call_state::call_facts(&parsed.call_id).is_some_and(|f| f.video)
        || crate::p2p::call_active::snapshot()
            .filter(|s| s.call_id == parsed.call_id)
            .is_some_and(|s| s.video_active || s.camera_on || s.remote_video_on);
    if let Err(e) = call_state::apply_inbound_ex(
        &parsed.sender_public_key_hex,
        &parsed.call_id,
        parsed.kind,
        invite_video,
    ) {
        if matches!(parsed.kind, CallSigKind::Hangup | CallSigKind::Reject) {
            platform_incoming_call_dismiss();
            call_state::clear_peer(&parsed.sender_public_key_hex);
        }
        if parsed.kind == CallSigKind::Invite
            && call_state::peer_in_call(&parsed.sender_public_key_hex, &parsed.call_id)
        {
            // Sent again after a lost connection, on which our answer may have been lost too.
            let peer = &parsed.sender_public_key_hex;
            if call_state::peer_call_phase(peer) == call_state::CallPhase::Connected {
                let _ = crate::host::send_answer(peer, &parsed.call_id);
            } else {
                say_it_rings(peer, &parsed.call_id);
            }
        }
        native_log::warn(
            "call",
            format!(
                "ignore call {} from {}: {e}",
                parsed.kind.wire_name(),
                ctx.peer
            ),
        );
        return;
    }
    match parsed.kind {
        CallSigKind::Invite => {
            let media_up = crate::p2p::call_active::snapshot().is_some();
            let phase = call_state::peer_call_phase(&parsed.sender_public_key_hex);
            if !media_up && phase == call_state::CallPhase::IncomingRinging {
                platform_incoming_call_show(&parsed.sender_public_key_hex, &parsed.call_id);
            }
            say_it_rings(&parsed.sender_public_key_hex, &parsed.call_id);
        }
        CallSigKind::Ringing => {
            let elsewhere = parsed.payload.get("in_call").and_then(|v| v.as_bool()) == Some(true);
            crate::call_dial::reached(
                &parsed.call_id,
                if elsewhere { DialStage::InOtherCall } else { DialStage::Ringing },
            );
        }
        CallSigKind::Accept => platform_incoming_call_dismiss(),
        CallSigKind::VideoOn => {
            platform_incoming_call_dismiss();
            crate::p2p::call_active::set_remote_video_on(&parsed.call_id, true);
            // Receive-side session so inbound mux frames have a wire_in channel.
            let _ = start_call_video_for_peer(
                Arc::clone(&ctx.session),
                ctx.writers.clone(),
                parsed.call_id.clone(),
                parsed.sender_public_key_hex.clone(),
                false,
                ctx.events_tx.clone(),
            )
            .await;
            apply_remote_video_caps(ctx.session.as_ref(), &parsed.call_id, &parsed.payload);
            emit_call_media(
                &ctx.events_tx,
                &parsed.call_id,
                &parsed.sender_public_key_hex,
                "remote_video_on",
                None,
            );
        }
        CallSigKind::VideoOff => {
            platform_incoming_call_dismiss();
            crate::p2p::call_active::set_remote_video_on(&parsed.call_id, false);
            // Doc: video_off tears down the video substream when we are not sending.
            // Keep the session if our camera is still on (receive path still useful).
            let _switch = ctx.session.call_video_switch.lock().unwrap_or_else(|e| e.into_inner());
            if ctx.session.call_video_camera_is_off(&parsed.call_id) {
                ctx.session.call_video_stop(&parsed.call_id);
                crate::p2p::call_active::on_video_stop(&parsed.call_id);
            }
            emit_call_media(
                &ctx.events_tx,
                &parsed.call_id,
                &parsed.sender_public_key_hex,
                "remote_video_off",
                None,
            );
        }
        CallSigKind::Ice => crate::call_direct::on_signal(
            &parsed.sender_public_key_hex,
            &parsed.call_id,
            &parsed.payload,
        ),
        CallSigKind::KeyRequest => {
            // Peer cannot decode — force our next encoded frame to be an IDR.
            let _ = ctx.session.call_video_force_keyframe(&parsed.call_id);
        }
        CallSigKind::Hangup | CallSigKind::Reject => {
            platform_incoming_call_dismiss();
            drop_pending_call_invite(&parsed.call_id);
            let cid = parsed.call_id.clone();
            let history_reason = if parsed.kind == CallSigKind::Reject {
                "remote_reject"
            } else {
                "remote_hangup"
            };
            if crate::p2p::call_active::snapshot().is_some_and(|s| s.call_id == cid) {
                crate::call_history::record_from_active(history_reason);
                ctx.session.call_media_stop(&cid);
                ctx.session.call_video_stop(&cid);
                crate::p2p::call_active::clear();
                emit_call_media(
                    &ctx.events_tx,
                    &cid,
                    &parsed.sender_public_key_hex,
                    "call_ended",
                    Some(history_reason),
                );
            } else {
                // Outgoing ring declined / hung up before media started.
                crate::call_history::record_ring_told(
                    &cid,
                    &parsed.sender_public_key_hex,
                    prior_video,
                    history_reason,
                    Some(parsed.created_at_ms),
                );
                crate::call_state::clear_peer(&parsed.sender_public_key_hex);
                emit_call_media(
                    &ctx.events_tx,
                    &cid,
                    &parsed.sender_public_key_hex,
                    "call_ended",
                    Some(history_reason),
                );
            }
        }
        _ => {}
    }
    ctx.session
        .register_dm_peer_key(&parsed.sender_public_key_hex);
    if let Some(tx) = &ctx.events_tx {
        let _ = tx.send(GossipChatEvent::CallSignal {
            from: ctx.peer.clone(),
            id: parsed.id.clone(),
            call_id: parsed.call_id.clone(),
            signal: parsed.kind.wire_name().to_string(),
            sender_public_key_hex: parsed.sender_public_key_hex.clone(),
            created_at_ms: parsed.created_at_ms,
            payload: parsed.payload.clone(),
        });
    }
}

/// Tell the caller that this device rings, and whether we are in another call. Nothing is sent
/// when it does not ring (any more).
fn say_it_rings(peer_public_key_hex: &str, call_id: &str) {
    // Not the call we were just dialing to the same person: theirs takes its place.
    let in_call = crate::p2p::call_active::snapshot().is_some_and(|s| {
        !crate::public_key_util::same_contact_pk(&s.peer_public_key_hex, peer_public_key_hex)
    });
    let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
        "recipient_public_key_hex": peer_public_key_hex,
        "call_id": call_id,
        "signal": "ringing",
        "payload": if in_call { serde_json::json!({ "in_call": true }) } else { serde_json::json!({}) },
    }));
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CallStreamHeader {
    call_id: String,
    /// The sender opened its video session only to watch: its camera is off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    receive_only: bool,
}

/// Built anew for every send, so a header repeated after a lost connection tells the camera's
/// present state, not the one the session began with.
fn video_stream_header(call_id: &str, controls: &crate::call_video::VideoControls) -> Vec<u8> {
    serde_json::to_vec(&CallStreamHeader {
        call_id: call_id.to_string(),
        receive_only: controls.is_camera_off(),
    })
    .unwrap_or_default()
}

async fn handle_call_media_payload(payload: &[u8], ctx: &WireDispatchCtx, video: bool) {
    const MAX_CALL_MEDIA_HEADER_JSON: usize = 4 * 1024;
    if payload.len() <= MAX_CALL_MEDIA_HEADER_JSON {
        if let Ok(header) = serde_json::from_slice::<CallStreamHeader>(payload) {
            // Without a ringing or connected call, a contact's stream must not open a call
            // screen. Answering starts our own session, so an early header is not missed.
            if video && call_state::peer_in_call(&ctx.peer, header.call_id.trim()) {
                // Peer's first video mux frame is the stream header — open a receive
                // session (camera off) so subsequent sealed chunks have a wire_in.
                let _ = start_call_video_for_peer(
                    Arc::clone(&ctx.session),
                    ctx.writers.clone(),
                    header.call_id.clone(),
                    ctx.peer.clone(),
                    false,
                    ctx.events_tx.clone(),
                )
                .await;
                if header.receive_only {
                    return;
                }
                crate::p2p::call_active::set_remote_video_on(&header.call_id, true);
                emit_call_media(
                    &ctx.events_tx,
                    &header.call_id,
                    &ctx.peer,
                    "remote_video_on",
                    None,
                );
            }
            return;
        }
    }
    if video {
        if let Some(tx) = ctx.session.call_video_wire_in_any(&ctx.peer) {
            let _ = tx.try_send(payload.to_vec());
        }
    } else if let Some(tx) = ctx.session.call_media_wire_in_any(&ctx.peer) {
        let _ = tx.try_send(payload.to_vec());
    }
}

fn sender_matches_peer(sender_pk: &str, peer: &SessionPeer) -> bool {
    crate::public_key_util::same_contact_pk(sender_pk, peer)
}

pub(crate) fn new_ack_msg_id() -> String {
    format!(
        "ack-{}",
        super::types::new_msg_id_for_ffi().trim_start_matches("msg-")
    )
}

pub(crate) fn build_pending_outbound_frame(
    session: &SessionState,
    p: &PendingOutbound,
) -> Result<Vec<u8>, String> {
    let recipient_wire =
        crate::public_key_util::normalize_contact_identity_wire(&p.recipient_public_key_hex)?;
    let keys = session
        .transport_keys(&recipient_wire)
        .ok_or_else(|| "transport kem not ready for peer".to_string())?;
    let transport = DmSealTransportCtx {
        local_sk: keys.local_sk,
        peer_pk: &keys.peer_pk,
    };
    let ts = if p.created_at_ms > 0 {
        p.created_at_ms
    } else {
        chrono_now_ms()
    };
    let env = if p.msg_kind.trim() == "voice" || p.voice_opus.is_some() {
        let opus = p
            .voice_opus
            .as_deref()
            .ok_or_else(|| "voice pending missing opus blob".to_string())?;
        let duration_ms = p
            .duration_ms
            .ok_or_else(|| "voice pending missing duration_ms".to_string())?;
        build_voice_envelope(
            &p.message_id,
            &session.identity,
            &recipient_wire,
            duration_ms,
            opus,
            ts,
            transport,
        )?
    } else if p.msg_kind.trim() == "attachment_offer" {
        let offer = p
            .attachment_offer
            .as_ref()
            .ok_or_else(|| "attachment pending missing offer".to_string())?;
        build_attachment_offer_envelope(
            &p.message_id,
            &session.identity,
            &recipient_wire,
            offer,
            ts,
            transport,
        )?
    } else {
        // The transcript row is the source of truth for what a queued text is about.
        let about = session.app_namespace.as_deref().and_then(|ns| {
            crate::dm_transcript_store::outgoing_about(ns, &p.recipient_public_key_hex, &p.message_id)
        });
        build_text_envelope(
            &p.message_id,
            &session.identity,
            &recipient_wire,
            &p.text,
            about.as_ref(),
            ts,
            transport,
        )?
    };
    envelope_to_frame_bytes(&env)
}

pub(crate) fn current_local_availability_status(session: &SessionState) -> Option<Option<String>> {
    let ns = session.app_namespace.as_deref()?.trim();
    if ns.is_empty() {
        return None;
    }
    let cfg = crate::app_paths::storage_config_for_namespace(ns);
    crate::preferences_v1::availability_status_get(&cfg)
        .ok()
        .map(|s| s.and_then(|v| crate::preferences_v1::sanitize_peer_display_alias(&v)))
}

pub(crate) async fn send_availability_status_to_peer(
    session: &SessionState,
    writers: &SessionWriters,
    peer: &SessionPeer,
    status: Option<&str>,
    updated_at_ms: i64,
) -> Result<(), String> {
    let recipient_wire = crate::public_key_util::normalize_contact_identity_wire(peer)?;
    let keys = session
        .transport_keys(&recipient_wire)
        .ok_or_else(|| "transport kem not ready for peer".to_string())?;
    let transport = DmSealTransportCtx {
        local_sk: keys.local_sk,
        peer_pk: &keys.peer_pk,
    };
    let env = build_availability_status_envelope(
        &format!(
            "status-{}",
            super::types::new_msg_id_for_ffi().trim_start_matches("msg-")
        ),
        &session.identity,
        &recipient_wire,
        status,
        updated_at_ms,
        chrono_now_ms(),
        transport,
    )?;
    let frame = envelope_to_frame_bytes(&env)?;
    send_frame_to_peer(peer, frame, writers).await
}

pub(crate) async fn fetch_attachment_for_peer(
    session: Arc<SessionState>,
    writers: SessionWriters,
    peer: SessionPeer,
    offer_id: String,
    save_path: Option<String>,
    done: std::sync::mpsc::Sender<Result<String, String>>,
) -> Result<(), String> {
    let Some(ns) = session.app_namespace.as_deref() else {
        let _ = done.send(Err("app namespace not set".to_string()));
        return Err("app namespace not set".to_string());
    };
    if !writer_open_for_peer(&writers, &peer) {
        // LAN mux only — oversized local-network transfers. WAN uses delivery mailbox.
        let e = "no LAN connect session — large attachments need a live LAN peer link"
            .to_string();
        let _ = done.send(Err(e.clone()));
        return Err(e);
    }
    let (blob_id, req) = match crate::attach_v1::start_fetch(
        ns,
        &peer,
        &offer_id,
        save_path.as_deref(),
        done.clone(),
    ) {
        Ok(r) => r,
        Err(e) => {
            let _ = done.send(Err(e.clone()));
            return Err(e);
        }
    };
    if let Err(e) = queue_mux_for_peer(&writers, &peer, CHANNEL_ATTACH, req) {
        crate::attach_v1::fail_fetch(&blob_id, &e);
        return Err(e);
    }
    Ok(())
}

pub(crate) fn build_call_signal_frame(
    session: &SessionState,
    pending: &PendingCallSignal,
) -> Result<Vec<u8>, String> {
    use crate::call_sig_v1::{
        CallSealTransportCtx, build_call_envelope, call_envelope_to_frame_bytes,
    };
    let recipient =
        crate::public_key_util::normalize_contact_identity_wire(&pending.recipient_public_key_hex)?;
    let keys = session
        .transport_keys(&recipient)
        .ok_or_else(|| "transport kem not ready for peer".to_string())?;
    let transport = CallSealTransportCtx {
        local_sk: keys.local_sk,
        peer_pk: &keys.peer_pk,
    };
    let env = build_call_envelope(
        &pending.signal_id,
        &pending.call_id,
        pending.signal_kind,
        &session.identity,
        &recipient,
        pending.payload.clone(),
        pending.created_at_ms,
        transport,
    )?;
    call_envelope_to_frame_bytes(&env)
}

pub(crate) async fn send_frame_to_peer(
    peer: &SessionPeer,
    frame: Vec<u8>,
    writers: &SessionWriters,
) -> Result<(), String> {
    queue_frame_for_peer(writers, peer, frame)
}

pub(crate) async fn on_session_ready(
    session: Arc<SessionState>,
    writers: SessionWriters,
    peer: SessionPeer,
    events_tx: Option<std::sync::mpsc::Sender<GossipChatEvent>>,
) {
    if !writer_open_for_peer(&writers, &peer) {
        return;
    }
    native_log::info("connect", format!("session ready {peer}"));
    let session2 = Arc::clone(&session);
    let writers2 = Arc::clone(&writers);
    let peer2 = peer.clone();
    tokio::spawn(async move {
        maybe_send_transport_kem_hello(session2.as_ref(), &peer2, &writers2).await;
        // The handshake brought the peer's key; flush invites immediately.
        flush_pending_call_signals(
            Arc::clone(&session2),
            writers2.clone(),
            vec![peer2.clone()],
            events_tx.clone(),
        )
        .await;
        resync_outbox_burst_for_peer(
            Arc::clone(&session2),
            writers2.clone(),
            peer2.clone(),
            events_tx.clone(),
        )
        .await;
        resync_pending_outbox(
            Arc::clone(&session2),
            writers2.clone(),
            vec![peer2.clone()],
            events_tx.clone(),
        )
        .await;
        if let Some(Some(status)) = current_local_availability_status(session2.as_ref()) {
            if let Err(e) = send_availability_status_to_peer(
                session2.as_ref(),
                &writers2,
                &peer2,
                Some(&status),
                chrono_now_ms(),
            )
            .await
            {
                native_log::debug("connect", format!("availability_status ready send: {e}"));
            }
        }
        if session2.has_pending_read_acks_for(&peer2) {
            run_ack_upkeep_burst(Arc::clone(&session2), writers2, peer2).await;
        }
    });
}

/// Consecutive packets that fail to queue after this call's media has already been delivered.
/// Mobile networks drop for some seconds, and a new session or direct path then carries the call
/// on. A thousand packets is 20 s of voice: longer than [`PEER_QUIET_LIMIT`], which normally ends
/// the call first. Packets dropped before any media has been delivered (dial, before the bridge
/// exists) do not count.
pub(crate) const CALL_MEDIA_SESSION_LOSS_GRACE: u64 = 1_000;

pub(crate) struct CallMediaPumpOutcome {
    pub sent: u64,
    pub dropped: u64,
    /// The session that had already carried media stayed gone for
    /// [`CALL_MEDIA_SESSION_LOSS_GRACE`] packets.
    pub peer_session_lost: bool,
}

/// Forward one call's sealed media packets (`channel`: audio or video) to the peer's connect
/// session until the media session ends (`wire_out_rx` closes), `stopped()` is set, or the peer
/// session that was carrying the media stays gone (see [`CALL_MEDIA_SESSION_LOSS_GRACE`]).
///
/// Media starts on dial, before a path to the peer may exist (a coord bridge opens only once the
/// callee polls its pending list): a packet with no session to go to, before any packet has been
/// delivered, is dropped — never a reason to end the call's media.
///
/// `header` gives the stream header as it is now: a camera may have been switched since the last
/// one went out. `header_on_wire` is true when the current connect session
/// already received it (sent by the caller before this pump). After a gap, the next session gets
/// the header again before the next media packet. `backlog` counts the picture packets that wait
/// for the session's socket.
pub(crate) async fn pump_call_media_out(
    mut wire_out_rx: mpsc::Receiver<Vec<u8>>,
    call_id: String,
    writers: SessionWriters,
    peer: SessionPeer,
    channel: u32,
    header: impl Fn() -> Option<Vec<u8>>,
    mut header_on_wire: bool,
    backlog: crate::call_video::Backlog,
    stopped: impl Fn() -> bool,
) -> CallMediaPumpOutcome {
    let tag = if channel == CHANNEL_CALL_VIDEO {
        "call_video"
    } else {
        "call_media"
    };
    let mut sent = 0u64;
    let mut dropped = 0u64;
    let mut flowed = false;
    let mut loss_streak = 0u64;
    let mut peer_session_lost = false;
    while let Some(bytes) = wire_out_rx.recv().await {
        if stopped() {
            break;
        }
        let video = channel == CHANNEL_CALL_VIDEO;
        let bytes = match crate::call_direct::send(&call_id, video, bytes).await {
            Ok(()) => {
                sent += 1;
                flowed = true;
                loss_streak = 0;
                continue;
            }
            Err(bytes) => bytes,
        };
        if !header_on_wire {
            if let Some(h) = header() {
                match queue_mux_for_peer(&writers, &peer, channel, h) {
                    Ok(()) => header_on_wire = true,
                    Err(e) => {
                        if !record_undelivered(tag, &peer, &e, &mut dropped, flowed, &mut loss_streak)
                        {
                            peer_session_lost = true;
                            break;
                        }
                        continue;
                    }
                }
            }
        }
        let queued = if video {
            queue_video_for_peer(&writers, &peer, bytes, &backlog)
        } else {
            queue_mux_for_peer(&writers, &peer, channel, bytes)
        };
        match queued {
            Ok(()) => {
                if sent == 0 {
                    native_log::info(
                        tag,
                        format!("first media packet to {peer} (dropped before it: {dropped})"),
                    );
                }
                sent += 1;
                flowed = true;
                loss_streak = 0;
            }
            Err(e) => {
                header_on_wire = false;
                if !record_undelivered(tag, &peer, &e, &mut dropped, flowed, &mut loss_streak) {
                    peer_session_lost = true;
                    break;
                }
            }
        }
    }
    native_log::info(
        tag,
        format!(
            "media to {peer} ended: {sent} packets sent, {dropped} dropped, peer_session_lost={peer_session_lost}"
        ),
    );
    CallMediaPumpOutcome {
        sent,
        dropped,
        peer_session_lost,
    }
}

/// Longer when one of the two takes Tor, like [`PEER_QUIET_LIMIT`].
fn loss_grace() -> u64 {
    crate::reachability::patience(Duration::from_millis(CALL_MEDIA_SESSION_LOSS_GRACE)).as_millis() as u64
}

/// Count one packet that could not be queued. Returns false when a session that had already
/// carried media has stayed gone for [`CALL_MEDIA_SESSION_LOSS_GRACE`] packets.
fn record_undelivered(
    tag: &str,
    peer: &str,
    err: &str,
    dropped: &mut u64,
    flowed: bool,
    loss_streak: &mut u64,
) -> bool {
    if !flowed {
        if *dropped == 0 {
            native_log::info(
                tag,
                format!(
                    "no session to {peer} for media yet ({err}) — dropping packets until there is one"
                ),
            );
        }
        *dropped += 1;
        return true;
    }
    if *loss_streak == 0 {
        native_log::info(
            tag,
            format!(
                "peer session to {peer} lost mid-call ({err}) — dropping for up to {} packets",
                loss_grace()
            ),
        );
    }
    *dropped += 1;
    *loss_streak += 1;
    if *loss_streak >= loss_grace() {
        native_log::info(
            tag,
            format!(
                "peer session to {peer} still gone after {loss_streak} undelivered packets — ending the call's media"
            ),
        );
        return false;
    }
    true
}

/// The connect session that was carrying this call is gone, so hangup cannot be delivered and
/// none came back in time. The first pump to take the active-call snapshot ends the call;
/// the other pump's call is a no-op.
fn end_call_without_signal(
    session: &SessionState,
    call_id: &str,
    peer_public_key_hex: &str,
    events_tx: &Option<std::sync::mpsc::Sender<GossipChatEvent>>,
    reason: &str,
) {
    let Some(snap) = crate::p2p::call_active::take_if_call(call_id) else {
        return;
    };
    // First: the sound plays the tone that belongs to this end.
    crate::call_history::record_call_ended(&snap, reason);
    session.call_media_stop(call_id);
    session.call_video_stop(call_id);
    crate::call_state::clear_peer(peer_public_key_hex);
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
                target_os = "ios",
        target_os = "windows",
        target_os = "android"
    ))]
    crate::call_pictures::clear_call_pictures();
    emit_call_media(
        events_tx,
        call_id,
        peer_public_key_hex,
        "call_ended",
        Some(reason),
    );
    native_log::info(
        "call_media",
        format!("ended call_id={call_id} here: {reason}"),
    );
}

pub(crate) async fn start_call_media_for_peer(
    session: Arc<SessionState>,
    writers: SessionWriters,
    call_id: String,
    peer_public_key_hex: String,
    events_tx: Option<std::sync::mpsc::Sender<GossipChatEvent>>,
) -> Result<(), String> {
    let pk = peer_public_key_hex.trim().to_string();
    let peer = session
        .resolve_send_peer(&pk)
        .ok_or_else(|| "call media: unknown contact".to_string())?;
    if session.call_media_active(&call_id) {
        crate::p2p::call_active::on_voice_start(&call_id, &pk);
        emit_call_media(&events_tx, &call_id, &pk, "voice_started", None);
        return Ok(());
    }
    let key = call_key(&session, &pk, &call_id, call_id.clone());
    let local_is_a = crate::call_media::local_is_a(&session.identity.identity_wire(), &pk);
    let engine = crate::call_media::MediaEngine::new_opus(key, local_is_a)?;
    let mut controls = crate::call_media::MediaControls::new();
    controls.call_id = call_id.as_str().into();
    let (wire_out_tx, wire_out_rx) = mpsc::channel::<Vec<u8>>(256);
    let (wire_in_tx, mut wire_in_rx) = mpsc::channel::<Vec<u8>>(256);
    session.call_media_register(call_id.clone(), peer.clone(), controls.clone(), wire_in_tx);
    // Before the tasks below: one of them ends this call when the sound does not start.
    crate::p2p::call_active::on_voice_start(&call_id, &pk);
    let header = serde_json::to_vec(&CallStreamHeader {
        call_id: call_id.clone(),
        receive_only: false,
    })
    .unwrap_or_default();
    let header_sent = queue_mux_for_peer(&writers, &peer, CHANNEL_CALL_AUDIO, header.clone()).is_ok();
    let writers_tx = Arc::clone(&writers);
    let peer_tx = peer.clone();
    let ctl = controls.clone();
    let session_end = Arc::clone(&session);
    let call_id_end = call_id.clone();
    let pk_end = pk.clone();
    let events_end = events_tx.clone();
    tokio::spawn(async move {
        let stop = ctl.clone();
        let outcome = pump_call_media_out(
            wire_out_rx,
            call_id_end.clone(),
            writers_tx,
            peer_tx,
            CHANNEL_CALL_AUDIO,
            move || Some(header.clone()),
            header_sent,
            Default::default(),
            move || stop.is_stopped(),
        )
        .await;
        // Nobody asked for the end, so our own sound broke. A missing device is no reason: the call
        // goes on without it. The direct path closes with it, and
        // the peer ends the call: end it here too, and tell the peer in case there is no path.
        if !ctl.is_stopped() && !outcome.peer_session_lost {
            let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
                "recipient_public_key_hex": pk_end,
                "call_id": call_id_end,
                "signal": "hangup",
                "payload": {},
            }));
            end_call_without_signal(
                session_end.as_ref(),
                &call_id_end,
                &pk_end,
                &events_end,
                "media_failed",
            );
        }
        ctl.request_stop();
        if outcome.peer_session_lost {
            native_log::info(
                "call_media",
                format!(
                    "peer session lost after {} sent / {} dropped",
                    outcome.sent, outcome.dropped
                ),
            );
            end_call_without_signal(
                session_end.as_ref(),
                &call_id_end,
                &pk_end,
                &events_end,
                "peer_session_lost",
            );
        }
    });
    let session_ctl = controls.clone();
    let sound_call = call_id.clone();
    tokio::spawn(async move {
        // The sound device may take seconds, and this must not hold up the connect worker. When
        // it fails, `wire_out_tx` closes here, which ends the call on both sides (see above).
        let opened = tokio::task::spawn_blocking(move || {
            #[cfg(target_os = "android")]
            let route = (
                crate::call_media::CallAudioRoute::start(),
                crate::android_network::Awake::for_call(),
            );
            #[cfg(target_os = "ios")]
            let route = crate::call_media::CallAudioRoute::start();
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let route = ();
            let mut backend = crate::call_media::default_audio_backend();
            let missing = backend.missing().unwrap_or_default();
            crate::call_media::missing_sound::begin(&sound_call, missing);
            let audio = backend.start()?;
            Ok::<_, String>((route, backend, audio))
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let (route, mut backend, audio) = match opened {
            Ok(opened) => opened,
            Err(e) => {
                native_log::warn("call_media", format!("sound start: {e}"));
                return;
            }
        };
        // What arrived meanwhile is late already.
        while wire_in_rx.try_recv().is_ok() {}
        crate::call_media::run_media_session(engine, audio, wire_out_tx, wire_in_rx, session_ctl)
            .await;
        // Closing the device may take as long.
        let _ = tokio::task::spawn_blocking(move || {
            let _route = route;
            backend.stop();
        })
        .await;
    });
    let (quiet_session, quiet_controls) = (Arc::clone(&session), controls.clone());
    let (quiet_call, quiet_pk, quiet_events) = (call_id.clone(), pk.clone(), events_tx.clone());
    tokio::spawn(async move {
        let on_quiet = |silence| crate::p2p::call_active::set_quiet(&quiet_call, silence);
        let ringing = || call_state::is_dialing(&quiet_call);
        if peer_went_quiet(&quiet_controls, PEER_QUIET_LIMIT, ringing, on_quiet).await {
            end_call_without_signal(
                quiet_session.as_ref(),
                &quiet_call,
                &quiet_pk,
                &quiet_events,
                "peer_session_lost",
            );
        }
    });
    spawn_direct_path(&session, &call_id, &pk, &peer, local_is_a, controls, &events_tx);
    emit_call_media(&events_tx, &call_id, &pk, "voice_started", None);
    Ok(())
}

/// How long the peer may be silent before the call ends. A muted peer still sends packets, so
/// silence means that its app or its network is gone. A short network change must not end the call.
const PEER_QUIET_LIMIT: Duration = Duration::from_secs(15);
/// The same for a peer that was never heard, counted from the answer: its sound and the way to it
/// may need longer to start.
const PEER_FIRST_LIMIT: Duration = Duration::from_secs(30);
/// After this much silence the call screen says that it is connecting.
const PEER_QUIET_NOTICE: Duration = Duration::from_secs(2);

/// Wait until voice packets have stopped for `limit`, or none came for [`PEER_FIRST_LIMIT`] after
/// the answer (true), or until the call's media ends (false). `on_quiet` hears on every tick how
/// long a peer that was heard before has been quiet.
async fn peer_went_quiet(
    controls: &crate::call_media::MediaControls,
    limit: Duration,
    ringing: impl Fn() -> bool,
    on_quiet: impl Fn(Option<Duration>),
) -> bool {
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut heard = 0;
    let mut heard_at = tokio::time::Instant::now();
    loop {
        tick.tick().await;
        if controls.is_stopped() {
            return false;
        }
        let now_heard = controls
            .frames_received
            .load(std::sync::atomic::Ordering::Relaxed);
        if now_heard != heard || (heard == 0 && ringing()) {
            heard = now_heard;
            heard_at = tokio::time::Instant::now();
        }
        let quiet = heard_at.elapsed();
        on_quiet((heard > 0 && quiet >= PEER_QUIET_NOTICE).then_some(quiet));
        // Asked anew each time: the connection that says how slow the peer is may come later.
        if quiet >= crate::reachability::patience(if heard > 0 { limit } else { limit.max(PEER_FIRST_LIMIT) }) {
            return true;
        }
    }
}

/// Look for a direct path to the peer for as long as this call's media runs.
fn spawn_direct_path(
    session: &Arc<SessionState>,
    call_id: &str,
    pk: &str,
    peer: &SessionPeer,
    connects: bool,
    controls: crate::call_media::MediaControls,
    events_tx: &Option<std::sync::mpsc::Sender<GossipChatEvent>>,
) {
    let (key_session, key_pk, key_call) = (Arc::clone(session), pk.to_string(), call_id.to_string());
    let (sig_pk, sig_call) = (pk.to_string(), call_id.to_string());
    let (rx_session, rx_peer) = (Arc::clone(session), peer.clone());
    let (end_session, end_pk, end_call) = (Arc::clone(session), pk.to_string(), call_id.to_string());
    let end_events = events_tx.clone();
    let (show_session, show_pk) = (Arc::clone(session), pk.to_string());
    tokio::spawn(crate::call_direct::run(crate::call_direct::CallHooks {
        call_id: call_id.to_string(),
        peer: pk.to_string(),
        connects,
        key: Box::new(move |attempt| {
            let id = format!("{key_call}:direct:{attempt}");
            derive_call_media_keys(key_session.as_ref(), &key_pk, &id).map(|k| k.frame_key)
        }),
        signal: Box::new(move |payload| {
            let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
                "recipient_public_key_hex": sig_pk,
                "call_id": sig_call,
                "signal": "ice",
                "payload": payload,
            }));
        }),
        deliver: Arc::new(move |video, wire| {
            let tx = if video {
                rx_session.call_video_wire_in_any(&rx_peer)
            } else {
                rx_session.call_media_wire_in_any(&rx_peer)
            };
            if let Some(tx) = tx {
                let _ = tx.try_send(wire);
            }
        }),
        ended: Box::new(move || controls.is_stopped()),
        allowed: Box::new(move || show_session.may_show_address_to(&show_pk)),
        peer_ended: Box::new(move || {
            // Says the same as the hangup signal, which goes through the server and may come
            // later or, if the app is closing, not at all.
            end_call_without_signal(
                end_session.as_ref(),
                &end_call,
                &end_pk,
                &end_events,
                "remote_hangup",
            );
        }),
    }));
}

pub(crate) async fn start_call_video_for_peer(
    session: Arc<SessionState>,
    writers: SessionWriters,
    call_id: String,
    peer_public_key_hex: String,
    camera_enabled: bool,
    events_tx: Option<std::sync::mpsc::Sender<GossipChatEvent>>,
) -> Result<(), String> {
    use crate::call_video::{
        DEFAULT_REASSEMBLY_PENDING, DEFAULT_VIDEO_JITTER_MAX, RawVideoFrame, VideoControls,
        VideoEngine, VideoStreams, run_video_session,
    };
    let pk = peer_public_key_hex.trim().to_string();
    let peer = session
        .resolve_send_peer(&pk)
        .ok_or_else(|| "call video: unknown contact".to_string())?;
    let _switch = session.call_video_switch.lock().unwrap_or_else(|e| e.into_inner());
    if session.call_video_active(&call_id) {
        if camera_enabled {
            session.call_video_set_camera_off(&call_id, false);
            crate::p2p::call_active::set_camera_on(&call_id, true);
            let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
                "recipient_public_key_hex": pk,
                "call_id": call_id,
                "signal": "video_on",
                "payload": video_on_caps_payload(),
            }));
        }
        // The peer's stream header re-enters here with `camera_enabled: false`; our camera may be on.
        let camera_on = !session.call_video_camera_is_off(&call_id);
        crate::p2p::call_active::on_video_start(&call_id, &pk, camera_on);
        return Ok(());
    }
    let key = call_key(&session, &pk, &call_id, format!("{call_id}:video"));
    let local_is_a = crate::call_media::local_is_a(&session.identity.identity_wire(), &pk);
    let codecs = crate::call_video::create_h264_codecs()?;
    let engine = VideoEngine::with_params(
        key,
        local_is_a,
        &call_id,
        4 * 1024,
        DEFAULT_REASSEMBLY_PENDING,
        DEFAULT_VIDEO_JITTER_MAX,
    );
    let controls = VideoControls::new();
    let (wire_out_tx, wire_out_rx) = mpsc::channel::<Vec<u8>>(1024);
    let (wire_in_tx, wire_in_rx) = mpsc::channel::<Vec<u8>>(1024);
    session.call_video_register(call_id.clone(), peer.clone(), controls.clone(), wire_in_tx);
    controls.set_unanswered(call_state::is_dialing(&call_id));
    if camera_enabled {
        controls.set_camera_off(false);
    }
    let header = {
        let (call_id, controls) = (call_id.clone(), controls.clone());
        move || video_stream_header(&call_id, &controls)
    };
    let header_sent = queue_mux_for_peer(&writers, &peer, CHANNEL_CALL_VIDEO, header()).is_ok();
    let writers_tx = Arc::clone(&writers);
    let peer_tx = peer.clone();
    let ctl = controls.clone();
    let session_end = Arc::clone(&session);
    let call_id_end = call_id.clone();
    let pk_end = pk.clone();
    let events_end = events_tx.clone();
    tokio::spawn(async move {
        let stop = ctl.clone();
        let outcome = pump_call_media_out(
            wire_out_rx,
            call_id_end.clone(),
            writers_tx,
            peer_tx,
            CHANNEL_CALL_VIDEO,
            move || Some(header()),
            header_sent,
            ctl.backlog.clone(),
            move || stop.is_stopped(),
        )
        .await;
        ctl.request_stop();
        if outcome.peer_session_lost {
            native_log::info(
                "call_media",
                format!(
                    "peer session lost after {} sent / {} dropped",
                    outcome.sent, outcome.dropped
                ),
            );
            end_call_without_signal(
                session_end.as_ref(),
                &call_id_end,
                &pk_end,
                &events_end,
                "peer_session_lost",
            );
        }
    });
    let capture_rx = crate::call_video::spawn_gated_camera(controls.clone());
    let (render_tx, mut render_rx) = mpsc::channel::<RawVideoFrame>(8);
    let render_call_id = call_id.clone();
    tokio::spawn(async move {
        while let Some(frame) = render_rx.recv().await {
            crate::call_video::publish_decoded_frame(&render_call_id, frame);
        }
    });
    let streams = VideoStreams {
        capture_rx,
        render_tx,
    };
    let session_ctl = controls.clone();
    let session_call_id = call_id.clone();
    tokio::spawn(async move {
        run_video_session(
            engine,
            codecs,
            crate::call_video::create_h264_codecs,
            streams,
            session_call_id,
            wire_out_tx,
            wire_in_rx,
            session_ctl,
        )
        .await;
    });
    // Drain RX keyframe-needed → outbound `key_request` (throttled ~1/s).
    let key_ctl = controls.clone();
    let key_peer = pk.clone();
    let key_cid = call_id.clone();
    tokio::spawn(async move {
        let mut last = std::time::Instant::now()
            .checked_sub(Duration::from_secs(2))
            .unwrap_or_else(std::time::Instant::now);
        let mut missing_since: Option<std::time::Instant> = None;
        let mut told_missing = false;
        while !key_ctl.is_stopped() {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let dialing = call_state::is_dialing(&key_cid);
            key_ctl.set_unanswered(dialing);
            // Without this the peer would look at our last picture for as long as it takes.
            let missing = key_ctl.camera_missing.load(std::sync::atomic::Ordering::Relaxed);
            let since = missing_since.take().filter(|_| missing).or(missing.then(std::time::Instant::now));
            missing_since = since;
            let long = since.is_some_and(|at| at.elapsed() >= CAMERA_MISSING);
            if key_ctl.is_camera_off() {
                told_missing = false;
            } else if !dialing && told_missing != long && (long || !missing) {
                told_missing = long;
                let (signal, payload) = if long {
                    ("video_off", serde_json::json!({}))
                } else {
                    ("video_on", video_on_caps_payload())
                };
                let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
                    "recipient_public_key_hex": key_peer,
                    "call_id": key_cid,
                    "signal": signal,
                    "payload": payload,
                }));
            }
            // A request that comes too soon stays for later.
            if last.elapsed() < Duration::from_secs(1) || !key_ctl.take_outbound_key_request() {
                continue;
            }
            last = std::time::Instant::now();
            let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
                "recipient_public_key_hex": key_peer,
                "call_id": key_cid,
                "signal": "key_request",
                "payload": {},
            }));
        }
    });
    crate::p2p::call_active::on_video_start(&call_id, &pk, camera_enabled);
    if camera_enabled {
        let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
            "recipient_public_key_hex": pk,
            "call_id": call_id,
            "signal": "video_on",
            "payload": video_on_caps_payload(),
        }));
    }
    emit_call_media(&events_tx, &call_id, &pk, "video_started", None);
    Ok(())
}

/// A camera that gives no pictures for this long counts as off for the peer.
const CAMERA_MISSING: Duration = Duration::from_secs(2);

/// Local capture/encode caps advertised on `video_on` (peer takes the min).
fn video_on_caps_payload() -> serde_json::Value {
    serde_json::json!({
        "w": crate::call_video::CAP_WIDTH,
        "h": crate::call_video::CAP_HEIGHT,
        "fps": 30,
        "codec": "h264",
        // Older apps don't know it.
        "slow": crate::reachability::calls_take_tor(),
    })
}

fn apply_remote_video_caps(session: &SessionState, call_id: &str, payload: &serde_json::Value) {
    let w = payload
        .get("w")
        .and_then(|v| v.as_u64())
        .unwrap_or(u64::from(crate::call_video::CAP_WIDTH)) as u32;
    let h = payload
        .get("h")
        .and_then(|v| v.as_u64())
        .unwrap_or(u64::from(crate::call_video::CAP_HEIGHT)) as u32;
    let codec = payload
        .get("codec")
        .and_then(|v| v.as_str())
        .unwrap_or("h264");
    if !codec.eq_ignore_ascii_case("h264") {
        native_log::warn(
            "call_video",
            format!("peer video codec {codec:?} — shipping path is h264 only"),
        );
    }
    let edge = w.max(h).min(crate::call_video::CAP_WIDTH);
    let _ = session.call_video_set_remote_max_edge(call_id, edge.max(160));
    session.call_video_set_peer_slow(call_id, payload.get("slow").and_then(|v| v.as_bool()) == Some(true));
}

/// The key for a call's sound or picture. When we call, it is set once the peer has answered: only
/// then has the current session brought the peer's part, which changes when their app starts again.
fn call_key(
    session: &Arc<SessionState>,
    pk: &str,
    call_id: &str,
    key_id: String,
) -> crate::call_media::CallKey {
    let key = crate::call_media::CallKey::default();
    let (session, pk, call_id) = (Arc::clone(session), pk.to_string(), call_id.to_string());
    let ready = move |key: &crate::call_media::CallKey| {
        !call_state::is_dialing(&call_id)
            && derive_call_media_keys(session.as_ref(), &pk, &key_id)
                .map(|k| key.set(&k.frame_key))
                .is_ok()
    };
    if !ready(&key) {
        let later = key.clone();
        tokio::spawn(async move {
            while !later.is_unused() && !ready(&later) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
    }
    key
}

fn derive_call_media_keys(
    session: &SessionState,
    peer_identity_wire: &str,
    call_id: &str,
) -> Result<crate::call_media_key::CallMediaKeys, String> {
    let peer_wire = crate::public_key_util::normalize_contact_identity_wire(peer_identity_wire)?;
    let keys = session
        .transport_keys(&peer_wire)
        .ok_or_else(|| "call media: transport kem not ready for peer".to_string())?;
    crate::call_media_key::derive_call_media_keys_from_transport(
        keys.local_sk,
        &keys.peer_pk,
        &session.identity.identity_wire(),
        &peer_wire,
        call_id,
    )
}

#[cfg(test)]
mod call_frame_tests {
    use super::{call_signal_frame_body_ok, channel0_dm_frame_body_ok};
    use crate::call_sig_v1::MAX_CALL_SIGNAL_FRAME_BODY_BYTES;
    use crate::msg_v1::MAX_MSG_FRAME_BODY_BYTES;

    #[test]
    fn rejects_truncated_and_oversize_call_frame_len() {
        assert!(!call_signal_frame_body_ok(&[]));
        assert!(!call_signal_frame_body_ok(&[5, 0, 0, 0]));
        let oversize_len = (MAX_CALL_SIGNAL_FRAME_BODY_BYTES + 1) as u32;
        assert!(!call_signal_frame_body_ok(&oversize_len.to_le_bytes()));
        let mut ok = (5u32).to_le_bytes().to_vec();
        ok.extend_from_slice(b"12345");
        assert!(call_signal_frame_body_ok(&ok));
        let mut trailing = ok.clone();
        trailing.push(0xff);
        assert!(!call_signal_frame_body_ok(&trailing));
    }

    #[test]
    fn dm_frame_gate_allows_msg_cap_above_call_share_peek() {
        let body_len = MAX_CALL_SIGNAL_FRAME_BODY_BYTES + 1024;
        assert!(body_len <= MAX_MSG_FRAME_BODY_BYTES);
        let mut frame = (body_len as u32).to_le_bytes().to_vec();
        frame.extend(std::iter::repeat(b'x').take(body_len));
        assert!(!call_signal_frame_body_ok(&frame));
        assert!(channel0_dm_frame_body_ok(&frame));
        let mut trailing = frame.clone();
        trailing.push(0);
        assert!(!channel0_dm_frame_body_ok(&trailing));
    }
}

#[cfg(test)]
mod call_media_pump_tests {
    use std::collections::HashMap;
    use std::sync::{Arc, RwLock};

    use super::{CALL_MEDIA_SESSION_LOSS_GRACE, pump_call_media_out};
    use crate::connect::channel_mux::{CHANNEL_CALL_AUDIO, CHANNEL_CALL_VIDEO};
    use crate::connect::peer_session::{SessionWireItem, SessionWriters};
    use tokio::sync::mpsc;

    const PEER: &str = "0220899663decabbb1b9f19c2e7baa610e123badd98cfe6e43484f941c45a36d0c";

    fn mux(item: SessionWireItem) -> (u32, Vec<u8>) {
        match item {
            SessionWireItem::Mux { channel, payload } => (channel, payload),
            SessionWireItem::Video { payload, .. } => (CHANNEL_CALL_VIDEO, payload),
            other => panic!("not a mux item: {other:?}"),
        }
    }

    /// The caller's media starts on dial; a bridge to the callee comes up seconds later. More
    /// drops than the mid-call grace, before anything has been delivered, do not end the pump.
    /// The header leads once a session exists.
    #[tokio::test]
    async fn media_waits_for_a_session_instead_of_ending() {
        let writers: SessionWriters = Arc::new(RwLock::new(HashMap::new()));
        let (wire_tx, wire_rx) = mpsc::channel::<Vec<u8>>(32);
        let early = CALL_MEDIA_SESSION_LOSS_GRACE + 4;
        let pump = tokio::spawn(pump_call_media_out(
            wire_rx,
            String::new(),
            Arc::clone(&writers),
            PEER.to_string(),
            CHANNEL_CALL_AUDIO,
            || Some(b"header".to_vec()),
            false,
            Default::default(),
            || false,
        ));
        for i in 0..early {
            wire_tx.send(vec![i as u8]).await.unwrap();
        }
        tokio::task::yield_now().await;
        let (session_tx, mut session_rx) = mpsc::unbounded_channel::<SessionWireItem>();
        // Let the pump drain the early packets before the session appears.
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        writers.write().unwrap().insert(PEER.to_string(), session_tx);
        wire_tx.send(vec![10]).await.unwrap();
        wire_tx.send(vec![11]).await.unwrap();
        drop(wire_tx);
        let outcome = pump.await.unwrap();
        assert!(!outcome.peer_session_lost);
        assert_eq!((outcome.sent, outcome.dropped), (2, early));
        let got: Vec<(u32, Vec<u8>)> = std::iter::from_fn(|| session_rx.try_recv().ok().map(mux)).collect();
        assert_eq!(
            got,
            vec![
                (CHANNEL_CALL_AUDIO, b"header".to_vec()),
                (CHANNEL_CALL_AUDIO, vec![10]),
                (CHANNEL_CALL_AUDIO, vec![11]),
            ]
        );
    }

    /// With a session from the start (header already sent by the caller), packets go straight out.
    #[tokio::test]
    async fn media_flows_when_the_session_is_already_up() {
        let (session_tx, mut session_rx) = mpsc::unbounded_channel::<SessionWireItem>();
        let writers: SessionWriters =
            Arc::new(RwLock::new(HashMap::from([(PEER.to_string(), session_tx)])));
        let (wire_tx, wire_rx) = mpsc::channel::<Vec<u8>>(16);
        wire_tx.send(vec![1]).await.unwrap();
        wire_tx.send(vec![2]).await.unwrap();
        drop(wire_tx);
        let outcome = pump_call_media_out(
            wire_rx,
            String::new(),
            writers,
            PEER.to_string(),
            CHANNEL_CALL_VIDEO,
            || None,
            true,
            Default::default(),
            || false,
        )
        .await;
        assert!(!outcome.peer_session_lost);
        assert_eq!((outcome.sent, outcome.dropped), (2, 0));
        assert_eq!(mux(session_rx.try_recv().unwrap()), (CHANNEL_CALL_VIDEO, vec![1]));
        assert_eq!(mux(session_rx.try_recv().unwrap()), (CHANNEL_CALL_VIDEO, vec![2]));
    }

    /// A stopped media session still ends the pump at its next packet.
    #[tokio::test]
    async fn media_pump_ends_when_stopped() {
        let writers: SessionWriters = Arc::new(RwLock::new(HashMap::new()));
        let (wire_tx, wire_rx) = mpsc::channel::<Vec<u8>>(16);
        wire_tx.send(vec![1]).await.unwrap();
        let outcome = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            pump_call_media_out(
                wire_rx,
            String::new(),
                writers,
                PEER.to_string(),
                CHANNEL_CALL_AUDIO,
                || None,
                true,
                Default::default(),
                || true,
            ),
        )
        .await
        .expect("a stopped pump returns without waiting for more packets");
        assert!(!outcome.peer_session_lost);
        assert_eq!((outcome.sent, outcome.dropped), (0, 0));
        drop(wire_tx);
    }

    /// After media has flowed, a short gap (writer replacement) resumes, and the new session
    /// receives the stream header again.
    #[tokio::test]
    async fn media_resumes_when_the_session_returns_inside_the_grace() {
        let (session_tx, mut session_rx) = mpsc::unbounded_channel::<SessionWireItem>();
        let writers: SessionWriters =
            Arc::new(RwLock::new(HashMap::from([(PEER.to_string(), session_tx)])));
        let (wire_tx, wire_rx) = mpsc::channel::<Vec<u8>>(16);
        let pump = tokio::spawn(pump_call_media_out(
            wire_rx,
            String::new(),
            Arc::clone(&writers),
            PEER.to_string(),
            CHANNEL_CALL_AUDIO,
            || Some(b"header".to_vec()),
            true,
            Default::default(),
            || false,
        ));
        wire_tx.send(vec![1]).await.unwrap();
        assert_eq!(mux(session_rx.recv().await.unwrap()), (CHANNEL_CALL_AUDIO, vec![1]));
        writers.write().unwrap().remove(PEER);
        drop(session_rx);
        for i in 0..3u8 {
            wire_tx.send(vec![20 + i]).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let (session_tx, mut session_rx) = mpsc::unbounded_channel::<SessionWireItem>();
        writers.write().unwrap().insert(PEER.to_string(), session_tx);
        wire_tx.send(vec![2]).await.unwrap();
        let got: Vec<(u32, Vec<u8>)> = vec![
            mux(session_rx.recv().await.unwrap()),
            mux(session_rx.recv().await.unwrap()),
        ];
        assert_eq!(
            got,
            vec![
                (CHANNEL_CALL_AUDIO, b"header".to_vec()),
                (CHANNEL_CALL_AUDIO, vec![2]),
            ]
        );
        drop(wire_tx);
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), pump)
            .await
            .expect("pump returns when the wire closes")
            .unwrap();
        assert!(!outcome.peer_session_lost);
        assert_eq!(outcome.sent, 2);
        assert_eq!(outcome.dropped, 3);
    }

    /// The camera was switched while the connection was gone: the repeated header says how it is
    /// now, both ways.
    #[tokio::test]
    async fn a_repeated_video_header_tells_the_present_camera_state() {
        for starts_off in [false, true] {
            let controls = crate::call_video::VideoControls::new();
            controls.set_camera_off(starts_off);
            let header_controls = controls.clone();
            let writers: SessionWriters = Arc::new(RwLock::new(HashMap::new()));
            let (wire_tx, wire_rx) = mpsc::channel::<Vec<u8>>(16);
            let pump = tokio::spawn(pump_call_media_out(
                wire_rx,
                String::new(),
                Arc::clone(&writers),
                PEER.to_string(),
                CHANNEL_CALL_VIDEO,
                move || Some(super::video_stream_header("c", &header_controls)),
                false,
                Default::default(),
                || false,
            ));
            for camera_off in [starts_off, !starts_off] {
                controls.set_camera_off(camera_off);
                let (session_tx, mut session_rx) = mpsc::unbounded_channel::<SessionWireItem>();
                writers.write().unwrap().insert(PEER.to_string(), session_tx);
                wire_tx.send(vec![1]).await.unwrap();
                let (channel, header) = mux(session_rx.recv().await.unwrap());
                assert_eq!(channel, CHANNEL_CALL_VIDEO);
                let header: super::CallStreamHeader = serde_json::from_slice(&header).unwrap();
                assert_eq!(header.receive_only, camera_off);
                assert_eq!(mux(session_rx.recv().await.unwrap()), (CHANNEL_CALL_VIDEO, vec![1]));
                // The connection goes, and one packet finds no way out.
                writers.write().unwrap().remove(PEER);
                drop(session_rx);
                wire_tx.send(vec![2]).await.unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            drop(wire_tx);
            let outcome = pump.await.unwrap();
            assert_eq!((outcome.sent, outcome.dropped), (2, 2));
        }
    }

    /// After media has flowed, a session that stays gone ends the pump without the wire closing.
    #[tokio::test]
    async fn media_pump_ends_when_the_peer_session_stays_gone() {
        let (session_tx, mut session_rx) = mpsc::unbounded_channel::<SessionWireItem>();
        let writers: SessionWriters =
            Arc::new(RwLock::new(HashMap::from([(PEER.to_string(), session_tx)])));
        let (wire_tx, wire_rx) = mpsc::channel::<Vec<u8>>(16);
        let pump = tokio::spawn(pump_call_media_out(
            wire_rx,
            String::new(),
            Arc::clone(&writers),
            PEER.to_string(),
            CHANNEL_CALL_AUDIO,
            || Some(b"header".to_vec()),
            true,
            Default::default(),
            || false,
        ));
        wire_tx.send(vec![1]).await.unwrap();
        assert_eq!(mux(session_rx.recv().await.unwrap()), (CHANNEL_CALL_AUDIO, vec![1]));
        writers.write().unwrap().remove(PEER);
        drop(session_rx);
        for i in 0..CALL_MEDIA_SESSION_LOSS_GRACE {
            wire_tx.send(vec![i as u8]).await.unwrap();
        }
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), pump)
            .await
            .expect("a lost peer session ends the pump without the wire closing")
            .unwrap();
        assert!(outcome.peer_session_lost);
        assert_eq!(outcome.sent, 1);
        assert_eq!(outcome.dropped, CALL_MEDIA_SESSION_LOSS_GRACE);
        drop(wire_tx);
    }

    #[tokio::test(start_paused = true)]
    async fn a_peer_that_was_never_heard_ends_the_call_after_the_answer() {
        use std::time::Duration;
        let limit = Duration::from_secs(15);
        let controls = crate::call_media::MediaControls::new();
        let started = tokio::time::Instant::now();
        let ringing = move || started.elapsed() < Duration::from_secs(40);
        let never_quiet = |silence: Option<Duration>| assert_eq!(silence, None);
        assert!(super::peer_went_quiet(&controls, limit, ringing, never_quiet).await);
        let after_answer = started.elapsed() - Duration::from_secs(40);
        assert!(after_answer >= super::PEER_FIRST_LIMIT - Duration::from_secs(1));
        assert!(after_answer <= super::PEER_FIRST_LIMIT + Duration::from_secs(1));
    }

    #[tokio::test]
    async fn silent_peer_is_noticed_only_after_it_was_heard() {
        use std::sync::atomic::Ordering::Relaxed;
        use std::time::Duration;
        let limit = Duration::from_millis(1_200);
        let controls = crate::call_media::MediaControls::new();
        let wait = tokio::time::timeout(limit * 2, super::peer_went_quiet(&controls, limit, || true, |_| {}));
        assert!(wait.await.is_err(), "ringing, nothing heard yet");

        let talking = controls.clone();
        let talk = tokio::spawn(async move {
            for _ in 0..20 {
                talking.frames_received.fetch_add(1, Relaxed);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        let started = std::time::Instant::now();
        assert!(super::peer_went_quiet(&controls, limit, || false, |_| {}).await);
        assert!(started.elapsed() >= Duration::from_millis(2_900));
        talk.await.unwrap();

        controls.request_stop();
        assert!(!super::peer_went_quiet(&controls, limit, || false, |_| {}).await);
    }
}

#[cfg(test)]
mod stream_header_tests {
    use super::*;

    #[test]
    fn a_header_without_receive_only_still_reads_as_a_sending_side() {
        let old: CallStreamHeader = serde_json::from_str(r#"{"call_id":"c"}"#).unwrap();
        assert!(!old.receive_only);
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"call_id":"c"}"#);
        let watching = CallStreamHeader { receive_only: true, ..old };
        let sent = serde_json::to_string(&watching).unwrap();
        assert!(serde_json::from_str::<CallStreamHeader>(&sent).unwrap().receive_only);
    }
}
