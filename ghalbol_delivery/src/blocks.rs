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
/// Messages deleted at once. Others wait for the mailbox meanwhile, and each can be large.
const DELETED_AT_ONCE: i64 = 50;
/// A notice to a contact is never larger.
const MAX_NOTICE_BYTES: i64 = 16 * 1024;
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

    /// Save a block. From then on the account gets and sends nothing; [`Self::forget_blocked`]
    /// deletes what is left of it. False if the account was blocked before; the first block stays.
    pub(crate) fn block_account(&self, block: &AccountBlock) -> Result<bool> {
        let wire = &block.identity_wire;
        Ok(self.conn()?.execute(
            "INSERT OR IGNORE INTO blocked_accounts (key_hash, identity_wire, at_ms, signature_hex)
             VALUES (?1, ?2, ?3, ?4)",
            params![key_hash(wire), wire, block.at_ms, block.signature_hex],
        )? == 1)
    }

    /// Delete everything of blocked accounts but the block: messages from and for them, the records
    /// of delivered ones, wake-up addresses. Only the notices to contacts stay until they are
    /// fetched, one for each (`notice_id` in the app). Bounded; returns how many messages went, 0
    /// when nothing is left. Runs again and again, so a restart in between leaves nothing behind.
    pub(crate) fn forget_blocked(&self) -> Result<usize> {
        let conn = self.conn()?;
        conn.prepare_cached(
            "DELETE FROM wake_addresses WHERE identity_wire IN (SELECT identity_wire FROM blocked_accounts)",
        )?
        .execute([])?;
        let mut stmt = conn.prepare_cached(
            "DELETE FROM pending_messages WHERE rowid IN (
                SELECT m.rowid FROM blocked_accounts b CROSS JOIN pending_messages m
                    ON m.recipient_wire = b.identity_wire
                UNION ALL
                SELECT m.rowid FROM blocked_accounts b CROSS JOIN pending_messages m
                    ON m.sender_wire = b.identity_wire
                    WHERE NOT (m.state = 'queued' AND m.size_bytes <= ?2
                               AND m.message_id = 'blocked-' || substr(m.recipient_wire, -24))
                LIMIT ?1
             )",
        )?;
        Ok(stmt.execute([DELETED_AT_ONCE, MAX_NOTICE_BYTES])?)
    }

    /// [`Self::forget_blocked`] until nothing is left. Others get their turn in between.
    pub(crate) fn forget_all_blocked(&self) -> Result<()> {
        while self.forget_blocked()? > 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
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
    fn a_block_deletes_everything_of_the_account_and_nothing_of_others() {
        let store = store();
        let friend = format!("ed25519:{}", "ab".repeat(32));
        let notice = format!("blocked-{}", &friend[friend.len() - 24..]);
        for n in 0..120 {
            send(&store, "stolen", "other", &format!("scam{n}")).unwrap();
            send(&store, "friend", "stolen", &format!("waiting{n}")).unwrap();
        }
        send(&store, "stolen", &friend, &notice).unwrap();
        send(&store, "stolen", &friend, "blocked-somebody").unwrap();
        send(&store, "stolen", "other", "done").unwrap();
        store.ack_deliver("other", "done", "stolen").unwrap();
        send(&store, "friend", "stolen", "fetched").unwrap();
        store.ack_deliver("stolen", "fetched", "friend").unwrap();
        send(&store, "friend", "other", "theirs").unwrap();
        send(&store, "friend", "other", "theirs-done").unwrap();
        store.ack_deliver("other", "theirs-done", "friend").unwrap();
        store.keep_wake_address("stolen", "phone").unwrap();
        store.keep_wake_address("friend", "another").unwrap();

        store.forget_all_blocked().unwrap();
        let rows = || -> Vec<(String, String)> {
            let conn = store.conn().unwrap();
            let mut all = conn.prepare("SELECT sender_wire, message_id FROM pending_messages ORDER BY 1, 2").unwrap();
            all.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
        };
        assert_eq!(rows().len(), 246, "nobody is blocked");

        assert!(store.block_account(&block("stolen")).unwrap());
        assert!(!store.block_account(&block("stolen")).unwrap(), "only the first one counts");
        assert_eq!(store.forget_blocked().unwrap(), 50, "others don't wait for all of it");
        // The rest after a restart, as the sweeper does it.
        store.forget_all_blocked().unwrap();
        let row = |from: &str, id: &str| (from.to_string(), id.to_string());
        let others = [row("friend", "theirs"), row("friend", "theirs-done")];
        assert_eq!(rows(), [&others[..], &[row("stolen", &notice)]].concat());
        assert!(store.wake_addresses("stolen").unwrap().is_empty());
        assert_eq!(store.wake_addresses("friend").unwrap(), ["another"]);

        // Fetched, the notice goes as well.
        store.ack_deliver(&friend, &notice, "stolen").unwrap();
        store.forget_all_blocked().unwrap();
        assert_eq!(rows(), others);

        for (from, to) in [("stolen", "friend"), ("friend", "stolen")] {
            assert!(matches!(send(&store, from, to, "later"), Err(DeliveryError::AccountBlocked(_))));
        }
        send(&store, "friend", "other", "later").unwrap();
    }

    #[test]
    fn a_question_says_only_how_a_hash_begins() {
        let store = store();
        for n in 0..30 {
            store.block_account(&block(&format!("account{n}"))).unwrap();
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
