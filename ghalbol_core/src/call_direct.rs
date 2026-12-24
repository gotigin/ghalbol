//! Direct media path between two devices in a call: UDP hole punching, then QUIC.
//!
//! A call always starts on the connect session (often the coord bridge, which is one ordered TCP
//! stream: one lost packet holds up everything behind it). Once the call is answered, each side
//! sends its own addresses to the other in a sealed `ice` call signal. Both then send probes from
//! one UDP socket, which opens the way through home routers and mobile networks, and the fastest
//! address that answers carries a QUIC connection:
//!   - **video**: one QUIC stream per chunk, so a lost packet is resent without holding up others;
//!   - **voice**: QUIC datagrams (RFC 9221), each repeating the packet before it, so a single
//!     loss is not heard.
//!
//! Media is sealed end to end before it gets here. The TLS certificate is pinned to the
//! fingerprint in the sealed signal. When there is no direct path, or it breaks, media continues
//! on the connect session and another attempt follows. No third-party server is involved, so a
//! pair with neither IPv6 nor a shared local network stays on the bridge.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use quinn::{Connection, ConnectionError, Endpoint, EndpointConfig, TokioRuntime, VarInt};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;
use tokio::sync::watch;

use crate::call_media::{MediaCrypto, MediaFrame};
use crate::p2p::native_log;

/// Key of the offer inside the `ice` signal payload.
const OFFER_FIELD: &str = "direct_v1";
const MAX_ADDRS: usize = 8;
const PROBE_INTERVAL: Duration = Duration::from_millis(150);
/// After the first answer, wait this long for a faster address.
const GATHER: Duration = Duration::from_millis(200);
const PUNCH_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const OFFER_RESEND: Duration = Duration::from_secs(3);
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(60);
const STATS_PERIOD: Duration = Duration::from_secs(10);

const PING: u8 = 1;
const PONG: u8 = 2;
/// The connecting side has chosen this address.
const PICK: u8 = 3;
/// First bytes of the QUIC connection: proves that the connecting side is the caller's peer.
const HELLO: u8 = 4;

const STREAM_VIDEO: u8 = 2;
const MAX_STREAM: usize = 1 + crate::call_video::MAX_VIDEO_MEDIA_WIRE;
const ALPN: &[u8] = b"ghalbol-call/1";
/// Close code: the call has ended (not just this path).
const CLOSE_CALL_ENDED: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Offer {
    /// Attempt number: both sides work on the higher one.
    attempt: u32,
    addrs: Vec<SocketAddr>,
    cert_sha256: String,
}

struct Slot {
    peer: String,
    offer: watch::Sender<Option<Offer>>,
    link: Option<Arc<Link>>,
}

struct Link {
    conn: Connection,
    last_voice: Mutex<Vec<u8>>,
}

fn slots() -> &'static Mutex<HashMap<String, Slot>> {
    static SLOTS: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    SLOTS.get_or_init(Default::default)
}

/// An `ice` signal arrived for this call. Signals for calls we are not in are ignored.
pub fn on_signal(peer: &str, call_id: &str, payload: &serde_json::Value) {
    let Some(offer) = payload
        .get(OFFER_FIELD)
        .and_then(|v| serde_json::from_value::<Offer>(v.clone()).ok())
    else {
        return;
    };
    if let Ok(g) = slots().lock() {
        if let Some(slot) = g.get(call_id) {
            if crate::public_key_util::same_contact_pk(peer, &slot.peer) {
                slot.offer.send_if_modified(|cur| {
                    let changed = cur.as_ref() != Some(&offer);
                    *cur = Some(offer);
                    changed
                });
            }
        }
    }
}

fn link_for(call_id: &str) -> Option<Arc<Link>> {
    slots().lock().ok()?.get(call_id)?.link.clone()
}

fn set_link(call_id: &str, link: Option<Arc<Link>>) {
    if let Ok(mut g) = slots().lock() {
        if let Some(slot) = g.get_mut(call_id) {
            slot.link = link;
        }
    }
}

/// The call's media goes straight to the other device right now, not through the bridge.
pub fn is_direct(call_id: &str) -> bool {
    link_for(call_id).is_some()
}

