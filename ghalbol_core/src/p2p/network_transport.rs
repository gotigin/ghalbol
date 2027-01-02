//! Network profile detection, relay/coord dial helpers, and listen-address utilities (no Kademlia).



/// Session peer id — normalized identity wire (legacy name in dial helpers).
pub type PeerId = String;

/// OS-reported default network transport (ConnectivityManager / Linux default route).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OsDefaultTransport {
    #[default]
    None,
    Wifi,
    Cellular,
    Ethernet,
}

/// Authoritative OS network snapshot — updated on each connect upkeep tick (~1s) and platform probes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OsNetworkSnapshot {
    pub default_transport: OsDefaultTransport,
    /// Android `NET_CAPABILITY_VALIDATED`; Linux: default route iface operstate up.
    pub internet_validated: bool,
    /// Android `NET_CAPABILITY_INTERNET` on the default network.
    pub has_internet: bool,
    /// Wi‑Fi link up (Android any-WiFi-network or Linux `wl*` operstate).
    pub wifi_link_up: bool,
    /// Linux / Windows / Apple: iface carrying the default IPv4 route (e.g. `wlan0`, `Wi-Fi`).
    pub default_route_iface: Option<String>,
}

static OS_NETWORK_SNAPSHOT: std::sync::OnceLock<std::sync::RwLock<OsNetworkSnapshot>> =
    std::sync::OnceLock::new();

fn os_network_mx() -> &'static std::sync::RwLock<OsNetworkSnapshot> {
    OS_NETWORK_SNAPSHOT.get_or_init(|| std::sync::RwLock::new(OsNetworkSnapshot::default()))
}

/// Probe OS connectivity and cache — `connect/worker.rs` calls this each upkeep tick (~1s).
pub(crate) fn refresh_os_network_truth() {
    let snap = probe_os_network_truth_platform();
    if let Ok(mut g) = os_network_mx().write() {
        *g = snap;
    }
}

pub(crate) fn os_network_snapshot() -> OsNetworkSnapshot {
    os_network_mx()
        .read()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default()
}

/// Android active-network caps: Wi‑Fi beats Ethernet beats Cellular (matches default-network precedence).
#[cfg(any(test, target_os = "android"))]
pub(crate) fn android_default_transport_from_caps(
    has_wifi: bool,
    has_ethernet: bool,
    has_cellular: bool,
) -> OsDefaultTransport {
    if has_wifi {
        OsDefaultTransport::Wifi
    } else if has_ethernet {
        OsDefaultTransport::Ethernet
    } else if has_cellular {
        OsDefaultTransport::Cellular
    } else {
        OsDefaultTransport::None
    }
}

/// Airplane / no default network — never infer link or route from `if_addrs`.
#[cfg(any(test, target_os = "android"))]
pub(crate) fn android_disconnected_os_snapshot() -> OsNetworkSnapshot {
    OsNetworkSnapshot::default()
}

/// Drop the cached `MulticastLock` after any release attempt so `hold=true` can re-acquire.
#[cfg(any(test, target_os = "android"))]
pub(crate) fn multicast_lock_clear_slot_after_release_attempt(
    release_call_ok: bool,
    had_pending_java_exception: bool,
) -> bool {
    let _ = (release_call_ok, had_pending_java_exception);
    true
}

/// JNI attach callback returned `Ok` but the JVM still has a pending exception — treat as failure.
#[cfg(any(test, target_os = "android"))]
pub(crate) fn jni_attach_ok_without_pending_exception(
    result_is_ok: bool,
    pending_java_exception: bool,
) -> bool {
    result_is_ok && !pending_java_exception
}

/// JNI context gap or attach failure — keep the last good OS snapshot (do not poison with `if_addrs`).
#[cfg(any(test, target_os = "android"))]
pub(crate) fn android_retained_os_snapshot_on_probe_failure(
    cached: OsNetworkSnapshot,
) -> OsNetworkSnapshot {
    cached
}

/// Wi‑Fi link for mDNS: active default is Wi‑Fi, or any connected network still has Wi‑Fi transport.
#[cfg(any(test, target_os = "android"))]
pub(crate) fn android_wifi_link_up_from_caps(
    default_transport: OsDefaultTransport,
    any_wifi_network: bool,
) -> bool {
    matches!(default_transport, OsDefaultTransport::Wifi) || any_wifi_network
}

