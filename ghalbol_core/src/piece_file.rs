//! A large encrypted file that is written and read in pieces, so its size does not matter for
//! memory, and an interrupted transfer continues where it stopped.
//!
//! File: `GBPIECE1 ‖ id16 ‖ piece*`, piece: `nonce24 ‖ ciphertext ‖ tag16` (XChaCha20-Poly1305) of
//! [`PIECE_BYTES`] bytes, the last one shorter. Every piece is bound to the file's purpose, its id,
//! its place and whether it is the last: pieces cannot be moved, exchanged or cut off unnoticed.
//! Pieces may be written in any order. One that is missing does not open, so the file itself says
//! what has arrived.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rand_core::{OsRng, RngCore};

use crate::local_store::{PIECE_OVERHEAD, StoreKey};

pub(crate) const MAGIC: &[u8; 8] = b"GBPIECE1";
/// Also the unit in which files travel between devices.
pub(crate) const PIECE_BYTES: usize = 32 * 1024;
const HEADER_LEN: u64 = 8 + 16;
const SLOT_BYTES: u64 = PIECE_BYTES as u64 + PIECE_OVERHEAD;

pub(crate) struct PieceFile {
    file: Mutex<File>,
    key: StoreKey,
    /// What every piece is bound to: magic, purpose and file id.
    bound: Vec<u8>,
    len: u64,
}

/// Number of pieces of a file with `len` bytes.
pub(crate) fn piece_count(len: u64) -> u64 {
    len.div_ceil(PIECE_BYTES as u64)
}

/// Size of piece `index` of a file with `len` bytes; 0 past its end.
pub(crate) fn piece_len(len: u64, index: u64) -> usize {
    let start = index.saturating_mul(PIECE_BYTES as u64);
    len.saturating_sub(start).min(PIECE_BYTES as u64) as usize
}

fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "encrypted file is damaged or incomplete")
}

impl PieceFile {
    /// Start an empty file for `len` bytes. An existing one is replaced.
    pub(crate) fn create(path: &Path, key: &StoreKey, label: &str, len: u64) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut id = [0u8; 16];
        OsRng.fill_bytes(&mut id);
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(path)?;
        file.write_all(MAGIC)?;
        file.write_all(&id)?;
        Ok(Self { file: Mutex::new(file), key: key.clone(), bound: bound(label, &id), len })
    }

    /// Continue a file that [`Self::create`] started for `len` bytes.
    #[cfg_attr(not(test), expect(dead_code, reason = "file transfers will continue half-received files"))]
    pub(crate) fn resume(path: &Path, key: &StoreKey, label: &str, len: u64) -> io::Result<Self> {
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        let bound = read_header(&mut file, label)?;
        Ok(Self { file: Mutex::new(file), key: key.clone(), bound, len })
    }

    /// Open a finished file.
    pub(crate) fn open(path: &Path, key: &StoreKey, label: &str) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let bound = read_header(&mut file, label)?;
        let len = content_len(file.metadata()?.len()).ok_or_else(damaged)?;
        Ok(Self { file: Mutex::new(file), key: key.clone(), bound, len })
    }

    /// Write all of `content` as a new file; its size need not be known before. Returns the size.
    pub(crate) fn write_all(path: &Path, key: &StoreKey, label: &str, content: &mut dyn Read) -> io::Result<u64> {
        // Until the last piece is known, every piece counts as one of many.
        let mut out = Self::create(path, key, label, u64::MAX)?;
        let mut len = 0;
        let mut piece = read_up_to_a_piece(content)?;
        for index in 0.. {
            let next = if piece.len() == PIECE_BYTES { read_up_to_a_piece(content)? } else { Vec::new() };
            len += piece.len() as u64;
            if next.is_empty() {
                out.len = len;
            }
            if !piece.is_empty() {
                out.write_piece(index, &piece)?;
            }
            if next.is_empty() {
                break;
            }
            piece = next;
        }
        out.sync()?;
        Ok(len)
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    fn file(&self) -> MutexGuard<'_, File> {
        self.file.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn bound_to(&self, index: u64) -> Vec<u8> {
        let last = index + 1 == piece_count(self.len);
        [self.bound.as_slice(), &index.to_be_bytes(), &[u8::from(last)]].concat()
    }

    pub(crate) fn write_piece(&self, index: u64, plain: &[u8]) -> io::Result<()> {
        if plain.is_empty() || plain.len() != piece_len(self.len, index) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "piece has the wrong size"));
        }
        let sealed = self.key.seal_piece(&self.bound_to(index), plain)?;
        let mut file = self.file();
        file.seek(SeekFrom::Start(HEADER_LEN + index * SLOT_BYTES))?;
        file.write_all(&sealed)
    }

    /// An error where the piece is missing or damaged.
    pub(crate) fn read_piece(&self, index: u64) -> io::Result<Vec<u8>> {
        let len = piece_len(self.len, index);
        if len == 0 {
            return Err(damaged());
        }
        let mut sealed = vec![0u8; len + PIECE_OVERHEAD as usize];
        {
            let mut file = self.file();
            file.seek(SeekFrom::Start(HEADER_LEN + index * SLOT_BYTES))?;
            file.read_exact(&mut sealed)?;
        }
        self.key.open_piece(&self.bound_to(index), sealed)
    }

    /// Make sure that what was written survives a power loss.
    pub(crate) fn sync(&self) -> io::Result<()> {
        self.file().sync_all()
    }
}

