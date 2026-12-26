//! The servers that carry calls, when there is more than one (`ghalbol_coord/src/relays.rs`).
//!
//! Coord picks the server for each bridge: the one with the shortest way from one person to the
//! other. For that every device measures how far away the servers are, with the question of
//! [`crate::call_addr`], and tells coord. A device that has told nothing always gets coord itself.
//!
//! Coord forgets the distances when it restarts, and then every session is new. So they are told
//! again with each new session, and measured again on another network or after some hours.

use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::DecryptedIdentity;
use crate::coord::CoordHttpClient;
use crate::p2p::native_log;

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
    /// The session with which coord was told last.
    told: Option<String>,
    /// Round trip in milliseconds by server URL.
    measured: Option<(HashMap<String, u16>, Instant)>,
    avoided: HashMap<String, Instant>,
    /// Counts networks, so that a measurement on the one before is not kept.
    network: u64,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: std::sync::LazyLock<Mutex<State>> = std::sync::LazyLock::new(Mutex::default);
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the server of the latest bridge wants at most as video.
static VIDEO_KBPS: AtomicU32 = AtomicU32::new(NO_LIMIT);
const NO_LIMIT: u32 = u32::MAX;

pub fn note_video_limit(kbps: Option<u32>) {
    VIDEO_KBPS.store(kbps.unwrap_or(NO_LIMIT), Ordering::Relaxed);
}

/// The server saves traffic: at most this many bits per second for video that goes through it, and
/// no large files.
pub fn video_limit_bps() -> Option<u32> {
    match VIDEO_KBPS.load(Ordering::Relaxed) {
        NO_LIMIT => None,
        kbps => Some(kbps.saturating_mul(1000)),
    }
}

/// Our server has used up its allowance: a call that goes through it is voice only, with few bytes.
pub fn voice_only() -> bool {
    video_limit_bps() == Some(0)
}

