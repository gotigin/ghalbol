//! Unified message state (E) — single on-disk transcript for all LAN/WAN paths.
//! Full read/write access to the chat transcript, encrypted on disk by [`crate::local_store`].
//! The unencrypted `chat_transcript_v1.json` of earlier versions is taken in on first read.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use fs4::fs_std::FileExt;
use serde_json::Value;
use thiserror::Error;

use crate::message_proof::Proof;
use crate::receipt::{MailboxClaim, Receipt};
use crate::chat_about::{
    About, AboutKind, DELETED, HELD, HIDDEN, Quote, Shown, ShownLine, erase, is_message, is_taken_back, nothing_for,
    shown,
};
use crate::app_paths::{chat_transcript_v1_path, storage_config_for_namespace};
use crate::local_store::{self, Document};
use crate::contacts_v1::{find_by_peer_id, find_by_public_key, is_valid_public_key_hex};
use crate::flow_log;
use crate::public_key_util::{
    legacy_libp2p_peer_id_str_from_public_key_hex, legacy_public_key_from_peer_id_str,
};
use crate::storage::KeystoreStorageError;

static IO_CHAIN: OnceLock<Mutex<()>> = OnceLock::new();
static REVISIONS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();

/// In-memory revision counters only — bound growth across many rooms / namespaces.
const MAX_REVISION_ENTRIES: usize = 4_096;

fn io_chain() -> &'static Mutex<()> {
    IO_CHAIN.get_or_init(|| Mutex::new(()))
}

fn revision_map() -> &'static Mutex<HashMap<String, u64>> {
    REVISIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn prune_revision_map(m: &mut HashMap<String, u64>) {
    while m.len() > MAX_REVISION_ENTRIES {
        // Drop an arbitrary entry; revisions are advisory for UI reload, not durable.
        if let Some(k) = m.keys().next().cloned() {
            m.remove(&k);
        } else {
            break;
        }
    }
}

fn revision_storage_key(app_namespace: &str, view_key: &str) -> String {
    format!(
        "{}|{}",
        app_namespace.trim(),
        view_key.trim().to_ascii_lowercase()
    )
}

/// Canonical UI view key for a thread — prefer contact identity wire when known.
pub fn transcript_view_key(app_namespace: &str, conversation_key: &str) -> String {
    let k = conversation_key.trim();
    if k.is_empty() {
        return String::new();
    }
    if is_valid_public_key_hex(k) {
        return k.to_ascii_lowercase();
    }
    if let Ok(Some(c)) = find_by_peer_id(app_namespace, k) {
        if c.has_public_key() {
            return c.public_key_hex.trim().to_ascii_lowercase();
        }
        return c.conversation_key();
    }
    if let Ok(Some(c)) = find_by_public_key(app_namespace, k) {
        if c.has_public_key() {
            return c.public_key_hex.trim().to_ascii_lowercase();
        }
        return c.conversation_key();
    }
    k.to_string()
}

pub(crate) fn bump_transcript_revision(app_namespace: &str, conversation_key: &str) {
    let view = transcript_view_key(app_namespace, conversation_key);
    if view.is_empty() {
        return;
    }
    let key = revision_storage_key(app_namespace, &view);
    if let Ok(mut m) = revision_map().lock() {
        let e = m.entry(key).or_insert(0);
        *e = e.saturating_add(1);
        prune_revision_map(&mut m);
    }
}

/// Monotonic revision for one canonical view key (in-memory; bumped on every disk mutation).
pub fn thread_revision_for_view(app_namespace: &str, view_key: &str) -> u64 {
    let key = revision_storage_key(app_namespace, view_key);
    revision_map()
        .lock()
        .ok()
        .and_then(|m| m.get(&key).copied())
        .unwrap_or(0)
}

pub fn thread_revision_for_keys(app_namespace: &str, conversation_keys: &[String]) -> u64 {
    let expanded = expand_conversation_keys(app_namespace, conversation_keys);
    let mut views: HashSet<String> = HashSet::new();
    for k in expanded {
        let v = transcript_view_key(app_namespace, &k);
        if !v.is_empty() {
            views.insert(v);
        }
    }
    views
        .iter()
        .map(|v| thread_revision_for_view(app_namespace, v))
        .max()
        .unwrap_or(0)
}

#[derive(Clone, Debug)]
pub struct TranscriptThreadView {
    pub revision: u64,
    pub lines: Vec<ShownLine>,
    pub pinned: Option<Quote>,
    /// True when older lines exist before the returned window (paginated load only).
    pub has_more: bool,
    /// True when newer lines exist after the returned window.
    pub has_newer: bool,
    /// The newest line of the whole chat, also when the window ends before it.
    pub newest: Option<NewestLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewestLine {
    pub message_id: String,
    pub outgoing: bool,
}

/// Where a window ends that does not end at the newest line: so many lines after this message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowEnd {
    pub message_id: String,
    pub newer: usize,
}

/// Most messages a window gets at once: a chat is drawn whole, so a longer page would be slow.
const MAX_PAGE: usize = 500;

/// Paginated thread view: when [limit] is `Some(n)`, returns at most the newest `n`
/// lines and sets `has_more` if older lines exist. `None` returns the full thread
/// (`has_more = false`). Lines stay in ascending (oldest-first) order either way.
///
/// The UI grows `limit` on scroll-up rather than fetching the entire transcript at
/// once; the full merged set is still read from disk, but only a bounded window is
/// serialized to the UI, which is the dominant rendering cost.
#[cfg(test)]
pub fn thread_view_limited(
    app_namespace: &str,
    conversation_keys: &[String],
    match_inbound_from_peer_id: Option<&str>,
    limit: Option<usize>,
) -> Result<TranscriptThreadView, TranscriptStoreError> {
    thread_view_until(app_namespace, conversation_keys, match_inbound_from_peer_id, limit, None)
}

/// Like [`thread_view_limited`], with a window that may end earlier. A message that is not in the
/// chat leaves the window at the newest line.
pub fn thread_view_until(
    app_namespace: &str,
    conversation_keys: &[String],
    match_inbound_from_peer_id: Option<&str>,
    limit: Option<usize>,
    end: Option<&WindowEnd>,
) -> Result<TranscriptThreadView, TranscriptStoreError> {
    let Shown { lines: mut all, pinned } =
        shown(load_merged(app_namespace, conversation_keys, match_inbound_from_peer_id)?);
    let revision = thread_revision_for_keys(app_namespace, conversation_keys);
    let newest = all.last().map(|l| NewestLine {
        message_id: l.line.message_id.clone().unwrap_or_default(),
        outgoing: l.line.outgoing,
    });
    let count = all.len();
    if let Some(end) = end
        && let Some(at) = all.iter().position(|l| l.line.message_id.as_deref() == Some(&end.message_id))
    {
        all.truncate(at.saturating_add(1).saturating_add(end.newer));
    }
    let has_newer = all.len() < count;
    let (lines, has_more) = match limit {
        Some(n) => {
            let n = n.clamp(1, MAX_PAGE);
            if n < all.len() {
                let start = all.len() - n;
                (all.split_off(start), true)
            } else {
                (all, false)
            }
        }
        _ => (all, false),
    };
    Ok(TranscriptThreadView {
        revision,
        lines,
        pinned,
        has_more,
        has_newer,
        newest,
    })
}

/// One in-process mutex + cross-process flock for the duration of a read/modify/write.
struct TranscriptIoGuard {
    _process: MutexGuard<'static, ()>,
    _lock_file: File,
}

impl TranscriptIoGuard {
    fn acquire(path: &Path) -> Result<Self, TranscriptStoreError> {
        let process = io_chain().lock().map_err(|_| {
            TranscriptStoreError::Io(std::io::Error::other("transcript io mutex poisoned"))
        })?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let lock_path = path.with_extension("json.lock");
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;
        lock_file.lock_exclusive().map_err(|e| {
            TranscriptStoreError::Io(std::io::Error::other(format!(
                "transcript flock {lock_path:?}: {e}"
            )))
        })?;
        Ok(Self {
            _process: process,
            _lock_file: lock_file,
        })
    }

    fn for_namespace(app_namespace: &str) -> Result<(Self, PathBuf), TranscriptStoreError> {
        let path = resolve_transcript_path(app_namespace)?;
        Ok((Self::acquire(&path)?, path))
    }
}

/// Serialize transcript reads/writes that take an explicit on-disk path (`chat_server` upkeep).
pub(crate) fn with_transcript_path<T>(
    path: &Path,
    f: impl FnOnce(&Path) -> Result<T, TranscriptStoreError>,
) -> Result<T, TranscriptStoreError> {
    let _guard = TranscriptIoGuard::acquire(path)?;
    f(path)
}

#[derive(Clone, Debug)]
pub struct StoredChatLine {
    pub local_id: String,
    pub text: String,
    pub outgoing: bool,
    pub from: Option<String>,
    pub message_id: Option<String>,
    pub delivery: String,
    pub created_at_ms: Option<i64>,
    /// Inbound: when this device first accepted the text. Outbound: peer's `ack_received.received_at_ms`.
    pub received_at_ms: Option<i64>,
    pub read_ack_sent: bool,
    pub played_ack_sent: bool,
    /// The message this one answers, reacts to, pins or deletes.
    pub about: Option<About>,
    /// Signature of the sender over this message; none from versions before it existed.
    pub proof: Option<Proof>,
    /// Outbound: the furthest receipt the recipient signed for it.
    pub receipt: Option<Receipt>,
    /// The other person sent it again after we lost it, and nothing proves who wrote it.
    pub no_proof: bool,
    /// `"text"` (default), `"voice"`, `"attachment_offer"`, …
    pub msg_kind: String,
    pub duration_ms: Option<u32>,
    /// Local Opus/file path after decrypt (per-device; not on the wire).
    pub audio_path: Option<String>,
    pub file_name: Option<String>,
    /// What the sender wrote below a photo or file.
    pub caption: Option<String>,
    pub mime_type: Option<String>,
    pub size_bytes: Option<u64>,
    pub local_path: Option<String>,
}

impl StoredChatLine {
    pub fn to_json(&self) -> Value {
        let mut m = serde_json::json!({
            "local_id": self.local_id,
            "text": self.text,
            "outgoing": self.outgoing,
            "delivery": self.delivery,
        });
        if let Some(f) = &self.from {
            m["from"] = Value::String(f.clone());
        }
        if let Some(mid) = &self.message_id {
            m["message_id"] = Value::String(mid.clone());
        }
        if let Some(t) = self.created_at_ms {
            m["created_at_ms"] = Value::Number(t.into());
        }
        if let Some(t) = self.received_at_ms {
            m["received_at_ms"] = Value::Number(t.into());
        }
        if self.read_ack_sent {
            m["read_ack_sent"] = Value::Bool(true);
        }
        if self.played_ack_sent {
            m["played_ack_sent"] = Value::Bool(true);
        }
        if let Some(about) = &self.about {
            m["about"] = about.to_json();
        }
        if let Some(proof) = &self.proof {
            m["proof"] = proof.to_json();
        }
        if let Some(receipt) = &self.receipt {
            m["receipt"] = receipt.to_json();
        }
        if self.no_proof {
            m["no_proof"] = Value::Bool(true);
        }
        let kind = self.msg_kind.trim();
        if !kind.is_empty() && kind != "text" {
            m["msg_kind"] = Value::String(kind.to_string());
        }
        if let Some(d) = self.duration_ms {
            m["duration_ms"] = Value::Number(d.into());
        }
        if let Some(p) = &self.audio_path {
            m["audio_path"] = Value::String(p.clone());
        }
        if let Some(n) = &self.file_name {
            m["file_name"] = Value::String(n.clone());
        }
        if let Some(c) = &self.caption {
            m["caption"] = Value::String(c.clone());
        }
        if let Some(mt) = &self.mime_type {
            m["mime_type"] = Value::String(mt.clone());
        }
        if let Some(sz) = self.size_bytes {
            m["size_bytes"] = Value::Number(sz.into());
        }
        if let Some(p) = &self.local_path {
            m["local_path"] = Value::String(p.clone());
        }
        m
    }

