//! TCP dial order for coord HTTPS / bridge WSS.
//!
//! Optional `GHALBOL_COORD_DIAL` (development builds only, local addresses only — see
//! `endpoint_guard`), then DNS. No loopback inventing.
//!
//! A network can hand out IPv6 addresses and carry nothing over them (or do that with IPv4). So
//! where DNS gives both, IPv6 is tried first, IPv4 a moment later without waiting for the end of
//! that try, and the one that answers goes to the top (as in RFC 8305).

use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long IPv6 is tried alone.
const IPV6_HEAD_START: Duration = Duration::from_millis(250);
const ANSWER_WAIT: Duration = Duration::from_secs(4);
/// How long an answer counts before the addresses are tried again.
const ANSWER_KEPT: Duration = Duration::from_secs(60);

/// The addresses that answered last, one for each server.
static ANSWERED: Mutex<Vec<(SocketAddr, Instant)>> = Mutex::new(Vec::new());

/// Something went wrong on the way to a server: try the addresses anew the next time.
pub fn forget_answers() {
    if let Ok(mut known) = ANSWERED.lock() {
        known.clear();
    }
}

/// `addrs` with the one that answers first on top. IPv6 ones come first otherwise.
fn answering_first(addrs: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let (v6, v4): (Vec<_>, Vec<_>) = addrs.into_iter().partition(SocketAddr::is_ipv6);
    let (Some(six), Some(four)) = (v6.first().copied(), v4.first().copied()) else {
        return [v6, v4].concat();
    };
    let mut order = [v6, v4].concat();
    let known = ANSWERED.lock().ok().and_then(|mut known| {
        known.retain(|(_, at)| at.elapsed() < ANSWER_KEPT);
        known.iter().map(|(addr, _)| *addr).find(|a| order.contains(a))
    });
    let Some(first) = known.or_else(|| first_answer(six, four)) else {
        return order;
    };
    if known.is_none() {
        if let Ok(mut known) = ANSWERED.lock() {
            known.push((first, Instant::now()));
        }
    }
    order.retain(|a| *a != first);
    order.insert(0, first);
    order
}

fn first_answer(six: SocketAddr, four: SocketAddr) -> Option<SocketAddr> {
    let (tx, rx) = mpsc::channel();
    let ask = |addr: SocketAddr| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let answered = TcpStream::connect_timeout(&addr, ANSWER_WAIT).is_ok();
            let _ = tx.send(answered.then_some(addr));
        });
    };
    ask(six);
    if let Ok(Some(addr)) = rx.recv_timeout(IPV6_HEAD_START) {
        return Some(addr);
    }
    ask(four);
    drop(tx);
    // Ends when one has answered or both have given up.
    rx.iter().flatten().next()
}

/// Right after a change of the network a name lookup may hang for 5 seconds and more, although the new
/// network works, and with it every connection of a running call. After this long the addresses that
/// the same name had before in this run are used. They are kept in memory only, and the server behind
/// them has to show its certificate as always.
const LOOKUP_KNOWN: Duration = Duration::from_millis(500);
static LAST_FOUND: Mutex<Vec<(String, Vec<IpAddr>)>> = Mutex::new(Vec::new());

/// The addresses of `host`. Waits for DNS, so not for an async thread.
pub(crate) fn look_up(host: &str, port: u16) -> Vec<SocketAddr> {
    let name = host.to_string();
    let ask = move || (name.as_str(), port).to_socket_addrs().map(|all| all.map(|a| a.ip()).collect::<Vec<IpAddr>>());
    if host.parse::<IpAddr>().is_ok() {
        return ask().unwrap_or_default().into_iter().map(|ip| (ip, port).into()).collect();
    }
    look_up_with(host, ask).into_iter().map(|ip| (ip, port).into()).collect()
}

fn look_up_with(
    host: &str,
    ask: impl FnOnce() -> std::io::Result<Vec<IpAddr>> + Send + 'static,
) -> Vec<IpAddr> {
    let last = || LAST_FOUND.lock().unwrap_or_else(|e| e.into_inner());
    let known = last().iter().find(|(name, _)| name == host).map(|(_, ips)| ips.clone());
    let (tx, rx) = mpsc::channel();
    let name = host.to_string();
    // A late answer is of use for the next time.
    std::thread::spawn(move || {
        let found = ask().unwrap_or_default();
        if !found.is_empty() {
            let mut all = LAST_FOUND.lock().unwrap_or_else(|e| e.into_inner());
            all.retain(|(n, _)| *n != name);
            all.push((name, found.clone()));
        }
        let _ = tx.send(found);
    });
    match known {
        None => rx.recv().unwrap_or_default(),
        Some(known) => rx.recv_timeout(LOOKUP_KNOWN).ok().filter(|a| !a.is_empty()).unwrap_or(known),
    }
}

