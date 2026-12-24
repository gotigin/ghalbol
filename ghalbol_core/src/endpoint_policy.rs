//! **Dev = local, release = production** — which coord / delivery endpoints a build may use.
//!
//! - **Production** builds use only `https://` coord URLs and a `wss://` delivery URL on
//!   `*.ghalbol.com`, and carry none of the endpoint override knobs
//!   ([`PRODUCTION_FORBIDDEN_KEYS`]).
//! - **Development** builds use only plain `http://` / `ws://` URLs whose host is a loopback or
//!   RFC 1918 IP literal — the local dev stack (`scripts/dev-servers.sh`), never production.
//!
//! One file, two users: `apps/ghalbol/build.rs` includes it with `#[path]` and fails the bake
//! when the env file breaks the policy, and `ghalbol_core` applies the same rules at run time
//! (`endpoint_guard`) with the profile the app compiled in. Keep it `std`-only so the build
//! script stays dependency-free, and keep every public item reachable from [`check_env`],
//! [`check_dev_host`] or [`with_dev_host`] (the build script must compile warning-free).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// Production endpoints live on subdomains of this domain.
pub const PRODUCTION_DOMAIN: &str = "ghalbol.com";

/// Host baked into `development.env`; a build-time `GHALBOL_DEV_HOST` replaces it.
pub const DEV_DEFAULT_HOST: &str = "127.0.0.1";

/// Endpoint override keys a production bake must not contain (production run time ignores them).
pub const PRODUCTION_FORBIDDEN_KEYS: [&str; 5] = [
    "GHALBOL_COORD_DIAL",
    "GHALBOL_DELIVERY_URL_LOCAL",
    "GHALBOL_COORD_INSECURE_TLS",
    "GHALBOL_COORD_URL",
    "GHALBOL_COORD_BASE",
];

/// The app's build profile: `GHALBOL_ENV` at compile time (never a run-time variable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildProfile {
    Development,
    Production,
}

impl BuildProfile {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "development" => Some(Self::Development),
            "production" => Some(Self::Production),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Production => "production",
        }
    }
}

/// Which server a URL points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointKind {
    /// Coord HTTP base. A bridge `connect_url` is checked as its `http(s)` form.
    Coord,
    /// Delivery mailbox WebSocket.
    Delivery,
}

impl EndpointKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Coord => "coord",
            Self::Delivery => "delivery",
        }
    }

    /// The only scheme a profile may use for this kind of endpoint.
    pub fn scheme(self, profile: BuildProfile) -> &'static str {
        match (profile, self) {
            (BuildProfile::Production, Self::Coord) => "https",
            (BuildProfile::Production, Self::Delivery) => "wss",
            (BuildProfile::Development, Self::Coord) => "http",
            (BuildProfile::Development, Self::Delivery) => "ws",
        }
    }
}

/// `(scheme, host)` of `scheme://host[:port][/path][?query]`, both lowercase. IPv6 hosts come
/// back without brackets. Rejects userinfo, bad ports and bare (unbracketed) IPv6.
pub fn url_scheme_host(url: &str) -> Result<(String, String), String> {
    let t = url.trim();
    let (scheme, rest) = t
        .split_once("://")
        .ok_or_else(|| format!("{t:?} is not a scheme://host URL"))?;
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(format!("{t:?} has an invalid scheme"));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err(format!("{t:?} must not carry userinfo"));
    }
    let port_ok = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok();
    let host = if let Some(inner) = authority.strip_prefix('[') {
        let (h, tail) = inner
            .split_once(']')
            .ok_or_else(|| format!("{t:?} has an unclosed IPv6 bracket"))?;
        if !(tail.is_empty() || tail.strip_prefix(':').is_some_and(port_ok)) {
            return Err(format!("{t:?} has an invalid port"));
        }
        h
    } else {
        match authority.split_once(':') {
            Some((h, p)) if port_ok(p) => h,
            Some(_) => return Err(format!("{t:?} has an invalid port")),
            None => authority,
        }
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err(format!("{t:?} has no host"));
    }
    Ok((scheme.to_ascii_lowercase(), host))
}

