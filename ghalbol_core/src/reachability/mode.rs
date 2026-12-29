//! Which way leads to each of our servers at the moment.
//!
//! Kept for each host name apart: a network may let the call server through and not the mailbox.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::classify::FailureClass;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Way {
    /// The usual one: the name is looked up and stands in the open part of the connection.
    #[default]
    Direct,
    /// The same server at the same speed, at an address the app knows, without saying the name.
    Unnamed(SocketAddr),
    /// Through Tor, by a SOCKS door on this device.
    Tor(SocketAddr),
}

impl Way {
    pub fn socks(self) -> Option<SocketAddr> {
        match self {
            Self::Tor(socks) => Some(socks),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Host {
    port: u16,
    way: Way,
    class: Option<FailureClass>,
    reason: String,
    /// Failures in a row while the rest of the internet worked.
    failures: u32,
    /// The first of them.
    since: Option<Instant>,
}

static HOSTS: Mutex<Option<HashMap<String, Host>>> = Mutex::new(None);

/// Ambiguous failures with working internet before another way is tried.
pub const AMBIGUOUS_ESCALATE_THRESHOLD: u32 = 2;
/// Longer than a restart of our server takes.
const SERVER_RESTART: Duration = Duration::from_secs(3 * 60);

fn with_hosts<R>(f: impl FnOnce(&mut HashMap<String, Host>) -> R) -> R {
    f(HOSTS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

pub fn way(host: &str) -> Way {
    with_hosts(|h| h.get(host).map(|h| h.way).unwrap_or_default())
}

/// The way to `host` has just worked.
pub(super) fn take(host: &str, port: u16, way: Way) {
    with_hosts(|h| {
        let entry = h.entry(host.to_string()).or_default();
        *entry = Host { port, way, ..Host::default() };
    });
}

pub fn direct_works(host: &str) {
    with_hosts(|h| h.remove(host));
}

/// Another network may block nothing: begin with the usual way again.
pub(super) fn forget() {
    with_hosts(HashMap::clear);
}

/// Hosts that are reached in another way than the usual one.
pub(super) fn off_the_usual_way() -> Vec<(String, u16, Way)> {
    with_hosts(|h| {
        h.iter()
            .filter(|(_, h)| h.way != Way::Direct)
            .map(|(name, h)| (name.clone(), h.port, h.way))
            .collect()
    })
}

/// Tor's door, if one of our servers is reached through it.
pub fn tor_in_use() -> Option<SocketAddr> {
    with_hosts(|h| h.values().find_map(|h| h.way.socks()))
}

pub(super) fn note_failure(host: &str, class: FailureClass, reason: &str) {
    with_hosts(|h| {
        let entry = h.entry(host.to_string()).or_default();
        entry.class = Some(class);
        entry.reason = reason.to_string();
        if matches!(class, FailureClass::Ambiguous | FailureClass::LikelyCensorship) {
            entry.failures = entry.failures.saturating_add(1);
            entry.since.get_or_insert_with(Instant::now);
        }
    });
}

pub(super) fn should_escalate(host: &str, class: FailureClass, internet_probe: Option<bool>) -> bool {
    match class {
        FailureClass::Offline
        | FailureClass::LocalCaptiveOrDnsBroken
        | FailureClass::AuthOrConfig => false,
        FailureClass::LikelyCensorship => true,
        FailureClass::Ambiguous => {
            let failures = with_hosts(|h| h.get(host).map_or(0, |h| h.failures));
            failures >= AMBIGUOUS_ESCALATE_THRESHOLD && internet_probe == Some(true)
        }
    }
}

/// Our server may just be restarting: it refuses, instead of being silent. Not worth Tor yet, which
/// would load some megabytes on every device.
pub(super) fn may_be_down(host: &str) -> bool {
    with_hosts(|h| {
        h.get(host).is_some_and(|h| {
            h.class == Some(FailureClass::Ambiguous) && h.since.is_some_and(|at| at.elapsed() < SERVER_RESTART)
        })
    })
}

pub(super) fn last_failure(host: &str) -> (Option<FailureClass>, String) {
    with_hosts(|h| h.get(host).map(|h| (h.class, h.reason.clone())).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_escalate_policy_table() {
        let host = "policy.example.org";
        for class in [
            FailureClass::Offline,
            FailureClass::LocalCaptiveOrDnsBroken,
            FailureClass::AuthOrConfig,
        ] {
            assert!(!should_escalate(host, class, Some(true)));
        }
        assert!(should_escalate(host, FailureClass::LikelyCensorship, None));
        assert!(!should_escalate(host, FailureClass::Ambiguous, Some(true)));
        note_failure(host, FailureClass::Ambiguous, "one");
        assert!(!should_escalate(host, FailureClass::Ambiguous, Some(true)));
        note_failure(host, FailureClass::Ambiguous, "two");
        assert!(should_escalate(host, FailureClass::Ambiguous, Some(true)));
        assert!(!should_escalate(host, FailureClass::Ambiguous, Some(false)));
        assert!(may_be_down(host), "no Tor in the first minutes");
        note_failure(host, FailureClass::LikelyCensorship, "silent");
        assert!(!may_be_down(host));
        direct_works(host);
        assert!(!should_escalate(host, FailureClass::Ambiguous, Some(true)));
    }

    #[test]
    fn a_blocked_mailbox_says_nothing_about_the_call_server() {
        let addr: SocketAddr = "127.0.0.1:1".parse().unwrap();
        take("mail.example.org", 55003, Way::Tor(addr));
        assert_eq!(way("mail.example.org").socks(), Some(addr));
        assert_eq!(way("calls.example.org"), Way::Direct);
        direct_works("mail.example.org");
        assert_eq!(way("mail.example.org"), Way::Direct);
    }
}
