//! The servers that carry calls, when there is more than one (`ghalbol_coord/src/relays.rs`).
//!
//! Every device measures how far away they are, with the question of [`crate::call_addr`]. Coord
//! hears it only on a bridge to a person who may see our address, and forgets it at once
//! ([`near`]). When both sides have said it, coord may send them to a server that is nearer.

use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::DecryptedIdentity;
use crate::coord::CoordHttpClient;
use crate::p2p::native_log;
use crate::public_key_util::normalize_contact_identity_wire;

const LOOK_EVERY: Duration = Duration::from_secs(5);
const MEASURED_FOR: Duration = Duration::from_secs(6 * 3600);
/// A new network needs a moment until it carries anything.
const NETWORK_SETTLES: Duration = Duration::from_secs(3);
const TRY_AGAIN: Duration = Duration::from_secs(300);
/// A server that this network does not let through, although it can be measured.
const AVOIDED_FOR: Duration = Duration::from_secs(6 * 3600);
/// The first question also wakes the phone's radio, so the shortest answer counts.
const QUESTIONS: usize = 4;
const ANSWER_WAIT: Duration = Duration::from_millis(800);
const MAX_SERVERS: usize = 16;

#[derive(Default)]
struct State {
    looked: Option<Instant>,
    not_before: Option<Instant>,
    busy: bool,
    /// Round trip in milliseconds by server name, coord first.
    measured: Option<(Vec<(String, u16)>, Instant)>,
    avoided: HashMap<String, Instant>,
    /// Counts networks, so that a measurement on the one before is not kept.
    network: u64,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: std::sync::LazyLock<Mutex<State>> = std::sync::LazyLock::new(Mutex::default);
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the server of the bridge to each person wants at most as video.
static LIMITS: std::sync::LazyLock<Mutex<HashMap<String, u32>>> = std::sync::LazyLock::new(Mutex::default);

fn limits() -> MutexGuard<'static, HashMap<String, u32>> {
    LIMITS.lock().unwrap_or_else(|e| e.into_inner())
}

fn key_of(peer: &str) -> String {
    normalize_contact_identity_wire(peer).unwrap_or_else(|_| peer.to_string())
}

/// The session with `peer` goes over this bridge now, or over none.
pub fn note_limit(peer: &str, video_kbps: Option<u32>) {
    match video_kbps {
        Some(kbps) => limits().insert(key_of(peer), kbps),
        None => limits().remove(&key_of(peer)),
    };
}

/// The server between us and `peer` saves traffic: no large files.
pub fn is_limited(peer: &str) -> bool {
    limits().contains_key(&key_of(peer))
}

/// The most that this call may send as video while it goes through a server that saves traffic.
/// 0: only voice, and that with few bytes.
pub fn video_limit_bps(call_id: &str) -> Option<u32> {
    let peer = crate::p2p::call_active::peer_of(call_id)?;
    let kbps = *limits().get(&key_of(&peer))?;
    (!crate::call_direct::is_direct(call_id)).then(|| kbps.saturating_mul(1000))
}

