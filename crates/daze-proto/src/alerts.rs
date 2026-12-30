//! Alert sets: for each calendar, every alert of the next 90 days.
//!
//! # Publishing without overwriting newer work
//!
//! A set has a revision, 0 before the first upload and one higher after each. A device must
//! go in this order:
//!
//! 1. Get the set's revision, and bring its own copy of the set up to it.
//! 2. **Then** sync the calendar with Google or iCloud.
//! 3. Work out the alerts and upload the difference, on top of the revision from step 1.
//!
//! If another device publishes at any time after step 1, the upload is `stale_revision` and
//! the device starts over, sync included. Reading the revision after the sync would be wrong:
//! a device could then replace alerts made from newer events with its older ones. The server
//! can't check that a device synced, so this order is the client's duty.
//!
//! # Differences, not whole sets
//!
//! An upload can replace the set, but normally carries only what changed. Encrypting picks a
//! new nonce each time, so an unchanged alert would come out different and can't be recognized
//! by the server; sending all of it would cost over a megabyte for 1,500 alerts, on every
//! sync, from an iPhone with seconds of background time. The usual difference is a day's worth
//! of alerts entering the 90-day window. The device compares against its own decrypted copy of
//! the set. If the other device published in between, it fetches only what is newer than its
//! copy ([`AlertSetQuery::since`]).
//!
//! # Sending
//!
//! - Alerts go to iPhones. A Mac sends its own.
//! - An alert is due once per device, alert ID and `send_at`, whichever set it is in and
//!   however often it is uploaded. Enforce that with a unique constraint on the delivery.
//!   Including `send_at` lets an event that was moved alert again.
//! - An alert that is new to the server with `send_at` in the past is sent at once if it
//!   hasn't expired: the event was only just created.
//! - An alert that has expired is dropped from its set without a new revision. Devices do the
//!   same with their copies.

use serde::{Deserialize, Serialize};

use crate::{
    AlertId, AlertSetRevision, Blob, CalendarId, Dismissal, Invalid, UnixSeconds, all_distinct,
    check,
};

/// The only sizes an encrypted alert can have, before Base64: `daze_crypto::ALERT_BUCKETS`
/// plus 45. The server refuses any other, so a client that forgets to pad is found out
/// before it gives anything away.
pub const SEALED_ALERT_LENS: [usize; 3] = [512 + 45, 1024 + 45, 2048 + 45];
/// Alerts per upload. Larger sets go up in several differences, removals last, so that the
/// set never lacks an alert it should have.
pub const MAX_ALERTS_PER_REQUEST: usize = 2_000;
/// More than this in one set is `too_large`.
pub const MAX_ALERTS_PER_SET: usize = 10_000;
/// How far ahead `send_at` may be: 90 days, and one more for time zones and clocks.
pub const MAX_SEND_AHEAD_SECONDS: i64 = 91 * 24 * 60 * 60;
pub const MAX_ALERTS_PER_PAGE: u32 = 1_000;
pub const MAX_DISMISSALS_PER_REQUEST: usize = 500;

/// An alert to upload. `sealed` is bound to the account, the calendar, `id`, the generation,
/// and as its version the revision this upload creates (`base_revision + 1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertUpload {
    pub id: AlertId,
    pub send_at: UnixSeconds,
    /// When the event ends, and at least a minute after `send_at`, so that an event of no
    /// length still alerts. The server stops trying then, and passes it on as
    /// `apns-expiration`.
    pub expires_at: UnixSeconds,
    pub sealed: Blob,
}

impl AlertUpload {
    pub fn validate(&self) -> Result<(), Invalid> {
        check(self.send_at >= 0, "send_at", "is before 1970")?;
        check(
            self.expires_at > self.send_at,
            "expires_at",
            "must be after send_at",
        )?;
        check_sealed_alert(&self.sealed)
    }
}

pub(crate) fn check_sealed_alert(sealed: &Blob) -> Result<(), Invalid> {
    check(
        SEALED_ALERT_LENS.contains(&sealed.0.len()),
        "sealed",
        "is not padded to an allowed size",
    )
}

