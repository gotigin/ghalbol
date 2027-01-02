//! Persisted 1:1 contacts, encrypted on disk by [`crate::local_store`]. The unencrypted
//! `contacts_v1.json` of earlier versions is taken in on first read.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use fs4::fs_std::FileExt;

use serde_json::Value;
use thiserror::Error;

use crate::app_paths::{contacts_v1_path, storage_config_for_namespace};
use crate::flow_log::{self, short_hex};
use crate::identity::Identity;
use crate::local_store::{self, Document, Stamp};
use crate::public_key_util::{legacy_public_key_from_peer_id_str, normalize_contact_identity_wire};
use crate::storage::KeystoreStorageError;

static CHANGE_VERSION: AtomicU64 = AtomicU64::new(0);
static IO_CHAIN: OnceLock<Mutex<()>> = OnceLock::new();

fn io_chain() -> &'static Mutex<()> {
    IO_CHAIN.get_or_init(|| Mutex::new(()))
}

/// In-process mutex + cross-process flock for contacts read/modify/write.
struct ContactsIoGuard {
    _process: MutexGuard<'static, ()>,
    _lock_file: File,
}

impl ContactsIoGuard {
    fn acquire(path: &Path) -> Result<Self, ContactsError> {
        let process = io_chain().lock().unwrap_or_else(|e| e.into_inner());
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
            ContactsError::Io(std::io::Error::other(format!(
                "contacts flock {lock_path:?}: {e}"
            )))
        })?;
        Ok(Self {
            _process: process,
            _lock_file: lock_file,
        })
    }

    fn for_namespace(app_namespace: &str) -> Result<(Self, PathBuf), ContactsError> {
        let cfg = storage_config_for_namespace(app_namespace);
        let path = contacts_v1_path(&cfg)?;
        Ok((Self::acquire(&path)?, path))
    }
}

pub(crate) fn bump_change() {
    CHANGE_VERSION.fetch_add(1, Ordering::SeqCst);
}

pub fn contacts_change_version() -> u64 {
    CHANGE_VERSION.load(Ordering::SeqCst)
}

#[derive(Clone, Debug)]
pub struct SavedContact {
    pub public_key_hex: String,
    pub display_alias: Option<String>,
    pub availability_status: Option<String>,
    pub last_message_preview: Option<String>,
    pub last_message_at_ms: Option<i64>,
    pub unread_count: u32,
    pub created_at_ms: Option<i64>,
    pub updated_at_ms: Option<i64>,
    /// User accepted this peer on this device (scan, Add, or outbound send).
    pub is_known: bool,
    /// User blocked this peer on this device.
    pub is_blocked: bool,
    /// Last moment user was actively in the chat room with this peer (DESIGN.md). Updated in lockstep
    /// with the live session clock while the room is open; frozen on leave/switch/inactive.
    pub chat_room_exit_at_ms: Option<i64>,
    /// Calls with this contact go through the bridge ([`crate::address_privacy`]). Changed only by
    /// [`set_contact_hide_address`]; never sent to anyone.
    pub hide_address: bool,
    /// They wrote last, and the person has neither answered nor said that no reply is needed.
    pub your_turn: bool,
    /// No notices of new messages before this time ([`set_contact_muted`]); `i64::MAX` is for good.
    pub muted_until_ms: Option<i64>,
    /// The person's own categories this contact is in ([`crate::categories`]), by number. Never sent
    /// to anyone.
    pub categories: Vec<u32>,
    /// Came with a contacts file, so without a message they stand below everybody else.
    pub imported: bool,
}

impl SavedContact {
    /// Somebody the person has not added.
    pub fn unknown(public_key_hex: String) -> Self {
        Self {
            public_key_hex,
            display_alias: None,
            availability_status: None,
            last_message_preview: None,
            last_message_at_ms: None,
            unread_count: 0,
            created_at_ms: None,
            updated_at_ms: None,
            is_known: false,
            is_blocked: false,
            chat_room_exit_at_ms: None,
            hide_address: false,
            your_turn: false,
            muted_until_ms: None,
            categories: Vec::new(),
            imported: false,
        }
    }

    pub fn has_public_key(&self) -> bool {
        is_valid_public_key_hex(&self.public_key_hex)
    }

    /// A removed contact of whom only "Hide my address" is remembered, for when they are added or
    /// write again. Nobody in any list: [`list_contacts`] leaves them out.
    fn is_removed(&self) -> bool {
        self.hide_address
            && !self.is_known
            && !self.is_blocked
            && self.last_message_at_ms.is_none()
    }

    pub fn is_muted(&self) -> bool {
        self.muted_until_ms.is_some_and(|until| now_ms() < until)
    }

    pub fn conversation_key(&self) -> String {
        self.public_key_hex.trim().to_string()
    }

    pub fn to_json(&self) -> Value {
        let mut m = serde_json::json!({
            "unread_count": self.unread_count,
            "is_known": self.is_known,
            "is_blocked": self.is_blocked,
            "hide_address": self.hide_address,
            "your_turn": self.your_turn,
        });
        if !self.public_key_hex.is_empty() {
            m["public_key_hex"] = Value::String(self.public_key_hex.clone());
        }
        if self.is_muted() {
            m["muted_until_ms"] = serde_json::json!(self.muted_until_ms);
        }
        if let Some(a) = &self.display_alias {
            if !a.is_empty() {
                m["display_alias"] = Value::String(a.clone());
            }
        }
        if let Some(s) = &self.availability_status {
            if !s.is_empty() {
                m["availability_status"] = Value::String(s.clone());
            }
        }
        if let Some(p) = &self.last_message_preview {
            m["last_message_preview"] = Value::String(p.clone());
        }
        if let Some(t) = self.last_message_at_ms {
            m["last_message_at_ms"] = Value::Number(t.into());
        }
        if let Some(t) = self.created_at_ms {
            m["created_at_ms"] = Value::Number(t.into());
        }
        if let Some(t) = self.updated_at_ms {
            m["updated_at_ms"] = Value::Number(t.into());
        }
        if let Some(t) = self.chat_room_exit_at_ms {
            m["chat_room_exit_at_ms"] = Value::Number(t.into());
        }
        if !self.categories.is_empty() {
            m["categories"] = serde_json::json!(self.categories);
        }
        if self.imported {
            m["imported"] = Value::Bool(true);
        }
        m
    }