    pub fn from_json(raw: &Value) -> Option<Self> {
        let obj = raw.as_object()?;
        let local_id = obj.get("local_id")?.as_str()?.trim();
        if local_id.is_empty() {
            return None;
        }
        let text = obj
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let file_name = obj
            .get("file_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let t = text.trim();
                t.strip_prefix('📎').map(|rest| rest.trim()).and_then(|name| {
                    if name.is_empty() {
                        None
                    } else {
                        Some(name.to_string())
                    }
                })
            });
        let raw_kind = obj
            .get("msg_kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let msg_kind = if !raw_kind.is_empty() && raw_kind != "text" {
            raw_kind.to_string()
        } else if file_name.is_some() || text.trim_start().starts_with('📎') {
            // Legacy / clobbered rows lost msg_kind — still render as attachments.
            "attachment_offer".to_string()
        } else {
            "text".to_string()
        };
        Some(Self {
            local_id: local_id.to_string(),
            text,
            outgoing: obj.get("outgoing").and_then(|v| v.as_bool()) == Some(true),
            from: obj.get("from").and_then(|v| v.as_str()).map(str::to_string),
            message_id: obj
                .get("message_id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            delivery: obj
                .get("delivery")
                .and_then(|v| v.as_str())
                .unwrap_or("pending")
                .to_string(),
            created_at_ms: obj.get("created_at_ms").and_then(|v| v.as_i64()),
            received_at_ms: obj.get("received_at_ms").and_then(|v| v.as_i64()),
            read_ack_sent: obj.get("read_ack_sent").and_then(|v| v.as_bool()) == Some(true),
            played_ack_sent: obj.get("played_ack_sent").and_then(|v| v.as_bool()) == Some(true),
            about: obj.get("about").and_then(About::from_json),
            proof: obj.get("proof").and_then(Proof::from_json),
            receipt: obj.get("receipt").and_then(Receipt::from_json),
            no_proof: obj.get("no_proof").and_then(|v| v.as_bool()) == Some(true),
            msg_kind,
            duration_ms: obj
                .get("duration_ms")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
            audio_path: obj
                .get("audio_path")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            file_name,
            caption: obj.get("caption").and_then(|v| v.as_str()).map(str::to_string),
            mime_type: obj
                .get("mime_type")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            size_bytes: obj.get("size_bytes").and_then(|v| v.as_u64()),
            local_path: obj
                .get("local_path")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        })
    }
}

#[derive(Debug, Error)]
pub enum TranscriptStoreError {
    #[error("storage: {0}")]
    Storage(#[from] KeystoreStorageError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("transcript: {0}")]
    Transcript(#[from] crate::dm_transcript_v1::TranscriptError),
}

pub fn resolve_transcript_path(app_namespace: &str) -> Result<PathBuf, TranscriptStoreError> {
    Ok(chat_transcript_v1_path(&storage_config_for_namespace(
        app_namespace,
    ))?)
}

fn decode_root_lenient(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(serde_json::json!({}));
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return v.is_object().then_some(v);
    }
    if !trimmed.starts_with('{') {
        return None;
    }
    // Prefix validity is not monotonic in length (a longer cut can be invalid while a
    // shorter one parses), so scan closing braces from the right — interrupted writes and
    // suffix garbage after a complete object both recover the last full object.
    let mut attempts = 0u32;
    for (idx, b) in trimmed.as_bytes().iter().enumerate().rev() {
        if *b != b'}' {
            continue;
        }
        attempts += 1;
        if attempts > 64 {
            break;
        }
        let end = idx + 1;
        if end < 2 {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(&trimmed[..end]) {
            if v.is_object() {
                return Some(v);
            }
        }
    }
    None
}

/// Soft ceiling so a runaway / hostile transcript file cannot force a multi‑hundred‑MiB map.
const MAX_TRANSCRIPT_JSON_BYTES: u64 = 64 * 1024 * 1024;

fn read_root_bytes_capped(path: &Path) -> Result<Option<String>, TranscriptStoreError> {
    if !path.exists() {
        return Ok(None);
    }
    if fs::metadata(path)?.len() > MAX_TRANSCRIPT_JSON_BYTES {
        return Err(TranscriptStoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "chat_transcript_v1.json exceeds size limit",
        )));
    }
    let bytes = fs::read(path)?;
    match String::from_utf8(bytes) {
        Ok(s) => Ok(Some(s)),
        Err(_) => Ok(None),
    }
}

fn file_modified(path: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn root_has_thread_data(root: &Value) -> bool {
    root.as_object().is_some_and(|ns_map| {
        ns_map.values().any(|ns| {
            ns.as_object().is_some_and(|threads| {
                threads.values().any(|t| t.as_array().is_some_and(|a| !a.is_empty()))
            })
        })
    })
}

/// After a crash between tmp `sync_all` and `rename`, the durable bytes may only exist in `.json.tmp`.
fn adopt_durable_tmp(path: &Path, tmp_path: &Path) -> Result<(), TranscriptStoreError> {
    if fs::rename(tmp_path, path).is_err() && tmp_path.exists() {
        let _ = fs::remove_file(tmp_path);
    }
    Ok(())
}

/// The unencrypted file earlier versions wrote, including what an interrupted save left in its tmp.
fn read_plain_root(path: &Path) -> Result<Value, TranscriptStoreError> {
    let tmp_path = path.with_extension("json.tmp");
    let main_raw = read_root_bytes_capped(path)?;
    let tmp_raw = read_root_bytes_capped(&tmp_path)?;
    let main_decoded = main_raw.as_deref().and_then(decode_root_lenient);
    let tmp_decoded = tmp_raw.as_deref().and_then(decode_root_lenient);

    let prefer_tmp = match (&main_decoded, &tmp_decoded) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(main), Some(tmp)) => {
            if !root_has_thread_data(main) && root_has_thread_data(tmp) {
                true
            } else {
                matches!(
                    (file_modified(path), file_modified(&tmp_path)),
                    (Some(m), Some(t)) if t >= m
                )
            }
        }
    };

    if prefer_tmp {
        if let Some(v) = tmp_decoded {
            adopt_durable_tmp(path, &tmp_path)?;
            return Ok(v);
        }
    }

    if let Some(v) = main_decoded {
        if tmp_path.exists() && tmp_decoded.is_none() {
            let _ = fs::remove_file(&tmp_path);
        }
        return Ok(v);
    }
    if let Some(v) = tmp_decoded {
        adopt_durable_tmp(path, &tmp_path)?;
        return Ok(v);
    }
    Ok(serde_json::json!({}))
}

fn chats_document(path: &Path) -> Document<'_> {
    Document {
        plain: path,
        label: "chats",
        max_bytes: MAX_TRANSCRIPT_JSON_BYTES,
    }
}

/// `path` names the store by its unencrypted file; the data itself is in the sealed document.
/// An unencrypted file found next to it is merged in and removed here, before anything is returned.
pub(crate) fn read_root_unlocked(path: &Path) -> Result<Value, TranscriptStoreError> {
    let doc = chats_document(path);
    let key = local_store::current_key()?;
    let sealed = match doc.read(&key)? {
        Some(json) => serde_json::from_slice(&json)?,
        None => serde_json::json!({}),
    };
    if !doc.has_plain() {
        return Ok(sealed);
    }
    let unreadable = doc.unreadable_plain(plain_is_readable)?;
    let merged = merge_roots(sealed, read_plain_root(path)?);
    doc.replace_plain(&key, &serde_json::to_vec(&merged)?, &unreadable)?;
    Ok(merged)
}

#[cfg(test)]
pub(crate) fn block_saving(ns: &str) -> std::path::PathBuf {
    let path = resolve_transcript_path(ns).unwrap();
    let mut tmp = chats_document(&path).sealed_path(&local_store::current_key().unwrap()).into_os_string();
    tmp.push(".tmp");
    fs::create_dir_all(&tmp).unwrap();
    tmp.into()
}

fn plain_is_readable(path: &Path) -> Result<bool, TranscriptStoreError> {
    Ok(read_root_bytes_capped(path)?
        .as_deref()
        .and_then(decode_root_lenient)
        .is_some())
}

/// Add every thread and line of `from` that `into` lacks.
fn merge_roots(mut into: Value, from: Value) -> Value {
    let (Some(into_ns), Value::Object(from_ns)) = (into.as_object_mut(), from) else {
        return into;
    };
    for (ns, threads) in from_ns {
        let Value::Object(threads) = threads else {
            continue;
        };
        let target = into_ns.entry(ns).or_insert_with(|| serde_json::json!({}));
        let Some(target) = target.as_object_mut() else {
            continue;
        };
        for (conversation, lines) in threads {
            match target.get_mut(&conversation) {
                Some(have) => *have = merge_threads(have, &lines),
                None => {
                    target.insert(conversation, lines);
                }
            }
        }
    }
    into
}

fn merge_threads(have: &Value, add: &Value) -> Value {
    let parse = |v: &Value| -> Vec<StoredChatLine> {
        v.as_array()
            .map(|a| a.iter().filter_map(StoredChatLine::from_json).collect())
            .unwrap_or_default()
    };
    let mut lines = parse(have);
    let known: HashSet<String> = lines.iter().map(|l| l.local_id.clone()).collect();
    lines.extend(parse(add).into_iter().filter(|l| {
        // Lines with a message id are matched by `dedupe_lines`.
        !l.message_id.as_deref().unwrap_or("").trim().is_empty() || !known.contains(&l.local_id)
    }));
    Value::Array(dedupe_lines(lines).iter().map(|l| l.to_json()).collect())
}

fn write_root_unlocked(path: &Path, root: &Value) -> Result<(), TranscriptStoreError> {
    let json = serde_json::to_vec(root)?;
    let written = chats_document(path).write(&local_store::current_key()?, &json);
    CHANGE_VERSION.fetch_add(1, Ordering::SeqCst);
    Ok(written?)
}

static CHANGE_VERSION: AtomicU64 = AtomicU64::new(0);

/// Grows with every write to the chats. Work that is repeated can stop here instead of reading and
/// decrypting all of them for nothing.
pub(crate) fn chats_change_version() -> u64 {
    CHANGE_VERSION.load(Ordering::SeqCst)
}

/// Take in the unencrypted transcript of an abandoned folder, then remove it there.
pub(crate) fn absorb_plain_transcript(
    app_namespace: &str,
    abandoned: &Path,
) -> Result<(), TranscriptStoreError> {
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let old = chats_document(abandoned);
    let unreadable = old.unreadable_plain(plain_is_readable)?;
    let merged = merge_roots(read_root_unlocked(&path)?, read_plain_root(abandoned)?);
    write_root_unlocked(&path, &merged)?;
    old.discard_plain(&local_store::current_key()?, &unreadable, &path)?;
    Ok(())
}

