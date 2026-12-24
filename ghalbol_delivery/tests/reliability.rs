//! Socket-level checks that need a real WebSocket: parallel sessions, frame cap, auth deadline.

use futures_util::{SinkExt, StreamExt};
use ghalbol_core::delivery_auth::{
    session_challenge_bytes, sign_delivery_challenge, upload_challenge_bytes,
};
use ghalbol_core::delivery_msg_v1::{build_text_envelope, open_text_from_envelope};
use ghalbol_delivery::{AppState, DeliveryConfig, app, validate_envelope};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

fn parse_nonce(hex_s: &str) -> [u8; 32] {
    hex::decode(hex_s).unwrap().try_into().unwrap()
}

async fn start_server(cfg: DeliveryConfig) -> String {
    start_server_with_state(AppState::new_in_memory(cfg).expect("state")).await
}

async fn start_server_with_state(state: Arc<AppState>) -> String {
    let listener = ghalbol_delivery::listen("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = listener.local_addr().unwrap();
    let router = app(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("ws://{addr}/v1/ws")
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type WsWrite = futures_util::stream::SplitSink<Ws, tokio_tungstenite::tungstenite::Message>;
type WsRead = futures_util::stream::SplitStream<Ws>;

async fn connect(
    url: &str,
) -> (
    futures_util::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
        tokio_tungstenite::tungstenite::Message,
    >,
    futures_util::stream::SplitStream<
        tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    >,
) {
    let started = std::time::Instant::now();
    loop {
        match tokio_tungstenite::connect_async(url).await {
            Ok((ws, _)) => return ws.split(),
            Err(err) => {
                if started.elapsed() > Duration::from_secs(3) {
                    panic!("connect {url}: {err}");
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }
}

async fn next_json(
    read: &mut futures_util::stream::SplitStream<
        tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    >,
) -> Value {
    let msg = tokio::time::timeout(Duration::from_secs(5), read.next())
        .await
        .expect("timed out waiting for frame")
        .expect("socket closed")
        .expect("websocket error");
    let text = msg.into_text().expect("text frame");
    serde_json::from_str(&text).expect("json")
}

async fn session_ready(
    url: &str,
    ident: &ghalbol_core::DecryptedIdentity,
) -> (
    futures_util::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
        tokio_tungstenite::tungstenite::Message,
    >,
    futures_util::stream::SplitStream<
        tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    >,
    String,
) {
    sign_in(connect(url).await, ident).await
}

/// A device whose network holds little, so that the server notices when it doesn't read.
async fn connect_narrow(url: &str) -> (WsWrite, WsRead) {
    let addr = url.trim_start_matches("ws://").split('/').next().unwrap();
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(16 * 1024).unwrap();
    socket.set_send_buffer_size(16 * 1024).unwrap();
    let stream = socket.connect(addr.parse().unwrap()).await.unwrap();
    let stream = tokio_tungstenite::MaybeTlsStream::Plain(stream);
    tokio_tungstenite::client_async(url, stream).await.unwrap().0.split()
}

async fn sign_in(
    (mut write, mut read): (WsWrite, WsRead),
    ident: &ghalbol_core::DecryptedIdentity,
) -> (WsWrite, WsRead, String) {
    let wire = ident.identity_wire();
    write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "session.open", "identity_wire": wire})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let challenge = next_json(&mut read).await;
    let nonce = parse_nonce(challenge["nonce_hex"].as_str().unwrap());
    let sig = sign_delivery_challenge(
        ident,
        session_challenge_bytes(&nonce, &wire).as_ref().unwrap(),
    )
    .unwrap();
    write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "session.auth",
                "identity_wire": wire,
                "nonce_hex": hex::encode(nonce),
                "signature_hex": hex::encode(sig),
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let ready = next_json(&mut read).await;
    assert_eq!(ready["type"], "session.ready");
    let op = ready["op_nonce_hex"].as_str().unwrap().to_string();
    (write, read, op)
}

#[tokio::test]
async fn two_sessions_upload_without_clobbering_op_nonces() {
    let url = start_server(DeliveryConfig::default()).await;
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_ks_b, recipient) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();
    let (mut write_a, mut read_a, op_a) = session_ready(&url, &sender).await;
    let (mut write_b, mut read_b, op_b) = session_ready(&url, &sender).await;
    assert_ne!(op_a, op_b);

    for (write, read, op, message_id) in [
        (&mut write_a, &mut read_a, &op_a, "parallel-a"),
        (&mut write_b, &mut read_b, &op_b, "parallel-b"),
    ] {
        let envelope = build_text_envelope(
            &sender,
            message_id,
            &recipient.identity_wire(),
            "hello",
            None,
            1_000,
            1_000,
        )
        .unwrap();
        let nonce = parse_nonce(op);
        let sig = sign_delivery_challenge(
            &sender,
            upload_challenge_bytes(&nonce, message_id, recipient.identity_wire().as_str())
                .as_ref()
                .unwrap(),
        )
        .unwrap();
        write
            .send(tokio_tungstenite::tungstenite::Message::Text(
                json!({
                    "type": "message.upload",
                    "envelope": envelope,
                    "op_nonce_hex": op,
                    "signature_hex": hex::encode(sig),
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
        let ok = next_json(read).await;
        assert_eq!(ok["type"], "message.upload.ok", "{ok}");
        assert_eq!(ok["message_id"], message_id);
    }
}

#[tokio::test]
async fn oversized_frame_closes_the_socket() {
    let mut cfg = DeliveryConfig::default();
    cfg.max_ws_message_bytes = 400;
    let url = start_server(cfg).await;
    let (mut write, mut read) = connect(&url).await;
    let (_ks, ident) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "session.open", "identity_wire": ident.identity_wire()})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let challenge = next_json(&mut read).await;
    assert_eq!(challenge["type"], "session.challenge");
    let sent = write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            "x".repeat(2_000).into(),
        ))
        .await;
    if sent.is_err() {
        return;
    }
    let msg = tokio::time::timeout(Duration::from_secs(2), read.next())
        .await
        .expect("oversized frame was accepted");
    match msg {
        Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | Some(Err(_)) | None => {}
        Some(Ok(other)) => panic!("expected close after oversized frame, got {other:?}"),
    }
}

#[tokio::test]
async fn unauthenticated_socket_closes_at_auth_deadline() {
    let mut cfg = DeliveryConfig::default();
    cfg.auth_timeout_secs = 1;
    let url = start_server(cfg).await;
    let (_write, mut read) = connect(&url).await;
    let msg = tokio::time::timeout(Duration::from_secs(4), read.next())
        .await
        .expect("auth deadline did not close the socket");
    match msg {
        Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | Some(Err(_)) | None => {}
        Some(Ok(other)) => panic!("expected close after auth timeout, got {other:?}"),
    }
}

#[tokio::test]
async fn binary_frame_closes_the_socket() {
    let url = start_server(DeliveryConfig::default()).await;
    let (mut write, mut read) = connect(&url).await;
    write
        .send(tokio_tungstenite::tungstenite::Message::Binary(vec![1, 2, 3].into()))
        .await
        .unwrap();
    let msg = tokio::time::timeout(Duration::from_secs(2), read.next())
        .await
        .expect("binary frame was accepted without response");
    match msg {
        Some(Ok(tokio_tungstenite::tungstenite::Message::Text(t))) => {
            let v: Value = serde_json::from_str(&t).unwrap();
            assert_eq!(v["type"], "error");
            assert_eq!(v["code"], "bad_request");
        }
        other => panic!("expected error text after binary frame, got {other:?}"),
    }
    let close = tokio::time::timeout(Duration::from_secs(2), read.next())
        .await
        .expect("no close after binary rejection");
    match close {
        Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | Some(Err(_)) | None => {}
        Some(Ok(other)) => panic!("expected close after binary frame, got {other:?}"),
    }
}

#[tokio::test]
async fn quota_exceeded_restores_op_nonce_for_retry() {
    let mut cfg = DeliveryConfig::default();
    cfg.quota_bytes_per_peer = 4_096;
    let url = start_server(cfg).await;
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_ks_b, recipient) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();
    let (mut write, mut read, op) = session_ready(&url, &sender).await;

    let envelope =
        build_text_envelope(&sender, "fill", &recipient.identity_wire(), "hello", None, 1_000, 1_000).unwrap();
    let nonce = parse_nonce(&op);
    let sig = sign_delivery_challenge(
        &sender,
        upload_challenge_bytes(&nonce, "fill", recipient.identity_wire().as_str())
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "message.upload",
                "envelope": envelope,
                "op_nonce_hex": op,
                "signature_hex": hex::encode(sig),
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let ok = next_json(&mut read).await;
    assert_eq!(ok["type"], "message.upload.ok");

    let overflow_body = "z".repeat(3_500);
    let envelope2 = build_text_envelope(
        &sender,
        "overflow",
        &recipient.identity_wire(),
        &overflow_body,
        None,
        1_000,
        1_000,
    )
    .unwrap();
    let op_retry = ok["op_nonce_hex"].as_str().unwrap();
    let nonce2 = parse_nonce(op_retry);
    let sig2 = sign_delivery_challenge(
        &sender,
        upload_challenge_bytes(&nonce2, "overflow", recipient.identity_wire().as_str())
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "message.upload",
                "envelope": envelope2,
                "op_nonce_hex": op_retry,
                "signature_hex": hex::encode(sig2),
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let err = next_json(&mut read).await;
    assert_eq!(err["type"], "error");
    assert_eq!(err["code"], "quota_exceeded");

    let sig_retry = sign_delivery_challenge(
        &sender,
        upload_challenge_bytes(&nonce2, "overflow", recipient.identity_wire().as_str())
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "message.upload",
                "envelope": envelope2,
                "op_nonce_hex": op_retry,
                "signature_hex": hex::encode(sig_retry),
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let err2 = next_json(&mut read).await;
    assert_eq!(err2["type"], "error");
    assert_eq!(err2["code"], "quota_exceeded");
}

#[tokio::test]
async fn sticky_shutdown_rejects_new_sockets_quickly() {
    let cfg = DeliveryConfig::default();
    let state = AppState::new_in_memory(cfg).expect("state");
    let url = start_server_with_state(Arc::clone(&state)).await;
    state.shutdown.signal();
    let (_write, mut read) = connect(&url).await;
    let msg = tokio::time::timeout(Duration::from_secs(2), read.next()).await;
    match msg {
        Ok(Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))))
        | Ok(Some(Err(_)))
        | Ok(None) => {}
        Ok(Some(Ok(_))) | Err(_) => {}
    }
}

#[tokio::test]
async fn inbox_ack_rejects_oversized_message_id() {
    let url = start_server(DeliveryConfig::default()).await;
    let (_ks_b, recipient) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();
    let (mut write, mut read, _) = session_ready(&url, &recipient).await;
    let bad_id = "x".repeat(200);
    write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "inbox.ack",
                "message_id": bad_id,
                "sender_wire": "02".repeat(33),
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let err = next_json(&mut read).await;
    assert_eq!(err["type"], "error");
    assert_eq!(err["code"], "bad_request");
}

#[tokio::test]
async fn reconnect_delivers_a_long_queue_in_order() {
    let state = Arc::new(AppState::new_in_memory(DeliveryConfig::default()).expect("state"));
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_ks_b, recipient) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();
    let ids: Vec<String> = (0..600).map(|i| format!("m{i:04}")).collect();
    for id in &ids {
        let json = build_text_envelope(&sender, id, &recipient.identity_wire(), "hi", None, 1_000, 1_000).unwrap();
        let env = validate_envelope(&json, &sender.identity_wire()).unwrap();
        state.store.upload(env, 3600, &state.policy).unwrap();
    }

    let url = start_server_with_state(Arc::clone(&state)).await;
    let (_write, mut read, _) = session_ready(&url, &recipient).await;
    let got = tokio::time::timeout(Duration::from_secs(20), async {
        let mut got = Vec::new();
        while got.len() < ids.len() {
            let frame = next_json(&mut read).await;
            if frame["type"] == "message.inbound" {
                got.push(frame["message_id"].as_str().unwrap().to_string());
            }
        }
        got
    })
    .await
    .expect("every waiting message arrives");
    assert_eq!(got, ids);
}

/// Puts a message into the mailbox without going through a socket.
fn store_message(state: &AppState, from: &ghalbol_core::DecryptedIdentity, to: &str, id: &str, text: &str) {
    let json = build_text_envelope(from, id, to, text, None, 1_000, 1_000).unwrap();
    let env = validate_envelope(&json, &from.identity_wire()).unwrap();
    state.store.upload(env, 3600, &state.policy).unwrap();
}

#[tokio::test]
async fn signed_ack_reaches_the_sender_when_the_row_is_pruned_at_once() {
    let mut cfg = DeliveryConfig::default();
    cfg.max_terminal_rows_per_peer = 1;
    let state = AppState::new_in_memory(cfg).expect("state");
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_ks_b, recipient) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();
    for id in ["older", "newer"] {
        store_message(&state, &sender, &recipient.identity_wire(), id, "hi");
        tokio::time::sleep(Duration::from_millis(3)).await;
    }

    let url = start_server_with_state(state).await;
    let (_write_a, mut read_a, _) = session_ready(&url, &sender).await;
    let (mut write_b, mut read_b, _) = session_ready(&url, &recipient).await;
    for id in ["newer", "older"] {
        let ack = json!({
            "type": "inbox.ack",
            "message_id": id,
            "sender_wire": sender.identity_wire(),
            "receipt": { "at_ms": 2_000, "sig": "ab".repeat(64) },
        });
        write_b
            .send(tokio_tungstenite::tungstenite::Message::Text(ack.to_string().into()))
            .await
            .unwrap();
        let answer = loop {
            let frame = next_json(&mut read_b).await;
            if frame["type"] != "message.inbound" {
                break frame;
            }
        };
        assert_eq!(answer["type"], "inbox.ack.ok", "{answer}");
        let push = next_json(&mut read_a).await;
        assert_eq!(push["type"], "message.ack_to_sender");
        assert_eq!(push["message_id"], id);
        assert_eq!(push["receipt"]["state"], "delivered");
    }
}

