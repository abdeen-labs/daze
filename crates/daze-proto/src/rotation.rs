//! Replacing the account key after a device is removed.

use serde::{Deserialize, Serialize};

use crate::records::check_sealed_record;
use crate::{
    DeviceId, EncryptedRecord, Invalid, MAX_ALERTS_PER_REQUEST, MAX_RECORDS_PER_REQUEST, PublicKey,
    RotationId, SealedAccountKey, StagedAlertSet, UnixSeconds, WrappedAccountKey, all_distinct,
    check,
};

/// A rotation that hears nothing for this long is dropped, and writes are allowed again.
pub const ROTATION_IDLE_SECONDS: i64 = 10 * 60;

/// `POST /v1/rotations`: start replacing the account key.
///
/// Removing a device takes two steps, so that a crash between them leaves nothing unsafe:
///
/// 1. `DELETE /v1/devices/{device_id}` refuses the device from then on (`device_removed`),
///    deletes its push token, pairing sessions and encrypted key, and sets `rotation_needed`
///    on the account. A device may remove itself, to sign out; another then does the rest.
///    This is only the server's bookkeeping. What the other devices go by is the signed
///    removal in the roster, which comes with the commit.
/// 2. A rotation, by any remaining device, replaces everything the removed one could decrypt.
///    `daze_crypto::rotation` says how. That includes showing the user which devices remain,
///    before step 1. The plan may remove more devices than were asked for, namely those
///    brought in by a device it doesn't trust: delete each of them too. It may also require
///    a new recovery key, which goes with the commit.
///
/// While a rotation is open the account is frozen. Reading works and alerts are sent, but
/// writes to records, alert sets, channels, recovery and pairing are `rotation_in_progress`,
/// so what the rotating device reads is complete. It reads everything, uploads it re-encrypted
/// in any number of requests, and commits. Until then nothing changes for anyone, and
/// `DELETE /v1/rotations/{rotation_id}` gives up.
///
/// Fails with `stale_generation`, or `rotation_in_progress` if another device has one open.
/// Only the device that opened a rotation can use it; for others it is `not_found`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRotationRequest {
    /// The generation being replaced.
    pub generation: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRotationResponse {
    pub rotation_id: RotationId,
    /// Every request to the rotation moves this [`ROTATION_IDLE_SECONDS`] ahead.
    pub expires_at: UnixSeconds,
}

/// `POST /v1/rotations/{rotation_id}/records`: records under the new key, with their new IDs
/// and unchanged versions. The roster isn't one of them; it goes with the commit. Sending an
/// ID again overwrites it.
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

/// `POST /v1/rotations/{rotation_id}/commit`. In one transaction the server:
///
/// 1. checks that `keys` has exactly the account's devices, or `device_set_mismatch`: one was
///    added by recovery or removed meanwhile. Verify the current roster, plan again, and
///    let the user confirm again if the list differs. A device that the server lists but the
///    roster doesn't must be deleted, and never given a key;
/// 2. checks that the roster is one version above the current one (`stale_version`), and both
///    counts, or `invalid_request`: a part went missing;
/// 3. replaces all records and alert sets with the uploaded ones, the roster, the backup copy
///    and its login key, and every device's encrypted key;
/// 4. raises the generation by one, clears `rotation_needed`, and starts the cursor of
///    [`crate::ChangesResponse`] over, with every record and set counted as changed;
/// 5. tells the other devices at once with [`crate::PushBody::Sync`], iPhones included. Until
///    an iPhone has fetched the new key, its alerts read “Upcoming event”.
///
/// Alerts have new IDs now, so the unique constraint doesn't recognize one that was already
/// sent. Therefore an old alert that is due by the time of the commit is kept and sent, and
/// a new one that is due by then is ignored. The notification extension keeps the previous
/// alert key for these.
///
/// Channels keep the calendar IDs they had. Devices register theirs again under the new IDs.
/// Meanwhile a device that is told to sync a calendar it doesn't know syncs all of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitRotationRequest {
    /// The new account key for each remaining device, the committing one included.
    pub keys: Vec<DeviceKey>,
    /// The roster with the signed removal, under its new record ID, which the server remembers.
    pub roster: EncryptedRecord,
    /// The recovery login key of that roster. It differs from the present one if the removal
    /// required a new recovery key. The server then replaces the login key, and the old one
    /// stops working with this commit. `wrapped_key` is always sealed to the key given here.
    pub recovery_login_key: PublicKey,
    pub wrapped_key: WrappedAccountKey,
    /// How many different records were uploaded, not counting the roster.
    pub record_count: u64,
    /// How many different alerts were uploaded, over all sets.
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
