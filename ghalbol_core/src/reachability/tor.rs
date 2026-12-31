//! Tor inside the app: Arti, the Tor Project's own library in Rust. No other program is needed.
//!
//! Starts only when one of our servers can be reached in no other way ([`super::other_way`]), and
//! ends some minutes after nobody needs it. While it runs, the app reaches it through a SOCKS door on
//! this device that asks for a password made up at the start, so that no other app can use it.
//!
//! Tor sees where a connection goes, never what it carries: inside is the same TLS to our servers as
//! always, and in it the messages stay encrypted for the recipient.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use arti_client::config::{BridgeConfigBuilder, TorClientConfigBuilder, pt::TransportConfigBuilder};
use arti_client::{ErrorKind, HasKind, TorClient, TorClientConfig};
use rand_core::{OsRng, RngCore};
use tor_rtcompat::tokio::TokioRustlsRuntime;
use tor_rtcompat::{CompoundRuntime, SleepProvider};

use super::entrances::{self, Disguise};
use super::{mode, probe, socks_door};
use crate::p2p::native_log;

type Tokio = TokioRustlsRuntime;
type Client = Arc<TorClient<CompoundRuntime<Tokio, Clock, Tokio, Tokio, Tokio, Tokio, Tokio>>>;

/// Without any progress for this long, the present entrance counts as blocked.
const NO_PROGRESS: Duration = Duration::from_secs(25);
/// The same while nothing at all has answered.
const NO_ANSWER: Duration = Duration::from_secs(12);
/// meek carries Tor's list, some megabytes, in small pieces: minutes, the first time.
const NO_PROGRESS_MEEK: Duration = Duration::from_secs(2 * 60);
/// One entrance may be slow, but not endless.
const LONGEST_START: Duration = Duration::from_secs(6 * 60);
/// To reach our server once Tor has its list.
const WAY_THROUGH: Duration = Duration::from_secs(25);
const WAY_THROUGH_MEEK: Duration = Duration::from_secs(2 * 60);
/// After a failed start, blocked networks are asked again at this distance, which doubles with
/// every further failure up to [`LONGEST_REST`]: each try costs up to some minutes of work.
const REST: Duration = Duration::from_secs(30);
const LONGEST_REST: Duration = Duration::from_secs(8 * 60);
/// Kept running this long after the last use.
const KEPT: Duration = Duration::from_secs(5 * 60);
/// After so many connections in a row without any answer from the far end of Tor, it is asked whether
/// it still leads anywhere: its entrance may be blocked by now, or belong to a network we have left.
const DOUBTFUL: u32 = 2;
const STILL_WORKS: Duration = Duration::from_secs(15);
const STILL_WORKS_MEEK: Duration = Duration::from_secs(40);
/// Our server itself did not answer so many times, asked from different places: it is down.
const DOWN: u32 = 2;
/// So many paths are tried for one connection when the last relay says that it did not get through.
const PATHS_AT_ONCE: u32 = 3;
const IS_DOWN: &str = "our server does not answer there either, so it is down";

/// Arti's limits for the first answer of an entrance, 5 and 10 seconds, can't be set. The one of
/// meek often takes 7 to 11 seconds (measured 2026-12-29), and every try after a limit begins anew.
const FIXED_LIMITS: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(10)];

/// The clock for Arti: with `slow`, [`FIXED_LIMITS`] last three times as long.
#[derive(Clone)]
struct Clock {
    of: Tokio,
    slow: bool,
}

impl Clock {
    fn limit(&self, usual: Duration) -> Duration {
        if self.slow && FIXED_LIMITS.contains(&usual) { usual * 3 } else { usual }
    }
}

impl SleepProvider for Clock {
    type SleepFuture = <Tokio as SleepProvider>::SleepFuture;

    fn sleep(&self, duration: Duration) -> Self::SleepFuture {
        self.of.sleep(self.limit(duration))
    }
}

#[derive(Default)]
enum State {
    #[default]
    Off,
    Starting,
    Ready(SocketAddr, Client, tokio::runtime::Handle),
    Failed(Instant, String),
}

