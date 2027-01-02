//! WebSocket integration tests for opaque mailbox + delivery flow.

use futures_util::{SinkExt, StreamExt};
use ghalbol_core::delivery_auth::{
    session_challenge_bytes, sign_delivery_challenge, upload_challenge_bytes,
};
use ghalbol_core::delivery_msg_v1::build_text_envelope;
use ghalbol_delivery::{AppState, DeliveryConfig, app};
use serde_json::{Value, json};
use std::net::SocketAddr;
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;

fn parse_nonce(hex_s: &str) -> [u8; 32] {
    let b = hex::decode(hex_s).unwrap();
    b.try_into().unwrap()
}

async fn session_ready(
    ws_url: &str,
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
    String,
) {
    let (ws, _) = connect_async(ws_url).await.expect("connect");
    let (mut write, mut read) = ws.split();
    let wire = ident.identity_wire();
    write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({ "type": "session.open", "identity_wire": wire })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let ch = read.next().await.unwrap().unwrap();
    let ch: Value = serde_json::from_str(&ch.into_text().unwrap()).unwrap();
    let nonce = parse_nonce(ch["nonce_hex"].as_str().unwrap());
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
    let ready = read.next().await.unwrap().unwrap();
    let ready: Value = serde_json::from_str(&ready.into_text().unwrap()).unwrap();
    assert_eq!(ready["type"], "session.ready");
    let op = ready["op_nonce_hex"].as_str().unwrap().to_string();
    (write, read, op, wire)
}