    pub fn from_json(raw: &Value) -> Option<Self> {
        let obj = raw.as_object()?;
        let mut pk = obj
            .get("public_key_hex")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_lowercase();
        if !is_valid_public_key_hex(&pk) {
            let legacy_pid = obj
                .get("libp2p_peer_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            pk = legacy_public_key_from_peer_id_str(legacy_pid).unwrap_or_default();
        }
        if !is_valid_public_key_hex(&pk) {
            return None;
        }
        let is_known = obj
            .get("is_known")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let is_blocked = obj
            .get("is_blocked")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Some(Self {
            public_key_hex: pk,
            display_alias: obj
                .get("display_alias")
                .and_then(|v| v.as_str())
                .and_then(crate::preferences_v1::sanitize_peer_display_alias),
            availability_status: obj
                .get("availability_status")
                .and_then(|v| v.as_str())
                .and_then(crate::preferences_v1::sanitize_peer_display_alias),
            last_message_preview: obj
                .get("last_message_preview")
                .and_then(|v| v.as_str())
                .map(truncate_preview)
                .filter(|s| !s.is_empty()),
            last_message_at_ms: obj.get("last_message_at_ms").and_then(|v| v.as_i64()),
            unread_count: obj
                .get("unread_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                .min(9999) as u32,
            created_at_ms: obj.get("created_at_ms").and_then(|v| v.as_i64()),
            updated_at_ms: obj.get("updated_at_ms").and_then(|v| v.as_i64()),
            is_known,
            is_blocked,
            chat_room_exit_at_ms: obj.get("chat_room_exit_at_ms").and_then(|v| v.as_i64()),
            hide_address: obj
                .get("hide_address")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            // Saved before there was such a list: what is unread is still waiting.
            your_turn: obj.get("your_turn").and_then(|v| v.as_bool()).unwrap_or_else(|| {
                obj.get("unread_count").and_then(|v| v.as_u64()).is_some_and(|n| n > 0)
            }),
            muted_until_ms: obj.get("muted_until_ms").and_then(|v| v.as_i64()),
            categories: obj
                .get("categories")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| u32::try_from(v.as_u64()?).ok())
                .collect(),
            imported: obj.get("imported").and_then(|v| v.as_bool()).unwrap_or(false),
        })
    }
}

pub fn is_valid_public_key_hex(hex_s: &str) -> bool {
    // Same wire rules as invite / dial paths (`normalize_contact_identity_wire`).
    crate::public_key_util::is_valid_contact_identity_wire(hex_s)
}

#[derive(Debug, Error)]
pub enum ContactsError {
    #[error("storage: {0}")]
    Storage(#[from] KeystoreStorageError),

    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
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
    // Bound decode attempts — a multi‑MiB corruption of `}` chars must not O(n²) hang.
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

/// Soft ceiling for contacts JSON (roster is small; a runaway file must not map into RAM).
const MAX_CONTACTS_JSON_BYTES: u64 = 8 * 1024 * 1024;

fn file_modified(path: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn read_raw_capped(path: &Path) -> Result<Option<String>, ContactsError> {
    if !path.exists() {
        return Ok(None);
    }
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() > MAX_CONTACTS_JSON_BYTES {
        return Err(ContactsError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "contacts_v1.json exceeds size limit",
        )));
    }
    let bytes = fs::read(path)?;
    Ok(String::from_utf8(bytes).ok())
}

fn adopt_contacts_tmp(main: &Path, tmp: &Path) {
    let _ = fs::rename(tmp, main);
}

fn identity_of(contact: &SavedContact) -> Option<Identity> {
    Identity::parse(contact.public_key_hex.trim()).ok()
}

/// Where each person stands in `list`.
fn places(list: &[SavedContact]) -> HashMap<Identity, usize> {
    let mut places = HashMap::with_capacity(list.len());
    for (i, c) in list.iter().enumerate() {
        if let Some(id) = identity_of(c) {
            places.entry(id).or_insert(i);
        }
    }
    places
}

/// Add `more` to `list`; whoever is there already is merged.
fn join(list: &mut Vec<SavedContact>, more: impl IntoIterator<Item = SavedContact>) {
    let mut places = places(list);
    for c in more {
        match identity_of(&c).map(|id| places.entry(id)) {
            Some(Entry::Occupied(at)) => {
                let here = &mut list[*at.get()];
                *here = merge_loaded_contacts(here, &c);
                continue;
            }
            Some(Entry::Vacant(free)) => drop(free.insert(list.len())),
            None => {}
        }
        list.push(c);
    }
}

/// Merge duplicate roster rows left by a crash mid-save (same identity, two array slots).
fn merge_loaded_contacts(a: &SavedContact, b: &SavedContact) -> SavedContact {
    let (newer, older) = if b.updated_at_ms.unwrap_or(0) >= a.updated_at_ms.unwrap_or(0) {
        (b, a)
    } else {
        (a, b)
    };
    SavedContact {
        public_key_hex: a.public_key_hex.clone(),
        display_alias: newer
            .display_alias
            .clone()
            .or_else(|| older.display_alias.clone()),
        availability_status: newer
            .availability_status
            .clone()
            .or_else(|| older.availability_status.clone()),
        last_message_preview: newer
            .last_message_preview
            .clone()
            .or_else(|| older.last_message_preview.clone()),
        last_message_at_ms: newer.last_message_at_ms.or(older.last_message_at_ms),
        unread_count: newer.unread_count.max(older.unread_count),
        created_at_ms: older.created_at_ms.or(newer.created_at_ms),
        updated_at_ms: newer.updated_at_ms.or(older.updated_at_ms),
        is_known: a.is_known || b.is_known,
        is_blocked: if newer.is_known {
            newer.is_blocked
        } else {
            newer.is_blocked || older.is_blocked
        },
        chat_room_exit_at_ms: newer.chat_room_exit_at_ms.or(older.chat_room_exit_at_ms),
        // Showing the address by mistake is worse than hiding it.
        hide_address: a.hide_address || b.hide_address,
        your_turn: newer.your_turn,
        muted_until_ms: a.muted_until_ms.max(b.muted_until_ms),
        categories: {
            let more = b.categories.iter().filter(|id| !a.categories.contains(id));
            a.categories.iter().chain(more).copied().collect()
        },
        imported: a.imported && b.imported,
    }
}

fn parse_contacts_map(raw: &str) -> Option<Rosters> {
    let root = decode_root_lenient(raw)?;
    let obj = root.as_object()?;
    let mut out = HashMap::new();
    for (ns, val) in obj {
        let Some(arr) = val.as_array() else {
            continue;
        };
        let mut list = Vec::new();
        join(&mut list, arr.iter().filter_map(SavedContact::from_json));
        out.insert(ns.clone(), list);
    }
    Some(out)
}

/// The unencrypted file earlier versions wrote, including what an interrupted save left in its tmp.
fn read_plain(path: &Path) -> Result<Rosters, ContactsError> {
    let tmp_path = path.with_extension("json.tmp");
    let main_raw = read_raw_capped(path)?;
    let tmp_raw = read_raw_capped(&tmp_path)?;
    let main_map = main_raw.as_deref().and_then(parse_contacts_map);
    let tmp_map = tmp_raw.as_deref().and_then(parse_contacts_map);

    let prefer_tmp = match (&main_map, &tmp_map) {
        (None, Some(_)) => true,
        (Some(_), None) => false,
        (Some(_), Some(_)) => matches!(
            (file_modified(path), file_modified(&tmp_path)),
            (Some(m), Some(t)) if t >= m
        ),
        (None, None) => false,
    };

    if prefer_tmp {
        if let Some(m) = tmp_map {
            adopt_contacts_tmp(path, &tmp_path);
            return Ok(m);
        }
    }

    if let Some(m) = main_map {
        if tmp_path.exists() && (tmp_map.is_none() || !prefer_tmp) {
            let _ = fs::remove_file(&tmp_path);
        }
        return Ok(m);
    }

    if let Some(m) = tmp_map {
        adopt_contacts_tmp(path, &tmp_path);
        return Ok(m);
    }

    Ok(HashMap::new())
}

fn contacts_document(path: &Path) -> Document<'_> {
    Document {
        plain: path,
        label: "contacts",
        max_bytes: MAX_CONTACTS_JSON_BYTES,
    }
}

/// The contacts as last read, so that asking for one of them doesn't open the whole file again.
struct Loaded {
    stamp: Stamp,
    all: Rosters,
    /// Where each person stands in `all`.
    places: HashMap<String, HashMap<Identity, usize>>,
    /// Somebody's key is not in its usual spelling yet.
    respell: bool,
}

type Rosters = HashMap<String, Vec<SavedContact>>;

static LOADED: Mutex<Option<Arc<Loaded>>> = Mutex::new(None);

/// What was saved last. `None` when the store has to be looked at under its lock.
fn loaded(path: &Path) -> Option<Arc<Loaded>> {
    let doc = contacts_document(path);
    let key = local_store::current_key().ok()?;
    // Taken before reading: a save in between only means reading once more.
    let stamp = doc.stamp(&key)?;
    let last = || LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = last().as_ref().filter(|l| l.stamp == stamp) {
        return Some(l.clone());
    }
    let all = parse_contacts_map(std::str::from_utf8(&doc.read_at_once(&key)?).ok()?)?;
    let now = Arc::new(Loaded {
        stamp,
        places: all.iter().map(|(ns, list)| (ns.clone(), places(list))).collect(),
        respell: all.values().flatten().any(|c| usual_wire(c).is_some()),
        all,
    });
    *last() = Some(now.clone());
    Some(now)
}

/// `path` names the store by its unencrypted file; the data itself is in the sealed document.
/// An unencrypted file found next to it is merged in and removed here, before anything is returned.
fn read_all(path: &Path) -> Result<Rosters, ContactsError> {
    if let Some(l) = loaded(path) {
        return Ok(l.all.clone());
    }
    let doc = contacts_document(path);
    let key = local_store::current_key()?;
    let sealed = doc
        .read(&key)?
        .and_then(|json| parse_contacts_map(std::str::from_utf8(&json).ok()?))
        .unwrap_or_default();
    if !doc.has_plain() {
        return Ok(sealed);
    }
    let unreadable = doc.unreadable_plain(plain_is_readable)?;
    let merged = merge_rosters(sealed, read_plain(path)?);
    doc.replace_plain(&key, &encode_rosters(&merged)?, &unreadable)?;
    Ok(merged)
}

fn plain_is_readable(path: &Path) -> Result<bool, ContactsError> {
    Ok(read_raw_capped(path)?
        .as_deref()
        .and_then(parse_contacts_map)
        .is_some())
}

fn merge_rosters(
    mut into: Rosters,
    from: Rosters,
) -> Rosters {
    for (ns, contacts) in from {
        join(into.entry(ns).or_default(), contacts);
    }
    into
}

fn encode_rosters(all: &Rosters) -> Result<Vec<u8>, ContactsError> {
    let encodable: HashMap<&String, Vec<Value>> = all
        .iter()
        .map(|(k, v)| (k, v.iter().map(|c| c.to_json()).collect()))
        .collect();
    Ok(serde_json::to_vec(&encodable)?)
}

fn write_all(path: &Path, all: &Rosters) -> Result<(), ContactsError> {
    contacts_document(path).write(&local_store::current_key()?, &encode_rosters(all)?)?;
    Ok(())
}

/// Take in the unencrypted contacts of an abandoned folder, then remove them there.
pub(crate) fn absorb_plain_contacts(
    app_namespace: &str,
    abandoned: &Path,
) -> Result<(), ContactsError> {
    let (_guard, path) = ContactsIoGuard::for_namespace(app_namespace)?;
    let old = contacts_document(abandoned);
    let unreadable = old.unreadable_plain(plain_is_readable)?;
    let merged = merge_rosters(read_all(&path)?, read_plain(abandoned)?);
    write_all(&path, &merged)?;
    bump_change();
    old.discard_plain(&local_store::current_key()?, &unreadable, &path)?;
    Ok(())
}

/// Whether every contact of the unencrypted file `old` is in the store.
pub(crate) fn has_all_of(app_namespace: &str, old: &Path) -> Result<bool, ContactsError> {
    if !plain_is_readable(old)? {
        return Ok(false);
    }
    let now = places(&stored_contacts(app_namespace)?);
    let old = read_plain(old)?;
    Ok(old
        .get(app_namespace)
        .is_none_or(|list| list.iter().filter_map(identity_of).all(|id| now.contains_key(&id))))
}

fn with_store<T>(
    app_namespace: &str,
    f: impl FnOnce(
        &Path,
        Rosters,
    ) -> Result<(T, Rosters), ContactsError>,
) -> Result<T, ContactsError> {
    let out = with_store_unannounced(app_namespace, f)?;
    bump_change();
    Ok(out)
}

/// For what nobody waits for: the lists, the copies and the read receipts stay as they are.
fn with_store_unannounced<T>(
    app_namespace: &str,
    f: impl FnOnce(
        &Path,
        Rosters,
    ) -> Result<(T, Rosters), ContactsError>,
) -> Result<T, ContactsError> {
    let (_guard, path) = ContactsIoGuard::for_namespace(app_namespace)?;
    let mut all = read_all(&path)?;
    let (out, next) = f(&path, all)?;
    all = next;
    write_all(&path, &all)?;
    Ok(out)
}

/// Add contacts from a copy of this account. Those here already are kept and completed. Whoever is
/// blocked here or in the copy stays blocked: a copy must never let somebody back in.
pub(crate) fn merge_contacts(app_namespace: &str, mut contacts: Vec<SavedContact>) -> Result<(), ContactsError> {
    with_store(app_namespace, |_, mut all| {
        let here = all.entry(app_namespace.to_string()).or_default();
        let blocked: HashSet<_> =
            here.iter().chain(&contacts).filter(|c| c.is_blocked).filter_map(identity_of).collect();
        for c in here.iter_mut().chain(&mut contacts) {
            c.is_blocked |= identity_of(c).is_some_and(|id| blocked.contains(&id));
        }
        Ok(((), merge_rosters(all, HashMap::from([(app_namespace.to_string(), contacts)]))))
    })
}

/// Add people from a contacts file. Names, chats and settings here stay as they are; a block here or
/// in the file counts, as in [`merge_contacts`]. Returns those who were not in the lists before.
pub(crate) fn add_people(app_namespace: &str, people: Vec<SavedContact>) -> Result<Vec<SavedContact>, ContactsError> {
    let now = now_ms();
    with_store(app_namespace, |_, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let mut places = places(list);
        let mut added = Vec::new();
        for person in people {
            let id = identity_of(&person);
            let Some(at) = id.as_ref().and_then(|id| places.get(id).copied()) else {
                places.extend(id.map(|id| (id, list.len())));
                list.push(SavedContact {
                    created_at_ms: Some(now),
                    updated_at_ms: Some(now),
                    imported: true,
                    ..person
                });
                added.extend(list.last().cloned());
                continue;
            };
            let here = &mut list[at];
            let was_here = here.is_known || here.is_blocked;
            here.is_known |= person.is_known;
            here.is_blocked |= person.is_blocked;
            here.hide_address |= person.hide_address;
            here.display_alias = here.display_alias.take().or(person.display_alias);
            if !was_here {
                // Until now a stranger who wrote, or a removed contact.
                here.created_at_ms = Some(now);
                here.updated_at_ms = Some(now);
                here.imported = true;
                added.push(here.clone());
            }
        }
        Ok((added, all))
    })
}

