//! mDNS LAN discovery via `mdns-sd` (`_ghalbol._tcp.local`).

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Weak;
use std::time::Duration;

use flume::Receiver;
use mdns_sd::{IfKind, ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo};
use rand_core::{OsRng, RngCore};
use tokio::sync::mpsc;

use super::lan_name::{new_lan_name, owner_of_lan_name};
use super::types::{CONNECT_MDNS_SERVICE, SessionPeer};
use crate::p2p::native_log;

/// Longer than the first address check of an mDNS daemon, which comes after 5 s.
const LEFT_NETWORK_SHUTDOWN_DELAY: Duration = Duration::from_secs(7);
/// Far more devices than one network holds; nobody there can fill the memory.
const MAX_HEARD: usize = 1_024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanDiscoveryEvent {
    Discovered {
        peer: SessionPeer,
        host: String,
        port: u16,
    },
    Expired {
        peer: SessionPeer,
    },
}

/// Where a contact was last seen, to pass over the repeats of the mDNS refresh.
struct Seen {
    name: String,
    host: String,
    port: u16,
}

/// A device that announces itself, whoever it belongs to. Only a contact's can be told apart, and
/// its owner may become a contact later.
struct Heard {
    name: String,
    host: String,
    port: u16,
}

/// While this exists, the device announces itself and searches, which others there can see.
struct Presence {
    daemon: ServiceDaemon,
    fullname: String,
    events: Receiver<ServiceEvent>,
    /// The newest last.
    heard: Vec<Heard>,
    seen: HashMap<SessionPeer, Seen>,
}

pub struct LanDiscovery {
    contacts: HashSet<SessionPeer>,
    presence: Option<Presence>,
}

impl LanDiscovery {
    /// Silent until [`Self::appear`].
    pub fn new() -> Self {
        Self { contacts: HashSet::new(), presence: None }
    }

    pub fn register_contact(&mut self, identity_wire: &str) -> Result<(), String> {
        let wire = crate::public_key_util::normalize_contact_identity_wire(identity_wire)?;
        self.contacts.insert(wire);
        Ok(())
    }

    /// From now on these are the contacts. Returns who of the new ones is around already, and who is
    /// no contact any more.
    pub fn set_contacts(&mut self, contacts: HashSet<SessionPeer>) -> Vec<LanDiscoveryEvent> {
        let before = std::mem::replace(&mut self.contacts, contacts);
        let Some(p) = &mut self.presence else { return Vec::new() };
        contacts_changed(&before, &self.contacts, &p.heard, &mut p.seen)
    }

    /// Announce this device on the networks of `addrs`, under a name nobody has seen before, and
    /// search for contacts there.
    pub fn appear(
        &mut self,
        identity_wire: &str,
        addrs: &[Ipv4Addr],
        port: u16,
    ) -> Result<(), String> {
        let addrs: Vec<IpAddr> = addrs.iter().copied().map(IpAddr::V4).collect();
        let name = new_lan_name(identity_wire)?;
        // Not the device's own name, which would tell whose it is.
        let mut host = [0u8; 8];
        OsRng.fill_bytes(&mut host);
        let host = format!("{}.local.", hex::encode(host));
        let props = HashMap::from([("v".to_string(), "2".to_string())]);
        let info = ServiceInfo::new(CONNECT_MDNS_SERVICE, &name, &host, &addrs[..], port, props)
            .map_err(|e| format!("mdns service info: {e}"))?;
        let fullname = info.get_fullname().to_string();

        let daemon = ServiceDaemon::new().map_err(|e| format!("mdns daemon: {e}"))?;
        let only_these = addrs.into_iter().map(IfKind::Addr).collect::<Vec<_>>();
        let started = daemon
            .disable_interface(IfKind::All)
            .and_then(|()| daemon.enable_interface(only_these))
            .and_then(|()| daemon.register(info))
            .and_then(|()| daemon.browse(CONNECT_MDNS_SERVICE));
        match started {
            Ok(events) => {
                let (heard, seen) = (Vec::new(), HashMap::new());
                self.presence = Some(Presence { daemon, fullname, events, heard, seen });
                Ok(())
            }
            Err(e) => {
                let _ = daemon.shutdown();
                Err(format!("mdns: {e}"))
            }
        }
    }

    /// Take the announcement back and stop searching.
    pub fn disappear(&mut self) {
        let Some(p) = self.presence.take() else { return };
        if let Err(e) = p.daemon.shutdown() {
            native_log::warn("connect", format!("mdns shutdown: {e}"));
        }
    }

