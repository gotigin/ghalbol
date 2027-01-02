//! Accounts whose holder has blocked them for good (`docs/ACCOUNT_BLOCK.md`).
//!
//! A block is a short text signed with the account's own key. It counts whoever sends it, because
//! nobody without that key can make one, and it is never lifted.

use crate::auth::{decode_signature_hex, verify_identity_message};
use crate::error::{ApiResult, ServerError};
use crate::identity::{check_identity_param_len, normalize_identity_wire};
use crate::json_extract::ApiJson;
use crate::routes::RouteState;
use axum::extract::State;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What the account's key signs.
pub fn account_block_bytes(at_ms: i64, identity_wire: &str) -> Vec<u8> {
    format!("ghalbol:account-block:v1\n{at_ms}\n{}", identity_wire.trim().to_ascii_lowercase()).into_bytes()
}

/// Fails for a blocked account. Every request asks; the database answers by its primary key, so
/// that the list may grow.
pub(crate) fn refuse(conn: &Connection, wire: &str) -> ApiResult<()> {
    let mut stmt = conn.prepare_cached("SELECT 1 FROM blocked_accounts WHERE identity_wire = ?1")?;
    if stmt.exists([wire])? {
        return Err(ServerError::Forbidden("account blocked".into()));
    }
    Ok(())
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
    ApiJson(req): ApiJson<BlockRequest>,
) -> ApiResult<axum::Json<BlockResponse>> {
    check_identity_param_len(req.identity_wire.trim())?;
    let wire = normalize_identity_wire(&req.identity_wire)?;
    let signature = decode_signature_hex(&req.signature_hex)?;
    verify_identity_message(&wire, &account_block_bytes(req.at_ms, &wire), &signature)?;
    match state.app.presence.refuse_blocked(&wire) {
        Err(ServerError::Forbidden(_)) => return Ok(axum::Json(BlockResponse { ok: true })),
        other => other?,
    }
    let store = Arc::clone(&state.app.presence);
    let (saved, signature_hex) = (wire.clone(), hex::encode(signature));
    tokio::task::spawn_blocking(move || store.save_block(&saved, req.at_ms, &signature_hex))
        .await
        .map_err(|_| ServerError::Internal("internal error".into()))??;
    // After the list, so that no new call slips in behind it.
    state.app.bridge.end_all_of(&wire).await;
    tracing::info!("an account was blocked by its holder");
    Ok(axum::Json(BlockResponse { ok: true }))
}