fn index_of(list: &[SavedContact], contact: &SavedContact) -> Option<usize> {
    if !contact.has_public_key() {
        return None;
    }
    let target = Identity::parse(contact.public_key_hex.trim()).ok()?;
    index_of_identity(list, &target)
}

fn index_of_identity(list: &[SavedContact], target: &Identity) -> Option<usize> {
    list.iter().position(|c| identity_of(c).as_ref() == Some(target))
}

fn index_of_public_key_hex(list: &[SavedContact], public_key_hex: &str) -> Option<usize> {
    let target = Identity::parse(public_key_hex.trim()).ok()?;
    index_of_identity(list, &target)
}

pub fn list_contacts(app_namespace: &str) -> Result<Vec<SavedContact>, ContactsError> {
    let mut list = stored_contacts(app_namespace)?;
    list.retain(|c| !c.is_removed());
    Ok(list)
}

/// How many contacts an identity has that is not signed in.
pub(crate) fn count_for(cfg: &crate::StorageConfig, ident: &crate::DecryptedIdentity) -> usize {
    let read = || {
        let path = contacts_v1_path(cfg).ok()?;
        let json = contacts_document(&path).read_at_once(&local_store::StoreKey::from_identity(ident))?;
        let lists = parse_contacts_map(std::str::from_utf8(&json).ok()?)?;
        Some(lists.values().flatten().filter(|c| !c.is_removed()).count())
    };
    read().unwrap_or(0)
}

