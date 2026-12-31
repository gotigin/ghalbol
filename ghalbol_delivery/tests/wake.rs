//! The wake-up signal: when the mailbox asks the push service to wake a phone, and what it says.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use futures_util::{SinkExt, StreamExt};
use ghalbol_core::DecryptedIdentity;
use ghalbol_core::delivery_auth::{session_challenge_bytes, sign_delivery_challenge, upload_challenge_bytes};
use ghalbol_core::delivery_msg_v1::build_text_envelope;
use ghalbol_delivery::{AppState, AppleWake, DeliveryConfig, app};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Signal {
    address: String,
    headers: HeaderMap,
    body: String,
}

/// Stands for the push service. An address with "gone" is refused as one that was given up.
async fn push_service() -> (String, mpsc::UnboundedReceiver<Signal>) {
    let (tx, rx) = mpsc::unbounded_channel();
    async fn take(
        State(tx): State<mpsc::UnboundedSender<Signal>>,
        Path(address): Path<String>,
        headers: HeaderMap,
        body: String,
    ) -> StatusCode {
        let gone = address.contains("gone");
        tx.send(Signal { address, headers, body }).unwrap();
        if gone { StatusCode::GONE } else { StatusCode::CREATED }
    }
    let service = axum::Router::new().route("/send/{address}", axum::routing::post(take)).with_state(tx);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/send/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    (url, rx)
}

async fn mailbox(wake_url: Option<String>) -> (String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let config = DeliveryConfig { data_dir: dir.path().into(), wake_url, ..Default::default() };
    (serve(config).await, dir)
}

/// A mailbox that wakes iPhones, with a signing key made here.
async fn apple_mailbox(push: String) -> (String, tempfile::TempDir) {
    use p256::pkcs8::EncodePrivateKey;
    let dir = tempfile::tempdir().unwrap();
    let key_file = dir.path().join("test.p8");
    let key = p256::SecretKey::from_slice(&[7; 32]).unwrap();
    std::fs::write(&key_file, key.to_pkcs8_pem(Default::default()).unwrap().as_bytes()).unwrap();
    let apple = AppleWake {
        key_file, key_id: "KEY1".into(), team: "TEAM1".into(), app: "com.ghalbol".into(), url: push,
    };
    let config = DeliveryConfig { data_dir: dir.path().into(), wake_apple: Some(apple), ..Default::default() };
    (serve(config).await, dir)
}

