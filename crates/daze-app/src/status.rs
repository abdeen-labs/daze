//! Sync status types exposed to the host app.

use serde::{Deserialize, Serialize};

/// Sync lifecycle phase for this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// Opened without a sync server; hide account UI.
    #[default]
    Off,
    /// Not in an account; can create, join, or recover one.
    NoAccount,
    /// Account creation or initial merge is in progress and resumes automatically.
    SettingUp,
    Member,
}

/// Reason the last sync attempt failed. No data is lost; sync retries automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Offline,
    ServerBusy,
    /// Keychain locked (e.g., before first unlock after restart).
    SecretsUnavailable,
    /// Unclassified failure; see logs for details.
    Failed,
}

/// Actionable sync warnings and alerts, ordered from highest to lowest severity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Attention {
    /// The server's device list does not descend from this device's trusted list,
    /// indicating possible tampering. Offer a repair via `plan_removal` (empty list
    /// or suspected device). Persists across valid rosters until reviewed or repaired.
    DeviceListAlarm,
    /// The server lists a device not signed into the trusted device list.
    UnlistedDevices,
    /// An unlisted device used the recovery key. Offer a key-rotation-only removal
    /// to rotate both the account key and recovery key.
    RecoveryKeyExposed,
    /// The signed device list no longer includes this device. Offer to forget the
    /// account locally and pair again.
    RemovedFromAccount,
    /// The server reports this device as removed without a signed roster confirming it.
    /// Retain local state until the user decides.
    ServerSaysRemoved,
    /// The server does not recognize this device (account deleted or different server).
    NotRecognized,
    /// Account key was rotated by an unknown device while offline. Forget the account
    /// locally and pair again; local data is preserved.
    PairAgain,
    /// A device left the account while still holding the account key. Offer to remove
    /// devices with `has_left` (or run a key-rotation-only removal if none are listed).
    RemovalNeeded,
    /// An in-progress removal no longer matches what the user confirmed. Re-plan or
    /// abandon it from the device list.
    RemovalUnfinished,
    /// Names of devices that lost access during a roster repair; any belonging to the
    /// user must be paired again.
    DevicesLeftOut(Vec<String>),
    /// Names of devices added since the user last reviewed the device list.
    NewDevices(Vec<String>),
    /// Another device wrote data requiring a newer version of Daze.
    UpdateNeeded,
    /// Account reached the maximum number of calendars with server-scheduled alerts.
    TooManyCalendars,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncStatus {
    pub phase: Phase,
    pub is_syncing: bool,
    /// Unix seconds, or `None` until the first sync completes since launch.
    pub synced_at: Option<i64>,
    pub trouble: Option<Trouble>,
    pub attention: Vec<Attention>,
}
