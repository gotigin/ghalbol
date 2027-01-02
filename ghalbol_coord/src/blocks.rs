//! Accounts whose holder has blocked them for good (`docs/ACCOUNT_BLOCK.md`).
//!
//! A block is a short text signed with the account's own key. It counts whoever sends it, because
//! nobody without that key can make one, and it is never lifted.

use crate::auth::{decode_signature_hex, verify_identity_message};
use crate::error::{ApiResult, ServerError};
use crate::identity::{check_identity_param_len, normalize_identity_wire};
use crate::json_extract::ApiJson;
use crate::limits::KeyedRateLimit;
use crate::routes::RouteState;
use axum::extract::State;
use axum::http::HeaderMap;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// New blocks from one internet address. Anyone can make accounts and block them, which harms
/// nobody but would fill the list.
const BLOCKS_PER_ADDRESS: u32 = 10;
const BLOCKS_WINDOW: Duration = Duration::from_secs(3600);

pub fn block_limiter() -> KeyedRateLimit {
    KeyedRateLimit::new(BLOCKS_PER_ADDRESS, BLOCKS_WINDOW, 50_000)
}

/// What the account's key signs.
pub fn account_block_bytes(at_ms: i64, identity_wire: &str) -> Vec<u8> {
    format!("ghalbol:account-block:v1\n{at_ms}\n{}", identity_wire.trim().to_ascii_lowercase()).into_bytes()
}

/// The blocked accounts, kept in memory because every request asks.
#[derive(Default)]
pub struct Blocks(RwLock<HashSet<String>>);

impl Blocks {
    pub(crate) fn load(conn: &Connection) -> Result<Self, ServerError> {
        let mut stmt = conn.prepare("SELECT identity_wire FROM blocked_accounts")?;
        let all = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(Self(RwLock::new(all)))
    }

    pub fn contains(&self, wire: &str) -> bool {
        self.0.read().unwrap_or_else(|e| e.into_inner()).contains(wire)
    }

    /// Fails for a blocked account.
    pub(crate) fn refuse(&self, wire: &str) -> ApiResult<()> {
        if self.contains(wire) {
            return Err(ServerError::Forbidden("account blocked".into()));
        }
        Ok(())
    }

    fn add(&self, wire: String) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).insert(wire);
    }
}

pub(crate) fn create_table(conn: &Connection) -> Result<(), ServerError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS blocked_accounts (
            identity_wire TEXT PRIMARY KEY NOT NULL,
            at_ms INTEGER NOT NULL,
            signature_hex TEXT NOT NULL
         );",
    )?;
    Ok(())
}

/// Save a block; the account is no longer in the list of who is online.
pub(crate) fn save(conn: &mut Connection, wire: &str, at_ms: i64, signature_hex: &str) -> Result<(), ServerError> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT OR IGNORE INTO blocked_accounts (identity_wire, at_ms, signature_hex) VALUES (?1, ?2, ?3)",
        params![wire, at_ms, signature_hex],
    )?;
    tx.execute("DELETE FROM peers WHERE public_key_hex = ?1", [wire])?;
    tx.commit()?;
    Ok(())
}

/// Whose budget a request counts for. nginx names the address; one household has a whole IPv6 /64.
fn caller_address(headers: &HeaderMap) -> String {
    let raw = headers.get("x-real-ip").and_then(|v| v.to_str().ok()).unwrap_or("").trim();
    match raw.parse() {
        Ok(IpAddr::V6(ip)) if ip.to_ipv4_mapped().is_none() => format!("{:x?}", &ip.segments()[..4]),
        _ => raw.to_string(),
    }
}

#[derive(Deserialize)]
pub struct BlockRequest {
    identity_wire: String,
    at_ms: i64,
    signature_hex: String,
}

#[derive(Serialize)]
pub struct BlockResponse {
    ok: bool,
}

pub async fn post_block(
    State(state): State<Arc<RouteState>>,
    headers: HeaderMap,
    ApiJson(req): ApiJson<BlockRequest>,
) -> ApiResult<axum::Json<BlockResponse>> {
    check_identity_param_len(req.identity_wire.trim())?;
    let wire = normalize_identity_wire(&req.identity_wire)?;
    if state.app.blocks.contains(&wire) {
        return Ok(axum::Json(BlockResponse { ok: true }));
    }
    let signature = decode_signature_hex(&req.signature_hex)?;
    verify_identity_message(&wire, &account_block_bytes(req.at_ms, &wire), &signature)?;
    if !state.block_limits.lock().await.allow(&caller_address(&headers)) {
        return Err(ServerError::RateLimited("too many blocks from this address".into()));
    }
    let store = Arc::clone(&state.app.presence);
    let (saved, signature_hex) = (wire.clone(), hex::encode(signature));
    tokio::task::spawn_blocking(move || store.save_block(&saved, req.at_ms, &signature_hex))
        .await
        .map_err(|_| ServerError::Internal("internal error".into()))??;
    state.app.blocks.add(wire.clone());
    // After the list, so that no new call slips in behind it.
    state.app.bridge.end_all_of(&wire).await;
    tracing::info!("an account was blocked by its holder");
    Ok(axum::Json(BlockResponse { ok: true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_household_has_one_budget() {
        let of = |ip: &str| {
            let mut headers = HeaderMap::new();
            headers.insert("x-real-ip", ip.parse().unwrap());
            caller_address(&headers)
        };
        assert_eq!(of("2001:db8:1:2::1"), of("2001:db8:1:2:ffff::9"));
        assert_ne!(of("2001:db8:1:2::1"), of("2001:db8:1:3::1"));
        assert_ne!(of("203.0.113.1"), of("203.0.113.2"));
    }
}
