//! Persistent WebSocket client to `ghalbol_delivery`.
//!
//! URL comes from `GHALBOL_DELIVERY_URL` / `p2p_start` `delivery_url` (e.g. `wss://…` or
//! `ws://127.0.0.1:8770` on the delivery host). No DNS/loopback rewriting — set the URL you mean.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::delivery_auth::{
    session_challenge_bytes, sign_delivery_challenge,
    upload_challenge_bytes,
};
use crate::delivery_msg_v1::{
    build_attachment_envelope, build_availability_envelope, build_text_envelope,
    build_voice_envelope,
};
use crate::receipt::Receipt;
use crate::p2p::native_log;
use crate::reachability::{self, Counted, Way};
use crate::session_runtime::unlocked_identity_clone;

/// Matches coord HTTP `connect_timeout` in [`crate::coord::CoordHttpClient::new`].
const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const WS_CONNECT_TIMEOUT_TOR: Duration = Duration::from_secs(40);
/// Per-frame wait while expecting a typed JSON response (upload / inbox / auth).
const WS_RESPONSE_FRAME_TIMEOUT: Duration = Duration::from_secs(90);
/// While an answer is awaited and not one byte comes, the connection counts as dead after this
/// long: it can die without a sign, and the next try works on a new one.
const SILENT_FOR: Duration = Duration::from_secs(15);
const SILENT_FOR_TOR: Duration = Duration::from_secs(40);
/// Another way than the usual one has this long before the usual one is tried beside it.
const HEAD_START: Duration = Duration::from_secs(3);
/// A large upload goes out before its answer: a second more for each of these.
const UPLOADED_A_SECOND: usize = 8 * 1024;
/// Bound push frames buffered while waiting for a typed reply (DoS / backlog).
const MAX_PREFETCHED_PUSH_FRAMES: usize = 512;
/// Matches `ghalbol_delivery` `DEFAULT_MAX_WS_MESSAGE_BYTES` — reject before JSON parse.
const MAX_WS_TEXT_FRAME_BYTES: usize = 12 * 1024 * 1024;
/// Matches `ghalbol_delivery::ws::process_frame` type cap.
const MAX_WS_FRAME_TYPE_LEN: usize = 64;
/// Reconnect wait cap when the delivery worker retries WSS (`delivery_runtime`).
pub const DELIVERY_WS_RECONNECT_BACKOFF_CAP_SECS: u64 = 60;

/// Exponential reconnect backoff with hard cap (pairs with `delivery_runtime` worker).
pub fn delivery_ws_reconnect_backoff_step(secs: u64) -> (u64, u64) {
    let wait = secs.min(DELIVERY_WS_RECONNECT_BACKOFF_CAP_SECS);
    let next = secs
        .saturating_mul(2)
        .min(DELIVERY_WS_RECONNECT_BACKOFF_CAP_SECS);
    (wait, next)
}

type DeliveryWs = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<Counted>,
>;
type WsWrite = futures_util::stream::SplitSink<DeliveryWs, Message>;
type WsRead = futures_util::stream::SplitStream<DeliveryWs>;

fn ws_config() -> tokio_tungstenite::tungstenite::protocol::WebSocketConfig {
    use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
    WebSocketConfig::default()
        .max_message_size(Some(MAX_WS_TEXT_FRAME_BYTES))
        .max_frame_size(Some(MAX_WS_TEXT_FRAME_BYTES))
}

fn authority_of_ws_url(url: &str) -> Option<(String, u16)> {
    let http = url
        .trim()
        .replacen("wss://", "https://", 1)
        .replacen("ws://", "http://", 1);
    crate::coord_dial::parse_coord_authority(&http).ok()
}

async fn open_ws_on(way: Way, url: &str, arrived: &Arc<AtomicU64>) -> Result<DeliveryWs, String> {
    let opening = async {
        let tcp = match way {
            Way::Direct => reachability::dial_direct(url).await?,
            Way::Unnamed(addr) => reachability::dial_unnamed(addr).await?,
            Way::Tor(socks) => reachability::dial_tor(url, socks).await?,
        };
        let address = tcp.peer_addr().ok();
        let tcp = Counted::new(tcp, arrived.clone());
        if let Way::Unnamed(_) = way {
            return reachability::upgrade_unnamed(url, tcp, Some(ws_config())).await;
        }
        let ws = reachability::upgrade(url, tcp, Some(ws_config())).await?;
        if let (Way::Direct, Some(address), Some((host, _))) = (way, address, authority_of_ws_url(url)) {
            reachability::remember(&host, address.ip());
        }
        Ok(ws)
    };
    let longest = if way.socks().is_some() { WS_CONNECT_TIMEOUT_TOR } else { WS_CONNECT_TIMEOUT };
    tokio::time::timeout(longest, opening)
        .await
        .unwrap_or_else(|_| Err(format!("timed out after {}s (url={url})", longest.as_secs())))
}

async fn open_ws(url: &str, arrived: &Arc<AtomicU64>) -> Result<(DeliveryWs, Way), String> {
    let Some((host, port)) = authority_of_ws_url(url) else {
        return Ok((open_ws_on(Way::Direct, url, arrived).await?, Way::Direct));
    };
    let way = reachability::way(&host);
    if way != Way::Direct {
        match open_ws_off_the_usual_way(way, &host, url, arrived).await {
            Ok(found) => return Ok(found),
            Err(e) => native_log::warn("delivery", format!("{way:?} failed ({e}); trying direct")),
        }
    }
    // Tor may become ready at any time. A silent try on the usual way is then not worth waiting for.
    tokio::select! {
        biased;
        ws = open_ws_usual(&host, port, url, arrived) => ws,
        new = reachability::another_way(&host, way) => Ok((open_ws_on(new, url, arrived).await?, new)),
    }
}

/// `way` can have become slow or dead. When our other server, the one for calls, was just reached
/// on the usual way, this one may be free there too: then both are tried, and the first one counts.
async fn open_ws_off_the_usual_way(
    way: Way,
    host: &str,
    url: &str,
    arrived: &Arc<AtomicU64>,
) -> Result<(DeliveryWs, Way), String> {
    let taken = open_ws_on(way, url, arrived);
    let usual = async {
        tokio::time::sleep(HEAD_START).await;
        if !reachability::neighbour_works(host) {
            return None;
        }
        open_ws_on(Way::Direct, url, arrived).await.ok()
    };
    tokio::pin!(taken, usual);
    let ws = tokio::select! {
        ws = &mut taken => return Ok((ws?, way)),
        ws = &mut usual => match ws {
            Some(ws) => ws,
            None => return Ok((taken.await?, way)),
        },
    };
    native_log::info("delivery", "the usual way is free again");
    reachability::direct_works(host);
    Ok((ws, Way::Direct))
}

/// On the usual way, and on another one if it looks blocked.
async fn open_ws_usual(
    host: &str,
    port: u16,
    url: &str,
    arrived: &Arc<AtomicU64>,
) -> Result<(DeliveryWs, Way), String> {
    let err = match open_ws_on(Way::Direct, url, arrived).await {
        Ok(ws) => {
            reachability::direct_works(host);
            return Ok((ws, Way::Direct));
        }
        Err(e) => e,
    };
    // On a weak line the next direct try often works. It must not wait for the search.
    let other = open_ws_on_other_way(host, port, url, arrived, err);
    let direct = open_ws_on(Way::Direct, url, arrived);
    tokio::pin!(other, direct);
    let ws = tokio::select! {
        found = &mut other => match found {
            Ok(found) => return Ok(found),
            Err(e) => direct.await.map_err(|_| e)?,
        },
        ws = &mut direct => match ws {
            Ok(ws) => ws,
            Err(_) => return other.await,
        },
    };
    reachability::direct_works(host);
    Ok((ws, Way::Direct))
}

