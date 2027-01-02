//! Accounts whose holder has blocked them for good (`docs/ACCOUNT_BLOCK.md`).
//!
//! A block is a short text signed with the account's own key. It counts whoever sends it, because
//! nobody without that key can make one, and it is never lifted.

use crate::auth::verify_signature;
use crate::error::{DeliveryError, Result};
use crate::identity::normalize_identity_wire;
use crate::store::MailboxStore;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A question with more accounts behind it is answered with "more": the app asks again with one
/// more character. Few enough that one answer stays small.
const MAX_BLOCKS_PER_START: usize = 20;
const MAX_STARTS: usize = 256;
/// Notices to contacts that stay in the mailbox when everything else from the account goes.
const MAX_KEPT: usize = 20_000;
const MAX_SIGNATURE_HEX: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccountBlock {
    pub identity_wire: String,
    pub at_ms: i64,
    pub signature_hex: String,
}

/// What the account's key signs.
pub fn account_block_bytes(at_ms: i64, identity_wire: &str) -> Vec<u8> {
    format!("ghalbol:account-block:v1\n{at_ms}\n{}", identity_wire.trim().to_ascii_lowercase()).into_bytes()
}

impl AccountBlock {
    /// A block in a frame, if the account's key signed it.
    pub(crate) fn signed_in(frame: &Value) -> Result<Self> {
        let text = |name: &str| {
            frame
                .get(name)
                .and_then(Value::as_str)
                .ok_or_else(|| DeliveryError::BadRequest(format!("missing {name}")))
        };
        let identity_wire = normalize_identity_wire(text("identity_wire")?)?;
        let at_ms = frame
            .get("at_ms")
            .and_then(Value::as_i64)
            .ok_or_else(|| DeliveryError::BadRequest("missing at_ms".into()))?;
        let signature_hex = text("signature_hex")?.to_ascii_lowercase();
        if signature_hex.len() > MAX_SIGNATURE_HEX {
            return Err(DeliveryError::BadRequest("signature too long".into()));
        }
        let signature = hex::decode(&signature_hex)
            .map_err(|_| DeliveryError::BadRequest("signature is not hex".into()))?;
        verify_signature(&identity_wire, &account_block_bytes(at_ms, &identity_wire), &signature)?;
        Ok(Self { identity_wire, at_ms, signature_hex })
    }
}

pub(crate) fn create_table(conn: &Connection, schema: &str) -> Result<()> {
    conn.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {schema}.blocked_accounts (
            key_hash TEXT PRIMARY KEY NOT NULL,
            identity_wire TEXT NOT NULL,
            at_ms INTEGER NOT NULL,
            signature_hex TEXT NOT NULL
         ) WITHOUT ROWID;"
    ))?;
    Ok(())
}

