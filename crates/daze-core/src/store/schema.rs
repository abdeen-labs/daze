//! The SQLite schema and the upgrades that bring older databases to it.

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{Error, Result};

/// A schema and the way to reach it from older versions. `PRAGMA user_version` holds the version
/// that a database is at.
pub(super) struct Schema<'a> {
    /// The whole current schema. New databases run only this.
    pub sql: &'a str,
    /// One step for each version from [`OLDEST`] on, oldest first. Only existing databases run
    /// them.
    pub upgrades: &'a [&'a str],
}

/// The oldest version that can still be upgraded: the one Daze 1.0 shipped with. To drop support
/// for it, raise this by one and delete the first upgrade.
const OLDEST: usize = 1;

/// To change the schema, edit `schema.sql` and add an upgrade that makes the same change to an
/// existing database.
pub(super) const CURRENT: Schema = Schema {
    sql: include_str!("schema.sql"),
    upgrades: &["DROP TABLE mirroring_confirmed;"],
};

impl Schema<'_> {
    pub fn version(&self) -> usize {
        OLDEST + self.upgrades.len()
    }

    /// Creates the schema in an empty database, or runs the upgrades an older one is missing,
    /// each in its own transaction. Leaves `foreign_keys` off for the caller to re-enable.
    pub fn apply(&self, conn: &mut Connection) -> Result<()> {
        // Disable foreign keys so table rebuilds do not trigger cascades. SQLite ignores this
        // pragma inside a transaction, so it must be set here.
        conn.pragma_update(None, "foreign_keys", false)?;
        let newest = self.version();
        while version(conn)? != newest {
            // Re-read under the write lock in case another process is upgrading concurrently.
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current = version(&tx)?;
            if current == newest {
                return Ok(());
            }
            if current > newest {
                return Err(Error::Database(format!(
                    "database was created by a newer version of Daze (schema {current}, max \
                     supported {newest}); update Daze to open it"
                )));
            }
            let (sql, next) = if current == 0 {
                (self.sql, newest)
            } else if current >= OLDEST {
                (self.upgrades[current - OLDEST], current + 1)
            } else {
                return Err(Error::Database(format!(
                    "database is too old to upgrade (schema {current}, min supported {OLDEST})"
                )));
            };
            let failed = |e: rusqlite::Error| {
                Error::Database(format!(
                    "moving from schema {current} to {next} failed: {e}"
                ))
            };
            tx.execute_batch(sql).map_err(failed)?;
            if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
                return Err(Error::Database(format!(
                    "moving from schema {current} to {next} failed foreign key check"
                )));
            }
            tx.pragma_update(None, "user_version", next)?;
            tx.commit()?;
        }
        Ok(())
    }
}

fn version(conn: &Connection) -> Result<usize> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    usize::try_from(version)
        .map_err(|_| Error::Database(format!("invalid database schema version: {version}")))
}
