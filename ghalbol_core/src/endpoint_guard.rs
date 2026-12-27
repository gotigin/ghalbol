//! Run-time side of [`crate::endpoint_policy`] (**dev = local, release = production**).
//!
//! The app hands core its **compile-time** build profile once at startup
//! ([`crate::host::install_build_profile`], from the app's `env!("GHALBOL_ENV")` — never a
//! run-time variable and never `debug_assertions`). Every place core picks a coord, delivery
//! or bridge endpoint asks this module:
//!
//! - **production:** endpoint override knobs ([`ENDPOINT_OVERRIDE_KEYS`]) are ignored, and any
//!   coord / delivery URL (process env, stored coord settings, `p2p_start` config) that is not
//!   `https` / `wss` on `*.ghalbol.com` is dropped;
//! - **development:** only plain `http` / `ws` URLs on loopback / RFC 1918 hosts are used.
//!
//! Without an installed profile (library tests, tools) URLs are not filtered. A bridge
//! `connect_url` must name the issuing coord's host in every case.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::endpoint_policy::{self, BuildProfile, EndpointKind};

/// Keys the app re-applies from its baked env in production builds.
pub const ENDPOINT_URL_KEYS: [&str; 2] = ["GHALBOL_COORD_URLS", "GHALBOL_DELIVERY_URL"];

/// Process-env endpoint overrides. Production builds ignore every one of them.
pub const ENDPOINT_OVERRIDE_KEYS: [&str; 5] = [
    "GHALBOL_DELIVERY_URL_LOCAL",
    "GHALBOL_COORD_URL",
    "GHALBOL_COORD_BASE",
    "GHALBOL_COORD_DIAL",
    "GHALBOL_COORD_INSECURE_TLS",
];

fn profile_cell() -> &'static OnceLock<BuildProfile> {
    static PROFILE: OnceLock<BuildProfile> = OnceLock::new();
    &PROFILE
}

/// Record the app's compile-time profile. The first call wins; a different second value errs.
pub fn install(profile: BuildProfile) -> Result<(), String> {
    let installed = *profile_cell().get_or_init(|| profile);
    if installed == profile {
        Ok(())
    } else {
        Err(format!(
            "build profile is already {}; refusing {}",
            installed.as_str(),
            profile.as_str()
        ))
    }
}

/// The installed profile, if the app has installed one.
pub fn current() -> Option<BuildProfile> {
    profile_cell().get().copied()
}

pub fn is_production() -> bool {
    current() == Some(BuildProfile::Production)
}

/// `Ok` when the installed profile allows `url` for `kind` (always `Ok` without a profile).
pub fn allows(kind: EndpointKind, url: &str) -> Result<(), String> {
    allows_for(current(), kind, url)
}

fn allows_for(profile: Option<BuildProfile>, kind: EndpointKind, url: &str) -> Result<(), String> {
    match profile {
        Some(profile) => endpoint_policy::check_url(profile, kind, url),
        None => Ok(()),
    }
}

/// Coord URLs the profile allows; dropped ones are logged with their `source`.
pub fn filter_coord_urls(urls: Vec<String>, source: &str) -> Vec<String> {
    urls.into_iter()
        .filter(|url| match allows(EndpointKind::Coord, url) {
            Ok(()) => true,
            Err(e) => {
                crate::flow_log::warn("policy", format!("ignored coord URL from {source}: {e}"));
                false
            }
        })
        .collect()
}

/// Whether an [`ENDPOINT_OVERRIDE_KEYS`] value may be used under `profile`.
fn override_decision(profile: Option<BuildProfile>, key: &str, value: &str) -> Result<(), String> {
    match profile {
        None => Ok(()),
        Some(BuildProfile::Production) => Err(format!("production build ignores {key}")),
        Some(dev @ BuildProfile::Development) => match key {
            "GHALBOL_COORD_DIAL" if !endpoint_policy::dial_target_is_dev_local(value) => Err(format!(
                "ignored GHALBOL_COORD_DIAL={value}: development dials only loopback / RFC 1918 addresses"
            )),
            "GHALBOL_COORD_URL" | "GHALBOL_COORD_BASE" => {
                endpoint_policy::check_url(dev, EndpointKind::Coord, value)
                    .map_err(|e| format!("ignored {key}: {e}"))
            }
            "GHALBOL_DELIVERY_URL_LOCAL" => {
                endpoint_policy::check_url(dev, EndpointKind::Delivery, value)
                    .map_err(|e| format!("ignored {key}: {e}"))
            }
            _ => Ok(()),
        },
    }
}

