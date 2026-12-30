//! Account-scoped database transactions and serialization primitives.
//!
//! # Locking
//!
//! Every transaction that mutates account state or materializes due alerts first acquires a
//! `FOR NO KEY UPDATE` lock on the account row ([`Write::begin`], and `sender` when alerts
//! become due). Serializing writes per account provides three invariants:
//!
//! - change sequence numbers commit in strict order, so cursors never skip changes;
//! - preconditions checked by a write (generation, revision, no active rotation, device
//!   membership) remain valid through commit;
//! - an alert becoming due during a rotation commit is delivered from either the old set or
//!   the new set, never both.
//!
//! Reads acquire no locks and execute in a `REPEATABLE READ, READ ONLY` snapshot ([`read`]).

use daze_proto::{AccountId, CalendarId, EncryptedRecord, PutRecord, RecordId, UnixSeconds};
use sqlx::{PgConnection, Postgres, Transaction};

use crate::App;
use crate::auth::Member;
use crate::error::{ApiError, Result};

pub(crate) type Tx = Transaction<'static, Postgres>;

/// Converts a validated protocol `u64` or `u32` into a Postgres `bigint`.
pub(crate) fn to_db(value: impl Into<u64>) -> Result<i64> {
    i64::try_from(value.into()).map_err(|_| ApiError::invalid("numeric value out of range"))
}

/// Everything stored is within range, because `to_db` let it in.
pub(crate) fn from_db(value: i64) -> u64 {
    value.unsigned_abs()
}

pub(crate) fn generation_from_db(value: i64) -> u32 {
    value as u32
}

/// All queries in it see the same moment.
pub(crate) async fn snapshot(app: &App) -> Result<Tx> {
    Ok(app
        .pool()
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .await?)
}

/// A snapshot in which the device is still a member. It may have been removed since its
/// signature was checked.
pub(crate) async fn read(app: &App, member: &Member) -> Result<Tx> {
    let mut tx = snapshot(app).await?;
    check_membership(&mut tx, member).await?;
    Ok(tx)
}

async fn check_membership(connection: &mut PgConnection, member: &Member) -> Result<()> {
    let is_member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM devices WHERE account_id = $1 AND device_id = $2)",
    )
    .bind(member.account.0)
    .bind(member.device.0)
    .fetch_one(connection)
    .await?;
    if is_member {
        Ok(())
    } else {
        Err(ApiError::device_removed())
    }
}

pub(crate) async fn check_generation(
    connection: &mut PgConnection,
    account: AccountId,
    generation: u32,
) -> Result<()> {
    let current = generation_of(connection, account).await?;
    if current == generation {
        Ok(())
    } else {
        Err(ApiError::stale_generation(current))
    }
}

pub(crate) async fn generation_of(
    connection: &mut PgConnection,
    account: AccountId,
) -> Result<u32> {
    let generation: Option<i64> =
        sqlx::query_scalar("SELECT generation FROM accounts WHERE account_id = $1")
            .bind(account.0)
            .fetch_optional(connection)
            .await?;
    // The account was deleted since the signature was checked.
    generation
        .map(generation_from_db)
        .ok_or_else(ApiError::bad_signature)
}

pub(crate) async fn roster(
    connection: &mut PgConnection,
    account: AccountId,
) -> Result<EncryptedRecord> {
    let row: Option<([u8; 16], i64, Vec<u8>)> = sqlx::query_as(
        "SELECT r.record_id, r.version, r.sealed
         FROM accounts a JOIN records r ON r.account_id = a.account_id AND r.record_id = a.roster_id
         WHERE a.account_id = $1",
    )
    .bind(account.0)
    .fetch_optional(connection)
    .await?;
    row.map(record_from_row).ok_or_else(ApiError::bad_signature)
}

pub(crate) fn record_from_row((id, version, sealed): ([u8; 16], i64, Vec<u8>)) -> EncryptedRecord {
    EncryptedRecord {
        id: RecordId(id),
        version: from_db(version),
        sealed: daze_proto::Blob(sealed),
    }
}

/// An account that is locked until the transaction ends.
pub(crate) struct Write {
    pub tx: Tx,
    pub account: AccountId,
    pub generation: u32,
    pub roster_id: RecordId,
    pub now: UnixSeconds,
    change_seq: i64,
    frozen: bool,
}

impl Write {
    /// Fails if the device was removed after its signature was checked.
    pub async fn begin(app: &App, member: &Member) -> Result<Self> {
        let mut write = Self::lock(app, member.account)
            .await?
            .ok_or_else(ApiError::bad_signature)?;
        // A separate statement, so that it sees what was committed while this one waited.
        check_membership(&mut write.tx, member).await?;
        Ok(write)
    }

