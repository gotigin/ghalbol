//! WAN call bridge — outbound WSS client (coord pairs opaque bytes).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls_with_config, client_async_with_config,
    tungstenite::Message,
};

use super::bridge_client::{
    validate_bridge_id, validate_bridge_token, BridgeRequestResult, Meeting,
};
use super::types::session_peer_from_identity_wire;
use super::peer_session::{PeerSessionRegistry, start_session_io};
use super::session::SessionState;
use super::types::{GossipChatEvent, SessionPeer};
use crate::coord::CoordHttpClient;
use crate::coord_dial::{coord_dial_tcp_targets, forget_answers, parse_coord_authority};
use crate::p2p::native_log;
use crate::reachability::{self, Way};

/// Coord client for bridge HTTP: the live coord list (already policy-filtered), else the
/// development-only `GHALBOL_COORD_URL` / `GHALBOL_COORD_BASE` overrides (ignored in production).
pub(crate) fn bridge_coord_client() -> Result<CoordHttpClient, String> {
    use crate::endpoint_guard::override_env;
    let base = crate::coord_runtime::coord_base_urls()
        .into_iter()
        .next()
        .or_else(|| override_env("GHALBOL_COORD_URL").or_else(|| override_env("GHALBOL_COORD_BASE")))
        .ok_or_else(|| "coord URL not configured".to_string())?;
    let insecure = crate::coord_runtime::coord_insecure_tls()
        || override_env("GHALBOL_COORD_INSECURE_TLS")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    CoordHttpClient::new(&base, insecure)
}

/// Coord returns `https://…/v1/bridge/connect`; tungstenite needs `wss://`.
fn bridge_ws_url(connect_url: &str, bridge_id: &str, token: &str, near: Option<&str>) -> String {
    let base = connect_url.trim().trim_end_matches('/');
    let path = base.split('?').next().unwrap_or(base);
    let ws = if let Some(rest) = path.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = path.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        path.to_string()
    };
    let bid = crate::identity::percent_encode_uri_component(bridge_id.trim());
    let tok = crate::identity::percent_encode_uri_component(token.trim());
    let near = near.map(|n| format!("&near={}", crate::identity::percent_encode_uri_component(n)));
    format!("{ws}?bridge_id={bid}&token={tok}{}", near.unwrap_or_default())
}

/// Callee-side bridge notification from `GET /v1/bridge/pending`.
#[derive(Clone, Debug)]
pub struct BridgePendingItem {
    pub bridge_id: String,
    pub call_id: String,
    pub caller_identity_wire: String,
    pub token: String,
    pub meeting: Meeting,
}

const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
/// To another server than coord. After that the bridge is asked for again and stays on coord.
/// Tor needs a few seconds for every connection.
const WS_CONNECT_TIMEOUT_TOR: Duration = Duration::from_secs(30);
const WS_CONNECT_TIMEOUT_ELSEWHERE: Duration = Duration::from_secs(5);
const WS_DIAL_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(4);
/// Match coord `MAX_WS_MESSAGE_BYTES` — drop hostile frames before duplex fill.
const MAX_BRIDGE_CLIENT_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// Pathological `pending` arrays must not allocate unbounded BridgePendingItem rows.
const MAX_BRIDGE_PENDING_ITEMS: usize = 64;

/// Between the session and the WebSocket. Small: what is in it can neither be overtaken by voice
/// nor be seen as waiting.
const BRIDGE_PIPE_BYTES: usize = 4 * 1024;

fn bridge_ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_BRIDGE_CLIENT_FRAME_BYTES))
        .max_frame_size(Some(MAX_BRIDGE_CLIENT_FRAME_BYTES))
}

type BridgeWs = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn try_open_bridge_ws_dial(url: &str, dial: &str) -> Result<BridgeWs, String> {
    let req = url
        .into_client_request()
        .map_err(|e| format!("bridge ws request: {e}"))?;
    let stream = TcpStream::connect(dial)
        .await
        .map_err(|e| format!("tcp {dial}: {e}"))?;
    super::peer_session::tune_for_calls(&stream);
    let cfg = Some(bridge_ws_config());
    let tls = url.trim().starts_with("wss://");
    if tls {
        let (ws, _) = client_async_tls_with_config(req, stream, cfg, None)
            .await
            .map_err(|e| format!("wss handshake: {e}"))?;
        Ok(ws)
    } else {
        let (ws, _) = client_async_with_config(req, MaybeTlsStream::Plain(stream), cfg)
            .await
            .map_err(|e| format!("ws handshake: {e}"))?;
        Ok(ws)
    }
}

