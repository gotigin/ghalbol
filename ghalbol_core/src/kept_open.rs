//! When this device asks for the password, and the account's key kept so that the account opens by itself.
//! See docs/IDENTITY.md, "How often the password is asked".
//!
//! `device_lock_v1.json` belongs to the device and goes into no copy of the account. It holds the
//! private key locked by the system ([`crate::device_key`]), never the password. A file that can't be
//! read or written means: ask.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::device_key;
use crate::storage::{StorageConfig, keystore_v1_path, load_keystore_v1};
use crate::{DecryptedIdentity, IdentityAlgorithm};

const FILE: &str = "device_lock_v1.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskPassword {
    /// Also when the app comes back after some minutes.
    Away,
    /// When the app starts: after a restart of the device, an update, or when the system ended it. On a
    /// phone the account opens before that, so that messages and calls arrive ([`opens_by_itself`]).
    #[default]
    Start,
    /// Only after **Lock**, **Log out** and **Show only this chat**.
    Never,
}

/// What the person left the app as; it counts for the next start of a device that keeps the key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Left {
    #[default]
    Open,
    /// The account opens and messages arrive, but the window asks for the password.
    Locked,
    LoggedOut,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct DeviceLock {
    ask: AskPassword,
    left: Left,
    /// The private key and its algorithm, locked by the system.
    key: Option<String>,
}

/// Phones end apps whenever they like, and nobody notices that calls no longer come. A computer's key
/// store may ask the person something, so there only who chose [`AskPassword::Never`] uses it.
const ON_A_PHONE: bool = cfg!(any(target_os = "android", target_os = "ios", test));

/// Whether the account opens without the password. Its window may still ask for it.
pub(crate) fn opens_by_itself(ask: AskPassword) -> bool {
    match ask {
        AskPassword::Never => true,
        AskPassword::Away | AskPassword::Start => ON_A_PHONE,
    }
}

static FILE_LOCK: Mutex<()> = Mutex::new(());

fn file_lock() -> MutexGuard<'static, ()> {
    FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn path(cfg: &StorageConfig) -> Result<PathBuf, String> {
    Ok(keystore_v1_path(cfg).map_err(|e| e.to_string())?.with_file_name(FILE))
}

fn read(cfg: &StorageConfig) -> DeviceLock {
    path(cfg)
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write(cfg: &StorageConfig, lock: &DeviceLock) -> Result<(), String> {
    let bytes = serde_json::to_vec(lock).map_err(|e| e.to_string())?;
    crate::local_store::write_atomic(&path(cfg)?, &bytes).map_err(|e| e.to_string())
}

pub(crate) fn ask(cfg: &StorageConfig) -> AskPassword {
    read(cfg).ask
}

fn seal(namespace: &str, id: &DecryptedIdentity) -> Result<String, String> {
    let secret = Zeroizing::new(crate::keystore_v1::secret_key_hex_from_identity(id));
    let plain = Zeroizing::new(format!("{}:{}", id.algorithm().wire_id(), secret.as_str()));
    Ok(B64.encode(device_key::seal(namespace, plain.as_bytes())?))
}

fn seal_if(keep: bool, namespace: &str, id: &DecryptedIdentity) -> Result<Option<String>, String> {
    keep.then(|| seal(namespace, id)).transpose()
}

/// Change how often this device asks. `id`: the open account.
pub(crate) fn set_ask(cfg: &StorageConfig, namespace: &str, ask: AskPassword, id: &DecryptedIdentity) -> Result<(), String> {
    let _io = file_lock();
    let mut lock = read(cfg);
    let keep = opens_by_itself(ask);
    lock.key = match seal_if(keep, namespace, id) {
        // It goes on as before this was possible: nothing arrives until the password is typed.
        Err(e) if ask != AskPassword::Never => {
            crate::flow_log::warn("Storage", format!("the key is not kept: {e}"));
            None
        }
        key => key?,
    };
    lock.ask = ask;
    write(cfg, &lock)?;
    if !keep {
        device_key::forget(namespace);
    }
    Ok(())
}

/// Note how the person left the app. If that can't be saved, the next start asks.
pub(crate) fn leave(cfg: &StorageConfig, left: Left) {
    let _io = file_lock();
    let mut lock = read(cfg);
    if !opens_by_itself(lock.ask) || lock.left == left {
        return;
    }
    lock.left = left;
    if let Err(e) = write(cfg, &lock) {
        crate::flow_log::warn("Storage", format!("lock not noted: {e}"));
        if left != Left::Open
            && let Ok(path) = path(cfg)
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The password opened the app, and the key should be kept: for the first time, or the system lost it.
pub(crate) fn mend(cfg: &StorageConfig, namespace: &str, id: &DecryptedIdentity) {
    let _io = file_lock();
    let mut lock = read(cfg);
    if !opens_by_itself(lock.ask) || opens(cfg, namespace, &lock).is_some() {
        return;
    }
    let done = seal(namespace, id).and_then(|key| {
        lock.key = Some(key);
        write(cfg, &lock)
    });
    if let Err(e) = done {
        crate::flow_log::warn("Storage", format!("the key is not kept: {e}"));
    }
}

/// The account of this device without its password. `Locked`: the window asks for it.
pub(crate) fn open(cfg: &StorageConfig, namespace: &str) -> Option<(DecryptedIdentity, Left)> {
    let _io = file_lock();
    let lock = read(cfg);
    if !opens_by_itself(lock.ask) || lock.left == Left::LoggedOut {
        return None;
    }
    let left = if lock.ask == AskPassword::Never { lock.left } else { Left::Locked };
    Some((opens(cfg, namespace, &lock)?, left))
}

/// Only the account whose keystore is here.
fn opens(cfg: &StorageConfig, namespace: &str, lock: &DeviceLock) -> Option<DecryptedIdentity> {
    let sealed = B64.decode(lock.key.as_deref()?).ok()?;
    let here = load_keystore_v1(cfg).ok()??;
    let plain = device_key::open(namespace, &sealed).ok()?;
    let (algorithm, secret) = std::str::from_utf8(&plain).ok()?.split_once(':')?;
    let algorithm = IdentityAlgorithm::from_wire_id(algorithm).ok()?;
    let secret = Zeroizing::new(crate::keystore_v1::parse_secret_bytes_for_algorithm(algorithm, secret).ok()?);
    let id = crate::keystore_v1::identity_from_secret(algorithm, &secret).ok()?;
    (id.public_key_bytes() == here.keystore.identity_public_key).then_some(id)
}

/// The account was deleted or put aside: the next one starts with the usual choice.
pub(crate) fn forget(cfg: &StorageConfig, namespace: &str) {
    let _io = file_lock();
    let Ok(path) = path(cfg) else { return };
    if path.exists() {
        if let Err(e) = std::fs::remove_file(&path) {
            crate::flow_log::warn("Storage", format!("kept key not removed: {e}"));
        }
        device_key::forget(namespace);
    }
}
