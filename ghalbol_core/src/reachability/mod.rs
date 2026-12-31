//! Reaching our servers when a network blocks them (docs/REACHABILITY_PLAN.md).
//!
//! 1. Always the usual way first. When it fails, [`classify`] tells a block from a missing network.
//! 2. The same server without its name in the open ([`unnamed`]): full speed.
//! 3. Tor, inside the app ([`tor`]), once it is certain that the server is blocked and not down
//!    ([`certain`]), through a disguised entrance where Tor is blocked as well
//!    ([`entrances`]).
//!
//! [`mode`] keeps which way leads to which server, [`usual_way`] looks for the end of the block.

mod certain;
mod classify;
mod entrances;
mod http;
mod mode;
mod other_tor;
mod probe;
mod socks_door;
mod tor;
mod unnamed;
mod usual_way;
mod ws;

pub use classify::FailureClass;
pub use http::{HttpDial, build_reqwest_blocking_client};
pub use mode::{AMBIGUOUS_ESCALATE_THRESHOLD, Way, direct_works, neighbour_works, tor_in_use, way};
pub use probe::{err_targets_ghalbol_host, general_internet_works};
pub use tor::key_for;
pub use unnamed::remember;
pub(crate) use unnamed::tls_without_name;
pub use ws::{Counted, dial_direct, dial_tor, dial_unnamed, upgrade, upgrade_unnamed};

use std::collections::BTreeMap;
use std::sync::Mutex;

use classify::classify_direct_failure;

use crate::flow_log;
use crate::p2p::native_log;
use crate::p2p::network_transport::os_network_snapshot;

/// Another way to `host:port`, after the usual one failed in a way that looks like a block. The
/// caller takes it, and calls [`took`] when it worked. Blocking, for up to half a minute.
pub fn other_way(host: &str, port: u16) -> Result<Way, String> {
    // Found while the caller still waited for the usual one.
    if let now @ Way::Tor(door) = way(host)
        && key_for(door).is_some()
    {
        return Ok(now);
    }
    // Meanwhile, so that a real block costs no time.
    let (tell, proof) = std::sync::mpsc::channel();
    if !mode::is_certain(host) {
        let host = host.to_string();
        std::thread::spawn(move || tell.send(certain::name_is_blocked(&host)));
    }
    if let Some(addr) = unnamed::find(host, port) {
        return Ok(Way::Unnamed(addr));
    }
    // Such a call needs no server, and gets the line for itself.
    if crate::call_direct::call_in_progress_is_direct() {
        return Err("a direct call is going on, Tor does not start during it".into());
    }
    if !mode::is_certain(host) {
        let long = || mode::out_of_reach_for_long(host);
        if !(certain::remembered() || long() || proof.recv().unwrap_or(false)) {
            return Err("our server does not answer; nothing shows that it is blocked".into());
        }
        mode::now_certain(host);
    }
    if let Some(socks) = other_tor::door(host, port) {
        return Ok(Way::Tor(socks));
    }
    tor::door(host, port).map(Way::Tor)
}

pub async fn other_way_async(host: String, port: u16) -> Result<Way, String> {
    tokio::task::spawn_blocking(move || other_way(&host, port))
        .await
        .map_err(|e| format!("other way: {e}"))?
}

