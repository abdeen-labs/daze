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

/// What the user can do something about, ordered from highest to lowest severity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Attention {
    /// This device can't sync with the account anymore: it was removed, the account was
    /// deleted, it missed too much, or the server's device list can't be verified. The way out
    /// is [`crate::App::sign_out`], and then joining again. Goes away by itself if a good device
    /// list arrives.
    SignedOut,
    /// Someone who isn't in the device list used the recovery key. The way out is
    /// [`crate::App::replace_recovery_key`].
    RecoveryKeyUsed,
    /// Names of the devices that another device let in and the user hasn't acknowledged here.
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
