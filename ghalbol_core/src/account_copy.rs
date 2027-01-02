//! Copies of an account that survive losing the device: one in the person's own Google backup
//! (Android) and a file they keep themselves. `docs/ACCOUNT_COPY.md`.
//!
//! A copy is `GBCOPY1\0` followed by parts, each `kind u8 ‖ length u32 BE ‖ bytes`:
//!
//! - [`LOCK`]: the private key, locked with the app password, as in the keystore. It leaves out the
//!   public key, so whoever stores the copy cannot tell whose it is.
//! - [`ACCOUNT`]: contacts and settings, and [`MESSAGES`]: chats without photos, files and voice
//!   notes. Both are sealed with the key that comes from the private key and its algorithm, so
//!   those two alone open a copy, without the password.
//!
//! The Google backup holds the first two parts and the messages as separate files, so messages can
//! never keep the account out of it.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::DecryptedIdentity;
use crate::contacts_v1::{self, SavedContact};
use crate::dm_transcript_store;
use crate::keystore_v1::KeystoreV1;
use crate::local_store::{StoreKey, write_atomic};
use crate::preferences_v1;
use crate::storage::{StorageConfig, namespace_data_dir};

const MAGIC: &[u8; 8] = b"GBCOPY1\0";
const LOCK: u8 = 1;
const ACCOUNT: u8 = 2;
const MESSAGES: u8 = 3;
const ACCOUNT_LABEL: &str = "copy-account";
const MESSAGES_LABEL: &str = "copy-messages";

/// Android keeps at most 5 MB per app without closing the app for it. The rest is reserve.
const GOOGLE_MAX_BYTES: usize = 4_500_000;
/// Largest account file accepted. The chats on a device are at most 64 MB before compression.
pub const MAX_FILE_BYTES: usize = 80 * 1024 * 1024;
const MAX_PLAIN_BYTES: u64 = 128 * 1024 * 1024;

/// Fields of a message that only mean something on the device that has the file.
const LOCAL_FIELDS: [&str; 2] = ["audio_path", "local_path"];

/// In `unwanted`: the backup held a copy when it was no longer wanted.
const HELD: &[u8] = b"held";

/// A copy in the Google backup that is to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deletion {
    /// Android passes it on with its next backup.
    Waits,
    /// Google has taken it.
    Done,
}

/// The key opens a different account than the one that is here, or in the copy.
pub const OTHER_KEY: &str = "This private key belongs to a different account.";
pub(crate) const NOT_A_COPY: &str = "That file is not a GhalBol account.";

#[derive(Serialize, Deserialize)]
struct Lock {
    saved_at_ms: i64,
    keystore: KeystoreV1,
}

#[derive(Default)]
struct Parts {
    lock: Option<Vec<u8>>,
    account: Option<Vec<u8>>,
    messages: Option<Vec<u8>>,
}

impl Parts {
    fn add(&mut self, bytes: &[u8]) -> Result<(), String> {
        for (kind, part) in read_parts(MAGIC, bytes).ok_or(NOT_A_COPY)? {
            match kind {
                LOCK => self.lock = Some(part.to_vec()),
                ACCOUNT => self.account = Some(part.to_vec()),
                MESSAGES => self.messages = Some(part.to_vec()),
                // From a later version.
                _ => {}
            }
        }
        Ok(())
    }

    fn lock(&self) -> Result<Lock, String> {
        let raw = self.lock.as_deref().ok_or(NOT_A_COPY)?;
        serde_json::from_slice(raw).map_err(|_| NOT_A_COPY.into())
    }
}

/// The parts of a file that starts with `magic`. `None` if it is another file or cut off.
pub(crate) fn read_parts<'a>(magic: &[u8; 8], file: &'a [u8]) -> Option<Vec<(u8, &'a [u8])>> {
    let mut rest = file.strip_prefix(magic.as_slice())?;
    let mut parts = Vec::new();
    while !rest.is_empty() {
        let (head, tail) = rest.split_at_checked(5)?;
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let (part, tail) = tail.split_at_checked(len)?;
        parts.push((head[0], part));
        rest = tail;
    }
    Some(parts)
}

