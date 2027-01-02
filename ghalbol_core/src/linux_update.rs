//! The newer version on Linux, where no store brings it ([`crate::self_update`]).
//!
//! Every release on GitHub has a small list, `ghalbol-update.txt`, with the version and the SHA-256
//! of each file, signed with a key that lies only on the release computer
//! (`scripts/linux/sign_update.sh`). Nothing is installed without that signature, whoever serves the
//! files, and nothing that is not newer than this copy.
//!
//! - The archive, installed by `install.sh` in the home folder: unpacked beside the old one, started
//!   once to see that it runs here, then the two folders change places.
//! - The .deb and the .rpm: the system's own package manager installs the file, after the system has
//!   asked for the administrator's password.
//! - Arch Linux: pacman and the AUR bring new versions, so the app only says that there is one.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use sha2::{Digest, Sha256};

use crate::self_update::{Stage, set};
use crate::update_check::{Newer, newer_of};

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
const PROGRAM: &str = "ghalbol-app";
/// In the waiting place: what is complete there, and what does not run on this computer.
const READY: &str = "ready";
const REFUSED: &str = "refused";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Archive,
    Deb,
    Rpm,
}

impl Kind {
    fn file(self) -> &'static str {
        match self {
            Kind::Archive => "ghalbol-linux-x64.tar.gz",
            Kind::Deb => "ghalbol-linux-x64.deb",
            Kind::Rpm => "ghalbol-linux-x64.rpm",
        }
    }
}

/// How this copy was installed. `None`: by something else, which also updates it.
fn kind() -> Option<Kind> {
    static KIND: OnceLock<Option<Kind>> = OnceLock::new();
    *KIND.get_or_init(|| {
        if !crate::endpoint_guard::is_production() || !cfg!(target_arch = "x86_64") {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        if installed_folder(&exe).is_some() {
            return Some(Kind::Archive);
        }
        if !exe.starts_with("/usr/lib/ghalbol") || !succeeds(Command::new("pkexec").arg("--version")) {
            return None;
        }
        if succeeds(Command::new("dpkg-query").arg("-S").arg(&exe)) {
            Some(Kind::Deb)
        } else if succeeds(Command::new("rpm").arg("-qf").arg(&exe)) {
            Some(Kind::Rpm)
        } else {
            None
        }
    })
}

/// The folder that `install.sh` made. A folder unpacked elsewhere may hold other things of the
/// person's, so that one is left alone.
fn installed_folder(exe: &Path) -> Option<PathBuf> {
    let folder = exe.parent()?;
    let lib = Path::new(&std::env::var_os("HOME")?).join(".local/lib");
    (exe.file_name()? == PROGRAM
        && folder == lib.join("ghalbol")
        && folder.join("install-manifest.env").is_file())
    .then(|| folder.to_path_buf())
}

fn succeeds(command: &mut Command) -> bool {
    command.env("LC_ALL", "C").output().is_ok_and(|o| o.status.success())
}

/// Where the download waits. For the archive beside the app, because folders change places only on
/// one disk.
fn waiting_place(kind: Kind) -> Result<PathBuf, String> {
    match kind {
        Kind::Archive => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let folder = installed_folder(&exe).ok_or("not installed in the home folder")?;
            Ok(folder.with_file_name("ghalbol.update"))
        }
        Kind::Deb | Kind::Rpm => {
            let dirs = directories::BaseDirs::new().ok_or("no home folder")?;
            Ok(dirs.cache_dir().join("com.ghalbol.update"))
        }
    }
}

pub fn is_possible() -> bool {
    kind().is_some()
}

pub fn download(newer: &Newer) -> Result<Stage, String> {
    let kind = kind().ok_or("not for this package")?;
    let version = newer.version.as_deref().ok_or("no version")?;
    let place = waiting_place(kind)?;
    if kind == Kind::Archive && ready(&place).is_some_and(|(v, _)| v == version) {
        return Ok(Stage::Ready);
    }
    if fs::read_to_string(place.join(REFUSED)).is_ok_and(|v| v == version) {
        return Err(format!("{version} does not run here"));
    }
    let web = Web { base: format!("{RELEASES}/v{version}"), key: SIGNED_BY };
    let sha256 = web.signed_sum(version, kind.file())?;
    fs::create_dir_all(&place).map_err(|e| format!("{}: {e}", place.display()))?;
    let file = place.join(kind.file());
    web.fetch(kind.file(), &sha256, &file, &|percent| set(Stage::Downloading(Some(percent))))?;
    if kind == Kind::Archive {
        let unpacked = unpack(&file, &place, version);
        let _ = fs::remove_file(&file);
        unpacked?;
    }
    // SAFETY: plain call. The note comes after everything it speaks of is on the disk.
    unsafe { libc::sync() };
    fs::write(place.join(READY), format!("{version} {sha256}")).map_err(|e| e.to_string())?;
    Ok(Stage::Ready)
}

