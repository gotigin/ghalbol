//! The newer version on Linux, where no store brings it ([`crate::self_update`]).
//!
//! The files come from [`crate::signed_release`], and nothing is installed that is not newer than this
//! copy.
//!
//! - The archive, installed by `install.sh` in the home folder: unpacked beside the old one, started
//!   once to see that it runs here, then the two folders change places.
//! - The .deb and the .rpm: the system's own package manager installs the file, after the system has
//!   asked for the administrator's password.
//! - Arch Linux: pacman and the AUR bring new versions, so the app only says that there is one.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::self_update::Stage;
use crate::signed_release::{self, READY, ready};
use crate::update_check::Newer;

const PROGRAM: &str = "ghalbol-app";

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
    let sha256 = signed_release::get(version, kind.file(), &place)?;
    if kind == Kind::Archive {
        let file = place.join(kind.file());
        let unpacked = unpack(&file, &place, version);
        let _ = fs::remove_file(&file);
        unpacked?;
    }
    signed_release::all_here(&place, version, &sha256)?;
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
    if signed_release::waits(&place, mine) && kind == Kind::Archive {
        match install() {
            Ok(_) => {
                // `current_exe` is in the other folder now.
                let program = place.with_file_name("ghalbol").join(PROGRAM);
                let e = Command::new(program).args(std::env::args_os().skip(1)).exec();
                crate::flow_log::warn("update", format!("the new version does not start: {e}"));
            }
            Err(e) => crate::flow_log::warn("update", e),
        }
    }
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
    signed_release::runs_here(&folder.join(PROGRAM), place, version)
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
    use crate::signed_release::REFUSED;
    use std::os::unix::fs::PermissionsExt;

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