/// Every entry in the store, removed contacts too.
pub(crate) fn stored_contacts(app_namespace: &str) -> Result<Vec<SavedContact>, ContactsError> {
    let path = contacts_v1_path(&storage_config_for_namespace(app_namespace))?;
    let last = loaded(&path);
    let (mut list, respell) = match &last {
        Some(l) => (l.all.get(app_namespace).cloned().unwrap_or_default(), l.respell),
        None => {
            let _guard = ContactsIoGuard::acquire(&path)?;
            (read_all(&path)?.remove(app_namespace).unwrap_or_default(), true)
        }
    };
    if respell && list.iter().any(|c| usual_wire(c).is_some()) {
        list = with_store(app_namespace, |_, mut all| {
            let list = all.entry(app_namespace.to_string()).or_default();
            for c in list.iter_mut() {
                if let Some(wire) = usual_wire(c) {
                    c.public_key_hex = wire;
                }
            }
            Ok((list.clone(), all))
        })?;
    }
    // By the last message or call, or since when somebody is here. Not by the last change: opening a
    // chat, a new name or a new status moves nobody. A whole file of people must not bury the chats.
    list.sort_by_key(|c| {
        let at = c.last_message_at_ms.or(c.created_at_ms).unwrap_or(0);
        (c.imported && c.last_message_at_ms.is_none(), std::cmp::Reverse(at))
    });
    Ok(list)
}

/// The usual spelling of a contact's public key, if it is saved in another one.
fn usual_wire(c: &SavedContact) -> Option<String> {
    if !c.has_public_key() {
        return None;
    }
    normalize_contact_identity_wire(c.public_key_hex.trim())
        .ok()
        .filter(|wire| *wire != c.public_key_hex)
}

/// The blocked contacts as last read. Kept for every message, file piece and connection that asks.
struct BlockList {
    path: PathBuf,
    version: u64,
    blocked: HashSet<Identity>,
}

static BLOCK_LIST: Mutex<Option<BlockList>> = Mutex::new(None);

/// Run `f` on the blocked contacts. `None` if the contacts can't be read and never could be since
/// the app started; after that, the last known list counts.
fn with_block_list<T>(app_namespace: &str, f: impl FnOnce(&HashSet<Identity>) -> T) -> Option<T> {
    let path = contacts_v1_path(&storage_config_for_namespace(app_namespace)).ok()?;
    let mut last = BLOCK_LIST.lock().unwrap_or_else(|e| e.into_inner());
    let version = contacts_change_version();
    if !last.as_ref().is_some_and(|l| l.path == path && l.version == version) {
        match list_contacts(app_namespace) {
            Ok(list) => {
                let blocked = list
                    .iter()
                    .filter(|c| c.is_blocked)
                    .filter_map(identity_of)
                    .collect();
                *last = Some(BlockList { path: path.clone(), version, blocked });
            }
            Err(e) => flow_log::warn("Contacts", format!("blocked contacts not read: {e}")),
        }
    }
    last.as_ref().filter(|l| l.path == path).map(|l| f(&l.blocked))
}

/// Whether the person blocked this contact, or the contact's account was blocked for good.
pub fn is_blocked(app_namespace: &str, public_key_hex: &str) -> bool {
    let Ok(id) = Identity::parse(public_key_hex.trim()) else {
        return false;
    };
    with_block_list(app_namespace, |blocked| blocked.contains(&id)).unwrap_or(false)
        || crate::account_block::blocked_since(app_namespace, public_key_hex).is_some()
}

/// The blocked people as the servers write them, in a fixed order. `None` if nobody can tell.
pub(crate) fn blocked_wires(app_namespace: &str) -> Option<Vec<String>> {
    with_block_list(app_namespace, |blocked| {
        let mut wires: Vec<_> = blocked.iter().map(Identity::to_wire).collect();
        wires.sort_unstable();
        wires
    })
}

/// Whether nothing from this contact may come in: blocked, or nobody can tell.
pub(crate) fn is_shut_out(app_namespace: &str, public_key_hex: &str) -> bool {
    !knows_who_is_blocked(app_namespace) || is_blocked(app_namespace, public_key_hex)
}

/// False while the contacts can't be read. Nothing is taken in then, and nothing is confirmed, so
/// senders and the mailbox keep it for later.
pub(crate) fn knows_who_is_blocked(app_namespace: &str) -> bool {
    with_block_list(app_namespace, |_| ()).is_some()
}

/// The contacts are read again: another identity may be open now.
pub(crate) fn forget_read_contacts() {
    *LOADED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *BLOCK_LIST.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn find_by_public_key(
    app_namespace: &str,
    public_key_hex: &str,
) -> Result<Option<SavedContact>, ContactsError> {
    let target = match Identity::parse(public_key_hex.trim()) {
        Ok(id) => id,
        Err(_) => return Ok(None),
    };
    let path = contacts_v1_path(&storage_config_for_namespace(app_namespace))?;
    if let Some(l) = loaded(&path).filter(|l| !l.respell) {
        let at = l.places.get(app_namespace).and_then(|places| places.get(&target));
        return Ok(at.map(|at| &l.all[app_namespace][*at]).filter(|c| !c.is_removed()).cloned());
    }
    Ok(list_contacts(app_namespace)?.into_iter().find(|c| identity_of(c).as_ref() == Some(&target)))
}

/// Lookup by public key hex, or legacy libp2p PeerId string on disk (migrated to pk).
pub fn find_by_peer_id(
    app_namespace: &str,
    conversation_key: &str,
) -> Result<Option<SavedContact>, ContactsError> {
    let k = conversation_key.trim();
    if k.is_empty() {
        return Ok(None);
    }
    if is_valid_public_key_hex(k) {
        return find_by_public_key(app_namespace, k);
    }
    if let Some(pk) = legacy_public_key_from_peer_id_str(k) {
        return find_by_public_key(app_namespace, &pk);
    }
    Ok(None)
}

pub fn upsert_contact(
    app_namespace: &str,
    contact: SavedContact,
) -> Result<SavedContact, ContactsError> {
    let now = now_ms();
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let idx = index_of(list, &contact);
        let base = if let Some(i) = idx {
            list[i].clone()
        } else {
            contact.clone()
        };
        let pk_norm = if contact.has_public_key() {
            normalize_contact_identity_wire(contact.public_key_hex.trim()).map_err(|e| {
                ContactsError::Io(std::io::Error::new(std::io::ErrorKind::InvalidInput, e))
            })?
        } else {
            base.public_key_hex.clone()
        };
        let next = SavedContact {
            public_key_hex: pk_norm,
            // `Some(_)` in the upsert payload updates alias (empty → clear); `None` keeps existing.
            display_alias: match &contact.display_alias {
                Some(s) => crate::preferences_v1::sanitize_peer_display_alias(s.as_str()),
                None => base.display_alias.clone(),
            },
            // `Some(_)` updates status (empty → clear); `None` keeps existing.
            availability_status: match &contact.availability_status {
                Some(s) => crate::preferences_v1::sanitize_peer_display_alias(s.as_str()),
                None => base.availability_status.clone(),
            },
            last_message_preview: contact
                .last_message_preview
                .as_deref()
                .map(truncate_preview)
                .filter(|s| !s.is_empty())
                .or(base.last_message_preview.clone()),
            last_message_at_ms: contact.last_message_at_ms.or(base.last_message_at_ms),
            unread_count: if contact.last_message_preview.is_some()
                || contact.last_message_at_ms.is_some()
            {
                contact.unread_count
            } else {
                base.unread_count
            },
            created_at_ms: base.created_at_ms.or(Some(now)),
            updated_at_ms: Some(now),
            is_known: contact.is_known || base.is_known,
            // Only `set_contact_trust` lifts a block.
            is_blocked: contact.is_blocked || base.is_blocked,
            chat_room_exit_at_ms: contact.chat_room_exit_at_ms.or(base.chat_room_exit_at_ms),
            hide_address: base.hide_address,
            your_turn: base.your_turn,
            muted_until_ms: base.muted_until_ms,
            categories: base.categories,
            imported: base.imported,
        };
        if let Some(i) = idx {
            list[i] = next.clone();
        } else {
            list.push(next.clone());
        }
        flow_log::info(
            "Contacts",
            format!(
                "upsert pk={} roster_size={}",
                short_hex(&next.public_key_hex),
                list.len()
            ),
        );
        Ok((next, all))
    })
}