/// Send one sealed media packet on the direct path. Gives it back when there is none.
pub async fn send(call_id: &str, video: bool, wire: Vec<u8>) -> Result<(), Vec<u8>> {
    let Some(link) = link_for(call_id) else {
        return Err(wire);
    };
    let sent = if video {
        send_video(&link.conn, &wire).await
    } else {
        let previous = link
            .last_voice
            .lock()
            .map(|mut last| std::mem::replace(&mut *last, wire.clone()))
            .unwrap_or_default();
        link.conn
            .send_datagram(pack_voice(&wire, &previous).into())
            .map_err(|e| e.to_string())
    };
    sent.map_err(|_| wire)
}

async fn send_video(conn: &Connection, wire: &[u8]) -> Result<(), String> {
    let mut s = conn.open_uni().await.map_err(|e| e.to_string())?;
    // The decoder needs frames in order: let older streams finish first.
    let _ = s.set_priority((s.id().index() as i32).wrapping_neg());
    s.write_all(&[STREAM_VIDEO])
        .await
        .map_err(|e| e.to_string())?;
    s.write_all(wire).await.map_err(|e| e.to_string())?;
    s.finish().map_err(|e| e.to_string())
}

/// `len(2 LE) || packet || previous packet`.
fn pack_voice(wire: &[u8], previous: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + wire.len() + previous.len());
    out.extend_from_slice(&(wire.len() as u16).to_le_bytes());
    out.extend_from_slice(wire);
    out.extend_from_slice(previous);
    out
}

