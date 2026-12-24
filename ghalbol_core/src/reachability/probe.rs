//! Neutral internet probes (clearnet, not Ghal Bol hosts).

use std::time::Duration;

use super::http::{build_reqwest_blocking_client, HttpDial};

const PROBE_URL: &str = "https://connectivitycheck.gstatic.com/generate_204";
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);

/// Short HTTPS GET to a neutral endpoint; `true` if we get any HTTP response without connect/TLS failure.
pub fn general_internet_works() -> bool {
    let client = match build_reqwest_blocking_client(
        HttpDial::Direct,
        "connectivitycheck.gstatic.com",
        false,
        None,
    ) {
        Ok(c) => c,
        Err(_) => return false,
    };
    match client.get(PROBE_URL).timeout(PROBE_TIMEOUT).send() {
        Ok(resp) => {
            let code = resp.status().as_u16();
            code == 204 || code == 200 || (300..400).contains(&code)
        }
        Err(_) => false,
    }
}

/// Whether `err` plausibly means only the Ghal Bol host failed (not entire stack).
pub fn err_targets_ghalbol_host(err: &str, host: &str) -> bool {
    let e = err.to_ascii_lowercase();
    let h = host.to_ascii_lowercase();
    e.contains(&h) || e.contains("ghalbol")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn err_targets_host_detects_substring() {
        assert!(err_targets_ghalbol_host(
            "timed out talking to coord.ghalbol.com:443",
            "coord.ghalbol.com"
        ));
        assert!(!err_targets_ghalbol_host(
            "ENETUNREACH",
            "coord.ghalbol.com"
        ));
    }
}
