//! Account key rotation: generates a new account key and re-encrypts all stored data.
//!
//! Also used with an empty removal list when an unlisted device (e.g. one known only to the
//! server) may possess the account key.
//!
//! Because a removed device retains the old account key and all derived keys, revoking server
//! access alone is insufficient. The rotating device:
//!
//! 1. syncs, verifies the roster against its pin, calls [`VerifiedRoster::plan_removal`], and
//!    **displays the remaining devices to the user** for explicit confirmation;
//! 2. instructs the server to revoke every device removed by the plan and open a rotation
//!    (freezing account writes);
//! 3. syncs and re-plans, then calls [`crate::RemovalPlan::confirm`] with the user-confirmed
//!    device list (restarting at step 1 if the list changed). If this returns
//!    [`crate::Confirmed::NeedsRecoveryKey`], generates a new recovery key, has the user record
//!    and confirm it, and attaches it;
//! 4. calls [`Rotation::start`] and persists the new key in the Keychain as pending;
//! 5. re-encrypts every record via [`Rotation::record`] and every alert via [`Rotation::alert`];
//! 6. seals the updated roster, device keys, and recovery backup via [`Rotation::roster`],
//!    [`Rotation::seal_to_devices`], and [`Rotation::wrap_for_recovery`];
//! 7. uploads staged data and commits atomically, then pins the new roster (advancing both
//!    current and reviewed pins) and activates the new key.
//!
//! If the server's roster cannot be decrypted or verified, plan with
//! [`VerifiedRoster::plan_repair`] on the last locally verified roster; the remaining steps are
//! identical, using the server record's version in step 6.
//!
//! Skip any record or alert that fails to open or returns [`Error::Misplaced`], since a
//! malicious member could plant corrupt items to block its own removal.
//!
//! Because all server-visible IDs are derived from the account key, all IDs change on rotation.
//! Clients correlate records across rotations using the encrypted kind and key inside each
//! record.
//!
//! Each blob carries its key generation in both header and associated data: pre-rotation blobs
//! return [`Error::WrongGeneration`], and altering the generation header causes AEAD
//! authentication to fail.
//!
//! # Residual threat: collusion with an offline device
//!
//! A removed device colluding with the server cannot read new data or rejoin. However, a device
//! that was offline during the rotation still trusts the removed device per its pinned roster.
//! The server and removed device could withhold the real rotation and present a forged
//! continuation signed by the removed device, partitioning the offline device onto a key they
//! know (or forging a recovery backup copy using the recovery PSK the removed device saw).
//! A device communicating only via the server cannot distinguish this fork, though it becomes
//! visible when changes stop syncing with other devices. After removing a stolen (rather than
//! retired) device, advise the user to replace the recovery key.

use rand_core::CryptoRng;

use crate::share::Purpose;
use crate::{
    AccountKey, AlertId, CalendarId, ConfirmedRoster, DeviceId, DeviceKeys, Error, EventRef, IdKey,
    ONE_OFF_CALENDAR_KEY, RecordId, RecordKind, Result, SealedAccountKey, VerifiedRoster,
    WrappedAccountKey,
};

#[derive(Debug)]
pub struct Rotation {
    old: AccountKey,
    new: AccountKey,
    roster: VerifiedRoster,
}

/// A record under its new ID. Its version is unchanged, because its content is: an edit
/// waiting in another device's outbox is still based on the right version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResealedRecord {
    pub id: RecordId,
    pub version: u64,
    pub sealed: Vec<u8>,
}

/// An alert under its new IDs, with its version unchanged. The new alert set keeps the
/// revision of the old one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResealedAlert {
    pub calendar: CalendarId,
    pub alert: AlertId,
    pub version: u64,
    pub sealed: Vec<u8>,
}

impl Rotation {
    pub fn start(
        current: &AccountKey,
        remaining: ConfirmedRoster,
        rng: &mut impl CryptoRng,
    ) -> Result<Self> {
        let roster = remaining.into_roster();
        if roster.account_id() != current.account_id() {
            return Err(Error::InvalidRoster);
        }
        Ok(Self {
            old: current.clone(),
            new: current.next_generation(rng)?,
            roster,
        })
    }

    /// The confirmed roster, to pin after the commit.
    pub fn remaining(&self) -> &VerifiedRoster {
        &self.roster
    }