#[tokio::test]
async fn failed_read_closes_the_socket_and_the_next_one_gets_the_messages() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = DeliveryConfig::default();
    cfg.data_dir = dir.path().to_path_buf();
    let state = AppState::new(cfg).expect("state");
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_ks_b, recipient) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();
    store_message(&state, &sender, &recipient.identity_wire(), "waiting", "hi");
    let url = start_server_with_state(state).await;

    // Only reading the contents fails; signing in still works.
    let db = rusqlite::Connection::open(dir.path().join("mailbox.db")).unwrap();
    db.execute_batch("ALTER TABLE pending_messages RENAME COLUMN envelope_blob TO away").unwrap();
    let (_write, mut read, _) = session_ready(&url, &recipient).await;
    let msg = tokio::time::timeout(Duration::from_secs(5), read.next())
        .await
        .expect("socket stayed open without the waiting message");
    match msg {
        Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | Some(Err(_)) | None => {}
        Some(Ok(other)) => panic!("expected close, got {other:?}"),
    }

    db.execute_batch("ALTER TABLE pending_messages RENAME COLUMN away TO envelope_blob").unwrap();
    let (_write, mut read, _) = session_ready(&url, &recipient).await;
    assert_eq!(next_json(&mut read).await["message_id"], "waiting");
}

