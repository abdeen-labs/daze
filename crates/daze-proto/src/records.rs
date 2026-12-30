//! Encrypted records: rules, settings, local calendars and events, and the roster.
//!
//! Record types are opaque to the server. Deletions are encrypted tombstones written like any
//! other update and retained until dropped during the next key rotation.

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

/// `POST /v1/records`. Each record write succeeds or fails independently so a single conflict
/// does not block the rest of an outbox. The entire request fails with `stale_generation`,
/// `rotation_in_progress`, or `too_large` (if the current versions of stale records exceed
/// 4 MiB, in which case nothing is written and the client should retry in smaller batches; a
/// single record always fits).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutRecordsRequest {
    /// Account key generation under which the records are sealed. Must match the current generation.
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
    /// Also returned when the record is already at `base_version + 1` with identical bytes
    /// (idempotent retry after a lost response).
    Stored { version: u64 },
    /// Another device updated the record first. Merge with `current` and retry on top of it.
    /// `current` is absent if the record does not exist.
    Stale {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<EncryptedRecord>,
    },
}

/// Stored encrypted record, also returned by `GET /v1/records/{record_id}`.
///
/// Clients must track the highest version observed per record and reject lower versions.
/// AEAD binds the version to the ciphertext so the server cannot relabel an old ciphertext as
/// a newer version, but it can still replay an old ciphertext with its original version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedRecord {
    pub id: RecordId,
    pub version: u64,
    pub sealed: Blob,
}

/// Query parameters for `GET /v1/changes`: incremental account changes after a cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesQuery {
    /// `cursor` from the previous response, or 0 to fetch all current state. Cursors are
    /// scoped to a key generation; reset to 0 after adopting a rotated key.
    pub since: u64,
    /// Key generation for `since`. Fails with `stale_generation` if outdated.
    pub generation: u32,
    /// Maximum changes per page, up to and defaulting to [`MAX_CHANGES_PER_PAGE`].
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

/// Changes ordered oldest-first. Clients poll this on wake so missed background pushes are
/// harmless.
///
/// Cursors must never skip changes. A bare sequence generator can skip entries when a
/// transaction with a lower sequence commits after a higher sequence has already been read;
/// therefore sequence numbers must be assigned while holding a lock on the account row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesResponse {
    /// Each modified record once, at its latest version.
    pub records: Vec<EncryptedRecord>,
    /// Alert sets whose revision increased since `since`, regardless of uploader.
    pub alert_sets: Vec<AlertSetRevision>,
    /// Alerts dismissed since `since` by any device. Retained until the alert expires.
    pub dismissals: Vec<Dismissal>,
    /// Cursor value to pass as `since` on the next request.
    pub cursor: u64,
    /// True when more changes are available; fetch the next page immediately.
    pub more: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertSetRevision {
    pub calendar_id: CalendarId,
    pub revision: u64,
}

/// A single scheduled delivery of an alert. `send_at` is included because a rescheduled
/// occurrence retains its `alert_id` and can become due again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Dismissal {
    pub alert_id: AlertId,
    pub send_at: UnixSeconds,
}