/// The addresses of a server, the one that answers first on top. Asks DNS and the network, so not
/// for an async thread.
pub fn server_addrs(host: &str, port: u16) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    for addr in look_up(host, port) {
        push_unique(&mut out, addr);
    }
    answering_first(out)
}

/// `(host, port)` from `https://host:port` / `http://host:port`.
const MAX_COORD_AUTHORITY_CHARS: usize = 512;
/// Bound DNS / override expansion — a pathological resolver must not create a dial storm.
const MAX_COORD_DIAL_TARGETS: usize = 16;

pub fn parse_coord_authority(base_url: &str) -> Result<(String, u16), String> {
    let t = base_url.trim().trim_end_matches('/');
    if t.len() > 2_048 {
        return Err("coord url too long".into());
    }
    let rest = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .ok_or_else(|| format!("coord url must be http(s):// (got {t})"))?;
    let authority = rest.split('/').next().unwrap_or("").trim();
    if authority.is_empty() {
        return Err("coord url missing host".into());
    }
    if authority.contains('@') {
        return Err("coord url must not include userinfo".into());
    }
    if authority.len() > MAX_COORD_AUTHORITY_CHARS {
        return Err("coord authority too long".into());
    }
    let tls = t.starts_with("https://");
    let (host, port) = if authority.starts_with('[') {
        let end = authority
            .find(']')
            .ok_or_else(|| format!("invalid IPv6 authority in {authority}"))?;
        let host = authority[1..end].trim();
        if host.is_empty() {
            return Err("coord url missing host".into());
        }
        let port = if let Some(p) = authority[end + 1..].strip_prefix(':') {
            p.parse()
                .map_err(|_| format!("invalid coord port in {authority}"))?
        } else if tls {
            443
        } else {
            80
        };
        (host.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let host = h.trim();
        let port: u16 = p
            .parse()
            .map_err(|_| format!("invalid coord port in {authority}"))?;
        (host.to_string(), port)
    } else {
        (
            authority.to_string(),
            if tls { 443 } else { 80 },
        )
    };
    Ok((host, port))
}

fn push_unique(out: &mut Vec<SocketAddr>, addr: SocketAddr) {
    if out.len() >= MAX_COORD_DIAL_TARGETS {
        return;
    }
    if !out.contains(&addr) {
        out.push(addr);
    }
}

/// Dial targets to try **before** plain system DNS for `host:port`.
///
/// Order: `GHALBOL_COORD_DIAL` (if set and the build profile allows it — never in production,
/// loopback / RFC 1918 only in development), then the DNS addresses as in `server_addrs`.
pub fn coord_dial_overrides(host: &str, port: u16) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    if let Some(raw) = crate::endpoint_guard::override_env("GHALBOL_COORD_DIAL") {
        let d = raw.trim();
        if !d.is_empty() {
            let candidate = if d.contains(':') {
                d.to_string()
            } else {
                format!("{d}:{port}")
            };
            if let Ok(iter) = candidate.to_socket_addrs() {
                for addr in iter {
                    push_unique(&mut out, addr);
                }
            }
        }
    }
    for addr in server_addrs(host, port) {
        push_unique(&mut out, addr);
    }
    out
}

