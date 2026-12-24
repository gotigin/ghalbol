//! Shared on-disk paths for app data under the same namespace root as the keystore.
//!
//! Linux: `~/.local/share/com.ghalbol.debug/ghalbol/` (debug) or `…/com.ghalbol/ghalbol/`.
//! Android: `{app_makepad}/{namespace}/ghalbol/` (debug) or `{app_makepad}/ghalbol/` (release).
//!
//! Builds before the `ghal_bol` → `ghalbol` rename used a `ghal_bol/` folder. [`ui_data_dir`]
//! moves it once so existing contacts, transcripts, voice notes, and attachments stay visible.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::storage::{KeystoreStorageError, StorageConfig, namespace_data_dir};

fn android_data_dir_mx() -> &'static Mutex<Option<PathBuf>> {
    static D: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(None))
}

/// Point keystore and chat stores at an Android files directory (or a test temp dir).
#[cfg(any(target_os = "android", test))]
pub(crate) fn configure_android_data_directory(path: &str) {
    if let Ok(mut g) = android_data_dir_mx().lock() {
        *g = Some(PathBuf::from(path));
    }
}

/// Folder, beside today's, in which the Flutter versions on Google Play (up to version code 9) kept
/// everything.
#[cfg(any(target_os = "android", test))]
const FLUTTER_DATA_DIR_NAME: &str = "app_flutter";

/// Bring the identity, settings, contacts and chats of a Flutter version into `files_dir`, so that
/// the update opens the same account. Does nothing once this version has an identity of its own.
///
/// The keystore goes last: if the move is cut off, the next start goes on with it.
#[cfg(any(target_os = "android", test))]
pub(crate) fn adopt_flutter_data(files_dir: &Path) -> io::Result<()> {
    const KEYSTORE: &str = "keystore_v1.json";
    let Some(old) = files_dir.parent().map(|p| p.join(FLUTTER_DATA_DIR_NAME)) else {
        return Ok(());
    };
    if files_dir.join(KEYSTORE).exists() || !old.join(KEYSTORE).is_file() {
        return Ok(());
    }
    fs::create_dir_all(files_dir)?;
    for name in [LEGACY_UI_DATA_DIR_NAME, "preferences_v1.json", KEYSTORE] {
        let (from, to) = (old.join(name), files_dir.join(name));
        if !from.exists() {
            continue;
        }
        // Today's version writes settings, such as the language, before there is an identity.
        if to.is_file() {
            fs::remove_file(&to)?;
        }
        fs::rename(from, to)?;
    }
    Ok(())
}

/// Drop the test/Android override so later tests use the normal data directory.
#[cfg(test)]
pub(crate) fn clear_test_data_directory() {
    if let Ok(mut g) = android_data_dir_mx().lock() {
        *g = None;
    }
}

/// Serialize tests that mutate the process-global data root.
#[cfg(test)]
pub(crate) fn test_storage_isolation_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

pub(crate) fn resolved_storage_config(ns: &str) -> StorageConfig {
    let mut cfg = StorageConfig::new(ns.to_owned());
    if let Ok(g) = android_data_dir_mx().lock() {
        if let Some(dir) = g.as_ref() {
            cfg = cfg.with_override_data_dir(dir.clone());
        }
    }
    cfg
}

const UI_DATA_DIR_NAME: &str = "ghalbol";
/// Store folder name written before the `ghal_bol` → `ghalbol` rename.
const LEGACY_UI_DATA_DIR_NAME: &str = "ghal_bol";
/// Unencrypted stores of earlier versions. The names still identify each store and its lock file.
pub(crate) const CONTACTS_FILE: &str = "contacts_v1.json";
pub(crate) const TRANSCRIPT_FILE: &str = "chat_transcript_v1.json";
const UI_STORE_FILES: [&str; 2] = [CONTACTS_FILE, TRANSCRIPT_FILE];