async fn open_ws_on_other_way(
    host: &str,
    port: u16,
    url: &str,
    arrived: &Arc<AtomicU64>,
    err: String,
) -> Result<(DeliveryWs, Way), String> {
    if !reachability::on_direct_transport_failed_async(err.clone(), Some(host.to_string())).await {
        return Err(err);
    }
    let way = reachability::other_way_async(host.to_string(), port).await?;
    let ws = open_ws_on(way, url, arrived).await?;
    reachability::took(host, port, way);
    Ok((ws, way))
}

pub fn ws_url_from_base(base: &str) -> String {
    let t = base.trim().trim_end_matches('/');
    if t.is_empty() {
        return String::new();
    }
    if t.ends_with("/v1/ws") {
        t.to_string()
    } else {
        format!("{t}/v1/ws")
    }
}

fn delivery_canceled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::SeqCst))
}

pub async fn connect_and_auth(
    url: &str,
    ident: &crate::DecryptedIdentity,
    cancel: Option<&'static AtomicBool>,
) -> Result<DeliverySession, String> {
    if delivery_canceled(cancel) {
        return Err("delivery stopped".into());
    }
    let wire = ident.identity_wire();
    native_log::info("delivery", format!("ws connecting url={url}"));
    let arrived = Arc::default();
    let (ws, way) = open_ws(url, &arrived).await.map_err(|e| format!("ws connect: {e}"))?;
    if delivery_canceled(cancel) {
        return Err("delivery stopped".into());
    }
    let (mut write, mut read) = ws.split();

    write
        .send(Message::Text(
            json!({ "type": "session.open", "identity_wire": wire })
                .to_string()
                .into(),
        ))
        .await
        .map_err(|e| format!("ws send: {e}"))?;

    let silent_for = if way.socks().is_some() { SILENT_FOR_TOR } else { SILENT_FOR };
    let mut prefetched = Meanwhile { arrived: arrived.clone(), silent_for, ..Default::default() };
    let challenge = recv_until_type(
        &mut read,
        &mut write,
        "session.challenge",
        &mut prefetched,
        cancel,
    )
    .await?;
    if delivery_canceled(cancel) {
        return Err("delivery stopped".into());
    }
    let nonce_hex = challenge
        .get("nonce_hex")
        .and_then(|v| v.as_str())
        .ok_or("missing nonce_hex")?;
    let nonce = parse_nonce32(nonce_hex)?;
    let session_msg = session_challenge_bytes(&nonce, &wire)?;
    let sig = sign_delivery_challenge(ident, &session_msg)?;
    if delivery_canceled(cancel) {
        return Err("delivery stopped".into());
    }
    write
        .send(Message::Text(
            json!({
                "type": "session.auth",
                "identity_wire": wire,
                "nonce_hex": nonce_hex,
                "signature_hex": hex::encode(sig),
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| format!("ws auth send: {e}"))?;

    let ready = recv_until_type(
        &mut read,
        &mut write,
        "session.ready",
        &mut prefetched,
        cancel,
    )
    .await?;
    native_log::info("delivery", "ws session.ready");
    if let Some(block) = ready.get("blocked") {
        crate::account_block::learned_meanwhile(block);
    }
    let knows = |feature: &str| {
        ready.get("features").and_then(Value::as_array).is_some_and(|f| f.iter().any(|name| name == feature))
    };
    let op_nonce_hex = match ready.get("op_nonce_hex").and_then(|v| v.as_str()) {
        Some(s) => {
            parse_nonce32(s)?;
            Some(s.to_string())
        }
        None => None,
    };
    Ok(DeliverySession {
        not_kept: None,
        write,
        read,
        arrived,
        prefetched,
        op_nonce_hex,
        policy: ready.get("policy").cloned().unwrap_or(Value::Null),
        quota: ready.get("quota").cloned().unwrap_or(Value::Null),
        can_drop: knows("inbox.drop"),
        can_block: knows("account.block"),
        wakes_by: crate::wake::WakesBy::of(&ready),
        way,
        cancel,
    })
}

/// What else arrives while a typed answer is awaited.
#[derive(Default)]
struct Meanwhile {
    frames: VecDeque<Value>,
    /// Number of the last ping, which the server sends back, and whether it did.
    pinged: u64,
    ponged: bool,
    /// Counts bytes, see [`DeliverySession::arrived`].
    arrived: Arc<AtomicU64>,
    silent_for: Duration,
}

impl Meanwhile {
    /// The answer to an earlier ping may have waited here since before a pause of the app.
    fn note_pong(&mut self, payload: &[u8]) {
        self.ponged |= payload == self.pinged.to_be_bytes();
    }
}

pub struct DeliverySession {
    write: WsWrite,
    read: WsRead,
    arrived: Arc<AtomicU64>,
    /// Server may push `message.inbound` before `session.ready` is read — keep for `recv_push`.
    prefetched: Meanwhile,
    pub op_nonce_hex: Option<String>,
    pub policy: Value,
    pub quota: Value,
    /// The server knows `inbox.drop`.
    pub can_drop: bool,
    /// The server knows blocked accounts ([`crate::account_block`]).
    pub(crate) can_block: bool,
    /// The server can wake paused phones ([`crate::wake`]).
    pub(crate) wakes_by: crate::wake::WakesBy,
    /// Since when something waits in the mailbox because it could not be saved here.
    pub(crate) not_kept: Option<std::time::Instant>,
    way: Way,
    cancel: Option<&'static AtomicBool>,
}

impl DeliverySession {
    /// Sends a `message.upload` frame and waits for the answer.
    async fn upload(&mut self, frame: &Value) -> Result<Value, String> {
        let frame = frame.to_string();
        let usual = self.prefetched.silent_for;
        let going_out = Duration::from_secs((frame.len() / UPLOADED_A_SECOND) as u64);
        self.write.send(Message::Text(frame.into())).await.map_err(|e| format!("upload send: {e}"))?;
        self.prefetched.silent_for = usual + going_out;
        let answer =
            recv_until_type(&mut self.read, &mut self.write, "message.upload.ok", &mut self.prefetched, self.cancel)
                .await;
        self.prefetched.silent_for = usual;
        answer
    }

    /// The connection goes through Tor, and a faster way has been found since.
    pub(crate) fn has_a_better_way(&self, url: &str) -> bool {
        self.way.socks().is_some()
            && authority_of_ws_url(url).is_some_and(|(host, _)| reachability::way(&host).socks().is_none())
    }

    pub async fn upload_text(
        &mut self,
        ident: &crate::DecryptedIdentity,
        message_id: &str,
        recipient_wire: &str,
        text: &str,
        about: Option<&crate::chat_about::About>,
        written_at_ms: i64,
        ttl_secs: Option<u64>,
    ) -> Result<Value, String> {
        let envelope = build_text_envelope(ident, message_id, recipient_wire, text, about, written_at_ms, now_ms())?;
        // The mailbox gets to know this much, so that an iPhone shows no "New message" for it.
        let quiet = !crate::chat_about::is_message(about);
        self.upload_envelope(ident, envelope, quiet, ttl_secs).await
    }

    /// Upload what `ident` has locked and signed before.
    pub(crate) async fn upload_envelope(
        &mut self,
        ident: &crate::DecryptedIdentity,
        envelope: Value,
        quiet: bool,
        ttl_secs: Option<u64>,
    ) -> Result<Value, String> {
        let op_nonce_hex = self.op_nonce_hex.as_deref().ok_or("missing op_nonce_hex")?;
        let op_nonce = parse_nonce32(op_nonce_hex)?;
        let message_id = envelope["message_id"].as_str().ok_or("missing message_id")?;
        let recipient = envelope["recipient_wire"].as_str().ok_or("missing recipient_wire")?;
        let upload_msg = upload_challenge_bytes(&op_nonce, message_id, recipient)?;
        let sig = sign_delivery_challenge(ident, &upload_msg)?;
        let mut frame = json!({
            "type": "message.upload",
            "envelope": envelope,
            "op_nonce_hex": op_nonce_hex,
            "signature_hex": hex::encode(sig),
        });
        if quiet {
            frame["quiet"] = json!(true);
        }
        if let Some(ttl) = ttl_secs {
            frame["ttl_secs"] = json!(ttl);
        }
        let resp = self.upload(&frame).await?;
        update_op_nonce_from_response(&mut self.op_nonce_hex, &resp);
        if let Some(q) = resp.get("quota") {
            self.quota = q.clone();
        }
        Ok(resp)
    }

    pub async fn upload_voice(
        &mut self,
        ident: &crate::DecryptedIdentity,
        message_id: &str,
        recipient_wire: &str,
        duration_ms: u32,
        opus_blob: &[u8],
        written_at_ms: i64,
        ttl_secs: Option<u64>,
    ) -> Result<Value, String> {
        let op_nonce_hex = self.op_nonce_hex.as_deref().ok_or("missing op_nonce_hex")?;
        let op_nonce = parse_nonce32(op_nonce_hex)?;
        let created_at_ms = now_ms();
        let envelope = build_voice_envelope(
            ident,
            message_id,
            recipient_wire,
            duration_ms,
            opus_blob,
            written_at_ms,
            created_at_ms,
        )?;
        let recipient_norm = envelope
            .get("recipient_wire")
            .and_then(|v| v.as_str())
            .unwrap_or(recipient_wire);
        let upload_msg = upload_challenge_bytes(&op_nonce, message_id, recipient_norm)?;
        let sig = sign_delivery_challenge(ident, &upload_msg)?;
        let mut frame = json!({
            "type": "message.upload",
            "envelope": envelope,
            "op_nonce_hex": op_nonce_hex,
            "signature_hex": hex::encode(sig),
        });
        if let Some(ttl) = ttl_secs {
            frame["ttl_secs"] = json!(ttl);
        }
        let resp = self.upload(&frame).await?;
        update_op_nonce_from_response(&mut self.op_nonce_hex, &resp);
        if let Some(q) = resp.get("quota") {
            self.quota = q.clone();
        }
        Ok(resp)
    }

    pub async fn upload_attachment(
        &mut self,
        ident: &crate::DecryptedIdentity,
        message_id: &str,
        recipient_wire: &str,
        inner: &crate::attach_v1::AttachmentInner,
        written_at_ms: i64,
        ttl_secs: Option<u64>,
    ) -> Result<Value, String> {
        let op_nonce_hex = self.op_nonce_hex.as_deref().ok_or("missing op_nonce_hex")?;
        let op_nonce = parse_nonce32(op_nonce_hex)?;
        let created_at_ms = now_ms();
        let envelope =
            build_attachment_envelope(ident, message_id, recipient_wire, inner, written_at_ms, created_at_ms)?;
        let recipient_norm = envelope
            .get("recipient_wire")
            .and_then(|v| v.as_str())
            .unwrap_or(recipient_wire);
        let upload_msg = upload_challenge_bytes(&op_nonce, message_id, recipient_norm)?;
        let sig = sign_delivery_challenge(ident, &upload_msg)?;
        let mut frame = json!({
            "type": "message.upload",
            "envelope": envelope,
            "op_nonce_hex": op_nonce_hex,
            "signature_hex": hex::encode(sig),
        });
        if let Some(ttl) = ttl_secs {
            frame["ttl_secs"] = json!(ttl);
        }
        let resp = self.upload(&frame).await?;
        update_op_nonce_from_response(&mut self.op_nonce_hex, &resp);
        if let Some(q) = resp.get("quota") {
            self.quota = q.clone();
        }
        Ok(resp)
    }

    /// One part of a chat for the person who asked for it, see `chat_resync.rs`.
    pub async fn upload_history(
        &mut self,
        ident: &crate::DecryptedIdentity,
        message_id: &str,
        recipient_wire: &str,
        question: &str,
        rows: &[Value],
    ) -> Result<Value, String> {
        let op_nonce_hex = self.op_nonce_hex.as_deref().ok_or("missing op_nonce_hex")?;
        let op_nonce = parse_nonce32(op_nonce_hex)?;
        let envelope = crate::delivery_msg_v1::build_history_envelope(
            ident, message_id, recipient_wire, question, rows, now_ms(),
        )?;
        let recipient_norm = envelope["recipient_wire"].as_str().unwrap_or(recipient_wire);
        let sig = sign_delivery_challenge(ident, &upload_challenge_bytes(&op_nonce, message_id, recipient_norm)?)?;
        let frame = json!({
            "type": "message.upload",
            "envelope": envelope,
            "op_nonce_hex": op_nonce_hex,
            "signature_hex": hex::encode(sig),
            "quiet": true,
        });
        let resp = self.upload(&frame).await?;
        update_op_nonce_from_response(&mut self.op_nonce_hex, &resp);
        if let Some(q) = resp.get("quota") {
            self.quota = q.clone();
        }
        Ok(resp)
    }

    pub async fn upload_availability(
        &mut self,
        ident: &crate::DecryptedIdentity,
        message_id: &str,
        recipient_wire: &str,
        status: &str,
        updated_at_ms: i64,
        ttl_secs: Option<u64>,
    ) -> Result<Value, String> {
        let op_nonce_hex = self.op_nonce_hex.as_deref().ok_or("missing op_nonce_hex")?;
        let op_nonce = parse_nonce32(op_nonce_hex)?;
        let created_at_ms = now_ms();
        let envelope = build_availability_envelope(
            ident,
            message_id,
            recipient_wire,
            status,
            updated_at_ms,
            created_at_ms,
        )?;
        let recipient_norm = envelope
            .get("recipient_wire")
            .and_then(|v| v.as_str())
            .unwrap_or(recipient_wire);
        let upload_msg = upload_challenge_bytes(&op_nonce, message_id, recipient_norm)?;
        let sig = sign_delivery_challenge(ident, &upload_msg)?;
        let mut frame = json!({
            "type": "message.upload",
            "envelope": envelope,
            "op_nonce_hex": op_nonce_hex,
            "signature_hex": hex::encode(sig),
            "quiet": true,
        });
        if let Some(ttl) = ttl_secs {
            frame["ttl_secs"] = json!(ttl);
        }
        let resp = self.upload(&frame).await?;
        update_op_nonce_from_response(&mut self.op_nonce_hex, &resp);
        if let Some(q) = resp.get("quota") {
            self.quota = q.clone();
        }
        Ok(resp)
    }

    pub async fn inbox_played(
        &mut self,
        ident: &crate::DecryptedIdentity,
        message_id: &str,
        sender_wire: &str,
    ) -> Result<(), String> {
        self.send_receipt(ident, "inbox.played", "played", message_id, sender_wire).await
    }

    pub async fn inbox_read(
        &mut self,
        ident: &crate::DecryptedIdentity,
        message_id: &str,
        sender_wire: &str,
    ) -> Result<(), String> {
        self.send_receipt(ident, "inbox.read", "read", message_id, sender_wire).await
    }

    pub async fn inbox_ack(
        &mut self,
        ident: &crate::DecryptedIdentity,
        message_id: &str,
        sender_wire: &str,
    ) -> Result<(), String> {
        self.send_receipt(ident, "inbox.ack", "delivered", message_id, sender_wire).await
    }

    /// Takes a message out of the mailbox without a receipt. Only if `can_drop`.
    pub async fn inbox_drop(&mut self, message_id: &str, sender_wire: &str) -> Result<(), String> {
        let frame = json!({
            "type": "inbox.drop",
            "message_id": message_id,
            "sender_wire": sender_wire,
        });
        self.write
            .send(Message::Text(frame.to_string().into()))
            .await
            .map_err(|e| format!("inbox.drop send: {e}"))?;
        recv_until_type(
            &mut self.read,
            &mut self.write,
            "inbox.drop.ok",
            &mut self.prefetched,
            self.cancel,
        )
        .await?;
        Ok(())
    }

    /// Signed for the sender. A server that doesn't know signed receipts ignores the signature.
    async fn send_receipt(
        &mut self,
        ident: &crate::DecryptedIdentity,
        frame_type: &str,
        state: &str,
        message_id: &str,
        sender_wire: &str,
    ) -> Result<(), String> {
        let receipt = Receipt::sign(ident, sender_wire, message_id, state, now_ms())?;
        self.write
            .send(Message::Text(
                json!({
                    "type": frame_type,
                    "message_id": message_id,
                    "sender_wire": sender_wire,
                    "receipt": receipt.to_json(),
                })
                .to_string()
                .into(),
            ))
            .await
            .map_err(|e| format!("{frame_type} send: {e}"))?;
        let _ = recv_until_type(
            &mut self.read,
            &mut self.write,
            &format!("{frame_type}.ok"),
            &mut self.prefetched,
            self.cancel,
        )
        .await?;
        Ok(())
    }

    /// Which of these people have a blocked account. The server says only who begins like them.
    pub(crate) async fn find_blocked(&mut self, look: &crate::account_block::Look) -> Result<Vec<Value>, String> {
        const AT_ONCE: usize = 256;
        let (mut found, mut starts) = (Vec::new(), look.starts(2, None));
        for len in 3..=64 {
            let mut more: Vec<String> = Vec::new();
            for some in starts.chunks(AT_ONCE) {
                self.tell(&json!({ "type": "account.find", "starts": some })).await?;
                let answer = self.answer("account.find.ok").await?;
                let list = |name: &str| answer.get(name).and_then(Value::as_array).cloned().unwrap_or_default();
                found.extend(list("blocks"));
                more.extend(list("more").iter().filter_map(Value::as_str).map(String::from));
            }
            if more.is_empty() {
                break;
            }
            starts = look.starts(len, Some(&more));
        }
        Ok(found)
    }

    async fn answer(&mut self, want: &str) -> Result<Value, String> {
        recv_until_type(&mut self.read, &mut self.write, want, &mut self.prefetched, self.cancel).await
    }

    pub async fn mailbox_list(&mut self, include_expired: bool) -> Result<Value, String> {
        self.write
            .send(Message::Text(
                json!({
                    "type": "mailbox.outbox.list",
                    "include_expired": include_expired,
                })
                .to_string()
                .into(),
            ))
            .await
            .map_err(|e| format!("list send: {e}"))?;
        recv_until_type(
            &mut self.read,
            &mut self.write,
            "mailbox.outbox.snapshot",
            &mut self.prefetched,
            self.cancel,
        )
        .await
    }

    /// A request that the server answers only if it is wrong.
    pub(crate) async fn tell(&mut self, frame: &Value) -> Result<(), String> {
        self.write.send(Message::Text(frame.to_string().into())).await.map_err(|e| format!("ws send: {e}"))
    }

    /// Grows with every byte from the server, also in the middle of a large message.
    pub(crate) fn arrived(&self) -> u64 {
        self.arrived.load(Ordering::Relaxed)
    }

    /// Ask whether the server is still there. [`Self::take_pong`] tells when it answered.
    pub(crate) async fn ping(&mut self) -> Result<(), String> {
        self.prefetched.pinged += 1;
        self.prefetched.ponged = false;
        let number = self.prefetched.pinged.to_be_bytes().to_vec();
        self.write.send(Message::Ping(number.into())).await.map_err(|e| format!("ws ping: {e}"))
    }

    /// Whether the answer to the last ping came, also while a request waited for its own.
    pub(crate) fn take_pong(&mut self) -> bool {
        std::mem::take(&mut self.prefetched.ponged)
    }

    /// Something came in while a request was waiting for its answer; the next [`Self::recv_push`] has it.
    pub(crate) fn mail_waits(&self) -> bool {
        !self.prefetched.frames.is_empty()
    }

    pub async fn recv_push(&mut self) -> Result<Option<Value>, String> {
        if delivery_canceled(self.cancel) {
            return Err("delivery stopped".into());
        }
        if let Some(v) = self.prefetched.frames.pop_front() {
            return Ok(Some(v));
        }
        tokio::select! {
            msg = self.read.next() => {
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        let v = parse_ws_json_text(&t)?;
                        Ok(Some(v))
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = self.write.send(Message::Pong(p)).await;
                        Ok(None)
                    }
                    Some(Ok(Message::Pong(p))) => {
                        self.prefetched.note_pong(&p);
                        Ok(None)
                    }
                    Some(Ok(Message::Binary(_))) => Err("ws binary frame".to_string()),
                    Some(Ok(Message::Close(_))) => Err("ws closed".to_string()),
                    Some(Err(e)) => Err(format!("ws read: {e}")),
                    None => Err("ws eof".to_string()),
                    _ => Ok(None),
                }
            }
        }
    }
}

fn parse_ws_json_text(text: &str) -> Result<Value, String> {
    if text.len() > MAX_WS_TEXT_FRAME_BYTES {
        return Err(format!(
            "ws text frame too large ({} bytes, max {})",
            text.len(),
            MAX_WS_TEXT_FRAME_BYTES
        ));
    }
    if !text.trim_start().starts_with('{') {
        return Err("ws json must be an object".to_string());
    }
    let v: Value = serde_json::from_str(text).map_err(|e| format!("json: {e}"))?;
    if !v.is_object() {
        return Err("ws json must be an object".to_string());
    }
    ws_json_type_key_valid(&v)?;
    Ok(v)
}

/// Reject malformed `type` before prefetch / typed wait loops (`ghalbol_delivery` caps at 64).
fn ws_json_type_key_valid(v: &Value) -> Result<(), String> {
    match v.get("type") {
        None => Ok(()),
        Some(Value::String(s)) if s.is_empty() => Ok(()),
        Some(Value::String(s)) if s.len() <= MAX_WS_FRAME_TYPE_LEN => Ok(()),
        Some(Value::String(s)) => Err(format!(
            "frame type too long ({} bytes, max {MAX_WS_FRAME_TYPE_LEN})",
            s.len()
        )),
        Some(_) => Err("frame type must be a string".to_string()),
    }
}

fn ws_json_type_str<'a>(v: &'a Value) -> Result<Option<&'a str>, String> {
    ws_json_type_key_valid(v)?;
    Ok(match v.get("type").and_then(|x| x.as_str()) {
        Some(s) if !s.is_empty() => Some(s),
        _ => None,
    })
}