/// Forget a contact. A block and "Hide my address" stay, without a name.
pub fn remove_contact(app_namespace: &str, contact: &SavedContact) -> Result<(), ContactsError> {
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        if let Some(i) = index_of(list, contact) {
            let old = list.remove(i);
            if old.is_blocked || old.hide_address {
                list.push(SavedContact {
                    is_blocked: old.is_blocked,
                    hide_address: old.hide_address,
                    ..SavedContact::unknown(old.public_key_hex)
                });
            }
        }
        Ok(((), all))
    })
}

pub fn merge_discovered_peer_id(
    app_namespace: &str,
    public_key_hex: &str,
    _legacy_conversation_key: &str,
) -> Result<(), ContactsError> {
    let pk = public_key_hex.trim().to_lowercase();
    if !is_valid_public_key_hex(&pk) {
        return Ok(());
    }
    if find_by_public_key(app_namespace, &pk)?.is_some() {
        return Ok(());
    }
    let _ = upsert_contact(
        app_namespace,
        SavedContact {
            public_key_hex: pk,
            display_alias: None,
            availability_status: None,
            last_message_preview: None,
            last_message_at_ms: None,
            unread_count: 0,
            created_at_ms: Some(now_ms()),
            updated_at_ms: Some(now_ms()),
            is_known: false,
            is_blocked: false,
            chat_room_exit_at_ms: None,
            hide_address: false,
            your_turn: false,
            muted_until_ms: None,
            categories: Vec::new(),
            imported: false,
        },
    )?;
    Ok(())
}

pub fn set_contact_availability_status(
    app_namespace: &str,
    public_key_hex: &str,
    status: Option<&str>,
) -> Result<SavedContact, ContactsError> {
    let pk = public_key_hex.trim().to_lowercase();
    if !is_valid_public_key_hex(&pk) {
        return Err(ContactsError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid public_key_hex",
        )));
    }
    let now = now_ms();
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let Some(i) = index_of_public_key_hex(list, &pk) else {
            return Err(ContactsError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "contact not found",
            )));
        };
        let mut c = list[i].clone();
        c.availability_status = status.and_then(crate::preferences_v1::sanitize_peer_display_alias);
        c.updated_at_ms = Some(now);
        list[i] = c.clone();
        flow_log::info(
            "Contacts",
            format!(
                "availability_status pk={} set={}",
                short_hex(&pk),
                c.availability_status.is_some()
            ),
        );
        Ok((c, all))
    })
}

/// Update trust flags for an existing contact (Add / Block / unblock).
pub fn set_contact_trust(
    app_namespace: &str,
    public_key_hex: &str,
    is_known: Option<bool>,
    is_blocked: Option<bool>,
) -> Result<SavedContact, ContactsError> {
    let pk = public_key_hex.trim().to_lowercase();
    if !is_valid_public_key_hex(&pk) {
        return Err(ContactsError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid public_key_hex",
        )));
    }
    let now = now_ms();
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let Some(i) = index_of_public_key_hex(list, &pk) else {
            return Err(ContactsError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "contact not found",
            )));
        };
        let mut c = list[i].clone();
        if let Some(k) = is_known {
            c.is_known = k;
        }
        if let Some(b) = is_blocked {
            c.is_blocked = b;
        }
        c.updated_at_ms = Some(now);
        list[i] = c.clone();
        flow_log::info(
            "Contacts",
            format!(
                "trust pk={} is_known={} is_blocked={}",
                short_hex(&pk),
                c.is_known,
                c.is_blocked
            ),
        );
        Ok((c, all))
    })
}

/// "Hide my address" for one contact.
pub fn set_contact_hide_address(
    app_namespace: &str,
    public_key_hex: &str,
    hide: bool,
) -> Result<(), ContactsError> {
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let Some(i) = index_of_public_key_hex(list, public_key_hex) else {
            return Err(ContactsError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "contact not found",
            )));
        };
        list[i].hide_address = hide;
        list[i].updated_at_ms = Some(now_ms());
        Ok(((), all))
    })
}

/// No notices of new messages from this contact before `until_ms`; `None` allows them again.
pub fn set_contact_muted(
    app_namespace: &str,
    public_key_hex: &str,
    until_ms: Option<i64>,
) -> Result<(), ContactsError> {
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let Some(i) = index_of_public_key_hex(list, public_key_hex) else {
            return Err(ContactsError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "contact not found",
            )));
        };
        list[i].muted_until_ms = until_ms;
        list[i].updated_at_ms = Some(now_ms());
        Ok(((), all))
    })
}

/// Put a contact into a category, or take it out.
pub(crate) fn set_contact_category(
    app_namespace: &str,
    public_key_hex: &str,
    category: u32,
    is_in: bool,
) -> Result<(), ContactsError> {
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let Some(i) = index_of_public_key_hex(list, public_key_hex) else {
            return Err(ContactsError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "contact not found",
            )));
        };
        let c = &mut list[i];
        c.categories.retain(|id| *id != category);
        if is_in {
            c.categories.push(category);
        }
        c.updated_at_ms = Some(now_ms());
        Ok(((), all))
    })
}

/// Nobody is in this category any more.
pub(crate) fn empty_category(app_namespace: &str, category: u32) -> Result<(), ContactsError> {
    with_store(app_namespace, |_path, mut all| {
        for c in all.entry(app_namespace.to_string()).or_default() {
            c.categories.retain(|id| *id != category);
        }
        Ok(((), all))
    })
}

/// Mirror the live chat-room session clock onto the foreground contact (DESIGN.md).
pub fn sync_chat_room_exit_at_ms(
    app_namespace: &str,
    public_key_hex: &str,
    at_ms: i64,
) -> Result<(), ContactsError> {
    keep_chat_room_exit_at_ms(app_namespace, public_key_hex, at_ms)?;
    bump_change();
    Ok(())
}

/// The same while the room stays open, in case the app ends without leaving it.
pub(crate) fn keep_chat_room_exit_at_ms(
    app_namespace: &str,
    public_key_hex: &str,
    at_ms: i64,
) -> Result<(), ContactsError> {
    if at_ms <= 0 {
        return Ok(());
    }
    let pk = public_key_hex.trim().to_lowercase();
    if !is_valid_public_key_hex(&pk) {
        return Ok(());
    }
    with_store_unannounced(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let Some(i) = index_of_public_key_hex(list, &pk) else {
            return Ok(((), all));
        };
        let mut c = list[i].clone();
        c.chat_room_exit_at_ms = Some(at_ms);
        list[i] = c;
        Ok(((), all))
    })
}

