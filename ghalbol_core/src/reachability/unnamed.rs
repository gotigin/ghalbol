//! Our own server, reached directly but without its name.
//!
//! Most blocks look at names: the network's name lookup lies about `*.ghalbol.com`, or a filter
//! reads the name in the first, unencrypted message of a TLS connection (SNI) and cuts it. The app
//! knows the server's address and leaves the name out. The certificate must still be the one for
//! the name, so nobody else can answer. Same speed as the usual way, for calls too.
//!
//! Needs a server that shows the right certificate without being asked for a name. nginx does, as
//! long as each port serves one name (`ghalbol_coord/deploy`, `ghalbol_delivery/deploy`).

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;

use super::http::{HttpDial, build_reqwest_blocking_client};
use crate::coord::webpki_client_config;
use crate::p2p::native_log;

/// Our server at the time of this version. Later addresses are learned: see [`remember`].
const BUILT_IN: &[&str] = &["13.127.189.6", "2406:da1a:1b65:7c00:ad4d:2cac:8472:651b"];
/// Name services that answer over HTTPS, asked by address. Only when all known addresses fail.
const NAME_SERVICES: [&str; 2] = ["https://1.1.1.1/dns-query", "https://8.8.8.8/resolve"];
const CONNECT_WAIT: Duration = Duration::from_secs(4);
const TLS_WAIT: Duration = Duration::from_secs(5);
/// After a failure the same is not asked again for this long.
const REST: Duration = Duration::from_secs(60);
const FILE: &str = "server_addresses";

/// Last address of each host that showed the right certificate.
static KNOWN: Mutex<Option<BTreeMap<String, IpAddr>>> = Mutex::new(None);

/// When no address worked.
static FAILED: Mutex<BTreeMap<(String, u16), Instant>> = Mutex::new(BTreeMap::new());

fn failed() -> std::sync::MutexGuard<'static, BTreeMap<(String, u16), Instant>> {
    FAILED.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn network_changed() {
    failed().clear();
}

/// TLS that does not say in the open whom it is calling. The certificate is checked in full.
pub(crate) fn tls_without_name() -> rustls::ClientConfig {
    let mut tls = webpki_client_config();
    tls.enable_sni = false;
    tls
}

/// An address at which `host` proves with its certificate that it is ours. Blocking.
pub(super) fn find(host: &str, port: u16) -> Option<SocketAddr> {
    let this = (host.to_string(), port);
    if failed().get(&this).is_some_and(|at| at.elapsed() < REST) {
        return None;
    }
    let tls = Arc::new(tls_without_name());
    let known = known_addresses(host);
    let found = first_proven(host, port, &tls, &known).or_else(|| {
        let asked: Vec<IpAddr> = ask_name_services(host).into_iter().filter(|ip| !known.contains(ip)).collect();
        first_proven(host, port, &tls, &asked)
    });
    match found {
        Some(_) => failed().remove(&this),
        None => failed().insert(this, Instant::now()),
    };
    found
}

/// Learn addresses from a source that may be wrong, such as a Tor exit: the certificate decides.
pub(super) fn try_addresses(host: &str, port: u16, addrs: &[IpAddr]) -> Option<SocketAddr> {
    first_proven(host, port, &Arc::new(tls_without_name()), addrs)
}

fn first_proven(host: &str, port: u16, tls: &Arc<rustls::ClientConfig>, addrs: &[IpAddr]) -> Option<SocketAddr> {
    addrs.iter().map(|ip| SocketAddr::new(*ip, port)).find(|addr| match prove(host, *addr, tls.clone()) {
        Ok(()) => {
            remember(host, addr.ip());
            true
        }
        Err(e) => {
            native_log::info("reachability", format!("{host} without its name at {addr}: {e}"));
            false
        }
    })
}