    /// `None` if there is no such account.
    pub async fn lock(app: &App, account: AccountId) -> Result<Option<Self>> {
        let now = app.now();
        let mut tx = app.pool().begin().await?;
        let row: Option<(i64, i64, [u8; 16])> = sqlx::query_as(
            "SELECT generation, change_seq, roster_id FROM accounts WHERE account_id = $1
             FOR NO KEY UPDATE",
        )
        .bind(account.0)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((generation, change_seq, roster_id)) = row else {
            return Ok(None);
        };
        let frozen = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM rotations WHERE account_id = $1 AND expires_at > $2)",
        )
        .bind(account.0)
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;
        Ok(Some(Self {
            tx,
            account,
            generation: generation_from_db(generation),
            roster_id: RecordId(roster_id),
            now,
            change_seq,
            frozen,
        }))
    }

    pub fn refuse_if_frozen(&self) -> Result<()> {
        if self.frozen {
            Err(ApiError::rotation_in_progress())
        } else {
            Ok(())
        }
    }

    pub fn check_generation(&self, generation: u32) -> Result<()> {
        if self.generation == generation {
            Ok(())
        } else {
            Err(ApiError::stale_generation(self.generation))
        }
    }

    /// The number for the next change.
    pub fn next_change(&mut self) -> i64 {
        self.change_seq += 1;
        self.change_seq
    }

    /// Starts the numbers over, for a new generation.
    pub fn reset_changes(&mut self) {
        self.change_seq = 0;
    }

    /// For changes that Postgres numbered itself, up to and including `last`.
    pub fn skip_changes_to(&mut self, last: i64) {
        self.change_seq = last;
    }

    pub async fn commit(mut self) -> Result<()> {
        sqlx::query(
            "UPDATE accounts SET change_seq = $2 WHERE account_id = $1 AND change_seq <> $2",
        )
        .bind(self.account.0)
        .bind(self.change_seq)
        .execute(&mut *self.tx)
        .await?;
        Ok(self.tx.commit().await?)
    }

    /// Writes the next version of the roster. Idempotent if the exact bytes are already stored
    /// at `base_version + 1` (retry after a lost response).
    pub async fn put_roster(&mut self, roster: &PutRecord) -> Result<()> {
        if roster.id != self.roster_id {
            return Err(ApiError::invalid("record ID does not match roster"));
        }
        let current = self::roster(&mut self.tx, self.account).await?;
        if current.version == roster.base_version + 1 && current.sealed == roster.sealed {
            return Ok(());
        }
        if current.version != roster.base_version {
            return Err(ApiError::stale_version(current.version));
        }
        let change = self.next_change();
        sqlx::query(
            "UPDATE records SET version = $3, sealed = $4, change_seq = $5
             WHERE account_id = $1 AND record_id = $2",
        )
        .bind(self.account.0)
        .bind(roster.id.0)
        .bind(to_db(roster.base_version + 1)?)
        .bind(&roster.sealed.0)
        .bind(change)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }
}

/// Parameters for enqueueing coalesced sync pushes to devices with push tokens.
pub(crate) struct SyncNews<'a> {
    pub calendars: &'a [CalendarId],
    pub google: bool,
    /// Bypasses the iOS background sync debounce interval.
    pub urgent: bool,
    pub except: Option<daze_proto::DeviceId>,
}

pub(crate) async fn queue_sync(
    connection: &mut PgConnection,
    account: AccountId,
    news: SyncNews<'_>,
    now: UnixSeconds,
) -> Result<(), sqlx::Error> {
    let calendars: Vec<[u8; 16]> = news.calendars.iter().map(|id| id.0).collect();
    sqlx::query(
        "INSERT INTO sync_pushes (account_id, device_id, calendar_ids, google, urgent, retry_at)
         SELECT account_id, device_id, $2, $3, $4, $5 FROM devices
         WHERE account_id = $1 AND push_token IS NOT NULL AND device_id IS DISTINCT FROM $6
         ORDER BY device_id
         ON CONFLICT (account_id, device_id) DO UPDATE SET
             calendar_ids = ARRAY(
                 SELECT DISTINCT unnest(sync_pushes.calendar_ids || EXCLUDED.calendar_ids)),
             google = sync_pushes.google OR EXCLUDED.google,
             urgent = sync_pushes.urgent OR EXCLUDED.urgent,
             retry_at = LEAST(sync_pushes.retry_at, EXCLUDED.retry_at)",
    )
    .bind(account.0)
    .bind(calendars)
    .bind(news.google)
    .bind(news.urgent)
    .bind(now)
    .bind(news.except.map(|id| id.0))
    .execute(connection)
    .await?;
    Ok(())
}

/// Registers a device in the locked account. Idempotent if already registered in this account.
pub(crate) async fn add_device(
    write: &mut Write,
    keys: &daze_crypto::DevicePublicKeys,
    platform: daze_proto::Platform,
) -> Result<()> {
    let id = crate::auth::proto_device_id(keys);
    let registered: Option<([u8; 16], bool)> = sqlx::query_as(
        "SELECT account_id, false FROM devices WHERE device_id = $1
         UNION ALL SELECT account_id, true FROM removed_devices WHERE device_id = $1
         LIMIT 1",
    )
    .bind(id.0)
    .fetch_optional(&mut *write.tx)
    .await?;
    match registered {
        Some((_, true)) => return Err(ApiError::invalid("device was removed")),
        Some((account, false)) if account == write.account.0 => return Ok(()),
        Some(_) => {
            return Err(ApiError::new(
                daze_proto::ErrorCode::AlreadyExists,
                "device belongs to another account",
            ));
        }
        None => {}
    }
    insert_device(&mut write.tx, write.account, keys, platform, write.now).await
}

pub(crate) async fn insert_device(
    connection: &mut PgConnection,
    account: AccountId,
    keys: &daze_crypto::DevicePublicKeys,
    platform: daze_proto::Platform,
    now: UnixSeconds,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO devices (account_id, device_id, signing_key, sealing_key, platform, added_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(account.0)
    .bind(crate::auth::proto_device_id(keys).0)
    .bind(*keys.signing())
    .bind(*keys.sealing())
    .bind(crate::auth::platform_text(platform))
    .bind(now)
    .execute(connection)
    .await?;
    Ok(())
}