pub fn chat_room_exit_at_ms(
    app_namespace: &str,
    public_key_hex: &str,
) -> Result<Option<i64>, ContactsError> {
    Ok(find_by_public_key(app_namespace, public_key_hex)?.and_then(|c| c.chat_room_exit_at_ms))
}

/// Whether it is this person's turn to write in the chat with a contact.
pub(crate) fn set_your_turn(
    app_namespace: &str,
    contact_public_key_hex: &str,
    your_turn: bool,
) -> Result<(), ContactsError> {
    let same = find_by_public_key(app_namespace, contact_public_key_hex)?.is_none_or(|c| c.your_turn == your_turn);
    if same {
        return Ok(());
    }
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        if let Some(i) = index_of_public_key_hex(list, contact_public_key_hex) {
            list[i].your_turn = your_turn;
        }
        Ok(((), all))
    })
}

/// Hub preview for the latest line in a DM thread (`contact_public_key_hex` is the **other** party)
/// when nobody has to answer it: it is ours, or it is only shown again.
pub fn record_thread_message_preview(
    app_namespace: &str,
    contact_public_key_hex: &str,
    preview: &str,
    mark_unread: bool,
    message_at_ms: Option<i64>,
) -> Result<(), ContactsError> {
    record_preview(app_namespace, contact_public_key_hex, preview, mark_unread, message_at_ms, false)
}

/// Key, text and time of the newest message of people whose chat shows none yet.
pub(crate) fn restore_previews(app_namespace: &str, previews: &[(&str, String, i64)]) -> Result<(), ContactsError> {
    if previews.is_empty() {
        return Ok(());
    }
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let places = places(list);
        for (key, text, at) in previews {
            let place = Identity::parse(key).ok().and_then(|id| places.get(&id).copied());
            // A message may have come in meanwhile.
            if let Some(c) = place.map(|i| &mut list[i]).filter(|c| c.last_message_at_ms.is_none()) {
                c.last_message_preview = Some(truncate_preview(text));
                c.last_message_at_ms = Some(*at);
            }
        }
        Ok(((), all))
    })
}

/// Change only the words of the preview, not its time or the unread count.
pub(crate) fn replace_preview(
    app_namespace: &str,
    contact_public_key_hex: &str,
    preview: &str,
) -> Result<(), ContactsError> {
    let pk = contact_public_key_hex.trim().to_lowercase();
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        if let Some(i) = index_of_public_key_hex(list, &pk) {
            list[i].last_message_preview = Some(truncate_preview(preview));
        }
        Ok(((), all))
    })
}

/// Contact list preview for a message that this contact sent.
pub fn record_inbound_preview(
    app_namespace: &str,
    contact_public_key_hex: &str,
    preview: &str,
    mark_unread: bool,
    message_at_ms: Option<i64>,
) -> Result<(), ContactsError> {
    record_preview(app_namespace, contact_public_key_hex, preview, mark_unread, message_at_ms, true)
}

/// `contact_public_key_hex` is the **other** party, whoever wrote.
fn record_preview(
    app_namespace: &str,
    contact_public_key_hex: &str,
    preview: &str,
    mark_unread: bool,
    message_at_ms: Option<i64>,
    your_turn: bool,
) -> Result<(), ContactsError> {
    let pk = contact_public_key_hex.trim().to_lowercase();
    if !is_valid_public_key_hex(&pk) {
        return Ok(());
    }
    let at = message_at_ms.unwrap_or_else(now_ms);
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let Some(i) = index_of_public_key_hex(list, &pk) else {
            return Ok(((), all));
        };
        let c = &list[i];
        // Out-of-order apply (poll replay, wire batch) must still bump unread per message.
        if c.last_message_at_ms.is_some_and(|t| at < t) {
            if mark_unread {
                list[i] = SavedContact {
                    unread_count: c.unread_count.saturating_add(1),
                    updated_at_ms: Some(now_ms()),
                    chat_room_exit_at_ms: c.chat_room_exit_at_ms,
                    hide_address: c.hide_address,
                    ..c.clone()
                };
            }
            return Ok(((), all));
        }
        let p = truncate_preview(preview);
        list[i] = SavedContact {
            public_key_hex: c.public_key_hex.clone(),
            display_alias: c.display_alias.clone(),
            availability_status: c.availability_status.clone(),
            last_message_preview: Some(p),
            last_message_at_ms: Some(at),
            // Foreground room clears via `clear_unread`; in-room inbound uses mark_unread false without wiping backlog.
            unread_count: if mark_unread {
                c.unread_count.saturating_add(1)
            } else {
                c.unread_count
            },
            created_at_ms: c.created_at_ms,
            updated_at_ms: Some(now_ms()),
            is_known: c.is_known,
            is_blocked: c.is_blocked,
            chat_room_exit_at_ms: c.chat_room_exit_at_ms,
            hide_address: c.hide_address,
            your_turn,
            muted_until_ms: c.muted_until_ms,
            categories: c.categories.clone(),
            imported: c.imported,
        };
        Ok(((), all))
    })
}

pub fn clear_unread(app_namespace: &str, public_key_hex: &str) -> Result<(), ContactsError> {
    let pk = public_key_hex.trim().to_lowercase();
    if !is_valid_public_key_hex(&pk) {
        return Ok(());
    }
    with_store(app_namespace, |_path, mut all| {
        let list = all.entry(app_namespace.to_string()).or_default();
        let Some(i) = index_of_public_key_hex(list, &pk) else {
            return Ok(((), all));
        };
        let c = list[i].clone();
        list[i] = SavedContact {
            unread_count: 0,
            updated_at_ms: Some(now_ms()),
            ..c
        };
        Ok(((), all))
    })
}