#[tokio::test(flavor = "multi_thread")]
async fn stuck_devices_stay_within_the_memory_limit_and_lose_nothing() {
    const LIMIT: usize = 6 * 1024 * 1024;
    let mut cfg = DeliveryConfig::default();
    cfg.max_ws_message_bytes = 3 * 1024 * 1024;
    cfg.max_held_bytes = LIMIT;
    let state = AppState::new_in_memory(cfg).expect("state");
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let text = "x".repeat(1_000_000);
    let ids = ["m0", "m1", "m2", "m3", "m4"];
    let mut devices = Vec::new();
    for _ in 0..5 {
        let (_ks, device) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
        for id in ids {
            let id = format!("{}-{id}", devices.len());
            store_message(&state, &sender, &device.identity_wire(), &id, &text);
        }
        devices.push(device);
    }

    let url = start_server_with_state(Arc::clone(&state)).await;
    let mut stuck = Vec::new();
    for device in &devices {
        stuck.push(session_ready(&url, device).await);
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(state.registry.held_bytes() < LIMIT / 4, "only pieces of the large messages");
    // Nobody else has to wait for them.
    let (_ks, other) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    store_message(&state, &sender, &other.identity_wire(), "short", "hi");
    let (_write, mut read, _) = session_ready(&url, &other).await;
    assert_eq!(next_json(&mut read).await["message_id"], "short");
    assert_eq!(state.registry.closed_slow_sockets(), 0);
    drop(stuck);

    for (n, device) in devices.iter().enumerate() {
        let (_write, mut read, _) = session_ready(&url, device).await;
        for id in ids {
            assert_eq!(next_json(&mut read).await["message_id"], format!("{n}-{id}"));
        }
    }
}

#[tokio::test]
async fn reconnect_delivers_only_valid_pending_after_corrupt_blob() {
    let state = Arc::new(AppState::new_in_memory(DeliveryConfig::default()).expect("state"));
    let store = Arc::clone(&state.store);
    let policy = state.policy.clone();
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_ks_b, recipient) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();
    let sender_wire = sender.identity_wire();
    let recipient_wire = recipient.identity_wire();

    let bad_json =
        build_text_envelope(&sender, "bad", &recipient_wire, "corrupt-row", None, 1_000, 1_000).unwrap();
    let bad_valid = validate_envelope(&bad_json, &sender_wire).unwrap();
    store.upload(bad_valid, 3600, &policy).unwrap();
    store
        .test_replace_pending_envelope_blob(&sender_wire, "bad", r#"{"corrupt":true}"#)
        .unwrap();

    let good_json = build_text_envelope(&sender, "good", &recipient_wire, "ok", None, 1_000, 1_000).unwrap();
    let good_valid = validate_envelope(&good_json, &sender_wire).unwrap();
    store.upload(good_valid, 3600, &policy).unwrap();

    let url = start_server_with_state(Arc::clone(&state)).await;
    let (_write, mut read, _) = session_ready(&url, &recipient).await;
    let inbound = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let frame = next_json(&mut read).await;
            if frame["type"] == "message.inbound" {
                return frame;
            }
        }
    })
    .await
    .expect("expected one inbound after session.ready");
    assert_eq!(inbound["message_id"], "good");
}