async fn open_bridge_ws_on(way: Way, url: &str) -> Result<BridgeWs, String> {
    let cfg = Some(bridge_ws_config());
    let ws = match way {
        Way::Unnamed(addr) => {
            reachability::upgrade_unnamed(url, reachability::dial_unnamed(addr).await?, cfg).await?
        }
        Way::Tor(socks) => {
            let tcp = reachability::dial_tor(url, socks).await?;
            reachability::upgrade(url, tcp, cfg).await?
        }
        Way::Direct => return Err("no other way".into()),
    };
    if let Some(tcp) = tcp_of(&ws) {
        super::peer_session::tune_for_calls(tcp);
    }
    native_log::info("bridge", format!("wss connected, {way:?}"));
    Ok(ws)
}

/// The server's address on this way, if it may be told: see [`open_bridge_ws`].
fn server_on(way: Way) -> Option<SocketAddr> {
    match way {
        Way::Unnamed(addr) => Some(addr),
        _ => None,
    }
}

fn tcp_of(ws: &BridgeWs) -> Option<&TcpStream> {
    match ws.get_ref() {
        MaybeTlsStream::Plain(tcp) => Some(tcp),
        MaybeTlsStream::Rustls(tls) => Some(tls.get_ref().0),
        _ => None,
    }
}

/// Dial LAN / loopback overrides before public DNS (home hairpin breaks calls otherwise).
///
/// Also returns the server's address, but not when the way there hides ours (SOCKS): then nothing
/// else may go to the server directly either.
async fn open_bridge_ws(url: &str, meeting: &Meeting) -> Result<(BridgeWs, Option<SocketAddr>), String> {
    let (longest, elsewhere) = match meeting.elsewhere {
        true => (WS_CONNECT_TIMEOUT_ELSEWHERE, true),
        false if reachability::tor_in_use().is_some() => (WS_CONNECT_TIMEOUT_TOR, false),
        false => (WS_CONNECT_TIMEOUT, false),
    };
    let opened = tokio::time::timeout(longest, dial_bridge_ws(url, elsewhere))
        .await
        .unwrap_or_else(|_| Err("timed out".to_string()));
    if opened.is_err() && elsewhere {
        crate::call_servers::note_failed(url);
    }
    opened
}

async fn dial_bridge_ws(
    url: &str,
    elsewhere: bool,
) -> Result<(BridgeWs, Option<SocketAddr>), String> {
    let (host, port) = parse_coord_authority(
        &url
            .trim()
            .replacen("wss://", "https://", 1)
            .replacen("ws://", "http://", 1),
    )?;
    let way = reachability::way(&host);
    if way != Way::Direct {
        match open_bridge_ws_on(way, url).await {
            Ok(ws) => return Ok((ws, server_on(way))),
            Err(e) => native_log::info("bridge", format!("{way:?} failed ({e}); trying direct")),
        }
    }
    let mut last = "bridge: no dial candidates".to_string();
    let name = host.clone();
    let targets = tokio::task::spawn_blocking(move || coord_dial_tcp_targets(&name, port))
        .await
        .map_err(|e| format!("bridge addresses: {e}"))?;
    for dial in targets {
        match tokio::time::timeout(WS_DIAL_ATTEMPT_TIMEOUT, try_open_bridge_ws_dial(url, &dial)).await
        {
            Ok(Ok(ws)) => {
                native_log::info("bridge", format!("wss connected dial={dial}"));
                reachability::direct_works(&host);
                let server = tcp_of(&ws).and_then(|tcp| tcp.peer_addr().ok());
                return Ok((ws, server));
            }
            Ok(Err(e)) => {
                last = e;
                forget_answers();
                native_log::debug("bridge", format!("wss dial miss dial={dial}: {last}"));
            }
            Err(_) => {
                forget_answers();
                last = format!(
                    "dial={dial}: timed out after {}s",
                    WS_DIAL_ATTEMPT_TIMEOUT.as_secs()
                );
                native_log::debug("bridge", format!("wss dial miss {last}"));
            }
        }
    }
    // One of the other servers may just be down: that says nothing about the way to coord.
    if elsewhere {
        return Err(last);
    }
    if reachability::on_direct_transport_failed_async(last.clone(), Some(host.clone())).await {
        match reachability::other_way_async(host.clone(), port).await {
            Ok(way) => match open_bridge_ws_on(way, url).await {
                Ok(ws) => {
                    reachability::took(&host, port, way);
                    return Ok((ws, server_on(way)));
                }
                Err(e) => last = e,
            },
            Err(e) => native_log::warn("reachability", format!("bridge: {e}")),
        }
    }
    Err(last)
}

