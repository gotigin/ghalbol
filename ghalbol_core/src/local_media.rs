//! Photos, files and voice notes, encrypted on this device by [`crate::local_store`].
//!
//! Callers keep using the path a file would have without encryption (`…/attach/downloads/{id}-{name}`,
//! `…/voice/{id}.opus`): that is what transcript rows hold, old and new. On disk the bytes are
//! sealed in `media/` under a name that gives nothing away: small ones as a whole, large ones in
//! pieces ([`crate::piece_file`]), so that they never have to fit in memory. Unencrypted files of earlier versions
//! are still read until [`crate::local_upgrade`] has moved them.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[cfg(not(target_os = "android"))]
use rand_core::{OsRng, RngCore};
use zeroize::Zeroizing;

use crate::app_paths::{moved_store_name, resolve_user_file_path, store_relative_name, ui_data_dir};
use crate::local_store::{self, StoreKey};
use crate::piece_file::{self, PIECE_BYTES, PieceFile, piece_count, piece_len};
use crate::storage::StorageConfig;

pub(crate) const MEDIA_DIR: &str = "media";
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

/// Save what `content` gives, piece by piece, as a file of the app's own store. The file appears
/// only once it is complete. Returns its size.
pub(crate) fn write_from(cfg: &StorageConfig, path: &Path, content: &mut dyn Read) -> Result<u64, String> {
    let name = path
        .to_str()
        .and_then(|p| store_relative_name(cfg, p))
        .ok_or("file path outside app storage")?;
    let key = local_store::current_key().map_err(|e| e.to_string())?;
    let sealed = sealed_path(cfg, &key, &name)?;
    let part = piece_file::part_path(&sealed);
    let written = PieceFile::write_all(&part, &key, &label(&name), content).and_then(|len| {
        fs::rename(&part, &sealed)?;
        local_store::sync_dir(&sealed);
        Ok(len)
    });
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written.map_err(|e| e.to_string())
}

/// A file of the app's own store that arrives piece by piece. It appears only once it is complete.
pub(crate) struct Download {
    pub(crate) file: Arc<PieceFile>,
    part: PathBuf,
    done: PathBuf,
}

impl Download {
    /// Continue the file for `path`, or start it.
    pub(crate) fn open(cfg: &StorageConfig, path: &str, len: u64) -> Result<Self, String> {
        let name = store_relative_name(cfg, path).ok_or("file path outside app storage")?;
        let key = local_store::current_key().map_err(|e| e.to_string())?;
        let done = sealed_path(cfg, &key, &name)?;
        let part = piece_file::part_path(&done);
        let file = PieceFile::resume(&part, &key, &label(&name), len)
            .or_else(|_| PieceFile::create(&part, &key, &label(&name), len))
            .map_err(|e| e.to_string())?;
        Ok(Self { file: Arc::new(file), part, done })
    }

    pub(crate) fn finish(self) -> Result<(), String> {
        drop(self.file);
        fs::rename(&self.part, &self.done).map_err(|e| e.to_string())?;
        local_store::sync_dir(&self.done);
        Ok(())
    }

    /// Forget what has arrived.
    pub(crate) fn discard(self) {
        drop(self.file);
        let _ = fs::remove_file(&self.part);
    }
}

/// Forget what has arrived of the file for `path`.
pub(crate) fn discard_download(cfg: &StorageConfig, path: &str) {
    if let (Some(name), Ok(key)) = (store_relative_name(cfg, path), local_store::current_key())
        && let Ok(done) = sealed_path(cfg, &key, &name)
    {
        let _ = fs::remove_file(piece_file::part_path(&done));
    }
}

/// A stored file, or one the person sent from elsewhere, read piece by piece.
pub(crate) enum Source {
    Pieces(PieceFile),
    Plain { file: Mutex<fs::File>, len: u64 },
    /// Small files are sealed as a whole.
    Whole(Zeroizing<Vec<u8>>),
}

