//! Update from the Flutter app, which Google Play has up to version code 9.
//!
//! It kept everything in `app_flutter/`, beside the `files/` folder of this version. A mistake here
//! costs people their account, so the old data is copied and compared, never moved, and deleted
//! only after someone has signed in with the copy and their contacts and messages are in it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::app_paths::{CONTACTS_FILE, LEGACY_UI_DATA_DIR_NAME, TRANSCRIPT_FILE};
use crate::flow_log;
use crate::keystore_v1::KeystoreV1;
use crate::storage::StorageConfig;

const OLD_DATA_DIR: &str = "app_flutter";
/// Copies wait here until all of them are checked.
#[cfg(any(target_os = "android", test))]
const COPY_DIR: &str = "app_flutter_copy";
const KEYSTORE: &str = "keystore_v1.json";
const PREFERENCES: &str = "preferences_v1.json";

fn old_data_dir(files_dir: &Path) -> Option<PathBuf> {
    Some(files_dir.parent()?.join(OLD_DATA_DIR))
}

/// Bring the identity, settings, contacts and chats of the Flutter app into `files_dir`, so that
/// the update opens the same account. Does nothing once `files_dir` has an identity.
///
/// The keystore goes last: if this is cut off, the next start does it again.
#[cfg(any(target_os = "android", test))]
pub(crate) fn copy_old_data(files_dir: &Path) -> io::Result<()> {
    let Some(old) = old_data_dir(files_dir) else {
        return Ok(());
    };
    if files_dir.join(KEYSTORE).exists() || !old.join(KEYSTORE).is_file() {
        return Ok(());
    }
    let copy = files_dir.join(COPY_DIR);
    if copy.exists() {
        fs::remove_dir_all(&copy)?;
    }
    fs::create_dir_all(&copy)?;
    let names = [LEGACY_UI_DATA_DIR_NAME, PREFERENCES, KEYSTORE];
    for name in names {
        copy_checked(&old.join(name), &copy.join(name))?;
    }
    for name in names {
        let (from, to) = (copy.join(name), files_dir.join(name));
        // The folder is there already when an earlier start was cut off after putting it in place.
        // Settings can be there too: the language is saved before there is an identity.
        if from.is_file() || (from.is_dir() && fs::symlink_metadata(&to).is_err()) {
            fs::rename(from, to)?;
        }
    }
    flow_log::info("app", "copied the data of the earlier version");
    fs::remove_dir_all(&copy)
}

/// Copy a file or a folder, and read each copy back. A name that does not exist is skipped.
#[cfg(any(target_os = "android", test))]
fn copy_checked(from: &Path, to: &Path) -> io::Result<()> {
    if from.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_checked(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if from.is_file() {
        fs::copy(from, to)?;
        fs::File::open(to)?.sync_all()?;
        if !same_content(from, to)? {
            return Err(io::Error::other(format!("copy of {} differs", from.display())));
        }
    }
    Ok(())
}

#[cfg(any(target_os = "android", test))]
fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    use std::io::{BufRead, BufReader};
    let (mut a, mut b) = (BufReader::new(fs::File::open(a)?), BufReader::new(fs::File::open(b)?));
    loop {
        let (x, y) = (a.fill_buf()?, b.fill_buf()?);
        let n = x.len().min(y.len());
        if n == 0 {
            return Ok(x.is_empty() && y.is_empty());
        }
        if x[..n] != y[..n] {
            return Ok(false);
        }
        a.consume(n);
        b.consume(n);
    }
}

/// Delete the old data, which is not encrypted, now that someone has signed in and their contacts
/// and messages were read into the encrypted stores.
pub(crate) fn remove_old_data(app_namespace: &str, cfg: &StorageConfig) {
    let Some(old) = old_dir_with_identity(cfg) else {
        return;
    };
    match is_taken_over(app_namespace, cfg, &old) {
        Ok(true) => {
            if let Err(e) = delete(&old) {
                flow_log::warn("Storage", format!("data of the earlier version not deleted: {e}"));
            }
        }
        Ok(false) => flow_log::warn("Storage", "data of the earlier version kept: not all of it is here"),
        Err(e) => flow_log::warn("Storage", format!("data of the earlier version kept: {e}")),
    }
}

/// The person deleted their identity: the old copy of it goes too.
pub(crate) fn delete_old_identity(cfg: &StorageConfig) -> io::Result<()> {
    old_dir_with_identity(cfg).map_or(Ok(()), |old| fs::remove_file(old.join(KEYSTORE)))
}

fn old_dir_with_identity(cfg: &StorageConfig) -> Option<PathBuf> {
    let old = old_data_dir(&crate::storage::namespace_data_dir(cfg).ok()?)?;
    old.join(KEYSTORE).is_file().then_some(old)
}