fn probe_os_network_truth_platform() -> OsNetworkSnapshot {
    #[cfg(target_os = "android")]
    {
        return crate::android_network::probe_connectivity_truth();
    }
    #[cfg(target_os = "linux")]
    {
        return crate::linux_network::probe_connectivity_truth();
    }
    #[cfg(target_os = "windows")]
    {
        return crate::windows_network::probe_connectivity_truth();
    }
    #[cfg(target_vendor = "apple")]
    {
        return crate::apple_network::probe_connectivity_truth();
    }
    #[cfg(not(any(target_os = "android", target_os = "linux", target_os = "windows", target_vendor = "apple")))]
    {
        OsNetworkSnapshot::default()
    }
}


#[cfg(test)]
pub(crate) fn os_default_transport_label(t: OsDefaultTransport) -> &'static str {
    match t {
        OsDefaultTransport::Wifi => "wifi",
        OsDefaultTransport::Cellular => "cell",
        OsDefaultTransport::Ethernet => "ethernet",
        OsDefaultTransport::None => "none",
    }
}

/// JSON snapshot of the OS default route. Display only.
#[cfg(test)]
pub(crate) fn os_network_snapshot_to_json(
    snap: &OsNetworkSnapshot,
    source: &str,
) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "source": source,
        "default_transport": os_default_transport_label(snap.default_transport),
        "internet_validated": snap.internet_validated,
        "has_internet": snap.has_internet,
        "wifi_link_up": snap.wifi_link_up,
        "default_route_iface": snap.default_route_iface,
    })
}


#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalNetworkProfile {
    pub has_rfc1918_ipv4: bool,
    pub has_public_ipv4: bool,
    pub has_cgnat_ipv4: bool,
    pub has_global_ipv6: bool,
    pub has_wifi_iface: bool,
    pub has_cellular_iface: bool,
    pub has_tether_iface: bool,
    pub has_usb_iface: bool,
    /// Carrier CGNAT address when present (changes on Wi‑Fi ↔ mobile or cell handover).
    pub primary_cgnat_ipv4: Option<std::net::Ipv4Addr>,
    /// RFC1918 address on Wi‑Fi/LAN when present.
    pub primary_rfc1918_ipv4: Option<std::net::Ipv4Addr>,
    /// RFC1918 on a Wi‑Fi-named interface — LAN even when rmnet/CGNAT stays visible.
    pub has_rfc1918_on_wifi: bool,
    /// Direct public IPv4 on an interface (VPS / rare home WAN).
    pub primary_public_ipv4: Option<std::net::Ipv4Addr>,
    /// Cached OS truth merged on each profile detect (see `merge_os_network_truth`).
    pub os: OsNetworkSnapshot,
}

impl LocalNetworkProfile {
    /// OS default network is cellular with no Wi‑Fi/Ethernet default — truth for mobile-data path.
    pub(crate) fn os_on_cellular_default(&self) -> bool {
        matches!(self.os.default_transport, OsDefaultTransport::Cellular)
    }

    /// OS default network is Wi‑Fi or Ethernet.
    pub(crate) fn os_on_lan_default(&self) -> bool {
        matches!(
            self.os.default_transport,
            OsDefaultTransport::Wifi | OsDefaultTransport::Ethernet
        )
    }

    /// `profile=mobile-data` — OS default route is cellular (TRANSPORT.md § Network truth).
    pub(crate) fn on_mobile_data_path(&self) -> bool {
        self.os_on_cellular_default()
    }

    /// `profile=lan` — OS default is Wi‑Fi/Ethernet and link state matches (not `if_addrs` alone).
    pub(crate) fn has_active_lan(&self) -> bool {
        if !self.os_on_lan_default() {
            return false;
        }
        match self.os.default_transport {
            OsDefaultTransport::Ethernet => true,
            OsDefaultTransport::Wifi => self.os.wifi_link_up,
            OsDefaultTransport::Cellular | OsDefaultTransport::None => false,
        }
    }
}

/// Android Wi‑Fi return can lag `if_addrs` while libp2p is already listening on RFC1918 TCP.
/// Only promote to LAN when the OS also reports Wi‑Fi linked — not from listen addr alone.

