//! mDNS LAN discovery via `mdns-sd` (`_ghalbol._tcp.local`).

use std::collections::HashMap;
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

/// While this exists, the device announces itself and searches, which others there can see.
struct Presence {
    daemon: ServiceDaemon,
    fullname: String,
    events: Receiver<ServiceEvent>,
    seen: HashMap<SessionPeer, Seen>,
}

pub struct LanDiscovery {
    contacts: Vec<SessionPeer>,
    presence: Option<Presence>,
}

impl LanDiscovery {
    /// Silent until [`Self::appear`].
    pub fn new() -> Self {
        Self { contacts: Vec::new(), presence: None }
    }

    pub fn register_contact(&mut self, identity_wire: &str) -> Result<(), String> {
        let wire = crate::public_key_util::normalize_contact_identity_wire(identity_wire)?;
        if !self.contacts.contains(&wire) {
            self.contacts.push(wire);
        }
        Ok(())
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
                self.presence = Some(Presence { daemon, fullname, events, seen: HashMap::new() });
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
                        found(contacts, &mut p.seen, info.get_fullname(), host, info.get_port())
                    })
                }
                ServiceEvent::ServiceRemoved(_, fullname) => gone(&mut p.seen, &fullname),
                _ => None,
            });
        }
        out
    }
}

fn found(
    contacts: &[SessionPeer],
    seen: &mut HashMap<SessionPeer, Seen>,
    fullname: &str,
    host: String,
    port: u16,
) -> Option<LanDiscoveryEvent> {
    let peer = owner_of_lan_name(fullname.split('.').next()?, contacts.iter())?.clone();
    if seen.get(&peer).is_some_and(|s| s.name == fullname && s.host == host && s.port == port) {
        return None;
    }
    let now = Seen { name: fullname.to_string(), host: host.clone(), port };
    seen.insert(peer.clone(), now);
    Some(LanDiscoveryEvent::Discovered { peer, host, port })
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
            found(&contacts, seen, name, "10.0.0.8".into(), port)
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
}
