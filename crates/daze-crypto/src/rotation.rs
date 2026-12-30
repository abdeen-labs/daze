//! Removing a device: a new account key, and everything stored sealed again under it.
//!
//! The same is done with nobody to remove when the account key may be known to a device that
//! isn't in the roster, such as one that only the server lists. The steps are the same, with an
//! empty list of devices.
//!
//! A removed device knows the old account key and everything derived from it, so refusing its
//! requests isn't enough. The device doing the removing:
//!
//! 1. syncs, verifies the roster against its pin, calls [`VerifiedRoster::plan_removal`], and
//!    **shows the user the devices that remain**, to confirm that they know every one;
//! 2. has the server revoke every device the plan removes and open a rotation, which freezes
//!    the account's data;
//! 3. syncs and plans again, and calls [`crate::RemovalPlan::confirm`] with the devices the
//!    user confirmed. That fails if the list is no longer the same: back to step 1. If the
//!    result is [`crate::Confirmed::NeedsRecoveryKey`], it makes a new recovery key, has the
//!    user write it down and confirm it, and adds it;
//! 4. calls [`Rotation::start`] and saves the new key in the Keychain as pending;
//! 5. calls [`Rotation::record`] for every record and [`Rotation::alert`] for every alert;
//! 6. calls [`Rotation::roster`], [`Rotation::seal_to_devices`] and
//!    [`Rotation::wrap_for_recovery`], which all act on the confirmed roster;
//! 7. uploads it all and commits. The server swaps everything at once or nothing at all.
//!    Then it pins the new roster, as the reviewed one too since the user has just confirmed
//!    it, and starts using the new key.
//!
//! If the roster on the server can't be opened or verified, the device plans with
//! [`VerifiedRoster::plan_repair`] on the last one it verified. The rest is the same, and the
//! version in step 6 is that of the record it writes over.
//!
//! If a record or an alert can't be opened or is [`Error::Misplaced`], leave it out and go on.
//! A removed device could have stored it to stop its own removal.
//!
//! Every ID the server sees is derived from the account key, so they all change too. Clients
//! match records across a rotation by the kind and key inside them.
//!
//! The generation is in every blob and in its associated data. A blob from before the
//! rotation is refused as [`Error::WrongGeneration`], and
//! changing the number makes it fail to open: the keys differ as well.
//!
//! # What this doesn't stop
//!
//! A removed device *working together with the server* can't read anything new and can't get
//! back in. But a device that was offline during the rotation still trusts the removed one,
//! as its pinned roster says it should. The two could hide the real rotation from it and show
//! it a continuation of the log that the removed device signed, splitting it off onto a key
//! they know. They could also forge the backup copy, with such a log, since the removed
//! device has seen the recovery PSK. Someone who hears only from the server can't tell either
//! from the truth. The split shows on the other devices, whose own changes stop arriving
//! there. After removing a device that was stolen and not just retired, the app should advise
//! making a new recovery key.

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

    /// Seals one record again. [`Error::Misplaced`] if `id` isn't the ID of its kind and key:
    /// under its new ID it would take the place of the record that does belong there.
    ///
    /// `None` means it isn't carried over: a deleted record has done
    /// its job, and the roster must go through [`Rotation::roster`], which has the
    /// removal in it.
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

    /// Seals one alert again. `alert_id` computes an alert's ID under the ID key it is given:
    /// with `daze_core::alerts::alert_id`, or [`IdKey::snoozed_alert_id`] for a snoozed one. It
    /// is asked for the old ID too, to check it.
    ///
    /// [`Error::Misplaced`] if `calendar` is neither the set of the event's calendar nor that of
    /// [`ONE_OFF_CALENDAR_KEY`], or if `alert` isn't the ID that `alert_id` computes, or if it
    /// computes none.
    ///
    /// `None` means the alert carries no event reference to compute an ID from. Drop it; the
    /// next sync of its calendar publishes it again.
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