/// `{namespace_data_dir}/ghalbol/` — contacts, transcript (user-owned; no transport cache).
pub fn ui_data_dir(cfg: &StorageConfig) -> Result<PathBuf, KeystoreStorageError> {
    let ns_dir = namespace_data_dir(cfg)?;
    Ok(adopt_legacy_ui_data_dir(&ns_dir, ns_dir.join(UI_DATA_DIR_NAME)))
}

fn has_ui_stores(dir: &Path) -> bool {
    UI_STORE_FILES.iter().any(|f| dir.join(f).exists())
        || fs::read_dir(dir).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|e| Path::new(&e.file_name()).extension().is_some_and(|x| x == "sealed"))
        })
}

/// A pre-rename folder that still holds files because `ghalbol/` already had its own stores.
pub(crate) fn abandoned_ui_data_dir(cfg: &StorageConfig) -> Option<PathBuf> {
    let dir = namespace_data_dir(cfg).ok()?.join(LEGACY_UI_DATA_DIR_NAME);
    (fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) && ui_data_dir(cfg).ok()? != dir)
        .then_some(dir)
}

/// Where inside the app's own store `path` points: `voice/…` or `attach/…`, with `/` separators.
/// Works on the text of the path, because the file itself is kept under another name
/// (`local_media`). `None` for a file elsewhere, such as one the person picked on a computer.
pub(crate) fn store_relative_name(cfg: &StorageConfig, path: &str) -> Option<String> {
    let path = Path::new(path.trim());
    let ns_dir = namespace_data_dir(cfg).ok()?;
    let canonical = ns_dir.canonicalize().ok();
    let rel = [Some(ns_dir), canonical]
        .into_iter()
        .flatten()
        .flat_map(|d| [d.join(UI_DATA_DIR_NAME), d.join(LEGACY_UI_DATA_DIR_NAME)])
        .find_map(|root| path.strip_prefix(root).ok())?;
    let mut parts = Vec::new();
    for c in rel.components() {
        let Component::Normal(part) = c else {
            return None;
        };
        parts.push(part.to_str()?);
    }
    (parts.len() >= 2 && matches!(parts[0], "voice" | "attach")).then(|| parts.join("/"))
}

/// Like [`store_relative_name`] for a path saved while the app's data was in another folder: on
/// the device it was moved from, or under another user name. The caller checks that the store
/// holds this file, because a file from elsewhere can have a path that looks the same.
pub(crate) fn moved_store_name(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.trim().split(['/', '\\']).collect();
    let store = parts.iter().rposition(|p| [UI_DATA_DIR_NAME, LEGACY_UI_DATA_DIR_NAME].contains(p))?;
    let rel = &parts[store + 1..];
    let plain = rel.iter().all(|p| !matches!(*p, "" | "." | ".."));
    (rel.len() >= 2 && plain && matches!(rel[0], "voice" | "attach")).then(|| rel.join("/"))
}

/// Move a pre-rename `ghal_bol/` folder into `ghalbol/` the first time stores are resolved.
///
/// A post-rename build may already have created an empty `ghalbol/`; legacy entries are moved
/// into it unless it already holds contacts or a transcript. On Unix a `ghal_bol → ghalbol`
/// symlink is left behind so absolute voice/attachment paths saved in transcript rows still
/// open. Returns the folder to use — the legacy one only when the move failed.
fn adopt_legacy_ui_data_dir(ns_dir: &Path, current: PathBuf) -> PathBuf {
    static MIGRATE: Mutex<()> = Mutex::new(());
    let legacy = ns_dir.join(LEGACY_UI_DATA_DIR_NAME);
    // `symlink_metadata` does not follow links: a migrated `ghal_bol` symlink is not a dir.
    let legacy_is_dir = fs::symlink_metadata(&legacy).is_ok_and(|m| m.is_dir());
    if !legacy_is_dir || has_ui_stores(&current) {
        return current;
    }
    let _guard = MIGRATE.lock().unwrap_or_else(|e| e.into_inner());
    if !fs::symlink_metadata(&legacy).is_ok_and(|m| m.is_dir()) {
        return current;
    }
    let moved = if current.exists() {
        fs::read_dir(&legacy)
            .map(|entries| {
                for entry in entries.flatten() {
                    let target = current.join(entry.file_name());
                    if !target.exists() {
                        let _ = fs::rename(entry.path(), target);
                    }
                }
            })
            .is_ok()
            && fs::remove_dir(&legacy).is_ok()
    } else {
        fs::rename(&legacy, &current).is_ok()
    };
    if !moved {
        return if has_ui_stores(&legacy) { legacy } else { current };
    }
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(UI_DATA_DIR_NAME, &legacy);
    current
}