#[tokio::test]
#[ignore = "ws handshake timing flaky in CI sandbox; covered by store::tests::upload_and_extend"]
async fn ws_upload_ack_and_sender_mailbox() {
    let (_ks_a, sender) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_ks_b, recipient) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();

    let mut cfg = DeliveryConfig::default();
    cfg.listen = "127.0.0.1:0".parse().unwrap();
    let state = AppState::new_in_memory(cfg).expect("state");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let app_router = app(state);
    tokio::spawn(async move {
        axum::serve(listener, app_router).await.unwrap();
    });
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let ws_url = format!("ws://{addr}/v1/ws");

    let message_id = "test-msg-1";
    let (mut sender_write, mut sender_read, op_a, wire_a) =
        session_ready(&ws_url, &sender).await;
    let envelope = build_text_envelope(
        &sender,
        message_id,
        &recipient.identity_wire(),
        "hello delivery",
        None,
        1_000,
        1_000,
    )
    .unwrap();
    let op_nonce = parse_nonce(&op_a);
    let upload_sig = sign_delivery_challenge(
        &sender,
        upload_challenge_bytes(&op_nonce, message_id, recipient.identity_wire().as_str())
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    sender_write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "message.upload",
                "envelope": envelope,
                "op_nonce_hex": op_a,
                "signature_hex": hex::encode(upload_sig),
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let upload_ok = sender_read.next().await.unwrap().unwrap();
    let upload_ok: Value = serde_json::from_str(&upload_ok.into_text().unwrap()).unwrap();
    assert_eq!(upload_ok["type"], "message.upload.ok");

    let (mut recip_write, mut recip_read, _, _) = session_ready(&ws_url, &recipient).await;
    let inbound = recip_read.next().await.unwrap().unwrap();
    let inbound: Value = serde_json::from_str(&inbound.into_text().unwrap()).unwrap();
    assert_eq!(inbound["type"], "message.inbound");

    recip_write
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "inbox.ack",
                "message_id": message_id,
                "sender_wire": wire_a,
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let ack_ok = recip_read.next().await.unwrap().unwrap();
    let ack_ok: Value = serde_json::from_str(&ack_ok.into_text().unwrap()).unwrap();
    assert_eq!(ack_ok["type"], "inbox.ack.ok");

    let (mut sender_write2, mut sender_read2, _, _) = session_ready(&ws_url, &sender).await;
    sender_write2
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({ "type": "mailbox.outbox.list", "include_expired": true })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let snap = sender_read2.next().await.unwrap().unwrap();
    let snap: Value = serde_json::from_str(&snap.into_text().unwrap()).unwrap();
    assert_eq!(snap["type"], "mailbox.outbox.snapshot");
    let rows = snap["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["state"], "delivered");
    assert_eq!(rows[0]["message_id"], message_id);
}

async fn say(
    write: &mut (impl SinkExt<tokio_tungstenite::tungstenite::Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin),
    frame: Value,
) {
    write.send(tokio_tungstenite::tungstenite::Message::Text(frame.to_string().into())).await.unwrap();
}

async fn hear(
    read: &mut (impl StreamExt<Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>> + Unpin),
    kind: &str,
) -> Value {
    loop {
        let next = tokio::time::timeout(std::time::Duration::from_secs(10), read.next()).await;
        let text = next.expect("an answer").unwrap().unwrap().into_text().unwrap();
        let frame: Value = serde_json::from_str(&text).unwrap();
        if frame["type"] == kind {
            return frame;
        }
    }
}

#[tokio::test]
async fn whoever_has_the_key_blocks_the_account_for_good() {
    let (_, stolen) = ghalbol_core::create_keystore_v1("pw", None).unwrap();
    let (_, friend) = ghalbol_core::create_keystore_v1("pw2", None).unwrap();
    let state = AppState::new_in_memory(DeliveryConfig::default()).expect("state");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });

    let (mut friend_write, mut friend_read, op, friend_wire) = session_ready(&ws_url, &friend).await;
    let (_online_write, mut online_read, _, wire) = session_ready(&ws_url, &stolen).await;

    // The key alone is enough: no session, on any device.
    let signed = |by: &ghalbol_core::DecryptedIdentity| {
        let bytes = ghalbol_delivery::account_block_bytes(7, &wire);
        json!({
            "type": "account.block", "identity_wire": wire, "at_ms": 7,
            "signature_hex": hex::encode(sign_delivery_challenge(by, &bytes).unwrap()),
        })
    };
    let (ws, _) = connect_async(&ws_url).await.unwrap();
    let (mut write, mut read) = ws.split();
    say(&mut write, signed(&friend)).await;
    hear(&mut read, "error").await;
    say(&mut write, signed(&stolen)).await;
    hear(&mut read, "account.block.ok").await;
    // A device that is online learns of it at once.
    assert_eq!(hear(&mut online_read, "account.blocked").await["block"]["at_ms"], 7);
    // And its connection ends.
    let end = tokio::time::timeout(std::time::Duration::from_secs(10), online_read.next()).await;
    assert!(matches!(end.expect("an end"), Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | None));
    say(&mut write, signed(&stolen)).await;
    hear(&mut read, "account.block.ok").await;

    // Nothing reaches the account any more, and the sender gets the proof.
    let envelope = build_text_envelope(&friend, "late", &wire, "hello", None, 1_000, 1_000).unwrap();
    let signature = sign_delivery_challenge(
        &friend, upload_challenge_bytes(&parse_nonce(&op), "late", &wire).as_ref().unwrap(),
    ).unwrap();
    say(&mut friend_write, json!({
        "type": "message.upload", "envelope": envelope, "op_nonce_hex": op,
        "signature_hex": hex::encode(signature),
    })).await;
    let refused = hear(&mut friend_read, "error").await;
    assert_eq!(refused["code"], "forbidden", "{refused}");
    assert_eq!(refused["block"]["identity_wire"], wire.as_str());

    say(&mut friend_write, json!({ "type": "account.find", "starts": ["zz"] })).await;
    hear(&mut friend_read, "error").await;
    let all: Vec<String> = (0..256).map(|n| format!("{n:02x}")).collect();
    say(&mut friend_write, json!({ "type": "account.find", "starts": all })).await;
    let found = hear(&mut friend_read, "account.find.ok").await;
    assert_eq!(found["blocks"].as_array().unwrap().len(), 1);
    assert_ne!(friend_wire, wire);

    // It can't sign in any more, and is told why. Nobody without the key learns anything by trying.
    let (ws, _) = connect_async(&ws_url).await.unwrap();
    let (mut write, mut read) = ws.split();
    for (by, told) in [(&friend, false), (&stolen, true)] {
        say(&mut write, json!({ "type": "session.open", "identity_wire": wire })).await;
        let nonce = parse_nonce(hear(&mut read, "session.challenge").await["nonce_hex"].as_str().unwrap());
        let signature = sign_delivery_challenge(by, session_challenge_bytes(&nonce, &wire).as_ref().unwrap()).unwrap();
        say(&mut write, json!({
            "type": "session.auth", "identity_wire": wire, "nonce_hex": hex::encode(nonce),
            "signature_hex": hex::encode(signature),
        })).await;
        let refused = hear(&mut read, "error").await;
        assert_eq!(refused["block"]["at_ms"] == 7, told, "{refused}");
    }
    say(&mut write, json!({ "type": "quota.status" })).await;
    assert_eq!(hear(&mut read, "error").await["code"], "unauthorized");
}