/// Drop oldest unrelated push while waiting for typed `protect` (never evict `protect`).
fn push_prefetch(prefetch: &mut VecDeque<Value>, frame: Value, protect: &str) {
    while prefetch.len() >= MAX_PREFETCHED_PUSH_FRAMES {
        if let Some(pos) = prefetch.iter().position(|v| {
            v.get("type").and_then(|x| x.as_str()) != Some(protect)
        }) {
            prefetch.remove(pos);
        } else {
            prefetch.pop_front();
        }
    }
    prefetch.push_back(frame);
}

fn update_op_nonce_from_response(op_nonce_hex: &mut Option<String>, frame: &Value) {
    if let Some(n) = frame.get("op_nonce_hex").and_then(|v| v.as_str()) {
        if let Ok(bytes) = parse_nonce32(n) {
            let canonical = hex::encode(bytes);
            if op_nonce_hex.as_deref() != Some(canonical.as_str()) {
                *op_nonce_hex = Some(canonical);
            }
        } else {
            native_log::warn(
                "delivery",
                format!("ignored invalid op_nonce_hex in response (kept prior nonce)"),
            );
        }
    }
}

/// Remove the first prefetched frame matching `want` without blocking on the socket.
fn take_typed_from_prefetch(prefetch: &mut VecDeque<Value>, want: &str) -> Option<Value> {
    let pos = prefetch.iter().position(|v| {
        matches!(ws_json_type_str(v), Ok(Some(ty)) if ty == want)
    })?;
    prefetch.remove(pos)
}

