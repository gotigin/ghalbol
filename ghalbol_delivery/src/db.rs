//! SQLite schema for delivery mailbox.

use crate::error::{DeliveryError, Result};
use rusqlite::Connection;
use std::path::Path;

pub const SCHEMA_VERSION: i32 = 2;

pub fn open_and_migrate(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let conn = Connection::open(path)?;
    // FULL: a sender is told "sent" only once the message is on the disk, also if power fails.
    conn.execute_batch(
        "PRAGMA secure_delete=ON;
         PRAGMA journal_mode=WAL;
         PRAGMA synchronous=FULL;
         PRAGMA foreign_keys=ON;
         PRAGMA busy_timeout=5000;",
    )?;
    migrate(&conn)?;
    Ok(conn)
}

pub fn migrate(conn: &Connection) -> Result<()> {
    let version: i32 = conn
        .query_row("SELECT version FROM schema_version LIMIT 1", [], |r| r.get(0))
        .unwrap_or(0);

    if version == 0 {
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             CREATE TABLE pending_messages (
                sender_wire TEXT NOT NULL,
                message_id TEXT NOT NULL,
                recipient_wire TEXT NOT NULL,
                envelope_blob TEXT,
                size_bytes INTEGER NOT NULL,
                uploaded_at_ms INTEGER NOT NULL,
                expires_at_ms INTEGER NOT NULL,
                state TEXT NOT NULL,
                delivered_at_ms INTEGER,
                expired_at_ms INTEGER,
                read_at_ms INTEGER,
                receipt TEXT,
                PRIMARY KEY (sender_wire, message_id)
             );
             CREATE INDEX idx_pending_recipient_state
                ON pending_messages(recipient_wire, state);
             CREATE INDEX idx_pending_expires
                ON pending_messages(state, expires_at_ms);
             CREATE INDEX idx_pending_sender_state
                ON pending_messages(sender_wire, state);
             INSERT INTO schema_version (version) VALUES (2);",
        )?;
        return add_wake_table(conn);
    }

    if version == 1 {
        conn.execute_batch(
            "ALTER TABLE pending_messages ADD COLUMN read_at_ms INTEGER;
             UPDATE schema_version SET version = 2;",
        )?;
    } else if version != SCHEMA_VERSION {
        return Err(DeliveryError::Internal(format!(
            "unsupported schema version {version} (expected {SCHEMA_VERSION})"
        )));
    }
    add_receipt_column(conn, "main")?;
    add_wake_table(conn)
}

/// Without a new schema version for the same reason as `receipt`. Not part of an exported mailbox:
/// the apps send their addresses again.
fn add_wake_table(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS wake_addresses (
            address TEXT PRIMARY KEY NOT NULL,
            identity_wire TEXT NOT NULL,
            set_at_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_wake_identity ON wake_addresses(identity_wire);
         CREATE TABLE IF NOT EXISTS wake_refused (
            identity_wire TEXT NOT NULL,
            sender_wire TEXT NOT NULL,
            set_at_ms INTEGER NOT NULL,
            PRIMARY KEY (identity_wire, sender_wire)
         ) WITHOUT ROWID;",
    )?;
    // Here for the same reason, but part of an exported mailbox.
    crate::blocks::create_table(conn, "main")
}

/// `receipt` came without a new schema version, so that the previous server still opens this
/// database if an update has to be taken back.
pub(crate) fn add_receipt_column(conn: &Connection, schema: &str) -> Result<()> {
    let there: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('pending_messages', ?1) WHERE name = 'receipt')",
        [schema],
        |r| r.get(0),
    )?;
    if !there {
        conn.execute_batch(&format!("ALTER TABLE {schema}.pending_messages ADD COLUMN receipt TEXT;"))?;
    }
    Ok(())
}

pub fn open_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(
        "PRAGMA foreign_keys=ON;
         PRAGMA journal_mode=MEMORY;",
    )?;
    migrate(&conn)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_of_the_previous_server_gets_the_receipt_column_once() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch("ALTER TABLE pending_messages DROP COLUMN receipt;").unwrap();
        for _ in 0..2 {
            migrate(&conn).unwrap();
            conn.query_row("SELECT COUNT(receipt) FROM pending_messages", [], |r| r.get::<_, i64>(0)).unwrap();
        }
        let version: i32 = conn.query_row("SELECT version FROM schema_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, 2, "the previous server must still open it");
    }
}
