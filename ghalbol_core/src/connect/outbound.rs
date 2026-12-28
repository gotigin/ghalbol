//! Process outbound commands for the connect worker.

use std::sync::Arc;

use super::bridge_ws::{NOT_THERE, bridge_request_for_call, connect_bridge_session, near_for};
use super::chat_room_session::begin_chat_room_session;
use super::frames::{
    build_pending_outbound_frame, fetch_attachment_for_peer, send_availability_status_to_peer,
    send_frame_to_peer, start_call_media_for_peer, start_call_video_for_peer,
};
use super::outbox_acks::{
    flush_pending_call_signals, handle_run_read_ack_catchup, handle_send_ack_cmd,
};
use super::peer_session::{PeerSessionRegistry, dial_peer_tcp, prune_closed_writers, writer_open_for_peer};
use super::prelude::*;
use super::session::{SessionState, chrono_now_ms};
use super::types::{
    GossipChatEvent, OutboundCmd, PendingCallSignal, PendingOutbound, SessionPeer,
    session_peer_from_identity_wire,
};
use super::ui_session::{emit_call_media, on_local_call_signal_sent};
use super::worker::{ConnectWorkerState, DIAL_ADDR_ATTEMPT_WAIT_ITERS};

pub(crate) async fn process_outbound_cmds(
    worker: Arc<ConnectWorkerState>,
    events_tx: &Option<std::sync::mpsc::Sender<GossipChatEvent>>,
    outbound_rx: &std::sync::mpsc::Receiver<OutboundCmd>,
    max: usize,
) {
    for _ in 0..max {
        let Ok(cmd) = outbound_rx.try_recv() else {
            break;
        };
        process_one(Arc::clone(&worker), events_tx, cmd).await;
    }
}