/// Apps ask by the first characters of this, so the question doesn't say whom they know.
fn key_hash(identity_wire: &str) -> String {
    hex::encode(Sha256::digest(identity_wire.as_bytes()))
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AccountBlock> {
    Ok(AccountBlock { identity_wire: r.get(0)?, at_ms: r.get(1)?, signature_hex: r.get(2)? })
}

pub(crate) fn block_of(conn: &Connection, identity_wire: &str) -> Result<Option<AccountBlock>> {
    let mut stmt = conn.prepare_cached(
        "SELECT identity_wire, at_ms, signature_hex FROM blocked_accounts WHERE key_hash = ?1",
    )?;
    Ok(stmt.query_row([key_hash(identity_wire)], row).optional()?)
}

/// Fails when the account is blocked.
pub(crate) fn refuse(conn: &Connection, identity_wire: &str) -> Result<()> {
    match block_of(conn, identity_wire)? {
        Some(block) => Err(DeliveryError::AccountBlocked(Box::new(block))),
        None => Ok(()),
    }
}

impl MailboxStore {
    pub fn account_block(&self, identity_wire: &str) -> Result<Option<AccountBlock>> {
        block_of(&*self.conn()?, identity_wire)
    }

    pub(crate) fn blocked_accounts(&self) -> Result<i64> {
        Ok(self.conn()?.query_row("SELECT COUNT(*) FROM blocked_accounts", [], |r| r.get(0))?)
    }

    /// Save a block. Whoever holds the key may have written what the account has in the mailbox, so
    /// that goes, except the messages in `keep`. What waits for the account stays until it expires.
    /// False if the account was blocked before; the first block stays as it is.
    pub(crate) fn block_account(&self, block: &AccountBlock, keep: &[String]) -> Result<bool> {
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let wire = &block.identity_wire;
        let new = tx.execute(
            "INSERT OR IGNORE INTO blocked_accounts (key_hash, identity_wire, at_ms, signature_hex)
             VALUES (?1, ?2, ?3, ?4)",
            params![key_hash(wire), wire, block.at_ms, block.signature_hex],
        )? == 1;
        if new {
            let keep = serde_json::to_string(keep).map_err(|e| DeliveryError::Internal(e.to_string()))?;
            tx.execute(
                "UPDATE pending_messages SET state = 'expired', envelope_blob = NULL, expired_at_ms = ?2
                 WHERE sender_wire = ?1 AND state = 'queued'
                   AND message_id NOT IN (SELECT value FROM json_each(?3))",
                params![wire, Self::now_ms(), keep],
            )?;
            tx.execute("DELETE FROM wake_addresses WHERE identity_wire = ?1", [wire])?;
        }
        tx.commit()?;
        Ok(new)
    }

    fn blocks_starting(&self, start: &str) -> Result<Vec<AccountBlock>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT identity_wire, at_ms, signature_hex FROM blocked_accounts
             WHERE key_hash >= ?1 AND key_hash < ?1 || 'g' ORDER BY key_hash LIMIT ?2",
        )?;
        let found = stmt.query_map(params![start, MAX_BLOCKS_PER_START as i64 + 1], row)?;
        Ok(found.collect::<rusqlite::Result<_>>()?)
    }
}