fn is_taken_over(app_namespace: &str, cfg: &StorageConfig, old: &Path) -> Result<bool, String> {
    let keystore = |path: &Path| -> Result<KeystoreV1, String> {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        KeystoreV1::from_json_str(&text).map_err(|e| e.to_string())
    };
    let now = crate::storage::keystore_v1_path(cfg).map_err(|e| e.to_string())?;
    if keystore(&now)?.identity_public_key != keystore(&old.join(KEYSTORE))?.identity_public_key {
        return Ok(false);
    }
    let stores = old.join(LEGACY_UI_DATA_DIR_NAME);
    let (contacts, chats) = (stores.join(CONTACTS_FILE), stores.join(TRANSCRIPT_FILE));
    Ok((!contacts.exists()
        || crate::contacts_v1::has_all_of(app_namespace, &contacts).map_err(|e| e.to_string())?)
        && (!chats.exists()
            || crate::dm_transcript_store::has_all_of(app_namespace, &chats)
                .map_err(|e| e.to_string())?))
}

/// The keystore goes last, because it is what tells the next start that something is left.
fn delete(old: &Path) -> io::Result<()> {
    let stores = old.join(LEGACY_UI_DATA_DIR_NAME);
    if stores.exists() {
        fs::remove_dir_all(stores)?;
    }
    for name in [PREFERENCES, KEYSTORE] {
        if old.join(name).exists() {
            fs::remove_file(old.join(name))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// An old data folder with made-up content, and today's empty `files/`.
    fn old_install(td: &TempDir) -> (PathBuf, PathBuf) {
        let (old, files) = (td.path().join(OLD_DATA_DIR), td.path().join("files"));
        fs::create_dir_all(old.join("ghal_bol/voice")).unwrap();
        fs::create_dir_all(&files).unwrap();
        fs::write(old.join(KEYSTORE), "old key").unwrap();
        fs::write(old.join(PREFERENCES), "old settings").unwrap();
        fs::write(old.join("ghal_bol/contacts_v1.json"), "[]").unwrap();
        fs::write(old.join("ghal_bol/voice/a.opus"), vec![7; 100_000]).unwrap();
        (old, files)
    }

    fn text(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn copies_everything_and_leaves_the_old_data_alone() {
        let td = TempDir::new().unwrap();
        let (old, files) = old_install(&td);
        fs::write(files.join(PREFERENCES), "new, before any identity").unwrap();
        copy_old_data(&files).unwrap();
        assert_eq!(text(files.join(KEYSTORE)), "old key");
        assert_eq!(text(files.join(PREFERENCES)), "old settings");
        assert_eq!(text(files.join("ghal_bol/contacts_v1.json")), "[]");
        assert!(same_content(&old.join("ghal_bol/voice/a.opus"), &files.join("ghal_bol/voice/a.opus")).unwrap());
        assert_eq!(text(old.join(KEYSTORE)), "old key");
        assert_eq!(text(old.join("ghal_bol/contacts_v1.json")), "[]");
        assert!(!files.join(COPY_DIR).exists());
    }

    #[test]
    fn a_cut_off_copy_is_done_again() {
        let td = TempDir::new().unwrap();
        let (_old, files) = old_install(&td);
        fs::create_dir_all(files.join(COPY_DIR)).unwrap();
        fs::write(files.join(COPY_DIR).join(KEYSTORE), "old k").unwrap();
        copy_old_data(&files).unwrap();
        assert_eq!(text(files.join(KEYSTORE)), "old key");
        // The folder was in place, the keystore was not.
        fs::remove_file(files.join(KEYSTORE)).unwrap();
        copy_old_data(&files).unwrap();
        assert_eq!(text(files.join(KEYSTORE)), "old key");
        assert!(files.join("ghal_bol/contacts_v1.json").is_file());
    }

    #[test]
    fn an_identity_of_this_version_is_never_replaced() {
        let td = TempDir::new().unwrap();
        let (old, files) = old_install(&td);
        fs::write(files.join(KEYSTORE), "new key").unwrap();
        copy_old_data(&files).unwrap();
        assert_eq!(text(files.join(KEYSTORE)), "new key");
        assert_eq!(text(old.join(KEYSTORE)), "old key");
    }

    #[test]
    fn a_changed_byte_is_noticed() {
        let td = TempDir::new().unwrap();
        let (a, b) = (td.path().join("a"), td.path().join("b"));
        let mut bytes = vec![1u8; 20_000];
        fs::write(&a, &bytes).unwrap();
        fs::write(&b, &bytes[..19_999]).unwrap();
        assert!(!same_content(&a, &b).unwrap());
        bytes[19_999] = 2;
        fs::write(&b, &bytes).unwrap();
        assert!(!same_content(&a, &b).unwrap());
    }

    const NS: &str = "com.ghalbol";
    const ASHA: &str = "03d3856e6be336307e9a45268449d10d8c44ff2aa90649121e87a438f21f94eb19";
    const ASHA_PEER_ID: &str = "16Uiu2HAmStgP7zB4HL4J35vRsR2ud8x52BsBCWNgpKe29mVDirCG";
    const OLD_PUBLIC_KEY: &str = "03396ea65e66139ea735265727e81b394e4a97edfd1bd820338229d724a666ce9f";

    /// An app data directory holding what the last Flutter version wrote, after the first start.
    struct Updated {
        _lock: std::sync::MutexGuard<'static, ()>,
        _td: TempDir,
        old: PathBuf,
        files: PathBuf,
    }

    impl Updated {
        fn new(edit: impl FnOnce(&Path)) -> Self {
            let lock = crate::app_paths::test_storage_isolation_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let td = TempDir::new().unwrap();
            let (old, files) = (td.path().join(OLD_DATA_DIR), td.path().join("files"));
            let written = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/flutter_1.0.1");
            copy_checked(&written, &old).unwrap();
            edit(&old);
            copy_old_data(&files).unwrap();
            crate::app_paths::configure_android_data_directory(files.to_str().unwrap());
            Self { _lock: lock, _td: td, old, files }
        }

        fn rows(&self, conversation: &str) -> Vec<crate::dm_transcript_store::StoredChatLine> {
            crate::dm_transcript_store::load_merged(NS, &[conversation.to_string()], None).unwrap()
        }
    }

    impl Drop for Updated {
        fn drop(&mut self) {
            crate::host::lock();
            crate::app_paths::clear_test_data_directory();
        }
    }

    #[test]
    fn account_contacts_and_chats_of_the_real_flutter_version_are_there_after_the_update() {
        let app = Updated::new(|_| {});
        assert!(crate::host::keystore_exists(NS), "looks like a first start");
        assert!(crate::host::unlock(NS, "wrong lamp").is_err());
        assert!(app.old.join("ghal_bol/contacts_v1.json").is_file(), "deleted before the sign-in");

        let session = crate::host::unlock(NS, "river lamp").unwrap();
        assert_eq!(session.public_key_hex, OLD_PUBLIC_KEY);
        assert_eq!(crate::host::local_display_name(NS), "Mira नदी");
        let roster = crate::host::list_roster(NS).unwrap();
        assert_eq!(roster.len(), 2);
        let asha = roster.iter().find(|r| r.public_key_hex == ASHA).unwrap();
        assert_eq!(asha.title, "Asha");
        assert!(!asha.is_blocked);
        assert!(roster.iter().any(|r| r.is_blocked));
        let texts: Vec<_> = app.rows(ASHA).into_iter().map(|r| r.text).collect();
        assert_eq!(
            texts,
            ["Hello Asha 👋 नमस्ते", "Hi! See you at the river.", "On my way\nसाथ में चाय ☕"]
        );

        // Nothing readable without the password is left.
        assert!(!app.old.join(KEYSTORE).exists());
        assert!(!app.old.join(LEGACY_UI_DATA_DIR_NAME).exists());
        assert!(!app.files.join("ghalbol/contacts_v1.json").exists());
        assert!(!app.files.join("ghalbol/chat_transcript_v1.json").exists());

        // The next start changes nothing.
        crate::host::lock();
        copy_old_data(&app.files).unwrap();
        crate::host::unlock(NS, "river lamp").unwrap();
        assert_eq!(app.rows(ASHA).len(), 3);
    }

    /// Data that even older versions left: contacts and chats under a peer id, no `is_known`.
    #[test]
    fn contacts_and_chats_saved_under_a_peer_id_are_there_after_the_update() {
        let app = Updated::new(|old| {
            let stores = old.join(LEGACY_UI_DATA_DIR_NAME);
            let contacts = serde_json::json!({ NS: [{
                "libp2p_peer_id": ASHA_PEER_ID, "display_alias": "Asha",
            }]});
            fs::write(stores.join(CONTACTS_FILE), contacts.to_string()).unwrap();
            let chats = text(stores.join(TRANSCRIPT_FILE)).replace(ASHA, ASHA_PEER_ID);
            fs::write(stores.join(TRANSCRIPT_FILE), chats).unwrap();
        });
        crate::host::unlock(NS, "river lamp").unwrap();
        let roster = crate::host::list_roster(NS).unwrap();
        assert_eq!(roster.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Asha"]);
        assert_eq!(app.rows(ASHA).len(), 3);
        assert!(!app.old.join(KEYSTORE).exists());
    }

    #[test]
    fn unreadable_chats_are_kept() {
        let app = Updated::new(|old| {
            fs::write(old.join("ghal_bol/chat_transcript_v1.json"), "{ cut off").unwrap();
        });
        crate::host::unlock(NS, "river lamp").unwrap();
        assert_eq!(crate::host::list_roster(NS).unwrap().len(), 2);
        assert_eq!(text(app.old.join("ghal_bol/chat_transcript_v1.json")), "{ cut off");
        assert!(app.old.join(KEYSTORE).is_file());
    }

    #[test]
    fn a_deleted_identity_does_not_come_back() {
        let app = Updated::new(|old| {
            fs::write(old.join("ghal_bol/contacts_v1.json"), "{ cut off").unwrap();
        });
        crate::host::delete_identity(NS, "river lamp").unwrap();
        copy_old_data(&app.files).unwrap();
        assert!(!crate::host::keystore_exists(NS));
    }
}