static STATE: Mutex<State> = Mutex::new(State::Off);
/// Where a way was asked for, and when last.
static ASKED: Mutex<BTreeMap<(String, u16), Instant>> = Mutex::new(BTreeMap::new());
/// Starts in a row that failed on this network.
static FAILED_STARTS: AtomicU32 = AtomicU32::new(0);
/// Connections in a row that Tor left without an answer from the far end.
static UNANSWERED: AtomicU32 = AtomicU32::new(0);
/// The entrance in use, or the one of last time, is meek.
static BY_MEEK: AtomicBool = AtomicBool::new(false);
/// The device came to another network after Tor was ready: its connections are probably gone.
static MOVED: AtomicBool = AtomicBool::new(false);
/// User name and password of the door.
static KEY: LazyLock<(String, String)> = LazyLock::new(|| {
    let word = || format!("{:016x}{:016x}", OsRng.next_u64(), OsRng.next_u64());
    (word(), word())
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn asked() -> std::sync::MutexGuard<'static, BTreeMap<(String, u16), Instant>> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the door of `socks` asks for; `None` for another program's.
pub fn key_for(socks: SocketAddr) -> Option<(&'static str, &'static str)> {
    let ours = matches!(&*state(), State::Ready(door, ..) if *door == socks);
    ours.then(|| (KEY.0.as_str(), KEY.1.as_str()))
}

/// The door, once Tor is ready. Starts Tor if need be and does not wait for it: that can take a
/// minute. When it is ready, everything that waits for a connection is told to try again.
pub(super) fn door(host: &str, port: u16) -> Result<SocketAddr, String> {
    asked().insert((host.to_string(), port), Instant::now());
    let mut state = state();
    match &*state {
        State::Ready(door, ..) => return Ok(*door),
        State::Starting => return Err("Tor is starting".into()),
        State::Failed(at, e) if at.elapsed() < rest(FAILED_STARTS.load(Ordering::Relaxed)) => return Err(format!("Tor did not start: {e}")),
        State::Off | State::Failed(..) => {}
    }
    let dir = super::data_dir().ok_or("Tor: no folder yet")?.join("tor");
    std::thread::Builder::new()
        .name("ghalbol_tor".into())
        .spawn({
            let goal = (host.to_string(), port);
            move || {
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&dir, goal)));
                if ran.is_err() {
                    FAILED_STARTS.fetch_add(1, Ordering::Relaxed);
                    *self::state() = State::Failed(Instant::now(), "stopped by a fault".into());
                }
            }
        })
        .map_err(|e| format!("Tor: {e}"))?;
    *state = State::Starting;
    Err("Tor is starting".into())
}

fn rest(failed_starts: u32) -> Duration {
    (REST * 2u32.pow(failed_starts.saturating_sub(1).min(10))).min(LONGEST_REST)
}

/// Another network: what failed there may work here.
pub(super) fn network_changed() {
    FAILED_STARTS.store(0, Ordering::Relaxed);
    let mut state = state();
    match &*state {
        State::Failed(..) => *state = State::Off,
        State::Ready(..) => {
            MOVED.store(true, Ordering::Relaxed);
            UNANSWERED.store(DOUBTFUL, Ordering::Relaxed);
        }
        State::Off | State::Starting => {}
    }
}

/// Where the rest of the world finds `host`. Blocking.
pub(super) fn by_meek() -> bool {
    BY_MEEK.load(Ordering::Relaxed)
}

pub(super) fn look_up(host: &str) -> Vec<IpAddr> {
    let (client, runtime) = match &*state() {
        State::Ready(_, client, runtime) => (client.clone(), runtime.clone()),
        _ => return Vec::new(),
    };
    let host = host.to_string();
    let (tell, answer) = std::sync::mpsc::channel();
    runtime.spawn(async move {
        let _ = tell.send(client.resolve(&host).await.unwrap_or_default());
    });
    answer.recv_timeout(Duration::from_secs(30)).unwrap_or_default()
}

fn run(dir: &Path, goal: (String, u16)) {
    while run_once(dir, &goal) {}
}

