//! What the app installs on a Linux desktop: login start, menu entry, icon.

use std::path::Path;
use std::sync::OnceLock;

/// Freedesktop app ids are reverse-DNS tokens — reject anything that could confuse D-Bus / gtk-launch.
fn app_id_is_safe(app_id: &str) -> bool {
    let t = app_id.trim();
    if t.is_empty() || t.len() > 128 {
        return false;
    }
    t.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// Freedesktop `Exec=` quoting (spaces / reserved shell metacharacters).
fn desktop_exec_quoted(path: &Path) -> String {
    let s = path.display().to_string();
    if s.bytes().any(|b| b == b' ' || b == b'\t' || b == b'"' || b == b'\\' || b == b'$' || b == b'`')
    {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        s
    }
}

fn desktop_entry_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', " ").replace('\r', "")
}

/// Sprint / isolated tours must not write into the owner's real autostart or spam
/// session-bus banners (Xvfb shares `XDG_RUNTIME_DIR` with the login session).
pub(crate) fn skip_desktop_integration() -> bool {
    if std::env::var_os("GHALBOL_SKIP_DESKTOP_INSTALL").is_some_and(|v| v != "0") {
        return true;
    }
    harness_desktop_env(
        &std::env::var("GHALBOL_COORD_URLS").unwrap_or_default(),
        &std::env::var("GHALBOL_DELIVERY_URL").unwrap_or_default(),
        &std::env::var("HOME").unwrap_or_default(),
    )
}

/// Tour-harness fingerprints: coord / delivery on the loopback discard port 9
/// (dead-end URLs), or a throwaway HOME. Kept narrow on purpose — a real user's
/// HOME (`/home/sprinter`) or a developer's local coord on port 9000 keeps the
/// desktop integration.
fn harness_desktop_env(coord: &str, delivery: &str, home: &str) -> bool {
    let dead_end = |url: &str| {
        ["127.0.0.1:9", "localhost:9"].iter().any(|host| {
            url.match_indices(host)
                .any(|(i, m)| !url[i + m.len()..].starts_with(|c: char| c.is_ascii_digit()))
        })
    };
    if dead_end(coord) || dead_end(delivery) {
        return true;
    }
    if home.contains("/tmp/") || home.contains("/Internal/sprint") {
        return true;
    }
    // Throwaway HOME folders the tour scripts make (a whole path component).
    home.split('/').any(|part| {
        ["fakehome", "ghalbol-home", "home-empty", "home-ghalbol", "home-fresh"]
            .iter()
            .any(|marker| part.starts_with(marker))
    })
}

fn skip_desktop_install() -> bool {
    skip_desktop_integration()
}

const ICON: &[u8] = include_bytes!("../../apps/ghalbol/resources/icon_128.png");

/// The app's icon as a file, for notices of a copy that is not installed. Empty if there is none.
pub(crate) fn icon_file() -> String {
    static FILE: OnceLock<String> = OnceLock::new();
    FILE.get_or_init(|| {
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) else {
            return String::new();
        };
        let dir = Path::new(&dir).join("ghalbol");
        let file = dir.join("icon.png");
        let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, ICON));
        written.map(|()| file.display().to_string()).unwrap_or_default()
    })
    .clone()
}

