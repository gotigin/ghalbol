//! Photos, files and voice notes, encrypted on this device by [`crate::local_store`].
//!
//! Callers keep using the path a file would have without encryption (`…/attach/downloads/{id}-{name}`,
//! `…/voice/{id}.opus`): that is what transcript rows hold, old and new. On disk the bytes are
//! sealed in `media/` under a name that gives nothing away. Unencrypted files of earlier versions
//! are still read until [`crate::local_upgrade`] has moved them.

use std::fs;
use std::path::{Path, PathBuf};

#[cfg(not(target_os = "android"))]
use rand_core::{OsRng, RngCore};
use zeroize::Zeroizing;

use crate::app_paths::{moved_store_name, resolve_user_file_path, store_relative_name, ui_data_dir};
use crate::local_store::{self, StoreKey};
use crate::storage::StorageConfig;

const MEDIA_DIR: &str = "media";
/// Unencrypted copies made only so another app can show a file. Never written on Android.
const OPEN_DIR: &str = "open";

/// Store of the app that is running (or installed, before it is unlocked).
pub(crate) fn active_config() -> StorageConfig {
    let ns = crate::dm_event_handler::active_app_namespace()
        .or_else(crate::app_paths::detect_keystore_app_namespace)
        .unwrap_or_else(crate::host::default_app_namespace);
    crate::app_paths::storage_config_for_namespace(&ns)
}

fn label(name: &str) -> String {
    format!("media:{name}")
}

fn sealed_path(cfg: &StorageConfig, key: &StoreKey, name: &str) -> Result<PathBuf, String> {
    let root = ui_data_dir(cfg).map_err(|e| e.to_string())?;
    Ok(root.join(MEDIA_DIR).join(key.hidden_name(name)))
}

fn write_sealed(cfg: &StorageConfig, key: &StoreKey, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let path = sealed_path(cfg, key, name)?;
    let sealed = key.seal(&label(name), bytes).map_err(|e| e.to_string())?;
    local_store::write_atomic(&path, &sealed).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Save a file of the app's own store. `path` must be inside it.
pub(crate) fn write(cfg: &StorageConfig, path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path
        .to_str()
        .and_then(|p| store_relative_name(cfg, p))
        .ok_or("file path outside app storage")?;
    let key = local_store::current_key().map_err(|e| e.to_string())?;
    write_sealed(cfg, &key, &name, bytes).map(|_| ())
}

/// Name inside the store of the file a transcript row's path means, also after the app's data was
/// moved to another device or folder.
fn own_name(cfg: &StorageConfig, path: &str) -> Option<String> {
    store_relative_name(cfg, path).or_else(|| {
        let name = moved_store_name(path)?;
        let key = local_store::current_key().ok()?;
        sealed_path(cfg, &key, &name).ok()?.exists().then_some(name)
    })
}

/// Read a file by the path a transcript row holds. Files the person sent from elsewhere on a
/// computer are read where they are.
pub(crate) fn read(cfg: &StorageConfig, path: &str) -> Result<Vec<u8>, String> {
    let Some(name) = own_name(cfg, path) else {
        return fs::read(path.trim()).map_err(|e| e.to_string());
    };
    read_own(cfg, path, &name)
}

/// Like [`read`], but refuses anything outside the app's own store.
pub(crate) fn read_own_file(cfg: &StorageConfig, path: &str) -> Result<Vec<u8>, String> {
    let name = own_name(cfg, path).ok_or("file path outside app storage")?;
    read_own(cfg, path, &name)
}

fn read_own(cfg: &StorageConfig, path: &str, name: &str) -> Result<Vec<u8>, String> {
    let key = local_store::current_key().map_err(|e| e.to_string())?;
    let sealed = sealed_path(cfg, &key, name)?;
    let open = || -> Result<Vec<u8>, String> {
        let bytes = fs::read(&sealed).map_err(|e| e.to_string())?;
        key.open(&label(name), bytes).map_err(|e| e.to_string())
    };
    if sealed.exists() {
        return open();
    }
    // Not moved yet. If it is moved between the two looks, the second one finds it.
    match resolve_user_file_path(cfg, path).map(fs::read) {
        Ok(Ok(bytes)) => Ok(bytes),
        _ => open(),
    }
}

/// Size of the content, or `None` when there is no such file.
pub(crate) fn len(cfg: &StorageConfig, path: &str) -> Option<u64> {
    let file_len = |p: &Path| fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len());
    if let Some(name) = own_name(cfg, path) {
        let key = local_store::current_key().ok()?;
        if let Some(n) = file_len(&sealed_path(cfg, &key, &name).ok()?) {
            return n.checked_sub(local_store::OVERHEAD);
        }
    }
    file_len(Path::new(path.trim()))
}

