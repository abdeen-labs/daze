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
    /// This device can no longer sync with the account: it was removed, the account was
    /// deleted, too many updates were missed, or the server's device list failed verification.
    /// Recover by calling [`crate::App::sign_out`] and re-joining. Clears automatically if a
    /// valid device list arrives.
    SignedOut,
    /// A device not in the signed device list used the recovery key. Resolve via
    /// [`crate::App::replace_recovery_key`].
    RecoveryKeyUsed,
    /// Names of devices approved by another device that have not been acknowledged here.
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
