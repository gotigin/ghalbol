//! Files of a release that the app itself gets, where no store brings them: Linux
//! ([`crate::linux_update`]) and the Mac ([`crate::mac_update`]).
//!
//! Every release on GitHub has a small list, `ghalbol-update.txt`, with the version and the SHA-256
//! of each file, signed with a key that lies only on the release computer
//! (`scripts/linux/sign_update.sh`). Nothing is used without that signature, whoever serves the files.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use sha2::{Digest, Sha256};

use crate::self_update::{Stage, set};
use crate::update_check::newer_of;

/// The public half of the key that signs the lists.
const SIGNED_BY: &str = "af348a182b731eafac625522bedb219727ec24d55a3884d3fd17370599cb0b53";
const RELEASES: &str = "https://github.com/gotigin/ghalbol/releases/download";
const LIST: &str = "ghalbol-update.txt";
const FIRST_LINE: &str = "ghalbol-update 1";
/// Far more than a package has.
const MAX_BYTES: u64 = 500 * 1024 * 1024;
/// One question. A longer download goes on where it stopped.
const ONE_TRY: Duration = Duration::from_secs(120);
const TRIES_WITHOUT_A_BYTE: u32 = 3;
/// In the waiting place: what is complete there, and what does not run on this computer.
pub(crate) const READY: &str = "ready";
pub(crate) const REFUSED: &str = "refused";

/// The version that waits in `place`, and the SHA-256 of its file.
pub(crate) fn ready(place: &Path) -> Option<(String, String)> {
    let note = fs::read_to_string(place.join(READY)).ok()?;
    note.split_once(' ').map(|(version, sha256)| (version.to_owned(), sha256.to_owned()))
}

/// Runs on this computer and is what it says it is: the new program is asked for its version.
pub(crate) fn runs_here(program: &Path, place: &Path, version: &str) -> Result<(), String> {
    let said = Command::new(program).arg("--version").output().map_err(|e| e.to_string())?;
    if said.status.success() && String::from_utf8_lossy(&said.stdout).trim() == format!("GhalBol {version}") {
        return Ok(());
    }
    let _ = fs::write(place.join(REFUSED), version);
    Err(format!("the new version does not run here: {}", String::from_utf8_lossy(&said.stderr).trim()))
}

/// A file of the release, whole and ours, into `place`. Gives its SHA-256.
pub(crate) fn get(version: &str, file: &str, place: &Path) -> Result<String, String> {
    if fs::read_to_string(place.join(REFUSED)).is_ok_and(|v| v == version) {
        return Err(format!("{version} does not run here"));
    }
    let web = Web { base: format!("{RELEASES}/v{version}"), key: SIGNED_BY };
    let sha256 = web.signed_sum(version, file)?;
    fs::create_dir_all(place).map_err(|e| format!("{}: {e}", place.display()))?;
    web.fetch(file, &sha256, &place.join(file), &|percent| set(Stage::Downloading(Some(percent))))?;
    Ok(sha256)
}

/// Notes that everything of `version` is in `place`.
pub(crate) fn all_here(place: &Path, version: &str, sha256: &str) -> Result<(), String> {
    // SAFETY: plain call. The note comes after everything it speaks of is on the disk.
    unsafe { libc::sync() };
    fs::write(place.join(READY), format!("{version} {sha256}")).map_err(|e| e.to_string())
}

/// At the start: whether a version newer than `mine` waits in `place`. Clears away what is no news.
pub(crate) fn waits(place: &Path, mine: &str) -> bool {
    if !place.exists() {
        return false;
    }
    let waits = ready(place).is_some_and(|(version, _)| newer_of(mine, &version).is_some());
    let refused = fs::read_to_string(place.join(REFUSED)).is_ok_and(|v| newer_of(mine, &v).is_some());
    if !waits && !refused {
        let _ = fs::remove_dir_all(place);
    }
    waits
}

struct Web<'a> {
    base: String,
    key: &'a str,
}

