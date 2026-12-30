//! Account key rotation after device removal.

use serde::{Deserialize, Serialize};

use crate::records::check_sealed_record;
use crate::{
    DeviceId, EncryptedRecord, Invalid, MAX_ALERTS_PER_REQUEST, MAX_RECORDS_PER_REQUEST, PublicKey,
    RotationId, SealedAccountKey, StagedAlertSet, UnixSeconds, WrappedAccountKey, all_distinct,
    check,
};

/// Idle timeout after which an uncommitted rotation is abandoned and account writes resume.
pub const ROTATION_IDLE_SECONDS: i64 = 10 * 60;

/// `POST /v1/rotations`: starts an account key rotation.
///
/// Device removal is split into two steps so a crash between them leaves the account safe:
///
/// 1. `DELETE /v1/devices/{device_id}` revokes server access (`device_removed`), clears the
///    device's push token, pairing sessions, and sealed key, and sets `rotation_needed` on the
///    account. A device may delete itself to sign out; another device then completes rotation.
///    This step is server bookkeeping only; other devices rely on the signed removal entry in
///    the roster committed in step 2.
/// 2. Any remaining device runs a rotation to re-encrypt all data the removed device could
///    decrypt (see `daze_crypto::rotation`). This requires user confirmation of the remaining
///    device list before step 1. The removal plan may remove additional devices added by an
///    untrusted device (each must also be deleted) and may require replacing the recovery key
///    at commit time.
///
/// While a rotation is active, account writes are frozen: reads and alert deliveries continue,
/// while writes to records, alert sets, channels, recovery, and pairing return
/// `rotation_in_progress` so the rotating device observes a consistent snapshot. It reads all
/// data, stages re-encrypted records and alerts across any number of requests, and commits.
/// Nothing takes effect until commit; `DELETE /v1/rotations/{rotation_id}` aborts the rotation.
///
/// Fails with `stale_generation`, or `rotation_in_progress` if another device already holds an
/// open rotation. Only the device that opened a rotation may access it; other devices receive
/// `not_found`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRotationRequest {
    /// Current generation being replaced.
    pub generation: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRotationResponse {
    pub rotation_id: RotationId,
    /// Sliding expiration timestamp extended by [`ROTATION_IDLE_SECONDS`] on every rotation request.
    pub expires_at: UnixSeconds,
}

/// `POST /v1/rotations/{rotation_id}/records`: stages records re-encrypted under the new key
/// with their new IDs and unchanged versions. Excludes the roster (sent in commit). Re-sending
/// a record ID overwrites its staged entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageRecordsRequest {
    pub records: Vec<EncryptedRecord>,
}

impl StageRecordsRequest {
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
        self.records.iter().try_for_each(|record| {
            check(
                (1..=i64::MAX as u64).contains(&record.version),
                "version",
                "is out of range",
            )?;
            check_sealed_record(&record.sealed)
        })
    }
}

/// `POST /v1/rotations/{rotation_id}/alerts`: alerts under the new key, with their new IDs
/// and unchanged versions and times. A set may be spread over several requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageAlertsRequest {
    pub sets: Vec<StagedAlertSet>,
}

impl StageAlertsRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        let alerts = || self.sets.iter().flat_map(|set| &set.alerts);
        check(
            (1..=MAX_ALERTS_PER_REQUEST).contains(&alerts().count()),
            "alerts",
            "must have 1 to 2000 items",
        )?;
        for set in &self.sets {
            check(
                all_distinct(set.alerts.iter().map(|alert| alert.id)),
                "alerts",
                "has the same ID twice",
            )?;
            for alert in &set.alerts {
                check(
                    (1..=set.revision).contains(&alert.version),
                    "version",
                    "is not a revision of the set",
                )?;
                check(
                    alert.expires_at > alert.send_at,
                    "expires_at",
                    "must be after send_at",
                )?;
                crate::alerts::check_sealed_alert(&alert.sealed)?;
            }
        }
        Ok(())
    }
}

/// `POST /v1/rotations/{rotation_id}/commit`. In a single transaction, the server:
///
/// 1. verifies that `keys` matches the account's active device set exactly, returning
///    `device_set_mismatch` if a device was added via recovery or removed concurrently. On
///    mismatch, verify the current roster, re-plan, and re-confirm with the user if the
///    remaining device list changed. Any device listed by the server but absent from the
///    roster must be deleted and never given a key;
/// 2. verifies that the roster version is `current + 1` (`stale_version`) and that staged
///    record and alert counts match `record_count` and `alert_count` (`invalid_request` if
///    part of the upload is missing);
/// 3. replaces all records, alert sets, the roster, the wrapped recovery key and login key,
///    and every device's sealed key with the staged data;
/// 4. increments the key generation, clears `rotation_needed`, and resets the
///    [`crate::ChangesResponse`] cursor so every record and alert set is returned as changed;
/// 5. immediately queues urgent [`crate::PushBody::Sync`] pushes to all other devices,
///    including iPhones. Until an iPhone fetches the new key, incoming alerts display
///    “Upcoming event”.
///
/// Because alerts receive new IDs under the rotated key, the delivery deduplication constraint
/// cannot match previously sent alerts. Therefore, old alerts due by commit time are retained
/// and sent, while newly staged alerts already due at commit time are skipped. The notification
/// service extension retains the previous alert key for these in-flight alerts.
///
/// Channels retain their existing calendar IDs until devices re-register them under the new
/// IDs. Until then, a device receiving a sync push for an unrecognized calendar ID syncs all
/// calendars.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitRotationRequest {
    /// New account key sealed to each remaining device, including the committing device.
    pub keys: Vec<DeviceKey>,
    /// Updated roster containing the signed removal under its new record ID, which the server
    /// records as the account's roster ID.
    pub roster: EncryptedRecord,
    /// Recovery login key from the new roster. If different from the current key, the server
    /// replaces it and invalidates the old recovery key on commit. `wrapped_key` is always
    /// sealed to this key.
    pub recovery_login_key: PublicKey,
    pub wrapped_key: WrappedAccountKey,
    /// Number of distinct staged records uploaded, excluding the roster.
    pub record_count: u64,
    /// Number of distinct staged alerts uploaded across all sets.
    pub alert_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceKey {
    pub device_id: DeviceId,
    pub sealed_key: SealedAccountKey,
}

impl CommitRotationRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        check(!self.keys.is_empty(), "keys", "must not be empty")?;
        check(
            all_distinct(self.keys.iter().map(|key| key.device_id)),
            "keys",
            "has the same device twice",
        )?;
        check(
            (2..=i64::MAX as u64).contains(&self.roster.version),
            "roster",
            "has an impossible version",
        )?;
        check_sealed_record(&self.roster.sealed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitRotationResponse {
    pub generation: u32,
}