pub fn install() -> Result<Stage, String> {
    let kind = kind().ok_or("not for this package")?;
    let place = waiting_place(kind)?;
    match kind {
        Kind::Archive => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let folder = installed_folder(&exe).ok_or("not installed in the home folder")?;
            change_places(&place, &folder)?;
            Ok(Stage::Restart)
        }
        Kind::Deb | Kind::Rpm => {
            let (_, sha256) = ready(&place).ok_or("the download is gone")?;
            install_package(kind, &place.join(kind.file()), &sha256)
        }
    }
}

/// The new copy waits until this one has ended ([`crate::one_copy`]).
pub fn restart() -> Result<(), String> {
    let program = match kind().ok_or("not for this package")? {
        Kind::Archive => Path::new(&std::env::var_os("HOME").ok_or("no home folder")?)
            .join(".local/lib/ghalbol")
            .join(PROGRAM),
        Kind::Deb | Kind::Rpm => Path::new("/usr/lib/ghalbol").join(PROGRAM),
    };
    crate::one_copy::closing();
    Command::new(program).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// A version that was downloaded, but not installed before the app was closed.
pub(crate) fn finish_at_start(mine: &str) {
    use std::os::unix::process::CommandExt;
    let Some(kind) = kind() else { return };
    let Ok(place) = waiting_place(kind) else { return };
    if !place.exists() {
        return;
    }
    let waits = ready(&place).is_some_and(|(version, _)| newer_of(mine, &version).is_some());
    if waits && kind == Kind::Archive {
        match install() {
            Ok(_) => {
                // `current_exe` is in the other folder now.
                let program = place.with_file_name("ghalbol").join(PROGRAM);
                let e = Command::new(program).args(std::env::args_os().skip(1)).exec();
                crate::flow_log::warn("update", format!("the new version does not start: {e}"));
            }
            Err(e) => crate::flow_log::warn("update", e),
        }
        return;
    }
    let refused = fs::read_to_string(place.join(REFUSED)).is_ok_and(|v| newer_of(mine, &v).is_some());
    if !waits && !refused {
        // The version before this one, or a download that is no longer news.
        let _ = fs::remove_dir_all(&place);
    }
}

/// The version that waits in `place`, and the SHA-256 of its file.
fn ready(place: &Path) -> Option<(String, String)> {
    let note = fs::read_to_string(place.join(READY)).ok()?;
    note.split_once(' ').map(|(version, sha256)| (version.to_owned(), sha256.to_owned()))
}

// --- From the web -----------------------------------------------------------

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

// --- Installing -------------------------------------------------------------

/// The archive holds one folder, `ghalbol`.
fn unpack(archive: &Path, place: &Path, version: &str) -> Result<(), String> {
    let folder = place.join("ghalbol");
    if folder.exists() {
        fs::remove_dir_all(&folder).map_err(|e| e.to_string())?;
    }
    let tar = Command::new("tar").arg("-xzf").arg(archive).arg("-C").arg(place).output();
    let tar = tar.map_err(|e| format!("tar: {e}"))?;
    if !tar.status.success() {
        return Err(format!("unpacking failed: {}", String::from_utf8_lossy(&tar.stderr).trim()));
    }
    // A system that is too old for it, or a missing library, shows here and not after the change.
    let said = Command::new(folder.join(PROGRAM)).arg("--version").output().map_err(|e| e.to_string())?;
    if !said.status.success() || String::from_utf8_lossy(&said.stdout).trim() != format!("GhalBol {version}") {
        let _ = fs::write(place.join(REFUSED), version);
        return Err(format!(
            "the new version does not run here: {}",
            String::from_utf8_lossy(&said.stderr).trim()
        ));
    }
    Ok(())
}

/// The new folder takes the place of the app, and the old one stays in `place`.
fn change_places(place: &Path, folder: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let new = place.join("ghalbol");
    if !new.join(PROGRAM).is_file() {
        return Err("the download is gone".into());
    }
    // First, so that the old version is never taken for a new one.
    fs::remove_file(place.join(READY)).map_err(|e| e.to_string())?;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let (a, b) = (c(&new)?, c(folder)?);
    // In one step, so that there is an app at any moment.
    // SAFETY: both are valid C strings for the time of the call.
    let done = unsafe {
        libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_EXCHANGE)
    };
    if done == 0 {
        return Ok(());
    }
    // Some file systems cannot do that.
    let old = place.join("old");
    let _ = fs::remove_dir_all(&old);
    fs::rename(folder, &old).map_err(|e| e.to_string())?;
    fs::rename(&new, folder).map_err(|e| {
        let _ = fs::rename(&old, folder);
        e.to_string()
    })
}

