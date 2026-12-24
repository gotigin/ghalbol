//! Tells a device which address and port its UDP packets come from.
//!
//! Behind a router or a mobile carrier a device sees only its private address. Before a direct
//! call it asks here from the call's own socket, on two ports, and from the two answers it also
//! learns whether the router uses a new port for every destination. Nothing is stored or logged.
//! An answer is shorter than its question, so this cannot be used to flood someone else.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

/// Question: magic, 16 random bytes, padding.
pub const REQUEST_LEN: usize = 48;
const REQUEST_MAGIC: &[u8; 8] = b"GBADDRQ1";
const REPLY_MAGIC: &[u8; 8] = b"GBADDRR1";
/// Answer: magic, the 16 random bytes, then port and IPv6(-mapped) address XORed with them, because
/// some routers rewrite addresses that they recognise inside packets.
pub const REPLY_LEN: usize = 8 + 16 + 2 + 16;

/// The answer to one packet, or `None` when it is not a question.
pub fn reply(packet: &[u8], from: SocketAddr) -> Option<[u8; REPLY_LEN]> {
    if packet.len() != REQUEST_LEN || !packet.starts_with(REQUEST_MAGIC) {
        return None;
    }
    let nonce = &packet[8..24];
    let ip = match from.ip() {
        IpAddr::V4(v4) => v4.to_ipv6_mapped(),
        IpAddr::V6(v6) => v6,
    };
    let mut out = [0u8; REPLY_LEN];
    out[..8].copy_from_slice(REPLY_MAGIC);
    out[8..24].copy_from_slice(nonce);
    out[24..26].copy_from_slice(&from.port().to_be_bytes());
    out[26..].copy_from_slice(&ip.octets());
    for (i, b) in out[24..].iter_mut().enumerate() {
        *b ^= nonce[i % nonce.len()];
    }
    Some(out)
}

/// One socket for IPv4 and IPv6; IPv4 only where the system has no IPv6.
fn bind(port: u16) -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let dual = || -> std::io::Result<std::net::UdpSocket> {
        let s = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
        s.set_only_v6(false)?;
        s.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
        Ok(s.into())
    };
    let socket = dual().or_else(|_| std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)))?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket)
}

/// Answer on each port. A port that cannot be opened is reported, and the server runs on: calls
/// then only lose this way of finding a direct path.
pub fn spawn(ports: &[u16]) -> Vec<JoinHandle<()>> {
    let mut tasks = Vec::new();
    for &port in ports {
        match bind(port) {
            Ok(socket) => {
                tracing::info!(port, "address service listening (udp)");
                tasks.push(tokio::spawn(serve(socket)));
            }
            Err(e) => tracing::warn!(port, error = %e, "address service: udp bind failed"),
        }
    }
    tasks
}

async fn serve(socket: UdpSocket) {
    let mut buf = [0u8; REQUEST_LEN + 1];
    loop {
        match socket.recv_from(&mut buf).await {
            Ok((n, from)) => {
                if let Some(out) = reply(&buf[..n], from) {
                    // Never wait for one client; a lost answer is asked for again.
                    let _ = socket.try_send_to(&out, from);
                }
            }
            // An earlier answer bounced back.
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(1)).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(nonce: u8) -> [u8; REQUEST_LEN] {
        let mut q = [0u8; REQUEST_LEN];
        q[..8].copy_from_slice(REQUEST_MAGIC);
        q[8..24].fill(nonce);
        q
    }

    /// The same bytes are checked in `ghalbol_core::call_addr`.
    #[test]
    fn reply_carries_the_senders_address() {
        let out = reply(&question(0xff), "203.0.113.7:4660".parse().unwrap()).unwrap();
        assert_eq!(&out[..8], b"GBADDRR1");
        assert_eq!(&out[8..24], &[0xff; 16]);
        assert_eq!(&out[24..26], &[!0x12, !0x34]);
        assert_eq!(&out[36..], &[0, 0, !203, !0, !113, !7]);
    }

    #[test]
    fn other_packets_get_no_answer() {
        let from = "203.0.113.7:4660".parse().unwrap();
        assert!(reply(b"", from).is_none());
        assert!(reply(&question(1)[..REQUEST_LEN - 1], from).is_none());
        assert!(reply(&[0u8; REQUEST_LEN], from).is_none());
        assert!(REPLY_LEN < REQUEST_LEN);
    }

    #[tokio::test]
    async fn answers_over_the_network() {
        let server = bind(0).unwrap();
        let port = server.local_addr().unwrap().port();
        let task = tokio::spawn(serve(server));
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client.send_to(&question(0), ("127.0.0.1", port)).await.unwrap();
        let mut buf = [0u8; 64];
        let n = client.recv(&mut buf).await.unwrap();
        let port_back = u16::from_be_bytes([buf[24], buf[25]]);
        assert_eq!((n, port_back), (REPLY_LEN, client.local_addr().unwrap().port()));
        task.abort();
    }
}