/// Whether Tor worked and has to look for another entrance, because somebody still needs it.
fn run_once(dir: &Path, goal: &(String, u16)) -> bool {
    crate::rustls_init::ensure_rustls_crypto_provider();
    let began = Instant::now();
    let note = dir.join("entrance");
    let last_time = std::fs::read_to_string(&note).unwrap_or_default();
    let mut order = [None, Some(Disguise::WebTunnel), Some(Disguise::Meek)];
    order.sort_by_key(|entrance| name(*entrance) != last_time);
    let mut last = String::new();
    for entrance in order {
        native_log::info("reachability", format!("starting Tor, {}", name(entrance)));
        // One for each entrance: with its end everything of the attempt is gone, and Tor's files
        // are free for the next one, which goes on with what this one has learned.
        let runtime = match runtime() {
            Ok(runtime) => runtime,
            Err(e) => {
                last = e.to_string();
                break;
            }
        };
        let got = runtime.block_on(start(dir, entrance, goal));
        let (worked, mut lost) = (got.is_ok(), false);
        match got {
            Ok((client, door)) => {
                let secs = began.elapsed().as_secs();
                native_log::info("reachability", format!("Tor is ready, {}, after {secs} s", name(entrance)));
                let _ = std::fs::write(&note, name(entrance));
                UNANSWERED.store(0, Ordering::Relaxed);
                MOVED.store(false, Ordering::Relaxed);
                BY_MEEK.store(entrance == Some(Disguise::Meek), Ordering::Relaxed);
                FAILED_STARTS.store(0, Ordering::Relaxed);
                *state() = State::Ready(door, client.clone(), runtime.handle().clone());
                // Whoever waited need not find out once more that the other ways are blocked.
                for ((host, port), _) in std::mem::take(&mut *asked()) {
                    if mode::last_failure(&host).0.is_some() {
                        super::took(&host, port, mode::Way::Tor(door));
                        super::usual_way::look_at_once(host, port);
                    }
                }
                // Those that came here by the door of the entrance before.
                for (host, port, way) in mode::off_the_usual_way() {
                    if matches!(way, mode::Way::Tor(old) if old != door) {
                        mode::take(&host, port, mode::Way::Tor(door));
                    }
                }
                crate::background::doubt_connections();
                lost = runtime.block_on(until_unused_or_lost(&client, still_works(entrance)));
                // In another network the same entrance may well work, and perhaps nothing is blocked.
                if lost && MOVED.swap(false, Ordering::Relaxed) {
                    lost = mode::tor_in_use().is_some();
                } else if lost {
                    let _ = std::fs::remove_file(&note);
                }
                *state() = State::Starting;
            }
            Err(e) => {
                last = format!("{}: {e}", name(entrance));
                native_log::info("reachability", format!("Tor, {last}"));
                if e == IS_DOWN {
                    // Another entrance leads to the same place. The next look is not so soon.
                    FAILED_STARTS.fetch_max(2, Ordering::Relaxed);
                    mode::no_block_after_all();
                    break;
                }
            }
        }
        runtime.shutdown_timeout(Duration::from_secs(3));
        if lost {
            return true;
        }
        if worked {
            *state() = State::Off;
            return false;
        }
    }
    let failed = FAILED_STARTS.fetch_add(1, Ordering::Relaxed) + 1;
    let pause = rest(failed).as_secs();
    native_log::warn("reachability", format!("Tor did not start: {last}; next try after {pause} s"));
    *state() = State::Failed(Instant::now(), last);
    false
}

fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("ghalbol_tor").enable_all().build()
}

fn name(entrance: Option<Disguise>) -> &'static str {
    entrance.map_or("directly", Disguise::name)
}

fn still_works(entrance: Option<Disguise>) -> Duration {
    if entrance == Some(Disguise::Meek) { STILL_WORKS_MEEK } else { STILL_WORKS }
}

