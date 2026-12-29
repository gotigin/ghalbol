//! Blocking HTTPS clients, direct and through Tor.

use std::net::SocketAddr;

use crate::coord::webpki_client_config;
use crate::rustls_init::ensure_rustls_crypto_provider;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpDial {
    Direct,
    Socks(SocketAddr),
}

pub fn build_reqwest_blocking_client(
    dial: HttpDial,
    host: &str,
    insecure_tls: bool,
    resolve_override: Option<SocketAddr>,
) -> Result<reqwest::blocking::Client, String> {
    ensure_rustls_crypto_provider();
    // Through Tor this includes the way across its network, often more than four seconds.
    let connect = if matches!(dial, HttpDial::Socks(_)) { 20 } else { 4 };
    let mut b = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(connect))
        .timeout(std::time::Duration::from_secs(25));
    if let Some(addr) = resolve_override {
        b = b.resolve(host, addr);
    }
    if let HttpDial::Socks(socks) = dial {
        // `socks5h`: Tor looks the name up, so the local network does not see the question.
        let proxy_url = format!("socks5h://{socks}");
        let mut proxy = reqwest::Proxy::all(&proxy_url).map_err(|e| e.to_string())?;
        if let Some((user, password)) = super::key_for(socks) {
            proxy = proxy.basic_auth(user, password);
        }
        b = b.proxy(proxy);
    }
    if insecure_tls {
        b = b.danger_accept_invalid_certs(true);
    } else {
        b = b.use_preconfigured_tls(webpki_client_config());
    }
    b.build().map_err(|e| e.to_string())
}