/// Merge cached OS connectivity truth into an `if_addrs`-derived profile.
pub(crate) fn merge_os_network_truth(p: &mut LocalNetworkProfile) {
    p.os = os_network_snapshot();
    if p.os.wifi_link_up {
        p.has_wifi_iface = true;
    }
    if p.on_mobile_data_path() {
        p.has_rfc1918_on_wifi = false;
    } else if p.has_active_lan() {
        if p.has_rfc1918_ipv4
            || matches!(
                p.os.default_transport,
                OsDefaultTransport::Wifi | OsDefaultTransport::Ethernet
            )
        {
            p.has_rfc1918_on_wifi = true;
        }
    }
}

fn iface_name_is_wifi(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("wlan") || n.contains("wifi") || n.starts_with("wl")
}

fn iface_name_is_cellular(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("rmnet")
        || n.contains("ccmni")
        || n.contains("pdp")
        || n.contains("wwan")
        || n.contains("cell")
        || n.contains("ril")
}

fn iface_name_is_tether(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("tether")
        || n.contains("hotspot")
        || n.contains("ap")
        || n.contains("rndis")
        || n.contains("usb")
}

/// Best-effort local network classification for dial strategy/logging:
/// LAN vs WAN vs mobile-data vs tethering.
pub(crate) fn detect_local_network_profile() -> LocalNetworkProfile {
    let mut p = scan_if_addrs_profile();
    merge_os_network_truth(&mut p);
    p
}

/// `if_addrs` scan only — no OS default-route merge (Android JNI fallback uses this).
pub(crate) fn scan_if_addrs_profile() -> LocalNetworkProfile {
    let mut p = LocalNetworkProfile::default();
    let Ok(ifs) = if_addrs::get_if_addrs() else {
        return p;
    };
    for iface in ifs {
        let name = iface.name.as_str();
        let is_wifi = iface_name_is_wifi(name);
        if is_wifi {
            p.has_wifi_iface = true;
        }
        if iface_name_is_cellular(name) {
            p.has_cellular_iface = true;
        }
        if iface_name_is_tether(name) {
            p.has_tether_iface = true;
            if name.to_ascii_lowercase().contains("usb")
                || name.to_ascii_lowercase().contains("rndis")
            {
                p.has_usb_iface = true;
            }
        }
        match iface.addr {
            if_addrs::IfAddr::V4(v4) => {
                let ip = v4.ip;
                if ip.is_loopback() || is_docker_or_link_local_ipv4(ip) {
                    continue;
                }
                if is_cgnat_ipv4(ip) {
                    p.has_cgnat_ipv4 = true;
                    p.primary_cgnat_ipv4 = Some(ip);
                } else if ip.is_private() {
                    p.has_rfc1918_ipv4 = true;
                    p.primary_rfc1918_ipv4 = Some(ip);
                    if is_wifi {
                        p.has_rfc1918_on_wifi = true;
                    }
                } else if is_public_bootstrap_ipv4(ip) {
                    p.has_public_ipv4 = true;
                    p.primary_public_ipv4 = Some(ip);
                }
            }
            if_addrs::IfAddr::V6(v6) => {
                let ip = v6.ip;
                if ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_unique_local()
                    || ip.is_unicast_link_local()
                {
                    continue;
                }
                p.has_global_ipv6 = true;
            }
        }
    }
    p
}

pub(crate) fn is_cgnat_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

/// RFC1918 (or routable LAN) address for mDNS / direct LAN TCP dial — never loopback, docker, link-local, or CGNAT.
pub(crate) fn prefer_lan_dial_ipv4(
    candidates: impl IntoIterator<Item = std::net::Ipv4Addr>,
) -> Option<std::net::Ipv4Addr> {
    candidates.into_iter().find(|ip| {
        !ip.is_loopback()
            && !is_docker_or_link_local_ipv4(*ip)
            && !is_cgnat_ipv4(*ip)
            && ip.is_private()
    })
}

/// Public routable IPv4 only — skip loopback, RFC1918, link-local, CGNAT, and docker0 (172.17.x).
pub(crate) fn is_public_bootstrap_ipv4(ip: std::net::Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_private()
        && !ip.is_link_local()
        && !is_docker_or_link_local_ipv4(ip)
        && !is_cgnat_ipv4(ip)
}