async fn process_one(
    worker: Arc<ConnectWorkerState>,
    events_tx: &Option<std::sync::mpsc::Sender<GossipChatEvent>>,
    cmd: OutboundCmd,
) {
    let session = Arc::clone(&worker.session);
    let writers = Arc::clone(&worker.registry.writers);
    match cmd {
        OutboundCmd::RegisterDmPeer { public_key_hex } => {
            session.register_dm_peer_key(&public_key_hex);
        }
        OutboundCmd::SetForegroundPeer {
            identity_wire,
            generation,
        } => {
            if !super::ui_session::foreground_peer_cmd_apply(generation) {
                return;
            }
            let peer = identity_wire
                .as_deref()
                .and_then(|w| session_peer_from_identity_wire(w).ok());
            if let Some(ref p) = peer {
                begin_chat_room_session(session.as_ref(), p);
            }
            session.set_foreground_peer(peer.clone());
            if let Some(ref pk) = peer {
                crate::coord_runtime::note_peer_lookup_intent(pk);
            }
        }
        OutboundCmd::RunReadAckCatchup { identity_wire } => {
            handle_run_read_ack_catchup(Arc::clone(&session), writers, identity_wire).await;
        }
        OutboundCmd::SendText {
            recipient_public_key_hex,
            text,
            message_id,
            created_at_ms,
            done,
        } => {
            let Ok(peer) = session_peer_from_identity_wire(&recipient_public_key_hex) else {
                let _ = done.map(|tx| tx.send(Err("invalid recipient".into())));
                return;
            };
            session.register_dm_peer_key(&recipient_public_key_hex);
            let now = chrono_now_ms();
            let pending = PendingOutbound {
                message_id: message_id.clone(),
                peer: peer.clone(),
                recipient_public_key_hex: recipient_public_key_hex.clone(),
                text: text.clone(),
                msg_kind: "text".to_string(),
                attachment_offer: None,
                voice_opus: None,
                duration_ms: None,
                created_at_ms,
                last_send_ms: 0,
                first_on_wire_ms: 0,
                on_wire: false,
            };
            session.track_outbound(pending.clone());
            if writer_open_for_peer(&writers, &peer) {
                match build_pending_outbound_frame(session.as_ref(), &pending) {
                    Ok(frame) => {
                        if send_frame_to_peer(&peer, frame, &writers).await.is_ok() {
                            session.mark_outbox_sent(&message_id, now);
                            if let Some(tx) = events_tx {
                                let _ = tx.send(GossipChatEvent::OutboundSent {
                                    message_id: message_id.clone(),
                                });
                            }
                            let _ = done.map(|tx| tx.send(Ok(())));
                            return;
                        }
                    }
                    Err(e) => {
                        native_log::debug("outbound", format!("send_text deferred: {e}"));
                    }
                }
            }
            let _ = done.map(|tx| tx.send(Err("peer stream not ready".into())));
        }
        OutboundCmd::SendVoice {
            recipient_public_key_hex,
            message_id,
            created_at_ms,
            duration_ms,
            opus_blob,
            done,
        } => {
            let Ok(peer) = session_peer_from_identity_wire(&recipient_public_key_hex) else {
                let _ = done.map(|tx| tx.send(Err("invalid recipient".into())));
                return;
            };
            session.register_dm_peer_key(&recipient_public_key_hex);
            let now = chrono_now_ms();
            let pending = PendingOutbound {
                message_id: message_id.clone(),
                peer: peer.clone(),
                recipient_public_key_hex: recipient_public_key_hex.clone(),
                text: crate::voice_msg_v1::voice_preview(duration_ms),
                msg_kind: "voice".to_string(),
                attachment_offer: None,
                voice_opus: Some(opus_blob),
                duration_ms: Some(duration_ms),
                created_at_ms,
                last_send_ms: 0,
                first_on_wire_ms: 0,
                on_wire: false,
            };
            session.track_outbound(pending.clone());
            if writer_open_for_peer(&writers, &peer) {
                match build_pending_outbound_frame(session.as_ref(), &pending) {
                    Ok(frame) => {
                        if send_frame_to_peer(&peer, frame, &writers).await.is_ok() {
                            session.mark_outbox_sent(&message_id, now);
                            if let Some(tx) = events_tx {
                                let _ = tx.send(GossipChatEvent::OutboundSent {
                                    message_id: message_id.clone(),
                                });
                            }
                            let _ = done.map(|tx| tx.send(Ok(())));
                            return;
                        }
                    }
                    Err(e) => {
                        native_log::debug("outbound", format!("send_voice deferred: {e}"));
                    }
                }
            }
            let _ = done.map(|tx| tx.send(Err("peer stream not ready".into())));
        }
        OutboundCmd::SendAttachmentOffer {
            recipient_public_key_hex,
            message_id,
            created_at_ms,
            preview_text,
            offer_json,
            done,
        } => {
            let Ok(peer) = session_peer_from_identity_wire(&recipient_public_key_hex) else {
                let _ = done.map(|tx| tx.send(Err("invalid recipient".into())));
                return;
            };
            session.register_dm_peer_key(&recipient_public_key_hex);
            let now = chrono_now_ms();
            let pending = PendingOutbound {
                message_id: message_id.clone(),
                peer: peer.clone(),
                recipient_public_key_hex: recipient_public_key_hex.clone(),
                text: preview_text,
                msg_kind: "attachment_offer".to_string(),
                attachment_offer: Some(offer_json),
                voice_opus: None,
                duration_ms: None,
                created_at_ms,
                last_send_ms: 0,
                first_on_wire_ms: 0,
                on_wire: false,
            };
            session.track_outbound(pending.clone());
            if writer_open_for_peer(&writers, &peer) {
                match build_pending_outbound_frame(session.as_ref(), &pending) {
                    Ok(frame) => {
                        if send_frame_to_peer(&peer, frame, &writers).await.is_ok() {
                            session.mark_outbox_sent(&message_id, now);
                            if let Some(tx) = events_tx {
                                let _ = tx.send(GossipChatEvent::OutboundSent {
                                    message_id: message_id.clone(),
                                });
                            }
                            let _ = done.map(|tx| tx.send(Ok(())));
                            return;
                        }
                    }
                    Err(e) => {
                        native_log::debug("outbound", format!("send_attachment deferred: {e}"));
                    }
                }
            }
            let _ = done.map(|tx| tx.send(Err("peer stream not ready".into())));
        }
        OutboundCmd::SendAvailabilityStatus {
            recipient_public_key_hex,
            status,
            updated_at_ms,
        } => {
            let Ok(peer) = session_peer_from_identity_wire(&recipient_public_key_hex) else {
                native_log::warn("outbound", "availability_status dropped: invalid recipient");
                return;
            };
            session.register_dm_peer_key(&recipient_public_key_hex);
            if !writer_open_for_peer(&writers, &peer) {
                native_log::debug(
                    "outbound",
                    format!("availability_status deferred: no writer {peer}"),
                );
                return;
            }
            if let Err(e) = send_availability_status_to_peer(
                session.as_ref(),
                &writers,
                &peer,
                status.as_deref(),
                updated_at_ms,
            )
            .await
            {
                native_log::debug("outbound", format!("availability_status send failed: {e}"));
            }
        }
        OutboundCmd::FetchAttachment {
            peer_public_key_hex,
            offer_id,
            save_path,
            done,
        } => {
            let Ok(peer) = session_peer_from_identity_wire(&peer_public_key_hex) else {
                let _ = done.send(Err("invalid peer".into()));
                return;
            };
            if let Err(e) = fetch_attachment_for_peer(
                Arc::clone(&session),
                Arc::clone(&writers),
                peer,
                offer_id,
                save_path,
                done,
            )
            .await
            {
                native_log::warn("attach", format!("fetch_attachment failed: {e}"));
            }
        }
        OutboundCmd::CancelAttachment { blob_id } => {
            let _ = crate::attach_v1::cancel_serve(&blob_id);
        }
        OutboundCmd::SendAck {
            recipient_public_key_hex,
            ref_id,
            ack_kind,
        } => {
            handle_send_ack_cmd(
                Arc::clone(&session),
                writers,
                recipient_public_key_hex,
                ref_id,
                ack_kind,
            )
            .await;
        }
        OutboundCmd::SendCallSignal {
            recipient_public_key_hex,
            call_id,
            signal_kind,
            payload,
            signal_id,
        } => {
            let Ok(peer) = session_peer_from_identity_wire(&recipient_public_key_hex) else {
                native_log::warn(
                    "call",
                    format!("call signal dropped — bad peer wire call_id={call_id}"),
                );
                return;
            };
            let recipient_hex = recipient_public_key_hex.clone();
            let invite_video = call_state::invite_payload_wants_video(&payload);
            if let Err(e) =
                call_state::apply_outbound_ex(&recipient_hex, &call_id, signal_kind, invite_video)
            {
                native_log::warn("call", format!("outbound signal rejected: {e}"));
                return;
            }
            on_local_call_signal_sent(&call_id, signal_kind);
            session.enqueue_pending_call_signal(PendingCallSignal {
                call_id: call_id.clone(),
                signal_id,
                signal_kind,
                payload,
                peer: peer.clone(),
                recipient_public_key_hex,
                created_at_ms: chrono_now_ms(),
            });
            prune_closed_writers(&writers);
            let lan_up = writer_open_for_peer(&writers, &peer);
            native_log::info(
                "call",
                format!(
                    "call signal enqueue kind={} call_id={call_id} peer={} lan_writer={lan_up}",
                    signal_kind.wire_name(),
                    &peer[..peer.len().min(16)],
                ),
            );
            // `CallSignalSent` only after a real wire write (LAN flush or post-bridge ready).
            if lan_up {
                flush_pending_call_signals(
                    Arc::clone(&session),
                    Arc::clone(&writers),
                    vec![peer.clone()],
                    events_tx.clone(),
                )
                .await;
            }
            // Docs (GHALBOL_CONNECT_V1): WAN call bridge when no live LAN writer.
            let need_bridge = !lan_up
                && matches!(
                    signal_kind,
                    crate::call_sig_v1::CallSigKind::Invite
                        | crate::call_sig_v1::CallSigKind::Accept
                        | crate::call_sig_v1::CallSigKind::Hangup
                        | crate::call_sig_v1::CallSigKind::Reject
                        | crate::call_sig_v1::CallSigKind::VideoOn
                        | crate::call_sig_v1::CallSigKind::VideoOff
                        | crate::call_sig_v1::CallSigKind::KeyRequest
                );
            if need_bridge {
                if !crate::coord_runtime::coord_is_configured() {
                    native_log::warn(
                        "call",
                        format!(
                            "call signal queued but no LAN session and coord not configured call_id={call_id}"
                        ),
                    );
                } else {
                    let reg = Arc::clone(&worker.registry);
                    let sess = Arc::clone(&session);
                    let id = worker.identity.clone();
                    let ev = worker.events_tx.clone();
                    let pw = peer.clone();
                    let peer_hex = recipient_hex.clone();
                    let cid = call_id.clone();
                    native_log::info(
                        "connect",
                        format!("wan call path: public TCP dial then bridge call_id={cid}"),
                    );
                    tokio::spawn(open_wan_session(reg, sess, id, ev, pw, peer_hex, cid));
                }
            }
        }
        OutboundCmd::CallMediaStart {
            call_id,
            peer_public_key_hex,
        } => {
            if let Err(e) = start_call_media_for_peer(
                Arc::clone(&session),
                writers,
                call_id.clone(),
                peer_public_key_hex,
                events_tx.clone(),
            )
            .await
            {
                native_log::warn("call_media", format!("start failed call_id={call_id}: {e}"));
            }
        }
        OutboundCmd::CallMediaStop { call_id } => {
            let stopped = session.call_media_stop(&call_id);
            if stopped {
                if let Some(pk) = crate::p2p::call_active::snapshot().map(|s| s.peer_public_key_hex)
                {
                    emit_call_media(events_tx, &call_id, &pk, "voice_stopped", None);
                }
            }
        }
        OutboundCmd::CallMediaSetMicMuted { call_id, muted } => {
            session.call_media_set_mic_muted(&call_id, muted);
        }
        OutboundCmd::CallMediaSetSpeaker {
            call_id,
            speaker_on,
        } => {
            #[cfg(not(target_os = "android"))]
            let _ = crate::call_media::set_speakerphone(speaker_on);
            #[cfg(target_os = "android")]
            let _ = crate::call_media::set_speakerphone(speaker_on);
            let _ = call_id;
        }
        OutboundCmd::CallVideoStart {
            call_id,
            peer_public_key_hex,
            camera_enabled,
        } => {
            if let Err(e) = start_call_video_for_peer(
                Arc::clone(&session),
                writers,
                call_id.clone(),
                peer_public_key_hex,
                camera_enabled,
                events_tx.clone(),
            )
            .await
            {
                native_log::warn("call_video", format!("start failed call_id={call_id}: {e}"));
            }
        }
        OutboundCmd::CallVideoStop { call_id } => {
            session.call_video_stop(&call_id);
            let peer_pk = crate::p2p::call_active::snapshot().map(|s| s.peer_public_key_hex);
            crate::p2p::call_active::on_video_stop(&call_id);
            if let Some(pk) = peer_pk {
                let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
                    "recipient_public_key_hex": pk,
                    "call_id": call_id,
                    "signal": "video_off",
                    "payload": {},
                }));
                emit_call_media(events_tx, &call_id, &pk, "video_stopped", None);
            }
        }
        OutboundCmd::CallVideoSetCameraEnabled { call_id, enabled } => {
            let peer_pk = crate::p2p::call_active::peer_of(&call_id);
            if enabled {
                // The video session is gone when both cameras were off, so this may have to
                // open a new one, but never for a call that has ended meanwhile. The start also
                // sends `video_on`.
                let Some(pk) = peer_pk else {
                    return;
                };
                if let Err(e) = start_call_video_for_peer(
                    Arc::clone(&session),
                    writers,
                    call_id.clone(),
                    pk,
                    true,
                    events_tx.clone(),
                )
                .await
                {
                    native_log::warn(
                        "call_video",
                        format!("camera on failed call_id={call_id}: {e}"),
                    );
                }
            } else {
                let switch = session.call_video_switch.lock().unwrap_or_else(|e| e.into_inner());
                session.call_video_set_camera_off(&call_id, true);
                crate::p2p::call_active::set_camera_on(&call_id, false);
                drop(switch);
                if let Some(pk) = peer_pk {
                    let _ = crate::p2p_runtime::p2p_call_signal(&serde_json::json!({
                        "recipient_public_key_hex": pk,
                        "call_id": call_id,
                        "signal": "video_off",
                        "payload": {},
                    }));
                }
            }
        }
    }
}