    /// The device is on another network now. Stop without a word there, because taking the old
    /// announcement back would show the new network the name used on the old one. Returns the
    /// contacts that were around.
    pub fn leave_network(&mut self) -> Vec<SessionPeer> {
        let Some(p) = self.presence.take() else { return Vec::new() };
        let _ = p.daemon.disable_interface(IfKind::All);
        let daemon = p.daemon;
        // By then the daemon has dropped the old address, and has nowhere to send a goodbye.
        let later = std::thread::Builder::new().name("ghalbol_mdns_end".into()).spawn(move || {
            std::thread::sleep(LEFT_NETWORK_SHUTDOWN_DELAY);
            let _ = daemon.shutdown();
        });
        if let Err(e) = later {
            native_log::warn("connect", format!("mdns end thread: {e}"));
        }
        p.seen.into_keys().collect()
    }

    /// The contacts who are on the local network now, with their addresses.
    pub fn around(&self) -> Vec<(SessionPeer, String, u16)> {
        self.presence
            .iter()
            .flat_map(|p| &p.seen)
            .map(|(peer, s)| (peer.clone(), s.host.clone(), s.port))
            .collect()
    }

    /// Drain pending mDNS events into connect-layer discovery events (non-blocking).
    pub fn drain_events(&mut self) -> Vec<LanDiscoveryEvent> {
        let Self { contacts, presence } = self;
        let Some(p) = presence else { return Vec::new() };
        let mut out = Vec::new();
        while let Ok(event) = p.events.try_recv() {
            out.extend(match event {
                ServiceEvent::ServiceResolved(info) if info.get_fullname() != p.fullname => {
                    pick_lan_ip(&info).and_then(|host| {
                        let (name, port) = (info.get_fullname().to_string(), info.get_port());
                        let heard = Heard { name, host, port };
                        let event = found(&*contacts, &mut p.seen, &heard);
                        remember(&mut p.heard, heard);
                        event
                    })
                }
                ServiceEvent::ServiceRemoved(_, fullname) => {
                    p.heard.retain(|h| h.name != fullname);
                    gone(&mut p.seen, &fullname)
                }
                _ => None,
            });
        }
        out
    }
}

fn found<'a>(
    contacts: impl IntoIterator<Item = &'a SessionPeer>,
    seen: &mut HashMap<SessionPeer, Seen>,
    Heard { name, host, port }: &Heard,
) -> Option<LanDiscoveryEvent> {
    let peer = owner_of_lan_name(name.split('.').next()?, contacts.into_iter())?.clone();
    if seen.get(&peer).is_some_and(|s| s.name == *name && s.host == *host && s.port == *port) {
        return None;
    }
    let now = Seen { name: name.clone(), host: host.clone(), port: *port };
    seen.insert(peer.clone(), now);
    Some(LanDiscoveryEvent::Discovered { peer, host: host.clone(), port: *port })
}

fn remember(heard: &mut Vec<Heard>, now: Heard) {
    heard.retain(|h| h.name != now.name);
    if heard.len() >= MAX_HEARD {
        heard.remove(0);
    }
    heard.push(now);
}

fn contacts_changed(
    before: &HashSet<SessionPeer>,
    now: &HashSet<SessionPeer>,
    heard: &[Heard],
    seen: &mut HashMap<SessionPeer, Seen>,
) -> Vec<LanDiscoveryEvent> {
    let left: Vec<SessionPeer> = seen.keys().filter(|p| !now.contains(*p)).cloned().collect();
    seen.retain(|p, _| now.contains(p));
    let new: Vec<&SessionPeer> = now.difference(before).collect();
    let mut out: Vec<_> =
        left.into_iter().map(|peer| LanDiscoveryEvent::Expired { peer }).collect();
    if !new.is_empty() {
        out.extend(heard.iter().filter_map(|h| found(new.iter().copied(), seen, h)));
    }
    out
}

/// Only the newest name counts: an older one runs out long after its contact came back.
fn gone(seen: &mut HashMap<SessionPeer, Seen>, fullname: &str) -> Option<LanDiscoveryEvent> {
    let peer = seen.iter().find(|(_, s)| s.name == fullname)?.0.clone();
    seen.remove(&peer);
    Some(LanDiscoveryEvent::Expired { peer })
}

fn pick_lan_ip(info: &ResolvedService) -> Option<String> {
    crate::p2p::network_transport::prefer_lan_dial_ipv4(info.get_addresses_v4().into_iter())
        .map(|v4| v4.to_string())
}