/// Every chat as it is stored: `{conversation: [message, …]}`.
pub(crate) fn export_chats(app_namespace: &str) -> Result<Value, TranscriptStoreError> {
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    Ok(read_root_unlocked(&path)?.get_mut(app_namespace).map(Value::take).unwrap_or_default())
}

/// Add chats from [`export_chats`]. Messages here already are kept.
pub(crate) fn merge_chats(app_namespace: &str, chats: Value) -> Result<(), TranscriptStoreError> {
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let conversations: Vec<String> = chats.as_object().into_iter().flat_map(|c| c.keys().cloned()).collect();
    let merged = merge_roots(read_root_unlocked(&path)?, serde_json::json!({ app_namespace: chats }));
    write_root_unlocked(&path, &merged)?;
    for conversation in &conversations {
        bump_transcript_revision(app_namespace, conversation);
    }
    Ok(())
}

/// Add messages of one chat that came back from the other person, or rows for parts of such an
/// answer. What is here already stays as it is, and what was deleted here stays deleted.
pub(crate) fn add_history(
    app_namespace: &str,
    conversation_key: &str,
    lines: Vec<StoredChatLine>,
) -> Result<(), TranscriptStoreError> {
    let (guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let mut seen: HashSet<String> = expand_conversation_keys(app_namespace, &[conversation_key.to_string()])
        .iter()
        .filter_map(|key| all.get(app_namespace)?.get(key)?.as_array())
        .flatten()
        .filter_map(|row| Some(row.get("message_id")?.as_str()?.trim().to_string()))
        .collect();
    let new: Vec<Value> = lines
        .into_iter()
        .filter(|l| l.message_id.as_ref().is_some_and(|id| seen.insert(id.trim().to_string())))
        .map(|l| l.to_json())
        .collect();
    all = merge_roots(all, serde_json::json!({ app_namespace: { conversation_key: new } }));
    let left = match all.get_mut(app_namespace).and_then(Value::as_object_mut) {
        Some(threads) => settle_deletions(app_namespace, conversation_key, threads),
        None => Leftovers::default(),
    };
    write_root_unlocked(&path, &all)?;
    bump_transcript_revision(app_namespace, conversation_key);
    drop(guard);
    remove_leftovers(app_namespace, left);
    Ok(())
}

/// Changes whenever the stored chats do.
pub(crate) fn chats_stamp(app_namespace: &str) -> Option<(std::time::SystemTime, u64)> {
    let path = chat_transcript_v1_path(&storage_config_for_namespace(app_namespace)).ok()?;
    let meta = fs::metadata(chats_document(&path).sealed_path(&local_store::current_key().ok()?)).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Whether every message of the unencrypted file `old` is in the store.
pub(crate) fn has_all_of(app_namespace: &str, old: &Path) -> Result<bool, TranscriptStoreError> {
    if !plain_is_readable(old)? {
        return Ok(false);
    }
    let old = read_plain_root(old)?;
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let now = read_root_unlocked(&path)?;
    let ids = |root: &Value| -> HashSet<String> {
        let threads = root.get(app_namespace).and_then(Value::as_object);
        threads
            .into_iter()
            .flat_map(|t| t.values())
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(StoredChatLine::from_json)
            .map(|line| line.message_id.unwrap_or(line.local_id))
            .collect()
    };
    Ok(ids(&old).is_subset(&ids(&now)))
}

fn delivery_rank(delivery: &str) -> i32 {
    match delivery {
        "pending" => 0,
        // Failed may replace pending/sent (expiry / hard upload error) but must not
        // demote delivered/read.
        "failed" => 1,
        "sent" => 2,
        "delivered" => 3,
        // A large file can arrive while the app of the other person is closed, and be seen later.
        "downloaded" => 4,
        "read" => 5,
        "played" => 6,
        _ => 0,
    }
}

/// Mark an outbound row failed (mailbox expired or permanent upload error).
/// Allows `pending`/`sent` → `failed`; never demotes `delivered`/`read`.
pub fn patch_outgoing_failed(
    app_namespace: &str,
    conversation_key: &str,
    message_id: &str,
) -> Result<bool, TranscriptStoreError> {
    let mid = message_id.trim();
    if mid.is_empty() || conversation_key.trim().is_empty() {
        return Ok(false);
    }
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let Some(ns_obj) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return Ok(false);
    };
    let keys = expand_conversation_keys(app_namespace, &[conversation_key.to_string()]);
    let mut changed = false;
    for ck in keys {
        let Some(thread) = ns_obj.get_mut(ck.as_str()).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        for item in thread.iter_mut() {
            let Some(parsed) = StoredChatLine::from_json(item) else {
                continue;
            };
            if !parsed.outgoing || parsed.message_id.as_deref().unwrap_or("").trim() != mid {
                continue;
            }
            let cur = delivery_rank(&parsed.delivery);
            // Only pending (0) or sent (2); failed itself is 1 — skip no-ops.
            if parsed.delivery == "failed" || cur >= delivery_rank("delivered") {
                continue;
            }
            let mut next = parsed;
            next.delivery = "failed".to_string();
            *item = next.to_json();
            changed = true;
        }
    }
    if changed {
        flow_log::info(
            "Transcript",
            format!("patched outgoing delivery=failed mid={mid} conv={conversation_key}"),
        );
        write_root_unlocked(&path, &all)?;
        bump_transcript_revision(app_namespace, conversation_key);
    }
    Ok(changed)
}

fn pick_better_duplicate(a: &StoredChatLine, b: &StoredChatLine) -> StoredChatLine {
    let amid = a.message_id.as_deref().unwrap_or("").trim();
    let bmid = b.message_id.as_deref().unwrap_or("").trim();
    if amid.is_empty() && !bmid.is_empty() {
        return b.clone();
    }
    if bmid.is_empty() && !amid.is_empty() {
        return a.clone();
    }
    if a.outgoing && b.outgoing {
        if delivery_rank(&b.delivery) > delivery_rank(&a.delivery) {
            return b.clone();
        }
        if delivery_rank(&a.delivery) > delivery_rank(&b.delivery) {
            return a.clone();
        }
        // Same delivery rank — keep first peer `received_at_ms` (recipient authority).
        match (a.received_at_ms, b.received_at_ms) {
            (Some(_), None) => return a.clone(),
            (None, Some(_)) => return b.clone(),
            _ => {}
        }
        return a.clone();
    }
    if !a.outgoing && !b.outgoing {
        // Inbound: prefer played/read ack sent, then earliest accept time, then richer local media.
        if a.played_ack_sent != b.played_ack_sent {
            return if b.played_ack_sent {
                b.clone()
            } else {
                a.clone()
            };
        }
        if a.read_ack_sent != b.read_ack_sent {
            return if b.read_ack_sent {
                b.clone()
            } else {
                a.clone()
            };
        }
        let ar = a.received_at_ms.or(a.created_at_ms).unwrap_or(0);
        let br = b.received_at_ms.or(b.created_at_ms).unwrap_or(0);
        if ar > 0 && br > 0 && ar != br {
            return if ar <= br { a.clone() } else { b.clone() };
        }
        if a.local_path.as_deref().unwrap_or("").is_empty()
            && !b.local_path.as_deref().unwrap_or("").is_empty()
        {
            return b.clone();
        }
        if a.audio_path.as_deref().unwrap_or("").is_empty()
            && !b.audio_path.as_deref().unwrap_or("").is_empty()
        {
            return b.clone();
        }
        return a.clone();
    }
    // Mixed polarity for the same message_id is unexpected — keep the outgoing row's ticks.
    if a.outgoing {
        a.clone()
    } else {
        b.clone()
    }
}

fn line_sort_key(line: &StoredChatLine) -> (i64, String, String) {
    (
        line.created_at_ms.unwrap_or(0),
        line.message_id.as_deref().unwrap_or("").trim().to_string(),
        line.local_id.clone(),
    )
}

/// Insert so thread order matches [`dedupe_lines`] / hub chat sort (`created_at_ms`, then `message_id`).
fn insert_line_in_thread_order(existing: &mut Vec<StoredChatLine>, line: StoredChatLine) {
    let key = line_sort_key(&line);
    let pos = existing
        .iter()
        .position(|e| line_sort_key(e) > key)
        .unwrap_or(existing.len());
    existing.insert(pos, line);
}

fn dedupe_lines(lines: Vec<StoredChatLine>) -> Vec<StoredChatLine> {
    if lines.len() < 2 {
        return lines;
    }
    let mut by_mid: HashMap<String, StoredChatLine> = HashMap::new();
    let mut no_mid: Vec<StoredChatLine> = Vec::new();
    for line in lines {
        let mid = line.message_id.as_deref().unwrap_or("").trim();
        if !mid.is_empty() {
            by_mid
                .entry(mid.to_string())
                .and_modify(|prev| *prev = pick_better_duplicate(prev, &line))
                .or_insert(line);
        } else {
            no_mid.push(line);
        }
    }
    let mut kept: Vec<StoredChatLine> = by_mid.into_values().chain(no_mid).collect();
    kept.sort_by(|a, b| line_sort_key(a).cmp(&line_sort_key(b)));
    kept
}

/// Include legacy/alternate thread keys (peer id vs public key hex) for the same contact.
fn expand_conversation_keys(app_namespace: &str, conversation_keys: &[String]) -> Vec<String> {
    let mut out: HashSet<String> = conversation_keys
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    for key in conversation_keys {
        let k = key.trim();
        if k.is_empty() || k == "solo" {
            continue;
        }
        if let Ok(Some(c)) = find_by_peer_id(app_namespace, k) {
            out.insert(c.conversation_key());
            if is_valid_public_key_hex(&c.public_key_hex) {
                out.insert(c.public_key_hex.trim().to_string());
            }
        }
        if let Ok(Some(c)) = find_by_public_key(app_namespace, k) {
            out.insert(c.conversation_key());
            if is_valid_public_key_hex(&c.public_key_hex) {
                out.insert(c.public_key_hex.trim().to_string());
            }
        }
        if is_valid_public_key_hex(k) {
            if let Some(legacy_pid) = legacy_libp2p_peer_id_str_from_public_key_hex(k) {
                out.insert(legacy_pid);
            }
        } else if let Some(pk) = legacy_public_key_from_peer_id_str(k) {
            let pk = pk.clone();
            out.insert(pk.clone());
            if let Some(legacy_pid) = legacy_libp2p_peer_id_str_from_public_key_hex(&pk) {
                out.insert(legacy_pid);
            }
        }
    }
    out.into_iter().collect()
}

/// Every chat, read and decrypted once. A pass over several chats then takes each one's lines from
/// this, instead of reading the file again for every chat.
pub(crate) fn read_chats(app_namespace: &str) -> Result<Value, TranscriptStoreError> {
    let path = resolve_transcript_path(app_namespace)?;
    if let Some(all) = read_at_once(&path) {
        return Ok(all);
    }
    let _guard = TranscriptIoGuard::acquire(&path)?;
    read_root_unlocked(&path)
}

fn read_at_once(path: &Path) -> Option<Value> {
    let json = chats_document(path).read_at_once(&local_store::current_key().ok()?)?;
    serde_json::from_slice(&json).ok()
}

/// The lines of one chat, from chats already read with [`read_chats`].
pub(crate) fn merged_lines(
    all: &Value,
    app_namespace: &str,
    conversation_keys: &[String],
    match_inbound_from_peer_id: Option<&str>,
) -> Vec<StoredChatLine> {
    let ns = all.get(app_namespace);
    let Some(ns_obj) = ns.and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    let expanded = expand_conversation_keys(app_namespace, conversation_keys);
    let keys: HashSet<&str> = expanded
        .iter()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    let from_peer = match_inbound_from_peer_id.unwrap_or("").trim();
    let mut by_mid: HashMap<String, StoredChatLine> = HashMap::new();
    let mut no_mid: HashMap<String, StoredChatLine> = HashMap::new();

    for (thread_key, thread) in ns_obj {
        let Some(arr) = thread.as_array() else {
            continue;
        };
        let mut include = keys.contains(thread_key.as_str());
        if !include && !from_peer.is_empty() {
            for item in arr {
                if let Some(line) = StoredChatLine::from_json(item) {
                    if line.from.as_deref().unwrap_or("").trim() == from_peer {
                        include = true;
                        break;
                    }
                }
            }
        }
        if !include {
            continue;
        }
        for item in arr {
            let Some(line) = StoredChatLine::from_json(item) else {
                continue;
            };
            let mid = line.message_id.as_deref().unwrap_or("").trim();
            if !mid.is_empty() {
                by_mid
                    .entry(mid.to_string())
                    .and_modify(|prev| *prev = pick_better_duplicate(prev, &line))
                    .or_insert(line);
            } else {
                no_mid.insert(line.local_id.clone(), line);
            }
        }
    }
    dedupe_lines(by_mid.into_values().chain(no_mid.into_values()).collect())
}

/// Same merge buckets [`load_merged`] dedupes — block re-append under an alternate key.
fn message_id_in_merged_threads(
    app_namespace: &str,
    conversation_key: &str,
    ns_obj: &serde_json::Map<String, Value>,
    message_id: &str,
) -> bool {
    let keys: HashSet<String> = expand_conversation_keys(app_namespace, &[conversation_key.to_string()])
        .into_iter()
        .collect();
    for (thread_key, thread) in ns_obj {
        if !keys.contains(thread_key) {
            continue;
        }
        let Some(arr) = thread.as_array() else {
            continue;
        };
        for item in arr {
            let Some(parsed) = StoredChatLine::from_json(item) else {
                continue;
            };
            if parsed.message_id.as_deref().unwrap_or("").trim() == message_id {
                return true;
            }
        }
    }
    false
}

pub fn load_merged(
    app_namespace: &str,
    conversation_keys: &[String],
    match_inbound_from_peer_id: Option<&str>,
) -> Result<Vec<StoredChatLine>, TranscriptStoreError> {
    Ok(merged_lines(
        &read_chats(app_namespace)?,
        app_namespace,
        conversation_keys,
        match_inbound_from_peer_id,
    ))
}

/// What the outgoing text `message_id` is about, if anything.
pub(crate) fn outgoing_about(app_namespace: &str, conversation_key: &str, message_id: &str) -> Option<About> {
    load_merged(app_namespace, &[conversation_key.to_string()], None)
        .ok()?
        .into_iter()
        .find(|row| row.outgoing && row.message_id.as_deref() == Some(message_id))?
        .about
}

/// What erased messages leave to be removed once the transcript is written.
#[derive(Default)]
struct Leftovers {
    files: Vec<String>,
    messages: Vec<String>,
}

/// Remove the content of rows of these threads that `erase_as` names a kind for.
fn erase_rows(
    threads: &mut serde_json::Map<String, Value>,
    keys: &[String],
    erase_as: impl Fn(&StoredChatLine) -> Option<&'static str>,
) -> Leftovers {
    let mut left = Leftovers::default();
    for key in keys {
        let Some(thread) = threads.get_mut(key).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        for item in thread {
            let Some(line) = StoredChatLine::from_json(item) else {
                continue;
            };
            if line.msg_kind == HIDDEN {
                continue;
            }
            if let Some(kind) = erase_as(&line).filter(|k| *k != line.msg_kind) {
                *item = erase(&line, kind).to_json();
                left.files.extend(line.local_path.into_iter().chain(line.audio_path));
                if line.msg_kind == "attachment_offer" {
                    left.messages.extend(line.message_id);
                }
            }
        }
    }
    left
}

/// Apply every deletion to its message, whichever of the two arrived first. A deletion counts
/// only for a message of the same sender.
fn settle_deletions(
    app_namespace: &str,
    conversation_key: &str,
    threads: &mut serde_json::Map<String, Value>,
) -> Leftovers {
    let keys = expand_conversation_keys(app_namespace, &[conversation_key.to_string()]);
    let gone: HashSet<(String, bool)> = keys
        .iter()
        .filter_map(|k| threads.get(k)?.as_array())
        .flatten()
        .filter(|item| item.get("about").is_some())
        .filter_map(StoredChatLine::from_json)
        .filter_map(|l| l.about.filter(|a| a.kind == AboutKind::Delete).map(|a| (a.id, l.outgoing)))
        .collect();
    let left = if gone.is_empty() {
        Leftovers::default()
    } else {
        erase_rows(threads, &keys, |line| {
            let id = line.message_id.clone()?;
            // A message taken back before it arrived left a row that shows nothing.
            (is_message(line.about.as_ref()) && gone.contains(&(id, line.outgoing))).then_some(DELETED)
        })
    };
    erase_edits_of_erased(threads, &keys);
    left
}

/// Nothing that an erased message ever said may stay, whichever of its edits comes when.
fn erase_edits_of_erased(threads: &mut serde_json::Map<String, Value>, keys: &[String]) {
    let erased: HashSet<String> = keys
        .iter()
        .filter_map(|k| threads.get(k)?.as_array())
        .flatten()
        .filter(|item| matches!(item.get("msg_kind").and_then(Value::as_str), Some(DELETED | HIDDEN)))
        .filter_map(|item| Some(item.get("message_id")?.as_str()?.to_string()))
        .collect();
    if erased.is_empty() {
        return;
    }
    erase_rows(threads, keys, |line| {
        let about = line.about.as_ref().filter(|a| a.kind == AboutKind::Edit)?;
        erased.contains(&about.id).then_some(HIDDEN)
    });
}

fn taken_back(line: &StoredChatLine) -> bool {
    line.outgoing && line.message_id.as_deref().is_some_and(|id| is_taken_back(id, line.about.as_ref()))
}

/// Set how far an outgoing row got. A receipt for a message that is still to be replaced in the
/// mailbox says that the other device has the message itself, so the chat shows that it was deleted.
fn with_delivery(row: StoredChatLine, delivery: &str) -> StoredChatLine {
    let arrived = delivery_rank(delivery) >= delivery_rank("delivered");
    let mut next = if arrived && row.delivery == "pending" && taken_back(&row) { erase(&row, DELETED) } else { row };
    next.delivery = delivery.to_string();
    next
}

/// Take back what the other device does not have yet of an own message: the message and its edits.
/// Nothing of them stays here, and [`nothing_for`] each one waits to be sent in its place. Returns
/// their ids.
pub(crate) fn take_back(
    app_namespace: &str,
    conversation_key: &str,
    message_id: &str,
) -> Result<Vec<String>, TranscriptStoreError> {
    let (guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let Some(threads) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return Ok(Vec::new());
    };
    let (mut ids, mut left) = (Vec::new(), Leftovers::default());
    for key in expand_conversation_keys(app_namespace, &[conversation_key.to_string()]) {
        for item in threads.get_mut(&key).and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(line) = StoredChatLine::from_json(item) else {
                continue;
            };
            let id = line.message_id.clone().unwrap_or_default();
            let part = match &line.about {
                Some(a) if a.kind == AboutKind::Edit => a.id == message_id,
                about => id == message_id && is_message(about.as_ref()),
            };
            let waits = matches!(line.delivery.as_str(), "pending" | "failed" | "sent");
            let gone = matches!(line.msg_kind.as_str(), DELETED | HIDDEN | "call_event");
            if !(line.outgoing && part && waits) || gone {
                continue;
            }
            let mut nothing = erase(&line, if line.delivery == "sent" { HELD } else { "text" });
            nothing.about = nothing_for(&id);
            nothing.delivery = "pending".to_string();
            *item = nothing.to_json();
            if line.msg_kind == "attachment_offer" {
                left.messages.push(id.clone());
            }
            ids.push(id);
            left.files.extend(line.local_path.into_iter().chain(line.audio_path));
        }
    }
    if !ids.is_empty() {
        write_root_unlocked(&path, &all)?;
        bump_transcript_revision(app_namespace, conversation_key);
    }
    drop(guard);
    remove_leftovers(app_namespace, left);
    Ok(ids)
}