/// `POST /v1/alert-sets/{calendar_id}`. All of it is applied, or none.
///
/// Fails with `stale_revision` if the set isn't at `base_revision`, `stale_generation`,
/// `rotation_in_progress` or `too_large`. After a lost answer, a retry is `stale_revision`
/// too; fetching what is newer then turns up the device's own upload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishAlertsRequest {
    pub generation: u32,
    /// The set's revision before the calendar was synced; 0 if there is no set.
    pub base_revision: u64,
    #[serde(flatten)]
    pub change: AlertSetChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AlertSetChange {
    /// These alerts and no others: the first upload, a device that lost its copy, or, with
    /// none at all, a calendar that is gone.
    Replace { alerts: Vec<AlertUpload> },
    /// Add or overwrite `upsert`, delete `remove`, keep the rest. Removing an alert that isn't
    /// there is fine: it may have expired.
    Delta {
        upsert: Vec<AlertUpload>,
        remove: Vec<AlertId>,
    },
}

impl PublishAlertsRequest {
    /// `now` is the server's clock.
    pub fn validate(&self, now: UnixSeconds) -> Result<(), Invalid> {
        check(
            self.base_revision < i64::MAX as u64,
            "base_revision",
            "is too large",
        )?;
        let (alerts, removed): (_, &[AlertId]) = match &self.change {
            AlertSetChange::Replace { alerts } => (alerts, &[]),
            AlertSetChange::Delta { upsert, remove } => (upsert, remove),
        };
        check(
            alerts.len() <= MAX_ALERTS_PER_REQUEST && removed.len() <= MAX_ALERTS_PER_SET,
            "alerts",
            "has too many items",
        )?;
        let ids = alerts.iter().map(|alert| alert.id);
        check(
            all_distinct(ids.chain(removed.iter().copied())),
            "alerts",
            "has the same ID twice",
        )?;
        let latest = now.saturating_add(MAX_SEND_AHEAD_SECONDS);
        for alert in alerts {
            alert.validate()?;
            check(alert.send_at <= latest, "send_at", "is over 90 days away")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishAlertsResponse {
    /// `base_revision + 1`.
    pub revision: u64,
}

/// `GET /v1/alert-sets`: every set that has been published to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertSetsResponse {
    pub generation: u32,
    pub sets: Vec<AlertSetRevision>,
}

/// The query of `GET /v1/alert-sets/{calendar_id}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertSetQuery {
    /// The generation of the device's copy. If it isn't current: `stale_generation`.
    pub generation: u32,
    /// The revision of the device's copy; 0 for the whole set.
    pub since: u64,
    /// The `next` of the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<AlertId>,
}

/// One page of a set, at most [`MAX_ALERTS_PER_PAGE`] alerts in order of ID. A calendar
/// without a set gives revision 0 and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertSetResponse {
    /// If this differs from the previous page's, the set changed: start over.
    pub revision: u64,
    /// These are all the alerts, not only newer ones: throw the old copy away. Always so for
    /// `since` 0, and when the server no longer knows what was removed since then. It must
    /// remember removals for at least 30 days, unless a set has more than
    /// [`MAX_ALERTS_PER_SET`] of them.
    pub full: bool,
    /// Those whose version is above `since`, or all of them.
    pub alerts: Vec<EncryptedAlert>,
    /// Removed since. Only on the first page.
    pub removed: Vec<AlertId>,
    /// Absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<AlertId>,
}

/// An alert as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedAlert {
    pub id: AlertId,
    /// The set's revision when this alert was uploaded, which `sealed` is bound to.
    pub version: u64,
    pub send_at: UnixSeconds,
    pub expires_at: UnixSeconds,
    pub sealed: Blob,
}

/// `POST /v1/dismissals`: the user dismissed these on one device.
///
/// The server cancels any delivery of them it hasn't finished, records them for
/// [`crate::ChangesResponse`], and pushes [`crate::PushBody::Dismiss`] to the account's other
/// devices. An alert it doesn't know is not an error.
///
/// To snooze, dismiss the alert and then publish a new one, with the new time, to the set
/// whose calendar ID comes from `daze_crypto::ONE_OFF_CALENDAR_KEY`. That set isn't tied to a
/// calendar, so step 2 of publishing doesn't apply, and no calendar's sync removes the alert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DismissRequest {
    pub dismissals: Vec<Dismissal>,
}

impl DismissRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        check(
            (1..=MAX_DISMISSALS_PER_REQUEST).contains(&self.dismissals.len()),
            "dismissals",
            "must have 1 to 500 items",
        )
    }
}

/// Which set an alert in a rotation belongs to; see [`crate::StageAlertsRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedAlertSet {
    pub calendar_id: CalendarId,
    /// The old set's revision, which the new set keeps.
    pub revision: u64,
    pub alerts: Vec<EncryptedAlert>,
}