/// Remove a file of the app's own store. A file the person sent from elsewhere is theirs: left alone.
pub(crate) fn remove(cfg: &StorageConfig, path: &str) -> Result<(), String> {
    let Some(name) = own_name(cfg, path) else {
        return Ok(());
    };
    let key = local_store::current_key().map_err(|e| e.to_string())?;
    let sealed = sealed_path(cfg, &key, &name)?;
    // Not encrypted yet, from an earlier version. A path in another folder is not ours to remove.
    let plain = store_relative_name(cfg, path).map(|_| PathBuf::from(path.trim()));
    for file in std::iter::once(sealed).chain(plain) {
        match fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(())
}

/// Encrypt one file of an earlier version, check that it reads back, then remove the original.
/// Repeating it after a crash is safe.
pub(crate) fn seal_plain_file(cfg: &StorageConfig, key: &StoreKey, path: &Path) -> Result<(), String> {
    let name = path
        .to_str()
        .and_then(|p| store_relative_name(cfg, p))
        .ok_or("file path outside app storage")?;
    let plain = Zeroizing::new(fs::read(path).map_err(|e| e.to_string())?);
    let sealed = write_sealed(cfg, key, &name, &plain)?;
    let back = fs::read(&sealed).map_err(|e| e.to_string())?;
    let back = Zeroizing::new(key.open(&label(&name), back).map_err(|e| e.to_string())?);
    if *back != *plain {
        return Err("encrypted copy did not read back".into());
    }
    fs::remove_file(path).map_err(|e| e.to_string())
}

/// Name another app sees for a file it is given.
fn viewer_name(path: &str) -> String {
    let name = Path::new(path.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    crate::attach_v1::sanitize_file_name(name)
}

/// Show a file in another app straight from memory: nothing unencrypted is written.
#[cfg(target_os = "android")]
pub(crate) fn open_in_viewer(cfg: &StorageConfig, path: &str) -> Result<(), String> {
    let mut bytes = Zeroizing::new(
        read_own_file(cfg, path).map_err(|_| "That file is not on this device yet.".to_string())?,
    );
    crate::incoming_call_android::open_file(&viewer_name(path), &mut bytes)
}

/// Folders that may hold unencrypted copies, the one to use first. Linux has a folder in memory
/// that only this user can read and that is emptied at log out.
fn open_dirs(cfg: &StorageConfig) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "linux")]
    if cfg.override_data_dir.is_none() {
        if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
            if run.is_absolute() && run.is_dir() {
                dirs.push(run.join(format!("{}-{OPEN_DIR}", cfg.app_namespace.trim())));
            }
        }
    }
    if let Ok(root) = ui_data_dir(cfg) {
        dirs.push(root.join(OPEN_DIR));
    }
    dirs
}

/// Unencrypted copy for another app to show, on systems where it needs a real file. Every earlier
/// copy is removed first; this one goes with the next file opened, on lock, on log out, and when
/// the app starts.
#[cfg(not(target_os = "android"))]
pub(crate) fn copy_for_viewer(cfg: &StorageConfig, path: &str) -> Result<PathBuf, String> {
    let bytes = Zeroizing::new(read_own_file(cfg, path)?);
    remove_open_copies_in(cfg);
    let root = open_dirs(cfg).into_iter().next().ok_or("no folder to open files from")?;
    let dir = root.join(format!("{:016x}", OsRng.next_u64()));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    let out = dir.join(viewer_name(path));
    fs::write(&out, &*bytes).map_err(|e| e.to_string())?;
    Ok(out)
}

pub(crate) fn remove_open_copies() {
    remove_open_copies_in(&active_config());
}