async fn wait_delivery_canceled(cancel: Option<&'static AtomicBool>) {
    loop {
        if delivery_canceled(cancel) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The next frame. Gives up when no byte has arrived for `silent_for`, or when one frame takes too long.
async fn ws_read_next(
    read: &mut WsRead,
    arrived: &AtomicU64,
    silent_for: Duration,
    cancel: Option<&'static AtomicBool>,
) -> Result<Option<Result<Message, tokio_tungstenite::tungstenite::Error>>, String> {
    let silent = async {
        let mut seen = arrived.load(Ordering::Relaxed);
        loop {
            tokio::time::sleep(silent_for.min(WS_RESPONSE_FRAME_TIMEOUT)).await;
            let now = arrived.load(Ordering::Relaxed);
            if std::mem::replace(&mut seen, now) == now {
                return;
            }
        }
    };
    tokio::select! {
        biased;
        frame = read.next() => Ok(frame),
        () = wait_delivery_canceled(cancel), if cancel.is_some() => Err("delivery stopped".into()),
        () = silent => Err("the server no longer answers".into()),
        () = tokio::time::sleep(WS_RESPONSE_FRAME_TIMEOUT) => {
            Err(format!("timed out waiting for ws frame ({}s)", WS_RESPONSE_FRAME_TIMEOUT.as_secs()))
        }
    }
}

async fn recv_until_type(
    read: &mut WsRead,
    write: &mut WsWrite,
    want: &str,
    meanwhile: &mut Meanwhile,
    cancel: Option<&'static AtomicBool>,
) -> Result<Value, String> {
    for _ in 0..128 {
        if let Some(v) = take_typed_from_prefetch(&mut meanwhile.frames, want) {
            return Ok(v);
        }
        if delivery_canceled(cancel) {
            return Err("delivery stopped".into());
        }
        let msg = match ws_read_next(read, &meanwhile.arrived, meanwhile.silent_for, cancel).await? {
            Some(Ok(m)) => m,
            Some(Err(e)) => return Err(format!("ws read: {e}")),
            None => return Err("ws closed while waiting for response".to_string()),
        };
        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Ping(p) => {
                write
                    .send(Message::Pong(p))
                    .await
                    .map_err(|e| format!("ws pong: {e}"))?;
                continue;
            }
            Message::Pong(p) => {
                meanwhile.note_pong(&p);
                continue;
            }
            Message::Binary(_) => return Err("ws binary frame".to_string()),
            Message::Close(_) => return Err("ws closed".to_string()),
            _ => continue,
        };
        let v = parse_ws_json_text(&text)?;
        let ty = ws_json_type_str(&v)?.unwrap_or("");
        if ty == "error" {
            if let Some(block) = v.get("block") {
                crate::account_block::learned_meanwhile(block);
            }
            return Err(v
                .get("message")
                .and_then(|x| x.as_str())
                .unwrap_or("delivery error")
                .to_string());
        }
        if ty == want {
            return Ok(v);
        }
        if !ty.is_empty() {
            push_prefetch(&mut meanwhile.frames, v, want);
        }
    }
    Err(format!("too many unrelated frames waiting for {want}"))
}

fn parse_nonce32(hex_s: &str) -> Result<[u8; 32], String> {
    let s = hex_s.trim();
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("nonce must be 32 bytes hex".to_string());
    }
    let bytes = hex::decode(s).map_err(|e| format!("nonce: {e}"))?;
    bytes
        .try_into()
        .map_err(|_| "nonce must be 32 bytes".to_string())
}

