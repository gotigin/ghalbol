//! The newer version on a Mac whose app came from the website ([`crate::self_update`]). The App
//! Store brings its own, and allows no other way.
//!
//! The .dmg comes from [`crate::signed_release`]. The app in it has to carry the signature of this
//! one, because macOS ties the permissions and the Keychain to it, and is started once to see that it
//! runs here. Then the two apps change places, whole: a change inside would break the signature.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use crate::self_update::Stage;
use crate::signed_release::{self, READY, ready};
use crate::update_check::{Newer, from_app_store};

const FILE: &str = "ghalbol-macos.dmg";
const PROGRAM: &str = "Contents/MacOS/ghalbol-app";
/// In the waiting place.
const NEW: &str = "GhalBol.app";

/// This app, where it can be replaced: installed, and in a folder that this person may change.
/// `None` is also an app started right from the .dmg or from a place that macOS invented for it.
fn app() -> Option<PathBuf> {
    static APP: OnceLock<Option<PathBuf>> = OnceLock::new();
    APP.get_or_init(|| {
        if !crate::endpoint_guard::is_production() || from_app_store() {
            return None;
        }
        replaceable(&std::env::current_exe().ok()?)
    })
    .clone()
}

fn replaceable(exe: &Path) -> Option<PathBuf> {
    let app = exe.ancestors().nth(3)?;
    let invented = app.components().any(|part| part.as_os_str() == "AppTranslocation");
    let ours = app.extension()? == "app" && exe == app.join(PROGRAM);
    (ours && !invented && may_change(app) && may_change(app.parent()?)).then(|| app.to_path_buf())
}

fn may_change(path: &Path) -> bool {
    // SAFETY: a valid C string for the time of the call.
    c(path).is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
}

fn c(path: &Path) -> Result<CString, String> {
    CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())
}

fn waiting_place() -> Result<PathBuf, String> {
    let dirs = directories::BaseDirs::new().ok_or("no home folder")?;
    Ok(dirs.cache_dir().join("com.ghalbol.update"))
}

pub fn is_possible() -> bool {
    app().is_some()
}

pub fn download(newer: &Newer) -> Result<Stage, String> {
    let app = app().ok_or("not for this copy")?;
    let version = newer.version.as_deref().ok_or("no version")?;
    let place = waiting_place()?;
    if ready(&place).is_some_and(|(v, _)| v == version) {
        return Ok(Stage::Ready);
    }
    let sha256 = signed_release::get(version, FILE, &place)?;
    let image = place.join(FILE);
    let taken = take_out(&image, &place);
    let _ = fs::remove_file(&image);
    taken?;
    let new = place.join(NEW);
    signed_as(&new, &signature_of(&app)?)?;
    signed_release::runs_here(&new.join(PROGRAM), &place, version)?;
    signed_release::all_here(&place, version, &sha256)?;
    Ok(Stage::Ready)
}

pub fn install() -> Result<Stage, String> {
    install_whole(&waiting_place()?, &app().ok_or("not for this copy")?)?;
    Ok(Stage::Restart)
}

/// The new copy waits until this one has ended ([`crate::one_copy`]).
pub fn restart() -> Result<(), String> {
    let app = app().ok_or("not for this copy")?;
    crate::one_copy::closing();
    run(Command::new("/usr/bin/open").arg("-n").arg(app)).map(|_| ())
}

/// A version that was downloaded, but not installed before the app was closed.
pub(crate) fn finish_at_start(mine: &str) {
    use std::os::unix::process::CommandExt;
    let (Some(app), Ok(place)) = (app(), waiting_place()) else { return };
    if !signed_release::waits(&place, mine) {
        return;
    }
    match install_whole(&place, &app) {
        Ok(()) => {
            let e = Command::new(app.join(PROGRAM)).args(std::env::args_os().skip(1)).exec();
            crate::flow_log::warn("update", format!("the new version does not start: {e}"));
        }
        Err(e) => crate::flow_log::warn("update", e),
    }
}

fn run(command: &mut Command) -> Result<Output, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let done = command.output().map_err(|e| format!("{name}: {e}"))?;
    if done.status.success() {
        return Ok(done);
    }
    Err(format!("{name} failed: {}", String::from_utf8_lossy(&done.stderr).trim()))
}

/// The app in the .dmg, into `place`.
fn take_out(image: &Path, place: &Path) -> Result<(), String> {
    // Files that this app gets have the mark of a download (`LSFileQuarantineEnabled`), for which
    // macOS would ask the person and run the app from elsewhere. The signed list has said whose they are.
    not_a_download(image);
    let (disk, new) = (place.join("disk"), place.join(NEW));
    if new.exists() {
        fs::remove_dir_all(&new).map_err(|e| e.to_string())?;
    }
    fs::create_dir_all(&disk).map_err(|e| e.to_string())?;
    run(Command::new("/usr/bin/hdiutil")
        .args(["attach", "-quiet", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"])
        .arg(&disk)
        .arg(image))?;
    let copied = app_in(&disk).and_then(|app| run(Command::new("/usr/bin/ditto").arg(app).arg(&new)));
    let _ = run(Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&disk));
    let _ = fs::remove_dir(&disk);
    copied?;
    not_a_download(&new);
    Ok(())
}

fn app_in(disk: &Path) -> Result<PathBuf, String> {
    fs::read_dir(disk)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.join(PROGRAM).is_file())
        .ok_or_else(|| "the .dmg has no GhalBol".into())
}

