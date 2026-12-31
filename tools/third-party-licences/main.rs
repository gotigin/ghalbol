//! Write `apps/ghalbol/resources/licences/third-party.txt`: the licence texts of everything the app
//! is built from. The file is inside every package (the `resources` folder), because most of these
//! licences ask for their text to travel with the program.
//!
//! ```text
//! cargo run -q -p third-party-licences              write the file
//! cargo run -q -p third-party-licences -- --check   fail when it does not match Cargo.lock
//! ```

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const OUT: &str = "apps/ghalbol/resources/licences/third-party.txt";
const APP: &str = "ghalbol_app";
const TARGETS: [&str; 3] =
    ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu", "aarch64-linux-android"];
const LICENCE_NAMES: [&str; 6] =
    ["license", "licence", "copying", "copyright", "notice", "unlicense"];
/// Not in Cargo.lock: fonts and the message sound in the packages, and the C code inside a crate.
const EXTRA: [&str; 7] = [
    "Noto Sans, Noto Color Emoji (fonts) — OFL-1.1 — https://github.com/notofonts",
    "LXGW WenKai (font) — OFL-1.1 — https://github.com/lxgw/LxgwWenKai",
    "IBM Plex Sans (font) — OFL-1.1 — https://github.com/IBM/plex",
    "Inter, Roboto Flex, JetBrains Mono, Liberation Mono (fonts) — OFL-1.1 — https://openfontlicense.org",
    "New Computer Modern Math (font) — GUST Font License (LPPL-1.3c) — https://ctan.org/pkg/newcomputermodern",
    "Font Awesome Free 6 (font) — OFL-1.1 — https://fontawesome.com/license/free",
    "Fluid (R3) GM SoundFont (recordings in the message sound) — MIT — https://musescore.org",
];

struct Package {
    label: String,
    licence: String,
    home: String,
    folder: PathBuf,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

/// Every package that ends up in the app on one of the targets, by name and version.
fn packages(root: &Path) -> Result<Vec<Package>> {
    let mut found = BTreeMap::new();
    for target in TARGETS {
        let out = Command::new("cargo")
            .args(["metadata", "--locked", "--format-version", "1", "--filter-platform", target])
            .current_dir(root)
            .output()?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into());
        }
        let meta: Value = serde_json::from_slice(&out.stdout)?;
        let by_id: HashMap<&str, &Value> =
            list(&meta, "packages").iter().map(|p| (text(p, "id"), p)).collect();
        let nodes: HashMap<&str, &Value> =
            list(&meta["resolve"], "nodes").iter().map(|n| (text(n, "id"), n)).collect();
        let mut todo: Vec<&str> =
            by_id.iter().filter(|(_, p)| text(p, "name") == APP).map(|(id, _)| *id).collect();
        let mut seen = HashSet::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            // Build scripts and tests are not in the app.
            let in_app = |d: &&Value| list(d, "dep_kinds").iter().any(|k| k["kind"].is_null());
            todo.extend(list(nodes[id], "deps").iter().filter(in_app).map(|d| text(d, "pkg")));
        }
        for id in seen {
            let p = by_id[id];
            let source = text(p, "source");
            if source.is_empty() {
                continue;
            }
            let licence = match text(p, "license") {
                "" if source.contains("makepad") => "MIT OR Apache-2.0",
                "" => "see text",
                named => named,
            };
            let home = match text(p, "repository") {
                "" => source.split('?').next().unwrap_or_default(),
                address => address,
            };
            let manifest = Path::new(text(p, "manifest_path"));
            let package = Package {
                label: format!("{} {}", text(p, "name"), text(p, "version")),
                licence: licence.into(),
                home: home.into(),
                folder: manifest.parent().ok_or("manifest without a folder")?.into(),
            };
            found.insert((text(p, "name").to_owned(), text(p, "version").to_owned()), package);
        }
    }
    Ok(found.into_values().collect())
}

/// `LICENSE`, `license-mit.txt`, `COPYING`, but not `licenses.rs` or `noticeboard`.
fn is_licence(file: &Path) -> bool {
    let name = file.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    file.is_file()
        && LICENCE_NAMES.iter().any(|known| {
            name.strip_prefix(known).is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_', '.', ' ']))
        })
}

fn entries(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = fs::read_dir(folder)?
        .map(|entry| Ok(entry?.path()))
        .collect::<Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

fn licences_below(folder: &Path, into: &mut Vec<PathBuf>) -> Result<()> {
    for path in entries(folder)? {
        if is_licence(&path) {
            into.push(path);
        } else if path.is_dir() && !path.is_symlink() {
            licences_below(&path, into)?;
        }
    }
    Ok(())
}

/// Own licence files; for a crate inside a bigger git repository, the nearest folder up.
fn licence_files(package: &Package) -> Result<Vec<PathBuf>> {
    for place in package.folder.ancestors().take(4) {
        let files: Vec<_> = entries(place)?.into_iter().filter(|f| is_licence(f)).collect();
        if !files.is_empty() {
            return Ok(files);
        }
        if place.join(".git").exists() {
            break;
        }
    }
    // C code that comes with the crate (OpenH264, WebRTC parts) keeps its licence further down.
    let mut files = Vec::new();
    licences_below(&package.folder, &mut files)?;
    files.sort();
    Ok(files)
}

/// Each different text once, with the names of everything it is for.
#[derive(Default)]
struct Texts {
    texts: Vec<(String, Vec<String>)>,
    known: HashMap<String, usize>,
}

impl Texts {
    fn add(&mut self, file: &Path, owner: &str) -> Result<()> {
        let text = String::from_utf8_lossy(&fs::read(file)?).replace("\r\n", "\n").trim().to_owned();
        let key = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let at = *self.known.entry(key).or_insert_with(|| {
            self.texts.push((text, Vec::new()));
            self.texts.len() - 1
        });
        let owners = &mut self.texts[at].1;
        if !owners.iter().any(|o| o == owner) {
            owners.push(owner.to_owned());
        }
        Ok(())
    }
}

fn render(found: &[Package], fonts: &Path) -> Result<String> {
    let mut out = String::from(
        "GhalBol is built with the work of many people. Thank you.\n\
         Below: every part, its licence, then the licence texts.\n\n",
    );
    let mut texts = Texts::default();
    for p in found {
        out += &format!("{} — {} — {}\n", p.label, p.licence, p.home);
        for file in licence_files(p)? {
            texts.add(&file, &p.label)?;
        }
    }
    for line in EXTRA {
        out += line;
        out.push('\n');
    }
    for file in entries(fonts)? {
        let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if name.starts_with("font-") || name.starts_with("sound-") {
            texts.add(&file, &name)?;
        }
    }
    for (text, owners) in texts.texts {
        out += &format!("\n{}\n{}\n\n{text}\n", "=".repeat(78), owners.join(", "));
    }
    Ok(out)
}

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join(OUT);
    let found = packages(&root)?;
    if std::env::args().any(|a| a == "--check") {
        let have = fs::read_to_string(&out)?;
        let missing: Vec<_> = found
            .iter()
            .filter(|p| !have.contains(&format!("\n{} — ", p.label)))
            .map(|p| p.label.as_str())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "third-party licences are out of date (run cargo run -p third-party-licences): {}",
                missing.join(", ")
            )
            .into());
        }
        return Ok(());
    }
    fs::write(&out, render(&found, out.parent().ok_or("no folder")?)?)?;
    println!("{OUT}: {} packages", found.len());
    Ok(())
}
