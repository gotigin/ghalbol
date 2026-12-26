//! Coord bridge client for WAN call byte relay.

use crate::coord::CoordHttpClient;
use crate::p2p::native_log;

#[derive(Clone, Debug)]
pub struct BridgeRequestResult {
    pub bridge_id: String,
    pub token: String,
    pub meeting: Meeting,
}

/// Where the two sides of a bridge connect to.
#[derive(Clone, Debug)]
pub struct Meeting {
    pub connect_url: String,
    /// Not coord itself, but another of our servers.
    pub elsewhere: bool,
    /// Coord knows other servers and can send both of us there.
    pub others: bool,
    /// The server also passes on this bridge's media over UDP, on this port.
    pub relay_udp_port: Option<u16>,
    /// The server saves traffic, see [`crate::call_servers::video_limit_bps`].
    pub video_kbps: Option<u32>,
}

impl Meeting {
    /// From an answer of the coord at `coord_base`.
    pub(crate) fn read(answer: &serde_json::Value, coord_base: &str) -> Result<Self, String> {
        let connect_url = answer["connect_url"].as_str().ok_or("missing connect_url")?.trim();
        validate_bridge_connect_url(connect_url, coord_base)?;
        let video_kbps = answer["video_kbps"].as_u64();
        Ok(Self {
            connect_url: connect_url.to_string(),
            elsewhere: !crate::call_servers::same_server(connect_url, coord_base),
            others: answer["others"].as_bool().unwrap_or(false),
            relay_udp_port: relay_udp_port(answer),
            video_kbps: video_kbps.and_then(|k| u32::try_from(k).ok()),
        })
    }
}

/// Match coord `handle_bridge_socket` query limits.
pub(crate) const MAX_BRIDGE_CONNECT_ID_LEN: usize = 64;
pub(crate) const MAX_BRIDGE_CONNECT_TOKEN_LEN: usize = 128;
const MAX_BRIDGE_CONNECT_URL_LEN: usize = 2048;

pub(crate) fn validate_bridge_id(id: &str) -> Result<(), String> {
    let t = id.trim();
    if t.is_empty() || t.len() > MAX_BRIDGE_CONNECT_ID_LEN {
        return Err("bridge_id invalid".into());
    }
    if !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("bridge_id invalid".into());
    }
    Ok(())
}

/// Servers without the UDP relay do not name a port.
fn relay_udp_port(answer: &serde_json::Value) -> Option<u16> {
    let port = answer.get("relay_udp_port")?.as_u64()?;
    u16::try_from(port).ok().filter(|p| *p != 0)
}

pub(crate) fn validate_bridge_token(token: &str) -> Result<(), String> {
    let t = token.trim();
    if t.is_empty() || t.len() > MAX_BRIDGE_CONNECT_TOKEN_LEN {
        return Err("token invalid".into());
    }
    if !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("token invalid".into());
    }
    Ok(())
}

/// `connect_url` from coord: ws(s), bounded, on the same host as `coord_base` (the coord that
/// answered) or on another of our call servers, and allowed by the build profile — a coord can never
/// send a client to a stranger.
fn validate_bridge_connect_url(url: &str, coord_base: &str) -> Result<(), String> {
    let t = url.trim();
    if t.is_empty() || t.len() > MAX_BRIDGE_CONNECT_URL_LEN {
        return Err("connect_url invalid".into());
    }
    if !(t.starts_with("wss://") || t.starts_with("ws://")) {
        return Err("connect_url must be ws(s)".into());
    }
    crate::endpoint_guard::check_bridge_connect_url(t, coord_base)
}

pub fn bridge_request(
    client: &CoordHttpClient,
    ident: &crate::DecryptedIdentity,
    peer_identity_wire: &str,
    call_id: &str,
) -> Result<BridgeRequestResult, crate::coord::CoordError> {
    let caller = crate::identity::normalize_identity_wire(&ident.identity_wire())?;
    let ch_url = format!("{}/v1/bridge/challenge", client.base_url());
    let ch: serde_json::Value = client.post_json(
        &ch_url,
        &serde_json::json!({ "caller_identity_wire": caller }),
    )?;
    let nonce_hex = ch["nonce_hex"].as_str().ok_or("missing nonce_hex")?;
    let nonce = parse_bridge_nonce32(nonce_hex)?;
    let peer = crate::identity::normalize_identity_wire(peer_identity_wire)?;
    if caller.eq_ignore_ascii_case(&peer) {
        return Err("bridge caller and peer must differ".into());
    }
    let call_id = call_id.trim();
    if call_id.is_empty() || call_id.len() > 128 {
        return Err("call_id invalid".into());
    }
    let msg = bridge_request_bytes(&nonce, &caller, &peer, call_id);
    let sig = crate::coord_register_auth::sign_coord_message(ident, &msg)?;
    let url = format!("{}/v1/bridge/request", client.base_url());
    let resp: serde_json::Value = client.post_json(
        &url,
        &serde_json::json!({
            "caller_identity_wire": caller,
            // Same normalization as the signed challenge bytes (coord re-normalizes too).
            "peer_identity_wire": peer,
            "call_id": call_id,
            "nonce_hex": nonce_hex,
            "signature_hex": hex::encode(sig),
        }),
    )?;
    native_log::info(
        "bridge",
        format!(
            "bridge request ok bridge_id={}",
            resp["bridge_id"].as_str().unwrap_or("?")
        ),
    );
    let bridge_id = resp["bridge_id"].as_str().ok_or("missing bridge_id")?;
    let token = resp["token"].as_str().ok_or("missing token")?;
    validate_bridge_id(bridge_id)?;
    validate_bridge_token(token)?;
    Ok(BridgeRequestResult {
        bridge_id: bridge_id.to_string(),
        token: token.to_string(),
        meeting: Meeting::read(&resp, client.base_url())?,
    })
}

