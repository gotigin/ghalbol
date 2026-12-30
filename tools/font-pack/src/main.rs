//! Packs the fonts of the Android app: `font_pack <to> <crate name>=<crate folder>…`
//!
//! Writes `<to>/<crate name>/resources/…` for every font in each crate's `resources` folder. A font
//! that was packed before and has not changed since is left alone.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicUsize, atomic::Ordering, Mutex},
    time::Instant,
};

fn main() {
    let mut args = std::env::args().skip(1);
    let to = PathBuf::from(args.next().expect("usage: font_pack <to> <crate name>=<crate folder>…"));
    let mut fonts = Vec::new();
    for arg in args {
        let (name, folder) = arg.split_once('=').expect("<crate name>=<crate folder>");
        find_fonts(&Path::new(folder).join("resources"), &to.join(name).join("resources"), &mut fonts);
    }
    assert!(!fonts.is_empty(), "no fonts found");
    let start = Instant::now();
    let next = AtomicUsize::new(0);
    let sum = Mutex::new((0, 0));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some((from, to)) = fonts.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (before, after) = pack_file(from, to);
                    let mut sum = sum.lock().unwrap();
                    *sum = (sum.0 + before, sum.1 + after);
                }
            });
        }
    });
    let (before, after) = *sum.lock().unwrap();
    println!("{} fonts packed: {before} bytes to {after}, {:.0?}", fonts.len(), start.elapsed());
}

fn find_fonts(from: &Path, to: &Path, fonts: &mut Vec<(PathBuf, PathBuf)>) {
    let entries = fs::read_dir(from).unwrap_or_else(|e| panic!("cannot read {}: {e}", from.display()));
    for entry in entries {
        let path = entry.expect("a folder entry").path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            find_fonts(&path, &target, fonts);
        } else if path.extension().is_some_and(|e| e == "ttf" || e == "otf") {
            fonts.push((path, target));
        }
    }
}

fn pack_file(from: &Path, to: &Path) -> (usize, usize) {
    let font = fs::read(from).unwrap_or_else(|e| panic!("cannot read {}: {e}", from.display()));
    if let Ok(packed) = fs::read(to) {
        if ghalbol_font_pack::unpack(&packed).as_deref() == Some(&font[..]) {
            return (font.len(), packed.len());
        }
    }
    let packed = ghalbol_font_pack::pack(&font);
    fs::create_dir_all(to.parent().unwrap()).expect("the target folder");
    fs::write(to, &packed).unwrap_or_else(|e| panic!("cannot write {}: {e}", to.display()));
    println!("{}: {} to {}", from.display(), font.len(), packed.len());
    (font.len(), packed.len())
}
