//! Moves what earlier versions saved unencrypted into encrypted storage, right after unlock.
//!
//! Contacts, transcript and preferences are small and are done before anything uses them. Photos,
//! files and voice notes follow on their own thread; until one is moved it is read where it is.
//! Every step can be repeated, so a crash or log out in the middle is finished on the next unlock.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::app_paths;
use crate::flow_log;
use crate::local_media;
use crate::local_store::{self, StoreKey};
use crate::storage::StorageConfig;

pub(crate) fn after_unlock(app_namespace: &str) {
    let key = match local_store::current_key() {
        Ok(k) => k,
        Err(e) => return flow_log::warn("Storage", format!("no storage key: {e}")),
    };
    let cfg = app_paths::storage_config_for_namespace(app_namespace);
    local_media::remove_open_copies_in(&cfg);
    seal_documents(app_namespace, &cfg);
    crate::flutter_upgrade::remove_old_data(app_namespace, &cfg);
    let spawned = std::thread::Builder::new()
        .name("seal-media".into())
        .spawn(move || seal_media(&cfg, &key));
    if let Err(e) = spawned {
        flow_log::warn("Storage", format!("media not encrypted yet: {e}"));
    }
}

/// Reading a store takes its unencrypted file in and removes it.
fn seal_documents(app_namespace: &str, cfg: &StorageConfig) {
    let report = |what: &str, result: Result<(), String>| {
        if let Err(e) = result {
            flow_log::warn("Storage", format!("{what} not encrypted yet: {e}"));
        }
    };
    report(
        "contacts",
        crate::contacts_v1::list_contacts(app_namespace)
            .map(|_| ())
            .map_err(|e| e.to_string()),
    );
    report(
        "transcript",
        crate::dm_transcript_store::load_merged(app_namespace, &[], None)
            .map(|_| ())
            .map_err(|e| e.to_string()),
    );
    let own_public_key = crate::session_runtime::unlocked_identity_clone()
        .ok()
        .map(|identity| identity.public_key_hex());
    report(
        "preferences",
        crate::preferences_v1::seal_private_preferences(cfg, own_public_key.as_deref())
            .map_err(|e| e.to_string()),
    );
    let Some(old) = app_paths::abandoned_ui_data_dir(cfg) else {
        return;
    };
    let contacts = old.join(app_paths::CONTACTS_FILE);
    if contacts.exists() {
        report(
            "old contacts",
            crate::contacts_v1::absorb_plain_contacts(app_namespace, &contacts)
                .map_err(|e| e.to_string()),
        );
    }
    let transcript = old.join(app_paths::TRANSCRIPT_FILE);
    if transcript.exists() {
        report(
            "old transcript",
            crate::dm_transcript_store::absorb_plain_transcript(app_namespace, &transcript)
                .map_err(|e| e.to_string()),
        );
    }
}

fn seal_media(cfg: &StorageConfig, key: &StoreKey) {
    // A second unlock while the first one's files are still moving waits, then finds none left.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(root) = app_paths::ui_data_dir(cfg) else {
        return;
    };
    let (mut moved, mut failed) = (0usize, 0usize);
    for root in [Some(root), app_paths::abandoned_ui_data_dir(cfg)]
        .into_iter()
        .flatten()
    {
        for dir in ["voice", "attach/downloads", "attach/outgoing"] {
            let dir = root.join(dir);
            for file in files_under(&dir) {
                // Playback copy of the .opus next to it, which is all the app plays.
                let result = if is_playback_copy(&file) {
                    fs::remove_file(&file).map_err(|e| e.to_string())
                } else {
                    local_media::seal_plain_file(cfg, key, &file)
                };
                match result {
                    Ok(()) => moved += 1,
                    Err(e) => {
                        failed += 1;
                        flow_log::warn("Storage", format!("a media file is not encrypted yet: {e}"));
                    }
                }
            }
            remove_empty_dirs(&dir);
        }
    }
    if moved + failed > 0 {
        flow_log::info("Storage", format!("media encrypted: {moved}, failed: {failed}"));
    }
}

fn is_playback_copy(file: &Path) -> bool {
    file.extension().is_some_and(|e| e == "wav")
        && file.parent().and_then(Path::file_name).is_some_and(|d| d == "voice")
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        // `file_type` does not follow links: only the app's own files are moved.
        match entry.file_type() {
            Ok(t) if t.is_dir() => out.extend(files_under(&entry.path())),
            Ok(t) if t.is_file() => out.push(entry.path()),
            _ => {}
        }
    }
    out
}

/// `remove_dir` refuses a folder that still has files, so nothing can be lost here.
fn remove_empty_dirs(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            remove_empty_dirs(&entry.path());
        }
    }
    let _ = fs::remove_dir(dir);
}