/// Wait before a receipt that failed is sent again: 1 s, doubling up to about 8 minutes. The server
/// may refuse one for good, such as for a message that never went through it.
pub(crate) fn receipt_retry_wait_ms(failed_tries: u32) -> i64 {
    1_000 << failed_tries.min(9)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Runs delivery I/O on a dedicated std thread (safe from the delivery worker tokio runtime).
fn on_delivery_io_thread<F, T>(f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    std::thread::Builder::new()
        .name("delivery_io".into())
        .spawn(f)
        .map_err(|e| format!("spawn delivery_io: {e}"))?
        .join()
        .map_err(|_| "delivery_io thread panicked".to_string())?
}

/// A text on its way to the mailbox.
pub(crate) struct TextUpload {
    pub message_id: String,
    pub text: String,
    pub about: Option<crate::chat_about::About>,
    pub written_at_ms: i64,
}

/// A connection through Tor stays open this long for the next text: a new one takes seconds there,
/// by meek more than ten. Shorter than the minute in which the server expects the next upload.
const KEPT_FOR_NEXT_TEXT: Duration = Duration::from_secs(40);
/// What arrives in that time is for the worker's connection, and comes there too. No more than this
/// may come twice.
const KEPT_AT_MOST_BYTES: u64 = 64 * 1024;
/// A kept connection may have died without a sign. Then the text goes again on a new one.
const KEPT_ANSWER: Duration = Duration::from_secs(30);

/// Upload texts for one person over one short-lived connection, one after another. `next` gives
/// the text to send, and is told whether it will be asked again if there is none; `done` gets the
/// result and says whether to go on. An error when connecting belongs to the first text.
pub(crate) fn blocking_upload_texts(
    url: &str,
    recipient_wire: &str,
    next: impl FnMut(bool) -> Option<TextUpload> + Send + 'static,
    done: impl FnMut(TextUpload, Result<Value, String>) -> bool + Send + 'static,
) -> Result<(), String> {
    let ws_url = ws_url_from_base(url);
    let recipient_wire = recipient_wire.to_string();
    on_delivery_io_thread(move || {
        crate::rustls_init::ensure_rustls_crypto_provider();
        let ident = unlocked_identity_clone().map_err(|e| e.to_string())?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio: {e}"))?;
        rt.block_on(async {
            let session = connect_and_auth(&ws_url, &ident, None).await;
            let through_tor = session.as_ref().is_ok_and(|s| s.way.socks().is_some());
            let kept = if through_tor { KEPT_FOR_NEXT_TEXT } else { Duration::ZERO };
            send_texts(session, &ws_url, &ident, &recipient_wire, kept, next, done).await;
        });
        Ok(())
    })
}

pub(crate) async fn send_texts(
    mut session: Result<DeliverySession, String>,
    ws_url: &str,
    ident: &crate::DecryptedIdentity,
    recipient_wire: &str,
    kept: Duration,
    mut next: impl FnMut(bool) -> Option<TextUpload>,
    mut done: impl FnMut(TextUpload, Result<Value, String>) -> bool,
) {
    let mut longest = Duration::MAX;
    loop {
        let keep = !kept.is_zero() && session.is_ok();
        let mut text = next(keep);
        if text.is_none() && keep {
            longest = KEPT_ANSWER;
            text = match &mut session {
                Ok(s) => next_text_on(s, ws_url, ident, kept, &mut next).await,
                Err(_) => None,
            };
            if text.is_none() {
                // Written in this very moment: not on a connection that was just given up.
                if let Some(late) = next(false) {
                    done(late, Err("the connection was no longer kept".into()));
                }
                return;
            }
        }
        let Some(t) = text else { return };
        let sent = match &mut session {
            Ok(s) => {
                let upload =
                    s.upload_text(ident, &t.message_id, recipient_wire, &t.text, t.about.as_ref(), t.written_at_ms, None);
                tokio::time::timeout(longest, upload)
                    .await
                    .unwrap_or_else(|_| Err("no answer on the kept connection".into()))
            }
            Err(e) => Err(e.clone()),
        };
        if !done(t, sent) {
            return;
        }
    }
}

/// The next text within `kept`; `None` once `session` is of no use for one any more.
async fn next_text_on(
    session: &mut DeliverySession,
    ws_url: &str,
    ident: &crate::DecryptedIdentity,
    kept: Duration,
    next: &mut impl FnMut(bool) -> Option<TextUpload>,
) -> Option<TextUpload> {
    let until = std::time::Instant::now() + kept;
    let (arrived, doubts) = (session.arrived(), crate::background::doubts());
    let whose = ident.identity_wire();
    loop {
        let same_account = unlocked_identity_clone().is_ok_and(|now| now.identity_wire() == whose);
        if !same_account
            || std::time::Instant::now() >= until
            || session.arrived() - arrived > KEPT_AT_MOST_BYTES
            || crate::background::doubts() != doubts
            || session.has_a_better_way(ws_url)
        {
            return None;
        }
        if let Some(t) = next(true) {
            return Some(t);
        }
        // Not confirmed here, so the worker's connection keeps what comes.
        if let Ok(Err(_)) = tokio::time::timeout(Duration::from_millis(200), session.recv_push()).await {
            return None;
        }
    }
}

pub fn blocking_upload_voice(
    url: &str,
    recipient_wire: &str,
    duration_ms: u32,
    opus_blob: &[u8],
    message_id: &str,
    written_at_ms: i64,
    ttl_secs: Option<u64>,
) -> Result<Value, String> {
    let url = url.to_string();
    let recipient_wire = recipient_wire.to_string();
    let opus_blob = opus_blob.to_vec();
    let message_id = message_id.to_string();
    on_delivery_io_thread(move || {
        crate::rustls_init::ensure_rustls_crypto_provider();
        let ws_url = ws_url_from_base(&url);
        let ident = unlocked_identity_clone().map_err(|e| e.to_string())?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio: {e}"))?;
        rt.block_on(async {
            let mut session = connect_and_auth(&ws_url, &ident, None).await?;
            session
                .upload_voice(
                    &ident,
                    &message_id,
                    &recipient_wire,
                    duration_ms,
                    &opus_blob,
                    written_at_ms,
                    ttl_secs,
                )
                .await
        })
    })
}

pub fn blocking_upload_attachment(
    url: &str,
    recipient_wire: &str,
    inner: &crate::attach_v1::AttachmentInner,
    message_id: &str,
    written_at_ms: i64,
    ttl_secs: Option<u64>,
) -> Result<Value, String> {
    let url = url.to_string();
    let recipient_wire = recipient_wire.to_string();
    let inner = inner.clone();
    let message_id = message_id.to_string();
    on_delivery_io_thread(move || {
        crate::rustls_init::ensure_rustls_crypto_provider();
        let ws_url = ws_url_from_base(&url);
        let ident = unlocked_identity_clone().map_err(|e| e.to_string())?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio: {e}"))?;
        rt.block_on(async {
            let mut session = connect_and_auth(&ws_url, &ident, None).await?;
            session
                .upload_attachment(&ident, &message_id, &recipient_wire, &inner, written_at_ms, ttl_secs)
                .await
        })
    })
}

pub fn blocking_upload_history(
    url: &str,
    recipient_wire: &str,
    question: &str,
    rows: Vec<Value>,
    message_id: &str,
) -> Result<Value, String> {
    let ws_url = ws_url_from_base(url);
    let recipient_wire = recipient_wire.to_string();
    let question = question.to_string();
    let message_id = message_id.to_string();
    on_delivery_io_thread(move || {
        crate::rustls_init::ensure_rustls_crypto_provider();
        let ident = unlocked_identity_clone().map_err(|e| e.to_string())?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio: {e}"))?;
        rt.block_on(async {
            let mut session = connect_and_auth(&ws_url, &ident, None).await?;
            session.upload_history(&ident, &message_id, &recipient_wire, &question, &rows).await
        })
    })
}

pub(crate) fn blocking_upload_missed_call(
    url: &str,
    recipient_wire: &str,
    call: &crate::call_history::MissedCall,
    ttl_secs: u64,
) -> Result<Value, String> {
    let ws_url = ws_url_from_base(url);
    let (recipient_wire, call) = (recipient_wire.to_string(), call.clone());
    on_delivery_io_thread(move || {
        crate::rustls_init::ensure_rustls_crypto_provider();
        let ident = unlocked_identity_clone().map_err(|e| e.to_string())?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio: {e}"))?;
        rt.block_on(async {
            let mut session = connect_and_auth(&ws_url, &ident, None).await?;
            // The mailbox sees this id, so it is a new one that says nothing of a call. A note that
            // is sent twice counts once: the call's own id is inside.
            let message_id = crate::connect::new_msg_id_for_ffi();
            let envelope = crate::delivery_msg_v1::build_missed_call_envelope(
                &ident, &message_id, &recipient_wire, &call, now_ms(),
            )?;
            session.upload_envelope(&ident, envelope, false, Some(ttl_secs)).await
        })
    })
}

fn block_frame(block: &crate::account_block::Statement) -> Result<Value, String> {
    let mut frame = serde_json::to_value(block).map_err(|e| e.to_string())?;
    frame["type"] = json!("account.block");
    Ok(frame)
}

/// Block an account without signing in to it. What waits for its contacts is erased.
pub(crate) fn blocking_send_block(url: &str, block: &crate::account_block::Statement) -> Result<(), String> {
    let (ws_url, frame) = (ws_url_from_base(url), block_frame(block)?);
    on_delivery_io_thread(move || {
        crate::rustls_init::ensure_rustls_crypto_provider();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| format!("tokio: {e}"))?;
        rt.block_on(send_block(&ws_url, &frame))
    })
}

