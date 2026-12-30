//! SQLite schema migrations.

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{Error, Result};

/// Append-only schema migrations, oldest first. `PRAGMA user_version` tracks how many have
/// been applied.
pub(super) const MIGRATIONS: &[&str] = &[
    include_str!("migrations/001_initial.sql"),
    include_str!("migrations/002_accounts.sql"),
    include_str!("migrations/003_live_alerts.sql"),
    include_str!("migrations/004_known_alerts.sql"),
    include_str!("migrations/005_sync.sql"),
    include_str!("migrations/006_sync_settings.sql"),
    include_str!("migrations/007_mirroring.sql"),
];

/// Runs any unapplied migrations, each in its own transaction. Leaves `foreign_keys` off for
/// the caller to re-enable.
pub(super) fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    // Disable foreign keys so table rebuilds do not trigger cascades. SQLite ignores this
    // pragma inside a transaction, so it must be set here.
    conn.pragma_update(None, "foreign_keys", false)?;
    loop {
        if version(conn)? == migrations.len() {
            return Ok(());
        }
        // Re-read under the write lock in case another process is migrating concurrently.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = version(&tx)?;
        if current > migrations.len() {
            return Err(Error::Database(format!(
                "database was created by a newer version of Daze (schema {current}, max \
                 supported {}); update Daze to open it",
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
                "migration {} failed foreign key check",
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
        .map_err(|_| Error::Database(format!("invalid database schema version: {version}")))
}
