//! The wake-up signal: when the mailbox asks the push service to wake a phone, and what it says.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use futures_util::{SinkExt, StreamExt};
use ghalbol_core::DecryptedIdentity;
use ghalbol_core::delivery_auth::{session_challenge_bytes, sign_delivery_challenge, upload_challenge_bytes};
use ghalbol_core::delivery_msg_v1::build_text_envelope;
use ghalbol_delivery::{AppState, DeliveryConfig, app};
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
    let router = app(AppState::new(config).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, dir)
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
        let op = self.ready["op_nonce_hex"].as_str().unwrap().to_string();
        let nonce: [u8; 32] = hex::decode(&op).unwrap().try_into().unwrap();
        let bytes = upload_challenge_bytes(&nonce, id, recipient).unwrap();
        let signature = hex::encode(sign_delivery_challenge(&self.ident, &bytes).unwrap());
        let envelope = build_text_envelope(&self.ident, id, recipient, "hello", None, 1_000, 1_000).unwrap();
        self.send(json!({
            "type": "message.upload", "envelope": envelope, "op_nonce_hex": op, "signature_hex": signature,
        }))
        .await;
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