/// The mailbox took what was sent under this id. `nothing`: that was only [`nothing_for`] the
/// message; `replaced`: it stands in the place of what the mailbox held.
pub(crate) fn uploaded(
    app_namespace: &str,
    conversation_key: &str,
    message_id: &str,
    nothing: bool,
    replaced: bool,
) -> Result<bool, TranscriptStoreError> {
    let changed = change_taken_back(app_namespace, conversation_key, message_id, |row| {
        if !nothing {
            // The message itself was on its way when it was taken back.
            row.msg_kind = HELD.to_string();
            return;
        }
        // Not held any more: the other device had fetched it already.
        let too_late = row.msg_kind == HELD && !replaced;
        *row = if too_late { erase(row, DELETED) } else { row.clone() };
        if !too_late {
            row.msg_kind = "text".to_string();
        }
        row.delivery = "sent".to_string();
    })?;
    if changed { Ok(true) } else { patch_outgoing_delivery(app_namespace, conversation_key, message_id, "sent") }
}

fn change_taken_back(
    app_namespace: &str,
    conversation_key: &str,
    message_id: &str,
    change: impl Fn(&mut StoredChatLine),
) -> Result<bool, TranscriptStoreError> {
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let Some(threads) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return Ok(false);
    };
    let mut changed = false;
    for key in expand_conversation_keys(app_namespace, &[conversation_key.to_string()]) {
        for item in threads.get_mut(&key).and_then(Value::as_array_mut).into_iter().flatten() {
            let row = StoredChatLine::from_json(item);
            let row = row.filter(|r| r.message_id.as_deref() == Some(message_id) && r.delivery == "pending");
            if let Some(mut row) = row.filter(taken_back) {
                change(&mut row);
                *item = row.to_json();
                changed = true;
            }
        }
    }
    if changed {
        write_root_unlocked(&path, &all)?;
        bump_transcript_revision(app_namespace, conversation_key);
    }
    Ok(changed)
}

/// Remove one message on this device only.
pub(crate) fn hide_message(
    app_namespace: &str,
    conversation_key: &str,
    message_id: &str,
) -> Result<bool, TranscriptStoreError> {
    let (guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let Some(threads) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return Ok(false);
    };
    let keys = expand_conversation_keys(app_namespace, &[conversation_key.to_string()]);
    let found = std::cell::Cell::new(false);
    let left = erase_rows(threads, &keys, |line| {
        let hit = line.message_id.as_deref() == Some(message_id);
        found.set(found.get() || hit);
        hit.then_some(HIDDEN)
    });
    erase_edits_of_erased(threads, &keys);
    if found.get() {
        write_root_unlocked(&path, &all)?;
        bump_transcript_revision(app_namespace, conversation_key);
    }
    drop(guard);
    remove_leftovers(app_namespace, left);
    Ok(found.get())
}