/// `true`: Tor is still needed, but its entrance no longer works: no neutral place answers through Tor,
/// while one answers without it. Then it is neither our server nor this network.
async fn until_unused_or_lost(client: &Client, patience: Duration) -> bool {
    let mut used = Instant::now();
    while used.elapsed() < KEPT {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if UNANSWERED.load(Ordering::Relaxed) >= DOUBTFUL {
            let moved = MOVED.load(Ordering::Relaxed);
            if leads_somewhere(client, if moved { patience / 2 } else { patience }).await {
                MOVED.store(false, Ordering::Relaxed);
                UNANSWERED.store(0, Ordering::Relaxed);
            } else if tokio::task::spawn_blocking(probe::general_internet_works).await.unwrap_or(false) {
                native_log::info("reachability", "Tor's entrance does not work any more");
                return true;
            } else if !moved {
                // This network does not work either.
                UNANSWERED.store(0, Ordering::Relaxed);
            }
        }
        if asked().values().any(|at| at.elapsed() < KEPT) || mode::tor_in_use().is_some() {
            used = Instant::now();
        }
    }
    native_log::info("reachability", "Tor is not needed any more");
    false
}

/// Through Tor some neutral place answers.
async fn leads_somewhere(client: &Client, patience: Duration) -> bool {
    // Not on the paths that have just failed.
    let fresh = client.isolated_client();
    let answers = async |place| match tokio::time::timeout(patience, fresh.connect((place, 443))).await {
        Ok(Ok(_)) => true,
        Ok(Err(e)) => answered(e.kind()),
        Err(_) => false,
    };
    let (one, two) = tokio::join!(answers(probe::NEUTRAL[0]), answers(probe::NEUTRAL[1]));
    one || two
}