fn parse_bridge_nonce32(hex_s: &str) -> Result<[u8; 32], String> {
    let t = hex_s.trim();
    if t.len() != 64 {
        return Err("nonce must be 32 bytes hex".into());
    }
    let bytes = hex::decode(t).map_err(|e| e.to_string())?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "nonce must be 32 bytes hex".to_string())?;
    Ok(arr)
}

fn bridge_request_bytes(nonce: &[u8; 32], caller: &str, peer: &str, call_id: &str) -> Vec<u8> {
    format!(
        "ghalbol:bridge:request:v1\n{}\n{}\n{}\n{}",
        hex::encode(nonce),
        caller.trim().to_ascii_lowercase(),
        peer.trim().to_ascii_lowercase(),
        call_id.trim()
    )
    .into_bytes()
}

#[cfg(test)]
pub(crate) fn bridge_request_bytes_for_test(
    nonce: &[u8; 32],
    caller: &str,
    peer: &str,
    call_id: &str,
) -> Result<Vec<u8>, String> {
    let caller = crate::identity::normalize_identity_wire(caller)?;
    let peer = crate::identity::normalize_identity_wire(peer)?;
    Ok(bridge_request_bytes(&nonce, &caller, &peer, call_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use secp256k1::Secp256k1;
    use sha2::{Digest, Sha256};

    #[test]
    fn parse_bridge_nonce32_rejects_wrong_length() {
        assert!(parse_bridge_nonce32("ab").is_err());
        assert!(parse_bridge_nonce32(&"a".repeat(128)).is_err());
        assert!(parse_bridge_nonce32(&"g".repeat(64)).is_err());
        let ok = parse_bridge_nonce32(&"ab".repeat(32)).unwrap();
        assert_eq!(ok.len(), 32);
    }

    #[test]
    fn validate_bridge_credentials_match_coord_connect() {
        let id64 = "a".repeat(64);
        assert!(validate_bridge_id(&id64).is_ok());
        assert!(validate_bridge_id(&format!("{id64}x")).is_err());
        assert!(validate_bridge_id("not-hex").is_err());

        let tok64 = "b".repeat(64);
        assert!(validate_bridge_token(&tok64).is_ok());
        assert!(validate_bridge_token(&"c".repeat(128)).is_ok());
        assert!(validate_bridge_token(&"d".repeat(129)).is_err());
        assert!(validate_bridge_token("zz").is_err());

        let coord = "https://coord";
        assert!(validate_bridge_connect_url("wss://coord/v1/bridge/connect", coord).is_ok());
        assert!(validate_bridge_connect_url("ftp://x", coord).is_err());
        // A coord may only hand out its own host for the byte bridge.
        assert!(validate_bridge_connect_url("wss://elsewhere/v1/bridge/connect", coord).is_err());
    }

    #[test]
    fn bridge_request_bytes_match_coord_normalization() {
        let secp = Secp256k1::new();
        let sk = secp256k1::SecretKey::from_byte_array([11u8; 32]).expect("sk");
        let bare = hex::encode(sk.public_key(&secp).serialize());
        let callee_prefixed = format!("secp256k1:{bare}");
        let nonce = [9u8; 32];
        let call_id = "call-x";
        let from_bare =
            bridge_request_bytes_for_test(&nonce, &bare, &callee_prefixed, call_id).unwrap();
        let from_upper = bridge_request_bytes_for_test(
            &nonce,
            &bare.to_uppercase(),
            &callee_prefixed,
            call_id,
        )
        .unwrap();
        assert_eq!(from_bare, from_upper);
        let expected = format!(
            "ghalbol:bridge:request:v1\n{}\n{}\n{}\n{}",
            hex::encode(nonce),
            bare,
            bare,
            call_id
        );
        assert_eq!(from_bare, expected.as_bytes());
        let hash = Sha256::digest(&from_bare);
        let digest = secp256k1::Message::from_digest(hash.into());
        assert!(secp
            .verify_ecdsa(
                digest,
                &secp.sign_ecdsa(digest, &sk),
                &sk.public_key(&secp)
            )
            .is_ok());
    }
}
