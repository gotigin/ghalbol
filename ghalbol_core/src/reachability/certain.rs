//! Whether our server is blocked for sure, before Tor starts.
//!
//! A silent server alone is no proof: it may have stopped, or be starting again. Proof is that this
//! network treats our *name* differently, which can be seen without our server. Without such a proof
//! ([`super::mode`]) only a long silence counts.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustls::pki_types::ServerName;

use super::unnamed;
use crate::p2p::native_log;

/// Large places that have nothing to do with us and answer whatever name they are asked for.
const NEUTRAL: [&str; 2] = ["connectivitycheck.gstatic.com", "cp.cloudflare.com"];
/// A name that belongs to neither of us, for comparison.
const OTHER_NAME: &str = "www.example.com";
const CONNECT_WAIT: Duration = Duration::from_secs(3);
const ANSWER_WAIT: Duration = Duration::from_secs(3);
/// An answer counts for this long. A second question then waits for the first.
const FRESH: Duration = Duration::from_secs(30);
/// A proven block is remembered for this long, so that later starts of the app lose no time.
const REMEMBERED: Duration = Duration::from_secs(3 * 24 * 60 * 60);
const FILE: &str = "server_blocked";

static ASKED: Mutex<BTreeMap<String, (Instant, bool)>> = Mutex::new(BTreeMap::new());

pub(super) fn network_changed() {
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// This network stops the name of `host`. Blocking, for some seconds.
pub(super) fn name_is_blocked(host: &str) -> bool {
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, blocked)) = asked.get(host)
        && at.elapsed() < FRESH
    {
        return *blocked;
    }
    let how = if name_is_cut(host) {
        Some("connections that say its name are cut")
    } else if name_is_lied_about(host) {
        Some("the name service of this network gives a wrong answer")
    } else {
        None
    };
    if let Some(how) = how {
        native_log::info("reachability", format!("{host} is blocked: {how}"));
    }
    asked.insert(host.to_string(), (Instant::now(), how.is_some()));
    how.is_some()
}

/// A neutral place answers when asked for another strange name, and not when asked for ours.
fn name_is_cut(host: &str) -> bool {
    NEUTRAL.iter().filter_map(|place| (*place, 443).to_socket_addrs().ok()?.next()).any(|place| cut_at(place, host))
}

fn cut_at(place: SocketAddr, host: &str) -> bool {
    // Twice, with the comparison in between: a weak line loses connections too.
    !answers_to(place, host) && answers_to(place, OTHER_NAME) && !answers_to(place, host) && answers_to(place, OTHER_NAME)
}

/// `place` sends a whole first answer to a TLS greeting that asks for `name`. Which one is all the
/// same, a refusal included: only something in between would leave it out.
fn answers_to(place: SocketAddr, name: &str) -> bool {
    let ask = || -> Option<()> {
        crate::rustls_init::ensure_rustls_crypto_provider();
        let tls = Arc::new(crate::coord::webpki_client_config());
        let mut conn = rustls::ClientConnection::new(tls, ServerName::try_from(name.to_string()).ok()?).ok()?;
        let mut greeting = Vec::new();
        conn.write_tls(&mut greeting).ok()?;
        let mut tcp = TcpStream::connect_timeout(&place, CONNECT_WAIT).ok()?;
        tcp.set_read_timeout(Some(ANSWER_WAIT)).ok()?;
        tcp.set_write_timeout(Some(ANSWER_WAIT)).ok()?;
        tcp.write_all(&greeting).ok()?;
        let mut head = [0u8; 5];
        tcp.read_exact(&mut head).ok()?;
        let mut rest = vec![0u8; usize::from(u16::from_be_bytes([head[3], head[4]]))];
        tcp.read_exact(&mut rest).ok()
    };
    ask().is_some()
}

/// The device's own lookup gives something else than the rest of the world gets.
fn name_is_lied_about(host: &str) -> bool {
    let here: Vec<IpAddr> = (host, 443)
        .to_socket_addrs()
        .map(|found| found.map(|a| a.ip().to_canonical()).collect())
        .unwrap_or_default();
    if here.iter().any(|ip| nowhere(*ip)) {
        return true;
    }
    let ours = unnamed::known_addresses(host);
    if here.iter().any(|ip| ours.contains(ip)) {
        return false;
    }
    let elsewhere = unnamed::ask_name_services(host);
    !elsewhere.is_empty() && !here.iter().any(|ip| elsewhere.contains(ip))
}

/// No public server can have this address.
fn nowhere(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_unspecified() || ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unspecified() || ip.is_loopback() || ip.is_unique_local(),
    }
}

/// Our server answered through Tor while the direct way stayed shut: that is a block, too.
pub(super) fn remember() {
    let Some(path) = super::data_dir().map(|d| d.join(FILE)) else { return };
    if let Err(e) = std::fs::write(&path, now().to_string()) {
        native_log::warn("reachability", format!("the block is not remembered: {e}"));
    }
}

pub(super) fn remembered() -> bool {
    super::data_dir()
        .and_then(|d| std::fs::read_to_string(d.join(FILE)).ok())
        .is_some_and(|text| still_counts(&text, now()))
}

fn still_counts(text: &str, now: u64) -> bool {
    // A clock that was set back must not make it last for ever.
    text.trim().parse::<u64>().is_ok_and(|at| at <= now && now - at < REMEMBERED.as_secs())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A neutral place behind a filter that closes every connection with `cut` in it.
    fn place(cut: &'static str) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            while let Ok((mut tcp, _)) = listener.accept() {
                let mut heard = [0u8; 4096];
                let n = tcp.read(&mut heard).unwrap_or(0);
                if !heard[..n].windows(cut.len()).any(|w| w == cut.as_bytes()) {
                    // The refusal "unrecognized name".
                    let _ = tcp.write_all(&[21, 3, 3, 0, 2, 2, 112]);
                }
            }
        });
        addr
    }

    #[test]
    fn only_a_name_that_is_cut_alone_is_proof() {
        assert!(cut_at(place("coord.example.org"), "coord.example.org"));
        assert!(!cut_at(place("something else"), "coord.example.org"), "nothing is cut");
        assert!(!cut_at(place("example"), "coord.example.org"), "the place answers to no strange name");
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(!cut_at(closed, "coord.example.org"), "the place itself is not there");
    }

    #[test]
    fn addresses_that_lead_nowhere() {
        for ip in ["0.0.0.0", "127.0.0.1", "10.10.34.35", "::", "fd00::1"] {
            assert!(nowhere(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["203.0.113.7", "2406:da1a::1"] {
            assert!(!nowhere(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_proven_block_is_remembered_for_some_days() {
        let day = 24 * 60 * 60;
        assert!(still_counts("1000", 1000 + day));
        assert!(!still_counts("1000", 1000 + 4 * day));
        assert!(!still_counts("1000", 999), "the clock was set back");
        assert!(!still_counts("", 1000));
    }

    /// `cargo test -p ghalbol_core --lib neutral_places -- --ignored`
    #[test]
    #[ignore = "needs the internet"]
    fn neutral_places_answer_to_our_name_as_to_any_other() {
        for place in NEUTRAL {
            let addr = (place, 443).to_socket_addrs().unwrap().next().unwrap();
            for name in ["coord.ghalbol.com", "delivery.ghalbol.com", OTHER_NAME] {
                assert!(answers_to(addr, name), "{place} asked for {name}");
            }
        }
    }
}
