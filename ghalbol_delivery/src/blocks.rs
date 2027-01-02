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
use std::time::Duration;

/// A question with more accounts behind it is answered with "more": the app asks again with one
/// more character. Few enough that one answer stays small.
const MAX_BLOCKS_PER_START: usize = 20;
const MAX_STARTS: usize = 256;
/// Messages deleted at once. Others wait for the mailbox meanwhile, and each can be large.
const DELETED_AT_ONCE: i64 = 50;
/// A notice to a contact is never larger.
const MAX_NOTICE_BYTES: i64 = 16 * 1024;
/// How long a fetched notice may stay.
const NOTICES_AGAIN_MS: i64 = 3600 * 1000;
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
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS {schema}.blocked_leftovers (
            identity_wire TEXT PRIMARY KEY NOT NULL,
            next_ms INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS {schema}.idx_leftovers_next ON blocked_leftovers(next_ms);"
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

    /// For the operator; counts no further than 10,000.
    pub(crate) fn blocked_accounts(&self) -> Result<i64> {
        Ok(self.conn()?.query_row("SELECT COUNT(*) FROM (SELECT 1 FROM blocked_accounts LIMIT 10000)", [], |r| r.get(0))?)
    }

    /// Save a block. From then on the account gets and sends nothing; [`Self::forget_blocked`]
    /// deletes what is left of it. False if the account was blocked before; the first block stays.
    pub(crate) fn block_account(&self, block: &AccountBlock) -> Result<bool> {
        let wire = &block.identity_wire;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let new = tx.execute(
            "INSERT OR IGNORE INTO blocked_accounts (key_hash, identity_wire, at_ms, signature_hex)
             VALUES (?1, ?2, ?3, ?4)",
            params![key_hash(wire), wire, block.at_ms, block.signature_hex],
        )? == 1;
        if new {
            tx.execute("INSERT OR IGNORE INTO blocked_leftovers (identity_wire, next_ms) VALUES (?1, 0)", [wire])?;
        }
        tx.commit()?;
        Ok(new)
    }

    /// Delete everything of one blocked account but the block: messages from and for it, the records
    /// of delivered ones, wake-up addresses. Only the notices to contacts stay until they are
    /// fetched, one for each (`notice_id` in the app); the account is looked at again for them.
    /// Bounded; false when nothing is to do at `now_ms`. What is left is written down, so that it
    /// goes on after a restart, and accounts without leftovers cost nothing.
    fn forget_blocked(&self, now_ms: i64) -> Result<bool> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let wire: Option<String> = tx
            .prepare_cached("SELECT identity_wire FROM blocked_leftovers WHERE next_ms <= ?1 ORDER BY next_ms LIMIT 1")?
            .query_row([now_ms], |r| r.get(0))
            .optional()?;
        let Some(wire) = wire else {
            return Ok(false);
        };
        tx.execute("DELETE FROM wake_addresses WHERE identity_wire = ?1", [&wire])?;
        tx.execute("DELETE FROM wake_refused WHERE identity_wire = ?1", [&wire])?;
        let deleted = tx
            .prepare_cached(
                "DELETE FROM pending_messages WHERE rowid IN (
                    SELECT rowid FROM pending_messages WHERE recipient_wire = ?1
                    UNION ALL
                    SELECT rowid FROM pending_messages WHERE sender_wire = ?1
                        AND NOT (state = 'queued' AND size_bytes <= ?3
                                 AND message_id = 'blocked-' || substr(recipient_wire, -24))
                    LIMIT ?2
                 )",
            )?
            .execute(params![wire, DELETED_AT_ONCE, MAX_NOTICE_BYTES])?;
        if deleted == 0 {
            let notices = tx
                .prepare_cached("SELECT 1 FROM pending_messages WHERE sender_wire = ?1 LIMIT 1")?
                .exists([&wire])?;
            if notices {
                let next_ms = now_ms.saturating_add(NOTICES_AGAIN_MS);
                tx.execute("UPDATE blocked_leftovers SET next_ms = ?2 WHERE identity_wire = ?1", params![wire, next_ms])?;
            } else {
                tx.execute("DELETE FROM blocked_leftovers WHERE identity_wire = ?1", [&wire])?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// [`Self::forget_blocked`] until nothing is to do. Others get their turn in between. Only one
    /// runs at a time; what it misses at its very end is for the next round of the sweeper.
    pub(crate) fn forget_all_blocked(&self) -> Result<()> {
        let Ok(_runs) = self.forgetting.try_lock() else {
            return Ok(());
        };
        while self.forget_blocked(Self::now_ms())? {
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

        let forget = |now: i64| while store.forget_blocked(now).unwrap() {};
        forget(0);
        let rows = || -> Vec<(String, String)> {
            let conn = store.conn().unwrap();
            let mut all = conn.prepare("SELECT sender_wire, message_id FROM pending_messages ORDER BY 1, 2").unwrap();
            all.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
        };
        assert_eq!(rows().len(), 246, "nobody is blocked");

        assert!(store.block_account(&block("stolen")).unwrap());
        assert!(!store.block_account(&block("stolen")).unwrap(), "only the first one counts");
        store.forget_blocked(0).unwrap();
        assert_eq!(rows().len(), 196, "others don't wait for all of it");
        // The rest after a restart, as the sweeper does it.
        forget(0);
        let row = |from: &str, id: &str| (from.to_string(), id.to_string());
        let others = [row("friend", "theirs"), row("friend", "theirs-done")];
        assert_eq!(rows(), [&others[..], &[row("stolen", &notice)]].concat());
        assert!(store.wake_addresses("stolen").unwrap().is_empty());
        assert_eq!(store.wake_addresses("friend").unwrap(), ["another"]);

        // Fetched, the notice goes as well, and nothing is left to look at.
        store.ack_deliver(&friend, &notice, "stolen").unwrap();
        let leftovers = || -> i64 {
            store.conn().unwrap().query_row("SELECT COUNT(*) FROM blocked_leftovers", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(leftovers(), 1);
        forget(NOTICES_AGAIN_MS);
        assert_eq!((rows(), leftovers()), (others.to_vec(), 0));
        assert!(store.keep_wake_address("stolen", "phone").is_err());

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
}