/// Both were sent to another server and did not meet there. A new bridge without `near` stays here.
pub(crate) const NOT_THERE: &str = "no session on the other call server";
/// How long the peer may take to come to the other server.
const ELSEWHERE_LIMIT: Duration = Duration::from_secs(8);
/// How long the peer may take to come to coord, like the handshake after it.
const PLACE_LIMIT: Duration = Duration::from_secs(20);

/// What to say as `near` on a bridge to `peer`: nothing to a person who may not see our address,
/// because which server is picked tells roughly where we are.
pub(crate) fn near_for(session: &SessionState, peer: &str) -> Option<String> {
    session.may_show_address_to(peer).then(crate::call_servers::near).flatten()
}

async fn open_bridge(
    bridge: &BridgeRequestResult,
    near: Option<&str>,
) -> Result<(BridgeWs, Option<SocketAddr>), String> {
    let url = bridge_ws_url(&bridge.meeting.connect_url, &bridge.bridge_id, &bridge.token, near);
    open_bridge_ws(&url, &bridge.meeting).await.map_err(|msg| {
        if crate::coord::ws_refusal_status(&msg) == Some(400) {
            format!(
                "bridge ws connect: {msg} (nginx must proxy Upgrade/Connection for /v1/bridge/connect — see ghalbol_coord/deploy/nginx-coord.conf)"
            )
        } else {
            format!("bridge ws connect: {msg}")
        }
    })
}

/// Coord says where the two meet as soon as both are there. `None`: here.
async fn place_to_meet(ws: &mut BridgeWs, coord: &str) -> Result<Option<BridgeRequestResult>, String> {
    let said = tokio::time::timeout(PLACE_LIMIT, async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(said))) => return Ok(said),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return Err("bridge ended before the peer came".to_string()),
            }
        }
    })
    .await
    .map_err(|_| "peer did not come to the bridge".to_string())??;
    read_place(&said, coord)
}

fn read_place(said: &str, coord: &str) -> Result<Option<BridgeRequestResult>, String> {
    let said: serde_json::Value = serde_json::from_str(said).map_err(|e| format!("bridge place: {e}"))?;
    if said == "here" {
        return Ok(None);
    }
    let there = &said["there"];
    let text = |key: &str| there[key].as_str().ok_or("bridge place incomplete");
    let (bridge_id, token) = (text("bridge_id")?, text("token")?);
    validate_bridge_id(bridge_id)?;
    validate_bridge_token(token)?;
    let meeting = Meeting::read(there, coord)?;
    Ok(Some(BridgeRequestResult { bridge_id: bridge_id.into(), token: token.into(), meeting }))
}

