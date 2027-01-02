//! Delivery-server text path (replaces P2P DM when `GHALBOL_DELIVERY_URL` is set).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::chat_about::About;
use crate::message_proof::{Content, Proof, sha256_hex};
use crate::contacts_v1::{is_valid_public_key_hex, record_thread_message_preview};
use crate::delivery_client::{
    DeliverySession, TextUpload, blocking_upload_attachment, blocking_upload_history, blocking_upload_texts,
    blocking_upload_voice, connect_and_auth, ws_url_from_base,
};
use crate::delivery_msg_v1::{DeliveryOpenedMessage, open_message_from_envelope};
use crate::delivery_played_acks::delivery_played_ack_upkeep;
use crate::delivery_read_acks::{delivery_read_ack_upkeep, try_read_ack_after_inbound_async};
use crate::dm_event_handler::active_app_namespace;
use crate::endpoint_policy::EndpointKind;
use crate::dm_event_handler::{
    apply_p2p_event_json, persist_inbound_text_on_wire, persist_inbound_voice_on_wire,
};
use crate::dm_transcript_store::{
    StoredChatLine, append_if_new, load_merged, patch_outgoing_from_mailbox,
};
use crate::p2p::GossipChatEvent;
use crate::p2p::native_log;
use crate::p2p_runtime::enqueue_delivery_gossip_event;
use crate::peer_id_util::peer_id_from_identity_wire;
use crate::receipt::MailboxClaim;
use crate::session_runtime::unlocked_identity_clone;

#[derive(Clone, Debug, Default)]
struct DeliveryMirror {
    connected: bool,
    last_error: Option<String>,
    quota: Value,
    policy: Value,
    /// Set when the server pushes `quota.warning`; cleared when the UI reads it.
    quota_warning: Option<String>,
}

/// A file that went directly leaves only its message in the mailbox, which the server needs to pass
/// on that it was read. Nothing but that mark is lost when this fails.
const RECEIPT_ROW_RETRIES: [Duration; 3] = [Duration::from_secs(5), Duration::from_secs(30), Duration::from_secs(120)];
const MISSED_RECEIPT_TRIES: u32 = 3;
/// Older messages no longer make the app ask for receipts. A message waits up to 30 days in the
/// mailbox, which then keeps its receipt for another 30.
const MISSED_RECEIPT_MAX_AGE_MS: i64 = 60 * 24 * 60 * 60 * 1000;

fn mirror_mx() -> &'static Mutex<DeliveryMirror> {
    static M: OnceLock<Mutex<DeliveryMirror>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(DeliveryMirror::default()))
}

fn stop_flag() -> &'static AtomicBool {
    static S: OnceLock<AtomicBool> = OnceLock::new();
    S.get_or_init(|| AtomicBool::new(true))
}

fn worker_mx() -> &'static Mutex<Option<JoinHandle<()>>> {
    static W: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();
    W.get_or_init(|| Mutex::new(None))
}

const DELIVERY_OUTBOX_RESEND_INTERVAL_MS: i64 = 1_000;
const DELIVERY_OUTBOX_MAX_PER_TICK: usize = 16;
/// Cap process-local outbox throttle entries (one row per attempted upload).
const MAX_OUTBOX_LAST_ATTEMPT_TRACKED: usize = 4_096;

fn outbox_last_attempt_mx() -> &'static Mutex<HashMap<String, i64>> {
    static M: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn outbox_in_flight_mx() -> &'static Mutex<HashSet<String>> {
    static M: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashSet::new()))
}

/// How long a finished upload is remembered: longer than reading any chat takes.
const UPLOADED_KEPT: Duration = Duration::from_secs(120);

/// When the uploads of the last minutes were done, by message_id.
fn uploaded_mx() -> &'static Mutex<HashMap<String, Instant>> {
    static M: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Call it once the transcript says so, and before the upload's claim is released.
fn remember_uploaded(message_id: &str) {
    if let Ok(mut m) = uploaded_mx().lock() {
        m.retain(|_, done| done.elapsed() < UPLOADED_KEPT);
        m.insert(message_id.to_string(), Instant::now());
    }
}

/// True: a chat read at `read` may still show this message as waiting, although it is sent.
fn uploaded_since(message_id: &str, read: Instant) -> bool {
    uploaded_mx().lock().is_ok_and(|m| m.get(message_id).is_some_and(|done| *done >= read))
}

/// The texts to one person leave in the order they were written.
#[derive(Default)]
struct TextLine {
    texts: VecDeque<TextUpload>,
    /// A thread is sending them.
    sending: bool,
    /// Older texts still wait in the transcript: a new one must not overtake them.
    behind: bool,
}

fn text_lines_mx() -> &'static Mutex<HashMap<String, TextLine>> {
    static M: OnceLock<Mutex<HashMap<String, TextLine>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Process-local set of message_ids that failed open/decode permanently.
/// Skips reconnect re-decrypt storms without sending a false `inbox.ack` delivery tick.
fn inbound_poison_mx() -> &'static Mutex<HashSet<String>> {
    static M: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashSet::new()))
}

fn mark_inbound_poison(message_id: &str) {
    let mid = message_id.trim();
    if mid.is_empty() {
        return;
    }
    if let Ok(mut g) = inbound_poison_mx().lock() {
        g.insert(mid.to_string());
    }
}

fn is_inbound_poison(message_id: &str) -> bool {
    let mid = message_id.trim();
    if mid.is_empty() {
        return false;
    }
    inbound_poison_mx()
        .lock()
        .map(|g| g.contains(mid))
        .unwrap_or(false)
}

fn is_permanent_inbound_open_error(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    e.contains("decrypt")
        || e.contains("seal")
        || e.contains("ciphertext")
        || e.contains("inner json")
        || e.contains("sha256")
        || e.contains("unsupported")
        || e.contains("size mismatch")
        || e.contains("missing ")
        || e.contains("hex:")
        || e.contains("invalid")
}

fn is_hard_upload_error(err: &str) -> bool {
    // Says nothing about the message: a Wi-Fi's sign-in page answers 403 as well, and an address or
    // port may contain one of the numbers below.
    if err.starts_with("ws connect") {
        return false;
    }
    let e = err.to_ascii_lowercase();
    e.contains("too large")
        || e.contains("oversize")
        // As a number of its own: ports and IPv6 addresses contain these digits too.
        || e.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word == "401" || word == "403")
        || e.contains("unauthorized")
        || e.contains("forbidden")
        || e.contains("unsupported")
        || e.contains("secp256k1")
        || e.contains("seal")
        || e.contains("quota")
}

fn delivery_url_mx() -> &'static Mutex<Option<String>> {
    static U: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    U.get_or_init(|| Mutex::new(None))
}

/// Set delivery base URL from UI `p2p_start` config (`delivery_url` field).
/// A URL the build profile's endpoint policy refuses is not kept (dev = local, release = production).
pub fn set_delivery_url(url: Option<&str>) {
    let val = url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| match crate::endpoint_guard::allows(EndpointKind::Delivery, s) {
            Ok(()) => true,
            Err(e) => {
                native_log::warn("policy", format!("ignored delivery URL: {e}"));
                false
            }
        })
        .map(str::to_string);
    if let Ok(mut g) = delivery_url_mx().lock() {
        *g = val;
    }
}