/// A TLS handshake with `addr` in which it shows the certificate of `host`.
pub(super) fn prove(host: &str, addr: SocketAddr, tls: Arc<rustls::ClientConfig>) -> Result<(), String> {
    crate::rustls_init::ensure_rustls_crypto_provider();
    let name = ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let mut tcp = TcpStream::connect_timeout(&addr, CONNECT_WAIT).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(TLS_WAIT)).map_err(|e| e.to_string())?;
    tcp.set_write_timeout(Some(TLS_WAIT)).map_err(|e| e.to_string())?;
    let mut conn = rustls::ClientConnection::new(tls, name).map_err(|e| e.to_string())?;
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn known_addresses(host: &str) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = with_known(|k| k.get(host).copied()).into_iter().collect();
    // All our names live on one machine at present, so an address learned for one helps the other.
    let others = with_known(|k| k.values().copied().collect::<Vec<_>>());
    for ip in others.into_iter().chain(BUILT_IN.iter().filter_map(|a| a.parse().ok())) {
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

pub(super) fn ask_name_services(host: &str) -> Vec<IpAddr> {
    let mut out = Vec::new();
    for service in NAME_SERVICES {
        for kind in ["A", "AAAA"] {
            match ask_name_service(service, host, kind) {
                Ok(found) => out.extend(found),
                Err(e) => {
                    native_log::info("reachability", format!("{service}: {e}"));
                    break;
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

fn ask_name_service(service: &str, host: &str, kind: &str) -> Result<Vec<IpAddr>, String> {
    let answer: serde_json::Value = build_reqwest_blocking_client(HttpDial::Direct, host, false, None)?
        .get(format!("{service}?name={host}&type={kind}"))
        .header("Accept", "application/dns-json")
        .timeout(TLS_WAIT)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.json())
        .map_err(|e| e.to_string())?;
    Ok(addresses_in(&answer))
}

/// Aliases stand in the same list; only addresses parse.
fn addresses_in(answer: &serde_json::Value) -> Vec<IpAddr> {
    let list = answer.get("Answer").and_then(|a| a.as_array());
    list.into_iter()
        .flatten()
        .filter_map(|a| a.get("data")?.as_str()?.parse().ok())
        .take(4)
        .collect()
}

/// `host` has just shown its certificate at `ip`. Written down, so that it is still known when the
/// name cannot be looked up after the next start. A wrong entry costs a failed try, no more.
pub fn remember(host: &str, ip: IpAddr) {
    if !super::host_is_public_name(host) {
        return;
    }
    let ip = ip.to_canonical();
    let all = with_known(|k| (k.insert(host.to_string(), ip) != Some(ip)).then(|| k.clone()));
    let (Some(all), Some(path)) = (all, file()) else { return };
    let text: String = all.iter().map(|(host, ip)| format!("{host} {ip}\n")).collect();
    if let Err(e) = std::fs::write(&path, text) {
        native_log::warn("reachability", format!("server addresses not saved: {e}"));
    }
}

fn with_known<R>(f: impl FnOnce(&mut BTreeMap<String, IpAddr>) -> R) -> R {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known.is_none() {
        let Some(path) = file() else {
            // Before the app is unlocked there is no folder yet: look again the next time.
            return f(&mut BTreeMap::new());
        };
        *known = Some(std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default());
    }
    f(known.get_or_insert_default())
}

fn parse(text: &str) -> BTreeMap<String, IpAddr> {
    text.lines()
        .filter_map(|line| {
            let (host, ip) = line.trim().split_once(' ')?;
            Some((host.to_string(), ip.parse().ok()?))
        })
        .take(16)
        .collect()
}

fn file() -> Option<PathBuf> {
    super::data_dir().map(|d| d.join(FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_addresses_are_addresses() {
        assert!(BUILT_IN.iter().all(|a| a.parse::<IpAddr>().is_ok()));
    }

    #[test]
    fn reads_the_answer_of_a_name_service() {
        let answer = serde_json::json!({ "Status": 0, "Answer": [
            { "name": "a.example.org", "type": 5, "data": "b.example.org." },
            { "name": "b.example.org", "type": 1, "data": "203.0.113.7" },
        ]});
        assert_eq!(addresses_in(&answer), ["203.0.113.7".parse::<IpAddr>().unwrap()]);
        assert!(addresses_in(&serde_json::json!({ "Status": 3 })).is_empty());
    }

    #[test]
    fn a_damaged_file_is_no_harm() {
        let known = parse("coord.example.org 203.0.113.7\nnonsense\nx y\n");
        assert_eq!(known.len(), 1);
        assert_eq!(known["coord.example.org"], "203.0.113.7".parse::<IpAddr>().unwrap());
    }

    /// The point of the whole way: the name does not go out, and a wrong certificate is refused.
    #[test]
    fn the_name_stays_out_and_the_certificate_counts() {
        use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
        use std::io::Read;

        crate::rustls_init::ensure_rustls_crypto_provider();
        let made = rcgen::generate_simple_self_signed(vec!["ours.example.org".into()]).unwrap();
        let cert: CertificateDer<'static> = made.cert.der().clone();
        let serve = |cert: CertificateDer<'static>, key: Vec<u8>| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let cfg = Arc::new(
                rustls::ServerConfig::builder_with_provider(rustls::crypto::aws_lc_rs::default_provider().into())
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(vec![cert], PrivatePkcs8KeyDer::from(key).into())
                    .unwrap(),
            );
            let saw = std::thread::spawn(move || {
                let (mut tcp, _) = listener.accept().unwrap();
                let mut conn = rustls::ServerConnection::new(cfg).unwrap();
                while conn.is_handshaking() && conn.complete_io(&mut tcp).is_ok() {}
                let name = conn.server_name().map(str::to_string);
                let _ = tcp.read(&mut [0u8; 1]);
                name
            });
            (addr, saw)
        };
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.clone()).unwrap();
        let client = |sni: bool| {
            let mut c = crate::rustls_init::client_config()
                .with_root_certificates(roots.clone())
                .with_no_client_auth();
            c.enable_sni = sni;
            Arc::new(c)
        };
        assert!(!tls_without_name().enable_sni);

        let key = made.signing_key.serialize_der();
        let (addr, saw) = serve(cert.clone(), key.clone());
        prove("ours.example.org", addr, client(false)).unwrap();
        assert_eq!(saw.join().unwrap(), None, "the name must not be in the open part");

        let (addr, _) = serve(cert.clone(), key.clone());
        assert!(prove("theirs.example.org", addr, client(false)).is_err(), "certificate of another name");
        let (addr, _) = serve(cert, key);
        assert!(prove("ours.example.org", addr, Arc::new(tls_without_name())).is_err(), "issuer not trusted");
    }
}
