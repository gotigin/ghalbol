//! Encryption for everything the app saves on this device (see `docs/DESIGN.md` § Encrypted storage).
//!
//! The key comes from the identity secret, which only the app password opens. So a password change
//! or restoring a keystore backup keeps the same key, and nothing extra has to be stored. Each
//! identity has its own files: the key id is part of the file name.
//!
//! File: `GBSEAL1\0 ‖ nonce24 ‖ ciphertext ‖ tag16` (XChaCha20-Poly1305). The magic and a label naming
//! the file's purpose are authenticated, so one sealed file cannot stand in for another.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{Key, Tag, XChaCha20Poly1305, XNonce};
use rand_core::{OsRng, RngCore};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const MAGIC: &[u8; 8] = b"GBSEAL1\0";
const NONCE_LEN: usize = 24;
const HEADER_LEN: usize = MAGIC.len() + NONCE_LEN;
const TAG_LEN: usize = 16;
/// Sealed size minus plain size.
pub(crate) const OVERHEAD: u64 = (HEADER_LEN + TAG_LEN) as u64;

/// Sealed size minus plain size of one piece ([`crate::piece_file`]).
pub(crate) const PIECE_OVERHEAD: u64 = (NONCE_LEN + TAG_LEN) as u64;

const KDF_SALT: &[u8] = b"ghalbol.local_store.v1";

/// Key for this identity's files.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub(crate) struct StoreKey {
    seal: [u8; 32],
    names: [u8; 32],
    id: String,
}

impl StoreKey {
    pub(crate) fn from_identity(ident: &crate::DecryptedIdentity) -> Self {
        let secret = Zeroizing::new(crate::keystore_v1::secret_key_hex_from_identity(ident));
        // The algorithm is part of the input: the same secret under two algorithms is two identities.
        let ikm = Zeroizing::new(format!("{}:{}", ident.algorithm().wire_id(), *secret));
        Self::from_secret(ikm.as_bytes())
    }

    fn from_secret(ikm: &[u8]) -> Self {
        let mut id = [0u8; 8];
        expand(KDF_SALT, ikm, b"id", &mut id);
        let mut key = Self {
            seal: [0u8; 32],
            names: [0u8; 32],
            id: hex::encode(id),
        };
        expand(KDF_SALT, ikm, b"seal", &mut key.seal);
        expand(KDF_SALT, ikm, b"names", &mut key.names);
        key
    }

    /// Fixed file name for `name` that says nothing about it without the key.
    pub(crate) fn hidden_name(&self, name: &str) -> String {
        let mut out = [0u8; 20];
        expand(&self.names, name.as_bytes(), b"file", &mut out);
        format!("{}.sealed", hex::encode(out))
    }

