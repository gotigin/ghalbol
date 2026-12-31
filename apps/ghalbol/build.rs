//! Bake `env/development.env` or `env/production.env` (under this crate) into the binary.
//
//! Selection:
//! - `GHALBOL_ENV=development|production` if set (scripts export this)
//! - else Cargo `PROFILE=release` → production, otherwise development
//!
//! Endpoint policy (dev = local, release = production) — the bake fails otherwise:
//! - production: only `https://` coord URLs and a `wss://` delivery URL on `*.ghalbol.com`,
//!   and none of the override knobs (`GHALBOL_COORD_DIAL`, `GHALBOL_DELIVERY_URL_LOCAL`,
//!   `GHALBOL_COORD_INSECURE_TLS`, `GHALBOL_COORD_URL`, `GHALBOL_COORD_BASE`);
//! - development: only plain `http://` / `ws://` URLs on loopback / RFC 1918 addresses (the
//!   local dev stack, `scripts/dev-servers.sh`). A build-time `GHALBOL_DEV_HOST` (loopback or
//!   RFC 1918 IPv4) replaces `127.0.0.1` in the URLs, for phones and other machines on the LAN.
//!
//! The rules live in `ghalbol_core/src/endpoint_policy.rs` (shared with the app's run-time
//! guard; its unit tests run with `cargo test -p ghalbol_core --lib endpoint_policy`).
//!
//! Output: `$OUT_DIR/ghalbol.env` (embedded by `main.rs` via `include_str!`) and the
//! `GHALBOL_ENV` compile-time variable naming the profile.

#[path = "../../ghalbol_core/src/endpoint_policy.rs"]
mod endpoint_policy;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use endpoint_policy::BuildProfile;

fn defaults(profile: BuildProfile) -> BTreeMap<&'static str, &'static str> {
    match profile {
        BuildProfile::Production => BTreeMap::from([
            ("GHALBOL_APP_ID", "com.ghalbol"),
            ("GHALBOL_APP_LABEL", "GhalBol"),
        ]),
        BuildProfile::Development => BTreeMap::from([
            ("GHALBOL_APP_ID", "com.ghalbol.debug"),
            ("GHALBOL_APP_LABEL", "GhalBol Dev"),
        ]),
    }
}

/// Directory holding this `build.rs`. cargo-makepad's Android build compiles the app through
/// a generated wrapper manifest elsewhere, with `build` pointing back at this file, so fall
/// back to `file!()` when `CARGO_MANIFEST_DIR` is not this crate.
fn crate_dir() -> PathBuf {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    if manifest_dir.join("env").is_dir() {
        return manifest_dir;
    }
    Path::new(file!())
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or(manifest_dir)
}

/// `CARGO_PKG_VERSION` is the wrapper's in an Android build, so read our own manifest.
fn bake_version(crate_dir: &Path) {
    let path = crate_dir.join("Cargo.toml");
    println!("cargo:rerun-if-changed={}", path.display());
    let manifest = fs::read_to_string(&path).unwrap_or_default();
    let version = manifest
        .lines()
        .find_map(|l| l.strip_prefix("version = \""))
        .and_then(|v| v.split('"').next())
        .unwrap_or_else(|| panic!("no version in {}", path.display()));
    println!("cargo:rustc-env=GHALBOL_VERSION={version}");
}

/// What the app asks of iOS. Simulated iPhones read it from here, real ones from the signature.
fn link_entitlements() {
    println!("cargo:rerun-if-env-changed=GHALBOL_SIMULATOR_ENTITLEMENTS");
    let Ok(folder) = env::var("GHALBOL_SIMULATOR_ENTITLEMENTS") else { return };
    for (section, file) in [("__entitlements", "plain.plist"), ("__ents_der", "der")] {
        let file = Path::new(&folder).join(file);
        println!("cargo:rerun-if-changed={}", file.display());
        if file.is_file() {
            println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,{section},{}", file.display());
        }
    }
}

