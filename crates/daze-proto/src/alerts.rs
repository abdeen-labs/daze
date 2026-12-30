//! Alert sets: for each calendar, all alerts due within the next 90 days.
//!
//! # Publishing without overwriting newer work
//!
//! Each set has a revision starting at 0 before the first upload and incrementing by 1 on each
//! publish. Clients must follow this order:
//!
//! 1. Fetch the set's revision and bring the local copy of the set up to that revision.
//! 2. **Then** sync the calendar with Google or iCloud.
//! 3. Compute the alerts and upload the delta on top of the revision from step 1.
//!
//! If another device publishes after step 1, the upload fails with `stale_revision` and the
//! device must restart from step 1 (including the calendar sync). Reading the revision after
//! syncing would allow a device to overwrite alerts computed from newer events with stale ones.
//! Because the server cannot verify that a calendar sync occurred, clients must enforce this
//! ordering.
//!
//! # Deltas instead of full sets
//!
//! An upload may replace the entire set, but normally carries only changes. Because encryption
//! uses a fresh nonce each time, unchanged alerts produce different ciphertexts and cannot be
//! deduplicated by the server; uploading an entire set of 1,500 alerts on every sync would
//! exceed 1 MB during a short iOS background refresh. Typical deltas contain only a day's worth
//! of alerts entering the 90-day window. Clients diff against their local decrypted copy of the
//! set, fetching only updates newer than that copy via [`AlertSetQuery::since`].
//!
//! # Delivery
//!
//! - Alert pushes are sent to iOS devices; macOS devices schedule their own local alerts.
//! - Each alert is delivered at most once per `(device, alert_id, send_at)` regardless of which
//!   alert set contains it or how many times it is uploaded (enforced by a unique constraint on
//!   deliveries). Including `send_at` ensures a rescheduled event alerts again.
//! - A newly uploaded alert with `send_at` in the past is sent immediately if not yet expired
//!   (e.g. a newly created imminent event).
//! - Expired alerts are dropped from their set without incrementing the revision; clients prune
//!   their local copies the same way.

use serde::{Deserialize, Serialize};

use crate::{
    AlertId, AlertSetRevision, Blob, CalendarId, Dismissal, Invalid, UnixSeconds, all_distinct,
    check,
};

/// Allowed encrypted alert sizes before Base64 (`daze_crypto::ALERT_BUCKETS` + 45). The server
/// rejects any other size so an unpadded client is caught before leaking plaintext length.
pub const SEALED_ALERT_LENS: [usize; 3] = [512 + 45, 1024 + 45, 2048 + 45];
/// Maximum alerts per upload request. Larger updates are split across multiple deltas with
/// removals last so the set is never temporarily missing active alerts.
pub const MAX_ALERTS_PER_REQUEST: usize = 2_000;
/// Maximum active alerts per set; exceeding this returns `too_large`.
pub const MAX_ALERTS_PER_SET: usize = 10_000;
/// Maximum horizon for `send_at`: 90 days plus 1 day buffer for time zones and clock skew.
pub const MAX_SEND_AHEAD_SECONDS: i64 = 91 * 24 * 60 * 60;
pub const MAX_ALERTS_PER_PAGE: u32 = 1_000;
pub const MAX_DISMISSALS_PER_REQUEST: usize = 500;

/// An alert to upload. `sealed` is bound to the account, calendar, `id`, key generation, and
/// the revision created by this upload (`base_revision + 1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertUpload {
    pub id: AlertId,
    pub send_at: UnixSeconds,
    /// Event end time, at least one minute after `send_at` so zero-duration events still alert.
    /// Delivery stops at this timestamp and it is passed to APNs as `apns-expiration`.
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

/// `POST /v1/alert-sets/{calendar_id}`. Applied atomically.
///
/// Fails with `stale_revision` if the set is not at `base_revision`, `stale_generation`,
/// `rotation_in_progress`, or `too_large`. Retrying after a lost response also returns
/// `stale_revision`; fetching changes since `base_revision` then returns the device's own
/// upload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishAlertsRequest {
    pub generation: u32,
    /// Set revision before syncing the calendar, or 0 if the set does not yet exist.
    pub base_revision: u64,
    #[serde(flatten)]
    pub change: AlertSetChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AlertSetChange {
    /// Replaces the entire set: used for the initial upload, after losing local state, or with
    /// an empty list when a calendar is deleted.
    Replace { alerts: Vec<AlertUpload> },
    /// Upserts `upsert`, deletes `remove`, and preserves all other alerts. Removing an absent
    /// alert ID is allowed (it may have expired).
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

/// Query parameters for `GET /v1/alert-sets/{calendar_id}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertSetQuery {
    /// Key generation of the device's local copy; fails with `stale_generation` if outdated.
    pub generation: u32,
    /// Revision of the device's local copy, or 0 to fetch the full set.
    pub since: u64,
    /// Pagination cursor from the previous page's `next`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<AlertId>,
}

/// One page of an alert set, up to [`MAX_ALERTS_PER_PAGE`] alerts ordered by ID. A calendar
/// with no set returns revision 0 and empty lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertSetResponse {
    /// If this differs from the previous page's revision, the set changed mid-pagination;
    /// restart from page 1.
    pub revision: u64,
    /// When true, this response represents the complete set and the client must discard its
    /// local copy. Always true when `since == 0` or when removal history prior to `since` has
    /// been pruned. The server retains removals for at least 30 days, up to
    /// [`MAX_ALERTS_PER_SET`] per set.
    pub full: bool,
    /// Alerts with `version > since`, or all alerts when `full` is true.
    pub alerts: Vec<EncryptedAlert>,
    /// Alert IDs removed since `since`. Populated only on the first page.
    pub removed: Vec<AlertId>,
    /// Pagination cursor; absent on the final page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<AlertId>,
}

/// Stored encrypted alert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedAlert {
    pub id: AlertId,
    /// Set revision when this alert was uploaded (bound into `sealed`).
    pub version: u64,
    pub send_at: UnixSeconds,
    pub expires_at: UnixSeconds,
    pub sealed: Blob,
}

/// `POST /v1/dismissals`: records alerts dismissed by the user on one device.
///
/// The server cancels any pending deliveries for these alerts, records them for
/// [`crate::ChangesResponse`], and pushes [`crate::PushBody::Dismiss`] to the account's other
/// devices. Dismissing an unknown alert is not an error.
///
/// To snooze an alert, dismiss it and publish a new alert with the snoozed time to the alert
/// set whose calendar ID is derived from `daze_crypto::ONE_OFF_CALENDAR_KEY`. Because that set
/// is not backed by a calendar provider, step 2 of publishing does not apply and calendar syncs
/// will not remove snoozed alerts.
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