    /// Works in one buffer: files can be 100 MB and phones are short of memory.
    pub(crate) fn seal(&self, label: &str, plain: &[u8]) -> io::Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce);
        let mut out = Vec::with_capacity(plain.len() + OVERHEAD as usize);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(plain);
        let tag = XChaCha20Poly1305::new(Key::from_slice(&self.seal))
            .encrypt_in_place_detached(
                XNonce::from_slice(&nonce),
                &aad(label),
                &mut out[HEADER_LEN..],
            )
            .map_err(|_| io::Error::other("local store: seal failed"))?;
        out.extend_from_slice(&tag);
        Ok(out)
    }

    pub(crate) fn open(&self, label: &str, mut sealed: Vec<u8>) -> io::Result<Vec<u8>> {
        let damaged = || io::Error::new(io::ErrorKind::InvalidData, "local store: cannot open file");
        if sealed.len() < HEADER_LEN + TAG_LEN || !sealed.starts_with(MAGIC) {
            return Err(damaged());
        }
        let tag = sealed.split_off(sealed.len() - TAG_LEN);
        let (header, body) = sealed.split_at_mut(HEADER_LEN);
        XChaCha20Poly1305::new(Key::from_slice(&self.seal))
            .decrypt_in_place_detached(
                XNonce::from_slice(&header[MAGIC.len()..]),
                &aad(label),
                body,
                Tag::from_slice(&tag),
            )
            .map_err(|_| damaged())?;
        sealed.drain(..HEADER_LEN);
        Ok(sealed)
    }

    /// `nonce24 ‖ ciphertext ‖ tag16`, bound to `aad`. For [`crate::piece_file`] only.
    pub(crate) fn seal_piece(&self, aad: &[u8], plain: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = vec![0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut out);
        let nonce = *XNonce::from_slice(&out);
        out.extend_from_slice(plain);
        let tag = XChaCha20Poly1305::new(Key::from_slice(&self.seal))
            .encrypt_in_place_detached(&nonce, aad, &mut out[NONCE_LEN..])
            .map_err(|_| io::Error::other("local store: seal failed"))?;
        out.extend_from_slice(&tag);
        Ok(out)
    }

    pub(crate) fn open_piece(&self, aad: &[u8], mut sealed: Vec<u8>) -> io::Result<Vec<u8>> {
        let damaged = || io::Error::new(io::ErrorKind::InvalidData, "local store: cannot open piece");
        let body_end = sealed.len().checked_sub(TAG_LEN).filter(|n| *n >= NONCE_LEN).ok_or_else(damaged)?;
        let tag = sealed.split_off(body_end);
        let (nonce, body) = sealed.split_at_mut(NONCE_LEN);
        XChaCha20Poly1305::new(Key::from_slice(&self.seal))
            .decrypt_in_place_detached(XNonce::from_slice(nonce), aad, body, Tag::from_slice(&tag))
            .map_err(|_| damaged())?;
        sealed.drain(..NONCE_LEN);
        Ok(sealed)
    }
}

fn expand(salt: &[u8], ikm: &[u8], info: &[u8], out: &mut [u8]) {
    hkdf::Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info, out)
        .expect("hkdf expand to at most 32 bytes cannot fail");
}

fn aad(label: &str) -> Vec<u8> {
    [MAGIC.as_slice(), label.as_bytes()].concat()
}

/// Key of the unlocked identity; an error while logged out.
#[cfg(not(test))]
pub(crate) fn current_key() -> io::Result<StoreKey> {
    crate::session_runtime::store_key()
        .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))
}

/// Unit tests share one process and swap sessions in parallel, so stores use a fixed key there.
/// `tests/encrypted_storage.rs` covers the real key.
#[cfg(test)]
pub(crate) fn current_key() -> io::Result<StoreKey> {
    Ok(StoreKey::from_secret(b"unit tests"))
}

/// Write `bytes` so that a crash leaves either the old file or the whole new one.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = tmp_path(path);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    sync_dir(path);
    Ok(())
}

/// Best effort: makes a rename or removal in `path`'s folder survive power loss (Unix).
pub(crate) fn sync_dir(path: &Path) {
    if let Some(dir) = path.parent().and_then(|p| fs::File::open(p).ok()) {
        let _ = dir.sync_all();
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".tmp");
    s.into()
}

/// One sealed JSON document that replaces an unencrypted one written by earlier versions.
pub(crate) struct Document<'a> {
    /// Path of the unencrypted file, for example `…/contacts_v1.json`.
    pub plain: &'a Path,
    pub label: &'static str,
    pub max_bytes: u64,
}

/// One save of a [`Document`].
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    path: PathBuf,
    header: [u8; HEADER_LEN],
}

/// An unencrypted file we could not parse. It is kept, sealed, in case it can be repaired.
pub(crate) struct Unreadable {
    name: String,
    bytes: Zeroizing<Vec<u8>>,
}

