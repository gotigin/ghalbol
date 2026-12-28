//! A Tor that already runs on this device: Orbot, Tor Browser or a system service.
//!
//! It is ready at once, and people in strict networks have set it up with entrances that work there.

use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::p2p::native_log;

const PORTS: [u16; 2] = [9050, 9150];
/// It may listen and yet have no way out itself.
const WAIT: Duration = Duration::from_secs(10);
const REST: Duration = Duration::from_secs(10 * 60);

static USELESS: Mutex<Option<Instant>> = Mutex::new(None);

/// Its door, if it leads to `host:port`. Blocking.
pub(super) fn door(host: &str, port: u16) -> Option<SocketAddr> {
    let mut useless = USELESS.lock().unwrap_or_else(|e| e.into_inner());
    if useless.is_some_and(|at| at.elapsed() < REST) {
        return None;
    }
    let listening: Vec<SocketAddr> = PORTS
        .iter()
        .map(|port| SocketAddr::from(([127, 0, 0, 1], *port)))
        .filter(|addr| std::net::TcpStream::connect_timeout(addr, Duration::from_millis(400)).is_ok())
        .collect();
    let found = listening.iter().copied().find(|addr| leads_to(*addr, host, port));
    if found.is_none() && !listening.is_empty() {
        native_log::info("reachability", "the Tor on this device does not lead to our server");
        *useless = Some(Instant::now());
    }
    found
}

fn leads_to(door: SocketAddr, host: &str, port: u16) -> bool {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return false;
    };
    runtime.block_on(async {
        let there = tokio_socks::tcp::socks5::Socks5Stream::connect(door, (host, port));
        matches!(tokio::time::timeout(WAIT, there).await, Ok(Ok(_)))
    })
}
