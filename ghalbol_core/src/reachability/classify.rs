//! Classify direct dial failures for reachability escalation policy.

use crate::p2p::network_transport::OsNetworkSnapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureClass {
    Offline,
    LocalCaptiveOrDnsBroken,
    AuthOrConfig,
    LikelyCensorship,
    Ambiguous,
}

fn lower(err: &str) -> String {
    err.to_ascii_lowercase()
}

fn os_offline(snap: &OsNetworkSnapshot) -> bool {
    !snap.has_internet
        && !snap.internet_validated
        && snap.default_transport == crate::p2p::network_transport::OsDefaultTransport::None
}

fn err_looks_offline(e: &str) -> bool {
    let e = lower(e);
    e.contains("enetunreach")
        || e.contains("network is unreachable")
        || e.contains("no route to host")
        || e.contains("network unreachable")
        || e.contains("airplane")
        || e.contains("not connected")
        || e.contains("no network")
        || e.contains("offline")
}

fn err_looks_auth(err: &str) -> bool {
    let e = lower(err);
    crate::coord::ws_refusal_status(err) == Some(401)
        || e.contains("unauthorized")
        || (e.contains("forbidden") && e.contains("auth"))
        || e.contains("wrong password")
        || e.contains("invalid credentials")
        || e.contains("authentication failed")
}

fn err_looks_local_dns(e: &str) -> bool {
    let e = lower(e);
    (e.contains("dns") || e.contains("lookup") || e.contains("resolve"))
        && (e.contains("failed") || e.contains("error") || e.contains("nxdomain"))
}

fn err_looks_censorship(e: &str) -> bool {
    let e = lower(e);
    e.contains("sni")
        || e.contains("connection reset")
        || e.contains("unexpected eof")
        || e.contains("tls alert")
}

fn err_looks_ghalbol_specific(e: &str, ghalbol_host: Option<&str>) -> bool {
    if let Some(host) = ghalbol_host {
        let h = host.to_ascii_lowercase();
        let e = lower(e);
        if e.contains(&h) {
            return true;
        }
    }
    lower(e).contains("ghalbol")
}