/// A process-env endpoint override from [`ENDPOINT_OVERRIDE_KEYS`] as the profile allows it:
/// `None` when unset, empty or refused (always refused in production; logged once per key).
pub fn override_env(key: &str) -> Option<String> {
    let raw = std::env::var(key).ok()?;
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    match override_decision(current(), key, value) {
        Ok(()) => Some(value.to_string()),
        Err(reason) => {
            warn_once(key, &reason);
            None
        }
    }
}

fn warn_once(key: &str, reason: &str) {
    static WARNED: [AtomicBool; ENDPOINT_OVERRIDE_KEYS.len()] =
        [const { AtomicBool::new(false) }; ENDPOINT_OVERRIDE_KEYS.len()];
    let first = ENDPOINT_OVERRIDE_KEYS
        .iter()
        .position(|k| *k == key)
        .is_none_or(|i| !WARNED[i].swap(true, Ordering::Relaxed));
    if first {
        crate::flow_log::warn("policy", reason);
    }
}

/// A coord bridge `connect_url` must point at the coord that issued it (same host as
/// `coord_base`) or, in production, at one of our other call servers, and, as an `http(s)` URL, pass
/// the profile's coord rule.
pub fn check_bridge_connect_url(connect_url: &str, coord_base: &str) -> Result<(), String> {
    check_bridge_connect_url_for(current(), connect_url, coord_base)
}

fn check_bridge_connect_url_for(
    profile: Option<BuildProfile>,
    connect_url: &str,
    coord_base: &str,
) -> Result<(), String> {
    let t = connect_url.trim();
    let as_http = if let Some(rest) = t.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = t.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        return Err("connect_url must be ws(s)".into());
    };
    check_call_server_for(profile, &as_http, coord_base)
}

/// The same for the `http(s)` base of a server that carries calls.
pub fn check_call_server(url: &str, coord_base: &str) -> Result<(), String> {
    check_call_server_for(current(), url, coord_base)
}

fn check_call_server_for(
    profile: Option<BuildProfile>,
    url: &str,
    coord_base: &str,
) -> Result<(), String> {
    let (scheme, host) = endpoint_policy::url_scheme_host(url)?;
    let (coord_scheme, coord_host) = endpoint_policy::url_scheme_host(coord_base)?;
    let ours = scheme == "https"
        && coord_scheme == "https"
        && endpoint_policy::host_is_production(&coord_host)
        && is_other_call_server(&host);
    if host != coord_host && !ours {
        return Err(format!("host {host} is neither the coord host {coord_host} nor a call server"));
    }
    allows_for(profile, EndpointKind::Coord, url)
}

