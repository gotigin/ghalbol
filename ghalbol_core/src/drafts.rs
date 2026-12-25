//! Text written and not sent yet, by chat: encrypted on this device, never in a copy or on a server.

use std::collections::HashMap;

use crate::StorageConfig;
use crate::app_paths::ui_data_dir;
use crate::local_store::{self, Document};

/// Many long texts; nobody reads more back.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

fn with_document<T>(
    cfg: &StorageConfig,
    work: impl FnOnce(&Document) -> std::io::Result<T>,
) -> Result<T, String> {
    let dir = ui_data_dir(cfg).map_err(|e| e.to_string())?;
    let plain = dir.join("drafts.json");
    work(&Document { plain: &plain, label: "drafts", max_bytes: MAX_BYTES }).map_err(|e| e.to_string())
}

pub(crate) fn load(cfg: &StorageConfig) -> Result<HashMap<String, String>, String> {
    let json = with_document(cfg, |doc| doc.read(&local_store::current_key()?))?;
    json.map_or_else(|| Ok(HashMap::new()), |json| serde_json::from_slice(&json).map_err(|e| e.to_string()))
}

pub(crate) fn save(cfg: &StorageConfig, drafts: &HashMap<String, String>) -> Result<(), String> {
    with_document(cfg, |doc| {
        let key = local_store::current_key()?;
        if drafts.is_empty() {
            return local_store::remove_if_exists(&doc.sealed_path(&key));
        }
        doc.write(&key, &serde_json::to_vec(drafts)?)
    })
}