pub fn contacts_v1_path(cfg: &StorageConfig) -> Result<PathBuf, KeystoreStorageError> {
    let mut p = ui_data_dir(cfg)?;
    p.push(CONTACTS_FILE);
    Ok(p)
}

pub fn chat_transcript_v1_path(cfg: &StorageConfig) -> Result<PathBuf, KeystoreStorageError> {
    let mut p = ui_data_dir(cfg)?;
    p.push(TRANSCRIPT_FILE);
    Ok(p)
}

pub fn storage_config_for_namespace(app_namespace: &str) -> StorageConfig {
    resolved_storage_config(app_namespace)
}

/// Canonicalize a chat attachment / voice file path and ensure it lives under this install's `ghalbol/` store.
///
/// Used when opening or exporting files already referenced by the transcript — not for arbitrary OS picker paths.
pub fn resolve_user_file_path(
    cfg: &StorageConfig,
    path: &str,
) -> Result<PathBuf, KeystoreStorageError> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid file path",
        )));
    }
    let p = Path::new(trimmed);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file path not allowed",
        )));
    }
    let canonical = p.canonicalize().map_err(KeystoreStorageError::Io)?;
    if !canonical.is_file() {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::NotFound,
            "not a file",
        )));
    }
    let root = ui_data_dir(cfg)?;
    let root_canon = if root.exists() {
        root.canonicalize().map_err(KeystoreStorageError::Io)?
    } else {
        root
    };
    if !canonical.starts_with(&root_canon) {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file path outside app storage",
        )));
    }
    Ok(canonical)
}