/// Classify a direct transport failure. `internet_probe` is `Some(true|false)` when a neutral
/// HTTPS probe was run; pass `None` in unit tests or when no probe was needed.
pub(crate) fn classify_direct_failure(
    err: &str,
    ghalbol_host: Option<&str>,
    os: &OsNetworkSnapshot,
    internet_probe: Option<bool>,
) -> (FailureClass, String) {
    if err_looks_auth(err) {
        return (
            FailureClass::AuthOrConfig,
            "server rejected credentials or config".into(),
        );
    }
    if os_offline(os) || err_looks_offline(err) {
        return (FailureClass::Offline, "device has no usable network".into());
    }
    if let Some(false) = internet_probe {
        if err_looks_local_dns(err) {
            return (
                FailureClass::LocalCaptiveOrDnsBroken,
                "general internet probe failed (local DNS or captive portal)".into(),
            );
        }
        return (
            FailureClass::LocalCaptiveOrDnsBroken,
            "general internet unreachable — not Ghal Bol–specific blocking".into(),
        );
    }
    if err_looks_local_dns(err) && internet_probe != Some(true) {
        return (FailureClass::Ambiguous, "DNS resolution failure".into());
    }
    // An active refusal means the host answered: usually the server is down or restarting.
    // Never take it alone as proof of filtering.
    if lower(err).contains("connection refused") || lower(err).contains("econnrefused") {
        return (
            FailureClass::Ambiguous,
            "server refused the connection (likely down)".into(),
        );
    }
    if let Some(true) = internet_probe {
        if err_looks_ghalbol_specific(err, ghalbol_host) || err_looks_censorship(err) {
            return (
                FailureClass::LikelyCensorship,
                "Ghal Bol hosts unreachable while general internet works".into(),
            );
        }
        let e = lower(err);
        if e.contains("timed out") || e.contains("timeout") || e.contains("connect") {
            return (
                FailureClass::Ambiguous,
                "timeout to Ghal Bol while internet works".into(),
            );
        }
    }
    if err_looks_censorship(err) {
        return (
            FailureClass::LikelyCensorship,
            "connection pattern suggests filtering".into(),
        );
    }
    (
        FailureClass::Ambiguous,
        "direct dial failed (cause unclear)".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::p2p::network_transport::{OsDefaultTransport, OsNetworkSnapshot};

    fn online_os() -> OsNetworkSnapshot {
        OsNetworkSnapshot {
            default_transport: OsDefaultTransport::Wifi,
            internet_validated: true,
            has_internet: true,
            wifi_link_up: true,
            default_route_iface: Some("wlan0".into()),
        }
    }

    fn offline_os() -> OsNetworkSnapshot {
        OsNetworkSnapshot::default()
    }

    #[test]
    fn offline_errors_do_not_escalate_class() {
        let (c, _) = classify_direct_failure(
            "connect: network is unreachable (os error 101)",
            Some("coord.ghalbol.com"),
            &offline_os(),
            None,
        );
        assert_eq!(c, FailureClass::Offline);
    }

    #[test]
    fn enetunreach_is_offline() {
        let (c, _) = classify_direct_failure(
            "tcp ENETUNREACH",
            Some("delivery.ghalbol.com"),
            &online_os(),
            None,
        );
        assert_eq!(c, FailureClass::Offline);
    }

    #[test]
    fn unauthorized_is_auth() {
        let (c, _) = classify_direct_failure(
            "ws connect: wss handshake: HTTP error: 401",
            Some("coord.ghalbol.com"),
            &online_os(),
            Some(true),
        );
        assert_eq!(c, FailureClass::AuthOrConfig);
    }

    /// With the wrong class the app never tries the other way to a blocked server.
    #[test]
    fn numbers_in_addresses_and_keys_are_not_a_refusal() {
        for err in [
            "error sending request for url (https://coord.ghalbol.com/v1/peers/02401a)",
            "tcp coord.ghalbol.com:40199: connection reset",
            "tcp [2401:db8::1]:443 coord.ghalbol.com: connection timed out",
        ] {
            let (c, _) = classify_direct_failure(
                err,
                Some("coord.ghalbol.com"),
                &online_os(),
                Some(true),
            );
            assert_eq!(c, FailureClass::LikelyCensorship, "{err}");
        }
    }

    #[test]
    fn ghalbol_timeout_with_internet_is_censorship() {
        let (c, _) = classify_direct_failure(
            "connect timed out to coord.ghalbol.com:443",
            Some("coord.ghalbol.com"),
            &online_os(),
            Some(true),
        );
        assert_eq!(c, FailureClass::LikelyCensorship);
    }

    #[test]
    fn ghalbol_timeout_without_probe_is_not_censorship() {
        let (c, _) = classify_direct_failure(
            "connect timed out to coord.ghalbol.com:443",
            Some("coord.ghalbol.com"),
            &online_os(),
            None,
        );
        assert_eq!(c, FailureClass::Ambiguous);
    }

    #[test]
    fn generic_timeout_with_internet_stays_ambiguous() {
        let (c, _) = classify_direct_failure(
            "connection timed out",
            Some("coord.ghalbol.com"),
            &online_os(),
            Some(true),
        );
        assert_eq!(c, FailureClass::Ambiguous);
    }

    #[test]
    fn refused_by_ghalbol_host_is_ambiguous_not_censorship() {
        let (c, _) = classify_direct_failure(
            "tcp delivery.ghalbol.com:443: Connection refused (os error 111)",
            Some("delivery.ghalbol.com"),
            &online_os(),
            Some(true),
        );
        assert_eq!(c, FailureClass::Ambiguous);
    }

    #[test]
    fn forbidden_without_auth_is_not_credentials() {
        let (c, _) = classify_direct_failure(
            "HTTP 403 forbidden by middlebox",
            Some("coord.ghalbol.com"),
            &online_os(),
            Some(true),
        );
        assert_ne!(c, FailureClass::AuthOrConfig);
    }
}