static NETWORK_CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();
static NETWORK_CHANGES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// This device is on another network now.
pub(crate) fn note_network_change() {
    NETWORK_CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    NETWORK_CHANGED.notify_waiters();
}

/// How often this device has changed networks since the app started.
pub(crate) fn network_changes() -> u32 {
    NETWORK_CHANGES.load(std::sync::atomic::Ordering::Relaxed)
}

/// How long a bridge that was coming up when the network changed may still take.
const AFTER_NETWORK_CHANGE: std::time::Duration = std::time::Duration::from_millis(1500);

/// Reach the peer of a call over the internet: public TCP first, then the coord bridge.
/// Returns when a session is up or nothing worked, and at once while another task already opens
/// one: what waits for the peer goes out on that.
pub(crate) async fn open_wan_session(
    reg: Arc<PeerSessionRegistry>,
    sess: Arc<SessionState>,
    id: crate::DecryptedIdentity,
    ev: std::sync::mpsc::Sender<GossipChatEvent>,
    pw: SessionPeer,
    peer_hex: String,
    cid: String,
) {
    let Some(_opening) = sess.begin_wan_opening(&pw) else {
        native_log::info("connect", format!("already connecting, call_id={cid} waits for it"));
        return;
    };
    // Call intent beats 404 backoff (TRANSPORT.md scale invariant).
    crate::coord_runtime::clear_coord_lookup_backoff_for_pk(&peer_hex);

    // A running call wants its bridge back at once, and apps don't register addresses any more.
    let running = crate::p2p::call_active::peer_of(&cid).is_some();
    if !running && sess.may_show_address_to(&pw) {
        dial_published_addrs(&reg, &sess, &id, &ev, &pw, &peer_hex).await;
    }

    if writer_open_for_peer(&reg.writers, &pw) {
        flush_pending_call_signals(
            Arc::clone(&sess),
            Arc::clone(&reg.writers),
            vec![pw.clone()],
            Some(ev.clone()),
        )
        .await;
        native_log::info(
            "connect",
            format!("wan public TCP up for call_id={cid}; skip bridge"),
        );
        return;
    }

    native_log::info(
        "bridge",
        format!("wan call bridge requesting call_id={cid}"),
    );
    let connect = async {
        let open = async |near| {
            let (peer_hex, cid) = (peer_hex.clone(), cid.clone());
            let bridge = tokio::task::spawn_blocking(move || bridge_request_for_call(&peer_hex, &cid))
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
                .map_err(|e| format!("request: {e}"))?;
            let (reg, sess) = (Arc::clone(&reg), Arc::clone(&sess));
            // caller = Noise initiator
            connect_bridge_session(reg, sess, id.clone(), ev.clone(), pw.clone(), bridge, true, near).await
        };
        // A running call wants its session back at once, without looking for the best server.
        let near = if running { None } else { near_for(&sess, &pw) };
        match open(near).await {
            Err(e) if e == NOT_THERE && !writer_open_for_peer(&reg.writers, &pw) => open(None).await,
            done => done,
        }
    };
    // One that began on the network from before would only fail after seconds.
    let stuck = async {
        NETWORK_CHANGED.notified().await;
        tokio::time::sleep(AFTER_NETWORK_CHANGE).await;
    };
    tokio::select! {
        done = connect => if let Err(e) = done {
            native_log::warn("bridge", format!("wan call bridge failed: {e}"));
        },
        () = stuck => {
            native_log::info("bridge", "wan call bridge given up, the network changed".to_string());
            super::notify::notify_relay_refresh();
        }
    }
}

