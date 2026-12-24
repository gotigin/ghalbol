//! The transfers that are not finished. One sealed document, so they go on after a restart.

use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use super::wire::Key;
use crate::local_store::{self, Document};
use crate::public_key_util::same_contact_pk;
use crate::storage::StorageConfig;

const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    /// Goes on as soon as the two devices reach each other.
    Waiting,
    /// Held by the person at this device.
    Paused,
    /// Held by the other side.
    PausedThere,
    /// Given up by the person at this device.
    Cancelled,
    /// Given up by the other side, or not the file that was offered.
    Gone,
    /// This device could not read or write it. Trying again may help.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// Id of the message that offers the file.
    pub(crate) id: String,
    /// The other person.
    pub(crate) peer: String,
    pub(crate) incoming: bool,
    /// Where the file is, or will be. As in the transcript.
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
    pub(crate) state: State,
}

impl Entry {
    pub(crate) fn key(&self) -> Key {
        Key::of(&self.id)
    }

    pub(crate) fn is_with(&self, peer: &str) -> bool {
        same_contact_pk(&self.peer, peer)
    }
}

fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn with<T>(cfg: &StorageConfig, change: impl FnOnce(&mut Vec<Entry>) -> (bool, T)) -> Result<T, String> {
    let _one_at_a_time = lock();
    let key = local_store::current_key().map_err(|e| e.to_string())?;
    let plain = crate::app_paths::ui_data_dir(cfg).map_err(|e| e.to_string())?.join("file_transfers.json");
    let doc = Document { plain: &plain, label: "file-transfers", max_bytes: MAX_BYTES };
    let mut entries = match doc.read(&key).map_err(|e| e.to_string())? {
        Some(json) => serde_json::from_slice(&json).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    let (changed, out) = change(&mut entries);
    if changed {
        let json = serde_json::to_vec(&entries).map_err(|e| e.to_string())?;
        doc.write(&key, &json).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

pub(crate) fn all(cfg: &StorageConfig) -> Result<Vec<Entry>, String> {
    with(cfg, |entries| (false, entries.clone()))
}

pub(crate) fn get(cfg: &StorageConfig, id: &str) -> Option<Entry> {
    with(cfg, |entries| (false, entries.iter().find(|e| e.id == id).cloned())).ok().flatten()
}

/// Add a transfer. One that is there already stays as it is: the same message may arrive twice.
pub(crate) fn add(cfg: &StorageConfig, entry: Entry) -> Result<(), String> {
    with(cfg, |entries| {
        let new = !entries.iter().any(|e| e.id == entry.id);
        if new {
            entries.push(entry);
        }
        (new, ())
    })
}

/// Returns whether there was such a transfer in another state.
pub(crate) fn set_state(cfg: &StorageConfig, id: &str, state: State) -> Result<bool, String> {
    with(cfg, |entries| {
        let entry = entries.iter_mut().find(|e| e.id == id && e.state != state);
        let changed = entry.map(|e| e.state = state).is_some();
        (changed, changed)
    })
}

pub(crate) fn remove(cfg: &StorageConfig, id: &str) -> Result<(), String> {
    with(cfg, |entries| {
        let before = entries.len();
        entries.retain(|e| e.id != id);
        (entries.len() != before, ())
    })
}
