//! The configured call servers, for the whole process.

use crate::coord::CoordHttpClient;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Match preferences `MAX_COORD_BASE_URL_CHARS` — drop pathological list entries.
const MAX_COORD_URL_CHARS: usize = 2048;
/// Max coord servers in the configured list (TRANSPORT.md).
const MAX_COORD_SERVERS: usize = 8;

static BASE_URLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static INSECURE_TLS: AtomicBool = AtomicBool::new(false);

fn normalize_coord_url(url: &str) -> Option<String> {
    let t = url.trim().trim_end_matches('/');
    if t.is_empty() || t.chars().count() > MAX_COORD_URL_CHARS {
        None
    } else if !(t.starts_with("https://") || t.starts_with("http://")) {
        None
    } else {
        Some(t.to_string())
    }
}

fn is_coord_url_delimiter(c: char) -> bool {
    c == ',' || c == ';' || c.is_ascii_whitespace()
}

/// Parse one URL, JSON array, or a delimiter-separated list.
///
/// Delimiters may be comma, semicolon, tab, space, newline, or any mix.
pub fn parse_coord_urls(input: &str) -> Vec<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[') {
        if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
            return arr
                .into_iter()
                .filter_map(|s| normalize_coord_url(&s))
                .take(MAX_COORD_SERVERS)
                .collect();
        }
    }
    trimmed
        .split(is_coord_url_delimiter)
        .filter_map(|s| normalize_coord_url(s))
        .take(MAX_COORD_SERVERS)
        .collect()
}

/// Parse coord URL(s) from `p2p_start` JSON.
pub fn coord_urls_from_json_value(v: &serde_json::Value) -> Vec<String> {
    for key in ["base_urls", "coord_base_urls"] {
        if let Some(arr) = v.get(key).and_then(|x| x.as_array()) {
            let urls: Vec<String> = arr
                .iter()
                .filter_map(|x| x.as_str())
                .filter_map(|s| normalize_coord_url(s))
                .take(MAX_COORD_SERVERS)
                .collect();
            if !urls.is_empty() {
                return urls;
            }
        }
    }
    for key in ["base_url", "coord_base_url", "url"] {
        if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
            if let Some(u) = normalize_coord_url(s) {
                return vec![u];
            }
        }
    }
    Vec::new()
}

/// Configured coord server base URLs.
pub fn coord_base_urls() -> Vec<String> {
    BASE_URLS.lock().map(|v| v.clone()).unwrap_or_default()
}

/// How the call server is reached at the moment.
pub(crate) fn way_to_coord() -> crate::reachability::Way {
    let host = coord_base_urls()
        .first()
        .and_then(|base| crate::coord_dial::parse_coord_authority(base).ok())
        .map(|(host, _)| host);
    host.map(|host| crate::reachability::way(&host)).unwrap_or_default()
}

/// True when at least one coordination server URL was configured.
pub fn coord_is_configured() -> bool {
    !coord_base_urls().is_empty()
}

/// Insecure TLS flag for the configured coord URL list (always false for all-HTTPS).
pub fn coord_insecure_tls() -> bool {
    INSECURE_TLS.load(Ordering::Relaxed)
}

/// HTTPS coord URLs always use verified TLS in Rust — stale `insecure_tls` prefs from self-signed
/// dev must not stick after switching to Let's Encrypt (AGENTS.md: product logic in `ghalbol`).
fn resolve_coord_insecure_tls(urls: &[String], requested: bool) -> bool {
    if urls.is_empty() {
        return false;
    }
    if urls
        .iter()
        .all(|u| u.trim().to_ascii_lowercase().starts_with("https://"))
    {
        return false;
    }
    requested
}

/// The one place the live coord list is set: URLs the build profile's endpoint policy refuses
/// are dropped here (dev = local stack only, release = `https://*.ghalbol.com` only).
pub fn set_coord_base_urls(urls: &[String], insecure_tls: bool) {
    let urls: Vec<String> = crate::endpoint_guard::filter_coord_urls(
        urls.iter().filter_map(|u| normalize_coord_url(u)).collect(),
        "coord config",
    )
    .into_iter()
    .take(MAX_COORD_SERVERS)
    .collect();
    let insecure_tls = resolve_coord_insecure_tls(&urls, insecure_tls);
    INSECURE_TLS.store(insecure_tls, Ordering::Relaxed);
    let Ok(mut now) = BASE_URLS.lock() else {
        return;
    };
    // `p2p_start already_running` and hub resume call this every session.
    if *now != urls {
        crate::flow_log::info("coord", format!("base_urls set ({} server(s)): {urls:?}", urls.len()));
        *now = urls;
    }
}

/// Connections and addresses from before belong to another network.
pub(crate) fn network_changed() {
    #[cfg(test)]
    let _test = network_test_lock();
    crate::coord::forget_connections();
    crate::coord_dial::forget_answers();
}

/// Tell a call server that an account is blocked ([`crate::account_block`]).
pub(crate) fn post_block(base: &str, block: &serde_json::Value) -> Result<(), String> {
    let url = format!("{}/v1/blocks", base.trim_end_matches('/'));
    let client = CoordHttpClient::new(base, coord_insecure_tls()).map_err(|e| e.to_string())?;
    client.post_json(&url, block).map(drop).map_err(|e| e.to_string())
}

/// For tests that a network change in another test would disturb.
#[cfg(test)]
pub(crate) fn network_test_lock() -> TestLock {
    static LOCK: Mutex<()> = Mutex::new(());
    if TEST_LOCK_HELD.get() {
        return TestLock(None);
    }
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    TEST_LOCK_HELD.set(true);
    TestLock(Some(guard))
}

#[cfg(test)]
thread_local! {
    static TEST_LOCK_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A test holds it for its whole body; what it calls takes it again on the same thread.
#[cfg(test)]
pub(crate) struct TestLock(Option<std::sync::MutexGuard<'static, ()>>);

#[cfg(test)]
impl Drop for TestLock {
    fn drop(&mut self) {
        if self.0.is_some() {
            TEST_LOCK_HELD.set(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_coord_urls, resolve_coord_insecure_tls};

    #[test]
    fn https_coord_urls_force_secure_tls() {
        let https = vec!["https://coord.ghalbol.com".to_string()];
        assert!(!resolve_coord_insecure_tls(&https, true));
        assert!(!resolve_coord_insecure_tls(&https, false));
        let http_dev = vec!["http://127.0.0.1:8765".to_string()];
        assert!(resolve_coord_insecure_tls(&http_dev, true));
        assert!(!resolve_coord_insecure_tls(&http_dev, false));
    }

    #[test]
    fn parse_coord_urls_splits_and_normalizes() {
        let urls = parse_coord_urls("https://a.example , http://b.example:8765\nhttps://c.example");
        assert!(urls.iter().any(|u| u.contains("a.example")));
        assert!(urls.iter().any(|u| u.contains("b.example")));
        assert!(urls.len() >= 2);
    }

    #[test]
    fn parse_coord_urls_empty_input() {
        assert!(parse_coord_urls("").is_empty());
        assert!(parse_coord_urls("   ").is_empty());
    }

    #[test]
    fn parse_coord_urls_drops_non_http_and_oversized() {
        assert!(parse_coord_urls("ftp://evil.example").is_empty());
        assert!(parse_coord_urls("not-a-url").is_empty());
        let huge = format!("https://x/{}", "a".repeat(3_000));
        assert!(parse_coord_urls(&huge).is_empty());
        assert_eq!(
            parse_coord_urls("https://ok.example,ftp://no").len(),
            1
        );
    }
}