/// Dial the public TCP addresses the peer registered, if any.
async fn dial_published_addrs(
    reg: &Arc<PeerSessionRegistry>,
    sess: &Arc<SessionState>,
    id: &crate::DecryptedIdentity,
    ev: &std::sync::mpsc::Sender<GossipChatEvent>,
    pw: &SessionPeer,
    peer_hex: &str,
) {
    match crate::coord_runtime::lookup_dial_addrs_for_public_key_async(
        peer_hex,
    )
    .await
    {
        Ok(addrs) if !addrs.is_empty() => {
            for addr in addrs.into_iter().take(3) {
                prune_closed_writers(&reg.writers);
                if writer_open_for_peer(&reg.writers, pw) {
                    break;
                }
                native_log::info(
                    "connect",
                    format!(
                        "wan public TCP dial {}:{} peer={}",
                        addr.host,
                        addr.port,
                        &pw[..pw.len().min(16)]
                    ),
                );
                let reg_d = Arc::clone(reg);
                let sess_d = Arc::clone(sess);
                let id_d = id.clone();
                let ev_d = ev.clone();
                let pw_d = pw.clone();
                tokio::spawn(dial_peer_tcp(
                    reg_d,
                    sess_d,
                    id_d,
                    ev_d,
                    pw_d,
                    addr.host,
                    addr.port,
                    false,
                ));
                for _ in 0..DIAL_ADDR_ATTEMPT_WAIT_ITERS {
                    if writer_open_for_peer(&reg.writers, pw) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100))
                        .await;
                }
                if writer_open_for_peer(&reg.writers, pw) {
                    break;
                }
            }
        }
        Ok(_) => {
            native_log::debug(
                "connect",
                "coord lookup ok but no dialable public TCP; bridge next",
            );
        }
        Err(e) => {
            native_log::debug(
                "connect",
                format!("coord public TCP lookup: {e}; bridge next"),
            );
        }
    }
}