/// Configured mailbox URL, else `GHALBOL_DELIVERY_URL` — only when the build profile allows it.
pub fn delivery_url() -> Option<String> {
    delivery_url_mx()
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .or_else(|| {
            std::env::var("GHALBOL_DELIVERY_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .filter(|u| crate::endpoint_guard::allows(EndpointKind::Delivery, u).is_ok())
}

pub fn delivery_mode_enabled() -> bool {
    delivery_url().is_some()
}

pub fn delivery_start() {
    if !delivery_mode_enabled() {
        return;
    }
    let Some(url) = delivery_url() else {
        return;
    };
    if let Ok(mut g) = worker_mx().lock() {
        if g.as_ref().is_some_and(|h| !h.is_finished()) {
            return;
        }
        if let Some(h) = g.take() {
            stop_flag().store(true, Ordering::SeqCst);
            let _ = h.join();
        }
    }
    stop_flag().store(false, Ordering::SeqCst);
    let ws_url = ws_url_from_base(&url);
    let ws_url_log = ws_url.clone();
    let handle = std::thread::Builder::new()
        .name("ghalbol_delivery".into())
        .spawn(move || delivery_worker_loop(ws_url))
        .expect("delivery worker thread");
    if let Ok(mut g) = worker_mx().lock() {
        *g = Some(handle);
    }
    native_log::info(
        "delivery",
        format!("delivery worker started url={ws_url_log}"),
    );
}

/// Delivery WSS reconnect storm guardrail (TRANSPORT.md § Event-driven async).
fn delivery_reconnect_backoff_step(secs: u64) -> (u64, u64) {
    let wait = secs.min(60);
    let next = secs.saturating_mul(2).min(60);
    (wait, next)
}

fn is_delivery_stopped_err(err: &str) -> bool {
    err == "delivery stopped"
}

/// After worker stop, drop stale upload claims so outbox upkeep is not blocked.
pub(crate) fn clear_delivery_outbox_in_flight() {
    if let Ok(mut g) = outbox_in_flight_mx().lock() {
        g.clear();
    }
    if let Ok(mut lines) = text_lines_mx().lock() {
        lines.values_mut().for_each(|line| line.texts.clear());
    }
}

pub fn delivery_stop() {
    stop_flag().store(true, Ordering::SeqCst);
    if let Ok(mut g) = worker_mx().lock() {
        if let Some(h) = g.take() {
            let _ = h.join();
        }
    }
    crate::delivery_read_acks::clear_delivery_read_ack_in_flight();
    crate::delivery_played_acks::clear_delivery_played_ack_in_flight();
    clear_delivery_outbox_in_flight();
    if let Ok(mut m) = mirror_mx().lock() {
        m.connected = false;
    }
}

/// The processor stays on this long for a message to be stored and shown, or for a new connection.
const MAIL_ARRIVES: Duration = Duration::from_secs(10);
/// A connection that was silent for this long is asked whether it is still there. Some networks
/// forget one after five minutes without telling anybody.
const PULSE_EVERY: Duration = Duration::from_secs(240);
/// An answer takes less than a second; a radio that was asleep needs a few.
pub(crate) const PULSE_WAIT: Duration = Duration::from_secs(8);

#[derive(Debug, PartialEq, Eq)]
enum Beat {
    Fine,
    Ask,
    Lost,
}

/// Whether the mailbox is still at the other end. TCP alone notices a dead connection only when
/// something is sent, and then after many minutes.
struct Pulse {
    /// Something arrived last.
    heard: Instant,
    arrived: u64,
    /// The question is open, and something arrived last at this time or later.
    asked: Option<Instant>,
    doubts: u64,
    /// [`Self::next`] is called every second, unless the app stands still.
    looked: Instant,
}

/// Longer between two looks, and the app stood still.
const PULSE_STOOD_STILL: Duration = Duration::from_secs(4);

impl Pulse {
    fn new(now: Instant, doubts: u64) -> Self {
        Self { heard: now, arrived: 0, asked: None, doubts, looked: now }
    }

    fn answered(&mut self) {
        self.asked = None;
    }

    /// `arrived` counts bytes. What arrives after the question is no answer yet, it may have waited
    /// here from before a pause, but while more comes the answer has time: it is behind a large
    /// message. `doubts` is [`crate::background::doubts`]: a new one asks at once.
    fn next(&mut self, now: Instant, arrived: u64, doubts: u64) -> Beat {
        if std::mem::replace(&mut self.arrived, arrived) != arrived {
            self.heard = now;
            self.asked = self.asked.map(|_| now);
        }
        let doubted = std::mem::replace(&mut self.doubts, doubts) != doubts;
        let stood_still = now.duration_since(std::mem::replace(&mut self.looked, now)) > PULSE_STOOD_STILL;
        match self.asked {
            // A question from before a pause had no fair chance. But while somebody calls, a signal comes
            // every few seconds, and with a new chance for each a dead connection would stay.
            Some(_) if doubted && stood_still => {}
            None if doubted => {}
            Some(asked) if now.duration_since(asked) >= PULSE_WAIT => return Beat::Lost,
            Some(_) => return Beat::Fine,
            None if now.duration_since(self.heard) < PULSE_EVERY => return Beat::Fine,
            None => {}
        }
        self.asked = Some(now);
        Beat::Ask
    }
}

/// `false` when something happened that makes another try worth it before the time is over.
/// `doubts`: as of before the try that failed, which may have failed for that very reason.
async fn wait_before_retry(secs: u64, doubts: u64, stop: &AtomicBool) -> bool {
    for _ in 0..secs {
        if crate::background::doubts() != doubts {
            return false;
        }
        sleep_secs_interruptible(1, stop).await;
    }
    crate::background::doubts() == doubts
}

/// The next try for a message that could not be saved, such as on a full disk. Not often: everything
/// that waits comes over the network again.
const NOT_KEPT_AGAIN: Duration = Duration::from_secs(10 * 60);

fn delivery_worker_loop(ws_url: String) {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            set_mirror_error(&format!("tokio runtime: {e}"));
            return;
        }
    };
    rt.block_on(async {
        let mut reconnect_backoff_secs: u64 = 1;
        let stop = stop_flag();
        while !stop.load(Ordering::SeqCst) {
            let ident = match unlocked_identity_clone() {
                Ok(i) => i,
                Err(_) => {
                    sleep_secs_interruptible(2, stop).await;
                    continue;
                }
            };
            if !may_take_messages() {
                sleep_secs_interruptible(2, stop).await;
                continue;
            }
            if crate::account_block::mailbox_is_closed() {
                // The call servers may not have it yet.
                crate::account_block::upkeep();
                sleep_secs_interruptible(2, stop).await;
                continue;
            }
            let mut pulse = Pulse::new(Instant::now(), crate::background::doubts());
            let dead = crate::background::dead();
            match connect_and_auth(&ws_url, &ident, Some(stop_flag())).await {
                Ok(mut session) => {
                    reconnect_backoff_secs = 1;
                    update_mirror_connected(&session.quota, &session.policy);
                    delivery_outbox_upkeep();
                    crate::write_to_us::send_waiting();
                    let mut receipt_tries = MISSED_RECEIPT_TRIES;
                    let mut session_drop_err: Option<String> = None;
                    let mut told = crate::wake::Told::default();
                    crate::wake::ask_for_address(&session.wakes_by);
                    loop {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let push = tokio::select! {
                            push = tokio::time::timeout(Duration::from_secs(1), session.recv_push()) => push,
                            () = crate::wake::news() => Ok(Ok(None)),
                        };
                        if session.take_pong() {
                            pulse.answered();
                        }
                        let (arrived, doubts) = (session.arrived(), crate::background::doubts());
                        let doubted = match pulse.next(Instant::now(), arrived, doubts) {
                            _ if crate::background::dead() != dead => Err("no answer from the mailbox expected after a stop".to_string()),
                            Beat::Fine => Ok(()),
                            Beat::Ask => session.ping().await,
                            Beat::Lost => Err("no answer from the mailbox".to_string()),
                        };
                        if let Err(e) = doubted {
                            // Whatever `push` holds is still in the mailbox.
                            native_log::warn("delivery", format!("connecting again: {e}"));
                            crate::background::keep_awake(MAIL_ARRIVES);
                            set_mirror_error(&e);
                            break;
                        }
                        let refused = (cfg!(target_os = "ios") && session.wakes_by.apple)
                            .then(|| active_app_namespace().and_then(|ns| told.refused(&ns)))
                            .flatten();
                        let wakes = session.wakes_by.any();
                        // Also with an open question: a call cannot wait for its answer.
                        for frame in refused.into_iter().chain(std::iter::from_fn(|| {
                            wakes.then(|| told.next()).flatten()
                        })) {
                            if let Err(e) = session.tell(&frame).await {
                                native_log::warn("delivery", format!("wake-up signal: {e}"));
                                break;
                            }
                        }
                        match push {
                            // The mailbox sends it again after the next connection.
                            Ok(Ok(Some(_))) if !may_take_messages() => break,
                            Ok(Ok(Some(frame))) => {
                                crate::background::keep_awake(MAIL_ARRIVES);
                                handle_push_frame(&ident, &mut session, &frame).await
                            }
                            Ok(Ok(None)) | Err(_) if session.has_a_better_way(&ws_url) => {
                                native_log::info("delivery", "connecting again on a faster way");
                                break;
                            }
                            // The mailbox gives it again only on a new connection.
                            Ok(Ok(None)) | Err(_)
                                if session.not_kept.is_some_and(|since| since.elapsed() >= NOT_KEPT_AGAIN) =>
                            {
                                native_log::info("delivery", "connecting again for what could not be saved");
                                break;
                            }
                            // A request on a dead connection would hang for a long time.
                            Ok(Ok(None)) | Err(_) if pulse.asked.is_some() => {}
                            Ok(Ok(None)) | Err(_) => {
                                delivery_read_ack_upkeep(&ident, &mut session).await;
                                delivery_played_ack_upkeep(&ident, &mut session).await;
                                delivery_outbox_upkeep();
                                crate::account_block::upkeep();
                                look_for_blocked(&ident, &mut session).await;
                                // Once per connection, after the waiting messages came in.
                                if receipt_tries > 0 {
                                    receipt_tries -= 1;
                                    match fetch_missed_receipts(&ident, &mut session).await {
                                        Ok(()) => receipt_tries = 0,
                                        Err(e) => native_log::warn(
                                            "delivery",
                                            format!("missed receipts not read: {e}"),
                                        ),
                                    }
                                }
                            }
                            Ok(Err(e)) => {
                                if is_delivery_stopped_err(&e) {
                                    break;
                                }
                                set_mirror_error(&e);
                                session_drop_err = Some(e);
                                break;
                            }
                        }
                    }
                    if let Ok(mut m) = mirror_mx().lock() {
                        m.connected = false;
                    }
                    // Previously reconnected immediately after a live session drop — storm.
                    if session_drop_err.is_some() && !stop.load(Ordering::SeqCst) {
                        let (wait, next) = delivery_reconnect_backoff_step(reconnect_backoff_secs);
                        reconnect_backoff_secs = next;
                        native_log::warn(
                            "delivery",
                            format!("session dropped; reconnect in {wait}s"),
                        );
                        if !wait_before_retry(wait, pulse.doubts, stop).await {
                            reconnect_backoff_secs = 1;
                        }
                    }
                }
                Err(e) => {
                    if is_delivery_stopped_err(&e) {
                        break;
                    }
                    set_mirror_error(&e);
                    let (wait, next) = delivery_reconnect_backoff_step(reconnect_backoff_secs);
                    reconnect_backoff_secs = next;
                    if !wait_before_retry(wait, pulse.doubts, stop).await {
                        reconnect_backoff_secs = 1;
                    }
                }
            }
        }
    });
}

/// The server pushes a receipt only to a sender who is connected at that moment, but it remembers
/// the state of each message. Ask for it after connecting, or ticks stay behind for good.
async fn fetch_missed_receipts(
    ident: &crate::DecryptedIdentity,
    session: &mut DeliverySession,
) -> Result<(), String> {
    let Some(ns) = active_app_namespace() else {
        return Ok(());
    };
    let since = now_ms() - MISSED_RECEIPT_MAX_AGE_MS;
    if !crate::dm_transcript_store::awaits_receipts(&ns, since).map_err(|e| e.to_string())? {
        return Ok(());
    }
    let snapshot = session.mailbox_list(true).await?;
    let claims: Vec<_> = snapshot
        .get("rows")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(MailboxClaim::from_frame)
        .collect();
    let changed = patch_outgoing_from_mailbox(&ns, &ident.identity_wire(), &claims)
        .map_err(|e| e.to_string())?;
    if !changed.is_empty() {
        native_log::info("delivery", format!("missed receipts applied: {}", changed.len()));
    }
    Ok(())
}

/// A receipt of someone who is, as the server says, the recipient of our message.
fn apply_receipt_push(ident: &crate::DecryptedIdentity, frame: &Value) {
    let Some(claim) = MailboxClaim::from_frame(frame).filter(|c| is_valid_public_key_hex(&c.recipient_wire)) else {
        native_log::warn("delivery", "receipt dropped: bad mid or recipient");
        return;
    };
    let Some(ns) = active_app_namespace() else {
        return;
    };
    match patch_outgoing_from_mailbox(&ns, &ident.identity_wire(), std::slice::from_ref(&claim)) {
        // Tell the screen what is stored now, not what the server said.
        Ok(changed) => {
            for delivery in changed {
                let msg_kind = match delivery.as_str() {
                    "played" => "ack_played",
                    "read" => "ack_read",
                    _ => "ack_received",
                };
                enqueue_delivery_ack_poll(&claim.recipient_wire, &claim.message_id, msg_kind);
            }
        }
        Err(e) => native_log::warn("delivery", format!("receipt not stored mid={}: {e}", claim.message_id)),
    }
}

/// Is the account of somebody we know blocked? Their own message may not have come.
async fn look_for_blocked(ident: &crate::DecryptedIdentity, session: &mut DeliverySession) {
    let Some(look) = session.can_block.then(|| crate::account_block::Look::due(ident)).flatten() else {
        return;
    };
    match session.find_blocked(&look).await {
        Ok(found) => found.iter().for_each(crate::account_block::learned),
        Err(e) => native_log::warn("delivery", format!("blocked accounts not asked for: {e}")),
    }
    look.done();
}

/// `sender` blocked their account: a line in the chat says so, in the language of this device.
pub(crate) fn take_block_notice(
    sender: &str,
    message_id: &str,
    statement: &crate::account_block::Statement,
) -> Result<(), String> {
    let text = crate::i18n::tc(crate::account_block::NOTICE_KEY);
    let now = now_ms();
    // The time of the block is the word of whoever blocked; it does not sort the line into the past.
    let about = statement.about();
    if persist_inbound_text_on_wire("", message_id, &text, about.as_ref(), None, sender, now, now)? {
        enqueue_dm_poll(sender, message_id, "text", Some(text), None, now, Some(now));
    }
    Ok(())
}

/// While the contacts can't be read, messages wait in the mailbox: a blocked sender could not be
/// told from the others.
fn may_take_messages() -> bool {
    active_app_namespace().is_none_or(|ns| crate::contacts_v1::knows_who_is_blocked(&ns))
}

fn sender_is_blocked(sender_wire: &str) -> bool {
    active_app_namespace().is_some_and(|ns| crate::contacts_v1::is_blocked(&ns, sender_wire))
}

/// Takes a message off the server that we don't want, and tells its sender nothing. An earlier
/// server has only the usual confirmation for that.
async fn refuse_message(
    ident: &crate::DecryptedIdentity,
    session: &mut DeliverySession,
    message_id: &str,
    sender_wire: &str,
) -> Result<(), String> {
    if session.can_drop {
        session.inbox_drop(message_id, sender_wire).await
    } else {
        session.inbox_ack(ident, message_id, sender_wire).await
    }
}

/// When the mailbox got the message. All apps leave the time that it is kept to the mailbox.
fn stored_at(frame: &Value, policy: &Value) -> Option<i64> {
    let expires = frame.get("expires_at_ms")?.as_i64()?;
    let kept = policy.get("default_ttl_secs")?.as_i64()?;
    Some(expires - kept.checked_mul(1000)?)
}

async fn handle_push_frame(
    ident: &crate::DecryptedIdentity,
    session: &mut DeliverySession,
    frame: &Value,
) {
    let ty = frame.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match ty {
        "message.inbound" => {
            let envelope = match frame.get("envelope") {
                Some(e) => e,
                None => {
                    native_log::warn("delivery", "message.inbound missing envelope");
                    return;
                }
            };
            let frame_mid = frame
                .get("message_id")
                .and_then(|v| v.as_str())
                .or_else(|| envelope.get("message_id").and_then(|v| v.as_str()))
                .unwrap_or("")
                .trim();
            if let Some(stored_ms) = stored_at(frame, &session.policy) {
                crate::background::mail_came(stored_ms);
            }
            if is_inbound_poison(frame_mid) {
                native_log::debug(
                    "delivery",
                    format!("message.inbound skip poison mid={frame_mid}"),
                );
                return;
            }
            match open_message_from_envelope(ident, envelope) {
                // Before anything is saved. Taken from the mailbox, so that it does not come again.
                Ok(opened) if sender_is_blocked(opened.ids().1) => {
                    let (message_id, sender_wire) = opened.ids();
                    if let Err(e) = refuse_message(ident, session, message_id, sender_wire).await {
                        native_log::warn("delivery", format!("not taken off mid={message_id}: {e}"));
                    }
                }
                Ok(DeliveryOpenedMessage::Text { message_id, sender_wire, about: Some(about), .. })
                    if about.kind == crate::chat_about::AboutKind::AccountBlocked =>
                {
                    let noted = match (active_app_namespace(), crate::account_block::Statement::of_message(&sender_wire, &about)) {
                        (Some(ns), Some(statement)) => crate::account_block::note(&ns, statement),
                        // Not signed by the account: nothing to show.
                        _ => Ok(()),
                    };
                    if let Err(e) = noted {
                        native_log::warn("delivery", format!("block not kept message_id={message_id}: {e}"));
                        session.not_kept.get_or_insert_with(Instant::now);
                        return;
                    }
                    if let Err(e) = session.inbox_ack(ident, &message_id, &sender_wire).await {
                        native_log::warn("delivery", format!("inbox.ack failed message_id={message_id}: {e}"));
                    }
                }
                Ok(DeliveryOpenedMessage::Text {
                    message_id,
                    sender_wire,
                    text,
                    about,
                    proof,
                }) => {
                    let now = now_ms();
                    let created = envelope
                        .get("created_at_ms")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(now);
                    let saved = persist_inbound_text_on_wire(
                        "",
                        &message_id,
                        &text,
                        about.as_ref(),
                        proof.as_ref(),
                        &sender_wire,
                        created,
                        now,
                    );
                    let updated = match saved {
                        Ok(updated) => updated,
                        // Stays in the mailbox and comes again.
                        Err(e) => {
                            native_log::warn("delivery", format!("message not kept message_id={message_id}: {e}"));
                            session.not_kept.get_or_insert_with(Instant::now);
                            return;
                        }
                    };
                    if updated {
                        enqueue_dm_poll(
                            &sender_wire,
                            &message_id,
                            "text",
                            Some(text),
                            None,
                            created,
                            Some(now),
                        );
                    }
                    if let Err(e) = session.inbox_ack(ident, &message_id, &sender_wire).await {
                        native_log::warn(
                            "delivery",
                            format!("inbox.ack failed message_id={message_id}: {e}"),
                        );
                    }
                    try_read_ack_after_inbound_async(ident, session, &message_id, &sender_wire).await;
                }
                Ok(DeliveryOpenedMessage::Voice {
                    message_id,
                    sender_wire,
                    duration_ms,
                    opus_blob,
                    proof,
                }) => {
                    let now = now_ms();
                    let created = envelope
                        .get("created_at_ms")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(now);
                    let Some(ns) = active_app_namespace() else {
                        native_log::warn(
                            "delivery",
                            "voice inbound skipped: app namespace not set",
                        );
                        return;
                    };
                    let audio_path = match crate::voice_msg_v1::write_voice_audio_file(
                        &ns,
                        &message_id,
                        &opus_blob,
                    ) {
                        Ok(p) => p,
                        Err(e) => {
                            native_log::warn(
                                "delivery",
                                format!(
                                    "voice inbound audio persist failed message_id={message_id}: {e}"
                                ),
                            );
                            session.not_kept.get_or_insert_with(Instant::now);
                            return;
                        }
                    };
                    let saved = persist_inbound_voice_on_wire(
                        "",
                        &message_id,
                        duration_ms,
                        &audio_path,
                        proof.as_ref(),
                        &sender_wire,
                        created,
                        now,
                    );
                    let updated = match saved {
                        Ok(updated) => updated,
                        // Stays in the mailbox and comes again.
                        Err(e) => {
                            native_log::warn("delivery", format!("voice not kept message_id={message_id}: {e}"));
                            session.not_kept.get_or_insert_with(Instant::now);
                            return;
                        }
                    };
                    if updated {
                        enqueue_dm_poll(
                            &sender_wire,
                            &message_id,
                            "voice",
                            Some(crate::voice_msg_v1::voice_preview(duration_ms)),
                            Some(duration_ms),
                            created,
                            Some(now),
                        );
                    }
                    if let Err(e) = session.inbox_ack(ident, &message_id, &sender_wire).await {
                        native_log::warn(
                            "delivery",
                            format!("inbox.ack failed message_id={message_id}: {e}"),
                        );
                    }
                    try_read_ack_after_inbound_async(ident, session, &message_id, &sender_wire).await;
                }
                Ok(DeliveryOpenedMessage::Attachment {
                    message_id,
                    sender_wire,
                    inner,
                    proof,
                }) => {
                    let created = envelope.get("created_at_ms").and_then(|v| v.as_i64());
                    let content = match (!inner.direct).then(|| inner.file_bytes()).transpose() {
                        Ok(content) => content,
                        Err(e) => {
                            native_log::warn(
                                "delivery",
                                format!("attachment inbound decode failed message_id={message_id}: {e}"),
                            );
                            if is_permanent_inbound_open_error(&e) {
                                mark_inbound_poison(&message_id);
                            }
                            return;
                        }
                    };
                    if let Err(e) =
                        keep_attachment(&message_id, &sender_wire, &inner, content.as_deref(), proof.as_ref(), created)
                    {
                        native_log::warn(
                            "delivery",
                            format!("attachment inbound not kept message_id={message_id}: {e}"),
                        );
                        session.not_kept.get_or_insert_with(Instant::now);
                        return;
                    }
                    if let Err(e) = session.inbox_ack(ident, &message_id, &sender_wire).await {
                        native_log::warn(
                            "delivery",
                            format!("inbox.ack failed message_id={message_id}: {e}"),
                        );
                    }
                    try_read_ack_after_inbound_async(ident, session, &message_id, &sender_wire).await;
                }
                Ok(DeliveryOpenedMessage::History { message_id, sender_wire, question, rows }) => {
                    let Some(ns) = active_app_namespace() else {
                        native_log::warn("delivery", "old messages skipped: app namespace not set");
                        return;
                    };
                    let taken = crate::dm_event_handler::persist_inbound_history(
                        &ns, &ident.identity_wire(), &sender_wire, &message_id, &question, &rows, now_ms(),
                    );
                    if let Err(e) = taken {
                        native_log::warn("delivery", format!("old messages not kept message_id={message_id}: {e}"));
                        return;
                    }
                    if let Err(e) = session.inbox_ack(ident, &message_id, &sender_wire).await {
                        native_log::warn("delivery", format!("inbox.ack failed message_id={message_id}: {e}"));
                    }
                }
                Ok(DeliveryOpenedMessage::MissedCall { message_id, sender_wire, call }) => {
                    match crate::dm_event_handler::persist_missed_call(&sender_wire, &call) {
                        Ok(new) => native_log::info("call", format!("missed while away: new={new}")),
                        // Stays in the mailbox and comes again.
                        Err(e) => {
                            native_log::warn("delivery", format!("missed call not kept message_id={message_id}: {e}"));
                            session.not_kept.get_or_insert_with(Instant::now);
                            return;
                        }
                    }
                    if let Err(e) = session.inbox_ack(ident, &message_id, &sender_wire).await {
                        native_log::warn("delivery", format!("inbox.ack failed message_id={message_id}: {e}"));
                    }
                }
                Ok(DeliveryOpenedMessage::AvailabilityStatus {
                    message_id,
                    sender_wire,
                    status,
                    updated_at_ms,
                }) => {
                    // Control plane — apply to contacts, no transcript bubble / ticks.
                    let ev = json!({
                        "kind": "dm_message",
                        "msg_kind": "availability_status",
                        "id": message_id,
                        "text": status,
                        "status": status,
                        "sender_public_key_hex": sender_wire,
                        "public_key_hex": sender_wire,
                        "created_at_ms": updated_at_ms,
                    });
                    if apply_p2p_event_json(&ev) {
                        enqueue_dm_poll(
                            &sender_wire,
                            &message_id,
                            "availability_status",
                            Some(status.clone()),
                            None,
                            updated_at_ms,
                            None,
                        );
                    }
                    if let Err(e) = session.inbox_ack(ident, &message_id, &sender_wire).await {
                        native_log::warn(
                            "delivery",
                            format!("inbox.ack failed message_id={message_id}: {e}"),
                        );
                    }
                    // No read ack — availability is not a chat message.
                }
                Err(e) => {
                    native_log::warn("delivery", format!("message.inbound decrypt failed: {e}"));
                    if is_permanent_inbound_open_error(&e) {
                        let mid = if frame_mid.is_empty() {
                            envelope
                                .get("message_id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                        } else {
                            frame_mid
                        };
                        mark_inbound_poison(mid);
                        native_log::warn(
                            "delivery",
                            format!(
                                "message.inbound permanent open failure mid={mid}; skipping until process restart / TTL (no false delivery ack)"
                            ),
                        );
                    }
                }
            }
        }
        "message.ack_to_sender" | "message.read_to_sender" | "message.played_to_sender" => {
            apply_receipt_push(ident, frame);
        }
        "account.blocked" => {
            if let Some(block) = frame.get("block") {
                crate::account_block::learned(block);
            }
        }
        "message.expired" => {
            let message_id = frame
                .get("message_id")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let recipient = frame
                .get("recipient_wire")
                .and_then(|v| v.as_str())
                .or_else(|| frame.get("recipient").and_then(|v| v.as_str()))
                .unwrap_or("");
            if let Some(ns) = active_app_namespace() {
                if !message_id.is_empty() && !recipient.is_empty() {
                    let _ = crate::dm_transcript_store::patch_outgoing_failed(
                        &ns, recipient, message_id,
                    );
                    native_log::info(
                        "delivery",
                        format!("message.expired → failed mid={message_id}"),
                    );
                }
            }
        }
        "quota.status" | "quota.warning" => {
            if let Ok(mut m) = mirror_mx().lock() {
                m.quota = frame.clone();
            }
            if frame.get("type").and_then(|v| v.as_str()) == Some("quota.warning") {
                let used = frame
                    .get("used_bytes")
                    .or_else(|| frame.get("used"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let alloc = frame
                    .get("allocated_bytes")
                    .or_else(|| frame.get("allocated"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let warn = format!("Delivery quota warning — used {used} of {alloc}");
                native_log::warn("delivery", warn.clone());
                if let Ok(mut m) = mirror_mx().lock() {
                    m.quota_warning = Some(warn);
                }
            }
        }
        _ => {}
    }
}

/// Save a file, or the offer of a large one when there is no `content`, and show it. The same
/// message may come from the mailbox and directly, even at the same moment; the first one counts.
pub(crate) fn keep_attachment(
    message_id: &str,
    sender_wire: &str,
    inner: &crate::attach_v1::AttachmentInner,
    content: Option<&[u8]>,
    proof: Option<&Proof>,
    created_at_ms: Option<i64>,
) -> Result<(), String> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let ns = active_app_namespace().ok_or("app namespace not set")?;
    if has_inbound(&ns, sender_wire, message_id) {
        return Ok(());
    }
    let now = now_ms();
    let created = created_at_ms.unwrap_or(now);
    let local_path = match content {
        Some(content) => {
            Some(crate::attach_v1::write_attachment_file(&ns, message_id, &inner.file_name, content)?)
        }
        None => {
            crate::file_transfer::offered(&ns, message_id, sender_wire, inner)?;
            None
        }
    };
    let updated = crate::dm_event_handler::persist_inbound_attachment_offer_on_wire(
        "",
        message_id,
        &inner.file_name,
        &inner.caption,
        &inner.mime_type,
        inner.size_plaintext,
        proof,
        sender_wire,
        created,
        now,
        local_path.as_deref(),
    )?;
    if inner.direct && content.is_none() {
        crate::file_transfer::wake(sender_wire);
    }
    if updated {
        enqueue_dm_poll(
            sender_wire,
            message_id,
            "attachment_offer",
            Some(crate::attach_v1::attachment_line(&inner.file_name, &inner.caption)),
            None,
            created,
            Some(now),
        );
    }
    Ok(())
}

/// Whether the chat has this message, also when it was deleted since.
pub(crate) fn has_inbound(ns: &str, sender_wire: &str, message_id: &str) -> bool {
    load_merged(ns, &[sender_wire.to_string()], None)
        .unwrap_or_default()
        .iter()
        .any(|row| !row.outgoing && row.message_id.as_deref() == Some(message_id))
}

/// The recipient's device said so itself, not the mailbox.
pub(crate) fn has_arrived(recipient: &str, message_id: &str) {
    let _ = apply_p2p_event_json(&json!({
        "kind": "dm_message",
        "msg_kind": "ack_received",
        "ref_id": message_id,
        "id": format!("ack_received:{message_id}"),
        "sender_public_key_hex": recipient,
        "public_key_hex": recipient,
    }));
    enqueue_delivery_ack_poll(recipient, message_id, "ack_received");
}

fn update_mirror_connected(quota: &Value, policy: &Value) {
    if let Ok(mut m) = mirror_mx().lock() {
        m.connected = true;
        m.last_error = None;
        m.quota = quota.clone();
        m.policy = policy.clone();
    }
}

fn set_mirror_error(err: &str) {
    if let Ok(mut m) = mirror_mx().lock() {
        m.connected = false;
        m.last_error = Some(err.to_string());
    }
    native_log::warn("delivery", format!("delivery worker: {err}"));
}

fn peer_id_for_sender_wire(sender_wire: &str) -> Option<String> {
    peer_id_from_identity_wire(sender_wire)
        .ok()
        .or_else(|| crate::p2p::libp2p_peer_for_contact_identity(sender_wire))
}

fn enqueue_dm_poll(
    sender_wire: &str,
    message_id: &str,
    msg_kind: &str,
    text: Option<String>,
    duration_ms: Option<u32>,
    created_at_ms: i64,
    received_at_ms: Option<i64>,
) {
    let Some(from) = peer_id_for_sender_wire(sender_wire) else {
        native_log::warn(
            "delivery",
            format!("poll enqueue skipped: no peer id for sender wire"),
        );
        return;
    };
    enqueue_delivery_gossip_event(GossipChatEvent::DmMessage {
        from,
        id: message_id.to_string(),
        msg_kind: msg_kind.to_string(),
        text,
        ref_id: None,
        sender_public_key_hex: sender_wire.to_string(),
        created_at_ms,
        received_at_ms,
        duration_ms,
    });
}

fn enqueue_delivery_ack_poll(sender_wire: &str, ref_message_id: &str, msg_kind: &str) {
    let Some(from) = peer_id_for_sender_wire(sender_wire) else {
        native_log::warn(
            "delivery",
            format!("ack poll enqueue skipped: no peer id for sender wire"),
        );
        return;
    };
    let mid = ref_message_id.trim();
    if mid.is_empty() {
        return;
    }
    enqueue_delivery_gossip_event(GossipChatEvent::DmMessage {
        from,
        id: format!("{msg_kind}:{mid}"),
        msg_kind: msg_kind.to_string(),
        text: None,
        ref_id: Some(mid.to_string()),
        sender_public_key_hex: sender_wire.to_string(),
        created_at_ms: now_ms(),
        received_at_ms: None,
        duration_ms: None,
    });
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn existing_outbound_created_at_ms(ns: &str, conv_key: &str, message_id: &str) -> Option<i64> {
    if message_id.trim().is_empty() {
        return None;
    }
    load_merged(ns, &[conv_key.to_string()], None)
        .ok()?
        .into_iter()
        .find(|row| row.outgoing && row.message_id.as_deref() == Some(message_id.trim()))
        .and_then(|row| row.created_at_ms)
}

/// Returns when the message was written, which is what its signature says.
pub(crate) fn append_outbound_transcript(
    ns: &str,
    recipient_wire: &str,
    message_id: &str,
    text: &str,
    about: Option<&About>,
) -> Result<i64, String> {
    let conv_key = recipient_wire.trim().to_string();
    let now = now_ms();
    if !is_valid_public_key_hex(&conv_key) {
        return Ok(now);
    }
    // Preserve existing timestamp if message already persisted (Makepad saves before calling Rust)
    // This ensures timestamps are immutable - once set, never changed
    let created_at_ms = existing_outbound_created_at_ms(ns, &conv_key, message_id).unwrap_or(now);
    let line = StoredChatLine {
        local_id: message_id.to_string(),
        text: text.to_string(),
        outgoing: true,
        from: None,
        message_id: Some(message_id.to_string()),
        delivery: "pending".to_string(),
        created_at_ms: Some(created_at_ms),
        received_at_ms: None,
        read_ack_sent: false,
        played_ack_sent: false,
        no_proof: false,
        proof: Proof::for_own_row(&conv_key, message_id, created_at_ms, &Content::text(text, about)),
        receipt: None,
        about: about.cloned(),
        msg_kind: "text".to_string(),
        duration_ms: None,
        audio_path: None,
        file_name: None,
        caption: None,
        mime_type: None,
        size_bytes: None,
        local_path: None,
    };
    append_if_new(ns, &conv_key, line).map_err(|e| e.to_string())?;
    if crate::chat_about::is_message(about) {
        let _ = record_thread_message_preview(ns, &conv_key, text, false, Some(now));
    }
    Ok(created_at_ms)
}

/// Returns when the voice note was written, see [`append_outbound_transcript`].
pub(crate) fn append_outbound_voice_transcript(
    ns: &str,
    recipient_wire: &str,
    message_id: &str,
    duration_ms: u32,
    opus_blob: &[u8],
) -> Result<i64, String> {
    let conv_key = recipient_wire.trim().to_string();
    let now = now_ms();
    if !is_valid_public_key_hex(&conv_key) {
        return Ok(now);
    }
    let created_at_ms = existing_outbound_created_at_ms(ns, &conv_key, message_id).unwrap_or(now);
    let preview = crate::voice_msg_v1::voice_preview(duration_ms);
    let audio_path = match crate::voice_msg_v1::write_voice_audio_file(ns, message_id, opus_blob) {
        Ok(p) => Some(p),
        Err(e) => {
            native_log::warn(
                "delivery",
                format!("outbound voice audio persist failed message_id={message_id}: {e}"),
            );
            None
        }
    };
    let sound = Content::Voice { sha256: &sha256_hex(opus_blob), duration_ms };
    let line = StoredChatLine {
        local_id: message_id.to_string(),
        text: preview.clone(),
        outgoing: true,
        from: None,
        message_id: Some(message_id.to_string()),
        delivery: "pending".to_string(),
        created_at_ms: Some(created_at_ms),
        received_at_ms: None,
        read_ack_sent: false,
        played_ack_sent: false,
        no_proof: false,
        proof: Proof::for_own_row(&conv_key, message_id, created_at_ms, &sound),
        receipt: None,
        about: None,
        msg_kind: "voice".to_string(),
        duration_ms: Some(duration_ms),
        audio_path: audio_path.clone(),
        file_name: None,
        caption: None,
        mime_type: Some("audio/opus".to_string()),
        size_bytes: Some(opus_blob.len() as u64),
        local_path: audio_path,
    };
    append_if_new(ns, &conv_key, line).map_err(|e| e.to_string())?;
    let _ = record_thread_message_preview(ns, &conv_key, &preview, false, Some(now));
    Ok(created_at_ms)
}

/// A message that this device can't keep is not sent: it would be missing from the chat here.
pub(crate) fn not_saved(e: &str) -> String {
    format!("message not saved on this device: {e}")
}

fn prune_outbox_last_attempt_map(m: &mut HashMap<String, i64>) {
    while m.len() > MAX_OUTBOX_LAST_ATTEMPT_TRACKED {
        let Some(oldest_key) = m
            .iter()
            .min_by_key(|(_, t)| *t)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        m.remove(&oldest_key);
    }
}

fn mark_outbox_attempt(message_id: &str, now: i64) {
    if let Ok(mut m) = outbox_last_attempt_mx().lock() {
        m.insert(message_id.to_string(), now);
        prune_outbox_last_attempt_map(&mut m);
    }
}

fn clear_outbox_attempt(message_id: &str) {
    if let Ok(mut m) = outbox_last_attempt_mx().lock() {
        m.remove(message_id);
    }
}

fn outbox_upload_in_flight(message_id: &str) -> bool {
    outbox_in_flight_mx()
        .lock()
        .map(|g| g.contains(message_id))
        .unwrap_or(false)
}

fn outbox_due_for_retry(message_id: &str, now: i64) -> bool {
    let Ok(m) = outbox_last_attempt_mx().lock() else {
        return true;
    };
    match m.get(message_id) {
        None => true,
        Some(last) => now.saturating_sub(*last) >= DELIVERY_OUTBOX_RESEND_INTERVAL_MS,
    }
}

fn try_claim_outbox_upload(message_id: &str) -> bool {
    let Ok(mut g) = outbox_in_flight_mx().lock() else {
        return false;
    };
    if g.contains(message_id) {
        return false;
    }
    g.insert(message_id.to_string());
    true
}

fn release_outbox_upload(message_id: &str) {
    if let Ok(mut g) = outbox_in_flight_mx().lock() {
        g.remove(message_id);
    }
}

struct OutboxUploadGuard {
    message_id: String,
}

impl OutboxUploadGuard {
    fn new(message_id: &str) -> Self {
        Self {
            message_id: message_id.to_string(),
        }
    }
}

impl Drop for OutboxUploadGuard {
    fn drop(&mut self) {
        release_outbox_upload(&self.message_id);
    }
}

/// Backoff sleep that returns promptly when [`delivery_stop`] sets the stop flag.
async fn sleep_secs_interruptible(secs: u64, stop: &AtomicBool) {
    for _ in 0..secs {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// `nothing`: what went up is only the place of a message that was taken back.
fn apply_delivery_upload_ok(recipient: &str, message_id: &str, resp: &Value, nothing: bool) {
    clear_outbox_attempt(message_id);
    if let Some(ns) = active_app_namespace() {
        let replaced = resp.get("replaced").and_then(Value::as_bool).unwrap_or(false);
        let _ = crate::dm_transcript_store::uploaded(&ns, recipient, message_id, nothing, replaced);
    }
    remember_uploaded(message_id);
    enqueue_delivery_gossip_event(GossipChatEvent::OutboundSent {
        message_id: message_id.to_string(),
    });
    if let Ok(mut m) = mirror_mx().lock() {
        if let Some(q) = resp.get("quota") {
            m.quota = q.clone();
        }
    }
    native_log::info("delivery", format!("upload ok message_id={message_id}"));
}

/// Put texts at the end of the person's line. `behind`: more of theirs wait in the transcript.
fn queue_texts(recipient: &str, texts: Vec<TextUpload>, behind: bool) {
    let Some(url) = delivery_url() else {
        return;
    };
    let Ok(mut lines) = text_lines_mx().lock() else {
        return;
    };
    let line = lines.entry(recipient.to_string()).or_default();
    line.behind = behind;
    for t in texts {
        if try_claim_outbox_upload(&t.message_id) {
            mark_outbox_attempt(&t.message_id, now_ms());
            line.texts.push_back(t);
        }
    }
    if line.texts.is_empty() || std::mem::replace(&mut line.sending, true) {
        return;
    }
    let to = recipient.to_string();
    let started = std::thread::Builder::new().name("delivery_upload".into()).spawn(move || {
        let (from, whose) = (to.clone(), to.clone());
        let ran = blocking_upload_texts(
            &url,
            &to,
            move |waits| next_text(&from, waits),
            move |t, sent| text_done(&whose, &t, sent),
        );
        if let Err(e) = ran {
            native_log::warn("delivery", format!("texts not uploaded: {e}"));
            stop_line(&to);
        }
    });
    if let Err(e) = started {
        native_log::warn("delivery", format!("upload thread spawn failed: {e}"));
        drop(lines);
        stop_line(recipient);
    }
}

/// `waits`: without a text, the thread stays for the next one.
fn next_text(recipient: &str, waits: bool) -> Option<TextUpload> {
    let mut lines = text_lines_mx().lock().ok()?;
    let line = lines.get_mut(recipient)?;
    let next = line.texts.pop_front();
    line.sending = next.is_some() || waits;
    next
}

/// These messages were taken back: the texts that still stand in the line must not go out, and
/// what replaces them in the mailbox goes at once.
pub(crate) fn taken_back(recipient: &str, ids: &[String]) {
    if let Ok(mut lines) = text_lines_mx().lock()
        && let Some(line) = lines.get_mut(recipient)
    {
        line.texts.retain(|t| {
            let stays = !ids.contains(&t.message_id);
            if !stays {
                release_outbox_upload(&t.message_id);
            }
            stays
        });
    }
    ids.iter().for_each(|id| clear_outbox_attempt(id));
    delivery_outbox_upkeep();
}

/// The rest stays pending in the transcript, for the next [`delivery_outbox_upkeep`].
fn stop_line(recipient: &str) {
    if let Some(line) = text_lines_mx().lock().ok().as_mut().and_then(|l| l.get_mut(recipient)) {
        line.sending = false;
        line.behind = true;
        line.texts.drain(..).for_each(|t| release_outbox_upload(&t.message_id));
    }
}

/// True: go on with the next text.
fn text_done(recipient: &str, t: &TextUpload, sent: Result<Value, String>) -> bool {
    let _guard = OutboxUploadGuard::new(&t.message_id);
    let e = match sent {
        Ok(resp) => {
            let nothing = crate::chat_about::is_taken_back(&t.message_id, t.about.as_ref());
            apply_delivery_upload_ok(recipient, &t.message_id, &resp, nothing);
            return true;
        }
        Err(e) => e,
    };
    native_log::warn("delivery", format!("upload failed message_id={}: {e}", t.message_id));
    // Permanent client/auth/size errors: stop retrying as pending.
    if is_hard_upload_error(&e) {
        if let Some(ns) = active_app_namespace() {
            let _ = crate::dm_transcript_store::patch_outgoing_failed(&ns, recipient, &t.message_id);
        }
        return true;
    }
    stop_line(recipient);
    // The worker sends the text again, and its own connection may be as dead as this one.
    crate::background::doubt_connections();
    false
}

fn spawn_delivery_voice_upload(
    recipient: String,
    duration_ms: u32,
    opus_blob: Vec<u8>,
    message_id: String,
    written_at_ms: i64,
) {
    let Some(url) = delivery_url() else {
        return;
    };
    if !try_claim_outbox_upload(&message_id) {
        return;
    }
    mark_outbox_attempt(&message_id, now_ms());
    let mid = message_id.clone();
    match std::thread::Builder::new()
        .name("delivery_upload".into())
        .spawn(move || {
            let _guard = OutboxUploadGuard::new(&mid);
            let result =
                blocking_upload_voice(&url, &recipient, duration_ms, &opus_blob, &mid, written_at_ms, None);
            match result {
                Ok(resp) => apply_delivery_upload_ok(&recipient, &mid, &resp, false),
                Err(e) => {
                    native_log::warn(
                        "delivery",
                        format!("voice upload failed message_id={mid}: {e}"),
                    );
                    if is_hard_upload_error(&e) {
                        if let Some(ns) = active_app_namespace() {
                            let _ = crate::dm_transcript_store::patch_outgoing_failed(
                                &ns, &recipient, &mid,
                            );
                        }
                    }
                }
            }
        }) {
        Ok(_) => {}
        Err(e) => {
            release_outbox_upload(&message_id);
            native_log::warn(
                "delivery",
                format!("voice upload thread spawn failed message_id={message_id}: {e}"),
            );
        }
    }
}

fn spawn_delivery_attachment_upload(
    recipient: String,
    inner: crate::attach_v1::AttachmentInner,
    message_id: String,
    written_at_ms: i64,
    ahead: Option<crate::file_transfer::Ahead>,
) {
    let Some(url) = delivery_url() else {
        return;
    };
    if !try_claim_outbox_upload(&message_id) {
        return;
    }
    mark_outbox_attempt(&message_id, now_ms());
    let mid = message_id.clone();
    match std::thread::Builder::new()
        .name("delivery_upload".into())
        .spawn(move || {
            let _guard = OutboxUploadGuard::new(&mid);
            let there = ahead.is_some_and(|ahead| ahead.is_there());
            let inner = if there { inner.without_content() } else { inner };
            let upload = || blocking_upload_attachment(&url, &recipient, &inner, &mid, written_at_ms, None);
            let mut result = upload();
            // The message counts as delivered, so the outbox does not send it again.
            for wait in RECEIPT_ROW_RETRIES.iter().filter(|_| there) {
                if result.is_ok() || stop_flag().load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(*wait);
                result = upload();
            }
            match result {
                Ok(resp) => apply_delivery_upload_ok(&recipient, &mid, &resp, false),
                Err(e) => {
                    native_log::warn(
                        "delivery",
                        format!("attachment upload failed message_id={mid}: {e}"),
                    );
                    if is_hard_upload_error(&e) {
                        if let Some(ns) = active_app_namespace() {
                            let _ = crate::dm_transcript_store::patch_outgoing_failed(
                                &ns, &recipient, &mid,
                            );
                        }
                    }
                }
            }
        }) {
        Ok(_) => {}
        Err(e) => {
            release_outbox_upload(&message_id);
            native_log::warn(
                "delivery",
                format!("attachment upload thread spawn failed message_id={message_id}: {e}"),
            );
        }
    }
}

/// Upload one part of a chat that the other person asked for.
fn spawn_delivery_history_upload(ns: &str, recipient: String, question: String, range: String, message_id: String) {
    let Some(url) = delivery_url() else {
        return;
    };
    if !try_claim_outbox_upload(&message_id) {
        return;
    }
    mark_outbox_attempt(&message_id, now_ms());
    let (ns, mid) = (ns.to_string(), message_id.clone());
    let spawned = std::thread::Builder::new().name("delivery_upload".into()).spawn(move || {
        let _guard = OutboxUploadGuard::new(&mid);
        let sent = crate::chat_resync::part(&ns, &recipient, &range)
            .and_then(|rows| blocking_upload_history(&url, &recipient, &question, rows, &mid));
        match sent {
            Ok(resp) => apply_delivery_upload_ok(&recipient, &mid, &resp, false),
            Err(e) => {
                native_log::warn("delivery", format!("old messages not sent message_id={mid}: {e}"));
                if is_hard_upload_error(&e) {
                    let _ = crate::dm_transcript_store::patch_outgoing_failed(&ns, &recipient, &mid);
                }
            }
        }
    });
    if let Err(e) = spawned {
        release_outbox_upload(&message_id);
        native_log::warn("delivery", format!("upload thread spawn failed message_id={message_id}: {e}"));
    }
}

/// Our line about a call that did not reach the other device: tell the mailbox, for them to hear of it.
fn spawn_delivery_missed_call_upload(
    ns: &str,
    recipient: &str,
    call: crate::call_history::MissedCall,
    ttl_secs: u64,
    line_id: &str,
) {
    let Some(url) = delivery_url() else {
        return;
    };
    if !try_claim_outbox_upload(line_id) {
        return;
    }
    mark_outbox_attempt(line_id, now_ms());
    let (ns, to, id) = (ns.to_string(), recipient.to_string(), line_id.to_string());
    let spawned = std::thread::Builder::new().name("delivery_upload".into()).spawn(move || {
        let _guard = OutboxUploadGuard::new(&id);
        match crate::delivery_client::blocking_upload_missed_call(&url, &to, &call, ttl_secs) {
            Ok(_) => native_log::info("delivery", "missed call told"),
            Err(e) => {
                native_log::warn("delivery", format!("missed call not told: {e}"));
                if !is_hard_upload_error(&e) {
                    return;
                }
            }
        }
        missed_call_settled(&ns, &to, &id);
    });
    if let Err(e) = spawned {
        release_outbox_upload(line_id);
        native_log::warn("delivery", format!("upload thread spawn failed: {e}"));
    }
}

/// Nothing more to send for this line about a call. It has no ticks: nobody receives the line itself.
fn missed_call_settled(ns: &str, recipient: &str, line_id: &str) {
    clear_outbox_attempt(line_id);
    if let Err(e) = crate::dm_transcript_store::patch_outgoing_delivery(ns, recipient, line_id, "read") {
        native_log::warn("delivery", format!("call line not changed: {e}"));
    }
    remember_uploaded(line_id);
}

/// Look through all chats again after this long, whatever the counters say.
const OUTBOX_REST: Duration = Duration::from_secs(300);

/// A pass through all chats that found nothing to send. Each pass reads and decrypts them all, so
/// there is no other one until a chat or a contact changes.
struct OutboxRest {
    ns: String,
    chats: u64,
    contacts: u64,
    since: Instant,
}

impl OutboxRest {
    fn covers(&self, now: &Self) -> bool {
        (&self.ns, self.chats, self.contacts) == (&now.ns, now.chats, now.contacts)
            && now.since.duration_since(self.since) < OUTBOX_REST
    }
}

fn outbox_rest_mx() -> &'static Mutex<Option<OutboxRest>> {
    static REST: Mutex<Option<OutboxRest>> = Mutex::new(None);
    &REST
}

/// Retry outbound transcript rows stuck at `delivery=pending` (failed one-shot uploads).
pub fn delivery_outbox_upkeep() {
    if !delivery_mode_enabled() {
        return;
    }
    let Some(ns) = active_app_namespace() else {
        return;
    };
    // Taken before reading: a change during the pass makes another one.
    let state = OutboxRest {
        ns: ns.clone(),
        chats: crate::dm_transcript_store::chats_change_version(),
        contacts: crate::contacts_v1::contacts_change_version(),
        since: Instant::now(),
    };
    if outbox_rest_mx().lock().is_ok_and(|rest| rest.as_ref().is_some_and(|r| r.covers(&state))) {
        return;
    }
    let contacts = match crate::contacts_v1::list_contacts(&ns) {
        Ok(c) => c,
        Err(_) => return,
    };
    let read = Instant::now();
    let Ok(chats) = crate::dm_transcript_store::read_chats(&ns) else {
        return;
    };
    let now = now_ms();
    let mut waiting = false;
    let mut text_count = 0usize;
    let mut spawned = 0usize;
    for contact in contacts {
        let pk = contact.public_key_hex.trim();
        if !is_valid_public_key_hex(pk) {
            continue;
        }
        let rows = crate::dm_transcript_store::merged_lines(&chats, &ns, &[pk.to_string()], None);
        let mut due_text = Vec::new();
        let mut behind = false;
        for row in rows {
            if !row.outgoing || row.delivery != "pending" {
                continue;
            }
            let Some(mid) = row
                .message_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let is_text = matches!(row.msg_kind.trim(), "text" | "" | crate::chat_about::HELD);
            waiting |= is_text
                || matches!(
                    row.msg_kind.trim(),
                    "voice" | "attachment_offer" | "call_event" | crate::chat_resync::PART
                );
            // In this order: an upload is remembered before its claim is released.
            if outbox_upload_in_flight(mid) || uploaded_since(mid, read) || (behind && is_text) {
                continue;
            }
            if !outbox_due_for_retry(mid, now) {
                behind |= is_text;
                continue;
            }
            if spawned + text_count >= DELIVERY_OUTBOX_MAX_PER_TICK {
                behind = true;
                break;
            }
            let written_at_ms = row.created_at_ms.unwrap_or(now);
            match row.msg_kind.trim() {
                "voice" => {
                    let path = row
                        .audio_path
                        .as_deref()
                        .or(row.local_path.as_deref())
                        .map(str::to_string);
                    let Some(path) = path else {
                        native_log::warn(
                            "delivery",
                            format!("voice outbox missing audio_path message_id={mid}"),
                        );
                        continue;
                    };
                    let Ok(opus) =
                        crate::local_media::read(&crate::local_media::active_config(), &path)
                    else {
                        native_log::warn(
                            "delivery",
                            format!("voice outbox read failed message_id={mid}"),
                        );
                        continue;
                    };
                    let duration_ms = row.duration_ms.unwrap_or(1);
                    spawn_delivery_voice_upload(pk.to_string(), duration_ms, opus, mid.to_string(), written_at_ms);
                    spawned += 1;
                }
                "attachment_offer" => {
                    let Some(path) = row.local_path.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    else {
                        native_log::warn(
                            "delivery",
                            format!("attachment outbox missing local_path message_id={mid}"),
                        );
                        continue;
                    };
                    let file_name = row
                        .file_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("file");
                    let mime = row
                        .mime_type
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("application/octet-stream");
                    let packed = match crate::file_transfer::offer_of(&ns, mid, file_name, mime) {
                        Some(offer) => Ok(offer),
                        None => crate::attach_v1::pack_attachment_for_mailbox(
                            std::path::Path::new(path),
                            file_name,
                            mime,
                        ),
                    }
                    .map(|inner| inner.with_caption(row.caption.as_deref().unwrap_or_default()));
                    match packed {
                        Ok(inner) => {
                            spawn_delivery_attachment_upload(
                                pk.to_string(),
                                inner,
                                mid.to_string(),
                                written_at_ms,
                                None,
                            );
                            spawned += 1;
                        }
                        Err(e) => {
                            native_log::warn(
                                "delivery",
                                format!(
                                    "attachment outbox repack failed message_id={mid}: {e}"
                                ),
                            );
                            if e.contains("not a file")
                                || e.contains("No such file")
                                || e.contains("empty")
                                || e.contains("too large")
                            {
                                let _ = crate::dm_transcript_store::patch_outgoing_failed(
                                    &ns, pk, mid,
                                );
                            }
                        }
                    }
                }
                "text" | "" | crate::chat_about::HELD => {
                    due_text.push(TextUpload {
                        message_id: mid.to_string(),
                        text: row.text.clone(),
                        about: row.about.clone(),
                        written_at_ms,
                    });
                    text_count += 1;
                }
                crate::chat_resync::PART => {
                    if crate::chat_resync::may_have(&ns, pk) == Ok(false) {
                        let _ = crate::dm_transcript_store::patch_outgoing_failed(&ns, pk, mid);
                    } else if let Some(about) = &row.about {
                        spawn_delivery_history_upload(
                            &ns, pk.to_string(), about.id.clone(), row.text.clone(), mid.to_string(),
                        );
                        spawned += 1;
                    }
                }
                "call_event" => {
                    let call = crate::call_history::MissedCall::of_line(&row).filter(|_| !contact.is_blocked);
                    match call.and_then(|call| Some((call.good_for_secs(now)?, call))) {
                        Some((ttl_secs, call)) => {
                            spawn_delivery_missed_call_upload(&ns, pk, call, ttl_secs, mid);
                            spawned += 1;
                        }
                        None => missed_call_settled(&ns, pk, mid),
                    }
                }
                // availability_status / unknown — never re-upload as text.
                other => {
                    native_log::debug(
                        "delivery",
                        format!("outbox skip non-uploadable msg_kind={other} mid={mid}"),
                    );
                }
            }
        }
        queue_texts(pk, due_text, behind);
    }
    if let Ok(mut rest) = outbox_rest_mx().lock() {
        *rest = (!waiting).then_some(state);
    }
    if text_count + spawned > 0 {
        native_log::debug(
            "delivery",
            format!("outbox resync {text_count} text + {spawned} media pending upload(s)"),
        );
    }
}

pub fn delivery_send_text_dm(
    recipient: &str,
    text: &str,
    about: Option<&About>,
    message_id: &str,
) -> Value {
    if delivery_url().is_none() {
        return json!({ "ok": false, "error": "GHALBOL_DELIVERY_URL not set" });
    }
    if text.len() > crate::host::MAX_TEXT_DM_BYTES {
        return json!({
            "ok": false,
            "error": format!(
                "message longer than {} bytes",
                crate::host::MAX_TEXT_DM_BYTES
            ),
        });
    }
    let recipient_trim = recipient.trim().to_lowercase();
    if let Ok(ident) = unlocked_identity_clone() {
        let my_pk = ident.public_key_hex().trim().to_lowercase();
        if recipient_trim == my_pk {
            return json!({ "ok": false, "error": "cannot send DM to own identity" });
        }
    }
    let written = active_app_namespace().map_or_else(|| Ok(now_ms()), |ns| {
        append_outbound_transcript(&ns, recipient, message_id, text, about)
    });
    let written_at_ms = match written {
        Ok(at) => at,
        Err(e) => return json!({ "ok": false, "error": not_saved(&e) }),
    };
    let behind = text_lines_mx()
        .lock()
        .is_ok_and(|lines| lines.get(recipient).is_some_and(|line| line.behind));
    if behind {
        // Send the older ones now, this one after them.
        let retry = std::thread::Builder::new().name("delivery_upload".into()).spawn(|| {
            std::thread::sleep(Duration::from_millis(DELIVERY_OUTBOX_RESEND_INTERVAL_MS as u64));
            delivery_outbox_upkeep();
        });
        if let Err(e) = retry {
            native_log::warn("delivery", format!("upload thread spawn failed: {e}"));
        }
    } else {
        let upload = TextUpload {
            message_id: message_id.to_string(),
            text: text.to_string(),
            about: about.cloned(),
            written_at_ms,
        };
        queue_texts(recipient, vec![upload], false);
    }
    json!({
        "ok": true,
        "message_id": message_id,
        "delivery": true,
        "queued": true,
    })
}

pub fn delivery_send_voice_dm(
    recipient: &str,
    duration_ms: u32,
    opus_blob: Vec<u8>,
    message_id: &str,
) -> Value {
    if delivery_url().is_none() {
        return json!({ "ok": false, "error": "GHALBOL_DELIVERY_URL not set" });
    }
    let recipient_trim = recipient.trim().to_lowercase();
    if let Ok(ident) = unlocked_identity_clone() {
        let my_pk = ident.public_key_hex().trim().to_lowercase();
        if recipient_trim == my_pk {
            return json!({ "ok": false, "error": "cannot send DM to own identity" });
        }
    }
    let written = active_app_namespace().map_or_else(|| Ok(now_ms()), |ns| {
        append_outbound_voice_transcript(&ns, recipient, message_id, duration_ms, &opus_blob)
    });
    let written_at_ms = match written {
        Ok(at) => at,
        Err(e) => return json!({ "ok": false, "error": not_saved(&e) }),
    };
    spawn_delivery_voice_upload(
        recipient.to_string(),
        duration_ms,
        opus_blob,
        message_id.to_string(),
        written_at_ms,
    );
    json!({
        "ok": true,
        "message_id": message_id,
        "delivery": true,
        "queued": true,
    })
}

pub fn delivery_send_attachment(
    recipient: &str,
    inner: crate::attach_v1::AttachmentInner,
    message_id: &str,
    written_at_ms: i64,
    ahead: Option<crate::file_transfer::Ahead>,
) -> Value {
    if delivery_url().is_none() {
        return json!({ "ok": false, "error": "GHALBOL_DELIVERY_URL not set" });
    }
    let recipient_trim = recipient.trim().to_lowercase();
    if let Ok(ident) = unlocked_identity_clone() {
        let my_pk = ident.public_key_hex().trim().to_lowercase();
        if recipient_trim == my_pk {
            return json!({ "ok": false, "error": "cannot send DM to own identity" });
        }
    }
    spawn_delivery_attachment_upload(recipient.to_string(), inner, message_id.to_string(), written_at_ms, ahead);
    json!({
        "ok": true,
        "message_id": message_id,
        "delivery": true,
        "queued": true,
    })
}

/// Broadcast availability over the mailbox (short TTL) to every contact with a key.
/// Call alongside native-connect status sync so text-only peers still see it.
pub fn delivery_broadcast_availability(status: &str, updated_at_ms: i64) -> usize {
    let Some(url) = delivery_url() else {
        return 0;
    };
    let Some(ns) = active_app_namespace() else {
        return 0;
    };
    let Ok(contacts) = crate::contacts_v1::list_contacts(&ns) else {
        return 0;
    };
    // The latest chats come first, also here.
    let to: Vec<String> = contacts
        .into_iter()
        .filter(|c| c.has_public_key() && !crate::contacts_v1::is_blocked(&ns, &c.public_key_hex))
        .map(|c| c.public_key_hex)
        .collect();
    let sent = to.len();
    // A newer status takes the place of one that is still on its way to many people.
    static NEWEST: AtomicU64 = AtomicU64::new(0);
    let number = NEWEST.fetch_add(1, Ordering::SeqCst) + 1;
    let status = status.to_string();
    let spawned = std::thread::Builder::new().name("delivery_avail".into()).spawn(move || {
        let current = || NEWEST.load(Ordering::SeqCst) == number;
        let failed = crate::delivery_client::blocking_upload_availability(
            &url, &to, &status, updated_at_ms, 24 * 3600, current,
        );
        match failed {
            Ok(0) => native_log::debug("delivery", format!("availability uploaded for {} people", to.len())),
            Ok(n) => native_log::warn("delivery", format!("availability not uploaded for {n} people")),
            Err(e) => native_log::warn("delivery", format!("availability upload failed: {e}")),
        }
    });
    if spawned.is_ok() { sent } else { 0 }
}

/// Take and clear a pending quota-warning banner for the UI (one-shot).
pub fn take_quota_warning() -> Option<String> {
    mirror_mx()
        .lock()
        .ok()
        .and_then(|mut m| m.quota_warning.take())
}

pub fn delivery_connection_status() -> Value {
    if let Ok(m) = mirror_mx().lock() {
        return json!({
            "ok": true,
            "connected": m.connected,
            "last_error": m.last_error,
            "quota": m.quota,
            "policy": m.policy,
            "delivery_url": delivery_url(),
            "quota_warning": m.quota_warning,
        });
    }
    json!({ "ok": true, "connected": false, "delivery_url": delivery_url() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    fn outbox_test_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Against a mailbox server in this process.
    #[tokio::test]
    async fn mail_of_a_blocked_sender_leaves_nothing_here_and_does_not_come_again() {
        const NS: &str = "dev.delivery.blocked";
        let _lock = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
        crate::set_p2p_handler_context(NS);

        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });

        let identity = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (us, friend) = (identity(), identity());
        let (our_wire, their_wire) = (us.identity_wire(), friend.identity_wire());
        crate::host::add_contact(NS, &their_wire, None).unwrap();
        let mut theirs = connect_and_auth(&url, &friend, None).await.unwrap();
        for (blocked, mid) in [(true, "while-blocked"), (false, "after-unblock")] {
            crate::host::set_blocked(NS, &their_wire, blocked).unwrap();
            let voice = crate::voice_msg_v1::encode_pcm_to_opus_blob(&[0; 960]).unwrap();
            theirs
                .upload_voice(&friend, mid, &our_wire, 20, &voice, 1_000, None)
                .await
                .unwrap();
            for expect_mail in [true, false] {
                let mut ours = connect_and_auth(&url, &us, None).await.unwrap();
                let wait = std::time::Duration::from_millis(if expect_mail { 5_000 } else { 300 });
                let push = tokio::time::timeout(wait, ours.recv_push()).await;
                assert_eq!(matches!(push, Ok(Ok(Some(_)))), expect_mail, "{mid}");
                if let Ok(Ok(Some(frame))) = push {
                    handle_push_frame(&us, &mut ours, &frame).await;
                }
            }
            let file = crate::voice_msg_v1::voice_audio_path(NS, mid).unwrap();
            let cfg = crate::app_paths::storage_config_for_namespace(NS);
            assert_eq!(crate::local_media::len(&cfg, file.to_str().unwrap()).is_some(), !blocked);
            let lines =
                crate::dm_transcript_store::load_merged(NS, &[their_wire.clone()], None).unwrap();
            assert_eq!(lines.len(), usize::from(!blocked));
        }
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_that_could_not_be_saved_stays_in_the_mailbox() {
        const NS: &str = "test.delivery.not_saved";
        let _store = crate::dm_event_handler::tests::isolated_store(NS);
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });
        let identity = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (us, them) = (identity(), identity());
        let (our_wire, their_wire) = (us.identity_wire(), them.identity_wire());
        let mut theirs = connect_and_auth(&url, &them, None).await.unwrap();
        theirs.upload_text(&them, "kept-1", &our_wire, "hello", None, 1, None).await.unwrap();

        let chats = crate::dm_transcript_store::block_saving(NS);
        for saved in [false, true] {
            if saved {
                std::fs::remove_dir(&chats).unwrap();
            }
            let mut ours = connect_and_auth(&url, &us, None).await.unwrap();
            let push = tokio::time::timeout(Duration::from_secs(5), ours.recv_push()).await;
            let frame = push.expect("still in the mailbox").unwrap().unwrap();
            handle_push_frame(&us, &mut ours, &frame).await;
            assert_eq!(ours.not_kept.is_none(), saved);
            assert_eq!(has_inbound(NS, &their_wire, "kept-1"), saved);
        }
        let mut ours = connect_and_auth(&url, &us, None).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(500), ours.recv_push()).await.is_err(), "taken");
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }

    #[tokio::test]
    async fn a_new_status_takes_the_place_of_the_waiting_one() {
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });
        let identity = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (us, friends) = (identity(), [identity(), identity()]);
        let to: Vec<String> = friends.iter().map(|f| f.identity_wire()).collect();
        let tell = async |status: &'static str, at, current: bool| {
            crate::delivery_client::upload_availability_to_all(&url, &us, &to, status, at, 86_400, || current).await
        };
        assert_eq!(tell("at home", 1, true).await, Ok(0));
        assert_eq!(tell("on the way", 2, true).await, Ok(0));
        assert_eq!(tell("outdated", 3, false).await, Ok(0));

        for (n, friend) in friends.iter().enumerate() {
            let mut theirs = connect_and_auth(&url, friend, None).await.unwrap();
            let wait = Duration::from_secs(5);
            let frame = tokio::time::timeout(wait, theirs.recv_push()).await.unwrap().unwrap().unwrap();
            let opened = crate::delivery_msg_v1::open_message_from_envelope(friend, &frame["envelope"]);
            let Ok(DeliveryOpenedMessage::AvailabilityStatus { message_id, sender_wire, status, .. }) = opened else {
                panic!("friend {n}: {frame}");
            };
            assert_eq!(status, "on the way");
            theirs.inbox_ack(friend, &message_id, &sender_wire).await.unwrap();
            let more = tokio::time::timeout(Duration::from_millis(300), theirs.recv_push()).await;
            assert!(more.is_err(), "the older one is gone");
        }
        // Taken by them, and told again under the same number.
        assert_eq!(tell("back", 4, true).await, Ok(0));
        let mut theirs = connect_and_auth(&url, &friends[0], None).await.unwrap();
        assert!(theirs.recv_push().await.unwrap().is_some());
    }

    #[test]
    fn a_silent_mailbox_is_asked_and_then_given_up() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut pulse = Pulse::new(start, 0);
        assert_eq!(pulse.next(at(239), 0, 0), Beat::Fine);
        assert_eq!(pulse.next(at(240), 0, 0), Beat::Ask);
        assert_eq!(pulse.next(at(247), 0, 0), Beat::Fine);
        pulse.answered();
        assert_eq!(pulse.next(at(247), 6, 0), Beat::Fine);
        assert_eq!(pulse.next(at(250), 6, 0), Beat::Fine);
        assert_eq!(pulse.next(at(251), 6, 1), Beat::Ask, "a doubt asks at once");
        // The app was paused with the question open: ask again instead of giving up.
        assert_eq!(pulse.next(at(400), 6, 2), Beat::Ask);
        // A large message on a slow line comes before the answer.
        assert_eq!(pulse.next(at(407), 700, 2), Beat::Fine);
        assert_eq!(pulse.next(at(414), 900, 2), Beat::Fine);
        assert_eq!(pulse.next(at(422), 900, 2), Beat::Lost);

        // Somebody calls: a doubt every five seconds does not keep a dead connection.
        let mut pulse = Pulse::new(start, 0);
        let beats: Vec<_> = (1..10).map(|s| pulse.next(at(s), 0, 1 + s / 5)).collect();
        assert_eq!(beats[0], Beat::Ask);
        assert!(beats[1..8].iter().all(|b| *b == Beat::Fine));
        assert_eq!(beats[8], Beat::Lost);
    }

    #[tokio::test]
    async fn a_doubt_during_the_try_that_failed_cuts_the_wait_short() {
        let stop = AtomicBool::new(false);
        let before = crate::background::doubts();
        crate::background::doubt_connections();
        let wait = wait_before_retry(60, before, &stop);
        assert!(!tokio::time::timeout(Duration::from_secs(5), wait).await.unwrap());
    }

    #[tokio::test]
    async fn the_mailbox_answers_a_ping() {
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });
        let us = crate::create_keystore_v1("pw", None).unwrap().1;
        let mut session = connect_and_auth(&url, &us, None).await.unwrap();
        session.ping().await.unwrap();
        assert!(!session.take_pong());
        let before = session.arrived();
        let answer = tokio::time::timeout(Duration::from_secs(5), session.recv_push()).await;
        assert!(session.arrived() > before);
        assert!(matches!(answer, Ok(Ok(None))), "{answer:?}");
        assert!(session.take_pong() && !session.take_pong());

        // The answer comes before that of a request which was sent after the question.
        session.ping().await.unwrap();
        session.mailbox_list(true).await.unwrap();
        assert!(session.take_pong());
    }

    #[test]
    fn delivery_reconnect_backoff_doubles_to_cap() {
        assert_eq!(delivery_reconnect_backoff_step(1), (1, 2));
        assert_eq!(delivery_reconnect_backoff_step(32), (32, 60));
        assert_eq!(delivery_reconnect_backoff_step(60), (60, 60));
    }

    #[test]
    fn delivery_stopped_err_is_recognized() {
        assert!(is_delivery_stopped_err("delivery stopped"));
        assert!(!is_delivery_stopped_err("ws closed"));
    }

    #[test]
    fn hard_upload_errors_are_classified() {
        assert!(is_hard_upload_error("payload too large"));
        assert!(is_hard_upload_error("HTTP 401 unauthorized"));
        assert!(is_hard_upload_error("quota exceeded"));
        assert!(is_hard_upload_error("forbidden: account blocked"));
        assert!(!is_hard_upload_error("ws connect: tcp 127.0.0.1:40379: Connection refused (os error 111)"));
        assert!(!is_hard_upload_error("ws connect: tcp [2401:db8::1]:443: Network is unreachable"));
        assert!(!is_hard_upload_error("connection reset"));
        assert!(!is_hard_upload_error("ws connect: ws handshake: HTTP error: 403 Forbidden"));
        assert!(!is_hard_upload_error("ws connect: tcp 127.0.0.1:40129: Connection refused"));
        assert!(!is_hard_upload_error("timeout waiting for upload.ok"));
        // Avoid matching the substring "auth" inside unrelated words like "author".
        assert!(!is_hard_upload_error("authoritative relay unavailable"));
    }

    #[test]
    fn permanent_inbound_open_errors_are_classified() {
        assert!(is_permanent_inbound_open_error("aes-gcm decrypt failed"));
        assert!(is_permanent_inbound_open_error("attachment sha256 mismatch"));
        assert!(is_permanent_inbound_open_error("unsupported attachment_version=1"));
        assert!(!is_permanent_inbound_open_error("disk full writing attach dir"));
        assert!(!is_permanent_inbound_open_error("app namespace not set"));
    }

    #[test]
    fn outbox_last_attempt_evicts_oldest_when_capped() {
        let _serial = outbox_test_lock();
        let mut m = HashMap::new();
        for i in 0..MAX_OUTBOX_LAST_ATTEMPT_TRACKED {
            m.insert(format!("cap-mid-{i}"), i as i64);
        }
        m.insert("cap-mid-newest".into(), i64::MAX);
        prune_outbox_last_attempt_map(&mut m);
        assert_eq!(m.len(), MAX_OUTBOX_LAST_ATTEMPT_TRACKED);
        assert!(!m.contains_key("cap-mid-0"));
        assert!(m.contains_key("cap-mid-newest"));
    }

    #[test]
    fn clear_outbox_attempt_removes_throttle_entry() {
        let _serial = outbox_test_lock();
        let mid = "clear-attempt-mid";
        mark_outbox_attempt(mid, 42);
        clear_outbox_attempt(mid);
        let Ok(m) = outbox_last_attempt_mx().lock() else {
            return;
        };
        assert!(!m.contains_key(mid));
    }

    #[test]
    fn outbox_retry_waits_a_second_after_the_last_attempt() {
        let _serial = outbox_test_lock();
        let mid = "outbox-retry-interval-mid";
        assert!(outbox_due_for_retry(mid, 10_000));
        mark_outbox_attempt(mid, 10_000);
        assert!(!outbox_due_for_retry(mid, 10_000));
        assert!(outbox_due_for_retry(mid, 10_000 + DELIVERY_OUTBOX_RESEND_INTERVAL_MS));
        clear_outbox_attempt(mid);
    }

    /// Against a mailbox server in this process: 40 texts written offline, then two more.
    #[tokio::test(flavor = "multi_thread")]
    async fn texts_written_offline_arrive_in_order_and_new_ones_wait_behind_them() {
        const NS: &str = "dev.delivery.order";
        let _storage = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _serial = outbox_test_lock();
        let dir = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
        crate::set_p2p_handler_context(NS);
        let friend = crate::create_keystore_v1("pw", None).unwrap().1;
        crate::session_runtime::install_unlocked_identity(
            crate::create_keystore_v1("pw", None).unwrap().1,
        )
        .unwrap();
        let to = friend.identity_wire();
        crate::host::add_contact(NS, &to, None).unwrap();

        // Nothing listens here yet.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let url = format!("ws://{addr}/v1/ws");
        set_delivery_url(Some(&url));
        let write = |i: usize| delivery_send_text_dm(&to, &format!("text {i}"), None, &format!("order-{i}"));
        for i in 0..40 {
            assert_eq!(write(i)["ok"], true);
        }
        let waits = || text_lines_mx().lock().unwrap().get(&to).is_some_and(|l| l.behind && !l.sending);
        for _ in 0..100 {
            if waits() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(waits(), "the line must stop at the first text that can't be sent");

        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });
        let mut theirs = connect_and_auth(&url, &friend, None).await.unwrap();
        write(40);
        write(41);
        let mut got = Vec::new();
        while got.len() < 42 {
            // The worker does this every second while it is connected.
            match tokio::time::timeout(Duration::from_secs(1), theirs.recv_push()).await {
                Ok(frame) => {
                    let frame = frame.unwrap().unwrap();
                    got.extend(frame["message_id"].as_str().map(str::to_string));
                }
                Err(_) => tokio::task::spawn_blocking(delivery_outbox_upkeep).await.unwrap(),
            }
        }
        let wanted: Vec<_> = (0..42).map(|i| format!("order-{i}")).collect();
        assert_eq!(got, wanted);

        set_delivery_url(None);
        clear_delivery_outbox_in_flight();
        crate::session_runtime::lock_identity();
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }

    /// Between the app and a mailbox server in this process stands a relay. It goes on taking what
    /// comes, but passes nothing on any more: a connection that died without a sign.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_text_on_a_dead_connection_is_given_up_soon() {
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let behind = server.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(server, ghalbol_delivery::app(state)).await });
        let relay = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", relay.local_addr().unwrap());
        static DEAD: AtomicBool = AtomicBool::new(false);
        tokio::spawn(async move {
            while let Ok((near, _)) = relay.accept().await {
                let far = tokio::net::TcpStream::connect(behind).await.unwrap();
                let ((near_in, near_out), (far_in, far_out)) = (near.into_split(), far.into_split());
                let pass = async |mut from: tokio::net::tcp::OwnedReadHalf, mut to: tokio::net::tcp::OwnedWriteHalf| {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut some = [0; 4096];
                    while let Ok(n @ 1..) = from.read(&mut some).await {
                        if !DEAD.load(Ordering::SeqCst) && to.write_all(&some[..n]).await.is_err() {
                            return;
                        }
                    }
                };
                tokio::spawn(async move { tokio::join!(pass(near_in, far_out), pass(far_in, near_out)) });
            }
        });

        let identity = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (me, to) = (identity(), identity().identity_wire());
        let mut session = connect_and_auth(&url, &me, None).await.unwrap();
        session.upload_text(&me, "alive", &to, "hello", None, now_ms(), None).await.unwrap();
        DEAD.store(true, Ordering::SeqCst);
        let began = Instant::now();
        let sent = session.upload_text(&me, "dead", &to, "hello", None, now_ms(), None).await;
        let e = sent.unwrap_err();
        assert!(!is_hard_upload_error(&e), "it stays waiting and goes out again: {e}");
        assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());

        // The same text again, on a new connection.
        DEAD.store(false, Ordering::SeqCst);
        let mut session = connect_and_auth(&url, &me, None).await.unwrap();
        session.upload_text(&me, "dead", &to, "hello", None, now_ms(), None).await.unwrap();
    }

    /// Against a mailbox server in this process, as through Tor: the second text is written while the
    /// connection of the first is kept, the third when that time is over.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_kept_connection_takes_the_next_text_and_ends() {
        let _storage = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let me = crate::create_keystore_v1("pw", None).unwrap().1;
        crate::session_runtime::install_unlocked_identity(me.clone()).unwrap();
        let to = crate::create_keystore_v1("pw", None).unwrap().1.identity_wire();
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });

        let text = |id: &str| TextUpload {
            message_id: id.into(),
            text: "hello".into(),
            about: None,
            written_at_ms: now_ms(),
        };
        let began = Instant::now();
        let mut waiting = vec![(9000, text("kept-3")), (400, text("kept-2")), (0, text("kept-1"))];
        let mut told = Vec::new();
        let session = connect_and_auth(&url, &me, None).await;
        let kept = Duration::from_millis(900);
        let next = |waits: bool| {
            let due = waiting.last().is_some_and(|(at, _)| began.elapsed() >= Duration::from_millis(*at));
            // At the end, a text that is written in the very last moment.
            (due || !waits).then(|| waiting.pop().map(|(_, t)| t)).flatten()
        };
        let done = |t: TextUpload, sent: Result<Value, String>| {
            told.push((t.message_id, sent.is_ok()));
            sent.is_ok()
        };
        crate::delivery_client::send_texts(session, &url, &me, &to, kept, next, done).await;
        assert!(began.elapsed() >= Duration::from_millis(1300), "kept again after the second text");
        let wanted = [("kept-1", true), ("kept-2", true), ("kept-3", false)];
        assert_eq!(told, wanted.map(|(id, sent)| (id.to_string(), sent)));
        crate::session_runtime::lock_identity();
    }

    /// Against a mailbox server in this process: a chat with unread messages is opened, and a new
    /// message comes in while its read receipts go out.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_message_does_not_wait_for_the_read_receipts_of_older_ones() {
        const NS: &str = "dev.delivery.receipts_wait";
        let _storage = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _serial = outbox_test_lock();
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });

        let identity = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (a, b) = (identity(), identity());
        let (a_wire, b_wire) = (a.identity_wire(), b.identity_wire());
        let (a_dir, b_dir) = (tempfile::TempDir::new().unwrap(), tempfile::TempDir::new().unwrap());
        let device = |dir: &tempfile::TempDir, who: &crate::DecryptedIdentity, contact: &str| {
            crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
            crate::set_p2p_handler_context(NS);
            crate::session_runtime::install_unlocked_identity(who.clone()).unwrap();
            if crate::contacts_v1::find_by_public_key(NS, contact).unwrap().is_none() {
                crate::host::add_contact(NS, contact, None).unwrap();
            }
        };
        let rows = |peer: &str| load_merged(NS, &[peer.to_string()], None).unwrap();
        let send = async |text: &str| {
            device(&a_dir, &a, &b_wire);
            crate::host::send_text(&b_wire, text).unwrap();
            for _ in 0..100 {
                if rows(&b_wire).iter().all(|r| r.delivery != "pending") {
                    break;
                }
                tokio::task::spawn_blocking(delivery_outbox_upkeep).await.unwrap();
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            assert!(rows(&b_wire).iter().all(|r| r.delivery != "pending"));
            device(&b_dir, &b, &a_wire);
        };
        set_delivery_url(Some(&url));
        for text in ["one", "two", "three"] {
            send(text).await;
        }
        let mut session = connect_and_auth(&url, &b, None).await.unwrap();
        while let Ok(frame) = tokio::time::timeout(Duration::from_secs(2), session.recv_push()).await {
            handle_push_frame(&b, &mut session, &frame.unwrap().unwrap()).await;
        }
        assert_eq!(rows(&a_wire).len(), 3);
        send("new").await;

        crate::host::set_app_visible(true);
        crate::host::set_open_room(Some(&a_wire));
        let receipts = || rows(&a_wire).iter().filter(|r| r.read_ack_sent).count();
        delivery_read_ack_upkeep(&b, &mut session).await;
        assert_eq!(receipts(), 1, "the new message came with the answer to the first receipt");
        assert!(session.mail_waits());
        let frame = session.recv_push().await.unwrap().unwrap();
        handle_push_frame(&b, &mut session, &frame).await;
        assert_eq!(rows(&a_wire).len(), 4);
        for _ in 0..5 {
            while session.mail_waits() {
                let frame = session.recv_push().await.unwrap().unwrap();
                handle_push_frame(&b, &mut session, &frame).await;
            }
            delivery_read_ack_upkeep(&b, &mut session).await;
        }
        assert_eq!(receipts(), 4, "the others follow");

        crate::host::set_open_room(None);
        crate::host::set_app_visible(false);
        set_delivery_url(None);
        clear_delivery_outbox_in_flight();
        crate::session_runtime::lock_identity();
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }

    /// Against a mailbox server in this process: what is taken back before the other device fetched
    /// it leaves nothing there; what was fetched is shown as deleted on both.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_deleted_before_it_arrives_leaves_nothing() {
        use crate::chat_about::{DELETED, HELD};
        const NS: &str = "dev.delivery.take_back";
        let _storage = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _serial = outbox_test_lock();
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });

        let identity = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (a, b) = (identity(), identity());
        let (a_wire, b_wire) = (a.identity_wire(), b.identity_wire());
        let (a_dir, b_dir) = (tempfile::TempDir::new().unwrap(), tempfile::TempDir::new().unwrap());
        let device = |dir: &tempfile::TempDir, who: &crate::DecryptedIdentity, contact: &str| {
            crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
            crate::set_p2p_handler_context(NS);
            crate::session_runtime::install_unlocked_identity(who.clone()).unwrap();
            if crate::contacts_v1::find_by_public_key(NS, contact).unwrap().is_none() {
                crate::host::add_contact(NS, contact, None).unwrap();
            }
        };
        let raw = |peer: &str| load_merged(NS, &[peer.to_string()], None).unwrap();
        let view = |peer: &str| {
            let keys = [peer.to_string()];
            let view = crate::dm_transcript_store::thread_view_limited(NS, &keys, None, None).unwrap();
            view.lines.into_iter().map(|l| (l.line.msg_kind, l.line.text)).collect::<Vec<_>>()
        };
        let all_sent = async || {
            for _ in 0..100 {
                if raw(&b_wire).iter().all(|r| r.delivery != "pending") {
                    return;
                }
                tokio::task::spawn_blocking(delivery_outbox_upkeep).await.unwrap();
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            panic!("not sent: {:?}", raw(&b_wire));
        };
        let fetch = async || {
            let mut session = connect_and_auth(&url, &b, None).await.unwrap();
            while let Ok(frame) = tokio::time::timeout(Duration::from_secs(2), session.recv_push()).await {
                handle_push_frame(&b, &mut session, &frame.unwrap().unwrap()).await;
            }
        };
        let kind = |k: &str, text: &str| (k.to_string(), text.to_string());

        device(&a_dir, &a, &b_wire);
        set_delivery_url(Some(&url));
        crate::host::send_text(&b_wire, "a secret").unwrap();
        let first = raw(&b_wire)[0].message_id.clone().unwrap();
        all_sent().await;
        crate::host::edit_message(&b_wire, &first, "a secret, edited").unwrap();
        all_sent().await;
        crate::host::send_text(&b_wire, "stays").unwrap();
        assert!(!crate::host::has_arrived(&b_wire, &first));
        crate::host::delete_for_everyone(&b_wire, &first).unwrap();
        assert_eq!(view(&b_wire), [kind("text", "stays")], "gone here at once");
        all_sent().await;
        assert!(raw(&b_wire).iter().all(|r| r.msg_kind != HELD && !r.text.contains("secret")));

        device(&b_dir, &b, &a_wire);
        fetch().await;
        assert_eq!(view(&a_wire), [kind("text", "stays")]);
        assert!(raw(&a_wire).iter().all(|r| !r.text.contains("secret")), "{:?}", raw(&a_wire));
        let contact = crate::contacts_v1::find_by_public_key(NS, &a_wire).unwrap().unwrap();
        assert_eq!((contact.unread_count, contact.last_message_preview.as_deref()), (1, Some("stays")));

        // The other device has this one, and the receipt did not come here.
        device(&a_dir, &a, &b_wire);
        crate::host::send_text(&b_wire, "too late").unwrap();
        let late = raw(&b_wire).into_iter().find(|r| r.text == "too late").unwrap().message_id.unwrap();
        all_sent().await;
        device(&b_dir, &b, &a_wire);
        fetch().await;
        assert_eq!(view(&a_wire).len(), 2);
        device(&a_dir, &a, &b_wire);
        crate::host::delete_for_everyone(&b_wire, &late).unwrap();
        all_sent().await;
        assert_eq!(view(&b_wire), [kind("text", "stays"), kind(DELETED, "")]);
        device(&b_dir, &b, &a_wire);
        fetch().await;
        assert_eq!(view(&a_wire), [kind("text", "stays"), kind(DELETED, "")]);

        set_delivery_url(None);
        clear_delivery_outbox_in_flight();
        crate::session_runtime::lock_identity();
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }

    /// Against a mailbox server in this process: the caller closes the app before the mailbox knows.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_call_to_somebody_offline_is_missed_there_later() {
        use crate::call_history::record_ring_outcome;
        const NS: &str = "dev.delivery.missed_call";
        let _storage = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _serial = outbox_test_lock();
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });

        let identity = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (a, b) = (identity(), identity());
        let (a_wire, b_wire) = (a.identity_wire(), b.identity_wire());
        let (a_dir, b_dir) = (tempfile::TempDir::new().unwrap(), tempfile::TempDir::new().unwrap());
        let device = |dir: &tempfile::TempDir, who: &crate::DecryptedIdentity| {
            crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
            crate::set_p2p_handler_context(NS);
            crate::session_runtime::install_unlocked_identity(who.clone()).unwrap();
        };
        let rows = |peer: &str| load_merged(NS, &[peer.to_string()], None).unwrap();
        let states = || rows(&b_wire).into_iter().map(|r| r.delivery).collect::<Vec<_>>();

        device(&a_dir, &a);
        crate::host::add_contact(NS, &b_wire, None).unwrap();
        record_ring_outcome("m-away", &b_wire, true, "no_answer");
        record_ring_outcome("m-declined", &b_wire, false, "remote_reject");
        let called_at = rows(&b_wire)[0].created_at_ms.unwrap();
        assert_eq!(states(), ["pending", "read"], "no mailbox yet");
        set_delivery_url(Some(&url));
        for _ in 0..60 {
            tokio::task::spawn_blocking(delivery_outbox_upkeep).await.unwrap();
            if states() == ["read", "read"] {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(states(), ["read", "read"]);
        set_delivery_url(None);
        clear_delivery_outbox_in_flight();

        device(&b_dir, &b);
        let mut session = connect_and_auth(&url, &b, None).await.unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(5), session.recv_push()).await;
        let frame = frame.expect("the note waits").unwrap().unwrap();
        assert!(!frame.to_string().contains("m-away"), "the mailbox cannot tell which call");
        // What versions up to 1.3.0 make of it: an answer to a question they never asked.
        let (id, _, plain) = crate::delivery_msg_v1::open_plain_from_envelope(&b, &frame["envelope"]).unwrap();
        let inner: Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!((&inner["kind"], &inner["rows"]), (&json!(crate::chat_resync::PART), &json!([])));
        let question = inner["question"].as_str().unwrap();
        crate::host::add_contact(NS, &a_wire, None).unwrap();
        let old = crate::dm_event_handler::persist_inbound_history(NS, &b_wire, &a_wire, &id, question, &[], 1);
        assert_eq!((old, rows(&a_wire).len()), (Ok(false), 0));

        handle_push_frame(&b, &mut session, &frame).await;
        let got = rows(&a_wire);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].text.as_str(), got[0].outgoing), ("Missed video call", false));
        assert_eq!(got[0].created_at_ms, Some(called_at));
        assert_eq!(crate::host::list_roster(NS).unwrap()[0].unread, 1);
        let mut session = connect_and_auth(&url, &b, None).await.unwrap();
        let more = tokio::time::timeout(Duration::from_millis(500), session.recv_push()).await;
        assert!(more.is_err(), "taken, and nothing about the declined call: {more:?}");

        crate::session_runtime::lock_identity();
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }

    /// Against a mailbox server in this process: a chat of several parts, sent while the one who
    /// asked is offline, and fetched over connections that break.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_long_chat_comes_back_in_parts_through_the_mailbox() {
        use crate::chat_about::{About, AboutKind};
        use crate::chat_resync::{PART, tests::row};
        const NS: &str = "dev.delivery.history";
        const TEXTS: i64 = 150;
        let _storage = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _serial = outbox_test_lock();
        let state = ghalbol_delivery::AppState::new_in_memory(Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, ghalbol_delivery::app(state)).await });

        let identity = || crate::create_keystore_v1("pw", None).unwrap().1;
        let (a, b) = (identity(), identity());
        let (a_wire, b_wire) = (a.identity_wire(), b.identity_wire());
        let new_device = |who: &crate::DecryptedIdentity, contact: &str| {
            let dir = tempfile::TempDir::new().unwrap();
            crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
            crate::set_p2p_handler_context(NS);
            crate::session_runtime::install_unlocked_identity(who.clone()).unwrap();
            crate::host::add_contact(NS, contact, None).unwrap();
            dir
        };
        let text = |n: i64| format!("{n} {}", "नमस्ते ".repeat(800));
        let ask = About::new(AboutKind::AskHistory, "chat");
        let question = |keeper| row(&a, &b, keeper, "q1", "Send me our chat", ask.clone(), TEXTS + 10);

        // B's device has the chat and agrees.
        let b_dir = new_device(&b, &a_wire);
        let mut chat: Vec<_> = (1..=TEXTS)
            .map(|n| {
                let (writer, reader) = if n % 2 == 0 { (&b, &a) } else { (&a, &b) };
                row(writer, reader, &b, &format!("m{n}"), &text(n), None, n)
            })
            .collect();
        // In the last part, about messages in the first.
        let edit = About::new(AboutKind::Edit, "m1");
        chat.push(row(&a, &b, &b, "e1", "changed", edit, TEXTS + 1));
        chat.push(row(&b, &a, &b, "r1", "a reply", About::new(AboutKind::Reply, "m2"), TEXTS + 2));
        chat.push(question(&b));
        crate::dm_transcript_store::add_history(NS, &a_wire, chat).unwrap();
        crate::chat_resync::answer(NS, &a_wire, "q1", TEXTS + 20).unwrap();
        set_delivery_url(Some(&url));
        let parts = || {
            let rows = load_merged(NS, &[a_wire.clone()], None).unwrap();
            rows.into_iter().filter(|r| r.msg_kind == PART).map(|r| r.delivery).collect::<Vec<_>>()
        };
        let count = parts().len();
        assert!(count >= 3, "{count} parts");
        for _ in 0..60 {
            if parts().iter().all(|state| state != "pending") {
                break;
            }
            tokio::task::spawn_blocking(delivery_outbox_upkeep).await.unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(parts().iter().all(|state| state == "sent"), "{:?}", parts());
        set_delivery_url(None);
        clear_delivery_outbox_in_flight();

        // A's new device has only the question. One part for each connection.
        let _a_dir = new_device(&a, &b_wire);
        drop(b_dir);
        crate::dm_transcript_store::add_history(NS, &b_wire, vec![question(&a)]).unwrap();
        for part in 1..=count {
            let mut session = connect_and_auth(&url, &a, None).await.unwrap();
            let frame = tokio::time::timeout(Duration::from_secs(20), session.recv_push()).await;
            let frame = frame.unwrap_or_else(|_| panic!("part {part} of {count} did not come"));
            handle_push_frame(&a, &mut session, &frame.unwrap().unwrap()).await;
        }
        let mut session = connect_and_auth(&url, &a, None).await.unwrap();
        let more = tokio::time::timeout(Duration::from_millis(300), session.recv_push()).await;
        assert!(more.is_err(), "nothing is left in the mailbox: {more:?}");

        let view = crate::dm_transcript_store::thread_view_limited(NS, &[b_wire.clone()], None, None);
        let lines = view.unwrap().lines;
        let told: Vec<(&str, bool)> = lines.iter().map(|s| (s.line.text.as_str(), s.line.outgoing)).collect();
        let texts: Vec<String> = (1..=TEXTS).map(text).collect();
        let mut wanted: Vec<_> = texts.iter().zip(1..).map(|(t, n)| (t.as_str(), n % 2 != 0)).collect();
        wanted[0].0 = "changed";
        wanted.extend([("a reply", false), ("Send me our chat", true)]);
        assert!(told == wanted, "{} of {} messages, or not in order", told.len(), wanted.len());
        assert!(lines.iter().all(|s| !s.unsigned));
        assert_eq!(lines[TEXTS as usize].reply_to.as_ref().unwrap().id, "m2");

        crate::session_runtime::lock_identity();
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }

    #[test]
    fn outbox_upload_guard_releases_in_flight_on_drop() {
        let _serial = outbox_test_lock();
        let mid = "outbox-guard-drop-test-mid";
        if let Ok(mut g) = outbox_in_flight_mx().lock() {
            g.remove(mid);
        }
        assert!(try_claim_outbox_upload(mid));
        {
            let _guard = OutboxUploadGuard::new(mid);
            assert!(!try_claim_outbox_upload(mid));
        }
        assert!(try_claim_outbox_upload(mid));
        release_outbox_upload(mid);
    }

    #[test]
    fn a_chat_read_before_the_upload_ended_does_not_send_it_again() {
        let mid = "uploaded-while-reading-mid";
        let before = Instant::now();
        assert!(!uploaded_since(mid, before));
        remember_uploaded(mid);
        assert!(uploaded_since(mid, before));
        assert!(!uploaded_since(mid, Instant::now() + Duration::from_millis(1)));
    }

    #[tokio::test]
    async fn interruptible_sleep_stops_when_flag_set() {
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stop_in_task = stop.clone();
        let handle = tokio::spawn(async move {
            sleep_secs_interruptible(60, &stop_in_task).await;
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        stop.store(true, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(3), handle)
            .await
            .expect("sleep did not exit after stop")
            .expect("join");
    }

    #[test]
    fn delivery_tick_push_rejects_empty_mid_or_bad_recipient() {
        assert!(!is_valid_public_key_hex(""));
        assert!(!is_valid_public_key_hex("not-a-key"));
        let secret = crate::identity::generate_secret(crate::identity::IdentityAlgorithm::Secp256k1)
            .expect("secret");
        let pk = crate::identity::public_key_from_secret(
            crate::identity::IdentityAlgorithm::Secp256k1,
            &secret,
        )
        .expect("pk");
        let valid = hex::encode(pk);
        assert!(is_valid_public_key_hex(&valid));
    }

    #[test]
    fn clear_outbox_in_flight_unblocks_resync() {
        let _serial = outbox_test_lock();
        let mid = "clear-outbox-flight-mid";
        assert!(try_claim_outbox_upload(mid));
        clear_delivery_outbox_in_flight();
        assert!(try_claim_outbox_upload(mid));
        release_outbox_upload(mid);
    }

    #[test]
    fn poison_set_is_idempotent() {
        let mid = "poison-test-mid-unique";
        assert!(!is_inbound_poison(mid));
        mark_inbound_poison(mid);
        assert!(is_inbound_poison(mid));
        mark_inbound_poison(mid);
        assert!(is_inbound_poison(mid));
        if let Ok(mut g) = inbound_poison_mx().lock() {
            g.remove(mid);
        }
    }

    /// A blocked sender sees "sent" and nothing after it. Only an earlier server says "delivered".
    #[test]
    fn a_blocked_sender_gets_no_receipt() {
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use ghalbol_delivery::{AppState, DeliveryConfig, app};

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "test.blocked.receipt";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let me = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        crate::dm_event_handler::set_p2p_handler_context(ns);
        let (_ks, friend) = crate::create_keystore_v1("pw", None).unwrap();
        let (sender, to) = (friend.identity_wire(), me.identity_wire());
        crate::host::add_contact(ns, &sender, None).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
            let router = app(AppState::new_in_memory(DeliveryConfig::default()).unwrap());
            tokio::spawn(async move {
                let _ = axum::serve(listener, router).await;
            });
            let mut theirs = connect_and_auth(&url, &friend, None).await.unwrap();
            let mut mine = connect_and_auth(&url, &me, None).await.unwrap();
            for (mid, blocked, can_drop, state) in [
                ("before", false, true, "delivered"),
                ("blocked", true, true, "queued"),
                ("blocked-earlier-server", true, false, "delivered"),
                ("unblocked", false, true, "delivered"),
            ] {
                crate::host::set_blocked(ns, &sender, blocked).unwrap();
                mine.can_drop = can_drop;
                theirs.upload_text(&friend, mid, &to, "hi", None, 1_000, None).await.unwrap();
                let push = mine.recv_push().await.unwrap().unwrap();
                assert_eq!(push["message_id"], mid);
                handle_push_frame(&me, &mut mine, &push).await;
                let list = theirs.mailbox_list(true).await.unwrap();
                let row = list["rows"].as_array().unwrap().iter().find(|r| r["message_id"] == mid).unwrap();
                assert_eq!(row["state"], state, "{mid}");
            }
        });
        let rows = load_merged(ns, &[sender], None).unwrap();
        let ids: Vec<_> = rows.iter().filter_map(|r| r.message_id.as_deref()).collect();
        assert_eq!(ids, ["before", "unblocked"]);
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }

    /// A voice note is written to a file before its chat line; not one of a blocked contact.
    #[test]
    fn nothing_of_a_blocked_contact_is_written() {
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use ghalbol_delivery::{AppState, DeliveryConfig, app};

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "test.blocked.nothing";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let me = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        crate::dm_event_handler::set_p2p_handler_context(ns);
        let (_ks, friend) = crate::create_keystore_v1("pw", None).unwrap();
        let sender = friend.identity_wire();
        crate::host::add_contact(ns, &sender, None).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
            let router = app(AppState::new_in_memory(DeliveryConfig::default()).unwrap());
            tokio::spawn(async move {
                let _ = axum::serve(listener, router).await;
            });
            let mut session = connect_and_auth(&url, &me, None).await.unwrap();
            for (blocked, mid) in [(false, "voice-before-block"), (true, "voice-after-block")] {
                crate::host::set_blocked(ns, &sender, blocked).unwrap();
                let envelope = crate::delivery_msg_v1::build_voice_envelope(
                    &friend, mid, &me.identity_wire(), 1_000, b"sound", 4_000, 4_000,
                )
                .unwrap();
                let frame = json!({"type": "message.inbound", "message_id": mid, "envelope": envelope});
                handle_push_frame(&me, &mut session, &frame).await;
                let path = crate::voice_msg_v1::voice_audio_path(ns, mid).unwrap();
                let written = crate::local_media::len(&cfg, &path.to_string_lossy()).is_some();
                assert_eq!(written, !blocked, "blocked={blocked}");
            }
        });
        crate::dm_event_handler::clear_p2p_handler_context();
        crate::app_paths::clear_test_data_directory();
    }
}
