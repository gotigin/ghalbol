//! Is there a newer version to download? For the Linux package only: the stores update the others.
//!
//! The question is one small file on ghalbol.com, written with the package it stands beside. It
//! carries nothing about the person or the app, and takes the way through Tor when the network
//! blocks Ghal Bol. The app never downloads or installs anything by itself.

use std::io::Read;

const HOST: &str = "ghalbol.com";
const VERSION_URL: &str = "https://ghalbol.com/downloads/linux-version.txt";

/// The version on the website when it is newer than `mine`. Blocks for seconds without a network.
pub fn newer_version(mine: &str) -> Option<String> {
    if !cfg!(target_os = "linux") || !crate::endpoint_guard::is_production() {
        return None;
    }
    match ask() {
        Ok(theirs) => newer(mine, &theirs),
        Err(e) => {
            crate::flow_log::debug("app", format!("no answer about a new version: {e}"));
            None
        }
    }
}

fn ask() -> Result<String, String> {
    use crate::reachability::{HttpDial, active_socks, build_reqwest_blocking_client};
    let dial = active_socks().map_or(HttpDial::Direct, HttpDial::Socks);
    let answer = build_reqwest_blocking_client(dial, HOST, false, None)?
        .get(VERSION_URL)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut text = String::new();
    answer.take(64).read_to_string(&mut text).map_err(|e| e.to_string())?;
    Ok(text)
}

fn newer(mine: &str, theirs: &str) -> Option<String> {
    let theirs = theirs.trim();
    (parts(theirs)? > parts(mine)?).then(|| theirs.to_owned())
}

/// `1.10.0` as numbers. Anything else, such as a "page not found" page, is no version.
fn parts(version: &str) -> Option<[u32; 3]> {
    let numbers: Vec<u32> = version.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    numbers.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_news() {
        assert_eq!(newer("1.9.0", "1.10.0\n").as_deref(), Some("1.10.0"));
        assert_eq!(newer("1.1.0", "1.1.0"), None);
        assert_eq!(newer("1.1.0", "1.0.9"), None);
        assert_eq!(newer("1.1.0", "<!doctype html>"), None);
        assert_eq!(newer("1.1.0", ""), None);
    }
}