async fn send_block(ws_url: &str, frame: &Value) -> Result<(), String> {
    let arrived = Arc::default();
    let (ws, way) = open_ws(ws_url, &arrived).await.map_err(|e| format!("ws connect: {e}"))?;
    let (mut write, mut read) = ws.split();
    let silent_for = if way.socks().is_some() { SILENT_FOR_TOR } else { SILENT_FOR };
    let mut meanwhile = Meanwhile { arrived, silent_for, ..Default::default() };
    write.send(Message::Text(frame.to_string().into())).await.map_err(|e| format!("ws send: {e}"))?;
    recv_until_type(&mut read, &mut write, "account.block.ok", &mut meanwhile, None).await.map(drop)
}

/// Tell the contacts, for at most `telling`, and then block the account. Their messages stay in the
/// mailbox, everything else of the account goes.
pub(crate) fn blocking_block(
    url: &str,
    ident: &crate::DecryptedIdentity,
    block: &crate::account_block::Statement,
    notices: Vec<crate::account_block::Notice>,
    telling: Duration,
) -> Result<(), String> {
    /// The mailbox takes no longer list.
    const MOST_KEPT: usize = 5_000;
    let (ws_url, ident, frame) = (ws_url_from_base(url), ident.clone(), block_frame(block)?);
    on_delivery_io_thread(move || {
        crate::rustls_init::ensure_rustls_crypto_provider();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| format!("tokio: {e}"))?;
        rt.block_on(async {
            let mut session = connect_and_auth(&ws_url, &ident, None).await?;
            if !session.can_block {
                // Nobody is told of a block that the server can't do yet.
                return Err("the mailbox doesn't know blocked accounts".into());
            }
            let (until, mut keep) = (std::time::Instant::now() + telling, Vec::new());
            for n in notices.iter().take(MOST_KEPT) {
                if std::time::Instant::now() >= until {
                    break;
                }
                let sent = session
                    .upload_text(&ident, &n.message_id, &n.recipient_wire, &n.text, Some(&n.about), now_ms(), None)
                    .await;
                match sent {
                    Ok(_) => keep.push(n.message_id.clone()),
                    Err(e) => native_log::debug("delivery", format!("a contact was not told: {e}")),
                }
            }
            let mut with_kept = frame.clone();
            with_kept["keep"] = json!(keep);
            let blocked = match session.tell(&with_kept).await {
                Ok(()) => session.answer("account.block.ok").await.map(drop),
                Err(e) => Err(e),
            };
            if let Err(e) = blocked {
                native_log::warn("delivery", format!("blocking on a new connection: {e}"));
                send_block(&ws_url, &frame).await?;
            }
            Ok(())
        })
    })
}