/// Packets of one datagram, oldest first.
fn unpack_voice(datagram: &[u8]) -> Vec<Vec<u8>> {
    let Some((len, rest)) = datagram.split_first_chunk::<2>() else {
        return Vec::new();
    };
    let len = usize::from(u16::from_le_bytes(*len));
    if len > rest.len() {
        return Vec::new();
    }
    let (wire, previous) = rest.split_at(len);
    [previous, wire]
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// What the call provides to its direct path.
pub struct CallHooks {
    pub call_id: String,
    pub peer: String,
    /// Exactly one of the two sides connects.
    pub connects: bool,
    /// Key for one attempt's probes. Every attempt needs its own: packet counters restart.
    pub key: Box<dyn Fn(u32) -> Result<[u8; 32], String> + Send + Sync>,
    pub signal: Box<dyn Fn(serde_json::Value) + Send + Sync>,
    /// A sealed packet arrived (`true`: video).
    pub deliver: Arc<dyn Fn(bool, Vec<u8>) + Send + Sync>,
    pub ended: Box<dyn Fn() -> bool + Send + Sync>,
    /// The other side closed the path because the call is over.
    pub peer_ended: Box<dyn Fn() + Send + Sync>,
}

/// Keep a direct path up for as long as the call lasts.
pub async fn run(hooks: CallHooks) {
    let (offer_tx, mut offers) = watch::channel(None);
    if let Ok(mut g) = slots().lock() {
        g.insert(
            hooks.call_id.clone(),
            Slot {
                peer: hooks.peer.clone(),
                offer: offer_tx,
                link: None,
            },
        );
    }
    // Addresses go only to someone whose call is answered.
    while crate::call_state::is_dialing(&hooks.call_id) && !(hooks.ended)() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut attempt = 0;
    let mut retry = RETRY_FIRST;
    while !(hooks.ended)() {
        attempt = peer_attempt(&offers).max(attempt + 1);
        let started = Instant::now();
        let outcome = run_attempt(&hooks, attempt, &mut offers).await;
        set_link(&hooks.call_id, None);
        match outcome {
            Ok(End::Call) => break,
            Ok(End::PeerCall) => {
                (hooks.peer_ended)();
                break;
            }
            Err(e) => native_log::info(
                "call_direct",
                format!("call_id={} attempt {attempt}: {e}", hooks.call_id),
            ),
        }
        if started.elapsed() > RETRY_MAX {
            retry = RETRY_FIRST;
        }
        // Wait, unless the other side already started the next attempt.
        let until = Instant::now() + retry;
        while Instant::now() < until && peer_attempt(&offers) <= attempt && !(hooks.ended)() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        retry = (retry * 2).min(RETRY_MAX);
    }
    if let Ok(mut g) = slots().lock() {
        g.remove(&hooks.call_id);
    }
}

fn peer_attempt(offers: &watch::Receiver<Option<Offer>>) -> u32 {
    offers.borrow().as_ref().map_or(0, |o| o.attempt)
}

enum End {
    Call,
    PeerCall,
}

async fn run_attempt(
    hooks: &CallHooks,
    attempt: u32,
    offers: &mut watch::Receiver<Option<Offer>>,
) -> Result<End, String> {
    let mut probes = Probes::new(&(hooks.key)(attempt)?, hooks.connects);
    let (cert, key) = make_cert()?;
    let socket = bind_socket()?;
    let port = socket.local_addr().map_err(|e| e.to_string())?.port();
    let offer = Offer {
        attempt,
        addrs: local_addrs(port),
        cert_sha256: fingerprint(&cert),
    };
    let payload = serde_json::json!({ OFFER_FIELD: offer });
    let peer = loop {
        (hooks.signal)(payload.clone());
        let resend = Instant::now() + OFFER_RESEND;
        while Instant::now() < resend && peer_attempt(offers) < attempt && !(hooks.ended)() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if (hooks.ended)() {
            return Ok(End::Call);
        }
        let current = offers.borrow_and_update().clone();
        match current {
            Some(o) if o.attempt == attempt => break o,
            Some(o) if o.attempt > attempt => return Err("peer is on a newer attempt".into()),
            _ => {}
        }
    };
    let candidates = usable_addrs(&peer.addrs);
    let (socket, addr) = punch(socket, &mut probes, &candidates, hooks.connects)
        .await?
        .ok_or_else(|| format!("no direct path to {} address(es)", candidates.len()))?;
    let (endpoint, conn) = if hooks.connects {
        connect(socket, addr, &peer.cert_sha256, &mut probes).await?
    } else {
        accept(socket, cert, key, &probes).await?
    };
    native_log::info(
        "call_direct",
        format!(
            "connected call_id={} attempt={attempt} ipv6={} rtt_ms={}",
            hooks.call_id,
            matches!(addr.ip(), IpAddr::V6(v6) if v6.to_ipv4_mapped().is_none()),
            conn.rtt().as_millis()
        ),
    );
    set_link(
        &hooks.call_id,
        Some(Arc::new(Link {
            conn: conn.clone(),
            last_voice: Mutex::new(Vec::new()),
        })),
    );
    let end = receive(hooks, &conn, attempt, offers).await;
    if matches!(end, Ok(End::Call)) {
        conn.close(VarInt::from_u32(CLOSE_CALL_ENDED), b"");
    } else {
        conn.close(VarInt::from_u32(0), b"");
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), endpoint.wait_idle()).await;
    end
}

async fn receive(
    hooks: &CallHooks,
    conn: &Connection,
    attempt: u32,
    offers: &watch::Receiver<Option<Offer>>,
) -> Result<End, String> {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut stats_at = Instant::now();
    loop {
        let lost = tokio::select! {
            s = conn.accept_uni() => match s {
                Ok(mut s) => {
                    let deliver = Arc::clone(&hooks.deliver);
                    // Its own task: a stream waiting for a resend must not hold up the others.
                    tokio::spawn(async move {
                        if let Ok(data) = s.read_to_end(MAX_STREAM).await {
                            if let Some((&STREAM_VIDEO, wire)) = data.split_first() {
                                deliver(true, wire.to_vec());
                            }
                        }
                    });
                    continue;
                }
                Err(e) => e,
            },
            d = conn.read_datagram() => match d {
                Ok(d) => {
                    for wire in unpack_voice(&d) {
                        (hooks.deliver)(false, wire);
                    }
                    continue;
                }
                Err(e) => e,
            },
            _ = tick.tick() => {
                if (hooks.ended)() {
                    return Ok(End::Call);
                }
                if peer_attempt(offers) > attempt {
                    return Err("peer lost the path".into());
                }
                if stats_at.elapsed() >= STATS_PERIOD {
                    stats_at = Instant::now();
                    let p = conn.stats().path;
                    native_log::info(
                        "call_direct",
                        format!(
                            "path call_id={} rtt_ms={} sent={} lost={} cwnd={}",
                            hooks.call_id,
                            p.rtt.as_millis(),
                            p.sent_packets,
                            p.lost_packets,
                            p.cwnd
                        ),
                    );
                }
                continue;
            }
        };
        return match lost {
            ConnectionError::ApplicationClosed(c)
                if c.error_code == VarInt::from_u32(CLOSE_CALL_ENDED) =>
            {
                Ok(End::PeerCall)
            }
            e => Err(format!("path lost: {e}")),
        };
    }
}

