//! PostgreSQL connection pool and schema migrations.

use sha2::{Digest, Sha256};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::str::FromStr;
use std::time::Duration;

/// Ordered schema migrations. Never edit a deployed migration; append a new one. During
/// rolling deploys old and new versions run concurrently, so migrations must remain
/// backward-compatible with the previous server release.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_fair_claims.sql"),
    include_str!("../migrations/0003_requests_counted_in_memory.sql"),
    include_str!("../migrations/0004_removed_under_recovery_key.sql"),
];

/// Fixed advisory lock key ("daze" in ASCII) serializing concurrent migration runs.
const MIGRATION_LOCK: i64 = 0x64_61_7a_65;

#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error(transparent)]
    Sql(#[from] sqlx::Error),
    #[error("migration {0} checksum does not match applied migration")]
    ChangedMigration(i32),
}

pub async fn connect(url: &str, connections: u32) -> Result<PgPool, sqlx::Error> {
    let options = PgConnectOptions::from_str(url)?
        .application_name("daze-server")
        // Bound query and lock wait durations so stalled sessions cannot hold locks.
        .options([
            ("statement_timeout", "30s"),
            ("lock_timeout", "10s"),
            ("idle_in_transaction_session_timeout", "30s"),
        ]);
    PgPoolOptions::new()
        .max_connections(connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await
}

/// Applies pending schema migrations under a transaction-scoped advisory lock. Unknown newer
/// migrations already present in `schema_migrations` are ignored so the previous release can
/// restart safely during a rolling deploy.
pub async fn migrate(pool: &PgPool) -> Result<(), DatabaseError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL lock_timeout = 0")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout = 0")
        .execute(&mut *tx)
        .await?;
    // Held until the transaction ends, whichever way it does.
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(MIGRATION_LOCK)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             version integer PRIMARY KEY,
             checksum bytea NOT NULL
         )",
    )
    .execute(&mut *tx)
    .await?;
    for (version, script) in (1i32..).zip(MIGRATIONS) {
        let checksum: [u8; 32] = Sha256::digest(script).into();
        let applied: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT checksum FROM schema_migrations WHERE version = $1")
                .bind(version)
                .fetch_optional(&mut *tx)
                .await?;
        match applied {
            Some(applied) if applied == checksum => continue,
            Some(_) => return Err(DatabaseError::ChangedMigration(version)),
            None => {}
        }
        sqlx::raw_sql(*script).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO schema_migrations (version, checksum) VALUES ($1, $2)")
            .bind(version)
            .bind(&checksum[..])
            .execute(&mut *tx)
            .await?;
        tracing::info!(version, "applied a migration");
    }
    tx.commit().await?;
    Ok(())
}