fn not_a_download(path: &Path) {
    // Fails where there is no such mark.
    let _ = run(Command::new("/usr/bin/xattr").args(["-d", "-r", "com.apple.quarantine"]).arg(path));
}

/// Who signed `app`, in the words in which macOS remembers it ("designated requirement").
fn signature_of(app: &Path) -> Result<String, String> {
    let said = run(Command::new("/usr/bin/codesign").args(["-d", "-r-"]).arg(app))?;
    String::from_utf8_lossy(&said.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("designated => "))
        .map(str::to_owned)
        // Signed by nobody: only on the Mac that built it.
        .ok_or_else(|| "signature not found in this app".into())
}

fn signed_as(app: &Path, signature: &str) -> Result<(), String> {
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict", "-R"])
        .arg(format!("={signature}"))
        .arg(app))
    .map(|_| ())
}

/// The download can wait for days, and macOS may clear files out of a cache folder meanwhile, so the
/// signature is checked once more. What is no longer whole is fetched again.
fn install_whole(place: &Path, app: &Path) -> Result<(), String> {
    let whole = signature_of(app).and_then(|signature| signed_as(&place.join(NEW), &signature));
    if whole.is_err() {
        let _ = fs::remove_dir_all(place);
    }
    whole?;
    change_places(place, app)
}

/// The new app takes the place of this one, and the old one stays in `place`.
fn change_places(place: &Path, app: &Path) -> Result<(), String> {
    let new = place.join(NEW);
    if !new.join(PROGRAM).is_file() {
        return Err("the download is gone".into());
    }
    // First, so that the old version is never taken for a new one.
    fs::remove_file(place.join(READY)).map_err(|e| e.to_string())?;
    if swap(&new, app).is_ok() {
        return Ok(());
    }
    // The app is on another disk than the home folder.
    let beside = app.with_extension("new");
    let _ = fs::remove_dir_all(&beside);
    let done = run(Command::new("/usr/bin/ditto").arg(&new).arg(&beside)).and_then(|_| swap(&beside, app));
    let _ = fs::remove_dir_all(&beside);
    done
}

/// In one step, so that there is an app at any moment.
fn swap(a: &Path, b: &Path) -> Result<(), String> {
    let (a, b) = (c(a)?, c(b)?);
    // SAFETY: both are valid C strings for the time of the call.
    match unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Signed by nobody, as on any Mac without a certificate.
    fn app_at(app: &Path, says: &str) {
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        let program = app.join(PROGRAM);
        fs::write(&program, format!("#!/bin/sh\necho '{says}'\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            "<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>com.ghalbol.test</string>\
             <key>CFBundleExecutable</key><string>ghalbol-app</string></dict></plist>",
        )
        .unwrap();
        run(Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(app)).unwrap();
    }

    fn marked(path: &Path) -> bool {
        run(Command::new("/usr/bin/xattr").args(["-p", "com.apple.quarantine"]).arg(path)).is_ok()
    }

    #[test]
    fn the_app_of_the_dmg_takes_the_place_of_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let (old, place) = (dir.path().join("My GhalBol.app"), dir.path().join("place"));
        app_at(&old, "GhalBol 1.4.0");
        app_at(&dir.path().join("new/GhalBol.app"), "GhalBol 1.5.0");
        fs::create_dir_all(&place).unwrap();
        let image = place.join(FILE);
        let mut pack = Command::new("/usr/bin/hdiutil");
        pack.args(["create", "-quiet", "-srcfolder"]).arg(dir.path().join("new")).arg(&image);
        run(&mut pack).unwrap();
        let mark = ["-w", "com.apple.quarantine", "0081;00000000;GhalBol;"];
        run(Command::new("/usr/bin/xattr").args(mark).arg(&image)).unwrap();
        assert!(marked(&image));

        take_out(&image, &place).unwrap();
        let new = place.join(NEW);
        assert!(!marked(&new) && !marked(&new.join(PROGRAM)) && !place.join("disk").exists());
        signed_as(&new, "identifier \"com.ghalbol.test\"").unwrap();
        assert!(signed_as(&new, "identifier \"com.ghalbol\"").is_err());
        assert!(signature_of(&new).is_err(), "signed by nobody");
        signed_release::runs_here(&new.join(PROGRAM), &place, "1.5.0").unwrap();

        fs::write(place.join(READY), "1.5.0 ab").unwrap();
        change_places(&place, &old).unwrap();
        signed_release::runs_here(&old.join(PROGRAM), &place, "1.5.0").unwrap();
        signed_release::runs_here(&new.join(PROGRAM), &place, "1.4.0").unwrap();
        // Not back again.
        assert!(change_places(&place, &old).is_err());

        fs::write(new.join("Contents/more"), "changed later").unwrap();
        assert!(signed_as(&new, "identifier \"com.ghalbol.test\"").is_err());
    }

    #[test]
    fn only_an_installed_app_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("GhalBol.app");
        app_at(&app, "");
        assert_eq!(replaceable(&app.join(PROGRAM)), Some(app.clone()));
        assert_eq!(replaceable(&dir.path().join("target/debug/ghalbol-app")), None);
        let invented = dir.path().join("AppTranslocation/1/d/GhalBol.app");
        app_at(&invented, "");
        assert_eq!(replaceable(&invented.join(PROGRAM)), None);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        assert_eq!(replaceable(&app.join(PROGRAM)), None);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    }
}