/// Sealed probe packets: only the other side of this call can make or answer them.
struct Probes {
    crypto: MediaCrypto,
    seq: u64,
    epoch: Instant,
}

impl Probes {
    fn new(key: &[u8; 32], connects: bool) -> Self {
        Self {
            crypto: MediaCrypto::new(key, connects),
            seq: 0,
            epoch: Instant::now(),
        }
    }

    fn seal(&mut self, kind: u8, ts: u32) -> Vec<u8> {
        let frame = MediaFrame {
            seq: self.seq,
            ts,
            flags: kind,
            payload: Vec::new(),
        };
        self.seq += 1;
        self.crypto.seal(&frame).unwrap_or_default()
    }

    fn open(&self, wire: &[u8]) -> Option<(u8, u32)> {
        self.crypto.open(wire).ok().map(|f| (f.flags, f.ts))
    }

    fn now_ms(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32
    }
}

/// Probe until both sides agree on an address. `None`: nothing got through.
async fn punch(
    socket: StdUdpSocket,
    probes: &mut Probes,
    candidates: &[SocketAddr],
    connects: bool,
) -> Result<Option<(StdUdpSocket, SocketAddr)>, String> {
    let socket = UdpSocket::from_std(socket).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let mut tick = tokio::time::interval(PROBE_INTERVAL);
    let mut buf = [0u8; 2048];
    let mut best: Option<(u32, SocketAddr)> = None;
    let mut decide_at: Option<Instant> = None;
    let picked = loop {
        tokio::select! {
            _ = tick.tick() => {
                if started.elapsed() > PUNCH_TIMEOUT {
                    return Ok(None);
                }
                let ping = probes.seal(PING, probes.now_ms());
                for c in candidates {
                    let _ = socket.send_to(&ping, c).await;
                }
            }
            r = socket.recv_from(&mut buf) => {
                // Errors here are earlier probes bouncing back; the timeout ends the attempt.
                let Ok((n, from)) = r else { continue };
                match probes.open(&buf[..n]) {
                    Some((PING, ts)) => {
                        let pong = probes.seal(PONG, ts);
                        let _ = socket.send_to(&pong, from).await;
                    }
                    Some((PONG, ts)) if connects => {
                        let rtt = probes.now_ms().saturating_sub(ts);
                        if best.is_none_or(|(b, _)| rtt < b) {
                            best = Some((rtt, from));
                        }
                        decide_at.get_or_insert_with(|| Instant::now() + GATHER);
                    }
                    Some((PICK, _)) if !connects => break from,
                    _ => {}
                }
            }
            _ = tokio::time::sleep_until(decide_at.unwrap_or(started + PUNCH_TIMEOUT * 2).into()) => {
                if let Some((_, addr)) = best {
                    break addr;
                }
            }
        }
    };
    if connects {
        for _ in 0..5 {
            let pick = probes.seal(PICK, 0);
            let _ = socket.send_to(&pick, picked).await;
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
    let socket = socket.into_std().map_err(|e| e.to_string())?;
    Ok(Some((socket, picked)))
}

fn transport_config() -> quinn::TransportConfig {
    let mut t = quinn::TransportConfig::default();
    t.keep_alive_interval(Some(Duration::from_secs(1)));
    t.max_idle_timeout(Some(VarInt::from_u32(5_000).into()));
    // Probes just measured the way: the 333 ms default only delays the first resends.
    t.initial_rtt(Duration::from_millis(100));
    t.max_concurrent_uni_streams(VarInt::from_u32(1024));
    t.max_concurrent_bidi_streams(VarInt::from_u32(0));
    // Mobile links lose packets without being full; BBR does not slow down for that alone.
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    t
}

async fn connect(
    socket: StdUdpSocket,
    addr: SocketAddr,
    cert_sha256: &str,
    probes: &mut Probes,
) -> Result<(Endpoint, Connection), String> {
    let mut tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCert {
            sha256: cert_sha256.to_string(),
            provider: provider(),
        }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|e| e.to_string())?;
    let mut config = quinn::ClientConfig::new(Arc::new(tls));
    config.transport_config(Arc::new(transport_config()));
    let endpoint = Endpoint::new(
        EndpointConfig::default(),
        None,
        socket,
        Arc::new(TokioRuntime),
    )
    .map_err(|e| e.to_string())?;
    let connecting = endpoint
        .connect_with(config, addr, "ghalbol")
        .map_err(|e| e.to_string())?;
    let conn = tokio::time::timeout(CONNECT_TIMEOUT, connecting)
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|e| format!("connect: {e}"))?;
    let mut hello = conn.open_uni().await.map_err(|e| e.to_string())?;
    hello
        .write_all(&probes.seal(HELLO, 0))
        .await
        .map_err(|e| e.to_string())?;
    hello.finish().map_err(|e| e.to_string())?;
    Ok((endpoint, conn))
}