/// Tor, once it has reached `goal` through `entrance`.
async fn start(
    dir: &Path,
    entrance: Option<Disguise>,
    goal: &(String, u16),
) -> Result<(Client, SocketAddr), String> {
    let tokio = Tokio::current().map_err(|e| e.to_string())?;
    let clock = Clock { of: tokio.clone(), slow: entrance == Some(Disguise::Meek) };
    let parts = || tokio.clone();
    let client = TorClient::with_runtime(CompoundRuntime::new(parts(), clock, parts(), parts(), parts(), parts(), parts()))
        .config(config(dir, entrance).await?)
        .create_unbootstrapped()
        .map_err(|e| e.to_string())?;
    let patience = if entrance == Some(Disguise::Meek) { NO_PROGRESS_MEEK } else { NO_PROGRESS };
    bootstrap(&client, patience).await?;
    // With a list from last time that is no proof yet: nothing may have been asked.
    let (silent, said) = (AtomicU32::new(0), AtomicU32::new(0));
    let proof = async {
        let (mut from, mut refused) = (client.clone(), 0);
        loop {
            match from.connect((goal.0.as_str(), goal.1)).await {
                Ok(_) => return true,
                Err(e) if server_silent(e.kind()) => {
                    said.fetch_add(u32::from(answered(e.kind())), Ordering::Relaxed);
                    if silent.fetch_add(1, Ordering::Relaxed) + 1 >= DOWN {
                        return false;
                    }
                    // The next question leaves Tor at another place.
                    from = client.isolated_client();
                }
                Err(e) if beyond_tor(e.kind()) => {
                    // Perhaps only this last relay does not get through. Tor itself works.
                    said.fetch_add(1, Ordering::Relaxed);
                    refused += 1;
                    if refused >= PATHS_AT_ONCE {
                        return true;
                    }
                    from = client.isolated_client();
                }
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    };
    let longest = if entrance == Some(Disguise::Meek) { WAY_THROUGH_MEEK } else { WAY_THROUGH };
    let reached = tokio::time::timeout(longest, proof).await;
    if reached != Ok(true) {
        // Is it our server or Tor itself that says nothing?
        let works = said.into_inner() > 0
            || silent.into_inner() > 0 && leads_somewhere(&client, still_works(entrance)).await;
        match reached {
            _ if !works => return Err("no way through".into()),
            Ok(_) => return Err(IS_DOWN.into()),
            Err(_) => {}
        }
    }
    let door = open_door(client.clone()).await.map_err(|e| e.to_string())?;
    Ok((client, door))
}

async fn bootstrap(client: &Client, patience: Duration) -> Result<(), String> {
    let began = Instant::now();
    let start = client.bootstrap();
    tokio::pin!(start);
    let (mut far, mut moved) = (client.bootstrap_status().as_frac(), Instant::now());
    loop {
        tokio::select! {
            done = &mut start => return done.map_err(|e| e.to_string()),
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
        let status = client.bootstrap_status();
        if status.as_frac() > far {
            (far, moved) = (status.as_frac(), Instant::now());
        }
        let patience = if far == 0.0 { NO_ANSWER } else { patience };
        if moved.elapsed() > patience || began.elapsed() > LONGEST_START {
            return Err(format!("connect stuck at {:.0} %: {status}", far * 100.0));
        }
    }
}

/// Tor seems to have done its part, and our server gave no answer.
fn server_silent(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::RemoteConnectionRefused
            | ErrorKind::RemoteNetworkFailed
            | ErrorKind::RemoteNetworkTimeout
            | ErrorKind::ExitTimeout
    )
}

/// The far end of Tor said something, if only that the place does not answer. The library also names
/// [`ErrorKind::RemoteNetworkTimeout`] when nothing at all came back.
fn answered(kind: ErrorKind) -> bool {
    beyond_tor(kind) && kind != ErrorKind::RemoteNetworkTimeout
}

/// Tor did its part, the other end did not answer as hoped.
fn beyond_tor(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::RemoteConnectionRefused
            | ErrorKind::RemoteNetworkFailed
            | ErrorKind::RemoteNetworkTimeout
            | ErrorKind::RemoteHostNotFound
            | ErrorKind::RemoteHostResolutionFailed
            | ErrorKind::RemoteStreamError
            | ErrorKind::RemoteStreamClosed
            | ErrorKind::RemoteStreamReset
            | ErrorKind::ExitPolicyRejected
            | ErrorKind::ExitTimeout
    )
}

async fn config(dir: &Path, disguise: Option<Disguise>) -> Result<TorClientConfig, String> {
    // Arti keeps there how long Tor needed so far, and allows no more from then on. The time of a
    // direct start is far too short for meek.
    let state = disguise.map_or("state".to_string(), |disguise| format!("state-{}", disguise.name()));
    let mut config = TorClientConfigBuilder::from_directories(dir.join(state), dir.join("cache"));
    // Android keeps the folder of an app from all others, by means this check does not know.
    #[cfg(target_os = "android")]
    config.storage().permissions().dangerously_trust_everyone();
    if let Some(disguise) = disguise {
        let lines = tokio::task::spawn_blocking(move || disguise.lines()).await.map_err(|e| e.to_string())?;
        for line in &lines {
            match line.parse::<BridgeConfigBuilder>() {
                Ok(bridge) => config.bridges().bridges().push(bridge),
                Err(e) => native_log::info("reachability", format!("{} entrance: {e}", disguise.name())),
            }
        }
        if lines.is_empty() {
            return Err(format!("{}: no entrance known", disguise.name()));
        }
        let mut transport = TransportConfigBuilder::default();
        transport
            .protocols(vec![disguise.name().parse().map_err(|_| "transport name")?])
            .proxy_addr(entrances::serve(disguise).await.map_err(|e| e.to_string())?);
        config.bridges().transports().push(transport);
    }
    config.build().map_err(|e| e.to_string())
}

/// Tor keeps a path for many minutes. When its last relay does not get through to our server, every
/// further connection fails the same way, so the next one takes another path.
struct Paths {
    client: Client,
    by_host: Mutex<BTreeMap<String, Client>>,
}

impl Paths {
    async fn connect(&self, host: &str, port: u16) -> arti_client::Result<arti_client::DataStream> {
        let by_host = || self.by_host.lock().unwrap_or_else(|e| e.into_inner());
        let mut tried = 0;
        loop {
            let client = by_host().get(host).unwrap_or(&self.client).clone();
            let got = client.connect((host, port)).await;
            let Err(e) = &got else { return got };
            by_host().insert(host.to_string(), self.client.isolated_client());
            tried += 1;
            if tried >= PATHS_AT_ONCE || !answered(e.kind()) {
                return got;
            }
        }
    }
}

async fn open_door(client: Client) -> std::io::Result<SocketAddr> {
    let (listener, addr) = socks_door::open().await?;
    let paths = Arc::new(Paths { client, by_host: Mutex::default() });
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let paths = paths.clone();
            tokio::spawn(async move {
                let Ok(asked) = socks_door::hear(tcp).await else { return };
                if asked.user != KEY.0.as_bytes() || asked.password != KEY.1.as_bytes() {
                    return asked.reject().await;
                }
                match paths.connect(&asked.host, asked.port).await {
                    Ok(mut there) => {
                        UNANSWERED.store(0, Ordering::Relaxed);
                        if let Ok(mut here) = asked.accept().await {
                            let _ = tokio::io::copy_bidirectional(&mut here, &mut there).await;
                        }
                    }
                    Err(e) => {
                        if answered(e.kind()) {
                            UNANSWERED.store(0, Ordering::Relaxed);
                        } else {
                            UNANSWERED.fetch_add(1, Ordering::Relaxed);
                        }
                        native_log::info("reachability", format!("Tor to {}:{}: {e}", asked.host, asked.port));
                        asked.reject().await;
                    }
                }
            });
        }
    });
    Ok(addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_starts_are_repeated_at_growing_distances() {
        let secs = [1, 2, 3, 4, 5, 6, 40].map(|failed| rest(failed).as_secs());
        assert_eq!(secs, [30, 60, 120, 240, 480, 480, 480]);
    }

    #[test]
    fn silence_is_not_an_answer_from_the_far_end() {
        for kind in [ErrorKind::RemoteNetworkTimeout, ErrorKind::TorNetworkTimeout] {
            assert!(!answered(kind), "{kind:?}");
        }
        for kind in [ErrorKind::RemoteConnectionRefused, ErrorKind::ExitTimeout] {
            assert!(answered(kind), "{kind:?}");
        }
    }

    #[tokio::test]
    async fn only_meek_gets_more_time_for_the_first_answer() {
        let clock = |slow| Clock { of: Tokio::current().unwrap(), slow };
        let secs = |clock: Clock| [1, 5, 10, 60].map(|s| clock.limit(Duration::from_secs(s)).as_secs());
        assert_eq!(secs(clock(true)), [1, 15, 30, 60]);
        assert_eq!(secs(clock(false)), [1, 5, 10, 60]);
    }

    /// Not for every run: it uses the real Tor network and our live servers, like one visitor.
    /// `cargo test -p ghalbol_core --lib real_tor -- --ignored --nocapture`
    #[test]
    #[ignore = "needs the internet"]
    fn real_tor_through_every_entrance() {
        crate::rustls_init::ensure_rustls_crypto_provider();
        // What Tor itself says, with RUST_LOG=tor_proto=debug,tor_chanmgr=debug for example.
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_writer(std::io::stderr)
            .try_init();
        let goal = ("delivery.ghalbol.com".to_string(), 55003);
        let mut stuck = Vec::new();
        for entrance in [None, Some(Disguise::WebTunnel), Some(Disguise::Meek)] {
            let dir = tempfile::tempdir().unwrap();
            let began = Instant::now();
            let runtime = runtime().unwrap();
            let got = runtime.block_on(start(dir.path(), entrance, &goal));
            println!("{}: {:?} after {:.1} s", name(entrance), got.as_ref().map(|_| ()), began.elapsed().as_secs_f32());
            let Ok((client, _)) = got else {
                stuck.push(name(entrance));
                continue;
            };
            for (host, port) in [("delivery.ghalbol.com", 55003), ("coord.ghalbol.com", 443)] {
                let asked = Instant::now();
                let proven = runtime.block_on(async {
                    let there = client.connect((host, port)).await.map_err(|e| e.to_string())?;
                    let tls = Arc::new(crate::coord::webpki_client_config());
                    let server = rustls::pki_types::ServerName::try_from(host).map_err(|e| e.to_string())?;
                    let tls = tokio_rustls::TlsConnector::from(tls).connect(server, there).await;
                    tls.map(|_| ()).map_err(|e| e.to_string())
                });
                println!("  {host}:{port} {proven:?} in {:.1} s", asked.elapsed().as_secs_f32());
                if proven.is_err() {
                    stuck.push(host);
                }
            }
            runtime.shutdown_timeout(Duration::from_secs(3));
        }
        assert!(stuck.is_empty(), "{stuck:?}");
    }
}
