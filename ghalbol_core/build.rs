use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "android" {
        // native_log → __android_log_write; Camera2 + MediaCodec (AMedia*).
        println!("cargo:rustc-link-lib=log");
        println!("cargo:rustc-link-lib=mediandk");
    }
    bake_translations();
}

/// Deflate each `translations/<code>.tsv` into OUT_DIR and list them as
/// `PACKS` for `src/i18n.rs` (a pack is inflated the first time its language
/// is shown).
fn bake_translations() {
    use std::io::Write;
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dir = manifest_dir.join("translations");
    println!("cargo:rerun-if-changed={}", dir.display());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut codes: Vec<String> = Vec::new();
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("ghalbol_core/translations")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("tsv"))
        .collect();
    entries.sort();
    for path in entries {
        println!("cargo:rerun-if-changed={}", path.display());
        let code = path.file_stem().unwrap().to_string_lossy().to_string();
        let text = fs::read(&path).expect("read translation pack");
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        enc.write_all(&text).unwrap();
        fs::write(out_dir.join(format!("tr_{code}.deflate")), enc.finish().unwrap())
            .expect("write deflated translation pack");
        codes.push(code);
    }
    let mut src = String::from("pub const PACKS: &[(&str, &[u8])] = &[\n");
    for code in &codes {
        src.push_str(&format!(
            "    ({code:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/tr_{code}.deflate\"))),\n"
        ));
    }
    src.push_str("];\n");
    fs::write(out_dir.join("translations.rs"), src).expect("write translations.rs");
}
