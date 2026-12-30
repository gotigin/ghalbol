//! Process env + baked dotenv, and the compile-time build profile handed to core.

use ghalbol_core::host::{self, BuildProfile};
use makepad_widgets::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(crate) fn short_key(pk: &str) -> String {
    let t = pk.trim();
    if t.len() <= 16 {
        return t.to_string();
    }
    // Identity wires are ASCII hex; never panic on a non-ASCII display string.
    if !t.is_ascii() || t.len() < 12 {
        return t.chars().take(16).collect();
    }
    format!("{}…{}", &t[..8], &t[t.len() - 4..])
}

static PICTURE_DUE: AtomicBool = AtomicBool::new(false);
static LIVE_DUE: AtomicBool = AtomicBool::new(false);
static POLL_DUE: AtomicBool = AtomicBool::new(false);

/// A new call picture is ready (runs on a media thread).
pub(crate) fn signal_picture() {
    PICTURE_DUE.store(true, Ordering::Release);
    makepad_widgets::makepad_platform::SignalToUI::set_ui_signal();
}

/// Something about "Live" has changed (runs on a network thread).
pub(crate) fn signal_live() {
    LIVE_DUE.store(true, Ordering::Release);
    makepad_widgets::makepad_platform::SignalToUI::set_ui_signal();
}

/// The next UI signal must run the full poll, even if a picture arrives with it.
pub(crate) fn request_poll() {
    POLL_DUE.store(true, Ordering::Release);
}

/// What a UI signal is about.
pub(crate) struct Due {
    pub(crate) picture: bool,
    pub(crate) live: bool,
    /// The full poll. It draws pictures too.
    pub(crate) poll: bool,
}

/// Signals merge, so a poll that became due together with a picture is not lost.
pub(crate) fn take_signal() -> Due {
    let [picture, live, poll] = [&PICTURE_DUE, &LIVE_DUE, &POLL_DUE].map(|due| due.swap(false, Ordering::AcqRel));
    let poll = poll || !(picture || live);
    Due { picture: picture && !poll, live, poll }
}

/// How often the poll runs while the app is out of sight and in no call. Nobody sees what it paints, and
/// messages, calls and their notices do not need it. A call or the app in front brings the old pace
/// back within one step.
const POLL_AT_REST: Duration = Duration::from_secs(4);

pub(crate) fn start_ui_poll() {
    use std::sync::Once;
    static START: Once = Once::new();
    START.call_once(|| {
        std::thread::spawn(|| {
            let mut last = Instant::now();
            loop {
                let ms = if host::qr_scan_ui_active() { 50 } else { 400 };
                std::thread::sleep(Duration::from_millis(ms));
                if host::at_rest() && last.elapsed() < POLL_AT_REST {
                    continue;
                }
                last = Instant::now();
                POLL_DUE.store(true, Ordering::Release);
                makepad_widgets::makepad_platform::SignalToUI::set_ui_signal();
            }
        });
    });
}

pub(crate) fn splash_string(cx: &mut Cx, value: ScriptValue) -> String {
    let mut out = String::new();
    cx.with_vm(|vm| {
        vm.bx.heap.cast_to_string(value, &mut out);
    });
    out
}

pub(crate) fn splash_f64(cx: &mut Cx, value: ScriptValue) -> f64 {
    let _ = cx;
    value.as_f64().unwrap_or(0.0)
}

/// `apps/ghalbol/env/<profile>.env`, selected and embedded by `build.rs`.
const BAKED_ENV: &str = include_str!(concat!(env!("OUT_DIR"), "/ghalbol.env"));

/// The build profile `build.rs` baked: `GHALBOL_ENV` at **compile time** — not a run-time
/// variable and not `debug_assertions`. `build.rs` only bakes `development` or `production`;
/// anything else falls back to the strict profile.
fn build_profile() -> BuildProfile {
    BuildProfile::parse(env!("GHALBOL_ENV")).unwrap_or(BuildProfile::Production)
}

fn is_endpoint_key(key: &str) -> bool {
    host::ENDPOINT_URL_KEYS.contains(&key) || host::ENDPOINT_OVERRIDE_KEYS.contains(&key)
}

/// What a release build does to the process env before the dotenv layers apply: the baked
/// endpoint URLs replace any process-env value and every endpoint override knob is removed.
/// Development builds change nothing here (core still filters their URLs to the local stack).
#[derive(Debug, Default, PartialEq)]
struct EndpointEnvPlan {
    set: Vec<(String, String)>,
    remove: Vec<String>,
    ignored: Vec<String>,
}

fn endpoint_env_plan(
    profile: BuildProfile,
    process: impl Fn(&str) -> Option<String>,
    baked: &str,
) -> EndpointEnvPlan {
    let mut plan = EndpointEnvPlan::default();
    if profile != BuildProfile::Production {
        return plan;
    }
    for (key, value) in baked.lines().filter_map(parse_dotenv_line) {
        if !host::ENDPOINT_URL_KEYS.contains(&key.as_str()) {
            continue;
        }
        if process(&key).is_some_and(|v| v.trim() != value) {
            plan.ignored.push(format!("{key} (process env)"));
        }
        plan.set.push((key, value));
    }
    for key in host::ENDPOINT_OVERRIDE_KEYS {
        if process(key).is_some() {
            plan.ignored.push(format!("{key} (process env)"));
            plan.remove.push(key.to_string());
        }
    }
    plan
}