/// The part of a URL that names the server.
fn server_of(url: &str) -> &str {
    let rest = url.trim().split_once("://").map_or(url.trim(), |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

pub fn same_server(a: &str, b: &str) -> bool {
    server_of(a).eq_ignore_ascii_case(server_of(b))
}

/// A bridge on this server could not be opened: not there any more from this network.
pub fn note_failed(url: &str) {
    state().avoided.insert(name_of(url), Instant::now());
}

pub fn network_changed() {
    let mut g = state();
    g.network += 1;
    g.measured = None;
    g.avoided.clear();
    g.not_before = Some(Instant::now() + NETWORK_SETTLES);
}

/// How far away the servers are, as coord reads it. `None` when there is no choice.
pub fn near() -> Option<String> {
    // Where our server is blocked, the others are too, and through Tor nothing goes to them.
    if crate::coord_runtime::way_to_coord() != crate::reachability::Way::Direct {
        return None;
    }
    let mut g = state();
    g.avoided.retain(|_, at| at.elapsed() < AVOIDED_FOR);
    let known: Vec<String> = g
        .measured
        .iter()
        .flat_map(|(all, _)| all)
        .filter(|(name, _)| !g.avoided.contains_key(name))
        .map(|(name, ms)| format!("{name}~{ms}"))
        .collect();
    (known.len() > 1).then(|| known.join(","))
}

/// Called again and again while the app runs. Does its work on a thread of its own.
pub fn tick(identity: &DecryptedIdentity) {
    let now = Instant::now();
    {
        let mut g = state();
        if g.busy
            || g.looked.is_some_and(|at| now < at + LOOK_EVERY)
            || g.not_before.is_some_and(|at| now < at)
        {
            return;
        }
        g.looked = Some(now);
    }
    let Ok(client) = crate::connect::bridge_ws::bridge_coord_client() else {
        return;
    };
    // Signing in is left to others: this alone is no reason to go online.
    if !client.is_signed_in(identity) {
        return;
    }
    let network = {
        let mut g = state();
        if g.measured.as_ref().is_some_and(|(_, at)| at.elapsed() < MEASURED_FOR)
            || crate::coord_runtime::way_to_coord() != crate::reachability::Way::Direct
        {
            return;
        }
        g.busy = true;
        g.network
    };
    let identity = identity.clone();
    std::thread::spawn(move || {
        let done = measure_all(&client, &identity);
        let mut g = state();
        g.busy = false;
        match done {
            Ok(measured) if g.network == network => {
                g.measured = Some((measured, Instant::now()));
            }
            Ok(_) => {}
            Err(e) => {
                g.not_before = Some(Instant::now() + TRY_AGAIN);
                native_log::debug("bridge", format!("call servers: {e}"));
            }
        }
    });
}

fn measure_all(
    client: &CoordHttpClient,
    identity: &DecryptedIdentity,
) -> Result<Vec<(String, u16)>, String> {
    let servers = client.relays(identity)?.into_iter().take(MAX_SERVERS).filter(|(url, _)| {
        crate::endpoint_guard::check_call_server(url, client.base_url())
            .inspect_err(|e| native_log::warn("bridge", format!("call server ignored: {e}")))
            .is_ok()
    });
    let asked: Vec<_> =
        servers.map(|(url, port)| std::thread::spawn(move || Some((name_of(&url), measure(&url, port)?)))).collect();
    let measured: Vec<_> = asked.into_iter().filter_map(|a| a.join().ok()?).collect();
    if !measured.is_empty() {
        native_log::info("bridge", format!("call servers measured (ms): {measured:?}"));
    }
    Ok(measured)
}

fn name_of(url: &str) -> String {
    server_of(url).to_ascii_lowercase()
}

fn measure(url: &str, udp_port: u16) -> Option<u16> {
    let (host, port) = crate::coord_dial::parse_coord_authority(url).ok()?;
    let ip = crate::coord_dial::server_addrs(&host, port).first()?.ip();
    round_trip(SocketAddr::new(ip, udp_port))
}

fn round_trip(server: SocketAddr) -> Option<u16> {
    let any: SocketAddr = if server.is_ipv4() {
        ([0, 0, 0, 0], 0).into()
    } else {
        ([0u16; 8], 0).into()
    };
    let socket = UdpSocket::bind(any).ok()?;
    socket.connect(server).ok()?;
    let mut best: Option<Duration> = None;
    let mut buf = [0u8; 256];
    for _ in 0..QUESTIONS {
        let question = crate::call_addr::question();
        let asked = Instant::now();
        if socket.send(&question).is_err() {
            continue;
        }
        while let Some(left) = ANSWER_WAIT.checked_sub(asked.elapsed()).filter(|d| !d.is_zero()) {
            socket.set_read_timeout(Some(left)).ok()?;
            // Errors are timeouts, or earlier packets bouncing back.
            let Ok(n) = socket.recv(&mut buf) else { continue };
            // An answer to an earlier question says nothing about this one.
            if crate::call_addr::parse(&buf[..n], &question).is_some() {
                let took = asked.elapsed();
                best = Some(best.map_or(took, |b| b.min(took)));
                break;
            }
        }
    }
    best.map(|b| b.as_millis().min(5_000) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_are_told_apart_by_name_and_port() {
        let coord = "https://coord.ghalbol.com";
        assert!(same_server("wss://coord.ghalbol.com/v1/bridge/connect", coord));
        assert!(!same_server("wss://relay-us.ghalbol.com/v1/bridge/connect", coord));
        assert!(!same_server("ws://127.0.0.1:2/v1/bridge/connect", "http://127.0.0.1:1"));
    }

    #[test]
    fn a_server_that_does_not_answer_has_no_distance() {
        let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
        assert_eq!(round_trip(silent.local_addr().unwrap()), None);
    }

    use std::sync::Arc;

    use crate::connect::bridge_client::bridge_request;
    use crate::connect::bridge_ws::{bridge_pending_item_from_json, connect_bridge_session};
    use crate::connect::peer_session::PeerSessionRegistry;
    use crate::connect::session::SessionState;
    use ghalbol_coord::{AppState, Place, Relays, ServerConfig};

    /// A call server on a port of its own.
    struct Server {
        url: String,
        app: Arc<AppState>,
        tasks: Vec<tokio::task::JoinHandle<()>>,
    }

    impl Server {
        async fn start(listener: tokio::net::TcpListener, config: ServerConfig) -> Self {
            let url = config.public_base_url.clone();
            let app = Arc::new(AppState::open_in_memory(config).unwrap());
            let mut tasks: Vec<_> = Relays::spawn_reports(Arc::clone(&app)).into_iter().collect();
            let routes = ghalbol_coord::app(Arc::clone(&app));
            tasks.push(tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() }));
            Self { url, app, tasks }
        }

        fn stop(&self) {
            self.tasks.iter().for_each(|t| t.abort());
        }
    }

    /// Coord, and another server that carries calls for it.
    async fn two_servers() -> (Server, Server) {
        let listen = || tokio::net::TcpListener::bind("127.0.0.1:0");
        let (main, other) = (listen().await.unwrap(), listen().await.unwrap());
        let url = |l: &tokio::net::TcpListener| format!("http://{}", l.local_addr().unwrap());
        let (main_url, other_url) = (url(&main), url(&other));
        let secret = Some("a secret of the two servers, long".to_string());
        let config = |own: &str| ServerConfig {
            public_base_url: own.into(),
            relay_secret: secret.clone(),
            ..ServerConfig::default()
        };
        let relays = vec![Place { url: other_url.clone(), udp_port: 3478 }];
        let main = Server::start(main, ServerConfig { relays, ..config(&main_url) }).await;
        let relay_of = Some(main_url.clone());
        let other = Server::start(other, ServerConfig { relay_of, ..config(&other_url) }).await;
        (main, other)
    }

    struct Person {
        id: DecryptedIdentity,
        registry: Arc<PeerSessionRegistry>,
        session: Arc<SessionState>,
    }

    impl Person {
        fn new() -> Self {
            let id = crate::create_keystore_v1("pw", None).unwrap().1;
            Self {
                registry: Arc::new(PeerSessionRegistry::new(id.identity_wire())),
                session: Arc::new(SessionState::new(id.clone(), &[], None).unwrap()),
                id,
            }
        }

        /// Runs a question to coord as this person.
        async fn ask<R: Send + 'static>(
            &self,
            coord: &Server,
            f: impl FnOnce(&CoordHttpClient, &DecryptedIdentity) -> R + Send + 'static,
        ) -> R {
            let (url, id) = (coord.url.clone(), self.id.clone());
            let ask = move || f(&CoordHttpClient::new(&url, false).unwrap(), &id);
            tokio::task::spawn_blocking(ask).await.unwrap()
        }

        async fn calls(&self, coord: &Server, peer: &Person) -> crate::connect::bridge_client::BridgeRequestResult {
            let peer = peer.id.identity_wire();
            self.ask(coord, move |c, id| bridge_request(c, id, &peer, "call-1")).await.unwrap()
        }

        async fn offers(&self, coord: &Server) -> Vec<serde_json::Value> {
            let v = self.ask(coord, |c, id| c.bridge_pending(id)).await.unwrap();
            v["pending"].as_array().unwrap().clone()
        }

        /// The offer of the peer, ready to be taken.
        async fn offered(&self, coord: &Server) -> crate::connect::bridge_client::BridgeRequestResult {
            let offers = self.offers(coord).await;
            assert_eq!(offers.len(), 1);
            let offer = bridge_pending_item_from_json(&offers[0], &coord.url).unwrap();
            let (bridge_id, token, meeting) = (offer.bridge_id, offer.token, offer.meeting);
            crate::connect::bridge_client::BridgeRequestResult { bridge_id, token, meeting }
        }

        async fn connect(
            &self,
            peer: &Person,
            bridge: crate::connect::bridge_client::BridgeRequestResult,
            caller: bool,
            near: Option<&str>,
        ) -> Result<(), String> {
            let events = std::sync::mpsc::channel().0;
            let (registry, session) = (Arc::clone(&self.registry), Arc::clone(&self.session));
            let (peer, near) = (peer.id.identity_wire(), near.map(str::to_string));
            connect_bridge_session(registry, session, self.id.clone(), events, peer, bridge, caller, near).await
        }
    }

    /// Both connect, each saying `near` or not. Returns how it went for each.
    async fn meet(
        coord: &Server,
        (a, a_near): (&Person, Option<&str>),
        (b, b_near): (&Person, Option<&str>),
    ) -> (Result<(), String>, Result<(), String>) {
        let bridge = a.calls(coord, b).await;
        let offer = b.offered(coord).await;
        tokio::join!(a.connect(b, bridge, true, a_near), b.connect(a, offer, false, b_near))
    }

    async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
        for _ in 0..100 {
            if done().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never: {what}");
    }

    async fn carried(server: &Server) -> usize {
        server.app.bridge.carried_count().await
    }

    fn end(a: &Person, b: &Person) {
        a.registry.remove_session(&b.id.identity_wire());
        b.registry.remove_session(&a.id.identity_wire());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_people_go_to_the_nearer_server_only_when_both_agree() {
        let (main, other) = two_servers().await;
        let (a, b) = (Person::new(), Person::new());
        let listed = a.ask(&main, |c, id| c.relays(id)).await.unwrap();
        assert_eq!(listed, [(main.url.clone(), 3478), (other.url.clone(), 3478)]);
        let near = |coord: u16, relay: u16| {
            Some(format!("{}~{coord},{}~{relay}", name_of(&main.url), name_of(&other.url)))
        };
        let (near_other, near_main) = (near(150, 5), near(5, 150));
        // Its first report may still be on its way.
        until("another server", async || a.calls(&main, &b).await.meeting.others).await;

        // One of the two says nothing, or coord is nearer: they stay, and the answer to the request
        // looks the same in every case.
        for (x, y) in [(&None, &None), (&near_other, &None), (&None, &near_other), (&near_main, &near_main)] {
            let done = meet(&main, (&a, x.as_deref()), (&b, y.as_deref())).await;
            assert_eq!(done, (Ok(()), Ok(())), "{x:?} {y:?}");
            assert_eq!((carried(&main).await, carried(&other).await), (1, 0), "{x:?} {y:?}");
            end(&a, &b);
            until("ended", async || carried(&main).await == 0).await;
        }

        let started = Instant::now();
        let done = meet(&main, (&a, near_other.as_deref()), (&b, near_other.as_deref())).await;
        assert_eq!(done, (Ok(()), Ok(())));
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        assert_eq!((carried(&main).await, carried(&other).await), (0, 1));
        assert!(b.offers(&main).await.is_empty());
        main.stop();
        other.stop();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_goes_through_coord_when_the_other_server_is_gone() {
        let (main, other) = two_servers().await;
        let (a, b) = (Person::new(), Person::new());
        let near = format!("{}~150,{}~5", name_of(&main.url), name_of(&other.url));
        until("another server", async || a.calls(&main, &b).await.meeting.others).await;
        other.stop();
        tokio::time::sleep(Duration::from_millis(200)).await;

        let started = Instant::now();
        let done = meet(&main, (&a, Some(&near)), (&b, Some(&near))).await;
        let not_there = || Err(crate::connect::bridge_ws::NOT_THERE.to_string());
        assert_eq!(done, (not_there(), not_there()));
        assert!(started.elapsed() < Duration::from_secs(6));
        // The next one stays.
        assert_eq!(meet(&main, (&a, None), (&b, Some(&near))).await, (Ok(()), Ok(())));
        main.stop();
    }

    /// Only one of the two gets through to the other server. The other one is still waiting there
    /// when the peer already asks again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_goes_through_coord_when_only_one_reaches_the_other_server() {
        use futures_util::StreamExt;
        let (main, other) = two_servers().await;
        let (a, b) = (Person::new(), Person::new());
        let near = format!("{}~150,{}~5", name_of(&main.url), name_of(&other.url));
        until("another server", async || a.calls(&main, &b).await.meeting.others).await;
        let bridge = a.calls(&main, &b).await;
        let offer = b.offered(&main).await;
        // B hears where to go, but does not get there.
        let url = format!("{}?bridge_id={}&token={}&near={near}", offer.meeting.connect_url, offer.bridge_id, offer.token);
        let lost = async {
            let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
            ws.next().await.unwrap().unwrap().into_text().unwrap().contains("there")
        };
        let started = Instant::now();
        let (x, sent) = tokio::join!(a.connect(&b, bridge, true, Some(&near)), lost);
        assert!(sent);
        assert_eq!(x, Err(crate::connect::bridge_ws::NOT_THERE.to_string()));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(meet(&main, (&a, None), (&b, Some(&near))).await, (Ok(()), Ok(())));
        main.stop();
        other.stop();
    }

    #[test]
    fn a_limit_belongs_to_one_person() {
        let wire = || crate::create_keystore_v1("pw", None).unwrap().1.identity_wire();
        let (a, b) = (wire(), wire());
        note_limit(&a, Some(0));
        assert!(is_limited(&a) && !is_limited(&b));
        note_limit(&b, None);
        assert!(is_limited(&a));
        note_limit(&a, None);
        assert!(!is_limited(&a));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn calls_still_connect_when_the_allowance_is_used_up() {
        const GB: u64 = 1_000_000_000;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let public_base_url = format!("http://{}", listener.local_addr().unwrap());
        let config = ServerConfig { public_base_url, month_bytes: GB, ..ServerConfig::default() };
        let main = Server::start(listener, config).await;
        let (a, b) = (Person::new(), Person::new());
        let meeting = a.calls(&main, &b).await.meeting;
        assert_eq!((meeting.video_kbps, meeting.relay_udp_port), (None, Some(3478)));

        let traffic = main.app.bridge.traffic();
        let io = |sent| ghalbol_coord::Io { received: sent, sent };
        traffic.note(io(0), "boot", 0);
        assert_eq!(traffic.note(io(GB), "boot", 60), ghalbol_coord::Level::Last);
        let bridge = a.calls(&main, &b).await;
        assert_eq!((bridge.meeting.video_kbps, bridge.meeting.relay_udp_port), (Some(0), None));
        let started = Instant::now();
        assert_eq!(meet(&main, (&a, None), (&b, None)).await, (Ok(()), Ok(())));
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        assert!(is_limited(&b.id.identity_wire()));
        main.stop();
    }
}