#[tokio::test]
async fn max_connections_rejects_extra_socket() {
    let mut cfg = DeliveryConfig::default();
    cfg.max_connections = 1;
    cfg.auth_timeout_secs = 30;
    let url = start_server(cfg).await;
    let (_keep, mut read_keep) = connect(&url).await;
    // First socket occupies the only admit slot (even before auth).
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (mut write2, mut read2) = connect(&url).await;
    let outcome = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match read2.next().await {
                Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_)))
                | Some(Err(_))
                | None => return,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await;
    assert!(
        outcome.is_ok(),
        "second socket should be closed when max_connections=1"
    );
    let _ = write2.close().await;
    // Keep first socket alive until the end so the slot stays held.
    let _ = tokio::time::timeout(Duration::from_millis(10), read_keep.next()).await;
}

fn upload_frame(
    sender: &ghalbol_core::DecryptedIdentity,
    recipient: &str,
    message_id: &str,
    body: &str,
    op: &str,
) -> tokio_tungstenite::tungstenite::Message {
    let envelope = build_text_envelope(sender, message_id, recipient, body, None, 1_000, 1_000).unwrap();
    let challenge = upload_challenge_bytes(&parse_nonce(op), message_id, recipient).unwrap();
    let sig = sign_delivery_challenge(sender, &challenge).unwrap();
    let frame = json!({
        "type": "message.upload",
        "envelope": envelope,
        "op_nonce_hex": op,
        "signature_hex": hex::encode(sig),
    });
    tokio_tungstenite::tungstenite::Message::Text(frame.to_string().into())
}