/// This device's addresses on local networks, sorted.
pub fn own_lan_addrs() -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => {
                crate::p2p::network_transport::prefer_lan_dial_ipv4([v4.ip])
            }
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Async bridge: forward mDNS events to a tokio channel, for as long as `discovery` exists.
pub fn spawn_event_forwarder(
    discovery: Weak<std::sync::Mutex<LanDiscovery>>,
    tx: mpsc::UnboundedSender<LanDiscoveryEvent>,
) {
    std::thread::Builder::new()
        .name("ghalbol_mdns".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(200));
                let Some(discovery) = discovery.upgrade() else { return };
                let events = discovery
                    .lock()
                    .ok()
                    .map(|mut d| d.drain_events())
                    .unwrap_or_default();
                for ev in events {
                    let _ = tx.send(ev);
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_lan_ip_uses_prefer_lan_dial_ipv4() {
        let lan: Ipv4Addr = "10.0.0.8".parse().unwrap();
        let picked = crate::p2p::network_transport::prefer_lan_dial_ipv4(
            [Ipv4Addr::LOCALHOST, "100.64.0.1".parse().unwrap(), lan].into_iter(),
        );
        assert_eq!(picked, Some(lan));
    }

    #[test]
    fn a_new_name_of_a_contact_replaces_the_old_one() {
        // Avoid ServiceDaemon — parallel tests can race the OS mDNS stack.
        let new_wire = || crate::create_keystore_v1("pw", None).unwrap().1.identity_wire();
        let contacts = vec![new_wire(), new_wire()];
        let announced = |wire: &str| {
            format!("{}.{CONNECT_MDNS_SERVICE}", new_lan_name(wire).unwrap())
        };
        let mut seen = HashMap::new();
        let find = |seen: &mut _, name: &str, port| {
            found(&contacts, seen, &Heard { name: name.into(), host: "10.0.0.8".into(), port })
        };
        let at = |port| {
            let (peer, host) = (contacts[1].clone(), "10.0.0.8".into());
            Some(LanDiscoveryEvent::Discovered { peer, host, port })
        };

        assert_eq!(find(&mut seen, &announced(&new_wire()), 1), None, "not a contact");
        let (old, new) = (announced(&contacts[1]), announced(&contacts[1]));
        assert_eq!(find(&mut seen, &old, 1), at(1));
        assert_eq!(find(&mut seen, &old, 1), None, "repeat");
        assert_eq!(find(&mut seen, &new, 2), at(2));
        assert_eq!(gone(&mut seen, &old), None);
        let peer = contacts[1].clone();
        assert_eq!(gone(&mut seen, &new), Some(LanDiscoveryEvent::Expired { peer }));
        assert_eq!(find(&mut seen, &new, 2), at(2), "found again");
    }

    #[test]
    fn a_contact_counts_from_the_moment_it_is_added_until_it_is_removed() {
        let new_wire = || crate::create_keystore_v1("pw", None).unwrap().1.identity_wire();
        let (friend, other) = (new_wire(), new_wire());
        let mut heard = Vec::new();
        for (wire, port) in [(&other, 1), (&friend, 2), (&friend, 3)] {
            let name = format!("{}.{CONNECT_MDNS_SERVICE}", new_lan_name(wire).unwrap());
            remember(&mut heard, Heard { name, host: "10.0.0.8".into(), port });
        }
        let set = |of: &[&String]| of.iter().map(|w| w.to_string()).collect::<HashSet<_>>();
        let (nobody, one, both) = (set(&[]), set(&[&friend]), set(&[&friend, &other]));
        let mut seen = HashMap::new();

        let events = contacts_changed(&nobody, &one, &heard, &mut seen);
        assert_eq!(events.len(), 2);
        assert_eq!((seen.len(), seen[&friend].port), (1, 3), "the newest name counts");
        assert_eq!(contacts_changed(&one, &one, &heard, &mut seen), []);
        assert_eq!(contacts_changed(&one, &both, &heard, &mut seen).len(), 1);
        assert_eq!((seen.len(), seen[&other].port), (2, 1));
        let left = LanDiscoveryEvent::Expired { peer: friend.clone() };
        assert_eq!(contacts_changed(&both, &set(&[&other]), &heard, &mut seen), [left]);
        assert_eq!(contacts_changed(&set(&[&other]), &both, &heard, &mut seen).len(), 2, "back");

        for n in 0..2 * MAX_HEARD {
            let (name, host) = (n.to_string(), "10.0.0.9".to_string());
            remember(&mut heard, Heard { name, host, port: 1 });
        }
        assert_eq!(heard.len(), MAX_HEARD);
    }
}
