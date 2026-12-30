//! What the app shows about sync.

use serde::{Deserialize, Serialize};

/// Where this device stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// The app was opened without a server. Show nothing about accounts.
    #[default]
    Off,
    /// The device could join an account or create one.
    NoAccount,
    /// Creating the account was interrupted, or what is on this device hasn't been combined with
    /// the account yet. Sync goes on with it by itself.
    SettingUp,
    Member,
}

/// Why the last sync didn't get through. Nothing is lost, and Daze tries again by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Offline,
    ServerBusy,
    /// Before the first unlock after a restart.
    SecretsUnavailable,
    /// Anything else. The log says what.
    Failed,
}

/// Something the user has to know or do, the most serious first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Attention {
    /// The server's device list isn't a continuation of the one this device trusts, so somebody
    /// may be tampering. Offer to repair it: a removal of no device, or of one they suspect. It
    /// stays, also if the list is in order again, until the user has reviewed the device list or
    /// removed a device.
    DeviceListAlarm,
    /// The server lets in a device that no device of the account signed for. Offer the device
    /// list.
    UnlistedDevices,
    /// A device that never was in the signed list has used the recovery key. Offer a removal of no
    /// device, which replaces the account key and the recovery key.
    RecoveryKeyExposed,
    /// The signed device list no longer has this device. That is certain. Offer to forget the
    /// account here and to pair again.
    RemovedFromAccount,
    /// The same, but only the server says so. Keep everything until the user decides.
    ServerSaysRemoved,
    /// The server doesn't know this device: the account was deleted, or this is another server.
    NotRecognized,
    /// The account key was replaced while this device was away, by one it never heard of. It has
    /// to forget the account and be paired again. Nothing on the device is lost.
    PairAgain,
    /// A device left the account and still has its key. Offer to remove it. If the device list
    /// shows none that left, it was one outside the list: offer a removal of no device.
    RemovalNeeded,
    /// A removal that was begun here isn't what the user agreed to anymore. Show the device
    /// list, so that they can plan it again or drop it.
    RemovalUnfinished,
    /// Devices, by name, that lost access when the device list was repaired. The user's own have
    /// to be paired again.
    DevicesLeftOut(Vec<String>),
    /// Devices, by name, that joined since the user last looked at the list.
    NewDevices(Vec<String>),
    /// Something can only be read by a newer version of Daze.
    UpdateNeeded,
    /// The account has no room for the alerts of more calendars, so some won't reach the phone.
    TooManyCalendars,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncStatus {
    pub phase: Phase,
    pub is_syncing: bool,
    /// Unix seconds. `None` before the first one since Daze was opened.
    pub synced_at: Option<i64>,
    pub trouble: Option<Trouble>,
    pub attention: Vec<Attention>,
}