/// Loopback (`127.0.0.0/8`, `::1`) or RFC 1918 private IPv4 (`10/8`, `172.16/12`,
/// `192.168/16`). IP literals only: names such as `localhost` need a resolver and are refused.
pub fn host_is_dev_local(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback() || v4.is_private(),
        Ok(IpAddr::V6(v6)) => v6.is_loopback(),
        Err(_) => false,
    }
}

/// A DNS name under the production domain (`*.ghalbol.com`). Never an IP literal.
pub fn host_is_production(host: &str) -> bool {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if h.parse::<IpAddr>().is_ok() {
        return false;
    }
    let labels_ok = h.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    labels_ok
        && h.len() > PRODUCTION_DOMAIN.len() + 1
        && h.ends_with(PRODUCTION_DOMAIN)
        && h.as_bytes()[h.len() - PRODUCTION_DOMAIN.len() - 1] == b'.'
}

/// `GHALBOL_COORD_DIAL` value (`ip` or `ip:port`) that stays on the local dev network.
pub fn dial_target_is_dev_local(raw: &str) -> bool {
    let t = raw.trim();
    match t.parse::<SocketAddr>() {
        Ok(addr) => host_is_dev_local(&addr.ip().to_string()),
        Err(_) => host_is_dev_local(t),
    }
}

/// `Ok` when `url` is an allowed `kind` endpoint for `profile`.
pub fn check_url(profile: BuildProfile, kind: EndpointKind, url: &str) -> Result<(), String> {
    let (scheme, host) = url_scheme_host(url)?;
    let want = kind.scheme(profile);
    if scheme != want {
        return Err(format!(
            "{url}: {} {} URLs must use {want}://",
            profile.as_str(),
            kind.label()
        ));
    }
    match profile {
        BuildProfile::Production if !host_is_production(&host) => Err(format!(
            "{url}: production {} hosts must be *.{PRODUCTION_DOMAIN}",
            kind.label()
        )),
        BuildProfile::Development if !host_is_dev_local(&host) => Err(format!(
            "{url}: development {} hosts must be loopback or RFC 1918 addresses (the local dev stack)",
            kind.label()
        )),
        _ => Ok(()),
    }
}