/// Pairs of the developer override file to apply, and the keys skipped: a release build never
/// takes an endpoint from `env/.env.production`.
fn override_file_pairs(profile: BuildProfile, raw: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut keep = Vec::new();
    let mut skipped = Vec::new();
    for (key, value) in raw.lines().filter_map(parse_dotenv_line) {
        if profile == BuildProfile::Production && is_endpoint_key(&key) {
            skipped.push(key);
        } else {
            keep.push((key, value));
        }
    }
    (keep, skipped)
}

/// Load the app environment once per process. Precedence, highest first:
/// the process environment; a developer override `env/.env.<profile>` in the working
/// directory (gitignored, desktop only in practice); the per-app values baked at build time.
/// The profile is `GHALBOL_ENV` at build time, else the Cargo profile — see `build.rs`.
///
/// Dev = local, release = production: the compile-time profile goes to core first
/// ([`host::install_build_profile`]). A **release** build then uses only its baked endpoint
/// URLs — process-env and `env/.env.production` endpoint values are ignored, override knobs
/// removed. Core drops any coord / delivery / bridge URL the profile's policy refuses.
pub(crate) fn load_env_once() {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        let profile = build_profile();
        if let Err(e) = host::install_build_profile(profile) {
            eprintln!("ghalbol env: {e}");
        }
        let plan = endpoint_env_plan(profile, |k| std::env::var(k).ok(), BAKED_ENV);
        for (key, value) in &plan.set {
            // SAFETY: process env is set once at startup before network reads it.
            unsafe { std::env::set_var(key, value) };
        }
        for key in &plan.remove {
            // SAFETY: as above — startup, before any thread reads the env.
            unsafe { std::env::remove_var(key) };
        }
        let mut ignored = plan.ignored;
        let path = format!("env/.env.{}", profile.as_str());
        let from_file = match std::fs::metadata(&path)
            .ok()
            .filter(|m| m.len() <= 64 * 1024)
            .and_then(|_| std::fs::read_to_string(&path).ok())
        {
            Some(raw) => {
                let (pairs, skipped) = override_file_pairs(profile, &raw);
                apply_dotenv_pairs(pairs);
                ignored.extend(skipped.into_iter().map(|key| format!("{key} ({path})")));
                true
            }
            None => false,
        };
        apply_dotenv_text(BAKED_ENV);
        let var = |key: &str| std::env::var(key).unwrap_or_else(|_| "(unset)".into());
        let src = if from_file { path.as_str() } else { "baked" };
        // Visible in logcat / stderr so wrong-profile installs are obvious.
        eprintln!(
            "ghalbol env profile={} src={src} GHALBOL_APP_ID={} GHALBOL_COORD_URLS={} GHALBOL_DELIVERY_URL={}",
            profile.as_str(),
            var("GHALBOL_APP_ID"),
            var("GHALBOL_COORD_URLS"),
            var("GHALBOL_DELIVERY_URL"),
        );
        for item in ignored {
            eprintln!("ghalbol env: {} build ignores {item}", profile.as_str());
        }
        let current: std::collections::BTreeMap<String, String> = host::ENDPOINT_URL_KEYS
            .iter()
            .chain(host::ENDPOINT_OVERRIDE_KEYS.iter())
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
            .collect();
        let problems = ghalbol_core::endpoint_policy::check_env(profile, |k| {
            current.get(k).map(String::as_str)
        });
        for problem in problems {
            eprintln!(
                "ghalbol env: {} endpoint policy — not used: {problem}",
                profile.as_str()
            );
        }
    });
}

/// Parsed dotenv pair when the line is valid shell assignment syntax.
pub(crate) fn parse_dotenv_line(line: &str) -> Option<(String, String)> {
    let s = line.trim();
    if s.is_empty() || s.starts_with('#') {
        return None;
    }
    let s = s.strip_prefix("export ").unwrap_or(s);
    let (key, val) = s.split_once('=')?;
    let key = key.trim();
    if key.is_empty()
        || key.len() > 128
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    let mut val = val.trim().to_string();
    if val.len() > 8 * 1024 {
        return None;
    }
    if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
        || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
    {
        val = val[1..val.len() - 1].to_string();
    }
    Some((key.to_string(), val))
}

pub(crate) fn apply_dotenv_text(raw: &str) {
    apply_dotenv_pairs(raw.lines().filter_map(parse_dotenv_line));
}

