//! HTTP client for [`ghalbol_coord`](../../ghalbol_coord) coordination API.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::coord_dial::{coord_dial_overrides, parse_coord_authority};
use crate::coord_register_auth::{
    session_challenge_bytes, sign_coord_message, sign_coord_registration,
};
use crate::keystore_v1::DecryptedIdentity;
use crate::public_key_util::normalize_contact_identity_wire;
use crate::reachability::Way;

/// Hard cap on coord HTTP response bodies (register/lookup/bridge/pending).
const MAX_COORD_HTTP_BODY_BYTES: usize = 1024 * 1024;
/// Endpoint rows accepted from coord HTTP responses and sent on register (matches runtime snapshot).
const MAX_COORD_PEER_ENDPOINTS: usize = 16;
const MAX_COORD_IP_HINT_CHARS: usize = 64;

/// HTTPS coord bases always verify TLS — mirrors `coord_runtime::resolve_coord_insecure_tls`.
fn coord_effective_insecure_tls(base_url: &str, requested: bool) -> bool {
    let t = base_url.trim();
    if t.is_empty() {
        return false;
    }
    if t.to_ascii_lowercase().starts_with("https://") {
        return false;
    }
    requested
}

fn validate_register_endpoints(endpoints: &[CoordEndpoint]) -> Result<(), String> {
    if endpoints.is_empty() {
        return Err("register endpoints empty".into());
    }
    if endpoints.len() > MAX_COORD_PEER_ENDPOINTS {
        return Err(format!(
            "register endpoints {} exceeds {MAX_COORD_PEER_ENDPOINTS}",
            endpoints.len()
        ));
    }
    Ok(())
}

fn validate_ip_hint(opt: Option<&str>, label: &str) -> Result<(), String> {
    if let Some(s) = opt {
        let t = s.trim();
        if !t.is_empty() && t.len() > MAX_COORD_IP_HINT_CHARS {
            return Err(format!("{label} hint too long"));
        }
    }
    Ok(())
}