impl Web<'_> {
    fn client() -> Result<reqwest::blocking::Client, String> {
        use crate::reachability::{HttpDial, build_reqwest_blocking_client, tor_in_use};
        let dial = tor_in_use().map_or(HttpDial::Direct, HttpDial::Socks);
        build_reqwest_blocking_client(dial, "github.com", false, None)
    }

    /// The SHA-256 of `file` in the signed list of `version`.
    fn signed_sum(&self, version: &str, file: &str) -> Result<String, String> {
        let answer = Self::client()?
            .get(format!("{}/{LIST}", self.base))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?;
        let mut list = String::new();
        answer.take(16 * 1024).read_to_string(&mut list).map_err(|e| e.to_string())?;
        sum_in(&list, self.key, version, file)
    }

    /// `file` into `to`, if it is the one of the list.
    fn fetch(&self, file: &str, sha256: &str, to: &Path, progress: &dyn Fn(u8)) -> Result<(), String> {
        if to.is_file() && sum_of(to).is_ok_and(|sum| sum == sha256) {
            return Ok(());
        }
        let part = to.with_extension("part");
        let client = Self::client()?;
        let mut idle = 0;
        loop {
            let before = fs::metadata(&part).map_or(0, |m| m.len());
            match self.fetch_on(&client, file, &part, before, progress) {
                Ok(()) => break,
                Err(e) => {
                    let after = fs::metadata(&part).map_or(0, |m| m.len());
                    idle = if after > before { 0 } else { idle + 1 };
                    if idle >= TRIES_WITHOUT_A_BYTE {
                        return Err(e);
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
        if sum_of(&part)? != sha256 {
            let _ = fs::remove_file(&part);
            return Err(format!("{file} is not the file of the signed list"));
        }
        fs::rename(&part, to).map_err(|e| e.to_string())
    }

    fn fetch_on(
        &self,
        client: &reqwest::blocking::Client,
        file: &str,
        part: &Path,
        have: u64,
        progress: &dyn Fn(u8),
    ) -> Result<(), String> {
        let mut question = client.get(format!("{}/{file}", self.base)).timeout(ONE_TRY);
        if have > 0 {
            question = question.header("Range", format!("bytes={have}-"));
        }
        let mut answer = question.send().map_err(|e| e.to_string())?;
        // All of it was there already, or the file on the server is another one: the sum decides.
        if have > 0 && answer.status().as_u16() == 416 {
            return Ok(());
        }
        answer = answer.error_for_status().map_err(|e| e.to_string())?;
        let goes_on = answer.status().as_u16() == 206;
        let mut out = File::options()
            .create(true)
            .append(goes_on)
            .write(true)
            .truncate(!goes_on)
            .open(part)
            .map_err(|e| format!("{}: {e}", part.display()))?;
        let mut got = if goes_on { have } else { 0 };
        let whole = answer.content_length().map(|rest| got + rest);
        let mut bytes = vec![0u8; 64 * 1024];
        loop {
            let n = answer.read(&mut bytes).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.write_all(&bytes[..n]).map_err(|e| e.to_string())?;
            got += n as u64;
            if got > MAX_BYTES {
                return Err(format!("{file} is too large"));
            }
            if let Some(whole) = whole.filter(|w| *w > 0) {
                progress((got * 100 / whole).min(100) as u8);
            }
        }
        match whole {
            Some(whole) if got < whole => Err("the download stopped early".into()),
            _ => Ok(()),
        }
    }
}

fn sum_of(file: &Path) -> Result<String, String> {
    let mut file = File::open(file).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut bytes = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut bytes).map_err(|e| e.to_string())? {
            0 => return Ok(hex::encode(hash.finalize())),
            n => hash.update(&bytes[..n]),
        }
    }
}

/// ```text
/// ghalbol-update 1
/// version 1.5.0
/// <SHA-256>  ghalbol-linux-x64.deb
/// signature <of everything above this line, Ed25519, Base64>
/// ```
fn sum_in(list: &str, key: &str, version: &str, file: &str) -> Result<String, String> {
    let (said, signature) = list.rsplit_once("signature ").ok_or("the list is not signed")?;
    let key: [u8; 32] = hex::decode(key).ok().and_then(|k| k.try_into().ok()).ok_or("no key")?;
    let signature: [u8; 64] =
        B64.decode(signature.trim()).ok().and_then(|s| s.try_into().ok()).ok_or("no signature")?;
    ed25519_dalek::VerifyingKey::from_bytes(&key)
        .and_then(|key| key.verify_strict(said.as_bytes(), &ed25519_dalek::Signature::from_bytes(&signature)))
        .map_err(|_| "the signature of the list is not ours")?;
    let mut lines = said.lines();
    if lines.next() != Some(FIRST_LINE) || lines.next().and_then(|l| l.strip_prefix("version ")) != Some(version) {
        return Err(format!("the list is not the one of {version}"));
    }
    lines
        .filter_map(|line| line.split_once("  "))
        .find(|(_, name)| *name == file)
        .map(|(sum, _)| sum.to_owned())
        .ok_or_else(|| format!("the list has no {file}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    fn signed(said: &str) -> (String, String) {
        let key = SigningKey::from_bytes(&[7; 32]);
        let signature = B64.encode(key.sign(said.as_bytes()).to_bytes());
        (format!("{said}signature {signature}\n"), hex::encode(key.verifying_key().as_bytes()))
    }

    #[test]
    fn the_key_of_the_releases_is_a_key() {
        let key: [u8; 32] = hex::decode(SIGNED_BY).unwrap().try_into().unwrap();
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&key).is_ok());
    }

    #[test]
    fn only_a_list_with_our_signature_counts() {
        let (list, key) = signed("ghalbol-update 1\nversion 1.5.0\nab12  a.deb\ncd34  a.rpm\n");
        assert_eq!(sum_in(&list, &key, "1.5.0", "a.rpm").unwrap(), "cd34");
        assert!(sum_in(&list, &key, "1.5.0", "a.zip").is_err());
        // An older list, signed by us, cannot be served as a newer one.
        assert!(sum_in(&list, &key, "1.6.0", "a.rpm").is_err());
        assert!(sum_in(&list.replace("cd34", "ee34"), &key, "1.5.0", "a.rpm").is_err());
        assert!(sum_in(&list, SIGNED_BY, "1.5.0", "a.rpm").is_err());
        assert!(sum_in("ghalbol-update 1\nversion 1.5.0\ncd34  a.rpm\n", &key, "1.5.0", "a.rpm").is_err());
    }

    /// Serves `file`, but ends every connection after `part` bytes.
    fn server(file: Vec<u8>, part: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let mut lines = BufReader::new(client.try_clone().unwrap()).lines();
                let mut from = 0;
                while let Some(Ok(line)) = lines.next().filter(|l| l.as_ref().is_ok_and(|l| !l.is_empty())) {
                    if let Some(range) = line.to_lowercase().strip_prefix("range: bytes=") {
                        from = range.trim_end_matches('-').parse().unwrap();
                    }
                }
                let rest = &file[from..];
                let status = if from > 0 { "206 Partial Content" } else { "200 OK" };
                let mut client = client;
                let _ = write!(
                    client,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    rest.len()
                );
                let _ = client.write_all(&rest[..rest.len().min(part)]);
            }
        });
        format!("http://{address}")
    }

    #[test]
    fn a_download_goes_on_after_a_break_and_a_wrong_file_is_refused() {
        let file: Vec<u8> = (0..250_000u32).map(|n| (n % 251) as u8).collect();
        let sum = hex::encode(Sha256::digest(&file));
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a.deb");
        let web = Web { base: server(file.clone(), 100_000), key: "" };
        let shown = std::cell::Cell::new(0);
        web.fetch("a.deb", &sum, &to, &|p| shown.set(p)).unwrap();
        assert_eq!(fs::read(&to).unwrap(), file);
        assert_eq!(shown.get(), 100);

        let other = dir.path().join("b.deb");
        let web = Web { base: server(file, usize::MAX), key: "" };
        assert!(web.fetch("b.deb", &"0".repeat(64), &other, &|_| {}).is_err());
        assert!(!other.exists() && !other.with_extension("part").exists());
    }
}
