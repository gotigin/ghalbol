//! Finds the public IPv4 address of a call's UDP socket, by asking the coord server's address
//! service (`ghalbol_coord/src/addr.rs`) from that same socket.
//!
//! Most home routers and mobile carriers share one IPv4 address between many devices. Some keep
//! one public port per socket; others use a new port for every destination, usually the next one
//! up. Two questions to two ports of the server show which kind this is, and the peer then also
//! tries the ports that come next.

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;

pub const PORTS: [u16; 2] = [3478, 3479];
const REQUEST_LEN: usize = 48;
const REQUEST_MAGIC: &[u8; 8] = b"GBADDRQ1";
const REPLY_MAGIC: &[u8; 8] = b"GBADDRR1";
const REPLY_LEN: usize = 8 + 16 + 2 + 16;
const TRIES: u32 = 3;
const WAIT: Duration = Duration::from_millis(500);
/// How many next ports the peer tries.
const PREDICTED: u16 = 16;
/// The same where the port seemed to stay: the two answers can agree by chance.
const PREDICTED_STEADY: u16 = 2;
/// Larger differences are not a pattern to follow.
const MAX_STEP: i32 = 8;

/// The public side of our socket, as the server saw it last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mapped {
    pub addr: SocketAddr,
    /// Port difference from one destination to the next. 0: the port stays.
    pub step: i32,
}

impl Mapped {
    /// Addresses at which this socket can be expected, likeliest first.
    pub fn candidates(&self) -> Vec<SocketAddr> {
        let at = |n: i32| {
            u16::try_from(i32::from(self.addr.port()) + n)
                .ok()
                .filter(|p| *p != 0)
                .map(|p| SocketAddr::new(self.addr.ip(), p))
        };
        if self.step == 0 {
            (0..=i32::from(PREDICTED_STEADY)).filter_map(at).collect()
        } else {
            let step = self.step.clamp(-MAX_STEP, MAX_STEP);
            (1..=i32::from(PREDICTED)).filter_map(|i| at(i * step)).collect()
        }
    }
}

pub(crate) fn question() -> [u8; REQUEST_LEN] {
    let mut q = [0u8; REQUEST_LEN];
    q[..8].copy_from_slice(REQUEST_MAGIC);
    OsRng.fill_bytes(&mut q[8..24]);
    q
}

pub(crate) fn parse(reply: &[u8], question: &[u8]) -> Option<SocketAddr> {
    if reply.len() != REPLY_LEN || !reply.starts_with(REPLY_MAGIC) || reply[8..24] != question[8..24]
    {
        return None;
    }
    let mut plain = [0u8; 18];
    for (i, b) in plain.iter_mut().enumerate() {
        *b = reply[24 + i] ^ question[8 + i % 16];
    }
    let port = u16::from_be_bytes([plain[0], plain[1]]);
    let ip: [u8; 16] = plain[2..].try_into().ok()?;
    Some(SocketAddr::new(Ipv6Addr::from(ip).to_canonical(), port))
}

/// Ask the servers' two ports, in order and at once: the order in which the router sees them
/// gives the direction of its port numbers. `None` when there is no answer in time.
pub async fn find(socket: &UdpSocket, servers: [SocketAddr; 2]) -> Option<Mapped> {
    let servers = servers.map(|a| sendable(socket, a));
    let questions = [question(), question()];
    let mut seen: [Option<SocketAddr>; 2] = [None; 2];
    let mut buf = [0u8; 256];
    for _ in 0..TRIES {
        for i in 0..2 {
            if seen[i].is_none() {
                let _ = socket.send_to(&questions[i], servers[i]).await;
            }
        }
        let until = tokio::time::Instant::now() + WAIT;
        while let Ok(got) = tokio::time::timeout_at(until, socket.recv_from(&mut buf)).await {
            // Errors are earlier packets bouncing back.
            let Ok((n, _)) = got else { continue };
            for i in 0..2 {
                if let Some(addr) = parse(&buf[..n], &questions[i]) {
                    seen[i] = Some(addr);
                }
            }
            if let [Some(a), Some(b)] = seen {
                return Some(Mapped {
                    addr: b,
                    step: i32::from(b.port()) - i32::from(a.port()),
                });
            }
        }
    }
    // One port may be blocked on the way.
    seen.into_iter().flatten().next_back().map(|addr| Mapped { addr, step: 0 })
}

/// The IPv6 prefix under which a network without IPv4 lets its devices reach IPv4 addresses (NAT64,
/// common on mobile networks). Found as in RFC 7050: the name `ipv4only.arpa` has only IPv4
/// addresses, so an IPv6 answer comes from the network's translator. Only 96-bit prefixes are
/// used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nat64([u8; 12]);

impl Nat64 {
    pub async fn find() -> Option<Self> {
        let lookup = tokio::net::lookup_host(("ipv4only.arpa", 0));
        tokio::time::timeout(Duration::from_secs(2), lookup)
            .await
            .ok()?
            .ok()?
            .find_map(|a| Self::from_answer(a.ip()))
    }