impl Document<'_> {
    pub(crate) fn sealed_path(&self, key: &StoreKey) -> PathBuf {
        self.plain
            .with_file_name(format!("{}-{}.sealed", self.label, key.id))
    }

    pub(crate) fn plain_tmp(&self) -> PathBuf {
        self.plain.with_extension("json.tmp")
    }

    pub(crate) fn has_plain(&self) -> bool {
        self.plain.exists() || self.plain_tmp().exists()
    }

    /// `None` when nothing was saved yet. A file that does not open is moved aside, never overwritten.
    pub(crate) fn read(&self, key: &StoreKey) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let path = self.sealed_path(key);
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if meta.len() > self.max_bytes + OVERHEAD {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} exceeds size limit", self.label),
            ));
        }
        match key.open(self.label, fs::read(&path)?) {
            Ok(plain) => Ok(Some(Zeroizing::new(plain))),
            Err(e) => {
                let aside = path.with_extension(format!("damaged-{}", crate::attach_v1::now_ms()));
                fs::rename(&path, &aside)?;
                crate::flow_log::warn("Storage", format!("{}: {e}; moved aside", self.label));
                Ok(None)
            }
        }
    }

    /// What was saved last, without waiting for a save that is under way: that takes seconds on a
    /// busy disk, and the window reads here. The file is replaced as a whole, so this is what it
    /// held before or after. `None` when the store has to be looked at under its lock.
    pub(crate) fn read_at_once(&self, key: &StoreKey) -> Option<Zeroizing<Vec<u8>>> {
        let path = self.sealed_path(key);
        if self.has_plain() || fs::metadata(&path).ok()?.len() > self.max_bytes + OVERHEAD {
            return None;
        }
        key.open(self.label, fs::read(&path).ok()?).ok().map(Zeroizing::new)
    }

    /// Tells one save from every other: the nonce of the sealed file. `None` when there is no such
    /// file, or the store has to be looked at under its lock.
    pub(crate) fn stamp(&self, key: &StoreKey) -> Option<Stamp> {
        if self.has_plain() {
            return None;
        }
        let path = self.sealed_path(key);
        let mut header = [0u8; HEADER_LEN];
        fs::File::open(&path).ok()?.read_exact(&mut header).ok()?;
        Some(Stamp { path, header })
    }

    pub(crate) fn write(&self, key: &StoreKey, plain: &[u8]) -> io::Result<()> {
        // Refuse here: a larger file could never be read back.
        if plain.len() as u64 > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} exceeds size limit", self.label),
            ));
        }
        write_atomic(&self.sealed_path(key), &key.seal(self.label, plain)?)
    }

    /// Save `merged` (the unencrypted file's content joined with what was already sealed), check
    /// that it reads back, and only then remove the unencrypted copies. Repeating it after a crash
    /// is safe.
    pub(crate) fn replace_plain(
        &self,
        key: &StoreKey,
        merged: &[u8],
        unreadable: &[Unreadable],
    ) -> io::Result<()> {
        self.write(key, merged)?;
        if self.read(key)?.is_none_or(|back| back.as_slice() != merged) {
            return Err(io::Error::other(format!(
                "{}: encrypted copy did not read back",
                self.label
            )));
        }
        self.discard_plain(key, unreadable, self.plain)?;
        crate::flow_log::info("Storage", format!("{} is now encrypted", self.label));
        Ok(())
    }

    /// Remove the unencrypted files, once their content is safe in a sealed document.
    /// `unreadable` ones are sealed as they are, next to `beside`.
    pub(crate) fn discard_plain(
        &self,
        key: &StoreKey,
        unreadable: &[Unreadable],
        beside: &Path,
    ) -> io::Result<()> {
        for file in unreadable {
            let now = crate::attach_v1::now_ms();
            let aside = beside.with_file_name(format!("{}-{now}.unreadable.sealed", file.name));
            write_atomic(&aside, &key.seal(&file.name, &file.bytes)?)?;
        }
        for path in [self.plain_tmp(), self.plain.to_path_buf()] {
            remove_if_exists(&path)?;
        }
        sync_dir(self.plain);
        Ok(())
    }

    /// Unencrypted files that hold something `readable` cannot make sense of. Taken before the
    /// readable one is parsed, because that clears a stale tmp away.
    pub(crate) fn unreadable_plain<E>(
        &self,
        readable: impl Fn(&Path) -> Result<bool, E>,
    ) -> Result<Vec<Unreadable>, E>
    where
        E: From<io::Error>,
    {
        let mut out = Vec::new();
        for file in [self.plain.to_path_buf(), self.plain_tmp()] {
            if file.exists() && !readable(&file)? {
                let bytes = Zeroizing::new(fs::read(&file)?);
                if !bytes.iter().all(u8::is_ascii_whitespace) {
                    let name = file.file_name().unwrap_or_default().to_string_lossy().into();
                    out.push(Unreadable { name, bytes });
                }
            }
        }
        Ok(out)
    }
}

