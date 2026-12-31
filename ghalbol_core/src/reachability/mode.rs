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
    /// The first and the latest of them.
    since: Option<Instant>,
    latest: Option<Instant>,
    /// It is certain by now that this is a block.
    certain: bool,
}

impl Host {
    fn failed(&mut self, class: FailureClass, reason: &str) {
        self.class = Some(class);
        self.reason = reason.to_string();
        if matches!(class, FailureClass::Ambiguous | FailureClass::LikelyCensorship) {
            if self.latest.is_some_and(|at| at.elapsed() > APART) {
                (self.failures, self.since) = (0, None);
            }
            self.failures = self.failures.saturating_add(1);
            self.since.get_or_insert_with(Instant::now);
            self.latest = Some(Instant::now());
        } else {
            // The network itself is the reason now: what was before proves nothing.
            (self.failures, self.since, self.latest) = (0, None, None);
        }
    }

    /// `neighbour`: when another name of ours was last reached in the usual way.
    fn out_of_reach_for_long(&self, neighbour: Option<Instant>) -> bool {
        let (Some(class), Some(since)) = (self.class, self.since) else { return false };
        let long = since.elapsed();
        if class != FailureClass::LikelyCensorship {
            return long >= REFUSED_FOR;
        }
        long >= SILENT_FOR || long >= NEIGHBOUR && neighbour.is_some_and(|at| at > since + NEIGHBOUR / 2)
    }
}

static HOSTS: Mutex<Option<HashMap<String, Host>>> = Mutex::new(None);

/// Ambiguous failures with working internet before another way is tried.
pub const AMBIGUOUS_ESCALATE_THRESHOLD: u32 = 2;
/// Our server may just be starting again, and not be blocked at all. Without a proof of a block Tor
/// waits longer than that takes: while the server refuses, and while it is silent.
const REFUSED_FOR: Duration = Duration::from_secs(3 * 60);
const SILENT_FOR: Duration = Duration::from_secs(90);
/// Failures further apart don't belong together.
const APART: Duration = Duration::from_secs(10 * 60);
/// One of our names works, another one on the same machine is silent for this long.
const NEIGHBOUR: Duration = Duration::from_secs(20);

/// A device in use reaches the call server more often than this.
const LATELY: Duration = Duration::from_secs(2 * 60);

/// When the usual way to each server worked last.
static WORKED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

fn with_worked<R>(f: impl FnOnce(&mut HashMap<String, Instant>) -> R) -> R {
    f(WORKED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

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
    with_worked(|w| w.insert(host.to_string(), Instant::now()));
    with_hosts(|h| h.remove(host));
}

/// Another network may block nothing: begin with the usual way again.
pub(super) fn forget() {
    with_hosts(HashMap::clear);
    with_worked(HashMap::clear);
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
    with_hosts(|h| h.entry(host.to_string()).or_default().failed(class, reason));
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

/// Without any other proof: our server has been out of reach for so long that it is no restart, or
/// only this name of it is, while another one answers.
pub(super) fn out_of_reach_for_long(host: &str) -> bool {
    let neighbour = with_worked(|w| w.iter().filter(|(name, _)| neighbours(name, host)).map(|(_, at)| *at).max());
    with_hosts(|h| h.get(host).is_some_and(|h| h.out_of_reach_for_long(neighbour)))
}

/// Another server of ours was reached in the usual way in the last minutes.
pub fn neighbour_works(host: &str) -> bool {
    with_worked(|w| w.iter().any(|(name, at)| neighbours(name, host) && at.elapsed() < LATELY))
}

/// Two names of the same owner, such as `coord` and `delivery`.
fn neighbours(a: &str, b: &str) -> bool {
    a != b && matches!((a.split_once('.'), b.split_once('.')), (Some((_, a)), Some((_, b))) if a == b)
}

pub(super) fn is_certain(host: &str) -> bool {
    with_hosts(|h| h.get(host).is_some_and(|h| h.certain))
}

pub(super) fn now_certain(host: &str) {
    with_hosts(|h| {
        if let Some(h) = h.get_mut(host) {
            h.certain = true;
        }
    });
}

/// Through Tor our servers don't answer either: they are down, and not blocked.
pub(super) fn no_block_after_all() {
    with_hosts(|h| {
        for h in h.values_mut().filter(|h| h.way == Way::Direct) {
            (h.certain, h.failures, h.since) = (false, 0, None);
        }
    });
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

    const SILENT: FailureClass = FailureClass::LikelyCensorship;
    const REFUSED: FailureClass = FailureClass::Ambiguous;

    /// As if everything had happened that many seconds earlier.
    fn age(h: &mut Host, secs: u64) {
        for at in [&mut h.since, &mut h.latest] {
            *at = at.map(|at| at.checked_sub(Duration::from_secs(secs)).expect("the machine runs for minutes"));
        }
    }

    #[test]
    fn a_short_silence_is_no_block() {
        let mut h = Host::default();
        h.failed(SILENT, "");
        assert!(!h.out_of_reach_for_long(None));
        age(&mut h, 60);
        assert!(!h.out_of_reach_for_long(None), "a machine that starts again");
        age(&mut h, 30);
        assert!(h.out_of_reach_for_long(None));
        h.failed(REFUSED, "");
        assert!(!h.out_of_reach_for_long(None), "it answers again, by refusing");
        age(&mut h, 90);
        assert!(h.out_of_reach_for_long(None));
    }

    #[test]
    fn failures_with_a_bad_network_or_a_long_time_between_are_not_added_up() {
        let mut h = Host::default();
        h.failed(SILENT, "");
        age(&mut h, 100);
        h.failed(FailureClass::Offline, "");
        h.failed(SILENT, "");
        assert!(!h.out_of_reach_for_long(None));
        age(&mut h, APART.as_secs() + 1);
        h.failed(SILENT, "");
        assert!(!h.out_of_reach_for_long(None));
    }

    #[test]
    fn a_server_whose_other_name_answers_is_not_down() {
        let mut h = Host::default();
        h.failed(SILENT, "");
        let before = Some(Instant::now());
        age(&mut h, 25);
        assert!(h.out_of_reach_for_long(Some(Instant::now())));
        assert!(!h.out_of_reach_for_long(before.map(|at| at - Duration::from_secs(25))), "worked only before");
        h.failed(REFUSED, "");
        assert!(!h.out_of_reach_for_long(Some(Instant::now())));
        assert!(neighbours("coord.example.org", "delivery.example.org"));
        assert!(!neighbours("coord.example.org", "coord.example.org"));
        assert!(!neighbours("coord.example.org", "coord.example.net"));
    }
}