fn truncate_preview(s: &str) -> String {
    let t = s.trim();
    if t.chars().count() <= 120 {
        return t.to_string();
    }
    let mut out: String = t.chars().take(117).collect();
    out.push('…');
    out
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create_keystore_v1_with_algorithm;
    use crate::identity::IdentityAlgorithm;
    use crate::storage::{StorageConfig, create_or_unlock_identity_v1};
    use tempfile::TempDir;

    /// Guest-scanned host identity wire — never the local identity under test.
    const REMOTE_PK: &str = "02f229f167ac2337144dbeba4392a6300c8fe97fb061efdb4f81ec9f29dec76936";

    struct Isolate {
        _lock: std::sync::MutexGuard<'static, ()>,
        dir: TempDir,
    }

    impl Isolate {
        fn new() -> Self {
            let lock = crate::app_paths::test_storage_isolation_lock()
                .lock()
                .unwrap();
            let dir = TempDir::new().unwrap();
            crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
            Self { _lock: lock, dir }
        }

        fn cfg(&self, ns: &str) -> StorageConfig {
            StorageConfig::new(ns).with_override_data_dir(self.dir.path())
        }
    }

    impl Drop for Isolate {
        fn drop(&mut self) {
            crate::app_paths::clear_test_data_directory();
        }
    }

    /// What an earlier version would have on disk: the same roster, unencrypted, and no sealed file.
    fn as_earlier_version(path: &Path) -> String {
        let json = String::from_utf8(encode_rosters(&read_all(path).unwrap()).unwrap()).unwrap();
        let key = local_store::current_key().unwrap();
        fs::remove_file(contacts_document(path).sealed_path(&key)).unwrap();
        json
    }

    #[test]
    fn reading_does_not_wait_for_a_save() {
        let iso = Isolate::new();
        let ns = "test.contacts.busy";
        create_or_unlock_identity_v1(&iso.cfg(ns), "river lamp").unwrap();
        merge_discovered_peer_id(ns, REMOTE_PK, "").unwrap();
        let (_saving, _) = ContactsIoGuard::for_namespace(ns).unwrap();
        let (done, read) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(stored_contacts(ns).unwrap().len()));
        assert_eq!(read.recv_timeout(std::time::Duration::from_secs(5)), Ok(1));
    }

    #[test]
    fn upsert_display_alias_set_and_clear() {
        let iso = Isolate::new();
        let ns = "dev.contacts.alias";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let pk = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";

        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: pk.to_string(),
                display_alias: Some("Alice".to_string()),
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();

        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: pk.to_string(),
                display_alias: Some("Bob".to_string()),
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let c = find_by_public_key(ns, pk).unwrap().unwrap();
        assert_eq!(c.display_alias.as_deref(), Some("Bob"));

        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: pk.to_string(),
                display_alias: Some("".to_string()),
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let c = find_by_public_key(ns, pk).unwrap().unwrap();
        assert_eq!(c.display_alias, None);
    }

    #[test]
    fn set_contact_trust_matches_mixed_case_wire() {
        let iso = Isolate::new();
        let ns = "dev.contacts.trust_case";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let upper = REMOTE_PK.to_ascii_uppercase();
        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: REMOTE_PK.to_string(),
                display_alias: None,
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: false,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let c = set_contact_trust(ns, &upper, Some(true), None).unwrap();
        assert!(c.is_known);
    }

    #[test]
    fn only_a_message_moves_somebody_up() {
        let iso = Isolate::new();
        let ns = "test.contacts.order";
        create_or_unlock_identity_v1(&iso.cfg(ns), "river lamp").unwrap();
        let key = || crate::create_keystore_v1("pw", None).unwrap().1.identity_wire();
        let keys = [key(), key(), key()];
        for (n, key) in keys.iter().enumerate() {
            upsert_contact(
                ns,
                SavedContact { created_at_ms: Some(100 - n as i64), ..contact("x", key) },
            )
            .unwrap();
        }
        let order = || -> Vec<usize> {
            let list = list_contacts(ns).unwrap();
            list.iter().map(|c| keys.iter().position(|k| *k == c.public_key_hex).unwrap()).collect()
        };
        let first = order();
        let last = &keys[first[2]];
        clear_unread(ns, last).unwrap();
        sync_chat_room_exit_at_ms(ns, last, now_ms()).unwrap();
        set_contact_availability_status(ns, last, Some("at home")).unwrap();
        set_contact_muted(ns, last, Some(i64::MAX)).unwrap();
        assert_eq!(order(), first);
        record_inbound_preview(ns, last, "hi", true, Some(now_ms() + 1)).unwrap();
        assert_eq!(order(), [first[2], first[0], first[1]]);
    }

    #[test]
    fn imported_people_stand_below_the_others_until_they_write() {
        let iso = Isolate::new();
        let ns = "test.contacts.imported";
        create_or_unlock_identity_v1(&iso.cfg(ns), "river lamp").unwrap();
        let key = || crate::create_keystore_v1("pw", None).unwrap().1.identity_wire();
        let [chat, by_hand, ada, bo] = [key(), key(), key(), key()];
        for key in [&chat, &by_hand] {
            upsert_contact(ns, SavedContact { created_at_ms: Some(2), ..contact("x", key) }).unwrap();
        }
        record_inbound_preview(ns, &chat, "hi", true, Some(1)).unwrap();
        add_people(ns, vec![contact("Ada", &ada), contact("Bo", &bo)]).unwrap();
        let order = || -> Vec<String> { list_contacts(ns).unwrap().into_iter().map(|c| c.public_key_hex).collect() };
        assert_eq!(order(), [&by_hand, &chat, &ada, &bo].map(String::clone));
        // A new name moves nobody up, a message does.
        upsert_contact(ns, contact("Bo B", &bo)).unwrap();
        assert_eq!(order(), [&by_hand, &chat, &ada, &bo].map(String::clone));
        record_inbound_preview(ns, &bo, "hi", true, Some(now_ms())).unwrap();
        assert_eq!(order(), [&bo, &by_hand, &chat, &ada].map(String::clone));
    }

    #[test]
    fn set_contact_trust_updates_flags() {
        let iso = Isolate::new();
        let ns = "dev.contacts.trust";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();

        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: REMOTE_PK.to_string(),
                display_alias: None,
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: false,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();

        let c = set_contact_trust(ns, REMOTE_PK, Some(true), None).unwrap();
        assert!(c.is_known);
        assert!(!c.is_blocked);

        let c = set_contact_trust(ns, REMOTE_PK, None, Some(true)).unwrap();
        assert!(c.is_blocked);
    }

    #[test]
    fn no_upsert_lifts_a_block() {
        let iso = Isolate::new();
        let ns = "dev.contacts.block_merge";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();

        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: REMOTE_PK.to_string(),
                display_alias: None,
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: false,
                is_blocked: true,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let blocked = find_by_public_key(ns, REMOTE_PK).unwrap().unwrap();
        assert!(blocked.is_blocked);

        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: REMOTE_PK.to_string(),
                display_alias: Some("Re-added".to_string()),
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let added = find_by_public_key(ns, REMOTE_PK).unwrap().unwrap();
        assert!(added.is_known);
        assert!(added.is_blocked);

        set_contact_trust(ns, REMOTE_PK, None, Some(true)).unwrap();
        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: REMOTE_PK.to_string(),
                display_alias: None,
                availability_status: None,
                last_message_preview: Some("hey".to_string()),
                last_message_at_ms: Some(1),
                unread_count: 1,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: false,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let preview = find_by_public_key(ns, REMOTE_PK).unwrap().unwrap();
        assert!(preview.is_blocked);
        assert_eq!(preview.last_message_preview.as_deref(), Some("hey"));
    }

    #[test]
    fn unreadable_contacts_let_nobody_in_unless_the_blocked_are_known() {
        let iso = Isolate::new();
        let ns = "dev.contacts.unreadable";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        const OTHER: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        assert!(!is_shut_out(ns, OTHER));
        for pk in [REMOTE_PK, OTHER] {
            upsert_contact(ns, SavedContact::unknown(pk.into())).unwrap();
        }
        set_contact_trust(ns, REMOTE_PK, None, Some(true)).unwrap();
        assert!(is_blocked(ns, REMOTE_PK) && !is_shut_out(ns, OTHER));

        let path = contacts_v1_path(&cfg).unwrap();
        let sealed = contacts_document(&path).sealed_path(&local_store::current_key().unwrap());
        let good = fs::read(&sealed).unwrap();
        fs::remove_file(&sealed).unwrap();
        fs::create_dir(&sealed).unwrap();
        bump_change();
        assert!(list_contacts(ns).is_err());
        assert!(is_shut_out(ns, REMOTE_PK) && !is_shut_out(ns, OTHER), "last known list");
        forget_read_contacts();
        assert!(!knows_who_is_blocked(ns));
        assert!(is_shut_out(ns, OTHER) && !is_blocked(ns, OTHER), "nobody can tell");
        fs::remove_dir(&sealed).unwrap();
        fs::write(&sealed, good).unwrap();
        assert!(is_shut_out(ns, REMOTE_PK) && !is_shut_out(ns, OTHER), "readable again");
    }

    #[test]
    fn read_rejects_contacts_json_over_size_limit() {
        let iso = Isolate::new();
        let ns = "dev.contacts.huge";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let path = contacts_v1_path(&cfg).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        // Sparse-ish: write a sentinel then seek — keep the test fast.
        {
            use std::io::{Seek, SeekFrom, Write};
            let mut f = fs::File::create(&path).unwrap();
            f.write_all(b"{").unwrap();
            f.seek(SeekFrom::Start(MAX_CONTACTS_JSON_BYTES + 1)).unwrap();
            f.write_all(b"}").unwrap();
        }
        let err = list_contacts(ns).unwrap_err();
        assert!(err.to_string().contains("size limit"));
    }

    #[test]
    fn contacts_store_serializes_parallel_upserts() {
        use std::thread;
        let _iso = Isolate::new();
        let ns = "dev.contacts.parallel";
        let pk = REMOTE_PK.to_string();
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let ns = ns.to_string();
                let pk = pk.clone();
                thread::spawn(move || {
                    upsert_contact(
                        &ns,
                        SavedContact {
                            public_key_hex: pk,
                            display_alias: Some(format!("alias-{i}")),
                            availability_status: None,
                            last_message_preview: None,
                            last_message_at_ms: None,
                            unread_count: 0,
                            created_at_ms: None,
                            updated_at_ms: None,
                            is_known: true,
                            is_blocked: false,
                            chat_room_exit_at_ms: None,
                            hide_address: false,
                            your_turn: false,
                            muted_until_ms: None,
                            categories: Vec::new(),
                            imported: false,
                        },
                    )
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap().unwrap();
        }
        assert_eq!(list_contacts(ns).unwrap().len(), 1);
    }

    #[test]
    fn read_recovers_contacts_tmp_after_interrupted_save() {
        use std::io::Write;
        use std::thread;
        use std::time::Duration;

        let iso = Isolate::new();
        let ns = "dev.contacts.tmp";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: REMOTE_PK.to_string(),
                display_alias: Some("Before".to_string()),
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let path = contacts_v1_path(&cfg).unwrap();
        let tmp_path = path.with_extension("json.tmp");
        let stale = as_earlier_version(&path);
        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: REMOTE_PK.to_string(),
                display_alias: Some("After".to_string()),
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: Some(99),
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let durable = as_earlier_version(&path);
        fs::write(&path, stale).unwrap();
        thread::sleep(Duration::from_millis(20));
        {
            let mut f = fs::File::create(&tmp_path).unwrap();
            f.write_all(durable.as_bytes()).unwrap();
            f.sync_all().unwrap();
        }
        let row = list_contacts(ns).unwrap().into_iter().next().unwrap();
        assert_eq!(row.display_alias.as_deref(), Some("After"));
        assert!(!tmp_path.exists());
    }

    fn contact(alias: &str, pk: &str) -> SavedContact {
        SavedContact::from_json(&serde_json::json!({
            "public_key_hex": pk,
            "display_alias": alias,
            "last_message_preview": "see you at the shop",
            "is_known": true,
        }))
        .unwrap()
    }

    #[test]
    fn unencrypted_contacts_are_taken_in_and_removed() {
        let iso = Isolate::new();
        let ns = "dev.contacts.move";
        let path = contacts_v1_path(&iso.cfg(ns)).unwrap();
        let _ = list_contacts(ns).unwrap();
        upsert_contact(ns, contact("Amina", REMOTE_PK)).unwrap();
        fs::write(&path, as_earlier_version(&path)).unwrap();

        let row = list_contacts(ns).unwrap().into_iter().next().unwrap();
        assert_eq!(row.display_alias.as_deref(), Some("Amina"));
        assert_eq!(row.last_message_preview.as_deref(), Some("see you at the shop"));
        assert!(!path.exists());
        for entry in fs::read_dir(path.parent().unwrap()).unwrap().flatten() {
            let raw = fs::read(entry.path()).unwrap();
            assert!(!raw.windows(5).any(|w| w == b"Amina" || w == b"shop\""), "{entry:?}");
        }
    }

    #[test]
    fn crash_before_plain_contacts_are_removed_changes_nothing() {
        let iso = Isolate::new();
        let ns = "dev.contacts.crash";
        let path = contacts_v1_path(&iso.cfg(ns)).unwrap();
        upsert_contact(ns, contact("Amina", REMOTE_PK)).unwrap();
        let plain = as_earlier_version(&path);
        fs::write(&path, &plain).unwrap();
        let _ = list_contacts(ns).unwrap();
        // The encrypted file is complete, and the old one is still there.
        fs::write(&path, &plain).unwrap();
        assert_eq!(list_contacts(ns).unwrap().len(), 1);
        assert!(!path.exists());
    }

    #[test]
    fn load_dedupes_duplicate_public_keys_keeps_newer_row() {
        let iso = Isolate::new();
        let ns = "dev.contacts.dedupe";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let path = contacts_v1_path(&cfg).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(
            &path,
            format!(
                r#"{{
              "{ns}": [
                {{
                  "public_key_hex": "{REMOTE_PK}",
                  "display_alias": "Old",
                  "updated_at_ms": 1,
                  "is_known": true,
                  "is_blocked": false,
                  "unread_count": 0
                }},
                {{
                  "public_key_hex": "{REMOTE_PK}",
                  "display_alias": "New",
                  "updated_at_ms": 99,
                  "is_known": true,
                  "is_blocked": false,
                  "unread_count": 0
                }}
              ]
            }}"#
            ),
        )
        .unwrap();
        let rows = list_contacts(ns).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].display_alias.as_deref(), Some("New"));
    }

    #[test]
    fn read_recovers_contacts_json_after_suffix_garbage() {
        let iso = Isolate::new();
        let ns = "dev.contacts.corrupt";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: REMOTE_PK.to_string(),
                display_alias: Some("Safe".to_string()),
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
        let path = contacts_v1_path(&cfg).unwrap();
        let good = as_earlier_version(&path);
        fs::write(&path, format!("{good}<<<<suffix>>>>")).unwrap();
        let row = list_contacts(ns).unwrap().into_iter().next().unwrap();
        assert_eq!(row.display_alias.as_deref(), Some("Safe"));
    }

    #[test]
    fn from_json_sanitizes_alias_and_truncates_preview() {
        let raw = serde_json::json!({
            "public_key_hex": REMOTE_PK,
            "display_alias": format!("  {}\n ", "A".repeat(80)),
            "last_message_preview": "x".repeat(200),
        });
        let c = SavedContact::from_json(&raw).unwrap();
        let alias = c.display_alias.unwrap();
        assert!(alias.chars().count() <= 64);
        assert!(!alias.contains('\n'));
        assert!(c.last_message_preview.as_ref().unwrap().chars().count() <= 120);
    }

    #[test]
    fn upsert_and_find_ed25519_prefixed_identity() {
        let iso = Isolate::new();
        let ns = "dev.contacts.ed25519";
        let cfg = iso.cfg(ns);
        let _id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        let (_remote_ks, remote) =
            create_keystore_v1_with_algorithm("pw2", IdentityAlgorithm::Ed25519, None).unwrap();
        let wire = remote.identity_wire();

        upsert_contact(
            ns,
            SavedContact {
                public_key_hex: wire.clone(),
                display_alias: Some("Ed peer".to_string()),
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: true,
                is_blocked: false,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();

        let found = find_by_public_key(ns, &wire).unwrap().unwrap();
        assert_eq!(found.public_key_hex, wire);
        assert_eq!(found.display_alias.as_deref(), Some("Ed peer"));
    }
}