/// End other apps' access to opened files. Also clears what an earlier version or a killed run left.
pub(crate) fn remove_open_copies_in(cfg: &StorageConfig) {
    #[cfg(target_os = "android")]
    if let Err(e) = crate::incoming_call_android::close_opened_file() {
        crate::flow_log::warn("Storage", format!("opened file not closed: {e}"));
    }
    for dir in open_dirs(cfg) {
        match fs::remove_dir_all(dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                crate::flow_log::warn("Storage", format!("opened copies not removed: {e}"));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn store(td: &TempDir) -> (StorageConfig, PathBuf) {
        let cfg = StorageConfig::new("dev.media").with_override_data_dir(td.path());
        let root = ui_data_dir(&cfg).unwrap();
        (cfg, root)
    }

    #[test]
    fn written_file_reads_back_and_hides_name_and_content() {
        let td = TempDir::new().unwrap();
        let (cfg, root) = store(&td);
        let path = root.join("attach/downloads/m1-passport.jpg");
        write(&cfg, &path, b"picture bytes").unwrap();
        let as_text = path.to_str().unwrap();
        assert_eq!(read(&cfg, as_text).unwrap(), b"picture bytes");
        assert_eq!(read_own_file(&cfg, as_text).unwrap(), b"picture bytes");
        assert_eq!(len(&cfg, as_text), Some(13));
        assert!(!path.exists());
        let on_disk: Vec<_> = fs::read_dir(root.join(MEDIA_DIR)).unwrap().flatten().collect();
        assert_eq!(on_disk.len(), 1);
        assert!(!on_disk[0].file_name().to_string_lossy().contains("passport"));
        assert!(!fs::read(on_disk[0].path()).unwrap().windows(7).any(|w| w == b"picture"));
    }

    #[test]
    fn earlier_file_is_readable_before_and_after_it_is_sealed() {
        let td = TempDir::new().unwrap();
        let (cfg, root) = store(&td);
        let path = root.join("voice/m1.opus");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"voice").unwrap();
        let as_text = path.to_str().unwrap();
        assert_eq!(read(&cfg, as_text).unwrap(), b"voice");
        let key = local_store::current_key().unwrap();
        // Crash after the encrypted copy was written, before the original was removed.
        write(&cfg, &path, b"voice").unwrap();
        seal_plain_file(&cfg, &key, &path).unwrap();
        assert!(!path.exists());
        assert_eq!(read(&cfg, as_text).unwrap(), b"voice");
        // Rows from before the folder was renamed still find it.
        let old = as_text.replace("/ghalbol/voice", "/ghal_bol/voice");
        assert_ne!(old, as_text);
        assert_eq!(read(&cfg, &old).unwrap(), b"voice");
    }

    #[test]
    fn files_outside_the_store_are_never_treated_as_its_own() {
        let td = TempDir::new().unwrap();
        let (cfg, root) = store(&td);
        let outside = td.path().join("holiday.jpg");
        fs::write(&outside, b"mine").unwrap();
        let outside = outside.to_str().unwrap();
        assert_eq!(read(&cfg, outside).unwrap(), b"mine");
        assert!(read_own_file(&cfg, outside).is_err());
        assert!(write(&cfg, Path::new(outside), b"x").is_err());
        let climb = root.join("attach/../../holiday.jpg");
        assert!(read_own_file(&cfg, climb.to_str().unwrap()).is_err());
    }

    #[test]
    fn viewer_copy_is_replaced_by_the_next_and_removed() {
        let td = TempDir::new().unwrap();
        let (cfg, root) = store(&td);
        let paths = ["a.pdf", "b.pdf"].map(|n| root.join("attach/downloads").join(n));
        for p in &paths {
            write(&cfg, p, b"%PDF").unwrap();
        }
        let first = copy_for_viewer(&cfg, paths[0].to_str().unwrap()).unwrap();
        assert_eq!(first.file_name().unwrap(), "a.pdf");
        assert_eq!(fs::read(&first).unwrap(), b"%PDF");
        let second = copy_for_viewer(&cfg, paths[1].to_str().unwrap()).unwrap();
        assert!(!first.exists());
        remove_open_copies_in(&cfg);
        assert!(!second.exists());
    }
}