impl Source {
    fn plain(path: &Path) -> Result<Self, String> {
        let file = fs::File::open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("not a file".into());
        }
        Ok(Self::Plain { file: Mutex::new(file), len: meta.len() })
    }

    fn sealed(path: &Path, key: &StoreKey, name: &str) -> Result<Self, String> {
        if piece_file::is_piece_file(path) {
            return PieceFile::open(path, key, &label(name)).map(Self::Pieces).map_err(|e| e.to_string());
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let plain = key.open(&label(name), bytes).map_err(|e| e.to_string())?;
        Ok(Self::Whole(Zeroizing::new(plain)))
    }

    pub(crate) fn len(&self) -> u64 {
        match self {
            Self::Pieces(f) => f.len(),
            Self::Plain { len, .. } => *len,
            Self::Whole(bytes) => bytes.len() as u64,
        }
    }

    pub(crate) fn read_piece(&self, index: u64) -> Result<Vec<u8>, String> {
        let len = piece_len(self.len(), index);
        let start = index.saturating_mul(PIECE_BYTES as u64);
        match self {
            Self::Pieces(f) => f.read_piece(index).map_err(|e| e.to_string()),
            Self::Plain { file, .. } => {
                let mut out = vec![0u8; len];
                let mut file = file.lock().unwrap_or_else(|e| e.into_inner());
                file.seek(SeekFrom::Start(start))
                    .and_then(|_| file.read_exact(&mut out))
                    .map_err(|e| e.to_string())?;
                Ok(out)
            }
            Self::Whole(bytes) => {
                let start = usize::try_from(start).map_err(|e| e.to_string())?;
                bytes.get(start..start + len).map(<[u8]>::to_vec).ok_or("past the end".into())
            }
        }
    }

    /// The whole content, to `out`.
    pub(crate) fn copy_to(&self, out: &mut dyn Write) -> Result<(), String> {
        for index in 0..piece_count(self.len()) {
            let piece = Zeroizing::new(self.read_piece(index)?);
            out.write_all(&piece).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// The whole content, for a function that reads.
    pub(crate) fn reader(self) -> SourceReader {
        SourceReader { source: self, next: 0, piece: Zeroizing::new(Vec::new()), read: 0 }
    }

    fn into_bytes(self) -> Result<Vec<u8>, String> {
        if let Self::Whole(mut bytes) = self {
            return Ok(std::mem::take(&mut *bytes));
        }
        let mut out = Vec::with_capacity(usize::try_from(self.len()).map_err(|e| e.to_string())?);
        self.copy_to(&mut out)?;
        Ok(out)
    }
}

pub(crate) struct SourceReader {
    source: Source,
    next: u64,
    piece: Zeroizing<Vec<u8>>,
    /// How much of `piece` was given out.
    read: usize,
}

impl Read for SourceReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.read == self.piece.len() && self.next < piece_count(self.source.len()) {
            self.piece = Zeroizing::new(self.source.read_piece(self.next).map_err(std::io::Error::other)?);
            self.next += 1;
            self.read = 0;
        }
        let n = buf.len().min(self.piece.len() - self.read);
        buf[..n].copy_from_slice(&self.piece[self.read..self.read + n]);
        self.read += n;
        Ok(n)
    }
}

/// Whether `path` means a file of the app's own store, and not one the person sent from elsewhere.
pub(crate) fn is_own(cfg: &StorageConfig, path: &str) -> bool {
    own_name(cfg, path).is_some()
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
    source(cfg, path)?.into_bytes()
}

/// Like [`read`], but refuses anything outside the app's own store.
pub(crate) fn read_own_file(cfg: &StorageConfig, path: &str) -> Result<Vec<u8>, String> {
    own_source(cfg, path)?.into_bytes()
}

/// Like [`read`], piece by piece.
pub(crate) fn source(cfg: &StorageConfig, path: &str) -> Result<Source, String> {
    match own_name(cfg, path) {
        Some(name) => own_source_named(cfg, path, &name),
        None => Source::plain(Path::new(path.trim())),
    }
}

/// Like [`read_own_file`], piece by piece.
pub(crate) fn own_source(cfg: &StorageConfig, path: &str) -> Result<Source, String> {
    let name = own_name(cfg, path).ok_or("file path outside app storage")?;
    own_source_named(cfg, path, &name)
}

fn own_source_named(cfg: &StorageConfig, path: &str, name: &str) -> Result<Source, String> {
    let key = local_store::current_key().map_err(|e| e.to_string())?;
    let sealed = sealed_path(cfg, &key, name)?;
    if sealed.exists() {
        return Source::sealed(&sealed, &key, name);
    }
    // Not moved yet. If it is moved between the two looks, the second one finds it.
    match resolve_user_file_path(cfg, path).map(|p| Source::plain(Path::new(&p))) {
        Ok(Ok(file)) => Ok(file),
        _ => Source::sealed(&sealed, &key, name),
    }
}