fn read_up_to_a_piece(content: &mut dyn Read) -> io::Result<Vec<u8>> {
    let mut piece = Vec::with_capacity(PIECE_BYTES);
    content.take(PIECE_BYTES as u64).read_to_end(&mut piece)?;
    Ok(piece)
}

fn bound(label: &str, id: &[u8; 16]) -> Vec<u8> {
    let label = label.as_bytes();
    [MAGIC.as_slice(), &(label.len() as u64).to_be_bytes(), label, id].concat()
}

fn read_header(file: &mut File, label: &str) -> io::Result<Vec<u8>> {
    let mut head = [0u8; HEADER_LEN as usize];
    file.read_exact(&mut head).map_err(|_| damaged())?;
    let (magic, id) = head.split_at(MAGIC.len());
    if magic != MAGIC {
        return Err(damaged());
    }
    Ok(bound(label, id.try_into().map_err(|_| damaged())?))
}

/// Size of the content of a finished file that takes `on_disk` bytes.
pub(crate) fn content_len(on_disk: u64) -> Option<u64> {
    let slots = on_disk.checked_sub(HEADER_LEN)?;
    let rest = slots % SLOT_BYTES;
    let last = if rest == 0 { 0 } else { rest.checked_sub(PIECE_OVERHEAD).filter(|n| *n > 0)? };
    Some(slots / SLOT_BYTES * PIECE_BYTES as u64 + last)
}

/// Whether the file at `path` is in this format.
pub(crate) fn is_piece_file(path: &Path) -> bool {
    let mut magic = [0u8; MAGIC.len()];
    File::open(path).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && &magic == MAGIC
}

/// Name a file has until it is complete.
pub(crate) fn part_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".part");
    s.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const LEN: u64 = 2 * PIECE_BYTES as u64 + 5;

    fn key() -> StoreKey {
        crate::local_store::current_key().unwrap()
    }

    fn piece(i: u64) -> Vec<u8> {
        vec![i as u8 + 1; piece_len(LEN, i)]
    }

    #[test]
    fn pieces_arrive_in_any_order_and_missing_ones_are_known_after_a_restart() {
        let td = TempDir::new().unwrap();
        let path = td.path().join("f");
        let f = PieceFile::create(&path, &key(), "a", LEN).unwrap();
        f.write_piece(2, &piece(2)).unwrap();
        f.write_piece(0, &piece(0)).unwrap();
        drop(f);
        let f = PieceFile::resume(&path, &key(), "a", LEN).unwrap();
        assert_eq!(f.read_piece(0).unwrap(), piece(0));
        assert!(f.read_piece(1).is_err());
        assert_eq!(f.read_piece(2).unwrap(), piece(2));
        f.write_piece(1, &piece(1)).unwrap();
        f.sync().unwrap();
        let f = PieceFile::open(&path, &key(), "a").unwrap();
        assert_eq!(f.len(), LEN);
        assert!((0..3).all(|i| f.read_piece(i).unwrap() == piece(i)));
        assert!(f.read_piece(3).is_err());
        assert!(f.write_piece(1, b"short").is_err());
        assert!(!fs::read(&path).unwrap().windows(40).any(|w| w == [1u8; 40]));
    }

    #[test]
    fn pieces_cannot_be_moved_exchanged_or_cut_off() {
        let td = TempDir::new().unwrap();
        let write = |name: &str, label: &str| {
            let path = td.path().join(name);
            let f = PieceFile::create(&path, &key(), label, LEN).unwrap();
            (0..3).for_each(|i| f.write_piece(i, &piece(0)[..piece_len(LEN, i)]).unwrap());
            (path.clone(), fs::read(path).unwrap())
        };
        let (path, good) = write("a", "a");
        let (_, other) = write("b", "a");
        assert!(PieceFile::open(&path, &key(), "b").unwrap().read_piece(0).is_err());
        let slot = |i: usize| HEADER_LEN as usize + i * SLOT_BYTES as usize..HEADER_LEN as usize + (i + 1) * SLOT_BYTES as usize;
        let read = |bytes: &[u8], i: u64| {
            fs::write(&path, bytes).unwrap();
            PieceFile::open(&path, &key(), "a").and_then(|f| f.read_piece(i))
        };
        let mut moved = good.clone();
        moved.copy_within(slot(1), slot(0).start);
        assert!(read(&moved, 0).is_err());
        let mut mixed = good.clone();
        mixed[slot(0)].copy_from_slice(&other[slot(0)]);
        assert!(read(&mixed, 0).is_err());
        assert!(read(&good[..slot(1).end], 1).is_err(), "cut after a whole piece");
        assert!(read(&good, 1).is_ok());
        assert!(read(&good[..10], 0).is_err());
    }

    #[test]
    fn sizes() {
        let p = PIECE_BYTES as u64;
        for len in [1, p - 1, p, p + 1, 5 * p, 5 * p + 7] {
            let on_disk = HEADER_LEN + (0..piece_count(len)).map(|i| piece_len(len, i) as u64 + PIECE_OVERHEAD).sum::<u64>();
            assert_eq!(content_len(on_disk), Some(len));
        }
        assert_eq!(content_len(HEADER_LEN + PIECE_OVERHEAD), None);
        assert_eq!(content_len(3), None);
    }
}