/// Waits until `host` is reached in another way than the usual one and `failed`.
pub async fn another_way(host: &str, failed: Way) -> Way {
    loop {
        let now = way(host);
        if now != Way::Direct && now != failed {
            return now;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// `way` has just led to `host`.
pub fn took(host: &str, port: u16, way: Way) {
    if way == Way::Direct {
        return direct_works(host);
    }
    if mode::way(host) != way {
        let how = match way {
            Way::Tor(_) => "through Tor",
            _ => "without its name",
        };
        native_log::info("reachability", format!("{host}: reached {how}"));
    }
    mode::take(host, port, way);
    usual_way::watch();
}

/// Calls through the server go through Tor at the moment.
pub fn calls_take_tor() -> bool {
    crate::coord_runtime::coord_base_urls()
        .first()
        .and_then(|base| crate::coord_dial::parse_coord_authority(base).ok())
        .is_some_and(|(host, _)| way(&host).socks().is_some())
}

/// How long a call waits for something that takes `usual` without Tor. Tor pauses for seconds, and
/// a new connection through it takes longer than the pause.
///
/// Both devices wait longer when one of them takes Tor: the other one would otherwise replace a
/// connection that only pauses, and could not be told about the new one during the pause.
pub(crate) fn patience(usual: std::time::Duration) -> std::time::Duration {
    peer_of_call().unwrap_or_default().patience(usual)
}

/// How quickly calls through the server get an answer on one side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pace {
    #[default]
    Usual,
    /// Through Tor.
    Slow,
    /// Through Tor by its slowest entrance: answers may take more than ten seconds.
    Slowest,
}

impl Pace {
    pub fn of_calls() -> Self {
        match calls_take_tor() {
            true if tor::by_meek() => Self::Slowest,
            true => Self::Slow,
            false => Self::Usual,
        }
    }

    /// [`patience`] with somebody whose pace is this one.
    pub(crate) fn patience(self, usual: std::time::Duration) -> std::time::Duration {
        match self.max(Self::of_calls()) {
            Self::Usual => usual,
            Self::Slow => usual * 3,
            Self::Slowest => usual * 8,
        }
    }
}

/// The people whose present connection to us goes through Tor on their side.
static SLOW_PEERS: Mutex<BTreeMap<String, Pace>> = Mutex::new(BTreeMap::new());

/// With every new connection to `peer`.
pub(crate) fn note_peer(peer: &str, pace: Pace) {
    let mut peers = SLOW_PEERS.lock().unwrap_or_else(|e| e.into_inner());
    if pace > Pace::Usual {
        peers.insert(peer.to_string(), pace);
    } else {
        peers.remove(peer);
    }
}

/// The slowest pace of ours and of everybody who is connected.
pub(crate) fn slowest_pace() -> Pace {
    let peers = SLOW_PEERS.lock().unwrap_or_else(|e| e.into_inner()).values().max().copied();
    peers.unwrap_or_default().max(Pace::of_calls())
}

fn peer_of_call() -> Option<Pace> {
    let peers = SLOW_PEERS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if peers.is_empty() {
        return None;
    }
    let call = crate::p2p::call_active::snapshot()?;
    let peer = crate::connect::types::session_peer_from_identity_wire(&call.peer_public_key_hex).ok()?;
    peers.get(&peer).copied()
}

/// The device is in another network, which may block other things or nothing.
pub fn network_changed() {
    mode::forget();
    certain::network_changed();
    unnamed::network_changed();
    tor::network_changed();
}

/// The app's own folder, for the addresses of our servers and Tor's public lists.
fn data_dir() -> Option<std::path::PathBuf> {
    let ns = crate::dm_event_handler::active_app_namespace()?;
    let dir = crate::storage::namespace_data_dir(&crate::app_paths::storage_config_for_namespace(&ns)).ok()?;
    dir.is_dir().then_some(dir)
}

/// Record a direct coord/delivery/bridge failure and return whether it looks like a block, so that
/// [`other_way`] is worth a try.
pub fn on_direct_transport_failed(err: &str, ghalbol_host: Option<&str>) -> bool {
    // Loopback / LAN / IP-literal endpoints (dev servers, home hairpin dials) are never
    // "blocked by a censor": no neutral probe, no Tor. A stopped local dev server must not
    // make a development build phone Google and spawn Tor.
    let Some(host) = ghalbol_host.filter(|h| host_is_public_name(h)) else {
        return false;
    };
    let os = os_network_snapshot();
    // Probe when this looks like a GhalBol host failure and the OS claims a network.
    // Timeouts alone are not censorship — classification needs the probe result.
    let needs_probe = os.has_internet;
    let internet_probe = if needs_probe {
        Some(general_internet_works())
    } else {
        None
    };

    let (class, reason) = classify_direct_failure(err, ghalbol_host, &os, internet_probe);
    mode::note_failure(host, class, &reason);
    let escalate = mode::should_escalate(host, class, internet_probe);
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

/// How `host` is reached, for the screen.
pub fn status_json(host: &str) -> serde_json::Value {
    let (class, reason) = mode::last_failure(host);
    serde_json::json!({
        "mode": match mode::way(host) {
            Way::Direct => "direct",
            Way::Unnamed(_) => "unnamed",
            Way::Tor(_) => "tor",
        },
        "class": class.map(|c| match c {
            FailureClass::Offline => "offline",
            FailureClass::LocalCaptiveOrDnsBroken => "local_captive_or_dns",
            FailureClass::AuthOrConfig => "auth_or_config",
            FailureClass::LikelyCensorship => "likely_censorship",
            FailureClass::Ambiguous => "ambiguous",
        }),
        "reason": reason,
        "certain": mode::is_certain(host),
    })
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