/// The class Makepad gives the window: the name the program was started by.
fn window_class() -> String {
    let started_as = std::env::args_os().next().unwrap_or_default();
    let name = Path::new(&started_as).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// A .deb, .rpm or Arch package brings the menu entry and the icon itself, and takes them away again.
/// Entries in the home folder would stay behind, and hide those of the package.
fn has_its_own_menu_entry(exe: &Path) -> bool {
    exe.starts_with("/usr/lib/ghalbol")
}

/// Login autostart and a menu entry for this binary. One process: the app itself.
///
/// Release builds only: the app installs its compile-time profile into core at startup, and a
/// development build (or a library caller that installed none) never writes autostart, the
/// menu entry or the `ghalbol://` handler — a dev binary must not start at every login, nor
/// take invitation links away from the installed release app.
pub fn install_user_autostart() {
    if !crate::endpoint_guard::is_production() || skip_desktop_install() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Ok(home) = std::env::var("HOME") else {
        return;
    };
    let app_id = crate::host::default_app_namespace();
    if !app_id_is_safe(&app_id) {
        return;
    }
    let label = crate::desktop_notice::app_label();
    let packaged = has_its_own_menu_entry(&exe);
    // Install a Freedesktop icon so the dock / app menu show Ghal Bol, not a generic glyph.
    let icon_dir = std::path::PathBuf::from(format!(
        "{home}/.local/share/icons/hicolor/128x128/apps"
    ));
    if !packaged && std::fs::create_dir_all(&icon_dir).is_ok() {
        let icon_path = icon_dir.join(format!("{app_id}.png"));
        let _ = std::fs::write(&icon_path, ICON);
    }
    // Quote Exec so paths with spaces (or desktop reserved chars) stay one argv token.
    let exe_q = desktop_exec_quoted(&exe);
    // Without the program, a package that was removed, nothing starts and nothing complains.
    let exe_try = desktop_entry_escape(&exe.display().to_string());
    let label_safe = desktop_entry_escape(&label);
    // Ties the window to this entry: its name and icon in the dock and on notices.
    let class = desktop_entry_escape(&window_class());
    let autostart = format!(
        "[Desktop Entry]\nType=Application\nName={label_safe}\nTryExec={exe_try}\nExec={exe_q}\nIcon={app_id}\nStartupNotify=true\nX-GNOME-Autostart-enabled=true\n",
    );
    let applications = format!(
        "[Desktop Entry]\nType=Application\nName={label_safe}\nExec={exe_q} %u\nIcon={app_id}\nStartupNotify=true\nStartupWMClass={class}\nMimeType=x-scheme-handler/ghalbol;\n",
    );
    let auto_dir = std::path::PathBuf::from(format!("{home}/.config/autostart"));
    let apps_dir = std::path::PathBuf::from(format!("{home}/.local/share/applications"));
    if std::fs::create_dir_all(&auto_dir).is_ok() {
        let _ = std::fs::write(auto_dir.join(format!("{app_id}.desktop")), autostart);
    }
    if !packaged && std::fs::create_dir_all(&apps_dir).is_ok() {
        let file = apps_dir.join(format!("{app_id}.desktop"));
        let _ = std::fs::write(&file, applications);
        let _ = std::process::Command::new("xdg-mime")
            .args(["default", &format!("{app_id}.desktop"), "x-scheme-handler/ghalbol"])
            .status();
        let _ = std::process::Command::new("gtk-update-icon-cache")
            .args(["-f", &format!("{home}/.local/share/icons/hicolor")])
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_id_is_safe_rejects_injection_shapes() {
        assert!(app_id_is_safe("com.ghalbol.debug"));
        assert!(!app_id_is_safe(""));
        assert!(!app_id_is_safe("com.ghalbol;rm -rf /"));
        assert!(!app_id_is_safe("../evil"));
        assert!(!app_id_is_safe(&"a".repeat(200)));
    }

    #[test]
    fn desktop_exec_quotes_paths_with_spaces() {
        let plain = desktop_exec_quoted(Path::new("/opt/ghalbol/bin"));
        assert_eq!(plain, "/opt/ghalbol/bin");
        let spaced = desktop_exec_quoted(Path::new("/opt/Ghal Bol/bin"));
        assert_eq!(spaced, "\"/opt/Ghal Bol/bin\"");
        assert_eq!(desktop_entry_escape("A\nB"), "A B");
    }

    #[test]
    fn only_a_system_package_has_its_own_menu_entry() {
        assert!(has_its_own_menu_entry(Path::new("/usr/lib/ghalbol/ghalbol-app")));
        assert!(!has_its_own_menu_entry(Path::new("/home/a/.local/lib/ghalbol/ghalbol-app")));
    }

    #[test]
    fn tour_harness_env_skips_desktop_integration() {
        // Dead-end coord / delivery on the loopback discard port (tour scripts).
        assert!(harness_desktop_env(r#"["http://127.0.0.1:9"]"#, "", "/home/a"));
        assert!(harness_desktop_env("", "ws://127.0.0.1:9", "/home/a"));
        assert!(harness_desktop_env("", "ws://localhost:9/", "/home/a"));
        // Throwaway HOMEs.
        assert!(harness_desktop_env("", "", "/tmp/ghalbol-home-xyz"));
        assert!(harness_desktop_env("", "", "/srv/x/home-ghalbol2"));
        assert!(harness_desktop_env("", "", "/home/u/Gotigin/Internal/sprint/L3/h"));
        assert!(app_id_is_safe("com.ghalbol.debug"));
    }

    #[test]
    fn real_users_keep_desktop_integration() {
        let live = (r#"["https://coord.ghalbol.com"]"#, "wss://delivery.ghalbol.com");
        assert!(!harness_desktop_env(live.0, live.1, "/home/alice"));
        assert!(!harness_desktop_env(live.0, live.1, "/home/sprinter"));
        assert!(!harness_desktop_env(live.0, live.1, "/home/homer"));
        // A developer's local coord on a port that only starts with 9.
        assert!(!harness_desktop_env(
            r#"["http://127.0.0.1:9000"]"#,
            "ws://localhost:9443",
            "/home/dev"
        ));
    }
}