pub(crate) fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn key(secret: &str) -> StoreKey {
        StoreKey::from_secret(secret.as_bytes())
    }

    #[test]
    fn seal_opens_only_with_same_key_and_label() {
        let sealed = key("a").seal("chats", b"salaam").unwrap();
        assert_eq!(sealed.len() as u64, 6 + OVERHEAD);
        assert!(!sealed.windows(6).any(|w| w == b"salaam"));
        assert_eq!(key("a").open("chats", sealed.clone()).unwrap(), b"salaam");
        assert!(key("b").open("chats", sealed.clone()).is_err());
        assert!(key("a").open("contacts", sealed.clone()).is_err());
        let mut bent = sealed.clone();
        *bent.last_mut().unwrap() ^= 1;
        assert!(key("a").open("chats", bent).is_err());
        assert!(key("a").open("chats", sealed[..20].to_vec()).is_err());
        assert!(key("a").open("chats", b"{}".to_vec()).is_err());
    }

    #[test]
    fn password_change_and_backup_keep_the_key_other_identities_differ() {
        let td = TempDir::new().unwrap();
        let cfg = crate::storage::StorageConfig::new("dev.store.key").with_override_data_dir(td.path());
        let first = crate::create_or_unlock_identity_v1(&cfg, "old").unwrap();
        let sealed = StoreKey::from_identity(&first).seal("chats", b"salaam").unwrap();
        let changed = crate::change_password_v1(&cfg, "old", "new").unwrap();
        let key = StoreKey::from_identity(&changed);
        assert_eq!(key.open("chats", sealed.clone()).unwrap(), b"salaam");

        let backup = crate::export_keystore_json_v1(&cfg).unwrap();
        let other = TempDir::new().unwrap();
        let other = crate::storage::StorageConfig::new("dev.store.key").with_override_data_dir(other.path());
        let restored = crate::import_keystore_from_json_v1(&other, "new", &backup).unwrap();
        let key = StoreKey::from_identity(&restored);
        assert_eq!(key.open("chats", sealed.clone()).unwrap(), b"salaam");

        let (_ks, stranger) = crate::create_keystore_v1("new", None).unwrap();
        let key = StoreKey::from_identity(&stranger);
        assert_ne!(key.id, StoreKey::from_identity(&first).id);
        assert!(key.open("chats", sealed).is_err());
    }

    #[test]
    fn hidden_names_are_stable_and_differ_by_key() {
        assert_eq!(key("a").hidden_name("voice/m"), key("a").hidden_name("voice/m"));
        assert_ne!(key("a").hidden_name("voice/m"), key("b").hidden_name("voice/m"));
        assert_ne!(key("a").hidden_name("voice/m"), key("a").hidden_name("voice/n"));
    }

    #[test]
    fn damaged_document_is_moved_aside_not_overwritten() {
        let td = TempDir::new().unwrap();
        let plain = td.path().join("x_v1.json");
        let doc = Document { plain: &plain, label: "x", max_bytes: 1024 };
        let k = key("a");
        doc.write(&k, b"{}").unwrap();
        assert_eq!(doc.read(&k).unwrap().unwrap().as_slice(), b"{}");
        fs::write(doc.sealed_path(&k), b"broken").unwrap();
        assert!(doc.read(&k).unwrap().is_none());
        let aside: Vec<_> = fs::read_dir(td.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("damaged"))
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(fs::read(aside[0].path()).unwrap(), b"broken");
    }

    #[test]
    fn each_identity_has_its_own_document() {
        let td = TempDir::new().unwrap();
        let plain = td.path().join("x_v1.json");
        let doc = Document { plain: &plain, label: "x", max_bytes: 1024 };
        doc.write(&key("a"), b"for a").unwrap();
        assert!(doc.read(&key("b")).unwrap().is_none());
        doc.write(&key("b"), b"for b").unwrap();
        assert_eq!(doc.read(&key("a")).unwrap().unwrap().as_slice(), b"for a");
    }
}