/// The part of a URL that names the server.
fn server_of(url: &str) -> &str {
    let rest = url.trim().split_once("://").map_or(url.trim(), |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

pub fn same_server(a: &str, b: &str) -> bool {
    server_of(a).eq_ignore_ascii_case(server_of(b))
}

/// A bridge on this server could not be opened. Coord hears it at once, so the next one is
/// elsewhere.
pub fn note_failed(url: &str) {
    let mut g = state();
    g.avoided.insert(server_of(url).to_ascii_lowercase(), Instant::now());
    g.told = None;
    g.looked = None;
    g.not_before = None;
}

pub fn network_changed() {
    let mut g = state();
    g.network += 1;
    g.measured = None;
    g.told = None;
    g.avoided.clear();
    g.not_before = Some(Instant::now() + NETWORK_SETTLES);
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
    let Some(session) = client.session_token(identity) else {
        return;
    };
    let network = {
        let mut g = state();
        let old = g.measured.as_ref().is_some_and(|(_, at)| at.elapsed() > MEASURED_FOR);
        if !old && g.told.as_ref() == Some(&session) {
            return;
        }
        if old {
            g.measured = None;
        }
        g.busy = true;
        g.network
    };
    let identity = identity.clone();
    std::thread::spawn(move || {
        let done = tell(&client, &identity);
        let mut g = state();
        g.busy = false;
        match done {
            Ok(measured) if g.network == network => {
                g.measured = Some(measured);
                g.told = Some(session);
            }
            Ok(_) => {}
            Err(e) => {
                g.not_before = Some(Instant::now() + TRY_AGAIN);
                native_log::debug("bridge", format!("call servers: {e}"));
            }
        }
    });
}

/// Returns what was measured, now or before.
fn tell(
    client: &CoordHttpClient,
    identity: &DecryptedIdentity,
) -> Result<(HashMap<String, u16>, Instant), String> {
    let before = state().measured.clone();
    let servers: Vec<(String, u16)> = client
        .relays(identity)?
        .into_iter()
        .take(MAX_SERVERS)
        .filter(|(url, _)| {
            crate::endpoint_guard::check_call_server(url, client.base_url())
                .inspect_err(|e| native_log::warn("bridge", format!("call server ignored: {e}")))
                .is_ok()
        })
        .collect();
    if servers.is_empty() {
        return Ok((HashMap::new(), Instant::now()));
    }
    // While the way to coord hides our address, nothing goes to a server directly.
    let hidden = crate::reachability::active_socks().is_some();
    let known = before.filter(|(ms, _)| servers.iter().all(|(url, _)| ms.contains_key(url)));
    let measured = match known {
        Some(known) => known,
        None if hidden => (HashMap::new(), Instant::now()),
        None => (measure_all(&servers), Instant::now()),
    };
    let mut ms = measured.0.clone();
    {
        let mut g = state();
        g.avoided.retain(|_, at| at.elapsed() < AVOIDED_FOR);
        ms.retain(|url, _| !hidden && !g.avoided.contains_key(&server_of(url).to_ascii_lowercase()));
    }
    client.tell_distances(identity, &ms)?;
    native_log::info("bridge", format!("call servers measured (ms): {ms:?}"));
    Ok(measured)
}

fn measure_all(servers: &[(String, u16)]) -> HashMap<String, u16> {
    std::thread::scope(|s| {
        let asked: Vec<_> =
            servers.iter().map(|(url, port)| (url, s.spawn(|| measure(url, *port)))).collect();
        asked
            .into_iter()
            .filter_map(|(url, answer)| Some((url.clone(), answer.join().ok()??)))
            .collect()
    })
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

        async fn is_near(&self, coord: &Server, near: &Server, far: &Server) {
            let ms = HashMap::from([(near.url.clone(), 5), (far.url.clone(), 150)]);
            self.ask(coord, move |c, id| c.tell_distances(id, &ms)).await.unwrap();
        }

        async fn calls(&self, coord: &Server, peer: &Person) -> crate::connect::bridge_client::BridgeRequestResult {
            let peer = peer.id.identity_wire();
            self.ask(coord, move |c, id| bridge_request(c, id, &peer, "call-1", false)).await.unwrap()
        }

        async fn offers(&self, coord: &Server) -> Vec<serde_json::Value> {
            let v = self.ask(coord, |c, id| c.bridge_pending(id)).await.unwrap();
            v["pending"].as_array().unwrap().clone()
        }

        async fn connect(
            &self,
            peer: &Person,
            bridge: crate::connect::bridge_client::BridgeRequestResult,
            caller: bool,
        ) -> Result<(), String> {
            let events = std::sync::mpsc::channel().0;
            let (registry, session) = (Arc::clone(&self.registry), Arc::clone(&self.session));
            let peer = peer.id.identity_wire();
            connect_bridge_session(registry, session, self.id.clone(), events, peer, bridge, caller).await
        }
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_people_meet_on_the_server_that_is_near_to_both() {
        let (main, other) = two_servers().await;
        let (a, b) = (Person::new(), Person::new());
        let listed = a.ask(&main, |c, id| c.relays(id)).await.unwrap();
        assert_eq!(listed, [(main.url.clone(), 3478), (other.url.clone(), 3478)]);
        // Nobody has said where they are. The other server's first report may still be on its way.
        assert!(!a.calls(&main, &b).await.meeting.elsewhere);
        a.is_near(&main, &other, &main).await;
        assert!(!a.calls(&main, &b).await.meeting.elsewhere);
        b.is_near(&main, &other, &main).await;
        until("elsewhere", async || a.calls(&main, &b).await.meeting.elsewhere).await;

        let bridge = a.calls(&main, &b).await;
        assert!(same_server(&bridge.meeting.connect_url, &other.url));
        let offers = b.offers(&main).await;
        assert_eq!(offers.len(), 1);
        let offer = bridge_pending_item_from_json(&offers[0], &main.url).unwrap();
        assert!(offer.meeting.elsewhere);
        let taken = crate::connect::bridge_client::BridgeRequestResult {
            bridge_id: offer.bridge_id,
            token: offer.token,
            meeting: offer.meeting,
        };
        let again = taken.clone();
        let (x, y) = tokio::join!(a.connect(&b, bridge, true), b.connect(&a, taken, false));
        assert_eq!((x, y), (Ok(()), Ok(())));
        assert!(a.registry.writer_open(&b.id.identity_wire()));
        // Coord hears that they have met, and offers it no more.
        until("no offer", async || b.offers(&main).await.is_empty()).await;

        // When it has ended, its ticket opens no second one.
        a.registry.remove_session(&b.id.identity_wire());
        b.registry.remove_session(&a.id.identity_wire());
        let late = tokio::time::timeout(Duration::from_secs(3), b.connect(&a, again, true)).await;
        assert!(!matches!(late, Ok(Ok(()))));
        main.stop();
        other.stop();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_goes_through_coord_when_the_other_server_is_gone() {
        let (main, other) = two_servers().await;
        let (a, b) = (Person::new(), Person::new());
        a.is_near(&main, &other, &main).await;
        b.is_near(&main, &other, &main).await;
        until("elsewhere", async || a.calls(&main, &b).await.meeting.elsewhere).await;
        other.stop();
        tokio::time::sleep(Duration::from_millis(200)).await;

        let bridge = a.calls(&main, &b).await;
        assert!(bridge.meeting.elsewhere);
        let started = Instant::now();
        assert!(a.connect(&b, bridge, true).await.is_err());
        assert!(started.elapsed() < Duration::from_secs(6));
        let peer = b.id.identity_wire();
        let bridge = a.ask(&main, move |c, id| bridge_request(c, id, &peer, "call-1", true)).await.unwrap();
        assert!(!bridge.meeting.elsewhere);
        // The new offer takes the place of the old one.
        let offers = b.offers(&main).await;
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0]["bridge_id"], bridge.bridge_id);
        // From now on this device wants no server but coord.
        a.ask(&main, |c, id| c.tell_distances(id, &HashMap::new())).await.unwrap();
        assert!(!b.calls(&main, &a).await.meeting.elsewhere);
        main.stop();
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
        traffic.note(0, "boot", 0);
        assert_eq!(traffic.note(2 * GB, "boot", 60), ghalbol_coord::Level::Last);
        let bridge = a.calls(&main, &b).await;
        assert_eq!((bridge.meeting.video_kbps, bridge.meeting.relay_udp_port), (Some(0), None));
        let offer = bridge_pending_item_from_json(&b.offers(&main).await[0], &main.url).unwrap();
        let taken = crate::connect::bridge_client::BridgeRequestResult {
            bridge_id: offer.bridge_id,
            token: offer.token,
            meeting: offer.meeting,
        };
        let started = Instant::now();
        let (x, y) = tokio::join!(a.connect(&b, bridge, true), b.connect(&a, taken, false));
        assert_eq!((x, y), (Ok(()), Ok(())));
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        note_video_limit(None);
        main.stop();
    }
}