fn remove_leftovers(app_namespace: &str, left: Leftovers) {
    for message in left.messages {
        crate::file_transfer::forget(app_namespace, &message);
    }
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    for file in left.files {
        if let Err(e) = crate::local_media::remove(&cfg, &file) {
            flow_log::warn("Transcript", format!("file of a deleted message not removed: {e}"));
        }
    }
}

/// Whether the line was added: false when the chat already has one with this message id.
pub fn append_if_new(
    app_namespace: &str,
    conversation_key: &str,
    line: StoredChatLine,
) -> Result<bool, TranscriptStoreError> {
    if conversation_key.trim().is_empty() {
        return Ok(false);
    }
    let (guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let ns_obj = all
        .as_object_mut()
        .and_then(|r| r.get_mut(app_namespace))
        .and_then(|v| v.as_object_mut());
    let Some(ns_obj) = ns_obj else {
        let mut threads = serde_json::Map::new();
        threads.insert(
            conversation_key.to_string(),
            Value::Array(vec![line.to_json()]),
        );
        if let Some(root) = all.as_object_mut() {
            root.insert(app_namespace.to_string(), Value::Object(threads));
        }
        write_root_unlocked(&path, &all)?;
        bump_transcript_revision(app_namespace, conversation_key);
        return Ok(true);
    };
    let mid = line.message_id.as_deref().unwrap_or("").trim().to_string();
    if !mid.is_empty()
        && message_id_in_merged_threads(app_namespace, conversation_key, ns_obj, &mid)
    {
        flow_log::info(
            "Transcript",
            format!("append skipped duplicate message_id={mid} conv={conversation_key}"),
        );
        return Ok(false);
    }
    let mut existing: Vec<StoredChatLine> = ns_obj
        .get(conversation_key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| StoredChatLine::from_json(i))
                .collect()
        })
        .unwrap_or_default();
    let outgoing = line.outgoing;
    let text_len = line.text.len();
    insert_line_in_thread_order(&mut existing, line);
    ns_obj.insert(
        conversation_key.to_string(),
        Value::Array(existing.iter().map(|l| l.to_json()).collect()),
    );
    flow_log::info(
        "Transcript",
        format!("append line conv={conversation_key} mid={mid} outgoing={outgoing} len={text_len}",),
    );
    let left = settle_deletions(app_namespace, conversation_key, ns_obj);
    write_root_unlocked(&path, &all)?;
    bump_transcript_revision(app_namespace, conversation_key);
    drop(guard);
    remove_leftovers(app_namespace, left);
    Ok(true)
}

pub fn patch_outgoing_delivery(
    app_namespace: &str,
    conversation_key: &str,
    message_id: &str,
    delivery: &str,
) -> Result<bool, TranscriptStoreError> {
    let mid = message_id.trim();
    if mid.is_empty() || conversation_key.trim().is_empty() {
        return Ok(false);
    }
    let target_rank = delivery_rank(delivery);
    if target_rank < 1 {
        return Ok(false);
    }
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let Some(ns_obj) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return Ok(false);
    };
    let keys = expand_conversation_keys(app_namespace, &[conversation_key.to_string()]);
    let mut changed = false;
    for ck in keys {
        let Some(thread) = ns_obj.get_mut(ck.as_str()).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        for item in thread.iter_mut() {
            let Some(parsed) = StoredChatLine::from_json(item) else {
                continue;
            };
            if parsed.outgoing && parsed.message_id.as_deref().unwrap_or("").trim() == mid {
                if delivery_rank(&parsed.delivery) < target_rank {
                    *item = with_delivery(parsed, delivery).to_json();
                    changed = true;
                }
            }
        }
    }
    if changed {
        flow_log::info(
            "Transcript",
            format!("patched outgoing delivery={delivery} mid={mid} conv={conversation_key}"),
        );
        write_root_unlocked(&path, &all)?;
        bump_transcript_revision(app_namespace, conversation_key);
    } else {
        flow_log::debug(
            "Transcript",
            format!(
                "patch outgoing delivery unchanged mid={mid} conv={conversation_key} target={delivery}"
            ),
        );
    }
    Ok(changed)
}

/// Whether an outbound row created after `since_ms` may still get a receipt.
pub fn awaits_receipts(app_namespace: &str, since_ms: i64) -> Result<bool, TranscriptStoreError> {
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let all = read_root_unlocked(&path)?;
    Ok(all
        .get(app_namespace)
        .and_then(|v| v.as_object())
        .into_iter()
        .flat_map(|ns| ns.values())
        .filter_map(|v| v.as_array())
        .flatten()
        .filter_map(StoredChatLine::from_json)
        .any(|row| {
            row.outgoing
                && matches!(row.delivery.as_str(), "sent" | "delivered" | "downloaded")
                && row.created_at_ms.unwrap_or(0) >= since_ms
        }))
}

/// Apply what the mailbox says about outbound messages of `me`, in one write. Returns the new
/// `delivery` of every row that changed.
///
/// A receipt counts only if the recipient's signature fits. Earlier apps sign none, so a state
/// without one is taken as before, until this recipient has signed a receipt: from that message
/// on it is ignored. States only move forward; `expired` fails a row that is still `sent`, never
/// one that is being sent again.
pub fn patch_outgoing_from_mailbox(
    app_namespace: &str,
    me: &str,
    claims: &[MailboxClaim],
) -> Result<Vec<String>, TranscriptStoreError> {
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let Some(ns_obj) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return Ok(Vec::new());
    };
    let claims: HashMap<&str, &MailboxClaim> = claims.iter().map(|c| (c.message_id.as_str(), c)).collect();
    let mut keys_of: HashMap<&str, Vec<String>> = HashMap::new();
    let mut changed = Vec::new();
    let mut conversations = Vec::new();
    for (conversation, thread) in ns_obj.iter_mut() {
        let Some(thread) = thread.as_array_mut() else {
            continue;
        };
        let mut waiting = Vec::new();
        for (at, item) in thread.iter().enumerate() {
            let Some(claim) = item.get("message_id").and_then(Value::as_str).and_then(|m| claims.get(m.trim())) else {
                continue;
            };
            let keys = keys_of
                .entry(&claim.recipient_wire)
                .or_insert_with(|| expand_conversation_keys(app_namespace, &[claim.recipient_wire.clone()]));
            if !keys.contains(conversation) && !crate::public_key_util::same_contact_pk(conversation, &claim.recipient_wire) {
                continue;
            }
            if let Some(row) = StoredChatLine::from_json(item).filter(|row| row.outgoing) {
                waiting.push((at, *claim, row));
            }
        }
        let before = changed.len();
        // Signatures first: they decide which of the others still count.
        waiting.retain_mut(|(at, claim, row)| {
            let Some(raw) = &claim.receipt else {
                return true;
            };
            let checked = Receipt::from_json(raw)
                .ok_or_else(|| "receipt unreadable".to_string())
                .and_then(|r| r.verify(&claim.recipient_wire, me, &claim.message_id).map(|()| r));
            match checked {
                Ok(receipt) => {
                    if apply_signed_receipt(row, receipt) {
                        thread[*at] = row.to_json();
                        changed.push(row.delivery.clone());
                    }
                    true
                }
                Err(e) => {
                    flow_log::warn("Transcript", format!("receipt refused mid={}: {e}", claim.message_id));
                    false
                }
            }
        });
        let signs_since = thread
            .iter()
            .filter(|item| item.get("receipt").is_some())
            .filter_map(|item| item.get("created_at_ms")?.as_i64())
            .min();
        for (at, claim, mut row) in waiting {
            let state = claim.state.as_str();
            let next = match state {
                "expired" if row.delivery == "sent" => "failed",
                "delivered" | "read" | "played" if delivery_rank(state) > delivery_rank(&row.delivery) => {
                    if signs_since.is_some_and(|since| row.created_at_ms.unwrap_or(0) >= since) {
                        flow_log::warn("Transcript", format!("unsigned {state} ignored mid={}", claim.message_id));
                        continue;
                    }
                    state
                }
                _ => continue,
            };
            row.received_at_ms = row.received_at_ms.or(claim.delivered_at_ms);
            let row = with_delivery(row, next);
            thread[at] = row.to_json();
            changed.push(row.delivery);
        }
        if changed.len() > before {
            conversations.push(conversation.clone());
        }
    }
    if !changed.is_empty() {
        write_root_unlocked(&path, &all)?;
        for conversation in &conversations {
            bump_transcript_revision(app_namespace, conversation);
        }
    }
    Ok(changed)
}

/// Keep a checked receipt that goes further than the one the row has, and move the row to it.
fn apply_signed_receipt(row: &mut StoredChatLine, receipt: Receipt) -> bool {
    let rank = delivery_rank(&receipt.state);
    if row.receipt.as_ref().is_some_and(|kept| delivery_rank(&kept.state) >= rank) {
        return false;
    }
    if rank > delivery_rank(&row.delivery) {
        *row = with_delivery(row.clone(), &receipt.state);
    }
    if receipt.state == "delivered" {
        row.received_at_ms = Some(receipt.at_ms);
    }
    row.receipt = Some(receipt);
    true
}

/// Set outbound `received_at_ms` from peer `ack_received` (first value wins).
pub fn patch_outgoing_received_at(
    app_namespace: &str,
    conversation_key: &str,
    message_id: &str,
    received_at_ms: i64,
) -> Result<bool, TranscriptStoreError> {
    let mid = message_id.trim();
    if mid.is_empty() || conversation_key.trim().is_empty() || received_at_ms <= 0 {
        return Ok(false);
    }
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let Some(ns_obj) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return Ok(false);
    };
    let keys = expand_conversation_keys(app_namespace, &[conversation_key.to_string()]);
    let mut changed = false;
    for ck in keys {
        let Some(thread) = ns_obj.get_mut(ck.as_str()).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        for item in thread.iter_mut() {
            let Some(parsed) = StoredChatLine::from_json(item) else {
                continue;
            };
            if parsed.outgoing
                && parsed.message_id.as_deref().unwrap_or("").trim() == mid
                && parsed.received_at_ms.is_none()
            {
                let mut next = parsed;
                next.received_at_ms = Some(received_at_ms);
                *item = next.to_json();
                changed = true;
            }
        }
    }
    if changed {
        flow_log::info(
            "Transcript",
            format!(
                "patched outgoing received_at_ms={received_at_ms} mid={mid} conv={conversation_key}"
            ),
        );
        write_root_unlocked(&path, &all)?;
        bump_transcript_revision(app_namespace, conversation_key);
    }
    Ok(changed)
}