/// `relay-<name>.ghalbol.com`: only names made for this.
fn is_other_call_server(host: &str) -> bool {
    host.strip_suffix(endpoint_policy::PRODUCTION_DOMAIN)
        .and_then(|h| h.strip_suffix('.'))
        .and_then(|h| h.strip_prefix("relay-"))
        .is_some_and(|name| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use BuildProfile::{Development as Dev, Production as Prod};

    #[test]
    fn bridge_connect_url_must_match_the_coord_host() {
        let local = "http://127.0.0.1:18865";
        for profile in [None, Some(Dev)] {
            assert_eq!(
                check_bridge_connect_url_for(profile, "ws://127.0.0.1:18865/v1/bridge/connect", local),
                Ok(())
            );
        }
        for profile in [None, Some(Dev), Some(Prod)] {
            for (url, base) in [
                ("wss://coord.ghalbol.com/v1/bridge/connect", local),
                ("ws://192.168.1.9:18865/v1/bridge/connect", local),
                ("https://127.0.0.1:18865/v1/bridge/connect", local),
                ("wss://evil.example/v1/bridge/connect", "https://coord.ghalbol.com"),
            ] {
                assert!(check_bridge_connect_url_for(profile, url, base).is_err(), "{profile:?} {url}");
            }
        }
        let home = "https://coord.ghalbol.com:8443";
        let wss = "wss://coord.ghalbol.com:8443/v1/bridge/connect";
        assert_eq!(check_bridge_connect_url_for(Some(Prod), wss, home), Ok(()));
        // Same host, but the profile forbids it: a dev build never bridges via production,
        // a release build never via plain ws.
        assert!(check_bridge_connect_url_for(Some(Dev), wss, home).is_err());
        assert!(check_bridge_connect_url_for(
            Some(Prod),
            "ws://coord.ghalbol.com:8443/v1/bridge/connect",
            home
        )
        .is_err());
    }

    #[test]
    fn a_bridge_may_be_on_another_call_server_of_ours() {
        let coord = "https://coord.ghalbol.com";
        let check = |profile, url: &str, base: &str| check_bridge_connect_url_for(profile, url, base);
        let us = "wss://relay-us.ghalbol.com/v1/bridge/connect";
        assert_eq!(check(Some(Prod), us, coord), Ok(()));
        for url in [
            "ws://relay-us.ghalbol.com/v1/bridge/connect",
            "wss://www.ghalbol.com/v1/bridge/connect",
            "wss://delivery.ghalbol.com/v1/bridge/connect",
            "wss://relay-.ghalbol.com/v1/bridge/connect",
            "wss://relay-us.evil.example/v1/bridge/connect",
            "wss://relay-us.ghalbol.com.evil.example/v1/bridge/connect",
            "wss://relay-us.evilghalbol.com/v1/bridge/connect",
            "wss://relay-a.b.ghalbol.com/v1/bridge/connect",
            "wss://relay-us.ghalbol.com@evil.example/v1/bridge/connect",
        ] {
            assert!(check(Some(Prod), url, coord).is_err(), "{url}");
        }
        assert!(check(Some(Dev), us, "http://127.0.0.1:18865").is_err());
        assert!(check(Some(Dev), us, coord).is_err());
        assert!(check(None, us, "https://coord.example").is_err());
    }

    #[test]
    fn production_ignores_every_endpoint_override() {
        for key in ENDPOINT_OVERRIDE_KEYS {
            assert!(override_decision(Some(Prod), key, "http://127.0.0.1:18865").is_err(), "{key}");
            assert!(override_decision(Some(Prod), key, "https://coord.ghalbol.com").is_err(), "{key}");
            assert_eq!(override_decision(None, key, "anything"), Ok(()), "{key}");
        }
        for key in crate::endpoint_policy::PRODUCTION_FORBIDDEN_KEYS {
            assert!(ENDPOINT_OVERRIDE_KEYS.contains(&key), "{key}");
        }
    }

    #[test]
    fn development_overrides_stay_local() {
        assert_eq!(override_decision(Some(Dev), "GHALBOL_COORD_DIAL", "192.168.1.5:18865"), Ok(()));
        assert!(override_decision(Some(Dev), "GHALBOL_COORD_DIAL", "coord.ghalbol.com:8443").is_err());
        assert!(override_decision(Some(Dev), "GHALBOL_COORD_DIAL", "203.0.113.7").is_err());
        assert_eq!(override_decision(Some(Dev), "GHALBOL_COORD_URL", "http://127.0.0.1:18865"), Ok(()));
        assert!(override_decision(Some(Dev), "GHALBOL_COORD_BASE", "https://coord.ghalbol.com").is_err());
        assert_eq!(
            override_decision(Some(Dev), "GHALBOL_DELIVERY_URL_LOCAL", "ws://10.0.2.2:18870"),
            Ok(())
        );
        assert!(override_decision(
            Some(Dev),
            "GHALBOL_DELIVERY_URL_LOCAL",
            "wss://delivery.ghalbol.com:55003"
        )
        .is_err());
        assert_eq!(override_decision(Some(Dev), "GHALBOL_COORD_INSECURE_TLS", "1"), Ok(()));
    }

    #[test]
    fn profile_filters_urls() {
        assert_eq!(allows_for(None, EndpointKind::Coord, "https://anything.example"), Ok(()));
        assert!(allows_for(Some(Prod), EndpointKind::Coord, "http://127.0.0.1:18865").is_err());
        assert!(allows_for(Some(Dev), EndpointKind::Delivery, "wss://delivery.ghalbol.com:55003").is_err());
        assert_eq!(allows_for(Some(Dev), EndpointKind::Delivery, "ws://127.0.0.1:18870"), Ok(()));
    }
}
