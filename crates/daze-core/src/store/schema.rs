//! SQLite schema initialization and incremental upgrades.

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{Error, Result};

/// Current SQLite schema and incremental upgrades from older versions, tracked via
/// `PRAGMA user_version`.
pub(super) struct Schema<'a> {
    /// Complete schema SQL executed for new databases.
    pub sql: &'a str,
    /// Ordered upgrade steps starting from [`OLDEST`], run only on existing databases.
    pub upgrades: &'a [&'a str],
}

/// Minimum upgradeable schema version (shipped in Daze 1.0). Increment this and remove the first
/// upgrade entry when dropping support for older versions.
const OLDEST: usize = 1;

/// Active schema definition. Schema edits must update both `schema.sql` and `upgrades`.
pub(super) const CURRENT: Schema = Schema {
    sql: include_str!("schema.sql"),
    upgrades: &["DROP TABLE mirroring_confirmed;"],
};

impl Schema<'_> {
    pub fn version(&self) -> usize {
        OLDEST + self.upgrades.len()
    }

    /// Initializes a new database from `sql` or applies pending upgrades transactionally.
    /// Leaves `foreign_keys` disabled for the caller to re-enable.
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