fn main() {
    link_entitlements();
    // Tell rustc about custom cfgs set below (avoids unexpected_cfgs warnings).
    println!("cargo:rustc-check-cfg=cfg(ghalbol_hide_console)");
    // Android and iPhone: one app on the screen, a file dialog that answers later, a share menu.
    println!("cargo:rustc-check-cfg=cfg(phone)");
    if matches!(env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("android" | "ios")) {
        println!("cargo:rustc-cfg=phone");
    }

    let ghalbol_env = env::var("GHALBOL_ENV").unwrap_or_else(|_| {
        match env::var("PROFILE").as_deref() {
            Ok("release") => "production".into(),
            _ => "development".into(),
        }
    });
    let Some(profile) = BuildProfile::parse(&ghalbol_env) else {
        panic!(
            "GHALBOL_ENV must be development or production, got {:?}",
            ghalbol_env
        );
    };
    let profile_name = profile.as_str();

    let crate_dir = crate_dir();
    bake_version(&crate_dir);
    let env_path = crate_dir.join("env").join(format!("{profile_name}.env"));
    let policy_path = crate_dir.join("../../ghalbol_core/src/endpoint_policy.rs");
    println!("cargo:rerun-if-changed={}", env_path.display());
    println!("cargo:rerun-if-changed={}", policy_path.display());
    println!("cargo:rerun-if-env-changed=GHALBOL_ENV");
    println!("cargo:rerun-if-env-changed=GHALBOL_DEV_HOST");

    let mut vars: BTreeMap<String, String> = defaults(profile)
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

    let mut file_ghalbol_env = String::new();
    if let Ok(text) = fs::read_to_string(&env_path) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim().trim_matches('"').trim_matches('\'');
            if key.is_empty() {
                continue;
            }
            let valid_key = key
                .chars()
                .next()
                .map(|c| c.is_ascii_alphabetic() || c == '_')
                .unwrap_or(false)
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid_key {
                continue;
            }
            vars.insert(key.to_string(), value.to_string());
            if key == "GHALBOL_ENV" {
                file_ghalbol_env = value.to_string();
            }
        }
    } else if profile == BuildProfile::Production {
        panic!(
            "GhalBol production env file missing at {} — refusing release bake with defaults",
            env_path.display()
        );
    } else {
        println!(
            "cargo:warning=GhalBol env file missing at {} — using built-in defaults",
            env_path.display()
        );
    }

    if !file_ghalbol_env.is_empty() && file_ghalbol_env != profile_name {
        panic!(
            "GHALBOL_ENV in {} is {:?} but build selected {:?}",
            env_path.display(),
            file_ghalbol_env,
            profile_name
        );
    }

    if profile == BuildProfile::Production {
        for req in ["GHALBOL_APP_ID", "GHALBOL_APP_LABEL", "GHALBOL_COORD_URLS", "GHALBOL_DELIVERY_URL"]
        {
            let v = vars.get(req).map(String::as_str).unwrap_or("");
            if v.is_empty() {
                panic!(
                    "GhalBol production env file at {} missing required key {}",
                    env_path.display(),
                    req
                );
            }
        }
    }

    // Development builds for an emulator / phone / other PC: one LAN-reachable dev host.
    let dev_host = env::var("GHALBOL_DEV_HOST")
        .map(|h| h.trim().to_string())
        .unwrap_or_default();
    if !dev_host.is_empty() {
        if profile == BuildProfile::Production {
            panic!(
                "GHALBOL_DEV_HOST={dev_host:?} is set, but it only applies to development builds — unset it for a production build"
            );
        }
        if let Err(e) = endpoint_policy::check_dev_host(&dev_host) {
            panic!("{e}");
        }
        for key in ["GHALBOL_COORD_URLS", "GHALBOL_DELIVERY_URL"] {
            if let Some(value) = vars.get_mut(key) {
                *value = endpoint_policy::with_dev_host(value, &dev_host);
            }
        }
    }

    // Dev = local stack, release = production: refuse any other endpoint at bake time.
    let violations = endpoint_policy::check_env(profile, |key| vars.get(key).map(String::as_str));
    if !violations.is_empty() {
        panic!(
            "GhalBol {profile_name} env at {} breaks the endpoint policy (dev = local, release = production):\n  - {}",
            env_path.display(),
            violations.join("\n  - ")
        );
    }

    // Ensure ENV key matches the selected profile even if the file omits it.
    vars.insert("GHALBOL_ENV".into(), profile_name.to_string());

    // Production Windows PE: no console when the user double-clicks the exe.
    // Dev packages keep the console. Driven by GHALBOL_ENV, not Cargo profile
    // (Windows Dev packages also use --release — Cargo debug PE is huge).
    if profile == BuildProfile::Production {
        println!("cargo:rustc-cfg=ghalbol_hide_console");
    }

    // Windows .exe: manifest, version info, icon (WACK; scripts/windows/win_resources.rs).
    let label = vars.get("GHALBOL_APP_LABEL").cloned().unwrap_or_default();
    embed_windows_resources(&crate_dir, &label);
    println!("cargo:rerun-if-changed=../../scripts/windows/win_resources.rs");
    println!("cargo:rerun-if-env-changed=GHALBOL_ENV");

    let baked: String = vars.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("ghalbol.env");
    fs::write(&out, baked).expect("write baked env");
    println!("cargo:rustc-env=GHALBOL_ENV={profile_name}");
}

include!("../../scripts/windows/win_resources.rs");

