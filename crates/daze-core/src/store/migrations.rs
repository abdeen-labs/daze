//! Moves a database forward to the schema this version of the app expects.

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{Error, Result};

/// Every schema change, oldest first. A database's `user_version` is how many of these it
/// has had. Append only: devices already have the earlier ones.
pub(super) const MIGRATIONS: &[&str] = &[
    include_str!("migrations/001_initial.sql"),
    include_str!("migrations/002_accounts.sql"),
    include_str!("migrations/003_live_alerts.sql"),
    include_str!("migrations/004_known_alerts.sql"),
    include_str!("migrations/005_sync.sql"),
    include_str!("migrations/006_sync_settings.sql"),
];

/// Applies whatever `migrations` the database hasn't had yet, each in its own transaction.
/// Leaves foreign keys off; the caller turns them on.
pub(super) fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    // Rebuilding a table would otherwise cascade into the tables that refer to it. SQLite
    // ignores this pragma inside a transaction, so it can't be left to each migration.
    conn.pragma_update(None, "foreign_keys", false)?;
    loop {
        if version(conn)? == migrations.len() {
            return Ok(());
        }
        // Read again under the write lock, in case another process is migrating too.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = version(&tx)?;
        if current > migrations.len() {
            return Err(Error::Database(format!(
                "this database was made by a newer version of Daze (schema {current}, and this \
                 version supports up to {}); update Daze to open it",
                migrations.len()
            )));
        }
        let Some(sql) = migrations.get(current) else {
            return Ok(());
        };
        let failed =
            |e: rusqlite::Error| Error::Database(format!("migration {} failed: {e}", current + 1));
        tx.execute_batch(sql).map_err(failed)?;
        if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err(Error::Database(format!(
                "migration {} left rows that refer to missing ones",
                current + 1
            )));
        }
        tx.pragma_update(None, "user_version", current + 1)?;
        tx.commit()?;
    }
}

fn version(conn: &Connection) -> Result<usize> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    usize::try_from(version)
        .map_err(|_| Error::Database(format!("the database has an invalid version: {version}")))
}
