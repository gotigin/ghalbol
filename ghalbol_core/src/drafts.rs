//! Text written and not sent yet, by chat: encrypted on this device, never in a copy or on a server.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::StorageConfig;
use crate::app_paths::ui_data_dir;
use crate::local_store::{self, Document, StoreKey};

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

/// One save at a time.
static SAVING: Mutex<()> = Mutex::new(());
/// The newest state that [`save_soon`] has not written yet.
static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);

struct Waiting {
    cfg: StorageConfig,
    /// The account they belong to: another one may be open by the time they are written.
    key: StoreKey,
    drafts: HashMap<String, String>,
}

/// Written when this returns.
pub(crate) fn save(cfg: &StorageConfig, drafts: &HashMap<String, String>) -> Result<(), String> {
    let _saving = lock(&SAVING);
    *lock(&WAITING) = None;
    write(cfg, &local_store::current_key().map_err(|e| e.to_string())?, drafts)
}

/// Written in the background: on a busy disk that takes seconds, and the window must not wait.
pub(crate) fn save_soon(cfg: &StorageConfig, drafts: HashMap<String, String>) -> Result<(), String> {
    let key = local_store::current_key().map_err(|e| e.to_string())?;
    let first = lock(&WAITING).replace(Waiting { cfg: cfg.clone(), key, drafts }).is_none();
    if first {
        std::thread::Builder::new()
            .name("ghalbol-drafts".into())
            .spawn(write_waiting)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn write_waiting() {
    let _saving = lock(&SAVING);
    let Some(next) = lock(&WAITING).take() else {
        return;
    };
    if let Err(e) = write(&next.cfg, &next.key, &next.drafts) {
        crate::flow_log::warn("Storage", format!("drafts: {e}"));
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn write(cfg: &StorageConfig, key: &StoreKey, drafts: &HashMap<String, String>) -> Result<(), String> {
    with_document(cfg, |doc| {
        if drafts.is_empty() {
            return local_store::remove_if_exists(&doc.sealed_path(key));
        }
        doc.write(key, &serde_json::to_vec(drafts)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_direct_save_wins_over_one_that_waits() {
        let dir = tempfile::TempDir::new().unwrap();
        let cfg = StorageConfig::new("test.drafts").with_override_data_dir(dir.path());
        let of = |text: &str| HashMap::from([("02ab".to_string(), text.to_string())]);
        let busy = lock(&SAVING);
        save_soon(&cfg, of("see")).unwrap();
        save_soon(&cfg, of("see you")).unwrap();
        // The disk is busy, and this has come back all the same.
        assert!(load(&cfg).unwrap().is_empty());
        drop(busy);
        while lock(&WAITING).is_some() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(lock(&SAVING));
        assert_eq!(load(&cfg).unwrap(), of("see you"));

        let busy = lock(&SAVING);
        save_soon(&cfg, of("see you at")).unwrap();
        drop(busy);
        save(&cfg, &of("see you at the bridge")).unwrap();
        write_waiting();
        assert_eq!(load(&cfg).unwrap(), of("see you at the bridge"));
    }
}
