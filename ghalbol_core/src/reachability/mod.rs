//! Censorship-resistant reachability: direct first, classify failures, optional Tor SOCKS.

mod classify;
mod http;
mod mode;
mod probe;
mod tor_socks;
mod ws;

pub use classify::FailureClass;
pub use http::{build_reqwest_blocking_client, HttpDial};
pub use mode::{
    active_socks, current_mode, enter_alternate, note_direct_failure, reachability_force_direct,
    reset_to_direct_on_success, should_escalate, status_snapshot, ws_connect_prefer_socks_first,
    ReachabilityMode, AMBIGUOUS_ESCALATE_THRESHOLD,
};
pub use probe::{err_targets_ghalbol_host, general_internet_works};
pub use tor_socks::ensure_alternate_socks;
pub use ws::{Counted, dial_direct, dial_via_socks, open_wss_via_socks, upgrade};

use classify::classify_direct_failure;

use crate::flow_log;
use crate::p2p::native_log;
use crate::p2p::network_transport::os_network_snapshot;

/// Record a direct coord/delivery/bridge failure and return whether to retry via alternate SOCKS.
pub fn on_direct_transport_failed(err: &str, ghalbol_host: Option<&str>) -> bool {
    // Loopback / LAN / IP-literal endpoints (dev servers, home hairpin dials) are never
    // "blocked by a censor": no neutral probe, no Tor. A stopped local dev server must not
    // make a development build phone Google and spawn Tor.
    if !ghalbol_host.is_some_and(host_is_public_name) {
        return false;
    }
    let os = os_network_snapshot();
    // Probe when this looks like a Ghal Bol host failure and the OS claims a network.
    // Timeouts alone are not censorship — classification needs the probe result.
    let needs_probe = ghalbol_host.is_some() && os.has_internet;
    let internet_probe = if needs_probe {
        Some(general_internet_works())
    } else {
        None
    };

    let (class, reason) = classify_direct_failure(err, ghalbol_host, &os, internet_probe);
    note_direct_failure(class, &reason);
    let escalate = should_escalate(class, internet_probe);
    native_log::info(
        "reachability",
        format!(
            "direct failure class={class:?} escalate={escalate} reason={reason} err={}",
            truncate_err(err)
        ),
    );
    flow_log::info(
        "Reachability",
        format!("class={class:?} escalate={escalate}: {reason}"),
    );
    escalate
}

/// Async callers (delivery WSS, coord bridge WSS): the classification runs a blocking
/// `reqwest::blocking` probe, which panics on a tokio worker thread and would stall it
/// for seconds anyway. Run it on the blocking pool instead.
pub async fn on_direct_transport_failed_async(err: String, ghalbol_host: Option<String>) -> bool {
    tokio::task::spawn_blocking(move || on_direct_transport_failed(&err, ghalbol_host.as_deref()))
        .await
        .unwrap_or(false)
}

/// Async form of [`ensure_alternate_socks`]: probing local ports or spawning Tor blocks
/// for up to ~10 s, so it runs on the blocking pool.
pub async fn ensure_alternate_socks_async() -> Result<std::net::SocketAddr, String> {
    tokio::task::spawn_blocking(ensure_alternate_socks)
        .await
        .map_err(|e| format!("alternate SOCKS task: {e}"))?
}

/// SOCKS address for a socks-first dial while in alternate mode (async-safe).
pub async fn alternate_socks_for_dial() -> Option<std::net::SocketAddr> {
    if let Some(socks) = active_socks() {
        return Some(socks);
    }
    ensure_alternate_socks_async().await.ok()
}

/// A DNS name that could be filtered on the path (not an IP literal, not localhost / mDNS).
fn host_is_public_name(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    if h.is_empty() || h.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    let lower = h.to_ascii_lowercase();
    !(lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".lan")
        || lower.ends_with(".home.arpa")
        || !lower.contains('.'))
}

fn truncate_err(err: &str) -> String {
    const MAX_CHARS: usize = 160;
    if err.chars().count() <= MAX_CHARS {
        err.to_string()
    } else {
        // Cut between characters: a byte index can land inside a multi-byte char and panic.
        format!("{}…", err.chars().take(MAX_CHARS).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::{host_is_public_name, on_direct_transport_failed, truncate_err};

    #[test]
    fn local_endpoints_never_escalate() {
        assert!(!host_is_public_name("127.0.0.1"));
        assert!(!host_is_public_name("[::1]"));
        assert!(!host_is_public_name("192.168.1.20"));
        assert!(!host_is_public_name("localhost"));
        assert!(!host_is_public_name("devbox.local"));
        assert!(host_is_public_name("delivery.ghalbol.com"));
        // Returns before any probe or Tor lookup.
        assert!(!on_direct_transport_failed(
            "tcp 127.0.0.1:18870: Connection refused",
            Some("127.0.0.1")
        ));
        assert!(!on_direct_transport_failed("connect timed out", None));
    }

    #[test]
    fn truncate_err_respects_char_boundaries() {
        let long = "é".repeat(400);
        let cut = truncate_err(&long);
        assert!(cut.ends_with('…'));
        assert_eq!(cut.chars().count(), 161);
        assert_eq!(truncate_err("short"), "short");
    }
}

/// JSON snapshot for UI / host API.
pub fn reachability_status_json() -> serde_json::Value {
    let (mode, class, reason, socks) = status_snapshot();
    serde_json::json!({
        "mode": match mode {
            ReachabilityMode::Direct => "direct",
            ReachabilityMode::Alternate => "alternate",
        },
        "class": class.map(|c| match c {
            FailureClass::Offline => "offline",
            FailureClass::LocalCaptiveOrDnsBroken => "local_captive_or_dns",
            FailureClass::AuthOrConfig => "auth_or_config",
            FailureClass::LikelyCensorship => "likely_censorship",
            FailureClass::Ambiguous => "ambiguous",
        }),
        "reason": reason,
        "socks": socks.map(|s| s.to_string()),
    })
}