async fn serve(config: DeliveryConfig) -> String {
    let router = app(AppState::new(config).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

struct Device {
    ws: Ws,
    ident: DecryptedIdentity,
    ready: Value,
}

impl Device {
    async fn sign_in(url: &str, ident: DecryptedIdentity) -> Self {
        let (ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let mut me = Self { ws, ident, ready: Value::Null };
        let wire = me.wire();
        me.send(json!({ "type": "session.open", "identity_wire": wire })).await;
        let nonce_hex = me.read().await["nonce_hex"].as_str().unwrap().to_string();
        let nonce: [u8; 32] = hex::decode(&nonce_hex).unwrap().try_into().unwrap();
        let bytes = session_challenge_bytes(&nonce, &wire).unwrap();
        let signature = hex::encode(sign_delivery_challenge(&me.ident, &bytes).unwrap());
        me.send(json!({
            "type": "session.auth", "identity_wire": wire, "nonce_hex": nonce_hex, "signature_hex": signature,
        }))
        .await;
        me.ready = me.read().await;
        assert_eq!(me.ready["type"], "session.ready");
        me
    }

    fn wire(&self) -> String {
        self.ident.identity_wire()
    }

    async fn send(&mut self, frame: Value) {
        self.ws.send(Message::Text(frame.to_string().into())).await.unwrap();
    }

    async fn read(&mut self) -> Value {
        let frame = tokio::time::timeout(Duration::from_secs(10), self.ws.next()).await.unwrap();
        serde_json::from_str(&frame.unwrap().unwrap().into_text().unwrap()).unwrap()
    }

    /// Everything sent before has been dealt with. `wake.*` has no answer of its own.
    async fn settle(&mut self) {
        self.send(json!({ "type": "ping" })).await;
        assert_eq!(self.read().await["type"], "pong");
    }

    async fn write_to(&mut self, recipient: &str, id: &str) {
        self.upload(recipient, id, json!({})).await;
    }

    /// `more`: what else the frame says.
    async fn upload(&mut self, recipient: &str, id: &str, more: Value) {
        let op = self.ready["op_nonce_hex"].as_str().unwrap().to_string();
        let nonce: [u8; 32] = hex::decode(&op).unwrap().try_into().unwrap();
        let bytes = upload_challenge_bytes(&nonce, id, recipient).unwrap();
        let signature = hex::encode(sign_delivery_challenge(&self.ident, &bytes).unwrap());
        let envelope = build_text_envelope(&self.ident, id, recipient, "hello", None, 1_000, 1_000).unwrap();
        let mut frame = json!({
            "type": "message.upload", "envelope": envelope, "op_nonce_hex": op, "signature_hex": signature,
        });
        frame.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.send(frame).await;
        let ok = self.read().await;
        assert_eq!(ok["type"], "message.upload.ok", "{ok}");
        self.ready["op_nonce_hex"] = ok["op_nonce_hex"].clone();
    }
}

fn person() -> DecryptedIdentity {
    ghalbol_core::create_keystore_v1("pw", None).unwrap().1
}

async fn next(signals: &mut mpsc::UnboundedReceiver<Signal>, within: u64) -> Option<Signal> {
    tokio::time::timeout(Duration::from_secs(within), signals.recv()).await.ok().flatten()
}

#[tokio::test]
async fn a_phone_that_takes_nothing_is_woken_once_for_all_messages() {
    let (push, mut signals) = push_service().await;
    let (url, _dir) = mailbox(Some(push)).await;
    let mut phone = Device::sign_in(&url, person()).await;
    let mut friend = Device::sign_in(&url, person()).await;
    phone.send(json!({ "type": "wake.set", "address": "phone:1" })).await;
    phone.settle().await;

    // Paused: the connection stands, and nobody reads it.
    friend.write_to(&phone.wire(), "one").await;
    friend.write_to(&phone.wire(), "two").await;
    let signal = next(&mut signals, 8).await.expect("woken");
    assert_eq!(signal.address, "phone:1");
    assert_eq!(signal.body, "", "nothing about the message");
    assert_eq!(signal.headers["urgency"], "high");
    let pass = signal.headers["authorization"].to_str().unwrap();
    assert!(pass.starts_with("vapid t="), "{pass}");
    assert!(pass.ends_with(phone.ready["wake_key"].as_str().unwrap()), "the key the app was given");
    assert!(next(&mut signals, 5).await.is_none(), "once is enough");
}

#[tokio::test]
async fn an_app_that_takes_its_messages_gets_no_signal() {
    let (push, mut signals) = push_service().await;
    let (url, _dir) = mailbox(Some(push)).await;
    let mut phone = Device::sign_in(&url, person()).await;
    let mut friend = Device::sign_in(&url, person()).await;
    phone.send(json!({ "type": "wake.set", "address": "phone" })).await;
    phone.settle().await;

    friend.write_to(&phone.wire(), "one").await;
    assert_eq!(phone.read().await["type"], "message.inbound");
    let sender = friend.wire();
    phone.send(json!({ "type": "inbox.ack", "message_id": "one", "sender_wire": sender })).await;
    assert!(next(&mut signals, 6).await.is_none());
}

#[tokio::test]
async fn a_call_wakes_at_once_and_a_dead_address_is_forgotten() {
    let (push, mut signals) = push_service().await;
    let (url, _dir) = mailbox(Some(push)).await;
    let mut phone = Device::sign_in(&url, person()).await;
    let mut friend = Device::sign_in(&url, person()).await;
    let call = json!({ "type": "wake.call", "recipient_wire": phone.wire() });

    friend.send(call.clone()).await;
    friend.settle().await;
    phone.send(json!({ "type": "wake.set", "address": "gone" })).await;
    phone.settle().await;
    friend.send(call.clone()).await;
    let signal = next(&mut signals, 2).await.expect("at once");
    assert_eq!((signal.address.as_str(), signal.body.as_str()), ("gone", ""));
    assert_eq!(signal.headers["ttl"], "30");
    friend.send(call.clone()).await;
    assert!(next(&mut signals, 1).await.is_none(), "the same call again");

    tokio::time::sleep(Duration::from_secs(4)).await;
    friend.send(call).await;
    assert!(next(&mut signals, 2).await.is_none(), "forgotten");

    phone.send(json!({ "type": "wake.set", "address": "../elsewhere" })).await;
    assert_eq!(phone.read().await["type"], "error");
}

#[tokio::test]
async fn a_server_without_the_signal_says_so() {
    let (url, _dir) = mailbox(None).await;
    let mut phone = Device::sign_in(&url, person()).await;
    assert!(phone.ready.get("wake_key").is_none());
    phone.send(json!({ "type": "wake.set", "address": "phone" })).await;
    phone.settle().await;
}

#[tokio::test]
async fn an_iphone_gets_a_notice_with_fixed_words_for_new_messages_only() {
    let (push, mut signals) = push_service().await;
    let (url, _dir) = apple_mailbox(push).await;
    let mut phone = Device::sign_in(&url, person()).await;
    let mut friend = Device::sign_in(&url, person()).await;
    assert_eq!(phone.ready["wake_apple"], true);
    assert!(phone.ready.get("wake_key").is_none(), "no signals for Android here");
    for address in ["apple:notice:aa11", "apple:call:bb22"] {
        phone.send(json!({ "type": "wake.set", "address": address })).await;
    }
    phone.settle().await;

    friend.upload(&phone.wire(), "edit", json!({ "quiet": true })).await;
    friend.upload(&phone.wire(), "status", json!({ "ttl_secs": 24 * 3600 })).await;
    assert!(next(&mut signals, 5).await.is_none(), "nothing to show");

    // The gap after the quiet ones is waited out.
    friend.write_to(&phone.wire(), "one").await;
    let signal = next(&mut signals, 18).await.expect("woken");
    assert_eq!(signal.address, "aa11");
    assert_eq!(signal.headers["apns-push-type"], "alert");
    assert_eq!(signal.headers["apns-topic"], "com.ghalbol");
    let body: Value = serde_json::from_str(&signal.body).unwrap();
    let words = json!({ "alert": { "loc-key": "new_message" }, "sound": "message.wav", "content-available": 1 });
    assert_eq!(body, json!({ "aps": words }), "nothing about the message");
    assert!(signal.headers["authorization"].to_str().unwrap().starts_with("bearer "));
}

#[tokio::test]
async fn a_call_to_an_iphone_goes_to_its_address_for_calls() {
    let (push, mut signals) = push_service().await;
    let (url, _dir) = apple_mailbox(push).await;
    let mut phone = Device::sign_in(&url, person()).await;
    let mut friend = Device::sign_in(&url, person()).await;
    let call = json!({ "type": "wake.call", "recipient_wire": phone.wire() });

    // Notices only, and an Android phone at a server without its push service: nothing to ring.
    for address in ["apple:notice:aa11", "phone"] {
        phone.send(json!({ "type": "wake.set", "address": address })).await;
    }
    phone.settle().await;
    friend.send(call.clone()).await;
    assert!(next(&mut signals, 1).await.is_none());

    phone.send(json!({ "type": "wake.set", "address": "apple:call:gone22" })).await;
    phone.settle().await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    friend.send(call.clone()).await;
    let signal = next(&mut signals, 2).await.expect("at once");
    assert_eq!(signal.address, "gone22");
    assert_eq!(signal.headers["apns-push-type"], "voip");
    assert_eq!(signal.headers["apns-topic"], "com.ghalbol.voip");
    assert_eq!(signal.body, r#"{"aps":{}}"#, "nothing about the caller");

    tokio::time::sleep(Duration::from_secs(4)).await;
    friend.send(call).await;
    assert!(next(&mut signals, 2).await.is_none(), "forgotten");
}

#[tokio::test]
async fn nobody_wakes_a_phone_that_refuses_them() {
    let (push, mut signals) = push_service().await;
    let (url, _dir) = apple_mailbox(push).await;
    let mut phone = Device::sign_in(&url, person()).await;
    let mut pest = Device::sign_in(&url, person()).await;
    let mut friend = Device::sign_in(&url, person()).await;
    for address in ["apple:notice:aa11", "apple:call:bb22"] {
        phone.send(json!({ "type": "wake.set", "address": address })).await;
    }
    phone.send(json!({ "type": "wake.refuse", "senders": [pest.wire()] })).await;
    phone.settle().await;

    let call = json!({ "type": "wake.call", "recipient_wire": phone.wire() });
    pest.send(call.clone()).await;
    pest.write_to(&phone.wire(), "one").await;
    assert!(next(&mut signals, 5).await.is_none(), "refused");
    assert_eq!(phone.read().await["type"], "message.inbound");
    friend.send(call.clone()).await;
    assert_eq!(next(&mut signals, 2).await.expect("a friend").address, "bb22");

    // The new list takes the place of the old one.
    phone.send(json!({ "type": "wake.refuse", "senders": [] })).await;
    phone.settle().await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    pest.send(call).await;
    assert_eq!(next(&mut signals, 2).await.expect("allowed again").address, "bb22");

    phone.send(json!({ "type": "wake.refuse", "senders": ["nobody"] })).await;
    assert_eq!(phone.read().await["type"], "error");
}

#[tokio::test]
async fn strangers_together_ring_an_iphone_only_a_few_times() {
    let (push, mut signals) = push_service().await;
    let (url, _dir) = apple_mailbox(push).await;
    let mut phone = Device::sign_in(&url, person()).await;
    phone.send(json!({ "type": "wake.set", "address": "apple:call:bb22" })).await;
    phone.settle().await;
    let mut friend = Device::sign_in(&url, person()).await;
    phone.write_to(&friend.wire(), "hello").await;
    assert_eq!(friend.read().await["type"], "message.inbound");

    let call = json!({ "type": "wake.call", "recipient_wire": phone.wire() });
    let mut rung = 0;
    for _ in 0..4 {
        let mut stranger = Device::sign_in(&url, person()).await;
        stranger.send(call.clone()).await;
        rung += u32::from(next(&mut signals, 2).await.is_some());
        tokio::time::sleep(Duration::from_millis(4100)).await;
    }
    assert_eq!(rung, 3);
    friend.send(call).await;
    assert!(next(&mut signals, 2).await.is_some(), "somebody they have written to");
}