/// All TCP dial strings for bridge WSS: overrides first, then `host:port`.
pub fn coord_dial_tcp_targets(host: &str, port: u16) -> Vec<String> {
    let mut out: Vec<String> = coord_dial_overrides(host, port)
        .into_iter()
        .map(|a| a.to_string())
        .collect();
    let named = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    if out.len() < MAX_COORD_DIAL_TARGETS && !out.iter().any(|c| c == &named) {
        out.push(named);
    }
    out.truncate(MAX_COORD_DIAL_TARGETS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_https_port() {
        let (h, p) = parse_coord_authority("https://coord.ghalbol.com:8443").unwrap();
        assert_eq!(h, "coord.ghalbol.com");
        assert_eq!(p, 8443);
    }

    #[test]
    fn a_hanging_lookup_does_not_hold_up_a_running_call() {
        let ips = |ip: &str| vec![ip.parse::<IpAddr>().unwrap()];
        let ask = |ip: &str, after_ms: u64| {
            let found = ips(ip);
            move || {
                std::thread::sleep(Duration::from_millis(after_ms));
                Ok(found)
            }
        };
        let fails = || Err(std::io::ErrorKind::NotFound.into());
        assert_eq!(look_up_with("a.test", fails), Vec::<IpAddr>::new());
        assert_eq!(look_up_with("a.test", ask("203.0.113.7", 700)), ips("203.0.113.7"), "nothing else is known");
        let began = Instant::now();
        assert_eq!(look_up_with("a.test", ask("203.0.113.8", 1_500)), ips("203.0.113.7"));
        assert!(began.elapsed() < Duration::from_secs(1));
        assert_eq!(look_up_with("a.test", fails), ips("203.0.113.7"));
        assert_eq!(look_up_with("a.test", ask("203.0.113.9", 0)), ips("203.0.113.9"));
        std::thread::sleep(Duration::from_millis(1_500));
        assert_eq!(look_up_with("a.test", fails), ips("203.0.113.8"), "the late answer");
        assert_eq!(look_up_with("b.test", fails), Vec::<IpAddr>::new());
    }

    /// One test, since the answers are kept for the whole process.
    #[test]
    fn the_address_that_answers_comes_first() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let four = listener.local_addr().unwrap();
        // Set aside for examples: nothing answers there.
        let silent: SocketAddr = "[2001:db8::1]:443".parse().unwrap();
        forget_answers();
        let began = Instant::now();
        assert_eq!(answering_first(vec![silent, four]), [four, silent]);
        assert!(began.elapsed() < Duration::from_secs(2), "must not wait for the silent one");
        // Kept, so the listener is not needed again.
        drop(listener);
        assert_eq!(answering_first(vec![silent, four]), [four, silent]);
        forget_answers();
        assert_eq!(answering_first(vec![four, silent]), [silent, four], "nobody answers: IPv6 first");
        assert_eq!(answering_first(vec![four]), [four]);

        let Ok(listener) = std::net::TcpListener::bind("[::1]:0") else { return };
        let six = listener.local_addr().unwrap();
        let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let four = other.local_addr().unwrap();
        assert_eq!(answering_first(vec![four, six]), [six, four], "both answer: IPv6");
    }

    #[test]
    fn dial_targets_include_named_host() {
        let t = coord_dial_tcp_targets("coord.ghalbol.com", 8443);
        assert!(t.iter().any(|c| c == "coord.ghalbol.com:8443"));
    }

    #[test]
    fn parse_rejects_userinfo_in_authority() {
        assert!(parse_coord_authority("https://user:pass@coord.example.com:8443").is_err());
    }

    #[test]
    fn parse_ipv6_bracket_authority() {
        let (h, p) = parse_coord_authority("https://[2001:db8::1]:8443").unwrap();
        assert_eq!(h, "2001:db8::1");
        assert_eq!(p, 8443);
        let (h2, p2) = parse_coord_authority("http://[::1]").unwrap();
        assert_eq!(h2, "::1");
        assert_eq!(p2, 80);
    }

    #[test]
    fn parse_rejects_oversized_authority() {
        let huge = format!("https://{}.example", "a".repeat(MAX_COORD_AUTHORITY_CHARS));
        assert!(parse_coord_authority(&huge).is_err());
        assert!(parse_coord_authority(&format!("https://x/{}", "p".repeat(3000))).is_err());
    }

    #[test]
    fn dial_target_list_is_hard_capped() {
        let mut out = Vec::new();
        for i in 0..(MAX_COORD_DIAL_TARGETS + 20) {
            let addr: SocketAddr = format!("198.51.100.{i}:443")
                .parse()
                .unwrap_or_else(|_| "198.51.100.1:443".parse().unwrap());
            push_unique(&mut out, addr);
        }
        assert_eq!(out.len(), MAX_COORD_DIAL_TARGETS);
        let targets = coord_dial_tcp_targets("example.test", 443);
        assert!(targets.len() <= MAX_COORD_DIAL_TARGETS);
    }
}