async fn accept(
    socket: StdUdpSocket,
    cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
    probes: &Probes,
) -> Result<(Endpoint, Connection), String> {
    let mut tls = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key.into())
        .map_err(|e| e.to_string())?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let tls = quinn::crypto::rustls::QuicServerConfig::try_from(tls).map_err(|e| e.to_string())?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(tls));
    config.transport_config(Arc::new(transport_config()));
    let endpoint = Endpoint::new(
        EndpointConfig::default(),
        Some(config),
        socket,
        Arc::new(TokioRuntime),
    )
    .map_err(|e| e.to_string())?;
    let conn = tokio::time::timeout(CONNECT_TIMEOUT, async {
        // A stranger's connection is dropped and the wait goes on.
        while let Some(incoming) = endpoint.accept().await {
            let Ok(conn) = incoming.await else { continue };
            let hello = async { conn.accept_uni().await.ok()?.read_to_end(256).await.ok() };
            let known = tokio::time::timeout(Duration::from_secs(2), hello)
                .await
                .ok()
                .flatten()
                .and_then(|h| probes.open(&h))
                .is_some_and(|(kind, _)| kind == HELLO);
            if known {
                return Ok(conn);
            }
        }
        Err("endpoint closed".to_string())
    })
    .await
    .map_err(|_| "peer did not connect".to_string())??;
    Ok((endpoint, conn))
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

fn make_cert() -> Result<(CertificateDer<'static>, PrivatePkcs8KeyDer<'static>), String> {
    let c = rcgen::generate_simple_self_signed(vec!["ghalbol".to_string()])
        .map_err(|e| format!("call certificate: {e}"))?;
    let key = PrivatePkcs8KeyDer::from(c.signing_key.serialize_der());
    Ok((c.cert.der().clone(), key))
}

fn fingerprint(cert: &CertificateDer<'_>) -> String {
    hex::encode(Sha256::digest(cert))
}

/// Accepts exactly the certificate whose fingerprint came in the sealed signal.
#[derive(Debug)]
struct PinnedCert {
    sha256: String,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl rustls::client::danger::ServerCertVerifier for PinnedCert {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if fingerprint(end_entity) == self.sha256 {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("not the peer's certificate".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// One socket for IPv4 and IPv6; IPv4 only where the system has no IPv6.
fn bind_socket() -> Result<StdUdpSocket, String> {
    use socket2::{Domain, Protocol, Socket, Type};
    let dual = || -> std::io::Result<StdUdpSocket> {
        let s = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
        s.set_only_v6(false)?;
        s.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)).into())?;
        Ok(s.into())
    };
    let socket = dual()
        .or_else(|_| StdUdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)))
        .map_err(|e| format!("udp bind: {e}"))?;
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(socket)
}