/// docker0 / podman / common CNI bridges — not reachable for DM dial (see user logs: 172.17–172.20).
pub(crate) fn is_docker_or_link_local_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    (o[0] == 169 && o[1] == 254) || (o[0] == 172 && (17..=20).contains(&o[1]))
}

#[cfg(test)]
static OS_SNAPSHOT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) fn os_network_snapshot_test_lock() -> std::sync::MutexGuard<'static, ()> {
    OS_SNAPSHOT_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
pub(crate) fn set_os_network_snapshot_for_tests(snap: OsNetworkSnapshot) {
    if let Ok(mut g) = os_network_mx().write() {
        *g = snap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    
    fn snap_cell_default_wifi_stale_in_ifaddrs() -> LocalNetworkProfile {
        let _guard = os_network_snapshot_test_lock();
        set_os_network_snapshot_for_tests(OsNetworkSnapshot {
            default_transport: OsDefaultTransport::Cellular,
            internet_validated: true,
            has_internet: true,
            wifi_link_up: true,
            default_route_iface: Some("rmnet0".into()),
        });
        let mut p = LocalNetworkProfile {
            has_rfc1918_ipv4: true,
            has_wifi_iface: true,
            has_cellular_iface: true,
            has_rfc1918_on_wifi: true,
            ..Default::default()
        };
        merge_os_network_truth(&mut p);
        p
    }

    #[test]
    fn cellular_default_clears_lan_from_ifaddrs() {
        let p = snap_cell_default_wifi_stale_in_ifaddrs();
        assert!(p.on_mobile_data_path());
        assert!(!p.has_active_lan());
        assert!(!p.has_rfc1918_on_wifi);
    }

    #[test]
    fn has_active_lan_follows_os_not_ifaddrs() {
        let _guard = os_network_snapshot_test_lock();
        set_os_network_snapshot_for_tests(OsNetworkSnapshot {
            default_transport: OsDefaultTransport::Wifi,
            internet_validated: true,
            has_internet: true,
            wifi_link_up: true,
            default_route_iface: Some("wlan0".into()),
        });
        let mut p = LocalNetworkProfile::default();
        merge_os_network_truth(&mut p);
        assert!(p.has_active_lan());

        set_os_network_snapshot_for_tests(OsNetworkSnapshot {
            default_transport: OsDefaultTransport::Wifi,
            internet_validated: true,
            has_internet: true,
            wifi_link_up: false,
            default_route_iface: Some("wlan0".into()),
        });
        merge_os_network_truth(&mut p);
        assert!(!p.has_active_lan());
    }

    #[test]
    fn ethernet_default_is_active_lan_without_wifi_link() {
        let _guard = os_network_snapshot_test_lock();
        set_os_network_snapshot_for_tests(OsNetworkSnapshot {
            default_transport: OsDefaultTransport::Ethernet,
            internet_validated: true,
            has_internet: true,
            wifi_link_up: false,
            default_route_iface: Some("eth0".into()),
        });
        let mut p = LocalNetworkProfile {
            has_rfc1918_ipv4: true,
            ..Default::default()
        };
        merge_os_network_truth(&mut p);
        assert!(p.has_active_lan());
        assert!(p.has_rfc1918_on_wifi);
    }

    #[test]
    fn prefer_lan_dial_ipv4_skips_loopback_docker_cgnat() {
        let cgnat: std::net::Ipv4Addr = "100.64.0.2".parse().unwrap();
        let docker: std::net::Ipv4Addr = "172.17.0.1".parse().unwrap();
        let lan: std::net::Ipv4Addr = "192.168.1.42".parse().unwrap();
        let loopback = std::net::Ipv4Addr::LOCALHOST;
        assert_eq!(
            prefer_lan_dial_ipv4([loopback, docker, cgnat, lan]),
            Some(lan)
        );
        assert!(prefer_lan_dial_ipv4([loopback, docker, cgnat]).is_none());
    }

    #[test]
    fn is_cgnat_shared_address_space() {
        assert!(is_cgnat_ipv4("100.64.1.1".parse().unwrap()));
        assert!(is_cgnat_ipv4("100.127.255.1".parse().unwrap()));
        assert!(!is_cgnat_ipv4("100.63.255.1".parse().unwrap()));
        assert!(!is_cgnat_ipv4("10.0.0.1".parse().unwrap()));
    }

    #[test]
    fn android_network_multicast_release_always_clears_rust_slot() {
        assert!(multicast_lock_clear_slot_after_release_attempt(true, false));
        assert!(multicast_lock_clear_slot_after_release_attempt(true, true));
        assert!(multicast_lock_clear_slot_after_release_attempt(false, false));
    }

    #[test]
    fn android_network_jni_ok_rejects_pending_exception() {
        assert!(jni_attach_ok_without_pending_exception(true, false));
        assert!(!jni_attach_ok_without_pending_exception(true, true));
        assert!(!jni_attach_ok_without_pending_exception(false, false));
        assert!(!jni_attach_ok_without_pending_exception(false, true));
    }

    #[test]
    fn android_network_disconnected_snapshot_is_conservative() {
        let snap = android_disconnected_os_snapshot();
        assert_eq!(snap.default_transport, OsDefaultTransport::None);
        assert!(!snap.wifi_link_up);
        assert!(!snap.has_internet);
        assert!(!snap.internet_validated);
    }

    #[test]
    fn android_network_caps_classify_transport_priority() {
        assert_eq!(
            android_default_transport_from_caps(true, true, true),
            OsDefaultTransport::Wifi
        );
        assert_eq!(
            android_default_transport_from_caps(false, true, true),
            OsDefaultTransport::Ethernet
        );
        assert_eq!(
            android_default_transport_from_caps(false, false, true),
            OsDefaultTransport::Cellular
        );
        assert_eq!(
            android_default_transport_from_caps(false, false, false),
            OsDefaultTransport::None
        );
    }

    #[test]
    fn android_probe_failure_retains_prior_snapshot() {
        let prior = OsNetworkSnapshot {
            default_transport: OsDefaultTransport::Wifi,
            internet_validated: true,
            has_internet: true,
            wifi_link_up: true,
            default_route_iface: None,
        };
        let retained = android_retained_os_snapshot_on_probe_failure(prior.clone());
        assert_eq!(retained, prior);
        assert_ne!(
            retained,
            android_disconnected_os_snapshot(),
            "must not downgrade to empty disconnected on JNI gap"
        );
    }

    #[test]
    fn android_wifi_link_up_from_caps_respects_default_and_scan() {
        assert!(android_wifi_link_up_from_caps(
            OsDefaultTransport::Wifi,
            false
        ));
        assert!(!android_wifi_link_up_from_caps(
            OsDefaultTransport::Cellular,
            false
        ));
        assert!(android_wifi_link_up_from_caps(
            OsDefaultTransport::Cellular,
            true
        ));
        assert!(!android_wifi_link_up_from_caps(
            OsDefaultTransport::None,
            false
        ));
    }

    #[test]
    fn android_network_airplane_snapshot_clears_lan_from_ifaddrs() {
        let _guard = os_network_snapshot_test_lock();
        set_os_network_snapshot_for_tests(android_disconnected_os_snapshot());
        let mut p = LocalNetworkProfile {
            has_rfc1918_ipv4: true,
            has_wifi_iface: true,
            has_rfc1918_on_wifi: true,
            ..Default::default()
        };
        merge_os_network_truth(&mut p);
        assert!(!p.has_active_lan());
        assert!(!p.on_mobile_data_path());
        assert!(!p.os.wifi_link_up);
    }

    #[test]
    fn os_network_snapshot_json_for_ui() {
        let snap = OsNetworkSnapshot {
            default_transport: OsDefaultTransport::Wifi,
            internet_validated: true,
            has_internet: true,
            wifi_link_up: true,
            default_route_iface: Some("wlan0".into()),
        };
        let j = os_network_snapshot_to_json(&snap, "test");
        assert_eq!(j["ok"], true);
        assert_eq!(j["default_transport"], "wifi");
        assert_eq!(j["internet_validated"], true);
        assert_eq!(j["default_route_iface"], "wlan0");
        assert_eq!(j["source"], "test");
    }
}
