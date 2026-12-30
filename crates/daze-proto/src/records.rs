//! Encrypted records: rules, settings, local calendars and their events, and the roster.
//!
//! The server can't tell these apart. Deleting one is an ordinary write whose encrypted
//! content says so; the server keeps such records until the next rotation drops them.

use serde::{Deserialize, Serialize};

use crate::{AlertId, Blob, CalendarId, Invalid, RecordId, UnixSeconds, all_distinct, check};

/// The largest encrypted record, before Base64.
pub const MAX_SEALED_RECORD_LEN: usize = 256 * 1024;
pub const MAX_RECORDS_PER_REQUEST: usize = 500;
/// What sealing adds to a plaintext, and so the smallest possible blob.
pub const SEAL_OVERHEAD: usize = 45;
pub const MAX_CHANGES_PER_PAGE: u32 = 500;

/// One write. It succeeds only if the record is at `base_version` (0 if it doesn't exist),
/// and the record is then at `base_version + 1`, which is the version `sealed` is bound to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutRecord {
    pub id: RecordId,
    pub base_version: u64,
    pub sealed: Blob,
}

impl PutRecord {
    pub fn validate(&self) -> Result<(), Invalid> {
        // i64::MAX because that is what a Postgres bigint holds.
        check(
            self.base_version < i64::MAX as u64,
            "base_version",
            "is too large",
        )?;
        check_sealed_record(&self.sealed)
    }
}

pub(crate) fn check_sealed_record(sealed: &Blob) -> Result<(), Invalid> {
    check(
        (SEAL_OVERHEAD..=MAX_SEALED_RECORD_LEN).contains(&sealed.0.len()),
        "sealed",
        "has an impossible or excessive length",
    )
}

/// `POST /v1/records`. Each write succeeds or fails by itself, so that one conflict doesn't
/// hold up the rest of an outbox. The whole request fails with `stale_generation` or
/// `rotation_in_progress`, and with `too_large` if the current versions of its stale records come
/// to more than 4 MiB: nothing was stored, so send it again in smaller parts. A single record
/// always fits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutRecordsRequest {
    /// The key generation the records are sealed under. Must be the current one.
    pub generation: u32,
    pub records: Vec<PutRecord>,
}

impl PutRecordsRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        check(
            (1..=MAX_RECORDS_PER_REQUEST).contains(&self.records.len()),
            "records",
            "must have 1 to 500 items",
        )?;
        check(
            all_distinct(self.records.iter().map(|record| record.id)),
            "records",
            "has the same ID twice",
        )?;
        self.records.iter().try_for_each(PutRecord::validate)
    }
}

/// The outcome of each write, in the order they were sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutRecordsResponse {
    pub results: Vec<PutRecordResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum PutRecordResult {
    /// Also the answer when the record already is at that version with exactly these bytes:
    /// a retry after a lost answer.
    Stored { version: u64 },
    /// Another device was faster. Merge with `current` and write again on top of it.
    /// `current` is absent if the record doesn't exist.
    Stale {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<EncryptedRecord>,
    },
}

/// A record as stored. Also the response of `GET /v1/records/{record_id}`.
///
/// A client remembers the highest version it has seen of every record and refuses a lower
/// one. The encryption stops the server from passing an old version off as new, but not from
/// serving it as what it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedRecord {
    pub id: RecordId,
    pub version: u64,
    pub sealed: Blob,
}

/// The query of `GET /v1/changes`: everything that changed in the account after a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesQuery {
    /// The `cursor` of the last response, or 0 for everything. Cursors belong to a
    /// generation: after adopting a new key, start from 0 again.
    pub since: u64,
    /// The generation the cursor belongs to. If it isn't current: `stale_generation`.
    pub generation: u32,
    /// At most [`MAX_CHANGES_PER_PAGE`], which is also the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl ChangesQuery {
    pub fn validate(&self) -> Result<(), Invalid> {
        check(
            self.limit
                .is_none_or(|limit| (1..=MAX_CHANGES_PER_PAGE).contains(&limit)),
            "limit",
            "must be 1 to 500",
        )
    }
}

/// What changed, oldest first. This is what makes a lost push harmless, so a device asks
/// whenever it wakes up.
///
/// A cursor must never skip a change. A plain sequence can: a transaction with a lower number
/// may commit after one with a higher number was already read. Number the changes under a lock
/// on the account's row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesResponse {
    /// Each changed record once, in its latest version.
    pub records: Vec<EncryptedRecord>,
    /// Alert sets with a new revision since, whoever published it.
    pub alert_sets: Vec<AlertSetRevision>,
    /// Alerts dismissed since, by any device. Kept until the alert would have expired.
    pub dismissals: Vec<Dismissal>,
    /// Pass as the next `since`.
    pub cursor: u64,
    /// There is more; ask again right away.
    pub more: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertSetRevision {
    pub calendar_id: CalendarId,
    pub revision: u64,
}

/// One sending of one alert. The time is part of it because the same alert can be due again:
/// an occurrence that is moved keeps its alert ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Dismissal {
    pub alert_id: AlertId,
    pub send_at: UnixSeconds,
}