#[cfg(test)]
mod camera_tests {
    use super::*;

    const PK: &str = "03b5b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";

    #[tokio::test]
    async fn camera_on_for_an_ended_call_opens_nothing() {
        let _lock = crate::call_state::lock_call_state_tests();
        let (_ks, identity) = crate::create_keystore_v1("pw", None).unwrap();
        let session = Arc::new(SessionState::new(identity.clone(), &[], None).unwrap());
        session.register_dm_peer_key(PK);
        assert!(session.resolve_send_peer(PK).is_some());
        let worker = Arc::new(ConnectWorkerState {
            registry: Arc::new(PeerSessionRegistry::new(identity.identity_wire())),
            session: Arc::clone(&session),
            identity,
            events_tx: std::sync::mpsc::channel().0,
        });
        crate::p2p::call_active::on_voice_start("next-call", PK);

        let camera_on = OutboundCmd::CallVideoSetCameraEnabled {
            call_id: "ended-call".into(),
            enabled: true,
        };
        process_one(worker, &None, camera_on).await;

        let active = crate::p2p::call_active::take_if_call("next-call");
        assert!(!session.call_video_active("ended-call"));
        assert!(active.is_some_and(|c| !c.camera_on), "the next call keeps its camera off");
    }

    /// Answering a video call turns our camera on, while the caller's first pictures open the same
    /// video session with the camera off. Both come at the same moment, in either order.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_camera_starts_whoever_comes_first() {
        let _lock = crate::call_state::lock_call_state_tests();
        let (_ks, identity) = crate::create_keystore_v1("pw", None).unwrap();
        let session = Arc::new(SessionState::new(identity, &[], None).unwrap());
        session.register_dm_peer_key(PK);
        for round in 0..40 {
            let call_id = format!("call-{round}");
            crate::p2p::call_active::on_voice_start(&call_id, PK);
            let ready = Arc::new(tokio::sync::Barrier::new(2));
            let start = |camera| {
                let (session, call_id) = (Arc::clone(&session), call_id.clone());
                let ready = Arc::clone(&ready);
                tokio::spawn(async move {
                    ready.wait().await;
                    let writers = Default::default();
                    start_call_video_for_peer(session, writers, call_id, PK.into(), camera, None).await
                })
            };
            let (answer, pictures) = (start(true), start(false));
            answer.await.unwrap().unwrap();
            pictures.await.unwrap().unwrap();
            let shown = crate::p2p::call_active::take_if_call(&call_id).is_some_and(|c| c.camera_on);
            let runs = !session.call_video_camera_is_off(&call_id);
            session.call_video_stop(&call_id);
            assert!(shown && runs, "round {round}: shown as on: {shown}, runs: {runs}");
        }
    }
}
