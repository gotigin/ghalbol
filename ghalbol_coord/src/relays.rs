//! Several servers that carry bridged calls (`docs/COORDINATION_SERVER.md` § Several call servers).
//!
//! The main server knows who calls whom and picks the place for each bridge. The others only carry
//! bytes: they know no identities, and take nobody who does not bring a ticket from the main server.
//! A ticket is the bridge id with a time limit inside and, as the token of each side, an HMAC over it
//! with a secret that the servers share. So the main server need not ask before it hands one out.
//!
//! Every bridge begins on the main server. When both apps say there how far away the servers are, it
//! picks the one with the shortest way from one side to the other and sends both there. An app says
//! so only to a person who may see its address, and nothing of it is kept. Without a word from
//! both (older apps never say one) the bridge stays.
//!
//! The other servers report every few seconds which bridges they carry. This also shows that they
//! are there: one that is silent gets no calls.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::sync::Notify;

use crate::config::ServerConfig;
use crate::error::{ApiResult, ServerError};
use crate::routes::RouteState;
use crate::traffic::{Level, unix_now};

const TICKET_LABEL: &[u8] = b"ghalbol bridge ticket v1";
const REPORT_LABEL: &[u8] = b"ghalbol relay report v1";
/// Kind, expiry (Unix seconds), random.
const TICKET_LEN: usize = 1 + 4 + 16;
const KIND_CALL: u8 = 1;
const KIND_FILES: u8 = 2;
/// The servers' clocks may differ by this much.
const CLOCK_SLACK: u64 = 30;

/// Between two reports, unless something changes.
const REPORT_EVERY: Duration = Duration::from_secs(15);
const REPORT_RETRY: Duration = Duration::from_secs(3);
/// Changes that come close together go into one report.
const REPORT_GATHER: Duration = Duration::from_millis(20);
const SILENT_AFTER: Duration = Duration::from_secs(40);
const TIME_HEADER: &str = "x-ghalbol-time";
const TAG_HEADER: &str = "x-ghalbol-tag";
/// Keeps a report below the largest request body.
pub const MAX_CARRIED: usize = 1_000;

/// Another server has to save this many milliseconds. Below that nobody hears a difference.
const WORTH_MS: u32 = 20;
const MAX_MS: u16 = 5_000;
const MAX_DISTANCES_LEN: usize = 2_048;

/// A server that carries bridges.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Place {
    /// Public HTTPS base.
    pub url: String,
    pub udp_port: u16,
}

/// `https://relay-us.ghalbol.com, https://relay-eu.ghalbol.com 3478`: the UDP port may follow.
pub(crate) fn parse_places(s: &str) -> Vec<Place> {
    s.split(',')
        .filter_map(|entry| {
            let mut words = entry.split_whitespace();
            let url = words.next()?.trim_end_matches('/').to_string();
            let udp_port = words.next().map_or(Ok(3478), str::parse);
            match udp_port {
                Ok(udp_port) if url.starts_with("http") => Some(Place { url, udp_port }),
                _ => {
                    tracing::warn!(entry = %entry, "GHALBOL_COORD_RELAYS entry ignored");
                    None
                }
            }
        })
        .collect()
}

fn mac(secret: &str, parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    for p in parts {
        m.update(&(p.len() as u32).to_be_bytes());
        m.update(p);
    }
    m
}

fn token(secret: &str, bridge_id: &str, role: &str) -> String {
    hex::encode(mac(secret, &[TICKET_LABEL, bridge_id.as_bytes(), role.as_bytes()]).finalize().into_bytes())
}

/// The right to use a bridge on another server.
pub(crate) struct Ticket {
    pub bridge_id: String,
    pub caller_token: String,
    pub callee_token: String,
    pub files: bool,
    pub valid_for: Duration,
}