/// `$1` the file, `$2` its SHA-256. The copy is out of reach of other programs of this person, so
/// what is checked is what is installed.
const AS_ADMINISTRATOR: &str = r#"set -e
folder="$(mktemp -d)"
trap 'rm -rf "$folder"' EXIT
chmod 755 "$folder"
file="$folder/$(basename "$1")"
cp -- "$1" "$file"
chmod 644 "$file"
echo "$2  $file" | sha256sum -c --quiet -
case "$file" in
  *.deb) DEBIAN_FRONTEND=noninteractive apt-get install -y "$file" ;;
  *)
    if command -v dnf >/dev/null; then dnf install -y "$file"
    elif command -v zypper >/dev/null; then zypper -n install --allow-unsigned-rpm "$file"
    else rpm -U "$file"; fi ;;
esac
"#;

fn install_package(kind: Kind, file: &Path, sha256: &str) -> Result<Stage, String> {
    /// pkexec: the person closed the question for the password.
    const SAID_NO: i32 = 126;
    debug_assert!(kind != Kind::Archive);
    let done = Command::new("pkexec")
        .args(["/bin/sh", "-c", AS_ADMINISTRATOR, "ghalbol-update"])
        .arg(file)
        .arg(sha256)
        .output()
        .map_err(|e| format!("pkexec: {e}"))?;
    match done.status.code() {
        Some(0) => {
            let _ = fs::remove_dir_all(file.parent().unwrap_or(file));
            Ok(Stage::Restart)
        }
        Some(SAID_NO) => Ok(Stage::Ready),
        _ => Err(format!("installing failed: {}", String::from_utf8_lossy(&done.stderr).trim())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;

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

    fn app(folder: &Path, says: &str) {
        fs::create_dir_all(folder).unwrap();
        let program = folder.join(PROGRAM);
        fs::write(&program, format!("#!/bin/sh\necho '{says}'\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_version_that_runs_takes_the_place_of_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, place) = (dir.path().join("ghalbol"), dir.path().join("ghalbol.update"));
        app(&folder, "GhalBol 1.4.0");
        app(&dir.path().join("new/ghalbol"), "GhalBol 1.5.0");
        fs::create_dir_all(&place).unwrap();
        let archive = place.join("a.tar.gz");
        let mut pack = Command::new("tar");
        pack.arg("-czf").arg(&archive).arg("-C").arg(dir.path().join("new")).arg("ghalbol");
        assert!(pack.status().unwrap().success());

        assert!(unpack(&archive, &place, "1.6.0").is_err());
        assert_eq!(fs::read_to_string(place.join(REFUSED)).unwrap(), "1.6.0");
        unpack(&archive, &place, "1.5.0").unwrap();
        fs::write(place.join(READY), "1.5.0 ab").unwrap();
        change_places(&place, &folder).unwrap();
        assert!(fs::read_to_string(folder.join(PROGRAM)).unwrap().contains("1.5.0"));
        assert!(fs::read_to_string(place.join("ghalbol").join(PROGRAM)).unwrap().contains("1.4.0"));
        assert_eq!(ready(&place), None);
        // Not back again.
        assert!(change_places(&place, &folder).is_err());
    }
}