/// `account.find`: the blocked accounts behind each start of a hash.
pub(crate) fn find(store: &MailboxStore, frame: &Value) -> Result<Value> {
    let starts = frame
        .get("starts")
        .and_then(Value::as_array)
        .filter(|s| s.len() <= MAX_STARTS)
        .ok_or_else(|| DeliveryError::BadRequest("starts must be a short list".into()))?;
    let (mut blocks, mut more) = (Vec::new(), Vec::new());
    for start in starts {
        let start = start
            .as_str()
            .filter(|s| (2..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .ok_or_else(|| DeliveryError::BadRequest("a start is 2 to 64 hex characters".into()))?;
        let found = store.blocks_starting(start)?;
        if found.len() > MAX_BLOCKS_PER_START {
            more.push(start);
        } else {
            blocks.extend(found);
        }
    }
    Ok(json!({ "type": "account.find.ok", "blocks": blocks, "more": more }))
}

/// The messages that the blocking app wants to stay.
pub(crate) fn kept(frame: &Value) -> Result<Vec<String>> {
    let Some(list) = frame.get("keep") else {
        return Ok(Vec::new());
    };
    let list = list
        .as_array()
        .filter(|l| l.len() <= MAX_KEPT)
        .ok_or_else(|| DeliveryError::BadRequest("keep must be a list".into()))?;
    list.iter()
        .map(|id| {
            id.as_str()
                .filter(|id| id.len() <= 128)
                .map(str::to_string)
                .ok_or_else(|| DeliveryError::BadRequest("keep must be a list of message ids".into()))
        })
        .collect()
}

/// New blocks from one internet address. Anyone can make accounts and block them, which harms
/// nobody but would fill the list.
const BLOCKS_PER_ADDRESS: u32 = 10;
const BLOCKS_WINDOW: Duration = Duration::from_secs(3600);
const MAX_ADDRESSES: usize = 50_000;

#[derive(Default)]
pub struct BlockLimits(Mutex<HashMap<String, (Instant, u32)>>);

impl BlockLimits {
    pub(crate) fn allow(&self, address: &str) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= MAX_ADDRESSES {
            seen.retain(|_, (since, _)| since.elapsed() < BLOCKS_WINDOW);
            if seen.len() >= MAX_ADDRESSES && !seen.contains_key(address) {
                return false;
            }
        }
        let (since, count) = seen.entry(address.to_string()).or_insert((Instant::now(), 0));
        if since.elapsed() >= BLOCKS_WINDOW {
            (*since, *count) = (Instant::now(), 0);
        }
        *count += 1;
        *count <= BLOCKS_PER_ADDRESS
    }
}

/// Whose budget a connection counts for. nginx names the address; one household has a whole IPv6 /64.
pub(crate) fn caller_address(headers: &axum::http::HeaderMap) -> String {
    let raw = headers.get("x-real-ip").and_then(|v| v.to_str().ok()).unwrap_or("").trim();
    match raw.parse() {
        Ok(IpAddr::V6(ip)) if ip.to_ipv4_mapped().is_none() => format!("{:x?}", &ip.segments()[..4]),
        _ => raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeliveryConfig, PolicyLimits, ValidatedEnvelope};

    fn store() -> MailboxStore {
        MailboxStore::new(crate::db::open_memory().unwrap(), &DeliveryConfig::default())
    }

    fn block(wire: &str) -> AccountBlock {
        AccountBlock { identity_wire: wire.into(), at_ms: 5, signature_hex: "aa".into() }
    }

    fn send(store: &MailboxStore, from: &str, to: &str, id: &str) -> Result<()> {
        let envelope = ValidatedEnvelope {
            message_id: id.into(),
            sender_wire: from.into(),
            recipient_wire: to.into(),
            envelope_blob: "{}".into(),
            size_bytes: 2,
        };
        store.upload(envelope, 3600, &PolicyLimits::from_config(&DeliveryConfig::default())).map(|_| ())
    }

    #[test]
    fn a_block_ends_sending_and_keeps_what_waits_for_the_account() {
        let store = store();
        send(&store, "stolen", "friend", "scam").unwrap();
        send(&store, "stolen", "friend", "notice").unwrap();
        send(&store, "friend", "stolen", "waiting").unwrap();
        store.keep_wake_address("stolen", "phone").unwrap();

        assert!(store.block_account(&block("stolen"), &["notice".into()]).unwrap());
        assert!(!store.block_account(&block("stolen"), &[]).unwrap(), "only the first one counts");

        let waits = |who: &str| -> Vec<String> {
            store.pending_for_recipient(who).unwrap().into_iter().map(|(_, id, _)| id).collect()
        };
        assert_eq!(waits("friend"), ["notice"]);
        assert_eq!(waits("stolen"), ["waiting"]);
        assert!(store.wake_addresses("stolen").unwrap().is_empty());
        for (from, to) in [("stolen", "friend"), ("friend", "stolen")] {
            assert!(matches!(send(&store, from, to, "later"), Err(DeliveryError::AccountBlocked(_))));
        }
        send(&store, "friend", "other", "later").unwrap();
    }

    #[test]
    fn a_question_says_only_how_a_hash_begins() {
        let store = store();
        for n in 0..30 {
            store.block_account(&block(&format!("account{n}")), &[]).unwrap();
        }
        let hash = key_hash("account7");
        let ask = |start: &str| find(&store, &json!({ "starts": [start] })).unwrap();
        let wires = |answer: &Value| -> Vec<String> {
            answer["blocks"].as_array().unwrap().iter()
                .map(|b| b["identity_wire"].as_str().unwrap().to_string()).collect()
        };
        assert!(wires(&ask(&hash[..2])).contains(&"account7".to_string()));
        assert_eq!(wires(&ask(&hash)), ["account7"]);
        assert!(wires(&ask(&key_hash("nobody"))).is_empty());
        for bad in ["a", "AB", "zz", "a%"] {
            assert!(find(&store, &json!({ "starts": [bad] })).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_flood_from_one_address_stops() {
        let limits = BlockLimits::default();
        assert_eq!((0..50).filter(|_| limits.allow("one")).count(), BLOCKS_PER_ADDRESS as usize);
        assert!(limits.allow("another"));
    }
}