/// Size of the content, or `None` when there is no such file.
pub(crate) fn len(cfg: &StorageConfig, path: &str) -> Option<u64> {
    let file_len = |p: &Path| fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len());
    if let Some(name) = own_name(cfg, path) {
        let key = local_store::current_key().ok()?;
        let sealed = sealed_path(cfg, &key, &name).ok()?;
        if let Some(n) = file_len(&sealed) {
            return if piece_file::is_piece_file(&sealed) {
                piece_file::content_len(n)
            } else {
                n.checked_sub(local_store::OVERHEAD)
            };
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

/// Name another app, or the person who saves it, sees for a file.
pub(crate) fn viewer_name(path: &str) -> String {
    let name = Path::new(path.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    crate::attach_v1::sanitize_file_name(crate::attach_v1::without_message_id(name))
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
    // The one place that iOS never puts into a backup.
    #[cfg(target_os = "ios")]
    dirs.push(std::env::temp_dir().join(OPEN_DIR));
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
    let content = own_source(cfg, path)?;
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
    let mut file = fs::File::create(&out).map_err(|e| e.to_string())?;
    content.copy_to(&mut file)?;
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

    /// Gives a little at a time, as a slow or remote file does.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.0.len()).min(10_007);
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    #[test]
    fn large_file_is_kept_in_pieces_and_read_like_any_other() {
        let td = TempDir::new().unwrap();
        let (cfg, root) = store(&td);
        for len in [0, 1, PIECE_BYTES, 2 * PIECE_BYTES + 77] {
            let content: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let path = root.join(format!("attach/downloads/m{len}-film.mp4"));
            let as_text = path.to_str().unwrap();
            assert_eq!(write_from(&cfg, &path, &mut Trickle(&content)).unwrap(), len as u64);
            assert_eq!(super::len(&cfg, as_text), Some(len as u64));
            assert_eq!(read(&cfg, as_text).unwrap(), content);
            assert_eq!(read_own_file(&cfg, as_text).unwrap(), content);
            let copy = root.join(format!("attach/outgoing/1/m{len}.mp4"));
            write_from(&cfg, &copy, &mut own_source(&cfg, as_text).unwrap().reader()).unwrap();
            assert_eq!(read(&cfg, copy.to_str().unwrap()).unwrap(), content);
            remove(&cfg, copy.to_str().unwrap()).unwrap();
            assert_eq!(fs::read(copy_for_viewer(&cfg, as_text).unwrap()).unwrap(), content);
            remove(&cfg, as_text).unwrap();
            assert!(read(&cfg, as_text).is_err());
        }
        assert_eq!(fs::read_dir(root.join(MEDIA_DIR)).unwrap().count(), 0, "nothing is left over");
    }

    #[test]
    fn a_file_that_cannot_be_read_to_its_end_does_not_appear() {
        struct Breaks;
        impl Read for Breaks {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("card removed"))
            }
        }
        let td = TempDir::new().unwrap();
        let (cfg, root) = store(&td);
        let path = root.join("attach/downloads/m1-film.mp4");
        let start = [7u8; PIECE_BYTES * 2];
        assert!(write_from(&cfg, &path, &mut start.chain(Breaks)).is_err());
        assert!(read(&cfg, path.to_str().unwrap()).is_err());
        assert_eq!(fs::read_dir(root.join(MEDIA_DIR)).unwrap().count(), 0);
    }

    #[test]
    fn every_kind_of_file_is_read_piece_by_piece() {
        let td = TempDir::new().unwrap();
        let (cfg, root) = store(&td);
        let content: Vec<u8> = (0..PIECE_BYTES + 9).map(|i| (i % 249) as u8).collect();
        let (whole, pieces) = (root.join("attach/a.bin"), root.join("attach/b.bin"));
        let outside = td.path().join("c.bin");
        write(&cfg, &whole, &content).unwrap();
        write_from(&cfg, &pieces, &mut content.as_slice()).unwrap();
        fs::write(&outside, &content).unwrap();
        for path in [&whole, &pieces, &outside] {
            let source = source(&cfg, path.to_str().unwrap()).unwrap();
            assert_eq!(source.len(), content.len() as u64);
            assert_eq!(source.read_piece(0).unwrap(), content[..PIECE_BYTES]);
            assert_eq!(source.read_piece(1).unwrap(), content[PIECE_BYTES..]);
        }
        assert!(own_source(&cfg, outside.to_str().unwrap()).is_err());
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