/// The mailbox keeps 8,192 waiting messages of one person and refuses every further one, chats too.
/// So a status never takes more than part of it.
const MOST_TOLD_A_STATUS: usize = 5_000;
/// Between two people. The mailbox takes 200 messages a second from one connection, and has others
/// to serve.
const STATUS_PAUSE: std::time::Duration = std::time::Duration::from_millis(100);

/// The same for every status to one person, so that a new one takes the place of one that is still
/// waiting in the mailbox.
fn availability_id(recipient: &str) -> String {
    format!("avail-{}", &recipient[recipient.len().saturating_sub(24)..])
}

/// Tell the people of `to` a status, one after another over one connection, while `current` holds.
/// Slowly, so that nothing else has to wait. Returns how many did not get it into their mailbox. An
/// error when there is no connection.
pub(crate) fn blocking_upload_availability(
    url: &str,
    to: &[String],
    status: &str,
    updated_at_ms: i64,
    ttl_secs: u64,
    current: impl Fn() -> bool,
) -> Result<usize, String> {
    crate::rustls_init::ensure_rustls_crypto_provider();
    let ws_url = ws_url_from_base(url);
    let ident = unlocked_identity_clone().map_err(|e| e.to_string())?;
    let me = ident.identity_wire();
    // It takes minutes: the account may be locked or another one by then.
    let current = || current() && unlocked_identity_clone().is_ok_and(|i| i.identity_wire() == me);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("tokio: {e}"))?;
    rt.block_on(upload_availability_to_all(&ws_url, &ident, to, status, updated_at_ms, ttl_secs, current))
}