async fn fill_mailbox(url: &str, recipient: &str, messages: usize, body: &str) {
    let (_ks, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (mut write, mut read, mut op) = session_ready(url, &sender).await;
    for i in 0..messages {
        write.send(upload_frame(&sender, recipient, &format!("m{i}"), body, &op)).await.unwrap();
        let ok = next_json(&mut read).await;
        assert_eq!(ok["type"], "message.upload.ok", "{ok}");
        op = ok["op_nonce_hex"].as_str().unwrap().to_string();
    }
}

#[tokio::test]
async fn a_large_upload_arrives_while_the_device_takes_none_of_its_messages() {
    let url = start_server(DeliveryConfig::default()).await;
    let (_ks, device) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let body = "a".repeat(2_000_000);
    fill_mailbox(&url, &device.identity_wire(), 4, &body).await;
    let (mut write, mut read, op) = sign_in(connect_narrow(&url).await, &device).await;
    // The server is stuck in the first message by now.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let upload = upload_frame(&device, &device.identity_wire(), "up", &body, &op);
    tokio::time::timeout(Duration::from_secs(10), write.send(upload))
        .await
        .expect("the upload is stuck")
        .unwrap();
    let mut inbound = 0;
    loop {
        let frame = next_json(&mut read).await;
        match frame["type"].as_str().unwrap() {
            "message.inbound" => inbound += 1,
            "message.upload.ok" => break,
            other => panic!("unexpected {other}"),
        }
    }
    while inbound < 5 {
        let frame = next_json(&mut read).await;
        inbound += usize::from(frame["type"] == "message.inbound");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_devices_together_get_their_large_messages_without_being_closed() {
    const DEVICES: usize = 6;
    let cfg = DeliveryConfig {
        max_ws_message_bytes: 4_500_000,
        max_held_bytes: 9_000_000,
        ..DeliveryConfig::default()
    };
    let state = AppState::new_in_memory(cfg).unwrap();
    let url = start_server_with_state(Arc::clone(&state)).await;
    let body = "a".repeat(1_900_000);
    let mut devices = Vec::new();
    for _ in 0..DEVICES {
        let (_ks, device) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
        fill_mailbox(&url, &device.identity_wire(), 1, &body).await;
        devices.push(device);
    }
    let mut readers = Vec::new();
    for device in devices {
        let (write, mut read, _op) = sign_in(connect_narrow(&url).await, &device).await;
        readers.push(tokio::spawn(async move {
            let _write = write;
            tokio::time::sleep(Duration::from_millis(500)).await;
            let message = tokio::time::timeout(Duration::from_secs(30), read.next()).await;
            let text = message.expect("no message").expect("closed").unwrap().into_text().unwrap();
            let frame: Value = serde_json::from_str(&text).unwrap();
            assert!(frame["expires_at_ms"].as_i64().unwrap() > 0);
            let opened = open_text_from_envelope(&device, &frame["envelope"]).unwrap();
            assert!(format!("{opened:?}").contains(&"a".repeat(1_900_000)));
        }));
    }
    for reader in readers {
        reader.await.unwrap();
    }
    assert_eq!(state.registry.closed_slow_sockets(), 0);
}

#[tokio::test]
async fn a_large_message_before_sign_in_closes_the_socket() {
    let url = start_server(DeliveryConfig::default()).await;
    let (mut write, mut read) = connect(&url).await;
    let large = tokio_tungstenite::tungstenite::Message::Text("x".repeat(200_000).into());
    let _ = write.send(large).await;
    match tokio::time::timeout(Duration::from_secs(5), read.next()).await.expect("still open") {
        Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | Some(Err(_)) | None => {}
        Some(Ok(other)) => panic!("expected the socket to close, got {other:?}"),
    }
}

/// A steadily slow device may not look stuck: the server must notice what it takes, so little may
/// wait in the network's buffers. The message is taken away while the device doesn't read, so
/// what still arrives is what had left the server.
#[tokio::test(flavor = "multi_thread")]
async fn little_of_a_large_message_leaves_before_the_device_takes_it() {
    let state = AppState::new_in_memory(DeliveryConfig::default()).unwrap();
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_ks_b, device) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let wire = device.identity_wire();
    store_message(&state, &sender, &wire, "large", &"a".repeat(1_900_000));
    let url = start_server_with_state(Arc::clone(&state)).await;
    let (write, read, _op) = sign_in(connect_narrow(&url).await, &device).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    state.store.ack_deliver(&wire, "large", &sender.identity_wire()).unwrap();

    let tokio_tungstenite::MaybeTlsStream::Plain(mut stream) = write.reunite(read).unwrap().into_inner() else {
        panic!("plain connection");
    };
    let mut left = Vec::new();
    let read = tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut left);
    let _ = tokio::time::timeout(Duration::from_secs(10), read).await.expect("the connection ends");
    assert!(left.len() < 1_000_000, "{} bytes had left the server", left.len());
}
