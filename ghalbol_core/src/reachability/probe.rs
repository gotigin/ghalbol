//! Neutral internet probes (clearnet, not GhalBol hosts).

use std::time::Duration;

use super::http::{build_reqwest_blocking_client, HttpDial};

/// The second one is for networks that block the first.
pub(super) const NEUTRAL: [&str; 2] = ["connectivitycheck.gstatic.com", "cp.cloudflare.com"];
const PROBES: [&str; 2] =
    ["https://connectivitycheck.gstatic.com/generate_204", "https://cp.cloudflare.com/generate_204"];
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);

/// Whether a neutral place answers over HTTPS. Any answer without a connect or TLS failure counts.
pub fn general_internet_works() -> bool {
    PROBES.iter().any(|url| answers(url))
}

fn answers(url: &str) -> bool {
    let Ok(client) = build_reqwest_blocking_client(HttpDial::Direct, "", false, None) else {
        return false;
    };
    match client.get(url).timeout(PROBE_TIMEOUT).send() {
        Ok(resp) => {
            let code = resp.status().as_u16();
            code == 204 || code == 200 || (300..400).contains(&code)
        }
        Err(_) => false,
    }
}

/// Whether `err` plausibly means only the GhalBol host failed (not entire stack).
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