pub fn patch_attachment_local_path(
    app_namespace: &str,
    conversation_key: &str,
    message_id: &str,
    local_path: &str,
) -> Result<bool, TranscriptStoreError> {
    let mid = message_id.trim();
    let path_value = local_path.trim();
    if mid.is_empty() || conversation_key.trim().is_empty() || path_value.is_empty() {
        return Ok(false);
    }
    let (_guard, path) = TranscriptIoGuard::for_namespace(app_namespace)?;
    let mut all = read_root_unlocked(&path)?;
    let Some(ns_obj) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return Ok(false);
    };
    let keys = expand_conversation_keys(app_namespace, &[conversation_key.to_string()]);
    let mut changed = false;
    for ck in keys {
        let Some(thread) = ns_obj.get_mut(ck.as_str()).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        for item in thread.iter_mut() {
            let Some(parsed) = StoredChatLine::from_json(item) else {
                continue;
            };
            if parsed.message_id.as_deref().unwrap_or("").trim() == mid
                && parsed.msg_kind.trim() == "attachment_offer"
                && parsed.local_path.as_deref().unwrap_or("") != path_value
            {
                let mut next = parsed;
                next.local_path = Some(path_value.to_string());
                *item = next.to_json();
                changed = true;
            }
        }
    }
    if changed {
        write_root_unlocked(&path, &all)?;
        bump_transcript_revision(app_namespace, conversation_key);
    }
    Ok(changed)
}

fn patch_inbound_read_ack_sent_all_threads(
    all: &mut Value,
    app_namespace: &str,
    message_id: &str,
) -> (bool, Vec<String>) {
    let mid = message_id.trim();
    if mid.is_empty() {
        return (false, Vec::new());
    }
    let Some(ns_obj) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return (false, Vec::new());
    };
    let mut changed = false;
    let mut touched = Vec::new();
    for (conv_key, thread) in ns_obj.iter_mut() {
        let Some(lines) = thread.as_array_mut() else {
            continue;
        };
        let mut thread_changed = false;
        for item in lines.iter_mut() {
            let Some(parsed) = StoredChatLine::from_json(item) else {
                continue;
            };
            if parsed.outgoing
                || parsed.message_id.as_deref().unwrap_or("").trim() != mid
                || parsed.read_ack_sent
            {
                continue;
            }
            let mut next = parsed;
            next.read_ack_sent = true;
            *item = next.to_json();
            changed = true;
            thread_changed = true;
        }
        if thread_changed {
            touched.push(conv_key.clone());
        }
    }
    (changed, touched)
}

pub fn patch_inbound_read_ack_sent_at_path(
    path: &Path,
    app_namespace: &str,
    message_id: &str,
) -> Result<bool, TranscriptStoreError> {
    with_transcript_path(path, |path| {
        let mid = message_id.trim();
        if mid.is_empty() {
            return Ok(false);
        }
        let mut all = read_root_unlocked(path)?;
        let (changed, touched) =
            patch_inbound_read_ack_sent_all_threads(&mut all, app_namespace, mid);
        if changed {
            write_root_unlocked(path, &all)?;
            for conv_key in touched {
                bump_transcript_revision(app_namespace, &conv_key);
            }
        }
        Ok(changed)
    })
}

pub fn patch_inbound_read_ack_sent_global(
    app_namespace: &str,
    message_id: &str,
) -> Result<(), TranscriptStoreError> {
    let path = resolve_transcript_path(app_namespace)?;
    let _ = patch_inbound_read_ack_sent_at_path(&path, app_namespace, message_id)?;
    Ok(())
}

fn patch_inbound_played_ack_sent_all_threads(
    all: &mut Value,
    app_namespace: &str,
    message_id: &str,
) -> (bool, Vec<String>) {
    let mid = message_id.trim();
    if mid.is_empty() {
        return (false, Vec::new());
    }
    let Some(ns_obj) = all.get_mut(app_namespace).and_then(|v| v.as_object_mut()) else {
        return (false, Vec::new());
    };
    let mut changed = false;
    let mut touched = Vec::new();
    for (conv_key, thread) in ns_obj.iter_mut() {
        let Some(lines) = thread.as_array_mut() else {
            continue;
        };
        let mut thread_changed = false;
        for item in lines.iter_mut() {
            let Some(parsed) = StoredChatLine::from_json(item) else {
                continue;
            };
            if parsed.outgoing
                || parsed.message_id.as_deref().unwrap_or("").trim() != mid
                || parsed.played_ack_sent
            {
                continue;
            }
            let mut next = parsed;
            next.played_ack_sent = true;
            *item = next.to_json();
            changed = true;
            thread_changed = true;
        }
        if thread_changed {
            touched.push(conv_key.clone());
        }
    }
    (changed, touched)
}

pub fn patch_inbound_played_ack_sent_at_path(
    path: &Path,
    app_namespace: &str,
    message_id: &str,
) -> Result<bool, TranscriptStoreError> {
    with_transcript_path(path, |path| {
        let mid = message_id.trim();
        if mid.is_empty() {
            return Ok(false);
        }
        let mut all = read_root_unlocked(path)?;
        let (changed, touched) =
            patch_inbound_played_ack_sent_all_threads(&mut all, app_namespace, mid);
        if changed {
            write_root_unlocked(path, &all)?;
            for conv_key in touched {
                bump_transcript_revision(app_namespace, &conv_key);
            }
        }
        Ok(changed)
    })
}

