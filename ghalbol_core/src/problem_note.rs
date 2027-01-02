//! A note about the app's own failures, kept on this device until the person sends or drops it.
//!
//! Nothing leaves the device by itself. The note says where in the program it failed, never what
//! the failure said: a panic message can quote the text a person was writing.

use std::fs;
use std::io::Write;
use std::panic::Location;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const FILE_NAME: &str = "problem_note.txt";
/// Enough for the first failures, which matter most; a failing loop must not fill the disk.
const MAX_BYTES: u64 = 4 * 1024;

static NOTE: OnceLock<(PathBuf, String)> = OnceLock::new();

/// Write a line for every panic from now on. `version` is the app's, for the note.
pub fn install(app_namespace: &str, version: &str) {
    let cfg = crate::app_paths::storage_config_for_namespace(app_namespace);
    let Ok(dir) = crate::app_paths::ui_data_dir(&cfg) else {
        return;
    };
    let head = format!(
        "GhalBol {version} · {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    if NOTE.set((dir.join(FILE_NAME), head)).is_err() {
        return;
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = place(info.location(), std::thread::current().name());
        if let Some((path, head)) = NOTE.get() {
            add_line(path, head, &place);
        }
        // The system keeps what it is told, so a released app does not tell the message either.
        if crate::endpoint_guard::is_production() {
            eprintln!("GhalBol failed at {place}");
        } else {
            before(info);
        }
    }));
}

/// The note, if the app failed since it was last dropped.
pub fn read() -> Option<String> {
    let (path, _) = NOTE.get()?;
    fs::read_to_string(path).ok().filter(|t| !t.trim().is_empty())
}

pub fn drop_note() {
    if let Some((path, _)) = NOTE.get() {
        let _ = fs::remove_file(path);
    }
}

fn place(location: Option<&Location<'_>>, thread: Option<&str>) -> String {
    let thread = thread.unwrap_or("unnamed");
    match location {
        Some(at) => format!("{}:{}:{} ({thread})", source_name(at.file()), at.line(), at.column()),
        None => format!("unknown place ({thread})"),
    }
}

/// `<crate>/src/x.rs` of a full path: the folders before it name the computer it was built on.
fn source_name(file: &str) -> String {
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    let from = parts.iter().rposition(|p| *p == "src").unwrap_or(parts.len() - 1);
    parts[from.saturating_sub(1)..].join("/")
}

fn add_line(path: &Path, head: &str, line: &str) {
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size >= MAX_BYTES {
        return;
    }
    let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let text = if size == 0 { format!("{head}\n{line}\n") } else { format!("{line}\n") };
    let _ = file.write_all(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_does_not_name_the_build_computer() {
        assert_eq!(source_name("/home/someone/.cargo/registry/src/x-1/jni-0.22/src/env.rs"), "jni-0.22/src/env.rs");
        assert_eq!(source_name("C:\\Users\\someone\\app\\src\\main.rs"), "app/src/main.rs");
        assert_eq!(source_name("src/main.rs"), "src/main.rs");
        assert_eq!(source_name("main.rs"), "main.rs");
    }

    #[test]
    fn the_note_starts_with_the_version_and_stops_growing() {
        let path = std::env::temp_dir().join(format!("ghalbol-problem-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        for _ in 0..1_000 {
            add_line(&path, "GhalBol 1.1.0", "app/src/main.rs:1:2 (main)");
        }
        let text = fs::read_to_string(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert!(text.starts_with("GhalBol 1.1.0\napp/src/main.rs:1:2 (main)\n"));
        assert_eq!(text.matches("GhalBol").count(), 1);
        assert!(text.len() < MAX_BYTES as usize + 64);
    }
}