    fn from_answer(ip: IpAddr) -> Option<Self> {
        let IpAddr::V6(v6) = ip else { return None };
        let all = v6.octets();
        let prefix: [u8; 12] = all[..12].try_into().ok()?;
        let v4 = &all[12..];
        (v6.to_ipv4_mapped().is_none() && matches!(v4, [192, 0, 0, 170 | 171])).then_some(Self(prefix))
    }

    /// The address to use for an IPv4 one. IPv6 addresses stay as they are.
    pub fn reach(&self, addr: SocketAddr) -> SocketAddr {
        let v4 = match addr.ip().to_canonical() {
            IpAddr::V4(v4) => v4,
            IpAddr::V6(_) => return addr,
        };
        let mut ip = [0u8; 16];
        ip[..12].copy_from_slice(&self.0);
        ip[12..].copy_from_slice(&v4.octets());
        SocketAddr::new(Ipv6Addr::from(ip).into(), addr.port())
    }
}

/// `to` as `socket` can send to it. IPv4 addresses are kept in their IPv6 form, but where the system
/// has no IPv6 the socket is an IPv4 one and refuses that form.
pub fn sendable(socket: &UdpSocket, to: SocketAddr) -> SocketAddr {
    match socket.local_addr() {
        Ok(own) if own.is_ipv4() => SocketAddr::new(to.ip().to_canonical(), to.port()),
        _ => to,
    }
}

/// The address service of the configured coord server, over IPv4, in its IPv6 form ([`sendable`]).
pub async fn servers() -> Option<[SocketAddr; 2]> {
    let base = crate::coord_runtime::coord_base_urls().into_iter().next()?;
    let host = reqwest::Url::parse(&base).ok()?.host_str()?.to_string();
    if let crate::reachability::Way::Unnamed(server) = crate::reachability::way(&host) {
        // The name lookup may be what is blocked.
        let IpAddr::V4(v4) = server.ip() else { return None };
        return Some(PORTS.map(|p| SocketAddr::new(IpAddr::V6(v4.to_ipv6_mapped()), p)));
    }
    let lookup = tokio::task::spawn_blocking(move || crate::coord_dial::look_up(&host, PORTS[0]));
    let found = tokio::time::timeout(Duration::from_secs(2), lookup)
        .await
        .ok()?
        .ok()?
        .into_iter()
        .find_map(|a| match a.ip() {
            IpAddr::V4(v4) => Some(IpAddr::V6(v4.to_ipv6_mapped())),
            IpAddr::V6(_) => None,
        })?;
    Some(PORTS.map(|p| SocketAddr::new(found, p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same bytes are checked in `ghalbol_coord::addr`.
    #[test]
    fn reads_the_servers_answer() {
        let mut q = question();
        q[8..24].fill(0xff);
        let mut r = vec![0u8; REPLY_LEN];
        r[..8].copy_from_slice(REPLY_MAGIC);
        r[8..24].fill(0xff);
        r[24..].fill(0xff);
        r[24..26].copy_from_slice(&[!0x12, !0x34]);
        r[36..].copy_from_slice(&[0, 0, !203, !0, !113, !7]);
        assert_eq!(parse(&r, &q), Some("203.0.113.7:4660".parse().unwrap()));
        r[9] = 0;
        assert_eq!(parse(&r, &q), None);
        assert_eq!(parse(&r[..10], &q), None);
    }

    #[test]
    fn ipv4_is_reached_through_the_networks_translator() {
        let nat64 = Nat64::from_answer("64:ff9b::c000:aa".parse().unwrap()).unwrap();
        let v4: SocketAddr = "[::ffff:203.0.113.7]:500".parse().unwrap();
        assert_eq!(nat64.reach(v4), "[64:ff9b::cb00:7107]:500".parse().unwrap());
        let v6: SocketAddr = "[2001:db8::7]:500".parse().unwrap();
        assert_eq!(nat64.reach(v6), v6);
        assert_eq!(Nat64::from_answer("192.0.0.170".parse().unwrap()), None);
        assert_eq!(Nat64::from_answer("::ffff:192.0.0.170".parse().unwrap()), None);
        assert_eq!(Nat64::from_answer("2001:db8::1".parse().unwrap()), None);
    }

    #[test]
    fn next_ports_are_tried_where_the_router_changes_them() {
        let addr: SocketAddr = "203.0.113.7:65530".parse().unwrap();
        let steady = Mapped { addr, step: 0 }.candidates();
        assert_eq!(steady[0], addr);
        assert_eq!(steady.len(), 3);
        let up = Mapped { addr, step: 2 }.candidates();
        assert_eq!(up.iter().map(SocketAddr::port).collect::<Vec<_>>(), [65532, 65534]);
        let down = Mapped { addr, step: -1 }.candidates();
        assert_eq!((down.len(), down[0].port()), (16, 65529));
    }
}