/// Set each pair unless the process env already has the key (higher layers win).
fn apply_dotenv_pairs(pairs: impl IntoIterator<Item = (String, String)>) {
    for (key, val) in pairs {
        if std::env::var(&key).is_ok() {
            continue;
        }
        // SAFETY: process env is set once at startup before network reads it.
        unsafe { std::env::set_var(&key, val) };
    }
}

/// Strip one layer of surrounding quotes from desktop launcher argv invites.
pub(crate) fn strip_surrounding_quotes(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::short_key;

    #[test]
    fn short_key_abbreviates_ascii_wires() {
        let pk = "0123456789abcdef0123456789abcdef";
        let s = short_key(pk);
        assert!(s.contains('…'), "{s}");
        assert!(s.starts_with("01234567"), "{s}");
    }

    #[test]
    fn short_key_does_not_panic_on_non_ascii() {
        let s = short_key(&"é".repeat(40));
        assert!(s.chars().count() <= 16);
    }

    #[test]
    fn parse_dotenv_skips_comments_and_bad_keys() {
        use super::parse_dotenv_line;
        assert!(parse_dotenv_line("# comment").is_none());
        assert!(parse_dotenv_line("not-an-assignment").is_none());
        assert!(parse_dotenv_line("bad-key=val").is_none());
        let (k, v) = parse_dotenv_line("export GHALBOL_APP_ID=\"com.test\"").unwrap();
        assert_eq!(k, "GHALBOL_APP_ID");
        assert_eq!(v, "com.test");
    }

    #[test]
    fn release_plan_pins_baked_endpoints_and_drops_override_knobs() {
        use super::{EndpointEnvPlan, endpoint_env_plan};
        use ghalbol_core::host::BuildProfile;
        let baked = "GHALBOL_APP_ID=com.ghalbol\n\
            GHALBOL_COORD_URLS=[\"https://coord.ghalbol.com\"]\n\
            GHALBOL_DELIVERY_URL=wss://delivery.ghalbol.com:55003\n";
        let process = |key: &str| {
            match key {
                "GHALBOL_COORD_URLS" => Some("[\"http://127.0.0.1:18865\"]"),
                "GHALBOL_DELIVERY_URL" => Some("wss://delivery.ghalbol.com:55003"),
                "GHALBOL_COORD_DIAL" => Some("127.0.0.1"),
                "GHALBOL_DELIVERY_URL_LOCAL" => Some("ws://127.0.0.1:18870"),
                _ => None,
            }
            .map(str::to_string)
        };
        let plan = endpoint_env_plan(BuildProfile::Production, process, baked);
        assert_eq!(
            plan.set,
            vec![
                (
                    "GHALBOL_COORD_URLS".to_string(),
                    "[\"https://coord.ghalbol.com\"]".to_string()
                ),
                (
                    "GHALBOL_DELIVERY_URL".to_string(),
                    "wss://delivery.ghalbol.com:55003".to_string()
                ),
            ]
        );
        assert_eq!(plan.remove, vec!["GHALBOL_DELIVERY_URL_LOCAL", "GHALBOL_COORD_DIAL"]);
        // The local coord URL and both knobs are reported; the identical delivery URL is not.
        assert_eq!(plan.ignored.len(), 3, "{:?}", plan.ignored);
        assert_eq!(
            endpoint_env_plan(BuildProfile::Development, process, baked),
            EndpointEnvPlan::default()
        );
    }

    #[test]
    fn release_takes_no_endpoint_from_the_override_file() {
        use super::override_file_pairs;
        use ghalbol_core::host::BuildProfile;
        let raw = "GHALBOL_COORD_URLS=http://127.0.0.1:18865\n\
            GHALBOL_VERBOSE_LOG=1\n\
            GHALBOL_COORD_DIAL=127.0.0.1\n";
        let (keep, skipped) = override_file_pairs(BuildProfile::Production, raw);
        assert_eq!(keep, vec![("GHALBOL_VERBOSE_LOG".to_string(), "1".to_string())]);
        assert_eq!(skipped, vec!["GHALBOL_COORD_URLS", "GHALBOL_COORD_DIAL"]);
        let (keep, skipped) = override_file_pairs(BuildProfile::Development, raw);
        assert_eq!(keep.len(), 3);
        assert!(skipped.is_empty());
    }

    #[test]
    fn baked_env_passes_the_compiled_profile() {
        use super::{BAKED_ENV, build_profile, parse_dotenv_line};
        let baked: std::collections::BTreeMap<String, String> =
            BAKED_ENV.lines().filter_map(parse_dotenv_line).collect();
        assert_eq!(baked.get("GHALBOL_ENV").map(String::as_str), Some(build_profile().as_str()));
        let problems = ghalbol_core::endpoint_policy::check_env(build_profile(), |k| {
            baked.get(k).map(String::as_str)
        });
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn strip_surrounding_quotes_from_argv() {
        use super::strip_surrounding_quotes;
        assert_eq!(
            strip_surrounding_quotes("\"ghalbol://join\""),
            "ghalbol://join"
        );
        assert_eq!(strip_surrounding_quotes("  'https://x'  "), "https://x");
    }
}