pub(crate) fn write_parts(magic: &[u8; 8], parts: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = magic.to_vec();
    for (kind, bytes) in parts {
        out.push(*kind);
        out.extend((bytes.len() as u32).to_be_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

fn deflate(plain: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    out.write_all(plain).and_then(|()| out.finish()).map_err(|e| e.to_string())
}

fn inflate(packed: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(packed)
        .take(MAX_PLAIN_BYTES)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

pub(crate) fn open_json(key: &StoreKey, label: &str, sealed: &[u8]) -> Result<Value, String> {
    let packed = key.open(label, sealed.to_vec()).map_err(|e| e.to_string())?;
    serde_json::from_slice(&inflate(&packed)?).map_err(|e| e.to_string())
}

pub(crate) fn seal_json(key: &StoreKey, label: &str, value: &Value) -> Result<Vec<u8>, String> {
    key.seal(label, &deflate(&serde_json::to_vec(value).map_err(|e| e.to_string())?)?)
        .map_err(|e| e.to_string())
}

/// Contacts and settings. The last message of each chat is left out unless messages are wanted.
fn account_json(cfg: &StorageConfig, messages: bool) -> Result<Value, String> {
    let contacts: Vec<Value> = contacts_v1::stored_contacts(&cfg.app_namespace)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|mut c| {
            if !messages {
                c.last_message_preview = None;
                c.unread_count = 0;
            }
            c.to_json()
        })
        .collect();
    let settings = preferences_v1::export_for_copy(cfg).map_err(|e| e.to_string())?;
    Ok(json!({ "contacts": contacts, "settings": settings, "messages": messages }))
}

/// Whether the copy was to take messages along, also when there were none yet. Copies of 1.1.0 do
/// not say.
pub(crate) fn wants_messages(account: &Value) -> bool {
    account["messages"] == true
}

/// Chats as `{conversation: [message, …]}`, sealed, at most `max_bytes` long. When not all fit,
/// the newest are taken; replies, edits and deletions count as old as the message they belong to.
fn sealed_messages(key: &StoreKey, chats: Value, max_bytes: usize) -> Result<Option<Vec<u8>>, String> {
    let Value::Object(chats) = chats else {
        return Ok(None);
    };
    let text = |row: &Value, field: &str| row.get(field).and_then(Value::as_str).map(str::to_string);
    let time = |row: &Value| row.get("created_at_ms").and_then(Value::as_i64).unwrap_or(0);
    let mut rows = Vec::new();
    for (conversation, thread) in chats {
        let Value::Array(thread) = thread else {
            continue;
        };
        let written: HashMap<String, i64> =
            thread.iter().filter_map(|row| Some((text(row, "message_id")?, time(row)))).collect();
        for mut row in thread {
            let target = row.get("about").and_then(|about| text(about, "id"));
            let age = target.and_then(|id| written.get(&id).copied()).unwrap_or_else(|| time(&row));
            if let Some(fields) = row.as_object_mut() {
                LOCAL_FIELDS.iter().for_each(|name| drop(fields.remove(*name)));
                let is = |name: &str, value: Value| fields.get(name) == Some(&value);
                if is("msg_kind", json!("attachment_offer")) && is("outgoing", json!(false)) {
                    // As in `chat_resync`: nobody holds the file ready for the device that opens the copy.
                    fields.insert("delivery".into(), json!("not_here"));
                }
            }
            rows.push((age, conversation.clone(), row));
        }
    }
    rows.sort_by_key(|(age, ..)| Reverse(*age));
    while !rows.is_empty() {
        let mut threads: HashMap<&str, Vec<&Value>> = HashMap::new();
        for (_, conversation, row) in rows.iter().rev() {
            threads.entry(conversation).or_default().push(row);
        }
        let sealed = seal_json(key, MESSAGES_LABEL, &json!(threads))?;
        if sealed.len() <= max_bytes {
            return Ok(Some(sealed));
        }
        // Packed size grows about evenly with the number of messages.
        let fits = rows.len() as u128 * max_bytes as u128 * 19 / (sealed.len() as u128 * 20);
        rows.truncate((fits as usize).min(rows.len() - 1));
    }
    Ok(None)
}

struct Copy {
    /// Opens the account on its own.
    account: Vec<u8>,
    messages: Option<Vec<u8>>,
}

fn copy_now(
    cfg: &StorageConfig,
    ident: &DecryptedIdentity,
    messages: bool,
    max_bytes: usize,
    now_ms: i64,
) -> Result<Copy, String> {
    let key = StoreKey::from_identity(ident);
    let mut keystore = crate::load_keystore_v1(cfg)
        .map_err(|e| e.to_string())?
        .ok_or("no keystore on disk")?
        .keystore;
    keystore.identity_public_key.clear();
    let lock = serde_json::to_vec(&Lock { saved_at_ms: now_ms, keystore }).map_err(|e| e.to_string())?;
    let sealed = seal_json(&key, ACCOUNT_LABEL, &account_json(cfg, messages)?)?;
    let account = write_parts(MAGIC, &[(LOCK, &lock), (ACCOUNT, &sealed)]);
    let messages = if messages {
        let chats = dm_transcript_store::export_chats(&cfg.app_namespace).map_err(|e| e.to_string())?;
        sealed_messages(&key, chats, max_bytes.saturating_sub(account.len() + MAGIC.len() + 5))?
    } else {
        None
    };
    Ok(Copy { account, messages })
}

/// The file the person keeps.
pub(crate) fn account_file(
    cfg: &StorageConfig,
    ident: &DecryptedIdentity,
    messages: bool,
    now_ms: i64,
) -> Result<Vec<u8>, String> {
    let copy = copy_now(cfg, ident, messages, MAX_FILE_BYTES, now_ms)?;
    let mut out = copy.account;
    if let Some(messages) = copy.messages {
        out.extend_from_slice(&write_parts(MAGIC, &[(MESSAGES, &messages)])[MAGIC.len()..]);
    }
    Ok(out)
}

pub(crate) fn is_copy(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// How the person opens a copy.
pub(crate) enum Opener<'a> {
    Password(&'a str),
    /// The private key and its algorithm, with the password to use from now on.
    PrivateKey { secret_hex: &'a str, algorithm: crate::IdentityAlgorithm, new_password: &'a str },
}

/// A copy that was opened: the identity, and what to put back once it is signed in.
pub(crate) struct Opened {
    pub identity: DecryptedIdentity,
    pub account: Option<Value>,
    pub messages: Option<Value>,
}

/// Open a copy and save its identity on this device, which must have none. The identity comes back
/// even if the rest of the copy is damaged.
pub(crate) fn open_and_keep_identity(
    cfg: &StorageConfig,
    files: &[Vec<u8>],
    opener: &Opener<'_>,
) -> Result<Opened, String> {
    let mut parts = Parts::default();
    for (n, file) in files.iter().enumerate() {
        match parts.add(file) {
            Err(e) if n == 0 => return Err(e),
            Err(e) => crate::flow_log::warn("Copy", format!("messages of the copy: {e}")),
            Ok(()) => {}
        }
    }
    let identity = match opener {
        Opener::Password(password) => {
            let locked = parts.lock()?.keystore;
            crate::storage::import_keystore_with_v1(cfg, || locked.unlock_and_name(password))
                .map_err(|e| e.to_string())?
        }
        Opener::PrivateKey { secret_hex, algorithm, new_password } => {
            // The wrong key opens nothing, and must not become the identity by mistake.
            let secret = crate::keystore_v1::parse_secret_bytes_for_algorithm(*algorithm, secret_hex)
                .map_err(|e| e.to_string())?;
            let ident = crate::keystore_v1::identity_from_secret(*algorithm, &secret).map_err(|e| e.to_string())?;
            let account = parts.account.as_deref().ok_or(NOT_A_COPY)?;
            open_json(&StoreKey::from_identity(&ident), ACCOUNT_LABEL, account)
                .map_err(|_| OTHER_KEY)?;
            crate::import_identity_from_secret_hex_v1_with_algorithm(cfg, new_password, secret_hex, *algorithm)
                .map_err(|e| e.to_string())?
        }
    };
    let key = StoreKey::from_identity(&identity);
    let read = |label, sealed: &Option<Vec<u8>>| {
        open_json(&key, label, sealed.as_deref()?)
            .inspect_err(|e| crate::flow_log::warn("Copy", format!("{label} does not open: {e}")))
            .ok()
    };
    Ok(Opened {
        account: read(ACCOUNT_LABEL, &parts.account),
        messages: read(MESSAGES_LABEL, &parts.messages),
        identity,
    })
}

/// Put contacts, settings and messages back, for the identity that is signed in now. What is here
/// already stays.
pub(crate) fn put_back(cfg: &StorageConfig, account: Option<Value>, messages: Option<Value>) -> Result<(), String> {
    let ns = &cfg.app_namespace;
    if let Some(account) = account {
        let mut contacts: Vec<SavedContact> = account["contacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(SavedContact::from_json)
            .collect();
        let here = preferences_v1::categories_get(cfg).map_err(|e| e.to_string())?;
        crate::categories::use_numbers_of(&here, &preferences_v1::categories_in_copy(&account["settings"]), &mut contacts);
        contacts_v1::merge_contacts(ns, contacts).map_err(|e| e.to_string())?;
        preferences_v1::import_from_copy(cfg, &account["settings"]).map_err(|e| e.to_string())?;
    }
    if let Some(messages) = messages {
        dm_transcript_store::merge_chats(ns, messages).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// When a copy was made. Anyone can read this, and it is not proven: only for the screen.
pub(crate) fn saved_at_ms(file: &[u8]) -> Option<i64> {
    let mut parts = Parts::default();
    parts.add(file).ok()?;
    Some(parts.lock().ok()?.saved_at_ms)
}

/// Whether this app password opens the copy.
pub(crate) fn has_password(file: &[u8], password: &str) -> bool {
    let mut parts = Parts::default();
    parts.add(file).and_then(|()| parts.lock()).is_ok_and(|l| l.keystore.unlock_and_name(password).is_ok())
}

/// The account in the copy, if this app password opens it, with the name its owner chose.
pub(crate) fn whose(file: &[u8], password: &str) -> Option<(DecryptedIdentity, Option<String>, usize)> {
    let mut parts = Parts::default();
    parts.add(file).ok()?;
    let (_, ident) = parts.lock().ok()?.keystore.unlock_and_name(password).ok()?;
    let account = open_json(&StoreKey::from_identity(&ident), ACCOUNT_LABEL, parts.account.as_deref()?).ok();
    let contacts = account.as_ref().and_then(|a| a["contacts"].as_array()).map_or(0, Vec::len);
    let name = account.and_then(|a| preferences_v1::display_name_in_copy(&a["settings"]));
    Some((ident, name, contacts))
}

/// Whether the copy is of this account.
pub(crate) fn belongs_to(file: &[u8], ident: &DecryptedIdentity) -> bool {
    let mut parts = Parts::default();
    let sealed = parts.add(file).ok().and(parts.account.as_deref());
    sealed.is_some_and(|s| open_json(&StoreKey::from_identity(ident), ACCOUNT_LABEL, s).is_ok())
}

/// The files the backup agent of the app reads and writes (`GhalbolBackupAgent.java`).
pub(crate) struct GoogleFiles {
    dir: PathBuf,
}

impl GoogleFiles {
    pub(crate) fn new(cfg: &StorageConfig) -> Result<Self, String> {
        Ok(Self { dir: namespace_data_dir(cfg).map_err(|e| e.to_string())?.join("copy") })
    }

    pub(crate) fn account(&self) -> PathBuf {
        self.dir.join("account")
    }

    fn messages(&self) -> PathBuf {
        self.dir.join("messages")
    }

    pub(crate) fn write(
        &self,
        cfg: &StorageConfig,
        ident: &DecryptedIdentity,
        messages: bool,
        now_ms: i64,
    ) -> Result<(), String> {
        let copy = copy_now(cfg, ident, messages, GOOGLE_MAX_BYTES, now_ms)?;
        remove(&self.unwanted())?;
        write_atomic(&self.account(), &copy.account).map_err(|e| e.to_string())?;
        match copy.messages {
            Some(m) => write_atomic(&self.messages(), &write_parts(MAGIC, &[(MESSAGES, &m)])).map_err(|e| e.to_string()),
            None => remove(&self.messages()),
        }
    }

    /// There while no copy is wanted. Only then does the agent delete what the backup holds: a missing
    /// copy alone can also mean that the one Google gave back has not been opened yet.
    fn unwanted(&self) -> PathBuf {
        self.dir.join("unwanted")
    }

    /// The agent then deletes what the backup holds. `held`: a copy is there, as far as we know.
    pub(crate) fn clear(&self, held: bool) -> Result<(), String> {
        let held = held || self.deletion() == Some(Deletion::Waits);
        write_atomic(&self.unwanted(), if held { HELD } else { b"1" }).map_err(|e| e.to_string())?;
        remove(&self.account())?;
        remove(&self.messages())?;
        // It spoke of the copy that is gone now.
        remove(&self.dir.join("status"))
    }

    /// What Android put back when the app was installed.
    pub(crate) fn found(&self) -> Option<Vec<Vec<u8>>> {
        let account = fs::read(self.dir.join("found-account")).ok().filter(|f| saved_at_ms(f).is_some())?;
        Some([account].into_iter().chain(fs::read(self.dir.join("found-messages")).ok()).collect())
    }

    pub(crate) fn forget_found(&self) -> Result<(), String> {
        remove(&self.dir.join("found-account"))?;
        remove(&self.dir.join("found-messages"))
    }

    /// How far the deletion of a copy at Google is. `None` if there was nothing to delete.
    pub(crate) fn deletion(&self) -> Option<Deletion> {
        fs::read(self.unwanted()).ok().filter(|what| what == HELD)?;
        let gone = self.status().is_some_and(|(_, what)| what == "deleted");
        Some(if gone { Deletion::Done } else { Deletion::Waits })
    }

    /// What the agent did last: when, and `ok`, `no_lock`, `too_big` or `deleted`.
    pub(crate) fn status(&self) -> Option<(i64, String)> {
        let raw = fs::read_to_string(self.dir.join("status")).ok()?;
        let (at, what) = raw.trim().split_once(' ')?;
        Some((at.parse().ok()?, what.to_string()))
    }
}

fn remove(path: &std::path::Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> StoreKey {
        StoreKey::from_identity(&crate::create_keystore_v1("pw", None).unwrap().1)
    }

    fn row(id: usize, at: i64, about: Option<&str>) -> Value {
        // Signatures don't compress, so rows are as large as real ones.
        let sig = crate::message_proof::sha256_hex(&id.to_be_bytes()).repeat(2);
        let mut row = json!({ "message_id": format!("m{id}"), "created_at_ms": at, "text": "hi", "sig": sig,
            "local_path": "/here/a.jpg", "audio_path": "/here/a.opus" });
        if let Some(target) = about {
            row["about"] = json!({ "kind": "edit", "id": target });
        }
        row
    }

    #[test]
    fn the_newest_messages_fit_and_an_edit_stays_with_its_message() {
        let key = key();
        let mut thread: Vec<Value> = (0..2_000).map(|n| row(n, n as i64, None)).collect();
        thread.push(row(9_001, 9_000, Some("m1999")));
        thread.push(row(9_002, 9_000, Some("m3")));
        let chats = json!({ "a": thread, "b": [row(5_000, 1_999, None)] });
        let all = sealed_messages(&key, chats.clone(), usize::MAX).unwrap().unwrap();
        let max = all.len() / 3;
        let some = sealed_messages(&key, chats.clone(), max).unwrap().unwrap();
        assert!(some.len() <= max && some.len() > max / 2, "{} of {max}", some.len());
        let back = open_json(&key, MESSAGES_LABEL, &some).unwrap();
        let ids: Vec<&str> = back["a"].as_array().unwrap().iter().map(|r| r["message_id"].as_str().unwrap()).collect();
        assert!(ids.contains(&"m1999") && ids.contains(&"m9001"));
        assert!(!ids.contains(&"m3") && !ids.contains(&"m9002"));
        assert_eq!(back["b"][0]["message_id"], "m5000");
        assert!(back["b"][0].get("local_path").is_none() && back["b"][0].get("audio_path").is_none());
        assert_eq!(sealed_messages(&key, chats, 50).unwrap(), None);
        let file = |outgoing| json!({ "message_id": "f", "msg_kind": "attachment_offer", "outgoing": outgoing, "delivery": "delivered" });
        let files = json!({ "a": [file(false), file(true)] });
        let back = open_json(&key, MESSAGES_LABEL, &sealed_messages(&key, files, usize::MAX).unwrap().unwrap()).unwrap();
        let of = |outgoing: bool| back["a"].as_array().unwrap().iter().find(|r| r["outgoing"] == outgoing).unwrap()["delivery"].clone();
        assert_eq!((of(false), of(true)), (json!("not_here"), json!("delivered")));
        assert_eq!(sealed_messages(&key, json!({}), 50).unwrap(), None);
    }

    #[test]
    fn parts_are_read_back_and_damaged_ones_are_refused() {
        let bytes = write_parts(MAGIC, &[(LOCK, b"one"), (99, b"later"), (MESSAGES, b"three")]);
        let mut parts = Parts::default();
        parts.add(&bytes).unwrap();
        assert_eq!(parts.lock.as_deref(), Some(b"one".as_slice()));
        assert_eq!(parts.messages.as_deref(), Some(b"three".as_slice()));
        assert!(parts.account.is_none());
        for cut in [0, 5, 9, 12, bytes.len() - 1] {
            assert!(Parts::default().add(&bytes[..cut]).is_err(), "{cut}");
        }
        assert!(Parts::default().add(b"{\"format\":\"keystore_v1\"}").is_err());
        assert_eq!(saved_at_ms(&bytes), None);
    }
}