/// Our own addresses, the ones the system uses for the internet first. Nothing is sent.
fn local_addrs(port: u16) -> Vec<SocketAddr> {
    let mut ips: Vec<IpAddr> = Vec::new();
    for (bind, target) in [("[::]:0", "[2001:db8::1]:9"), ("0.0.0.0:0", "192.0.2.1:9")] {
        if let Ok(s) = StdUdpSocket::bind(bind) {
            if s.connect(target).is_ok() {
                ips.extend(s.local_addr().map(|a| a.ip()));
            }
        }
    }
    ips.extend(
        if_addrs::get_if_addrs()
            .unwrap_or_default()
            .iter()
            .map(|i| i.ip()),
    );
    let mut out: Vec<SocketAddr> = Vec::new();
    for ip in ips {
        let addr = SocketAddr::new(ip, port);
        if usable_ip(ip) && !out.contains(&addr) && out.len() < MAX_ADDRS {
            out.push(addr);
        }
    }
    out
}

fn usable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_link_local())
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unicast_link_local()
                || v6.to_ipv4_mapped().is_some())
        }
    }
}

/// The peer's addresses in the form our socket sends to.
fn usable_addrs(addrs: &[SocketAddr]) -> Vec<SocketAddr> {
    addrs
        .iter()
        .filter(|a| usable_ip(a.ip()) && a.port() != 0)
        .take(MAX_ADDRS)
        .map(|a| match a.ip() {
            IpAddr::V4(v4) => SocketAddr::new(v4.to_ipv6_mapped().into(), a.port()),
            IpAddr::V6(_) => *a,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_datagram_repeats_the_previous_packet() {
        assert_eq!(unpack_voice(&pack_voice(b"two", b"one")), vec![b"one".to_vec(), b"two".to_vec()]);
        assert_eq!(unpack_voice(&pack_voice(b"one", b"")), vec![b"one".to_vec()]);
        assert!(unpack_voice(&[9]).is_empty());
        assert!(unpack_voice(&[9, 0, 1]).is_empty());
    }

    #[test]
    fn only_routable_peer_addresses_are_probed() {
        let addrs: Vec<SocketAddr> = [
            "127.0.0.1:5",
            "[::1]:5",
            "224.0.0.1:5",
            "169.254.1.1:5",
            "192.168.1.4:0",
            "192.168.1.4:5",
            "[2001:db8::7]:5",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let got = usable_addrs(&addrs);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], "[::ffff:192.168.1.4]:5".parse().unwrap());
    }

    fn loopback(port: u16) -> Vec<SocketAddr> {
        vec![SocketAddr::new(Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(), port)]
    }

    async fn pair(pin: Option<&str>) -> Result<((Endpoint, Connection), (Endpoint, Connection)), String> {
        let key = [7u8; 32];
        let (a, b) = (bind_socket()?, bind_socket()?);
        let (pa, pb) = (a.local_addr().unwrap().port(), b.local_addr().unwrap().port());
        let (cert, cert_key) = make_cert()?;
        let pin = pin.map_or_else(|| fingerprint(&cert), str::to_string);
        let client = async {
            let mut probes = Probes::new(&key, true);
            let (s, addr) = punch(a, &mut probes, &loopback(pb), true).await?.ok_or("client punch")?;
            connect(s, addr, &pin, &mut probes).await
        };
        let server = async {
            let mut probes = Probes::new(&key, false);
            let (s, _) = punch(b, &mut probes, &loopback(pa), false).await?.ok_or("server punch")?;
            accept(s, cert, cert_key, &probes).await
        };
        let (c, s) = tokio::join!(client, server);
        Ok((c?, s?))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn punch_connect_and_carry_media() {
        let ((_ea, a), (_eb, b)) = pair(None).await.unwrap();
        send_video(&a, b"frame").await.unwrap();
        let got = b.accept_uni().await.unwrap().read_to_end(MAX_STREAM).await.unwrap();
        assert_eq!(got, b"\x02frame");
        b.send_datagram(pack_voice(b"voice", b"").into()).unwrap();
        assert_eq!(unpack_voice(&a.read_datagram().await.unwrap()), vec![b"voice".to_vec()]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn wrong_certificate_is_refused() {
        assert!(pair(Some("00")).await.is_err());
    }
}