pub fn patch_inbound_played_ack_sent_global(
    app_namespace: &str,
    message_id: &str,
) -> Result<(), TranscriptStoreError> {
    let path = resolve_transcript_path(app_namespace)?;
    let _ = patch_inbound_played_ack_sent_at_path(&path, app_namespace, message_id)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an earlier version would have on disk: the same chats, unencrypted, and no sealed file.
    fn as_earlier_version(path: &Path) -> String {
        let json = serde_json::to_string_pretty(&read_root_unlocked(path).unwrap()).unwrap();
        let key = local_store::current_key().unwrap();
        fs::remove_file(chats_document(path).sealed_path(&key)).unwrap();
        json
    }

    fn line(id: &str, mid: Option<&str>, text: &str, at: i64) -> StoredChatLine {
        StoredChatLine::from_json(&serde_json::json!({
            "local_id": id,
            "message_id": mid,
            "text": text,
            "outgoing": true,
            "delivery": "sent",
            "created_at_ms": at,
        }))
        .unwrap()
    }

    #[test]
    fn unencrypted_chats_are_taken_in_and_removed() {
        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.move";
        let path = resolve_transcript_path(ns).unwrap();
        append_if_new(ns, "peer", line("a", Some("m1"), "meet at noon", 1)).unwrap();
        append_if_new(ns, "peer", line("call", None, "call note", 2)).unwrap();
        let plain = as_earlier_version(&path);
        fs::write(&path, &plain).unwrap();

        let texts = || -> Vec<String> {
            load_merged(ns, &["peer".to_string()], None)
                .unwrap()
                .into_iter()
                .map(|l| l.text)
                .collect()
        };
        assert_eq!(texts(), ["meet at noon", "call note"]);
        assert!(!path.exists());
        for entry in fs::read_dir(path.parent().unwrap()).unwrap().flatten() {
            let raw = fs::read(entry.path()).unwrap();
            assert!(!raw.windows(4).any(|w| w == b"noon"), "{entry:?}");
        }

        // Crash after the encrypted file was written but before the old one was removed, with a
        // message that arrived since: nothing is lost and nothing doubles.
        append_if_new(ns, "peer", line("b", Some("m2"), "later", 3)).unwrap();
        fs::write(&path, &plain).unwrap();
        assert_eq!(texts(), ["meet at noon", "call note", "later"]);
        assert!(!path.exists());
    }

    #[test]
    fn unreadable_plain_file_is_kept_but_encrypted() {
        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.unreadable";
        let path = resolve_transcript_path(ns).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "<<meet at noon>>").unwrap();
        assert!(load_merged(ns, &["peer".to_string()], None).unwrap().is_empty());
        assert!(!path.exists());
        let kept = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().contains("unreadable"))
            .unwrap();
        let raw = fs::read(kept.path()).unwrap();
        assert!(!raw.windows(4).any(|w| w == b"noon"));
        let key = local_store::current_key().unwrap();
        assert_eq!(key.open("chat_transcript_v1.json", raw).unwrap(), b"<<meet at noon>>");

        // A half-written tmp next to a good file must not stop the good one.
        let good = serde_json::json!({ ns: { "peer": [line("a", Some("m1"), "ok", 1).to_json()] } });
        fs::write(&path, good.to_string()).unwrap();
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, "{\"cut").unwrap();
        assert_eq!(load_merged(ns, &["peer".to_string()], None).unwrap().len(), 1);
        assert!(!path.exists() && !tmp.exists());
    }

    #[test]
    fn delivery_rank_monotonic_read_wins() {
        assert!(delivery_rank("downloaded") > delivery_rank("delivered"));
        assert!(delivery_rank("read") > delivery_rank("downloaded"));
        assert!(delivery_rank("delivered") > delivery_rank("sent"));
        assert!(delivery_rank("read") > delivery_rank("pending"));
        assert!(delivery_rank("played") > delivery_rank("read"));
    }

    #[test]
    fn patch_outgoing_delivery_accepts_sent_rank() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.sent";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let pk = "03a342b298a3500eaef16434e31a0376aea9c3a0403ab1592a62b2326b1dfa410b";
        let line = StoredChatLine {
            local_id: "loc1".into(),
            text: "hi".into(),
            outgoing: true,
            from: None,
            message_id: Some("mid-sent".into()),
            delivery: "pending".into(),
            created_at_ms: Some(1000),
            received_at_ms: None,
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        append_if_new(ns, pk, line).unwrap();
        assert!(patch_outgoing_delivery(ns, pk, "mid-sent", "sent").unwrap());
        let rows = load_merged(ns, &[pk.to_string()], None).unwrap();
        assert_eq!(rows[0].delivery, "sent");
    }

    fn claim(id: &str, recipient: &str, state: &str, receipt: Option<&Receipt>) -> MailboxClaim {
        MailboxClaim {
            message_id: id.into(),
            recipient_wire: recipient.into(),
            state: state.into(),
            delivered_at_ms: Some(999),
            receipt: receipt.map(Receipt::to_json),
        }
    }

    #[test]
    fn a_signed_receipt_counts_and_the_word_of_the_server_only_before_it() {
        use crate::app_paths::configure_android_data_directory;
        use crate::create_keystore_v1;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.receipts";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let me = create_or_unlock_identity_v1(&cfg, "pw").unwrap().identity_wire();
        let friend = create_keystore_v1("pw", None).unwrap().1;
        let other = create_keystore_v1("pw", None).unwrap().1;
        let (f, o) = (friend.identity_wire(), other.identity_wire());
        for (at, id) in (1000..).zip(["m1", "m2", "m3"]) {
            for (to, prefix) in [(&f, ""), (&o, "o-")] {
                let row = serde_json::json!({
                    "local_id": format!("{prefix}{id}"), "message_id": format!("{prefix}{id}"),
                    "text": id, "outgoing": true, "delivery": "sent", "created_at_ms": at,
                });
                append_if_new(ns, to, StoredChatLine::from_json(&row).unwrap()).unwrap();
            }
        }
        let apply = |c: MailboxClaim| patch_outgoing_from_mailbox(ns, &me, &[c]).unwrap();
        let row = |id: &str| {
            let rows = load_merged(ns, &[f.clone(), o.clone()], None).unwrap();
            rows.into_iter().find(|r| r.message_id.as_deref() == Some(id)).unwrap()
        };
        let sign = |id: &str, state: &str, at| Receipt::sign(&friend, &me, id, state, at).unwrap();

        // Signed by someone else, for another message, or damaged: refused as a whole.
        let forged = Receipt::sign(&other, &me, "m2", "read", 50).unwrap();
        for bad in [&forged, &sign("m1", "read", 50), &Receipt { at_ms: 51, ..sign("m2", "read", 50) }] {
            assert!(apply(claim("m2", &f, "read", Some(bad))).is_empty());
        }
        let unreadable = MailboxClaim { receipt: Some(Value::Null), ..claim("m2", &f, "read", None) };
        assert!(apply(unreadable).is_empty());
        assert_eq!(row("m2").delivery, "sent");

        // No signature yet from this friend, so an earlier app is assumed.
        assert_eq!(apply(claim("m1", &f, "delivered", None)), ["delivered"]);
        assert_eq!(row("m1").received_at_ms, Some(999));

        // The signed time wins over the server's.
        let delivered = sign("m2", "delivered", 50);
        assert_eq!(apply(claim("m2", &f, "delivered", Some(&delivered))), ["delivered"]);
        assert!(apply(claim("m2", &f, "delivered", Some(&delivered))).is_empty());
        assert_eq!((row("m2").received_at_ms, row("m2").receipt), (Some(50), Some(delivered.clone())));

        // From that message on the server can't add anything, not even next to a true receipt.
        for id in ["m2", "m3"] {
            assert!(apply(claim(id, &f, "read", None)).is_empty());
        }
        assert!(apply(claim("m2", &f, "read", Some(&delivered))).is_empty());
        assert_eq!((row("m2").delivery, row("m3").delivery), ("delivered".into(), "sent".into()));
        // Messages before it, and other people, are as before.
        assert_eq!(apply(claim("m1", &f, "read", None)), ["read"]);
        assert_eq!(apply(claim("o-m3", &o, "read", None)), ["read"]);

        // The furthest receipt is kept, and a signature that comes late is added.
        assert_eq!(apply(claim("m2", &f, "played", Some(&sign("m2", "played", 70)))), ["played"]);
        assert!(apply(claim("m2", &f, "read", Some(&sign("m2", "read", 60)))).is_empty());
        assert_eq!((row("m2").delivery, row("m2").receipt.unwrap().at_ms), ("played".into(), 70));
        assert_eq!(apply(claim("m1", &f, "read", Some(&sign("m1", "read", 80)))), ["read"]);
        assert!(row("m1").receipt.is_some());

        // Taken back while the friend was fetching it: only their signature says that they have it.
        assert_eq!(take_back(ns, &f, "m3").unwrap(), ["m3"]);
        assert!(apply(claim("m3", &f, "delivered", None)).is_empty());
        assert_eq!((row("m3").msg_kind.as_str(), row("m3").delivery.as_str()), (HELD, "pending"));
        assert_eq!(apply(claim("m3", &f, "delivered", Some(&sign("m3", "delivered", 90)))), ["delivered"]);
        assert_eq!((row("m3").msg_kind.as_str(), row("m3").delivery.as_str()), (DELETED, "delivered"));
    }

    #[test]
    fn receipts_missed_while_closed_are_applied_and_never_go_back() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.missed";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let me = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let pk = "03a342b298a3500eaef16434e31a0376aea9c3a0403ab1592a62b2326b1dfa410b";
        // Message id, state here, state in the mailbox, state afterwards.
        let cases = [
            ("m1", "sent", "delivered", "delivered"),
            ("m2", "sent", "read", "read"),
            ("m3", "read", "delivered", "read"),
            ("m4", "sent", "expired", "failed"),
            ("m5", "pending", "expired", "pending"),
            ("m6", "delivered", "expired", "delivered"),
            ("m7", "sent", "queued", "sent"),
        ];
        for (at, (id, here, _, _)) in (1000..).zip(cases) {
            let row = serde_json::json!({
                "local_id": id, "message_id": id, "text": id, "outgoing": true,
                "delivery": here, "created_at_ms": at,
            });
            append_if_new(ns, pk, StoredChatLine::from_json(&row).unwrap()).unwrap();
        }
        assert!(awaits_receipts(ns, 0).unwrap());
        assert!(!awaits_receipts(ns, 5000).unwrap());
        let me = me.identity_wire();
        let claims = |recipient: &str| -> Vec<_> {
            cases.iter().map(|(id, _, there, _)| claim(id, recipient, there, None)).collect()
        };
        let stranger = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";
        assert!(patch_outgoing_from_mailbox(ns, &me, &claims(stranger)).unwrap().is_empty());
        assert_eq!(patch_outgoing_from_mailbox(ns, &me, &claims(pk)).unwrap().len(), 3);
        assert!(patch_outgoing_from_mailbox(ns, &me, &claims(pk)).unwrap().is_empty());
        for row in load_merged(ns, &[pk.to_string()], None).unwrap() {
            let case = cases.iter().find(|c| c.0 == row.text).unwrap();
            assert_eq!(row.delivery, case.3, "{}", row.text);
        }
    }

    #[test]
    fn pick_better_duplicate_outgoing_keeps_read_over_delivered() {
        let delivered = StoredChatLine {
            local_id: "a".into(),
            text: "hi".into(),
            outgoing: true,
            from: None,
            message_id: Some("mid1".into()),
            delivery: "delivered".into(),
            created_at_ms: Some(100),
            received_at_ms: None,
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        let read = StoredChatLine {
            delivery: "read".into(),
            created_at_ms: Some(101),
            ..delivered.clone()
        };
        let picked = pick_better_duplicate(&delivered, &read);
        assert_eq!(picked.delivery, "read");
        // WAN ack_received after LAN ack_read must not downgrade
        let picked2 = pick_better_duplicate(&read, &delivered);
        assert_eq!(picked2.delivery, "read");
    }

    #[test]
    fn pick_better_duplicate_inbound_keeps_earliest_accept() {
        let early = StoredChatLine {
            local_id: "a".into(),
            text: "hi".into(),
            outgoing: false,
            from: Some("peer".into()),
            message_id: Some("mid-in".into()),
            delivery: "delivered".into(),
            created_at_ms: Some(100),
            received_at_ms: Some(1000),
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        let late = StoredChatLine {
            created_at_ms: Some(5000),
            received_at_ms: Some(5000),
            text: "hi-dup".into(),
            ..early.clone()
        };
        let picked = pick_better_duplicate(&early, &late);
        assert_eq!(picked.received_at_ms, Some(1000));
        assert_eq!(picked.text, "hi");
        let with_read = StoredChatLine {
            read_ack_sent: true,
            received_at_ms: Some(5000),
            ..early.clone()
        };
        let picked_read = pick_better_duplicate(&early, &with_read);
        assert!(picked_read.read_ack_sent);
    }

    #[test]
    fn thread_view_limited_returns_newest_window_with_has_more() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.page";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let pk = "peerpk";
        for i in 0..5 {
            append_if_new(
                ns,
                pk,
                StoredChatLine {
                    local_id: format!("l{i}"),
                    text: format!("m{i}"),
                    outgoing: false,
                    from: Some("peer".into()),
                    message_id: Some(format!("mid{i}")),
                    delivery: "pending".into(),
                    created_at_ms: Some(1000 + i as i64),
                    received_at_ms: Some(1000 + i as i64),
                    read_ack_sent: false,
                    played_ack_sent: false,
                    no_proof: false,
                    proof: None,
                    receipt: None,
                    about: None,
                    msg_kind: "text".into(),
                    duration_ms: None,
                    audio_path: None,
                    file_name: None,
                    caption: None,
                    mime_type: None,
                    size_bytes: None,
                    local_path: None,
                },
            )
            .unwrap();
        }
        // Window of 2 → newest two lines, has_more true.
        let page = thread_view_limited(ns, &[pk.to_string()], None, Some(2)).unwrap();
        assert_eq!(page.lines.len(), 2);
        assert_eq!(page.lines[0].line.text, "m3");
        assert_eq!(page.lines[1].line.text, "m4");
        assert!(page.has_more);
        // Window >= total → full thread, has_more false.
        let full = thread_view_limited(ns, &[pk.to_string()], None, Some(10)).unwrap();
        assert_eq!(full.lines.len(), 5);
        assert!(!full.has_more);
        // None → full thread, has_more false.
        let none = thread_view_limited(ns, &[pk.to_string()], None, None).unwrap();
        assert_eq!(none.lines.len(), 5);
        assert!(!none.has_more);
        assert!(!none.has_newer);
        // A window around an older message.
        let around = |id: &str, newer| {
            let end = WindowEnd { message_id: id.into(), newer };
            let page = thread_view_until(ns, &[pk.to_string()], None, Some(2), Some(&end)).unwrap();
            assert_eq!(page.newest.as_ref().map(|n| n.message_id.as_str()), Some("mid4"));
            let texts: Vec<_> = page.lines.iter().map(|l| l.line.text.clone()).collect();
            (texts.join(" "), page.has_more, page.has_newer)
        };
        assert_eq!(around("mid1", 1), ("m1 m2".into(), true, true));
        assert_eq!(around("mid0", 0), ("m0".into(), false, true));
        assert_eq!(around("mid3", 7), ("m3 m4".into(), true, false));
        assert_eq!(around("gone", 0), ("m3 m4".into(), true, false));
    }

    #[test]
    fn reading_does_not_wait_for_a_save() {
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};

        let _iso = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = tempfile::TempDir::new().unwrap();
        crate::app_paths::configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.busy";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        assert!(append_if_new(ns, "asha", line("a", Some("m1"), "hello", 1000)).unwrap());
        let (_saving, _) = TranscriptIoGuard::for_namespace(ns).unwrap();
        let (done, read) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            done.send(load_merged(ns, &["asha".to_string()], None).unwrap().len())
        });
        assert_eq!(read.recv_timeout(std::time::Duration::from_secs(5)), Ok(1));
    }

    #[test]
    fn append_if_new_inserts_by_created_at_ms_not_append_order() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.order";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let early = StoredChatLine {
            local_id: "late-send".into(),
            text: "newer".into(),
            outgoing: true,
            from: None,
            message_id: Some("mid-new".into()),
            delivery: "pending".into(),
            created_at_ms: Some(2000),
            received_at_ms: None,
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        let late = StoredChatLine {
            local_id: "early-recv".into(),
            text: "older".into(),
            outgoing: false,
            from: Some("peer".into()),
            message_id: Some("mid-old".into()),
            delivery: "pending".into(),
            created_at_ms: Some(1000),
            received_at_ms: Some(1500),
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        append_if_new(ns, "peerpk", early).unwrap();
        append_if_new(ns, "peerpk", late).unwrap();
        let rows = load_merged(ns, &["peerpk".to_string()], None).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text, "older");
        assert_eq!(rows[1].text, "newer");
    }

    #[test]
    fn read_root_empty_or_non_json_yields_empty_merged_load() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use std::fs;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.corrupt";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let path = resolve_transcript_path(ns).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, "").unwrap();
        assert!(read_root_unlocked(&path).unwrap().as_object().unwrap().is_empty());
        assert!(load_merged(ns, &["peerpk".to_string()], None)
            .unwrap()
            .is_empty());

        fs::write(&path, "<<<<not-json>>>>").unwrap();
        assert!(read_root_unlocked(&path).unwrap().as_object().unwrap().is_empty());

        fs::write(&path, "[]").unwrap();
        assert!(read_root_unlocked(&path).unwrap().as_object().unwrap().is_empty());
    }

    #[test]
    fn read_root_recovers_from_truncated_write_and_suffix_garbage() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use serde_json::json;
        use std::fs;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.interrupted";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let path = resolve_transcript_path(ns).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let root = json!({
            ns: {
                "peerpk": [{
                    "local_id": "a",
                    "text": "kept",
                    "outgoing": false,
                    "delivery": "pending",
                    "created_at_ms": 1
                }]
            }
        });
        let good = serde_json::to_string(&root).unwrap();
        fs::write(&path, format!("{good}<<<<suffix>>>>")).unwrap();
        let rows = load_merged(ns, &["peerpk".to_string()], None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "kept");

        let good_pretty = serde_json::to_string_pretty(&root).unwrap();
        fs::write(&path, format!("{good_pretty}\n,\"unfinished\":")).unwrap();
        let rows2 = load_merged(ns, &["peerpk".to_string()], None).unwrap();
        assert_eq!(rows2.len(), 1);
        assert_eq!(rows2[0].text, "kept");
    }

    #[test]
    fn append_after_truncated_root_preserves_recovered_lines() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use std::fs;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.crash";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let path = resolve_transcript_path(ns).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        append_if_new(
            ns,
            "peerpk",
            StoredChatLine {
                local_id: "a".into(),
                text: "survives".into(),
                outgoing: false,
                from: None,
                message_id: Some("mid-old".into()),
                delivery: "pending".into(),
                created_at_ms: Some(1),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let good = as_earlier_version(&path);
        fs::write(&path, format!("{good}<<<<corrupt>>>>")).unwrap();
        append_if_new(
            ns,
            "peerpk",
            StoredChatLine {
                local_id: "b".into(),
                text: "after-crash".into(),
                outgoing: true,
                from: None,
                message_id: Some("mid-new".into()),
                delivery: "pending".into(),
                created_at_ms: Some(2),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let rows = load_merged(ns, &["peerpk".to_string()], None).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text, "survives");
        assert_eq!(rows[1].text, "after-crash");
    }

    #[test]
    fn load_merged_skips_malformed_lines_and_dedupes_message_id() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use serde_json::json;
        use std::fs;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.badlines";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let path = resolve_transcript_path(ns).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let root = json!({
            ns: {
                "peerpk": [
                    { "oops": "no local_id" },
                    {
                        "local_id": "g1",
                        "text": "first",
                        "outgoing": true,
                        "message_id": "mid-dup",
                        "delivery": "delivered",
                        "created_at_ms": 1
                    },
                    {
                        "local_id": "g2",
                        "text": "second",
                        "outgoing": true,
                        "message_id": "mid-dup",
                        "delivery": "read",
                        "created_at_ms": 2
                    }
                ]
            }
        });
        fs::write(&path, root.to_string()).unwrap();
        let rows = load_merged(ns, &["peerpk".to_string()], None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].delivery, "read");
        assert_eq!(rows[0].text, "second");
    }

    #[test]
    fn concurrent_delivery_and_read_patches_both_stick() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use std::thread;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.concurrent";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let pk = "peerpk-concurrent-patch";
        append_if_new(
            ns,
            pk,
            StoredChatLine {
                local_id: "out".into(),
                text: "out".into(),
                outgoing: true,
                from: None,
                message_id: Some("mid-out".into()),
                delivery: "pending".into(),
                created_at_ms: Some(10),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        append_if_new(
            ns,
            pk,
            StoredChatLine {
                local_id: "in".into(),
                text: "in".into(),
                outgoing: false,
                from: Some(pk.into()),
                message_id: Some("mid-in".into()),
                delivery: "pending".into(),
                created_at_ms: Some(20),
                received_at_ms: Some(20),
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let ns_u = ns.to_string();
        let pk_u = pk.to_string();
        let t1 = thread::spawn({
            let ns = ns_u.clone();
            let pk = pk_u.clone();
            move || {
                for _ in 0..32 {
                    let _ = patch_outgoing_delivery(&ns, &pk, "mid-out", "delivered");
                }
            }
        });
        let t2 = thread::spawn({
            let ns = ns_u.clone();
            move || {
                for _ in 0..32 {
                    let _ = patch_inbound_read_ack_sent_global(&ns, "mid-in");
                }
            }
        });
        t1.join().unwrap();
        t2.join().unwrap();
        let rows = load_merged(ns, &[pk_u.clone()], None).unwrap();
        let out = rows.iter().find(|r| r.message_id.as_deref() == Some("mid-out")).unwrap();
        let inbound = rows
            .iter()
            .find(|r| r.message_id.as_deref() == Some("mid-in"))
            .unwrap();
        assert_eq!(out.delivery, "delivered");
        assert!(inbound.read_ack_sent);
    }

    #[test]
    fn append_if_new_ignores_duplicate_message_id() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.dupmid";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let base = StoredChatLine {
            local_id: "l1".into(),
            text: "one".into(),
            outgoing: true,
            from: None,
            message_id: Some("same-mid".into()),
            delivery: "pending".into(),
            created_at_ms: Some(10),
            received_at_ms: None,
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        append_if_new(ns, "peerpk", base.clone()).unwrap();
        let mut dupe = base;
        dupe.text = "two".into();
        dupe.local_id = "l2".into();
        append_if_new(ns, "peerpk", dupe).unwrap();
        let rows = load_merged(ns, &["peerpk".to_string()], None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "one");
    }

    #[test]
    fn read_root_recovers_tmp_when_main_is_invalid_utf8() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use std::fs;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.utf8";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let path = resolve_transcript_path(ns).unwrap();
        let tmp = path.with_extension("json.tmp");
        append_if_new(
            ns,
            "peerpk",
            StoredChatLine {
                local_id: "a".into(),
                text: "from-tmp".into(),
                outgoing: true,
                from: None,
                message_id: Some("mid-utf8".into()),
                delivery: "pending".into(),
                created_at_ms: Some(1),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let good = as_earlier_version(&path);
        fs::write(&path, &[0xff, 0xfe, 0x80]).unwrap();
        fs::write(&tmp, &good).unwrap();
        let rows = load_merged(ns, &["peerpk".to_string()], None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "from-tmp");
        assert!(!tmp.exists());
    }

    #[test]
    fn read_root_promotes_synced_tmp_after_interrupted_rename() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use std::{fs, thread, time::Duration};
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.tmp_rename";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let pk = "peerpk-tmp";
        let path = resolve_transcript_path(ns).unwrap();
        let tmp = path.with_extension("json.tmp");
        let line = |local_id: &str, text: &str, mid: &str| StoredChatLine {
            local_id: local_id.into(),
            text: text.into(),
            outgoing: true,
            from: None,
            message_id: Some(mid.into()),
            delivery: "pending".into(),
            created_at_ms: Some(1),
            received_at_ms: None,
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            caption: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
        };
        append_if_new(ns, pk, line("a", "stale-only", "mid-a")).unwrap();
        let stale_main = serde_json::to_string(&read_root_unlocked(&path).unwrap()).unwrap();
        append_if_new(ns, pk, line("b", "from-tmp", "mid-b")).unwrap();
        let durable_tmp = as_earlier_version(&path);
        fs::write(&path, stale_main).unwrap();
        thread::sleep(Duration::from_millis(20));
        fs::write(&tmp, durable_tmp).unwrap();

        let rows = load_merged(ns, &[pk.to_string()], None).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text, "stale-only");
        assert_eq!(rows[1].text, "from-tmp");
        assert!(!tmp.exists());
        assert!(!path.exists());
        assert!(read_root_unlocked(&path).unwrap().to_string().contains("from-tmp"));
    }

    #[test]
    fn read_root_rejects_oversized_transcript_file() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use std::fs::{self, OpenOptions};
        use std::io::Write;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.oversize";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let path = resolve_transcript_path(ns).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        f.write_all(b"{")
            .unwrap();
        f.set_len(super::MAX_TRANSCRIPT_JSON_BYTES + 1)
            .unwrap();

        let err = load_merged(ns, &["peerpk".to_string()], None).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("exceeds size limit"),
            "unexpected err: {msg}"
        );
    }

    #[test]
    fn append_if_new_skips_duplicate_message_id_on_alternate_thread_key() {
        use crate::app_paths::configure_android_data_directory;
        use crate::public_key_util::legacy_libp2p_peer_id_str_from_public_key_hex;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use serde_json::json;
        use std::fs;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.dup_alt_key";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let pk = "03a342b298a3500eaef16434e31a0376aea9c3a0403ab1592a62b2326b1dfa410b";
        let legacy_peer = legacy_libp2p_peer_id_str_from_public_key_hex(pk).expect("legacy pid");
        let path = resolve_transcript_path(ns).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let root = json!({
            ns: {
                legacy_peer: [{
                    "local_id": "x",
                    "text": "kept",
                    "outgoing": true,
                    "message_id": "shared-mid",
                    "delivery": "pending",
                    "created_at_ms": 1
                }]
            }
        });
        fs::write(&path, root.to_string()).unwrap();
        append_if_new(
            ns,
            pk,
            StoredChatLine {
                local_id: "y".into(),
                text: "rejected".into(),
                outgoing: true,
                from: None,
                message_id: Some("shared-mid".into()),
                delivery: "pending".into(),
                created_at_ms: Some(2),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let rows = load_merged(ns, &[pk.to_string()], None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "kept");
        let raw = read_root_unlocked(&path).unwrap().to_string();
        assert!(!raw.contains("rejected"));
    }

    #[test]
    fn concurrent_appends_keep_every_line() {
        use crate::app_paths::configure_android_data_directory;
        use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
        use std::thread;
        use tempfile::TempDir;

        let _guard = crate::app_paths::test_storage_isolation_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let td = TempDir::new().unwrap();
        configure_android_data_directory(td.path().to_str().unwrap());
        let ns = "dev.transcript.concurrent_append";
        let cfg = StorageConfig::new(ns).with_override_data_dir(td.path());
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let pk = "peerpk-append";
        let ns_u = ns.to_string();
        let pk_u = pk.to_string();
        let handles: Vec<_> = (0..16)
            .map(|i| {
                let ns = ns_u.clone();
                let pk = pk_u.clone();
                thread::spawn(move || {
                    append_if_new(
                        &ns,
                        &pk,
                        StoredChatLine {
                            local_id: format!("loc{i}"),
                            text: format!("m{i}"),
                            outgoing: true,
                            from: None,
                            message_id: Some(format!("mid{i}")),
                            delivery: "pending".into(),
                            created_at_ms: Some(i as i64),
                            received_at_ms: None,
                            read_ack_sent: false,
                            played_ack_sent: false,
                            no_proof: false,
                            proof: None,
                            receipt: None,
                            about: None,
                            msg_kind: "text".into(),
                            duration_ms: None,
                            audio_path: None,
                            file_name: None,
                            caption: None,
                            mime_type: None,
                            size_bytes: None,
                            local_path: None,
                        },
                    )
                    .unwrap();
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let rows = load_merged(ns, &[pk_u], None).unwrap();
        assert_eq!(rows.len(), 16);
    }

    #[test]
    fn revision_map_evicts_when_capped() {
        let mut m = HashMap::new();
        for i in 0..(MAX_REVISION_ENTRIES + 32) {
            m.insert(format!("ns|view-{i}"), i as u64);
        }
        prune_revision_map(&mut m);
        assert!(m.len() <= MAX_REVISION_ENTRIES);
    }
}