    pub fn new_key(&self) -> &AccountKey {
        &self.new
    }

    /// The new key for every device the user confirmed, including the sender itself: its copy
    /// saves it if it crashes between the commit and updating its Keychain.
    pub fn seal_to_devices(
        &self,
        sender: &DeviceKeys,
        rng: &mut impl CryptoRng,
    ) -> Result<Vec<(DeviceId, SealedAccountKey)>> {
        self.roster
            .devices()
            .iter()
            .map(|device| {
                let sealed = SealedAccountKey::seal(
                    &self.new,
                    &self.roster,
                    sender,
                    &device.keys,
                    &Purpose::Rotation,
                    rng,
                )?;
                Ok((device.keys.id(), sealed))
            })
            .collect()
    }

    pub fn wrap_for_recovery(&self, rng: &mut impl CryptoRng) -> Result<WrappedAccountKey> {
        self.roster.wrap_for_recovery(&self.new, rng)
    }

    /// Re-encrypts a single record under the new key. Returns [`Error::Misplaced`] if `id`
    /// does not match the record's embedded kind and key (preventing it from shadowing the
    /// legitimate record under the new ID).
    ///
    /// Returns `Ok(None)` for records omitted from the rotation: deleted tombstones are
    /// garbage-collected, and the roster must be sealed via [`Rotation::roster`].
    pub fn record(
        &self,
        id: RecordId,
        version: u64,
        sealed: &[u8],
        rng: &mut impl CryptoRng,
    ) -> Result<Option<ResealedRecord>> {
        let content = self.old.record_key().open(id, version, sealed)?;
        if id != self.old.id_key().record_id(content.kind, &content.key) {
            return Err(Error::Misplaced);
        }
        if content.body.is_none() || content.kind == RecordKind::ROSTER {
            return Ok(None);
        }
        let id = self.new.id_key().record_id(content.kind, &content.key);
        Ok(Some(ResealedRecord {
            id,
            version,
            sealed: self.new.record_key().seal(id, version, &content, rng)?,
        }))
    }

    /// Seals the confirmed roster as the version after `version`.
    pub fn roster(&self, version: u64, rng: &mut impl CryptoRng) -> Result<ResealedRecord> {
        let id = self.new.id_key().record_id(RecordKind::ROSTER, "");
        let version = version + 1;
        Ok(ResealedRecord {
            id,
            version,
            sealed: self
                .new
                .record_key()
                .seal(id, version, &self.roster.to_record()?, rng)?,
        })
    }

    /// Re-encrypts a single alert under the new key. `alert_id` derives an alert ID for a given
    /// [`IdKey`] (via `daze_core::alerts::alert_id`, or [`IdKey::snoozed_alert_id`] for snoozed
    /// alerts) and is invoked for both the old and new keys to validate placement.
    ///
    /// Returns [`Error::Misplaced`] if `calendar` matches neither the event's calendar nor
    /// [`ONE_OFF_CALENDAR_KEY`], or if `alert` does not match the derived ID.
    ///
    /// Returns `Ok(None)` if the alert has no embedded event reference; drop it and let the
    /// next calendar sync republish it.
    pub fn alert(
        &self,
        calendar: CalendarId,
        alert: AlertId,
        version: u64,
        sealed: &[u8],
        alert_id: impl Fn(&IdKey, &EventRef) -> Option<AlertId>,
        rng: &mut impl CryptoRng,
    ) -> Result<Option<ResealedAlert>> {
        let payload = self
            .old
            .alert_key()
            .open(calendar, alert, version, sealed)?;
        let Some(event) = &payload.event else {
            return Ok(None);
        };
        let (old_ids, new_ids) = (self.old.id_key(), self.new.id_key());
        let calendar_key = [ONE_OFF_CALENDAR_KEY, &event.calendar_key]
            .into_iter()
            .find(|key| old_ids.calendar_id(key) == calendar)
            .ok_or(Error::Misplaced)?;
        if alert_id(&old_ids, event) != Some(alert) {
            return Err(Error::Misplaced);
        }
        let calendar = new_ids.calendar_id(calendar_key);
        let alert = alert_id(&new_ids, event).ok_or(Error::Misplaced)?;
        Ok(Some(ResealedAlert {
            calendar,
            alert,
            version,
            sealed: self
                .new
                .alert_key()
                .seal(calendar, alert, version, &payload, rng),
        }))
    }
}