/// URLs in a `GHALBOL_COORD_URLS` value: a JSON array of strings or a comma / semicolon /
/// whitespace separated list (the shapes `coord_runtime::parse_coord_urls` accepts).
pub fn parse_url_list(raw: &str) -> Vec<String> {
    raw.split(|c: char| matches!(c, ',' | ';' | '[' | ']' | '"' | '\'') || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Every policy violation in a baked env (`KEY` → value lookup). Empty means allowed.
pub fn check_env<'a>(
    profile: BuildProfile,
    get: impl Fn(&str) -> Option<&'a str>,
) -> Vec<String> {
    let mut bad = Vec::new();
    let nonempty = |key: &str| get(key).map(str::trim).filter(|v| !v.is_empty());

    let coord = parse_url_list(nonempty("GHALBOL_COORD_URLS").unwrap_or(""));
    if coord.is_empty() && profile == BuildProfile::Production {
        bad.push(format!(
            "GHALBOL_COORD_URLS is empty (production needs https://*.{PRODUCTION_DOMAIN})"
        ));
    }
    for url in &coord {
        if let Err(e) = check_url(profile, EndpointKind::Coord, url) {
            bad.push(format!("GHALBOL_COORD_URLS: {e}"));
        }
    }
    match nonempty("GHALBOL_DELIVERY_URL") {
        Some(url) => {
            if let Err(e) = check_url(profile, EndpointKind::Delivery, url) {
                bad.push(format!("GHALBOL_DELIVERY_URL: {e}"));
            }
        }
        None if profile == BuildProfile::Production => bad.push(format!(
            "GHALBOL_DELIVERY_URL is empty (production needs wss://*.{PRODUCTION_DOMAIN})"
        )),
        None => {}
    }

    match profile {
        BuildProfile::Production => {
            for key in PRODUCTION_FORBIDDEN_KEYS {
                if get(key).is_some() {
                    bad.push(format!("{key} must not be set in a production build"));
                }
            }
        }
        BuildProfile::Development => {
            if let Some(url) = nonempty("GHALBOL_DELIVERY_URL_LOCAL") {
                if let Err(e) = check_url(profile, EndpointKind::Delivery, url) {
                    bad.push(format!("GHALBOL_DELIVERY_URL_LOCAL: {e}"));
                }
            }
            for key in ["GHALBOL_COORD_URL", "GHALBOL_COORD_BASE"] {
                if let Some(url) = nonempty(key) {
                    if let Err(e) = check_url(profile, EndpointKind::Coord, url) {
                        bad.push(format!("{key}: {e}"));
                    }
                }
            }
            if let Some(dial) = nonempty("GHALBOL_COORD_DIAL") {
                if !dial_target_is_dev_local(dial) {
                    bad.push(format!(
                        "GHALBOL_COORD_DIAL={dial}: development dial targets must be loopback or RFC 1918 IP literals"
                    ));
                }
            }
        }
    }
    bad
}

/// `GHALBOL_DEV_HOST` (build time, development only): a loopback or RFC 1918 IPv4 literal.
pub fn check_dev_host(host: &str) -> Result<(), String> {
    let t = host.trim();
    match t.parse::<Ipv4Addr>() {
        Ok(ip) if ip.is_loopback() || ip.is_private() => Ok(()),
        _ => Err(format!(
            "GHALBOL_DEV_HOST={t:?} must be a loopback or RFC 1918 IPv4 address (e.g. 127.0.0.1, 10.0.2.2, 192.168.1.20)"
        )),
    }
}

/// Replace the [`DEV_DEFAULT_HOST`] authority in one env value (`GHALBOL_COORD_URLS`,
/// `GHALBOL_DELIVERY_URL`) with `dev_host`. `127.0.0.10` and other hosts are left alone.
pub fn with_dev_host(value: &str, dev_host: &str) -> String {
    let needle = format!("://{DEV_DEFAULT_HOST}");
    let mut out = String::with_capacity(value.len() + 16);
    let mut rest = value;
    while let Some(i) = rest.find(&needle) {
        let after = &rest[i + needle.len()..];
        let ends_host = after
            .chars()
            .next()
            .is_none_or(|c| matches!(c, ':' | '/' | '"' | '\'' | ']' | ',' | ';' | '?' | '#') || c.is_whitespace());
        out.push_str(&rest[..i + 3]);
        out.push_str(if ends_host { dev_host } else { DEV_DEFAULT_HOST });
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use BuildProfile::{Development as Dev, Production as Prod};
    use EndpointKind::{Coord, Delivery};

    /// Same reading as `apps/ghalbol/build.rs`: `KEY=value`, quotes trimmed, `#` comments.
    fn env_map(text: &str) -> BTreeMap<String, String> {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| {
                (
                    k.trim().to_string(),
                    v.trim().trim_matches('"').trim_matches('\'').to_string(),
                )
            })
            .collect()
    }

    fn violations(profile: BuildProfile, text: &str) -> Vec<String> {
        let map = env_map(text);
        check_env(profile, |k| map.get(k).map(String::as_str))
    }

    #[test]
    fn shipped_env_files_pass_their_profile() {
        let dev = include_str!("../../apps/ghalbol/env/development.env");
        let prod = include_str!("../../apps/ghalbol/env/production.env");
        assert_eq!(violations(Dev, dev), Vec::<String>::new());
        assert_eq!(violations(Prod, prod), Vec::<String>::new());
        // …and never the other one: dev has no production host, prod no local one.
        assert!(!violations(Prod, dev).is_empty());
        assert!(!violations(Dev, prod).is_empty());
        assert!(!dev.contains(PRODUCTION_DOMAIN), "development.env names a production host");
    }

    #[test]
    fn production_accepts_only_tls_ghalbol_subdomains() {
        for ok in [
            "https://coord.ghalbol.com",
            "https://coord.ghalbol.com:8443",
            "https://coord.ghalbol.com/",
            "https://COORD.ghalbol.com.",
        ] {
            assert_eq!(check_url(Prod, Coord, ok), Ok(()), "{ok}");
        }
        assert_eq!(check_url(Prod, Delivery, "wss://delivery.ghalbol.com:55003"), Ok(()));
        for bad in [
            "http://coord.ghalbol.com",
            "wss://coord.ghalbol.com",
            "https://127.0.0.1:18865",
            "https://10.0.2.2:18865",
            "https://192.168.1.5",
            "https://[::1]:443",
            "https://localhost",
            "https://coord.local",
            "https://ghalbol.com",
            "https://evilghalbol.com",
            "https://coord.ghalbol.com.evil.example",
            "https://user@coord.ghalbol.com",
            "https://coord.ghalbol.com:99999",
            "coord.ghalbol.com",
        ] {
            assert!(check_url(Prod, Coord, bad).is_err(), "{bad}");
        }
        for bad in [
            "ws://delivery.ghalbol.com:55003",
            "https://delivery.ghalbol.com:55003",
            "wss://127.0.0.1:18870",
            "wss://100.64.0.1:18870",
        ] {
            assert!(check_url(Prod, Delivery, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn development_accepts_only_plain_local_addresses() {
        for ok in [
            "http://127.0.0.1:18865",
            "http://10.0.2.2:18865",
            "http://192.168.1.20:18865",
            "http://172.16.0.9:18865",
            "http://172.31.255.1:18865",
            "http://[::1]:18865",
        ] {
            assert_eq!(check_url(Dev, Coord, ok), Ok(()), "{ok}");
        }
        assert_eq!(check_url(Dev, Delivery, "ws://127.0.0.1:18870"), Ok(()));
        for bad in [
            "https://127.0.0.1:18865",
            "http://coord.ghalbol.com:8443",
            "https://coord.ghalbol.com:8443",
            "http://localhost:18865",
            "http://0.0.0.0:18865",
            "http://172.32.0.1:18865",
            "http://100.64.0.1:18865",
            "http://169.254.1.1:18865",
            "http://8.8.8.8:18865",
            "http://[2001:db8::1]:18865",
        ] {
            assert!(check_url(Dev, Coord, bad).is_err(), "{bad}");
        }
        for bad in [
            "wss://delivery.ghalbol.com:55003",
            "ws://delivery.ghalbol.com:55003",
            "wss://127.0.0.1:18870",
            "http://127.0.0.1:18870",
        ] {
            assert!(check_url(Dev, Delivery, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn production_bake_rejects_local_urls_and_override_knobs() {
        let base = "GHALBOL_ENV=production\nGHALBOL_APP_ID=com.ghalbol\nGHALBOL_APP_LABEL=\"Ghal Bol\"\n";
        let good = format!(
            "{base}GHALBOL_COORD_URLS=[\"https://coord.ghalbol.com\"]\nGHALBOL_DELIVERY_URL=wss://delivery.ghalbol.com:55003\n"
        );
        assert!(violations(Prod, &good).is_empty());

        let local_coord = good.replace("https://coord.ghalbol.com", "http://127.0.0.1:18865");
        assert_eq!(violations(Prod, &local_coord).len(), 1, "{:?}", violations(Prod, &local_coord));
        let mixed = good.replace(
            "[\"https://coord.ghalbol.com\"]",
            "[\"https://coord.ghalbol.com\",\"https://192.168.1.5\"]",
        );
        assert_eq!(violations(Prod, &mixed).len(), 1);
        let local_delivery = good.replace("wss://delivery.ghalbol.com:55003", "ws://10.0.2.2:18870");
        assert_eq!(violations(Prod, &local_delivery).len(), 1);
        for key in PRODUCTION_FORBIDDEN_KEYS {
            let v = violations(Prod, &format!("{good}{key}=\n"));
            assert_eq!(v.len(), 1, "{key}: {v:?}");
            assert!(v[0].starts_with(key), "{v:?}");
        }
        assert_eq!(violations(Prod, base).len(), 2, "missing URLs must fail");
    }

    #[test]
    fn development_bake_rejects_production_and_public_overrides() {
        let good = include_str!("../../apps/ghalbol/env/development.env");
        for extra in [
            "GHALBOL_COORD_URLS=[\"https://coord.ghalbol.com:8443\"]",
            "GHALBOL_DELIVERY_URL=wss://delivery.ghalbol.com:55003",
            "GHALBOL_DELIVERY_URL_LOCAL=ws://203.0.113.9:8770",
            "GHALBOL_COORD_URL=https://coord.ghalbol.com",
            "GHALBOL_COORD_BASE=http://8.8.8.8",
            "GHALBOL_COORD_DIAL=203.0.113.9:8443",
        ] {
            let v = violations(Dev, &format!("{good}\n{extra}\n"));
            assert_eq!(v.len(), 1, "{extra}: {v:?}");
        }
        for fine in [
            "GHALBOL_COORD_DIAL=192.168.1.20:18865",
            "GHALBOL_DELIVERY_URL_LOCAL=ws://192.168.1.20:18870",
            "GHALBOL_COORD_URLS=",
        ] {
            assert!(violations(Dev, &format!("{good}\n{fine}\n")).is_empty(), "{fine}");
        }
    }

    #[test]
    fn url_lists_parse_json_and_delimited_shapes() {
        assert_eq!(
            parse_url_list("[\"http://127.0.0.1:18865\", \"http://10.0.2.2:18865\"]"),
            vec!["http://127.0.0.1:18865", "http://10.0.2.2:18865"]
        );
        assert_eq!(
            parse_url_list("https://a.ghalbol.com; https://b.ghalbol.com\nhttps://c.ghalbol.com"),
            vec!["https://a.ghalbol.com", "https://b.ghalbol.com", "https://c.ghalbol.com"]
        );
        assert!(parse_url_list("  [] ").is_empty());
    }

    #[test]
    fn dev_host_is_local_ipv4_and_replaces_only_the_default_host() {
        for ok in ["127.0.0.1", "10.0.2.2", "192.168.1.20", "172.20.1.1"] {
            assert_eq!(check_dev_host(ok), Ok(()), "{ok}");
        }
        for bad in ["localhost", "coord.ghalbol.com", "8.8.8.8", "::1", "192.168.1.20:18865", ""] {
            assert!(check_dev_host(bad).is_err(), "{bad}");
        }
        assert_eq!(
            with_dev_host("[\"http://127.0.0.1:18865\"]", "192.168.1.20"),
            "[\"http://192.168.1.20:18865\"]"
        );
        assert_eq!(with_dev_host("ws://127.0.0.1:18870", "10.0.2.2"), "ws://10.0.2.2:18870");
        assert_eq!(
            with_dev_host("ws://127.0.0.10:18870 http://127.0.0.1", "10.0.2.2"),
            "ws://127.0.0.10:18870 http://10.0.2.2"
        );
        // The substituted dev env still passes the development policy.
        let dev = include_str!("../../apps/ghalbol/env/development.env");
        let mut map = env_map(dev);
        for key in ["GHALBOL_COORD_URLS", "GHALBOL_DELIVERY_URL"] {
            let v = with_dev_host(&map[key], "192.168.1.20");
            assert!(v.contains("192.168.1.20"), "{key}={v}");
            map.insert(key.to_string(), v);
        }
        assert!(check_env(Dev, |k| map.get(k).map(String::as_str)).is_empty());
    }

    #[test]
    fn url_parts_are_strict() {
        assert_eq!(
            url_scheme_host("HTTPS://Coord.GHALBOL.com:8443/v1/x?y=1").unwrap(),
            ("https".to_string(), "coord.ghalbol.com".to_string())
        );
        assert_eq!(url_scheme_host("http://[::1]:18865").unwrap().1, "::1");
        assert!(url_scheme_host("http://::1:18865").is_err());
        assert!(url_scheme_host("http://:18865").is_err());
        assert!(url_scheme_host("http://127.0.0.1:").is_err());
        assert!(url_scheme_host("http://u:p@127.0.0.1:1").is_err());
        assert!(dial_target_is_dev_local("127.0.0.1:18865"));
        assert!(dial_target_is_dev_local("192.168.1.2"));
        assert!(!dial_target_is_dev_local("coord.ghalbol.com:8443"));
        assert!(!dial_target_is_dev_local("203.0.113.9"));
    }
}