/// Resolve the installed app namespace when the daemon starts without an unlocked session.
///
/// Order: `GHALBOL_APP_NAMESPACE` (when that keystore exists), then release, then debug.
pub fn detect_keystore_app_namespace() -> Option<String> {
    if let Ok(raw) = std::env::var("GHALBOL_APP_NAMESPACE") {
        let ns = raw.trim();
        if !ns.is_empty() {
            let cfg = StorageConfig::new(ns);
            if crate::keystore_v1_file_exists(&cfg).unwrap_or(false) {
                return Some(ns.to_string());
            }
        }
    }
    for ns in [
        crate::storage::ANDROID_LIBRARY_NAMESPACE,
        "com.ghalbol.debug",
    ] {
        let cfg = StorageConfig::new(ns);
        if crate::keystore_v1_file_exists(&cfg).unwrap_or(false) {
            return Some(ns.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{ANDROID_LIBRARY_NAMESPACE, StorageConfig};
    use tempfile::TempDir;

    /// The app's data directory as the Flutter version left it, and today's `files/`.
    fn flutter_install(td: &TempDir) -> (PathBuf, PathBuf) {
        let (old, files) = (td.path().join("app_flutter"), td.path().join("files"));
        fs::create_dir_all(old.join("ghal_bol/voice")).unwrap();
        fs::create_dir_all(&files).unwrap();
        fs::write(old.join("keystore_v1.json"), "old key").unwrap();
        fs::write(old.join("preferences_v1.json"), "old settings").unwrap();
        fs::write(old.join("ghal_bol/contacts_v1.json"), "[]").unwrap();
        fs::write(old.join("ghal_bol/voice/a.ogg"), "sound").unwrap();
        (old, files)
    }

    #[test]
    fn update_from_the_flutter_version_keeps_account_contacts_and_settings() {
        let td = TempDir::new().unwrap();
        let (old, files) = flutter_install(&td);
        fs::write(files.join("preferences_v1.json"), "new, before any identity").unwrap();
        adopt_flutter_data(&files).unwrap();
        let cfg = StorageConfig::new(ANDROID_LIBRARY_NAMESPACE).with_override_data_dir(&files);
        let read = |p: PathBuf| fs::read_to_string(p).unwrap();
        assert_eq!(read(crate::storage::keystore_v1_path(&cfg).unwrap()), "old key");
        assert_eq!(read(files.join("preferences_v1.json")), "old settings");
        assert_eq!(read(contacts_v1_path(&cfg).unwrap()), "[]");
        assert_eq!(read(files.join("ghalbol/voice/a.ogg")), "sound");
        assert!(!old.join("keystore_v1.json").exists());
        adopt_flutter_data(&files).unwrap();
        assert_eq!(read(files.join("keystore_v1.json")), "old key");
    }

    #[test]
    fn a_cut_off_move_from_the_flutter_version_goes_on() {
        let td = TempDir::new().unwrap();
        let (old, files) = flutter_install(&td);
        fs::rename(old.join("ghal_bol"), files.join("ghal_bol")).unwrap();
        adopt_flutter_data(&files).unwrap();
        assert!(files.join("ghal_bol/contacts_v1.json").is_file());
        assert_eq!(fs::read_to_string(files.join("keystore_v1.json")).unwrap(), "old key");
    }

    #[test]
    fn an_identity_of_this_version_is_never_replaced() {
        let td = TempDir::new().unwrap();
        let (old, files) = flutter_install(&td);
        fs::write(files.join("keystore_v1.json"), "new key").unwrap();
        adopt_flutter_data(&files).unwrap();
        assert_eq!(fs::read_to_string(files.join("keystore_v1.json")).unwrap(), "new key");
        assert!(old.join("keystore_v1.json").is_file());
    }

    /// Android-style override: chat stores live under the same namespace dir as keystore.
    #[test]
    fn ui_data_dir_under_namespace_root_not_package_base() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("com.ghalbol.debug").with_override_data_dir(td.path());
        let contacts = contacts_v1_path(&cfg).unwrap();
        assert_eq!(
            contacts,
            td.path()
                .join("com.ghalbol.debug")
                .join("ghalbol")
                .join("contacts_v1.json")
        );
    }

    #[test]
    fn pre_rename_store_folder_is_adopted() {
        let td = TempDir::new().unwrap();
        let ns_dir = td.path().join("com.ghalbol.debug");
        let legacy = ns_dir.join("ghal_bol");
        fs::create_dir_all(legacy.join("voice")).unwrap();
        fs::write(legacy.join("contacts_v1.json"), "{}").unwrap();
        fs::write(legacy.join("voice").join("m1.opus"), "opus").unwrap();
        let cfg = StorageConfig::new("com.ghalbol.debug").with_override_data_dir(td.path());

        let contacts = contacts_v1_path(&cfg).unwrap();
        assert_eq!(contacts, ns_dir.join("ghalbol").join("contacts_v1.json"));
        assert_eq!(fs::read_to_string(&contacts).unwrap(), "{}");
        // Old absolute voice paths keep resolving through the symlink.
        #[cfg(unix)]
        assert_eq!(
            fs::read_to_string(legacy.join("voice").join("m1.opus")).unwrap(),
            "opus"
        );
        // Second resolve is a no-op.
        assert_eq!(contacts_v1_path(&cfg).unwrap(), contacts);
    }

    #[test]
    fn pre_rename_store_folder_merges_into_empty_new_folder() {
        let td = TempDir::new().unwrap();
        let legacy = td.path().join("ghal_bol");
        let current = td.path().join("ghalbol");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(current.join("attach")).unwrap();
        fs::write(legacy.join("chat_transcript_v1.json"), "[]").unwrap();
        let cfg = StorageConfig::new(ANDROID_LIBRARY_NAMESPACE).with_override_data_dir(td.path());

        let transcript = chat_transcript_v1_path(&cfg).unwrap();
        assert_eq!(transcript, current.join("chat_transcript_v1.json"));
        assert_eq!(fs::read_to_string(&transcript).unwrap(), "[]");
        assert!(current.join("attach").is_dir());
    }

    #[test]
    fn new_store_folder_with_data_is_left_alone() {
        let td = TempDir::new().unwrap();
        let legacy = td.path().join("ghal_bol");
        let current = td.path().join("ghalbol");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&current).unwrap();
        fs::write(legacy.join("contacts_v1.json"), "old").unwrap();
        fs::write(current.join("contacts_v1.json"), "new").unwrap();
        let cfg = StorageConfig::new(ANDROID_LIBRARY_NAMESPACE).with_override_data_dir(td.path());

        let contacts = contacts_v1_path(&cfg).unwrap();
        assert_eq!(fs::read_to_string(&contacts).unwrap(), "new");
        assert_eq!(fs::read_to_string(legacy.join("contacts_v1.json")).unwrap(), "old");
    }

    #[test]
    fn bad_namespace_rejects_ui_data_paths() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("com/../../etc").with_override_data_dir(td.path());
        assert!(matches!(
            contacts_v1_path(&cfg),
            Err(KeystoreStorageError::BadNamespace)
        ));
    }

    #[test]
    fn moved_store_name_reads_paths_of_other_devices() {
        for (path, name) in [
            ("/data/user/0/com.ghalbol/files/ghalbol/voice/m.opus", Some("voice/m.opus")),
            ("C:\\Users\\a\\ghal_bol\\attach\\downloads\\p.jpg", Some("attach/downloads/p.jpg")),
            ("/home/a/ghalbol/attach/../keystore", None),
            ("/home/a/ghalbol/contacts", None),
            ("/home/a/voice/m.opus", None),
        ] {
            assert_eq!(moved_store_name(path).as_deref(), name, "{path}");
        }
    }

    #[test]
    fn resolve_user_file_path_rejects_nul_byte() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.nul").with_override_data_dir(td.path());
        let ui = ui_data_dir(&cfg).unwrap();
        fs::create_dir_all(ui.join("attach")).unwrap();
        let inside = ui.join("attach").join("ok.txt");
        fs::write(&inside, b"ok").unwrap();
        let mut bad = inside.to_string_lossy().into_owned();
        bad.push('\0');
        bad.push_str("extra");
        assert!(resolve_user_file_path(&cfg, &bad).is_err());
    }

    #[test]
    fn resolve_user_file_path_rejects_outside_ui_store() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.paths").with_override_data_dir(td.path());
        let ui = ui_data_dir(&cfg).unwrap();
        fs::create_dir_all(ui.join("attach")).unwrap();
        let inside = ui.join("attach").join("note.txt");
        fs::write(&inside, b"ok").unwrap();
        assert_eq!(
            resolve_user_file_path(&cfg, inside.to_str().unwrap()).unwrap(),
            inside.canonicalize().unwrap()
        );
        let outside = td.path().join("outside.txt");
        fs::write(&outside, b"nope").unwrap();
        assert!(matches!(
            resolve_user_file_path(&cfg, outside.to_str().unwrap()),
            Err(KeystoreStorageError::Io(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn resolve_user_file_path_rejects_symlink_escape() {
        use std::os::unix::fs::symlink;
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.symlink").with_override_data_dir(td.path());
        let ui = ui_data_dir(&cfg).unwrap();
        fs::create_dir_all(ui.join("attach")).unwrap();
        let secret = td.path().join("secret.txt");
        fs::write(&secret, b"secret").unwrap();
        let link = ui.join("attach").join("escape.txt");
        symlink(&secret, &link).unwrap();
        assert!(resolve_user_file_path(&cfg, link.to_str().unwrap()).is_err());
    }

    #[test]
    fn release_namespace_ui_data_under_package_root() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new(ANDROID_LIBRARY_NAMESPACE).with_override_data_dir(td.path());
        let contacts = contacts_v1_path(&cfg).unwrap();
        assert_eq!(
            contacts,
            td.path().join("ghalbol").join("contacts_v1.json")
        );
    }
}