impl Ticket {
    fn new(secret: &str, bridge_id: String, files: bool, valid_for: Duration) -> Self {
        Self {
            caller_token: token(secret, &bridge_id, "caller"),
            callee_token: token(secret, &bridge_id, "callee"),
            bridge_id,
            files,
            valid_for,
        }
    }
}

struct Seen {
    at: Instant,
    time_ms: u64,
    level: Level,
}

/// Milliseconds to the main server and to each of the others, as an app measured them.
pub(crate) type Distances = Vec<Option<u16>>;

pub struct Relays {
    secret: Option<String>,
    /// The main server first.
    places: Vec<Place>,
    /// Set on a server that carries bridges for this main server.
    main: Option<String>,
    seen: Mutex<HashMap<usize, Seen>>,
    /// The bridges that this server carries have changed.
    pub(crate) changed: Notify,
}

/// Another server, picked for a bridge.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picked {
    pub index: usize,
    pub place: Place,
}

#[derive(Serialize, Deserialize)]
struct Report {
    url: String,
    level: u8,
    bridges: Vec<String>,
}

impl Relays {
    pub fn new(config: &ServerConfig) -> Self {
        let secret = config.relay_secret.clone().filter(|s| s.len() >= 32);
        let mut places = vec![Place {
            url: config.public_base_url.trim_end_matches('/').to_string(),
            udp_port: config.relay_udp_port().unwrap_or(0),
        }];
        if secret.is_some() {
            places.extend(config.relays.iter().cloned());
        } else if !config.relays.is_empty() || config.relay_of.is_some() {
            tracing::warn!("other call servers need GHALBOL_COORD_RELAY_SECRET of at least 32 characters");
        }
        Self {
            secret,
            places,
            main: config.relay_of.clone(),
            seen: Mutex::default(),
            changed: Notify::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<usize, Seen>> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn issue(&self, files: bool, valid_for: Duration) -> Option<Ticket> {
        use rand::Rng;
        let secret = self.secret.as_deref()?;
        let mut id = [0u8; TICKET_LEN];
        rand::rng().fill_bytes(&mut id[5..]);
        id[0] = if files { KIND_FILES } else { KIND_CALL };
        let expiry = u32::try_from(unix_now() + valid_for.as_secs()).ok()?;
        id[1..5].copy_from_slice(&expiry.to_be_bytes());
        Some(Ticket::new(secret, hex::encode(id), files, valid_for))
    }

    /// The ticket that this id and token belong to, if the main server has issued it. Only on a
    /// server that carries bridges for another.
    pub(crate) fn accept(&self, bridge_id: &str, shown: &str, longest: Duration) -> Option<Ticket> {
        self.main.as_ref()?;
        let secret = self.secret.as_deref()?;
        let id: [u8; TICKET_LEN] = hex::decode(bridge_id).ok()?.try_into().ok()?;
        // One bridge has one name.
        if hex::encode(id) != bridge_id {
            return None;
        }
        let shown = hex::decode(shown).ok()?;
        ["caller", "callee"]
            .iter()
            .any(|role| {
                mac(secret, &[TICKET_LABEL, bridge_id.as_bytes(), role.as_bytes()])
                    .verify_slice(&shown)
                    .is_ok()
            })
            .then_some(())?;
        let files = match id[0] {
            KIND_CALL => false,
            KIND_FILES => true,
            _ => return None,
        };
        let expiry = u64::from(u32::from_be_bytes(id[1..5].try_into().ok()?));
        let left = (expiry + CLOCK_SLACK).checked_sub(unix_now()).filter(|left| *left > 0)?;
        let valid_for = Duration::from_secs(left).min(longest);
        Some(Ticket::new(secret, bridge_id.to_string(), files, valid_for))
    }

    /// Whether there is another server to send anybody to.
    pub(crate) fn has_others(&self) -> bool {
        self.places.len() > 1 && self.lock().values().any(|s| s.at.elapsed() < SILENT_AFTER)
    }

    /// `coord.ghalbol.com~40,relay-us.ghalbol.com~120`: milliseconds by server name.
    pub(crate) fn read_distances(&self, said: &str) -> Distances {
        let said = if said.len() <= MAX_DISTANCES_LEN { said } else { "" };
        let ms: HashMap<&str, u16> =
            said.split(',').filter_map(|s| s.split_once('~')).filter_map(|(n, ms)| Some((n, ms.parse().ok()?))).collect();
        let name = |p: &Place| p.url.split_once("://").map_or(p.url.clone(), |(_, name)| name.to_string());
        self.places.iter().map(|p| ms.get(name(p).as_str()).map(|ms| (*ms).min(MAX_MS))).collect()
    }

    /// The server with the shortest way between the two, unless that is this one.
    pub(crate) fn pick(&self, a: &Distances, b: &Distances, own: Level) -> Option<Picked> {
        let g = self.lock();
        let way = |i: usize| Some(u32::from((*a.get(i)?)?) + u32::from((*b.get(i)?)?));
        let here = way(0)?;
        let (ms, index) = (1..self.places.len())
            .filter(|i| g.get(i).is_some_and(|s| s.at.elapsed() < SILENT_AFTER && s.level <= own))
            .filter_map(|i| Some((way(i)?, i)))
            .min()?;
        (ms + WORTH_MS <= here).then(|| Picked { index, place: self.places[index].clone() })
    }

    pub(crate) fn level_of(&self, index: usize) -> Level {
        self.lock().get(&index).map_or(Level::Normal, |s| s.level)
    }

    fn sign(&self, time: &str, body: &[u8]) -> Option<Hmac<Sha256>> {
        Some(mac(self.secret.as_deref()?, &[REPORT_LABEL, time.as_bytes(), body]))
    }

    /// A report that one of the other servers has signed: which one, and what it carries.
    fn check_report(&self, time: &str, tag: &str, body: &[u8]) -> Option<(usize, Vec<String>)> {
        self.sign(time, body)?.verify_slice(&hex::decode(tag).ok()?).ok()?;
        let time_ms: u64 = time.parse().ok()?;
        if (time_ms / 1000).abs_diff(unix_now()) > CLOCK_SLACK {
            return None;
        }
        let report: Report = serde_json::from_slice(body).ok()?;
        let index = (1..self.places.len()).find(|i| self.places[*i].url == report.url)?;
        let mut g = self.lock();
        // Each counts once, and an older one that arrives late not at all.
        if g.get(&index).is_some_and(|s| s.time_ms >= time_ms) {
            return None;
        }
        let level = Level::from_u8(report.level);
        g.insert(index, Seen { at: Instant::now(), time_ms, level });
        Some((index, report.bridges))
    }

    /// Tell the main server what this one carries, for as long as the server runs.
    pub fn spawn_reports(app: Arc<crate::AppState>) -> Option<tokio::task::JoinHandle<()>> {
        let main = app.bridge.relays().main.clone()?;
        app.bridge.relays().secret.as_ref()?;
        let http = match reqwest::Client::builder().timeout(Duration::from_secs(10)).build() {
            Ok(http) => http,
            Err(e) => {
                tracing::warn!(error = %e, "reports to the main server: no HTTP client");
                return None;
            }
        };
        let to = format!("{}/v1/relay/report", main.trim_end_matches('/'));
        Some(tokio::spawn(async move {
            let relays = Arc::clone(app.bridge.relays());
            let (mut last_ms, mut worked) = (0, None);
            loop {
                let report = Report {
                    url: relays.places[0].url.clone(),
                    level: app.bridge.traffic().level() as u8,
                    bridges: app.bridge.carried().await,
                };
                let body = serde_json::to_vec(&report).unwrap_or_default();
                last_ms = unix_now_ms().max(last_ms + 1);
                let time = last_ms.to_string();
                let Some(tag) = relays.sign(&time, &body) else { return };
                let sent = http
                    .post(&to)
                    .header(TIME_HEADER, &time)
                    .header(TAG_HEADER, hex::encode(tag.finalize().into_bytes()))
                    .body(body)
                    .send()
                    .await
                    .and_then(|r| r.error_for_status());
                let ok = sent.is_ok();
                if worked != Some(ok) {
                    match sent {
                        Ok(_) => tracing::info!("the main server takes our reports"),
                        Err(e) => tracing::warn!(error = %e, "report to the main server failed"),
                    }
                }
                worked = Some(ok);
                let pause = if ok { REPORT_EVERY } else { REPORT_RETRY };
                if tokio::time::timeout(pause, relays.changed.notified()).await.is_ok() {
                    tokio::time::sleep(REPORT_GATHER).await;
                }
            }
        }))
    }
}

fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[derive(Serialize)]
pub struct RelayList {
    relays: Vec<Place>,
}

/// The servers whose distance a device should measure. Empty when there is only this one.
pub async fn get_relays(
    State(state): State<Arc<RouteState>>,
    headers: HeaderMap,
) -> ApiResult<axum::Json<RelayList>> {
    state.signed_in(&headers)?;
    let places = &state.app.bridge.relays().places;
    let relays = if places.len() > 1 { places.clone() } else { Vec::new() };
    Ok(axum::Json(RelayList { relays }))
}

pub async fn post_report(
    State(state): State<Arc<RouteState>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<axum::Json<serde_json::Value>> {
    let header = |name| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    let (index, bridges) = state
        .app
        .bridge
        .relays()
        .check_report(header(TIME_HEADER), header(TAG_HEADER), &body)
        .ok_or_else(|| ServerError::Unauthorized("report refused".into()))?;
    state.app.bridge.carried_elsewhere(index, bridges).await;
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";
    const LONG: Duration = Duration::from_secs(120);

    fn config() -> ServerConfig {
        ServerConfig {
            relays: parse_places("https://us.example, https://eu.example 3500"),
            relay_secret: Some(SECRET.into()),
            public_base_url: "https://main.example".into(),
            ..ServerConfig::default()
        }
    }

    fn main_server() -> Relays {
        let relays = Relays::new(&config());
        for index in 1..=2 {
            alive(&relays, index, Level::Normal);
        }
        relays
    }

    fn other(url: &str) -> Relays {
        Relays::new(&ServerConfig {
            relays: Vec::new(),
            relay_of: Some("https://main.example".into()),
            public_base_url: url.into(),
            ..config()
        })
    }

    fn alive(relays: &Relays, index: usize, level: Level) {
        relays.lock().insert(index, Seen { at: Instant::now(), time_ms: 0, level });
    }

    fn at(relays: &Relays, main: u16, us: u16, eu: u16) -> Distances {
        relays.read_distances(&format!("main.example~{main},us.example~{us},eu.example~{eu}"))
    }

    #[test]
    fn places_are_read_from_the_environment() {
        let places = config().relays;
        assert_eq!(places[0], Place { url: "https://us.example".into(), udp_port: 3478 });
        assert_eq!(places[1].udp_port, 3500);
        assert!(parse_places("").is_empty());
        assert!(parse_places("us.example, https://x.example port").is_empty());
    }

    #[test]
    fn the_shortest_way_between_the_two_counts() {
        let relays = main_server();
        let pick = |a, b| relays.pick(a, b, Level::Normal).map(|p| p.index);
        let new_york = &at(&relays, 190, 10, 80);
        let london = &at(&relays, 115, 77, 8);
        let delhi = &at(&relays, 25, 200, 130);
        assert_eq!(pick(new_york, london), Some(1));
        assert_eq!(pick(london, new_york), Some(1));
        assert_eq!(pick(delhi, london), None);
        // One that cannot reach the others, and nonsense.
        assert_eq!(pick(new_york, &relays.read_distances("main.example~40")), None);
        for said in ["", "~", "us.example~x,main.example~-1", &"us.example~1,".repeat(500)] {
            assert_eq!(relays.read_distances(said), [None, None, None]);
        }
    }

    #[test]
    fn a_small_gain_is_not_worth_it() {
        let relays = main_server();
        let a = at(&relays, 50, 41, 900);
        assert_eq!(relays.pick(&a, &at(&relays, 50, 40, 900), Level::Normal), None);
        assert!(relays.pick(&a, &at(&relays, 50, 39, 900), Level::Normal).is_some());
    }

    #[test]
    fn a_silent_or_saving_server_gets_no_calls() {
        let relays = main_server();
        let both = at(&relays, 200, 10, 90);
        let pick = |own| relays.pick(&both, &both, own).map(|p| p.index);
        alive(&relays, 1, Level::Saving);
        assert_eq!(pick(Level::Normal), Some(2));
        assert_eq!(pick(Level::Saving), Some(1));
        relays.lock().remove(&2);
        assert_eq!(pick(Level::Normal), None);
        assert!(relays.has_others());
        relays.lock().remove(&1);
        assert!(!relays.has_others());
    }

    #[test]
    fn tickets_are_taken_only_from_the_main_server_and_in_time() {
        let (main, us) = (main_server(), other("https://us.example"));
        let ticket = main.issue(true, LONG).unwrap();
        assert!(ticket.bridge_id.len() <= 64 && ticket.caller_token.len() <= 128);
        for token in [&ticket.caller_token, &ticket.callee_token] {
            let taken = us.accept(&ticket.bridge_id, token, LONG).unwrap();
            assert!(taken.files);
            assert_eq!(taken.caller_token, ticket.caller_token);
            assert_eq!(taken.callee_token, ticket.callee_token);
        }
        let stranger = "00".repeat(32);
        assert!(us.accept(&ticket.bridge_id, &stranger, LONG).is_none());
        assert!(us.accept(&ticket.bridge_id.to_uppercase(), &ticket.caller_token, LONG).is_none());
        // Another time limit would need another token.
        let mut longer = hex::decode(&ticket.bridge_id).unwrap();
        longer[1] ^= 1;
        assert!(us.accept(&hex::encode(longer), &ticket.caller_token, LONG).is_none());
        // The main server itself takes only what it has in its list.
        assert!(main.accept(&ticket.bridge_id, &ticket.caller_token, LONG).is_none());
        let old = Ticket::new(SECRET, hex::encode([1; TICKET_LEN]), false, LONG);
        assert!(us.accept(&old.bridge_id, &old.caller_token, LONG).is_none());
    }

    #[test]
    fn reports_need_the_secret_and_count_once() {
        let (main, us) = (main_server(), other("https://us.example"));
        let report = |url: &str| {
            serde_json::to_vec(&Report { url: url.into(), level: 1, bridges: vec!["ab".into()] }).unwrap()
        };
        let sign = |time: &str, body: &[u8]| {
            hex::encode(us.sign(time, body).unwrap().finalize().into_bytes())
        };
        let (now, body) = (unix_now_ms().to_string(), report("https://us.example"));
        let tag = sign(&now, &body);
        assert_eq!(main.check_report(&now, &"00".repeat(32), &body), None);
        assert_eq!(main.check_report(&now, &tag, &report("https://eu.example")), None);
        assert_eq!(main.check_report(&now, &tag, &body), Some((1, vec!["ab".to_string()])));
        assert_eq!(main.level_of(1), Level::Saving);
        assert_eq!(main.check_report(&now, &tag, &body), None);
        let old = (unix_now_ms() - 60_000).to_string();
        let body = report("https://eu.example");
        assert_eq!(main.check_report(&old, &sign(&old, &body), &body), None);
    }

    #[test]
    fn without_a_secret_there_is_only_the_main_server() {
        let relays = Relays::new(&ServerConfig { relay_secret: Some("short".into()), ..config() });
        assert_eq!(relays.places.len(), 1);
        assert!(relays.issue(false, LONG).is_none());
    }
}