pub(crate) async fn upload_availability_to_all(
    ws_url: &str,
    ident: &crate::DecryptedIdentity,
    to: &[String],
    status: &str,
    updated_at_ms: i64,
    ttl_secs: u64,
    current: impl Fn() -> bool,
) -> Result<usize, String> {
    /// Then the mailbox takes none, and each try costs a new connection.
    const MOST_IN_A_ROW: usize = 5;
    let (mut failed, mut in_a_row) = (to.len().saturating_sub(MOST_TOLD_A_STATUS), 0);
    let to = &to[..to.len().min(MOST_TOLD_A_STATUS)];
    let mut session = None;
    for (n, recipient) in to.iter().enumerate() {
        if n > 0 {
            tokio::time::sleep(STATUS_PAUSE).await;
        }
        if !current() {
            break;
        }
        if in_a_row == MOST_IN_A_ROW {
            return Ok(failed + to.len() - n);
        }
        let open = match session.take() {
            Some(open) => open,
            None => connect_and_auth(ws_url, ident, None).await?,
        };
        let open = session.insert(open);
        let sent = open
            .upload_availability(ident, &availability_id(recipient), recipient, status, updated_at_ms, Some(ttl_secs))
            .await;
        in_a_row = if sent.is_err() { in_a_row + 1 } else { 0 };
        if let Err(e) = sent {
            native_log::debug("delivery", format!("availability to {}: {e}", crate::flow_log::short_hex(recipient)));
            failed += 1;
            // The connection may be gone, or out of step.
            session = None;
        }
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    /// Contacts are told first and can still fetch it, whoever asks finds the block, and the account
    /// itself may come in but not write.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_blocked_account_is_known_to_its_contacts_and_writes_to_nobody() {
        use crate::account_block::{Look, Notice, Statement};
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", server.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(server, ghalbol_delivery::app(state)).await });
        let person = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (stolen, contact, other) = (person(), person(), person());

        let block = Statement::sign(&stolen, super::now_ms()).unwrap();
        let notice = Notice {
            message_id: "blocked-contact".into(),
            recipient_wire: contact.identity_wire(),
            text: "told".into(),
            about: block.about().unwrap(),
        };
        let (at, ident, signed) = (url.clone(), stolen.clone(), block.clone());
        let long = std::time::Duration::from_secs(20);
        tokio::task::spawn_blocking(move || super::blocking_block(&at, &ident, &signed, vec![notice], long))
            .await
            .unwrap()
            .expect("blocked");

        let mut hers = super::connect_and_auth(&url, &contact, None).await.unwrap();
        let waiting = hers.recv_push().await.unwrap().expect("the notice");
        assert_eq!(waiting["message_id"], "blocked-contact", "{waiting}");
        let look = Look::about(&[stolen.identity_wire(), other.identity_wire()]);
        let found = hers.find_blocked(&look).await.unwrap();
        assert_eq!(found.iter().filter_map(Statement::checked).collect::<Vec<_>>(), [block.clone()]);

        let mut theirs = super::connect_and_auth(&url, &stolen, None).await.expect("may still fetch");
        let (to, now) = (contact.identity_wire(), super::now_ms());
        let refused = theirs.upload_text(&stolen, "late", &to, "hello", None, now, None).await;
        assert_eq!(refused.unwrap_err(), "forbidden: account blocked");

        // Once more, from someone who has only the key.
        tokio::task::spawn_blocking(move || super::blocking_send_block(&url, &block)).await.unwrap().expect("again");
    }

    /// The way taken earlier swallows everything, the usual one is free, and calls use it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dead_other_way_does_not_hold_up_texts_while_calls_get_through() {
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let server = tokio::net::TcpListener::bind("127.0.0.77:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(server, ghalbol_delivery::app(state)).await });
        let dead = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tor = super::Way::Tor(dead.local_addr().unwrap());
        // This machine, by an address that no other test uses, and a neighbour of the same owner.
        let (mail, calls) = ("127.0.0.77", "calls.0.0.77");
        let url = format!("ws://{mail}:{port}/v1/ws");
        let open = async || {
            crate::reachability::took(mail, port, tor);
            let arrived = Default::default();
            let opening = super::open_ws(&url, &arrived);
            tokio::time::timeout(std::time::Duration::from_secs(10), opening).await
        };
        assert!(open().await.is_err(), "nothing speaks for the usual way: it is not tried beside");
        crate::reachability::direct_works(calls);
        let (_, way) = open().await.expect("soon").unwrap();
        assert_eq!(way, super::Way::Direct);
        assert_eq!(crate::reachability::way(mail), super::Way::Direct);
    }

    use std::collections::VecDeque;

    use serde_json::json;

    use super::{
        delivery_ws_reconnect_backoff_step, parse_nonce32, parse_ws_json_text, push_prefetch,
        take_typed_from_prefetch, update_op_nonce_from_response, ws_json_type_key_valid,
        ws_url_from_base, DELIVERY_WS_RECONNECT_BACKOFF_CAP_SECS, MAX_PREFETCHED_PUSH_FRAMES,
        MAX_WS_FRAME_TYPE_LEN, MAX_WS_TEXT_FRAME_BYTES, Meanwhile,
    };

    #[test]
    fn only_the_answer_to_the_last_ping_counts() {
        let mut meanwhile = Meanwhile { pinged: 2, ..Default::default() };
        meanwhile.note_pong(&1u64.to_be_bytes());
        assert!(!meanwhile.ponged);
        meanwhile.note_pong(&2u64.to_be_bytes());
        assert!(meanwhile.ponged);
    }

    #[test]
    fn take_typed_from_prefetch_returns_matching_without_socket() {
        let mut q = VecDeque::from([
            json!({"type": "message.inbound", "message_id": "a"}),
            json!({"type": "inbox.ack.ok", "message_id": "a"}),
        ]);
        let ack = take_typed_from_prefetch(&mut q, "inbox.ack.ok").expect("found");
        assert_eq!(
            ack.get("type").and_then(|v| v.as_str()),
            Some("inbox.ack.ok")
        );
        assert_eq!(q.len(), 1);
        assert!(take_typed_from_prefetch(&mut q, "inbox.ack.ok").is_none());
    }

    #[test]
    fn update_op_nonce_ignores_invalid_hex() {
        let mut nonce = Some("ab".repeat(32));
        let bad = json!({"op_nonce_hex": "not-hex"});
        update_op_nonce_from_response(&mut nonce, &bad);
        assert_eq!(nonce.as_deref(), Some("ab".repeat(32).as_str()));
        let good = json!({"op_nonce_hex": "CD".repeat(32)});
        update_op_nonce_from_response(&mut nonce, &good);
        assert_eq!(nonce.as_deref(), Some("cd".repeat(32).as_str()));
        update_op_nonce_from_response(&mut nonce, &good);
        assert_eq!(nonce.as_deref(), Some("cd".repeat(32).as_str()), "idempotent");
    }

    #[test]
    fn ws_url_from_base_appends_v1_ws() {
        assert_eq!(
            ws_url_from_base("wss://delivery.ghalbol.com:55003"),
            "wss://delivery.ghalbol.com:55003/v1/ws"
        );
        assert_eq!(
            ws_url_from_base("wss://delivery.ghalbol.com:55003/v1/ws"),
            "wss://delivery.ghalbol.com:55003/v1/ws"
        );
    }

    #[test]
    fn parse_nonce32_rejects_wrong_length_and_non_hex() {
        assert!(parse_nonce32("ab").is_err());
        assert!(parse_nonce32(&"g".repeat(64)).is_err());
        assert!(parse_nonce32(&"a".repeat(128)).is_err());
        let ok = parse_nonce32(&"ab".repeat(32)).unwrap();
        assert_eq!(ok.len(), 32);
    }

    #[test]
    fn parse_ws_json_rejects_oversized_non_object_and_malformed() {
        assert!(parse_ws_json_text(&"{").is_err());
        assert!(parse_ws_json_text("[]").is_err());
        assert!(parse_ws_json_text("\"x\"").is_err());
        let big = "x".repeat(MAX_WS_TEXT_FRAME_BYTES + 1);
        assert!(parse_ws_json_text(&big).is_err());
        let ok = parse_ws_json_text(r#"{"type":"ping"}"#).unwrap();
        assert_eq!(ok.get("type").and_then(|v| v.as_str()), Some("ping"));
    }

    #[test]
    fn push_prefetch_evicts_oldest_at_cap() {
        let mut q = VecDeque::new();
        for i in 0..MAX_PREFETCHED_PUSH_FRAMES + 3 {
            push_prefetch(&mut q, json!({"type": "message.inbound", "n": i}), "inbox.ack.ok");
        }
        assert_eq!(q.len(), MAX_PREFETCHED_PUSH_FRAMES);
        assert_eq!(q.front().and_then(|v| v.get("n")).and_then(|v| v.as_u64()), Some(3));
        assert_eq!(q.back().and_then(|v| v.get("n")).and_then(|v| v.as_u64()), Some(514));
    }

    #[test]
    fn push_prefetch_under_typed_wait_keeps_protected_type() {
        let mut q = VecDeque::new();
        push_prefetch(
            &mut q,
            json!({"type": "inbox.ack.ok", "message_id": "keep"}),
            "inbox.ack.ok",
        );
        for i in 0..MAX_PREFETCHED_PUSH_FRAMES + 5 {
            push_prefetch(
                &mut q,
                json!({"type": "message.inbound", "n": i}),
                "inbox.ack.ok",
            );
        }
        assert_eq!(q.len(), MAX_PREFETCHED_PUSH_FRAMES);
        assert!(
            q.iter()
                .any(|v| v.get("message_id").and_then(|x| x.as_str()) == Some("keep")),
            "must not evict typed ack while waiting for inbox.ack.ok"
        );
    }

    #[test]
    fn parse_ws_json_rejects_non_object_without_full_parse() {
        let junk = " ".repeat(4096) + "[]";
        let err = parse_ws_json_text(&junk).unwrap_err();
        assert_eq!(err, "ws json must be an object");
    }

    #[test]
    fn parse_nonce32_accepts_trimmed_hex() {
        let inner = "ab".repeat(32);
        let padded = format!("  {inner}  ");
        assert_eq!(parse_nonce32(&padded).unwrap(), parse_nonce32(&inner).unwrap());
    }

    #[test]
    fn ws_url_from_base_rejects_blank_base() {
        assert_eq!(ws_url_from_base("   "), "");
        assert_eq!(
            ws_url_from_base("  wss://h.example/  "),
            "wss://h.example/v1/ws"
        );
    }

    #[test]
    fn delivery_ws_reconnect_backoff_from_zero() {
        assert_eq!(delivery_ws_reconnect_backoff_step(0), (0, 0));
    }

    #[test]
    fn ws_json_type_rejects_non_string_and_oversized() {
        assert!(ws_json_type_key_valid(&json!({"type": 1})).is_err());
        assert!(ws_json_type_key_valid(&json!({"type": []})).is_err());
        let long = "a".repeat(MAX_WS_FRAME_TYPE_LEN + 1);
        assert!(ws_json_type_key_valid(&json!({"type": long})).is_err());
        assert!(ws_json_type_key_valid(&json!({"type": "inbox.ack.ok"})).is_ok());
        assert!(parse_ws_json_text(&format!(r#"{{"type":"{long}"}}"#)).is_err());
    }

    #[test]
    fn delivery_ws_reconnect_backoff_doubles_to_cap() {
        assert_eq!(delivery_ws_reconnect_backoff_step(1), (1, 2));
        assert_eq!(
            delivery_ws_reconnect_backoff_step(32),
            (32, DELIVERY_WS_RECONNECT_BACKOFF_CAP_SECS)
        );
        assert_eq!(
            delivery_ws_reconnect_backoff_step(DELIVERY_WS_RECONNECT_BACKOFF_CAP_SECS),
            (
                DELIVERY_WS_RECONNECT_BACKOFF_CAP_SECS,
                DELIVERY_WS_RECONNECT_BACKOFF_CAP_SECS
            )
        );
    }

    #[test]
    fn inbox_ack_ok_behind_prefetched_inbound_resumes_from_queue() {
        let mut q = VecDeque::new();
        push_prefetch(
            &mut q,
            json!({"type": "message.inbound", "message_id": "push-1"}),
            "inbox.ack.ok",
        );
        push_prefetch(
            &mut q,
            json!({"type": "message.inbound", "message_id": "push-2"}),
            "inbox.ack.ok",
        );
        push_prefetch(
            &mut q,
            json!({"type": "inbox.ack.ok", "message_id": "mid-ack"}),
            "inbox.ack.ok",
        );
        let ack = take_typed_from_prefetch(&mut q, "inbox.ack.ok").expect("ack in prefetch");
        assert_eq!(
            ack.get("message_id").and_then(|v| v.as_str()),
            Some("mid-ack")
        );
        assert_eq!(q.len(), 2, "inbound pushes remain for recv_push");
    }
}