/// Open bridge WSS and run Noise+mux (same as LAN) over relayed binary frames.
///
/// Both peers dial **outbound** WSS to coord (docs), but Noise XX still needs asymmetric
/// roles: **caller = initiator**, **callee = responder**.
///
/// `near`: how far away our servers are ([`crate::call_servers::near`]), if the peer may learn
/// roughly where we are. Then coord may send both of us to another one.
pub async fn connect_bridge_session(
    registry: Arc<PeerSessionRegistry>,
    session: Arc<SessionState>,
    identity: crate::DecryptedIdentity,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
    peer_wire: SessionPeer,
    mut bridge: BridgeRequestResult,
    noise_initiator: bool,
    near: Option<String>,
) -> Result<(), String> {
    native_log::info(
        "bridge",
        format!(
            "wss connecting peer={} bridge_id={} noise={}",
            peer_wire,
            bridge.bridge_id,
            if noise_initiator {
                "initiator"
            } else {
                "responder"
            }
        ),
    );
    let near = near.filter(|_| bridge.meeting.others && !bridge.meeting.elsewhere);
    let (mut ws, mut server) = open_bridge(&bridge, near.as_deref()).await?;
    if near.is_some() {
        if let Some(there) = place_to_meet(&mut ws, &bridge.meeting.connect_url).await? {
            native_log::info("bridge", format!("both go to {}", there.meeting.connect_url));
            let _ = ws.close(None).await;
            (ws, server) = open_bridge(&there, None).await.map_err(|e| {
                native_log::warn("bridge", format!("other call server: {e}"));
                NOT_THERE.to_string()
            })?;
            bridge = there;
        }
    }
    crate::call_servers::note_limit(&peer_wire, bridge.meeting.video_kbps);
    // Filled once this bridge carries the session. When both sides ask for one at the same moment,
    // the relay must not be the one of the bridge that is given up.
    let relay = Arc::new(std::sync::Mutex::new(None));
    let relay_of_bridge = Arc::clone(&relay);
    let (mut ws_write, mut ws_read) = ws.split();

    let (noise_io, bridge_io) = tokio::io::duplex(BRIDGE_PIPE_BYTES);
    let (mut bridge_read, mut bridge_write) = tokio::io::split(bridge_io);

    let relay_ws_in = tokio::spawn(async move {
        // Given back when the bridge ends.
        let _relay = relay_of_bridge;
        while let Some(msg) = ws_read.next().await {
            match msg {
                Ok(Message::Binary(b)) if b.is_empty() => continue,
                Ok(Message::Binary(b)) if b.len() > MAX_BRIDGE_CLIENT_FRAME_BYTES => {
                    native_log::warn(
                        "bridge",
                        format!("dropping oversized bridge frame ({} bytes)", b.len()),
                    );
                    break;
                }
                Ok(Message::Binary(b)) => {
                    if bridge_write.write_all(&b).await.is_err() {
                        break;
                    }
                }
                Ok(Message::Close(_)) | Err(_) => break,
                _ => {}
            }
        }
        let _ = bridge_write.shutdown().await;
    });

    let relay_ws_out = tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        loop {
            match bridge_read.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if ws_write
                        .send(Message::Binary(buf[..n].to_vec().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = ws_write.close().await;
    });

    let reg_watch = Arc::clone(&registry);
    let peer_watch = peer_wire.clone();
    let (read, write) = tokio::io::split(noise_io);
    let start = start_session_io(
        registry,
        session,
        identity,
        events_tx,
        peer_wire,
        noise_initiator,
        false,
        None,
        read,
        write,
    );
    // One of the two may not get through to another server.
    let started = match bridge.meeting.elsewhere {
        true => tokio::time::timeout(ELSEWHERE_LIMIT, start).await.unwrap_or(false),
        false => start.await,
    };

    if !started || !reg_watch.has_session(&peer_watch) {
        relay_ws_in.abort();
        relay_ws_out.abort();
        let why = if bridge.meeting.elsewhere { NOT_THERE } else { "bridge noise session not established" };
        return Err(why.into());
    }
    if server.is_none() {
        crate::call_way::note_session(&peer_watch, crate::call_way::CallWay::HiddenRoute);
    }
    if let Some((server, port)) = server.zip(bridge.meeting.relay_udp_port) {
        let server = SocketAddr::new(server.ip(), port);
        let held = crate::call_relay::hold(&peer_watch, server, &bridge.bridge_id, &bridge.token);
        *relay.lock().unwrap_or_else(|e| e.into_inner()) = Some(held);
    }

    Ok(())
}

const MAX_BRIDGE_CALL_ID_LEN: usize = 128;

/// Parse and validate one coord `pending` row (unit-tested; HTTP poll uses this).
/// `coord_base` is the coord the row came from: its `connect_url` must name the same host.
pub(crate) fn bridge_pending_item_from_json(
    item: &serde_json::Value,
    coord_base: &str,
) -> Option<BridgePendingItem> {
    let bridge_id = item.get("bridge_id")?.as_str()?;
    let call_id = item.get("call_id")?.as_str()?;
    let caller_identity_wire = item.get("caller_identity_wire")?.as_str()?;
    let token = item.get("token")?.as_str()?;
    validate_bridge_id(bridge_id).ok()?;
    validate_bridge_token(token).ok()?;
    let meeting = Meeting::read(item, coord_base)
        .inspect_err(|e| native_log::warn("bridge", format!("pending bridge dropped: {e}")))
        .ok()?;
    let call_id = call_id.trim();
    if call_id.is_empty() || call_id.len() > MAX_BRIDGE_CALL_ID_LEN {
        return None;
    }
    if caller_identity_wire.is_empty() || caller_identity_wire.len() > 192 {
        return None;
    }
    let caller_identity_wire =
        session_peer_from_identity_wire(caller_identity_wire).ok()?;
    Some(BridgePendingItem {
        bridge_id: bridge_id.trim().to_string(),
        call_id: call_id.to_string(),
        caller_identity_wire,
        token: token.trim().to_string(),
        meeting,
    })
}

/// Ask coord for inbound bridge pairing (callee role). Blocking HTTP, for up to half a minute where
/// coord keeps the question open. Also returns whether it did, so that the next can follow at once.
///
/// `may_wait`: the question may stay open until there is an offer.
pub fn poll_bridge_pending_blocking(
    identity: &crate::DecryptedIdentity,
    may_wait: bool,
) -> Result<(Vec<BridgePendingItem>, bool), String> {
    let client = bridge_coord_client()?;
    let v = match may_wait.then(|| client.bridge_pending_open(identity)).flatten() {
        Some(v) => v,
        None => client.bridge_pending(identity)?,
    };
    let waited = v["waited"].as_bool().unwrap_or(false);
    let mut out = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    if let Some(items) = v.get("pending").and_then(|x| x.as_array()) {
        for item in items.iter().take(MAX_BRIDGE_PENDING_ITEMS) {
            let Some(parsed) = bridge_pending_item_from_json(item, client.base_url()) else {
                continue;
            };
            if !seen_ids.insert(parsed.bridge_id.clone()) {
                continue;
            }
            out.push(parsed);
        }
    }
    Ok((out, waited))
}

/// Accept a pending bridge as callee (opens outbound WSS + Noise **responder**).
pub async fn accept_bridge_pending(
    registry: Arc<PeerSessionRegistry>,
    session: Arc<SessionState>,
    identity: crate::DecryptedIdentity,
    events_tx: std::sync::mpsc::Sender<GossipChatEvent>,
    caller_wire: SessionPeer,
    pending: BridgePendingItem,
) -> Result<(), String> {
    let near = near_for(&session, &caller_wire);
    let bridge = BridgeRequestResult {
        bridge_id: pending.bridge_id,
        token: pending.token,
        meeting: pending.meeting,
    };
    connect_bridge_session(
        registry,
        session,
        identity,
        events_tx,
        caller_wire,
        bridge,
        false, // callee = Noise responder
        near,
    )
    .await
}

/// Turn an offered bridge down: a bridge ends for both sides when one of them leaves it.
pub async fn decline_bridge_pending(pending: BridgePendingItem) {
    let url = bridge_ws_url(&pending.meeting.connect_url, &pending.bridge_id, &pending.token, None);
    if let Ok((mut ws, _)) = open_bridge_ws(&url, &pending.meeting).await {
        let _ = ws.close(None).await;
    }
}

/// Request coord bridge when LAN path is unavailable for WAN calls.
pub fn bridge_request_for_call(
    peer_identity_wire: &str,
    call_id: &str,
) -> Result<BridgeRequestResult, String> {
    let ident = crate::session_runtime::unlocked_identity_clone()?;
    let client = bridge_coord_client()?;
    let ask = || {
        super::bridge_client::bridge_request(&client, &ident, peer_identity_wire, call_id)
    };
    // A request that went out twice (`CoordHttpClient::ask_in_call`) is refused the second time,
    // and the first answer may be lost. The new one takes the place of that bridge.
    let answer = ask().or_else(|e| if e.status == Some(401) { ask() } else { Err(e) });
    Ok(answer?)
}

#[cfg(test)]
mod tests {
    use super::{
        bridge_pending_item_from_json, bridge_ws_config, bridge_ws_url,
        MAX_BRIDGE_CLIENT_FRAME_BYTES, MAX_BRIDGE_PENDING_ITEMS,
    };

    #[test]
    fn bridge_ws_url_converts_https_to_wss() {
        let u = bridge_ws_url(
            "https://coord.ghalbol.com:8443/v1/bridge/connect",
            "bid",
            "tok", None
        );
        assert_eq!(
            u,
            "wss://coord.ghalbol.com:8443/v1/bridge/connect?bridge_id=bid&token=tok"
        );
    }

    #[test]
    fn bridge_ws_url_keeps_wss() {
        let u = bridge_ws_url(
            "wss://coord.ghalbol.com:8443/v1/bridge/connect",
            "bid",
            "tok", None
        );
        assert_eq!(
            u,
            "wss://coord.ghalbol.com:8443/v1/bridge/connect?bridge_id=bid&token=tok"
        );
    }

    #[test]
    fn bridge_client_frame_and_pending_caps_match_policy() {
        assert_eq!(MAX_BRIDGE_CLIENT_FRAME_BYTES, 8 * 1024 * 1024);
        assert_eq!(MAX_BRIDGE_PENDING_ITEMS, 64);
        let cfg = bridge_ws_config();
        assert_eq!(cfg.max_message_size, Some(MAX_BRIDGE_CLIENT_FRAME_BYTES));
        assert_eq!(cfg.max_frame_size, Some(MAX_BRIDGE_CLIENT_FRAME_BYTES));
    }

    #[test]
    fn bridge_ws_url_strips_stale_query_and_percent_encodes() {
        let u = bridge_ws_url(
            "wss://coord/v1/bridge/connect?stale=1",
            "ab",
            "cd", None
        );
        assert_eq!(u, "wss://coord/v1/bridge/connect?bridge_id=ab&token=cd");
    }

    #[test]
    fn bridge_pending_item_from_json_normalizes_caller() {
        let secp = secp256k1::Secp256k1::new();
        let sk = secp256k1::SecretKey::from_byte_array([3u8; 32]).expect("sk");
        let bare = hex::encode(sk.public_key(&secp).serialize());
        let prefixed = format!("secp256k1:{bare}");
        let token = "c".repeat(64);
        let item = serde_json::json!({
            "bridge_id": "a".repeat(32),
            "call_id": "call-1",
            "caller_identity_wire": prefixed,
            "token": token,
            "connect_url": "wss://coord/v1/bridge/connect",
        });
        let coord = "https://coord";
        let parsed = bridge_pending_item_from_json(&item, coord).expect("parsed");
        assert_eq!(parsed.caller_identity_wire, bare);
        assert!(bridge_pending_item_from_json(&serde_json::json!({
            "bridge_id": "bad-id",
            "call_id": "x",
            "caller_identity_wire": bare,
            "token": token,
            "connect_url": "wss://coord/v1/bridge/connect",
        }), coord)
        .is_none());
        // A pending row pointing at another host is dropped.
        let mut elsewhere = item.clone();
        elsewhere["connect_url"] = serde_json::json!("wss://elsewhere/v1/bridge/connect");
        assert!(bridge_pending_item_from_json(&elsewhere, coord).is_none());
    }

    #[test]
    fn bridge_pending_item_rejects_token_over_coord_connect_limit() {
        let secp = secp256k1::Secp256k1::new();
        let sk = secp256k1::SecretKey::from_byte_array([4u8; 32]).expect("sk");
        let bare = hex::encode(sk.public_key(&secp).serialize());
        let long_token = "f".repeat(129);
        let item = serde_json::json!({
            "bridge_id": "a".repeat(32),
            "call_id": "call-1",
            "caller_identity_wire": bare,
            "token": long_token,
            "connect_url": "wss://coord/v1/bridge/connect",
        });
        assert!(bridge_pending_item_from_json(&item, "https://coord").is_none());
    }
}