fn bound_coord_peer_record(mut record: CoordPeerRecord) -> CoordPeerRecord {
    if record.endpoints.len() > MAX_COORD_PEER_ENDPOINTS {
        record.endpoints.truncate(MAX_COORD_PEER_ENDPOINTS);
    }
    record
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CoordEndpoint {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CoordPeerRecord {
    pub public_key_hex: String,
    pub endpoints: Vec<CoordEndpoint>,
    #[serde(default)]
    pub transport_capabilities: Vec<String>,
    pub ipv6: Option<String>,
    pub ipv4: Option<String>,
    pub last_heartbeat_unix_ms: i64,
}

#[derive(Clone, Copy, Debug)]
enum DialChoice {
    Override(SocketAddr),
    SystemDns,
}

/// What a coord answered when an identity last signed in there.
#[derive(Clone)]
enum CoordSession {
    Token(String),
    /// A coord from before sessions: ask without one.
    Unsupported,
}

/// Sessions by coord base URL and identity, until the given time. Clients are made per request, so
/// this is shared.
static SESSIONS: Mutex<Option<HashMap<(String, String), (CoordSession, Instant)>>> =
    Mutex::new(None);
const UNSUPPORTED_RETRY: Duration = Duration::from_secs(600);

/// The client whose connection answered last, for each coord. The next request goes over that
/// connection: setting up a new one costs two round trips before the request can leave, and a call
/// through the bridge makes several requests before it rings.
static WARM: Mutex<Vec<WarmClient>> = Mutex::new(Vec::new());
/// An idle connection is kept this long.
const WARM_KEPT: Duration = Duration::from_secs(30);
/// A kept connection may be dead without anyone telling us (another network, a router that forgot
/// it), so it gets this long to answer before a new one is made.
const WARM_ANSWER_WAIT: Duration = Duration::from_secs(4);
/// The same through Tor, which is slower.
const WARM_ANSWER_WAIT_SOCKS: Duration = Duration::from_secs(10);

/// During a call, a request without an answer after this long goes out again on a new connection,
/// and the first answer counts. A phone that changes networks can lose a connection that it has
/// only just made, and every second without an answer is a second of silence. The first request
/// goes on waiting, so a slow network costs nothing but the second one.
const CALL_ASK_AGAIN: Duration = Duration::from_millis(1200);
/// The same through Tor. A kept connection that died there would hold the call up for ten seconds.
const CALL_ASK_AGAIN_SOCKS: Duration = Duration::from_secs(4);
/// Pause between direct tries while another way is looked for.
const DIRECT_AGAIN: Duration = Duration::from_secs(2);
const CALL_ASKS: usize = 3;
/// The longest that one request takes.
const ASK_LIMIT: Duration = Duration::from_secs(25);

/// Notices a dead connection while a question is open on it.
const H2_PING_EVERY: Duration = Duration::from_secs(10);
/// How long a question for call offers may stay open. Shorter than `WARM_KEPT`, so that the
/// connection still counts as open meanwhile.
const OFFER_WAIT: Duration = Duration::from_secs(25);

/// A request to coord that failed.
#[derive(Clone, Debug, PartialEq)]
pub struct CoordError {
    /// What coord answered. `None`: no usable answer. Never look for the number in the text: that
    /// also names addresses, ports and public keys.
    pub status: Option<u16>,
    text: String,
}

impl CoordError {
    fn refused(status: reqwest::StatusCode, text: String) -> Self {
        Self { status: Some(status.as_u16()), text }
    }
}

impl std::fmt::Display for CoordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for CoordError {}

impl From<String> for CoordError {
    fn from(text: String) -> Self {
        Self { status: None, text }
    }
}

impl From<&str> for CoordError {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

impl From<CoordError> for String {
    fn from(e: CoordError) -> Self {
        e.text
    }
}

/// The status with which a server refused a WebSocket, from the text of that error
/// (`HTTP error: 401 Unauthorized`). Numbers elsewhere, such as in an address, don't count.
pub(crate) fn ws_refusal_status(err: &str) -> Option<u16> {
    let (_, rest) = err.split_once("HTTP error: ")?;
    let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok().filter(|_| digits.len() == 3)
}

/// Why there is no answer from coord.
enum Unanswered {
    /// No connection: another way may still work.
    Unreachable(String),
    Final(String),
}

struct WarmClient {
    host: String,
    port: u16,
    insecure_tls: bool,
    way: Way,
    http: reqwest::blocking::Client,
    /// Tells it from one that took its place while a request was under way.
    number: u64,
    /// HTTP/2: requests share the connection, and pings notice when it is dead.
    shared: bool,
    answered: Instant,
}

static WARM_NUMBER: AtomicU64 = AtomicU64::new(0);

/// Close the kept connections: the network they were made on is gone.
pub(crate) fn forget_connections() {
    if let Ok(mut warm) = WARM.lock() {
        drop_apart(warm.drain(..).collect());
    }
}

/// A blocking client waits for its own thread when it is dropped; nobody should wait along.
fn drop_apart(old: Vec<WarmClient>) {
    if !old.is_empty() {
        std::thread::spawn(move || drop(old));
    }
}

#[derive(Clone)]
pub struct CoordHttpClient {
    base: String,
    host: String,
    port: u16,
    insecure_tls: bool,
}

/// rustls client config trusting the bundled `webpki-roots` store (no OS verifier).
pub(crate) fn webpki_client_config() -> rustls::ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    crate::rustls_init::client_config()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

/// `reqwest` hides that the server refused, which tells a restart from a block.
fn why_unreachable(err: &reqwest::Error) -> String {
    let mut cause = std::error::Error::source(err);
    while let Some(e) = cause {
        if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused) {
            return format!("{err}: connection refused");
        }
        cause = e.source();
    }
    err.to_string()
}

fn build_http_client(
    host: &str,
    insecure_tls: bool,
    override_addr: Option<SocketAddr>,
    named: bool,
) -> Result<reqwest::blocking::Client, String> {
    crate::rustls_init::ensure_rustls_crypto_provider();
    let mut b = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(4))
        .pool_idle_timeout(WARM_KEPT)
        .timeout(ASK_LIMIT);
    if let Some(addr) = override_addr {
        b = b.resolve(host, addr);
    }
    if insecure_tls {
        b = b.danger_accept_invalid_certs(true);
    } else {
        // Bundled Mozilla roots, same as the delivery WSS client. reqwest's default
        // (`rustls-platform-verifier`) needs a Kotlin class in the APK that the
        // cargo-makepad build does not ship, so every coord HTTPS call failed on
        // Android with ClassNotFoundException.
        // HTTP/2 where the server has it: an open question for calls and the requests of a call then
        // share the connection.
        let mut tls = if named { webpki_client_config() } else { crate::reachability::tls_without_name() };
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        b = b
            .use_preconfigured_tls(tls)
            .http2_keep_alive_interval(H2_PING_EVERY)
            .http2_keep_alive_timeout(WARM_ANSWER_WAIT);
    }
    b.build().map_err(|e| e.to_string())
}

impl CoordHttpClient {
    pub fn new(base_url: &str, insecure_tls: bool) -> Result<Self, String> {
        retain_wan_relay_listen_setter_for_linker();
        let base = base_url.trim().trim_end_matches('/').to_string();
        if base.is_empty() {
            return Err("coord base url empty".into());
        }
        let (host, port) = parse_coord_authority(&base)?;
        let insecure_tls = coord_effective_insecure_tls(&base, insecure_tls);
        Ok(Self {
            base,
            host,
            port,
            insecure_tls,
        })
    }

    fn dial_plan(&self) -> Vec<DialChoice> {
        let mut plan: Vec<DialChoice> = coord_dial_overrides(&self.host, self.port)
            .into_iter()
            .map(DialChoice::Override)
            .collect();
        plan.push(DialChoice::SystemDns);
        plan
    }

    fn client_for(&self, choice: DialChoice) -> Result<reqwest::blocking::Client, String> {
        match choice {
            DialChoice::Override(addr) => {
                build_http_client(&self.host, self.insecure_tls, Some(addr), true)
            }
            DialChoice::SystemDns => build_http_client(&self.host, self.insecure_tls, None, true),
        }
    }

    fn is_warm(&self, w: &WarmClient) -> bool {
        w.host == self.host && w.port == self.port && w.insecure_tls == self.insecure_tls
    }

    /// Ask over the connection that is probably still open, if there is one.
    fn ask_warm(
        &self,
        way: Way,
        open_for: Duration,
        build: &impl Fn(&reqwest::blocking::Client) -> reqwest::blocking::RequestBuilder,
    ) -> Option<reqwest::blocking::Response> {
        let (http, number) = {
            let warm = WARM.lock().ok()?;
            let w = warm.iter().find(|w| self.is_warm(w) && w.way == way)?;
            let usable = w.answered.elapsed() < WARM_KEPT && (w.shared || open_for.is_zero());
            usable.then(|| (w.http.clone(), w.number))?
        };
        let wait = if way.socks().is_some() { WARM_ANSWER_WAIT_SOCKS } else { WARM_ANSWER_WAIT };
        let answer = build(&http).timeout(open_for + wait).send();
        let mut warm = WARM.lock().ok()?;
        match answer {
            Ok(resp) => {
                if let Some(w) = warm.iter_mut().find(|w| w.number == number) {
                    w.answered = Instant::now();
                }
                Some(resp)
            }
            Err(_) => {
                drop_apart(warm.extract_if(.., |w| w.number == number).collect());
                None
            }
        }
    }

    /// Keep the client that has just made a connection.
    fn keep_warm(
        &self,
        way: Way,
        http: reqwest::blocking::Client,
        resp: &reqwest::blocking::Response,
    ) {
        if let (Way::Direct, Some(address)) = (way, resp.remote_addr()) {
            crate::reachability::remember(&self.host, address.ip());
        }
        let Ok(mut warm) = WARM.lock() else {
            return;
        };
        drop_apart(warm.extract_if(.., |w| self.is_warm(w)).collect());
        warm.push(WarmClient {
            host: self.host.clone(),
            port: self.port,
            insecure_tls: self.insecure_tls,
            way,
            http,
            number: WARM_NUMBER.fetch_add(1, Ordering::Relaxed),
            shared: resp.version() == reqwest::Version::HTTP_2,
            answered: Instant::now(),
        });
    }

    /// A new connection on another way than the usual one.
    fn ask_on(
        &self,
        way: Way,
        build: &impl Fn(&reqwest::blocking::Client) -> reqwest::blocking::RequestBuilder,
    ) -> Result<reqwest::blocking::Response, String> {
        let http = match way {
            Way::Direct => self.client_for(DialChoice::SystemDns)?,
            Way::Unnamed(addr) => build_http_client(&self.host, self.insecure_tls, Some(addr), false)?,
            Way::Tor(socks) => crate::reachability::build_reqwest_blocking_client(
                crate::reachability::HttpDial::Socks(socks),
                &self.host,
                self.insecure_tls,
                None,
            )?,
        };
        let resp = build(&http).send().map_err(|e| e.to_string())?;
        self.keep_warm(way, http, &resp);
        Ok(resp)
    }

    /// Try the address that answers before plain system DNS, so that one that stays silent cannot
    /// stall every bridge pending poll.
    fn ask(
        &self,
        build: &impl Fn(&reqwest::blocking::Client) -> reqwest::blocking::RequestBuilder,
        use_warm: bool,
    ) -> Result<reqwest::blocking::Response, Unanswered> {
        let mut last = "coord: no dial candidates".to_string();
        // The usual way was found blocked: don't wait for it again with every request.
        let way = crate::reachability::way(&self.host);
        if way != Way::Direct {
            if use_warm {
                if let Some(resp) = self.ask_warm(way, Duration::ZERO, build) {
                    return Ok(resp);
                }
            }
            match self.ask_on(way, build) {
                Ok(resp) => return Ok(resp),
                Err(e) => last = e,
            }
        }
        if use_warm {
            if let Some(resp) = self.ask_warm(Way::Direct, Duration::ZERO, build) {
                crate::reachability::direct_works(&self.host);
                return Ok(resp);
            }
        }
        for choice in self.dial_plan() {
            let http = match self.client_for(choice) {
                Ok(c) => c,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            match build(&http).send() {
                Ok(resp) => {
                    self.keep_warm(Way::Direct, http, &resp);
                    crate::reachability::direct_works(&self.host);
                    return Ok(resp);
                }
                // Silent for seconds: asking the same address again would only cost them twice.
                Err(e) if e.is_timeout() => {
                    crate::coord_dial::forget_answers();
                    last = e.to_string();
                }
                Err(e) if e.is_connect() || e.is_request() => {
                    crate::coord_dial::forget_answers();
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    match build(&http).send() {
                        Ok(resp) => {
                            self.keep_warm(Way::Direct, http, &resp);
                            crate::reachability::direct_works(&self.host);
                            return Ok(resp);
                        }
                        Err(e2) => last = why_unreachable(&e2),
                    }
                }
                Err(e) => return Err(Unanswered::Final(e.to_string())),
            }
        }
        Err(Unanswered::Unreachable(last))
    }

    /// [`Self::ask`] for a running call, see [`CALL_ASK_AGAIN`]. A request that can be answered only
    /// once is refused the second time, which its caller has to expect.
    fn ask_in_call(
        &self,
        build: &impl Fn(&reqwest::blocking::Client) -> reqwest::blocking::RequestBuilder,
        again_after: Duration,
    ) -> Result<reqwest::blocking::Response, Unanswered> {
        // Only puts requests together, and sends none.
        static WRITER: LazyLock<Option<reqwest::blocking::Client>> =
            LazyLock::new(|| build_http_client("localhost", false, None, true).ok());
        let Some(writer) = WRITER.as_ref() else {
            return self.ask(build, true);
        };
        let request = build(writer).build().map_err(|e| Unanswered::Final(e.to_string()))?;
        let (tell, answers) = mpsc::channel();
        let mut asked = 0;
        let mut failed = 0;
        loop {
            if asked < CALL_ASKS {
                let copy = || request.try_clone().ok_or("coord: request without a copy");
                let copy = copy().map_err(|e| Unanswered::Final(e.into()))?;
                let (client, tell, use_warm) = (self.clone(), tell.clone(), asked == 0);
                std::thread::spawn(move || {
                    let build = |http: &reqwest::blocking::Client| {
                        let again = copy.try_clone().expect("copied before");
                        reqwest::blocking::RequestBuilder::from_parts(http.clone(), again)
                    };
                    let _ = tell.send(client.ask(&build, use_warm));
                });
                asked += 1;
            }
            let wait = if asked < CALL_ASKS { again_after } else { ASK_LIMIT };
            match answers.recv_timeout(wait) {
                Ok(Err(e)) => {
                    failed += 1;
                    if failed == asked {
                        return Err(e);
                    }
                }
                Ok(answer) => return answer,
                Err(_) if asked == CALL_ASKS => {
                    return Err(Unanswered::Final("coord: no answer".into()));
                }
                Err(_) => {}
            }
        }
    }

    fn send_with_transport_retry(
        &self,
        build: impl Fn(&reqwest::blocking::Client) -> reqwest::blocking::RequestBuilder,
    ) -> Result<reqwest::blocking::Response, String> {
        let answer = if crate::p2p::call_active::snapshot().is_some() {
            // Tor takes seconds for every answer.
            let through_tor = crate::reachability::way(&self.host).socks().is_some();
            self.ask_in_call(&build, if through_tor { CALL_ASK_AGAIN_SOCKS } else { CALL_ASK_AGAIN })
        } else {
            self.ask(&build, true)
        };
        let mut last = match answer {
            Ok(resp) => return Ok(resp),
            Err(Unanswered::Final(e)) => return Err(e),
            Err(Unanswered::Unreachable(e)) => e,
        };
        if crate::reachability::on_direct_transport_failed(&last, Some(&self.host)) {
            // On a weak line the next direct try often works. It must not wait for the search.
            let (tell, found) = mpsc::channel();
            let (host, port) = (self.host.clone(), self.port);
            std::thread::spawn(move || tell.send(crate::reachability::other_way(&host, port)));
            let other = loop {
                match found.recv_timeout(DIRECT_AGAIN) {
                    Ok(other) => break other,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break Err(last.clone()),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                if let Ok(resp) = self.ask(&build, false) {
                    return Ok(resp);
                }
            };
            match other.and_then(|way| Ok((way, self.ask_on(way, &build)?))) {
                Ok((way, resp)) => {
                    crate::reachability::took(&self.host, self.port, way);
                    return Ok(resp);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn with_headers(
        &self,
        builder: reqwest::blocking::RequestBuilder,
    ) -> reqwest::blocking::RequestBuilder {
        builder.header("Accept", "application/json")
    }

    pub fn health(&self) -> Result<bool, String> {
        let url = format!("{}/health", self.base);
        let resp = self.send_with_transport_retry(|http| self.with_headers(http.get(&url)))?;
        if !resp.status().is_success() {
            return Err(format!("health HTTP {}", resp.status()));
        }
        let body = read_coord_http_body(resp)?;
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        Ok(v.get("database") == Some(&serde_json::Value::Bool(true)))
    }

    pub fn register(
        &self,
        ident: &DecryptedIdentity,
        endpoints: &[CoordEndpoint],
        ipv4: Option<&str>,
        ipv6: Option<&str>,
    ) -> Result<CoordPeerRecord, CoordError> {
        validate_register_endpoints(endpoints)?;
        validate_ip_hint(ipv4, "ipv4")?;
        validate_ip_hint(ipv6, "ipv6")?;
        let wire = normalize_contact_identity_wire(&ident.identity_wire())?;
        let ch_url = format!("{}/v1/register/challenge", self.base);
        let ch_resp = self.send_with_transport_retry(|http| {
            self.with_headers(http.post(&ch_url))
                .json(&serde_json::json!({ "public_key_hex": wire }))
        })?;
        let ch_status = ch_resp.status();
        let ch_body = read_coord_http_body(ch_resp)?;
        if !ch_status.is_success() {
            let text = format!("register challenge HTTP {ch_status}: {}", truncate_body(&ch_body));
            return Err(CoordError::refused(ch_status, text));
        }
        let ch: serde_json::Value = serde_json::from_str(&ch_body).map_err(|e| e.to_string())?;
        let nonce_hex = ch["nonce_hex"].as_str().ok_or("missing nonce_hex")?;
        let nonce = parse_coord_nonce32(nonce_hex)?;

        let sig = sign_coord_registration(ident, &nonce, &wire)?;
        let sig_hex = hex::encode(sig);

        let reg_url = format!("{}/v1/register", self.base);
        let resp = self.send_with_transport_retry(|http| {
            self.with_headers(http.post(&reg_url))
                .json(&serde_json::json!({
                    "public_key_hex": wire,
                    "nonce_hex": nonce_hex,
                    "signature_hex": sig_hex,
                    "endpoints": endpoints,
                    "ipv4": ipv4,
                    "ipv6": ipv6,
                    "transport_capabilities": ["tcp", "sync-v1"]
                }))
        })?;
        let status = resp.status();
        let body = read_coord_http_body(resp)?;
        if !status.is_success() {
            let text = format!("register HTTP {status}: {}", truncate_body(&body));
            return Err(CoordError::refused(status, text));
        }
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let peer = v.get("peer").ok_or("register response missing peer")?;
        let record: CoordPeerRecord =
            serde_json::from_value(peer.clone()).map_err(|e| e.to_string())?;
        Ok(bound_coord_peer_record(record))
    }

    fn cached_session(&self, wire: &str) -> Option<CoordSession> {
        let guard = SESSIONS.lock().ok()?;
        let (session, until) = guard.as_ref()?.get(&(self.base.clone(), wire.to_string()))?;
        (Instant::now() < *until).then(|| session.clone())
    }

    fn store_session(&self, wire: &str, entry: Option<(CoordSession, Duration)>) {
        let Ok(mut guard) = SESSIONS.lock() else {
            return;
        };
        let map = guard.get_or_insert_default();
        let key = (self.base.clone(), wire.to_string());
        match entry {
            Some((session, ttl)) => map.insert(key, (session, Instant::now() + ttl)),
            None => map.remove(&key),
        };
    }

    /// Prove the identity to coord and remember the token it gives.
    fn sign_in(&self, ident: &DecryptedIdentity, wire: &str) -> Result<CoordSession, CoordError> {
        let ch_url = format!("{}/v1/session/challenge", self.base);
        let body = serde_json::json!({ "identity_wire": wire });
        let resp = self
            .send_with_transport_retry(|http| self.with_headers(http.post(&ch_url)).json(&body))?;
        if matches!(resp.status().as_u16(), 404 | 405) {
            self.store_session(wire, Some((CoordSession::Unsupported, UNSUPPORTED_RETRY)));
            return Ok(CoordSession::Unsupported);
        }
        let ch = read_session_reply(resp)?;
        let nonce_hex = ch["nonce_hex"].as_str().ok_or("missing nonce_hex")?;
        let nonce = parse_coord_nonce32(nonce_hex)?;
        let sig = sign_coord_message(ident, &session_challenge_bytes(&nonce, wire))?;
        let reply = self.post_json(
            &format!("{}/v1/session", self.base),
            &serde_json::json!({
                "identity_wire": wire,
                "nonce_hex": nonce_hex,
                "signature_hex": hex::encode(sig),
            }),
        );
        let reply = match reply {
            Ok(v) => v,
            // Two requests that sign in at once share a nonce; the other one may have won.
            Err(e) => return self.cached_session(wire).ok_or(e),
        };
        let token = reply["token"].as_str().ok_or("missing token")?;
        if token.is_empty() || token.len() > 1024 || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("session token invalid".into());
        }
        let secs = reply["expires_in_secs"].as_u64().unwrap_or(0).min(86_400);
        let session = CoordSession::Token(token.to_string());
        // Renew a little early.
        let ttl = Duration::from_secs(secs.saturating_sub(60));
        self.store_session(wire, Some((session.clone(), ttl)));
        Ok(session)
    }

    /// Send as `ident`. `build` gets whether a session goes with the request. A refused session
    /// (coord restarted, or began to require one) is replaced once.
    fn send_signed_in(
        &self,
        ident: &DecryptedIdentity,
        build: impl Fn(&reqwest::blocking::Client, bool) -> reqwest::blocking::RequestBuilder,
    ) -> Result<reqwest::blocking::Response, CoordError> {
        let wire = normalize_contact_identity_wire(&ident.identity_wire())?;
        let cached = self.cached_session(&wire);
        let fresh = cached.is_none();
        let session = match cached {
            Some(s) => s,
            None => self.sign_in(ident, &wire)?,
        };
        let send = |session: &CoordSession| {
            self.send_with_transport_retry(|http| match session {
                CoordSession::Token(t) => self.with_headers(build(http, true)).bearer_auth(t),
                CoordSession::Unsupported => self.with_headers(build(http, false)),
            })
        };
        let resp = send(&session)?;
        if resp.status().as_u16() != 401 || fresh {
            return Ok(resp);
        }
        self.store_session(&wire, None);
        Ok(send(&self.sign_in(ident, &wire)?)?)
    }

    /// Like [`Self::bridge_pending`], but a coord that can keeps the question open until there is an
    /// offer. Only over an HTTP/2 connection that is already there: another one would be taken up by
    /// the question, and could be dead for a long time unnoticed. `None` if that did not work.
    pub fn bridge_pending_open(&self, ident: &DecryptedIdentity) -> Option<serde_json::Value> {
        let wire = normalize_contact_identity_wire(&ident.identity_wire()).ok()?;
        let Some(CoordSession::Token(token)) = self.cached_session(&wire) else {
            return None;
        };
        let url = format!("{}/v1/bridge/pending?wait={}", self.base, OFFER_WAIT.as_secs());
        let resp = self.ask_warm(crate::reachability::way(&self.host), OFFER_WAIT, &|http| {
            self.with_headers(http.get(&url)).bearer_auth(&token)
        })?;
        if !resp.status().is_success() {
            return None;
        }
        serde_json::from_str(&read_coord_http_body(resp).ok()?).ok()
    }

    /// Call offers waiting for this identity.
    pub fn bridge_pending(&self, ident: &DecryptedIdentity) -> Result<serde_json::Value, CoordError> {
        let url = format!("{}/v1/bridge/pending", self.base);
        let wire = normalize_contact_identity_wire(&ident.identity_wire())?;
        let named = format!(
            "{url}?identity_wire={}",
            crate::identity::percent_encode_uri_component(&wire)
        );
        let resp = self.send_signed_in(ident, |http, signed_in| {
            http.get(if signed_in { &url } else { &named })
        })?;
        let status = resp.status();
        let body = read_coord_http_body(resp)?;
        if !status.is_success() {
            let text = format!("bridge pending HTTP {status}: {}", truncate_body(&body));
            return Err(CoordError::refused(status, text));
        }
        Ok(serde_json::from_str(&body).map_err(|e| e.to_string())?)
    }

    /// Whether this identity is signed in.
    pub(crate) fn is_signed_in(&self, ident: &DecryptedIdentity) -> bool {
        normalize_contact_identity_wire(&ident.identity_wire())
            .is_ok_and(|wire| matches!(self.cached_session(&wire), Some(CoordSession::Token(_))))
    }

    /// The servers that carry calls and their UDP ports. None where coord knows only itself.
    pub fn relays(&self, ident: &DecryptedIdentity) -> Result<Vec<(String, u16)>, CoordError> {
        let url = format!("{}/v1/relays", self.base);
        let resp = self.send_signed_in(ident, |http, _| http.get(&url))?;
        let status = resp.status();
        let body = read_coord_http_body(resp)?;
        if status.as_u16() == 404 {
            return Ok(Vec::new());
        }
        if !status.is_success() {
            return Err(CoordError::refused(status, format!("relays HTTP {status}")));
        }
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let place = |p: &serde_json::Value| {
            Some((p["url"].as_str()?.to_string(), u16::try_from(p["udp_port"].as_u64()?).ok()?))
        };
        Ok(v["relays"].as_array().into_iter().flatten().filter_map(place).collect())
    }

    pub fn heartbeat(&self, ident: &DecryptedIdentity) -> Result<CoordPeerRecord, CoordError> {
        let wire = normalize_contact_identity_wire(&ident.identity_wire())?;
        let url = format!("{}/v1/heartbeat", self.base);
        let resp = self.send_signed_in(ident, |http, _| {
            http.post(&url)
                .json(&serde_json::json!({ "public_key_hex": wire }))
        })?;
        let status = resp.status();
        let body = read_coord_http_body(resp)?;
        if !status.is_success() {
            return Err(CoordError::refused(status, format!("heartbeat HTTP {status}")));
        }
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let peer = v.get("peer").ok_or("heartbeat response missing peer")?;
        let record: CoordPeerRecord =
            serde_json::from_value(peer.clone()).map_err(|e| e.to_string())?;
        Ok(bound_coord_peer_record(record))
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    pub fn post_json(
        &self,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, CoordError> {
        let resp =
            self.send_with_transport_retry(|http| self.with_headers(http.post(url)).json(body))?;
        let status = resp.status();
        let body = read_coord_http_body(resp)?;
        if !status.is_success() {
            let text = format!("POST {url} HTTP {status}: {}", truncate_body(&body));
            return Err(CoordError::refused(status, text));
        }
        Ok(serde_json::from_str(&body).map_err(|e| e.to_string())?)
    }

    /// Ask, as `ident`, how to reach `identity_wire`.
    pub fn lookup(
        &self,
        ident: &DecryptedIdentity,
        identity_wire: &str,
    ) -> Result<CoordPeerRecord, CoordError> {
        let pk = normalize_contact_identity_wire(identity_wire)?;
        let encoded = crate::identity::percent_encode_uri_component(&pk);
        let url = format!("{}/v1/peers/{}", self.base, encoded);
        let resp = self.send_signed_in(ident, |http, _| http.get(&url))?;
        let status = resp.status();
        let body = read_coord_http_body(resp)?;
        if !status.is_success() {
            let text = format!("lookup HTTP {status}: {}", truncate_body(&body));
            return Err(CoordError::refused(status, text));
        }
        let record: CoordPeerRecord =
            serde_json::from_str(&body).map_err(|e| {
                format!("lookup JSON parse: {e} (body: {})", truncate_body(&body))
            })?;
        Ok(bound_coord_peer_record(record))
    }
}

fn read_session_reply(resp: reqwest::blocking::Response) -> Result<serde_json::Value, CoordError> {
    let status = resp.status();
    let body = read_coord_http_body(resp)?;
    if !status.is_success() {
        let text = format!("session HTTP {status}: {}", truncate_body(&body));
        return Err(CoordError::refused(status, text));
    }
    Ok(serde_json::from_str(&body).map_err(|e| e.to_string())?)
}

fn read_coord_http_body(resp: reqwest::blocking::Response) -> Result<String, String> {
    if let Some(len) = resp.content_length() {
        if len > MAX_COORD_HTTP_BODY_BYTES as u64 {
            return Err(format!(
                "coord HTTP body Content-Length {len} exceeds {MAX_COORD_HTTP_BODY_BYTES}"
            ));
        }
    }
    let bytes = resp.bytes().map_err(|e| e.to_string())?;
    if bytes.len() > MAX_COORD_HTTP_BODY_BYTES {
        return Err(format!(
            "coord HTTP body {} bytes exceeds {MAX_COORD_HTTP_BODY_BYTES}",
            bytes.len()
        ));
    }
    String::from_utf8(bytes.to_vec()).map_err(|e| format!("coord HTTP body utf8: {e}"))
}

fn parse_coord_nonce32(hex_s: &str) -> Result<[u8; 32], String> {
    let t = hex_s.trim();
    if t.len() != 64 {
        return Err("nonce must be 32 bytes hex".into());
    }
    let bytes = hex::decode(t).map_err(|e| e.to_string())?;
    bytes
        .try_into()
        .map_err(|_| "nonce must be 32 bytes hex".to_string())
}

/// Swarm / relay worker should call [`crate::wan_coord::set_local_relay_circuit_listening`].
fn retain_wan_relay_listen_setter_for_linker() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _api: fn(bool) = crate::wan_coord::set_local_relay_circuit_listening;
    });
}

fn truncate_body(body: &str) -> String {
    let t = body.trim();
    if t.chars().count() <= 120 {
        t.to_string()
    } else {
        format!("{}…", t.chars().take(120).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_http_client, why_unreachable, bound_coord_peer_record, coord_effective_insecure_tls, parse_coord_nonce32,
        truncate_body, validate_ip_hint, validate_register_endpoints, CoordEndpoint,
        CoordHttpClient, CoordPeerRecord, MAX_COORD_HTTP_BODY_BYTES, MAX_COORD_PEER_ENDPOINTS,
        CALL_ASK_AGAIN, WARM_ANSWER_WAIT, ws_refusal_status,
    };
    use std::io::{BufRead, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    /// Answers every request on a connection, and counts the connections. Silent once told so.
    fn counting_server() -> (String, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let connections = Arc::new(AtomicUsize::new(0));
        let old_are_silent = Arc::new(AtomicBool::new(false));
        let (count, silent) = (Arc::clone(&connections), Arc::clone(&old_are_silent));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let first = count.fetch_add(1, Ordering::SeqCst) == 0;
                let silent = Arc::clone(&silent);
                std::thread::spawn(move || {
                    let mut lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
                    let mut out = stream;
                    while let Some(Ok(line)) = lines.next() {
                        if line.is_empty() && !(first && silent.load(Ordering::SeqCst)) {
                            let body = r#"{"database":true}"#;
                            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}", body.len());
                            let _ = write!(out, "{head}\r\n\r\n{body}");
                        }
                    }
                });
            }
        });
        (base, connections, old_are_silent)
    }

    #[test]
    fn a_refusing_server_is_told_from_a_silent_one() {
        // Else the port just closed may become that of a counting server, which counts the visit.
        let _no_counting_server = crate::coord_runtime::lookup_backoff_test_lock();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let http = build_http_client("localhost", false, None, true).unwrap();
        let err = http.get(format!("https://{closed}/health")).send().unwrap_err();
        assert!(why_unreachable(&err).contains("connection refused"), "{err:?}");
    }

    #[test]
    fn requests_share_a_connection_until_it_is_dead() {
        let _no_network_change = crate::coord_runtime::lookup_backoff_test_lock();
        let (base, connections, old_are_silent) = counting_server();
        let ask = || CoordHttpClient::new(&base, false).unwrap().health();
        assert_eq!(ask(), Ok(true));
        // Before the first answer the address itself was tried as well.
        let made = connections.load(Ordering::SeqCst);
        assert_eq!(ask(), Ok(true));
        assert_eq!(ask(), Ok(true));
        assert_eq!(connections.load(Ordering::SeqCst), made, "the same connection");

        old_are_silent.store(true, Ordering::SeqCst);
        let began = Instant::now();
        assert_eq!(ask(), Ok(true), "a dead connection is replaced");
        assert!(began.elapsed() < WARM_ANSWER_WAIT + Duration::from_secs(2));
        assert_eq!(connections.load(Ordering::SeqCst), made + 1);
        assert_eq!(ask(), Ok(true));
        assert_eq!(connections.load(Ordering::SeqCst), made + 1);
    }

    #[test]
    fn an_error_knows_what_coord_answered() {
        let _no_network_change = crate::coord_runtime::lookup_backoff_test_lock();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
            while lines.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
            let answer = "HTTP/1.1 429 Too Many Requests\r\ncontent-length: 3\r\n\r\n404";
            stream.write_all(answer.as_bytes()).unwrap();
            // Closes the port as well: the next request finds nobody.
        });
        let client = CoordHttpClient::new(&base, false).unwrap();
        let ask = || client.post_json(&format!("{base}/v1/404"), &serde_json::json!({}));
        assert_eq!(ask().unwrap_err().status, Some(429));
        server.join().unwrap();
        let unreachable = ask().unwrap_err();
        assert!(unreachable.to_string().contains("404"), "{unreachable}");
        assert_eq!(unreachable.status, None);
    }

    #[test]
    fn only_the_status_of_a_refused_websocket_counts() {
        use tokio_tungstenite::tungstenite;
        let refused = tungstenite::http::Response::builder().status(401).body(None).unwrap();
        let refused = tungstenite::Error::Http(Box::new(refused));
        assert_eq!(ws_refusal_status(&format!("wss handshake: {refused}")), Some(401));
        for err in [
            "tcp 127.0.0.1:40379: Connection refused (os error 111)",
            "tcp [2401:db8::1]:443: Network is unreachable (os error 101)",
            "HTTP error: ",
        ] {
            assert_eq!(ws_refusal_status(err), None, "{err}");
        }
    }

    #[test]
    fn a_request_of_a_call_does_not_wait_for_a_silent_connection() {
        let _no_network_change = crate::coord_runtime::lookup_backoff_test_lock();
        let (base, connections, old_are_silent) = counting_server();
        let client = CoordHttpClient::new(&base, false).unwrap();
        let url = format!("{base}/health");
        let ask = || {
            let began = Instant::now();
            let answer = client.ask_in_call(&|http| http.get(&url), super::CALL_ASK_AGAIN);
            assert!(answer.is_ok_and(|a| a.status().is_success()));
            began.elapsed()
        };
        // The connection falls silent right after it was made, with the request on it.
        old_are_silent.store(true, Ordering::SeqCst);
        assert!((CALL_ASK_AGAIN..WARM_ANSWER_WAIT).contains(&ask()));
        assert_eq!(connections.load(Ordering::SeqCst), 2);
        assert!(ask() < CALL_ASK_AGAIN, "the connection that answered is kept");
        assert_eq!(connections.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_kept_connection_that_fell_silent_holds_up_a_call_only_briefly() {
        let _no_network_change = crate::coord_runtime::lookup_backoff_test_lock();
        let (base, connections, old_are_silent) = counting_server();
        let client = CoordHttpClient::new(&base, false).unwrap();
        let url = format!("{base}/health");
        // Not as in a call: on a busy machine that could already make a second connection.
        let first = client.ask(&|http| http.get(&url), true).ok().unwrap();
        // As the app does: only a connection whose answer was read to its end is used again.
        first.text().unwrap();
        old_are_silent.store(true, Ordering::SeqCst);
        let began = Instant::now();
        assert!(client.ask_in_call(&|http| http.get(&url), super::CALL_ASK_AGAIN).is_ok());
        assert!((CALL_ASK_AGAIN..WARM_ANSWER_WAIT).contains(&began.elapsed()));
        assert_eq!(connections.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn parse_coord_nonce32_rejects_wrong_length() {
        assert!(parse_coord_nonce32("ab").is_err());
        assert!(parse_coord_nonce32(&"a".repeat(128)).is_err());
        assert!(parse_coord_nonce32(&"g".repeat(64)).is_err());
        assert_eq!(parse_coord_nonce32(&"ab".repeat(32)).unwrap().len(), 32);
    }

    #[test]
    fn coord_http_body_cap_is_one_mib() {
        assert_eq!(MAX_COORD_HTTP_BODY_BYTES, 1024 * 1024);
    }

    #[test]
    fn https_coord_base_disables_insecure_tls_flag() {
        assert!(!coord_effective_insecure_tls("https://coord.ghalbol.com", true));
        assert!(!coord_effective_insecure_tls("HTTPS://10.0.0.1:8443", true));
        assert!(coord_effective_insecure_tls("http://127.0.0.1:8765", true));
        assert!(!coord_effective_insecure_tls("http://127.0.0.1:8765", false));
    }

    #[test]
    fn register_endpoints_rejects_empty_and_oversized() {
        assert!(validate_register_endpoints(&[]).is_err());
        let many: Vec<CoordEndpoint> = (0..=MAX_COORD_PEER_ENDPOINTS)
            .map(|i| CoordEndpoint {
                scheme: "tcp".into(),
                host: format!("203.0.113.{i}"),
                port: 4001,
            })
            .collect();
        assert!(validate_register_endpoints(&many).is_err());
        assert!(validate_register_endpoints(&many[..MAX_COORD_PEER_ENDPOINTS]).is_ok());
    }

    #[test]
    fn ip_hint_length_bounded() {
        assert!(validate_ip_hint(Some(&"203.0.113.1"), "ipv4").is_ok());
        let long = "x".repeat(65);
        assert!(validate_ip_hint(Some(&long), "ipv4").is_err());
    }

    #[test]
    fn lookup_peer_record_endpoints_are_capped() {
        let endpoints: Vec<CoordEndpoint> = (0..32)
            .map(|i| CoordEndpoint {
                scheme: "tcp".into(),
                host: format!("203.0.113.{i}"),
                port: 4001,
            })
            .collect();
        let record = bound_coord_peer_record(CoordPeerRecord {
            public_key_hex: "ab".repeat(32),
            endpoints,
            transport_capabilities: Vec::new(),
            ipv6: None,
            ipv4: None,
            last_heartbeat_unix_ms: 0,
        });
        assert_eq!(record.endpoints.len(), MAX_COORD_PEER_ENDPOINTS);
    }

    #[test]
    fn truncate_body_never_panics_on_utf8() {
        let s = "é".repeat(200);
        let out = truncate_body(&s);
        assert!(out.chars().count() <= 121);
    }
}
