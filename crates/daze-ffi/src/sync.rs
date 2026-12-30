//! End-to-end encrypted sync account, device management, and push notifications.
//!
//! Accounts have no username or password; membership is defined by the signed device
//! list and a paper recovery key. All server-relayed payloads are end-to-end encrypted.
//!
//! Without `sync_server` in [`EngineConfig`](crate::EngineConfig), sync state is `Off`
//! and all sync methods (except listeners) fail with [`SyncError::NoServer`].

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use daze_app as app;
use daze_sync as s;
use jiff::Timestamp;

use crate::convert::{each, same_cases};
use crate::engine::{DazeEngine, SecretStore, Secrets};
use crate::error::SyncError;
use crate::types::*;

type Result<T, E = SyncError> = std::result::Result<T, E>;

fn millis(seconds: i64) -> i64 {
    seconds.saturating_mul(1000)
}

// ----- Configuration -------------------------------------------------------------------------

/// Sync server configuration.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncServerConfig {
    /// Hostname (e.g. `alerts.example.com`) with optional port; no scheme or path.
    /// Loopback addresses use HTTP for local development; all other hosts use HTTPS.
    pub host: String,
    pub device: DeviceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceKind {
    Mac,
    Iphone,
}

same_cases! {
    s::ThisDevice => DeviceKind { Mac, Iphone }
    app::Phase => SyncPhase { Off, NoAccount, SettingUp, Member }
    app::Trouble => SyncTrouble { Offline, ServerBusy, SecretsUnavailable, Failed }
    s::PushEnvironment => PushEnvironmentView { Development, Production }
    s::RemovalOutcome => RemovalOutcomeView { Done, ConfirmAgain }
}

// ----- State -------------------------------------------------------------------------------

/// Sync lifecycle phase for this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncPhase {
    /// Opened without a sync server; hide account UI.
    Off,
    /// Not in an account; can create, join, or recover one.
    NoAccount,
    /// Account creation or initial merge is in progress and resumes automatically.
    SettingUp,
    Member,
}

/// Reason the last sync attempt failed. No data is lost; sync retries automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncTrouble {
    Offline,
    ServerBusy,
    /// Keychain locked (e.g., before first unlock after restart).
    SecretsUnavailable,
    /// Unclassified failure; see logs for details.
    Failed,
}

/// Actionable sync warnings and alerts. A key-rotation-only removal is `plan_removal`
/// with an empty device list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncAttention {
    /// The server's device list does not descend from this device's trusted list,
    /// indicating possible tampering. Offer a repair via `plan_removal` (empty list
    /// or suspected device).
    DeviceListAlarm,
    /// The server lists a device not signed into the trusted device list. Show the device list.
    UnlistedDevices,
    /// An unlisted device used the recovery key. Offer a key-rotation-only removal,
    /// which requires generating a new recovery key.
    RecoveryKeyExposed,
    /// Another device removed this device from the signed list. Offer to forget the
    /// account locally and pair again.
    RemovedFromAccount,
    /// The server claims this device was removed, without a signed roster confirming it.
    /// Surface this distinction and retain local state until the user decides.
    ServerSaysRemoved,
    /// The server does not recognize this device (likely because the account was deleted
    /// elsewhere). Offer to forget the account locally.
    NotRecognized,
    /// Too many key rotations occurred while offline to verify continuity. Offer to forget
    /// the account locally and pair again; local data is preserved.
    PairAgain,
    /// A device left the account while still holding the account key. Offer to remove it
    /// (or run a key-rotation-only removal if no device has `has_left`).
    RemovalNeeded,
    /// An in-progress removal no longer matches what the user confirmed. Re-plan and
    /// confirm, or cancel via `abandon_removal`.
    RemovalUnfinished,
    /// Devices that lost access during a roster repair. Any belonging to the user must
    /// be paired again.
    DevicesLeftOut { names: Vec<String> },
    /// Devices added since the user last reviewed the device list.
    NewDevices { names: Vec<String> },
    /// Another device wrote data requiring a newer version of Daze.
    UpdateNeeded,
    /// Account reached the maximum number of calendars with server-scheduled alerts.
    /// Alerts for additional calendars will only fire on iPhone while Daze is open.
    TooManyCalendars,
}

impl From<app::Attention> for SyncAttention {
    fn from(attention: app::Attention) -> Self {
        use app::Attention as A;
        match attention {
            A::DeviceListAlarm => Self::DeviceListAlarm,
            A::UnlistedDevices => Self::UnlistedDevices,
            A::RecoveryKeyExposed => Self::RecoveryKeyExposed,
            A::RemovedFromAccount => Self::RemovedFromAccount,
            A::ServerSaysRemoved => Self::ServerSaysRemoved,
            A::NotRecognized => Self::NotRecognized,
            A::PairAgain => Self::PairAgain,
            A::RemovalNeeded => Self::RemovalNeeded,
            A::RemovalUnfinished => Self::RemovalUnfinished,
            A::DevicesLeftOut(names) => Self::DevicesLeftOut { names },
            A::NewDevices(names) => Self::NewDevices { names },
            A::UpdateNeeded => Self::UpdateNeeded,
            A::TooManyCalendars => Self::TooManyCalendars,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncState {
    pub phase: SyncPhase,
    pub is_syncing: bool,
    /// `None` until the first sync completes since launch.
    pub last_synced_ms: Option<i64>,
    pub trouble: Option<SyncTrouble>,
    /// Ordered from highest to lowest severity.
    pub attention: Vec<SyncAttention>,
}

impl From<app::SyncStatus> for SyncState {
    fn from(status: app::SyncStatus) -> Self {
        Self {
            phase: status.phase.into(),
            is_syncing: status.is_syncing,
            last_synced_ms: status.synced_at.map(millis),
            trouble: status.trouble.map(Into::into),
            attention: each(status.attention),
        }
    }
}

/// Foreign callback for sync state updates. Invoked on a background thread; do not
/// re-enter the engine synchronously inside either method.
#[uniffi::export(foreign)]
pub trait SyncStateListener: Send + Sync {
    fn sync_changed(&self, state: SyncState);
    /// Alerts dismissed on another device; remove matching local notifications.
    fn alerts_dismissed(&self, alert_ids: Vec<String>);
}

struct Listener(Arc<dyn SyncStateListener>);

impl app::SyncListener for Listener {
    fn sync_changed(&self, status: app::SyncStatus) {
        self.0.sync_changed(status.into());
    }

    fn alerts_dismissed(&self, notification_ids: Vec<String>) {
        self.0.alerts_dismissed(notification_ids);
    }
}

// ----- Recovery key --------------------------------------------------------------------------

/// Newly generated recovery key for the user to record offline. Display `text`, hide it,
/// prompt for the two groups indexed by `groups_to_confirm`, and pass them to `confirm`.
/// Never log, persist, or copy the key text to the clipboard.
#[derive(uniffi::Object)]
pub struct RecoveryKey(s::RecoveryKeyDraft);

/// Confirmed recovery key proving the user verified the required groups.
#[derive(uniffi::Object)]
pub struct WrittenRecoveryKey(Arc<s::ConfirmedRecoveryKey>);

#[uniffi::export]
impl RecoveryKey {
    /// Nine hyphen-separated four-character groups.
    pub fn text(&self) -> String {
        self.0.text().to_string()
    }

    /// Zero-based indices of the two groups to prompt the user to confirm.
    pub fn groups_to_confirm(&self) -> Vec<u32> {
        let groups = self.0.groups_to_confirm();
        groups.iter().map(|group| *group as u32).collect()
    }

    /// Verifies the two groups in the order returned by `groups_to_confirm`.
    /// Fails with `RecoveryKeyMismatch` on mismatch so the user can retry.
    pub fn confirm(&self, first: String, second: String) -> Result<Arc<WrittenRecoveryKey>> {
        let key = self.0.confirm([&first, &second])?;
        Ok(Arc::new(WrittenRecoveryKey(Arc::new(key))))
    }
}

// ----- Pairing -----------------------------------------------------------------------------

/// Pairing session paired with a cached copy of its display code so `code()` can be
/// read without blocking on network requests holding `inner`.
struct Attempt<T> {
    inner: Arc<tokio::sync::Mutex<T>>,
    code: Mutex<Option<String>>,
}

impl<T> Attempt<T> {
    fn new(inner: T, code: fn(&T) -> Option<String>) -> Self {
        Self {
            code: Mutex::new(code(&inner)),
            inner: Arc::new(tokio::sync::Mutex::new(inner)),
        }
    }

    async fn update(&self, code: fn(&T) -> Option<String>) {
        let now = code(&*self.inner.lock().await);
        *self.shown() = now;
    }

    fn shown(&self) -> MutexGuard<'_, Option<String>> {
        self.code.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn joining_code(joining: &s::Joining) -> Option<String> {
    joining.code().map(|code| code.to_string())
}

fn invite_code(invite: &s::Invite) -> Option<String> {
    invite.code().map(|code| code.to_string())
}

/// Pending pairing session for this device joining an account. Poll `check_joining`
/// roughly once per second.
#[derive(uniffi::Object)]
pub struct JoiningDevice(Attempt<s::Joining>);

#[uniffi::export]
impl JoiningDevice {
    /// QR code payload on Mac; returns `None` once consumed or on iPhone. Hide the QR
    /// code when `None`. Never log this value.
    pub fn code(&self) -> Option<String> {
        self.0.shown().clone()
    }
}

/// Pairing invite created by a Mac to admit an iPhone. Poll `check_invite` roughly once
/// per second.
#[derive(uniffi::Object)]
pub struct PhoneInvite(Attempt<s::Invite>);

#[uniffi::export]
impl PhoneInvite {
    /// QR code payload; returns `None` once consumed. Hide the QR code when `None`.
    /// Never log this value.
    pub fn code(&self) -> Option<String> {
        self.0.shown().clone()
    }
}

/// Pairing code from a new Mac scanned by an iPhone already in the account.
#[derive(uniffi::Object)]
pub struct ScannedMac(Arc<tokio::sync::Mutex<s::ScannedMacCode>>);

// ----- Devices -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AddedByView {
    /// Created the account.
    Itself,
    /// Approved by another device. `name` is `None` if that device is no longer in the
    /// list, or empty if it has not published a name yet.
    Device { id: String, name: Option<String> },
    /// Joined using the recovery key.
    RecoveryKey,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceView {
    pub id: String,
    /// Empty until the device publishes its name.
    pub name: String,
    pub added_by: AddedByView,
    pub added_ms: i64,
    pub is_this_device: bool,
    /// True until confirmed on this device via `mark_devices_reviewed` or a removal.
    /// Newly paired or recovered devices initially mark all other devices as new.
    pub is_new: bool,
    /// `None` when offline or when the server does not list the device.
    pub kind: Option<DeviceKind>,
    /// True if the device signed out while still holding the account key. Offer removal.
    pub has_left: bool,
}

/// Device listed by the server without approval in the signed device list. All fields
/// are unverified server claims.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnlistedDeviceView {
    pub id: String,
    pub kind: DeviceKind,
    pub added_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceListView {
    pub devices: Vec<DeviceView>,
    /// True if the server's device list failed verification; `devices` reflects the last
    /// trusted list. Warn the user and offer a repair via `plan_removal`.
    pub is_alarming: bool,
    /// Unlisted devices reported by the server. Warn the user, offer `remove_unlisted_device`,
    /// and follow up with a key-rotation-only removal. A device actively completing recovery
    /// appears here briefly.
    pub unlisted: Vec<UnlistedDeviceView>,
    /// Names of devices dropped during a roster repair; any belonging to the user must be
    /// paired again.
    pub left_out: Vec<String>,
    /// Recovery key replacements since the last review on this device, oldest first.
    /// Ask the user to verify each change before calling `mark_devices_reviewed`; remove
    /// the acting device if unrecognized. While `is_alarming`, reflects the last trusted
    /// list and may omit later changes.
    pub key_changes: Vec<RecoveryKeyChangeView>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RecoveryKeyChangeView {
    /// Acting device, or `None` if unknown.
    pub by: Option<ListedDeviceView>,
    /// Whether the acting device is still a member (false if removed afterward).
    pub by_is_member: bool,
    /// Timestamp according to the acting device's clock.
    pub at_ms: i64,
}

/// Snapshot of the device list. Pass back to `mark_devices_reviewed` once reviewed so
/// confirmation covers only what the user actually saw.
#[derive(uniffi::Object)]
pub struct DeviceList(s::DeviceList);

fn added_by(by: s::AddedBy, name: impl Fn(s::DeviceId) -> Option<String>) -> AddedByView {
    match by {
        s::AddedBy::Itself => AddedByView::Itself,
        s::AddedBy::Device(id) => AddedByView::Device {
            id: id.to_string(),
            name: name(id),
        },
        s::AddedBy::RecoveryKey => AddedByView::RecoveryKey,
    }
}

fn kind_of(is_iphone: bool) -> DeviceKind {
    if is_iphone {
        DeviceKind::Iphone
    } else {
        DeviceKind::Mac
    }
}

impl From<&s::UnlistedDevice> for UnlistedDeviceView {
    fn from(device: &s::UnlistedDevice) -> Self {
        Self {
            id: device.id.to_string(),
            kind: kind_of(device.is_iphone),
            added_ms: millis(device.added_at),
        }
    }
}

#[uniffi::export]
impl DeviceList {
    pub fn view(&self) -> DeviceListView {
        let list = &self.0;
        let name = |id| {
            let one = list.devices.iter().find(|device| device.id == id);
            one.map(|device| device.name.clone())
        };
        let device = |device: &s::DeviceInfo| DeviceView {
            id: device.id.to_string(),
            name: device.name.clone(),
            added_by: added_by(device.added_by, name),
            added_ms: millis(device.added_at),
            is_this_device: device.is_this_device,
            is_new: device.is_new,
            kind: device.is_iphone.map(kind_of),
            has_left: device.has_left,
        };
        DeviceListView {
            devices: list.devices.iter().map(device).collect(),
            is_alarming: list.is_alarming,
            unlisted: list.unlisted.iter().map(Into::into).collect(),
            left_out: list.dropped.clone(),
            key_changes: list
                .key_changes
                .iter()
                .map(|change| RecoveryKeyChangeView {
                    by: change.by.as_ref().map(|by| listed(by, name)),
                    by_is_member: change.by_is_member,
                    at_ms: millis(change.at),
                })
                .collect(),
        }
    }
}

// ----- Removing devices ----------------------------------------------------------------------

/// Device entry from the signed device list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ListedDeviceView {
    pub id: String,
    pub name: String,
    pub added_by: AddedByView,
    pub added_ms: i64,
}

fn listed(
    device: &s::RosterDevice,
    name: impl Fn(s::DeviceId) -> Option<String>,
) -> ListedDeviceView {
    ListedDeviceView {
        id: device.keys.id().to_string(),
        name: device.name.clone(),
        added_by: added_by(device.added_by, name),
        added_ms: millis(device.added_at),
    }
}

/// Recovery key action required for a removal. `by` identifies the acting device if known.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RecoveryAdviceView {
    /// Current recovery key remains valid. Suggest replacing it if a device was stolen.
    Keep,
    /// Current recovery key remains valid, but was replaced since the last review.
    /// Ask the user to verify; if unrecognized, re-plan and remove the acting device too.
    AskAboutChange {
        by: Option<ListedDeviceView>,
        at_ms: i64,
    },
    /// A removed or departing device replaced the recovery key, so it may be compromised.
    /// Require the user to confirm a new recovery key and pass it to `remove_devices`.
    MustReplace {
        by: Option<ListedDeviceView>,
        at_ms: i64,
    },
    /// A new recovery key is required because a removed or departing device used the current
    /// key, an unlisted device had access, or the device list is being repaired.
    MustReplaceAnyway,
}

/// Preview of a planned removal. Present all fields to the user before confirming.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemovalView {
    /// True if this removal also overwrites an untrusted server device list. Warn that
    /// recently added devices may need to be paired again.
    pub is_repair: bool,
    /// Devices being removed: requested targets plus any unconfirmed devices they admitted.
    pub leaving: Vec<ListedDeviceView>,
    /// Devices remaining in the account that will receive the new account key. Ask the user
    /// to verify every entry; re-plan if any device is unrecognized.
    pub remaining: Vec<ListedDeviceView>,
    /// Unlisted server devices that will also be locked out.
    pub unlisted: Vec<UnlistedDeviceView>,
    /// Subset of `leaving` removed only because of who admitted them. If they belong to the
    /// user, they can be paired again.
    pub in_doubt: Vec<ListedDeviceView>,
    /// Devices previously removed by a departing device. If they belong to the user, they
    /// can be paired again.
    pub wrongly_removed: Vec<ListedDeviceView>,
    /// Devices removed earlier by an unverified device; ask whether any belong to the user
    /// and should be re-paired. This may simply reflect normal device retirement.
    pub perhaps_wrongly_removed: Vec<ListedDeviceView>,
    pub recovery: RecoveryAdviceView,
}

/// Planned removal awaiting confirmation.
#[derive(uniffi::Object)]
pub struct Removal(Arc<s::Removal>);

#[uniffi::export]
impl Removal {
    pub fn view(&self) -> RemovalView {
        let it = &self.0;
        // Collect all referenced devices to resolve `added_by` names.
        let lists = [
            &it.remaining,
            &it.leaving,
            &it.wrongly_removed,
            &it.perhaps_wrongly_removed,
        ];
        let name = |id| {
            let mut all = lists.iter().flat_map(|list| list.iter());
            let one = all.find(|device| device.keys.id() == id);
            one.map(|device| device.name.clone())
        };
        let device = |device: &s::RosterDevice| listed(device, name);
        let devices = |list: &[s::RosterDevice]| list.iter().map(device).collect();
        RemovalView {
            is_repair: it.is_repair,
            leaving: devices(&it.leaving),
            remaining: devices(&it.remaining),
            unlisted: it.unlisted.iter().map(Into::into).collect(),
            in_doubt: devices(&it.in_doubt),
            wrongly_removed: devices(&it.wrongly_removed),
            perhaps_wrongly_removed: devices(&it.perhaps_wrongly_removed),
            recovery: match &it.recovery {
                s::RecoveryAdvice::Keep => RecoveryAdviceView::Keep,
                s::RecoveryAdvice::AskAboutChange { by, at } => {
                    RecoveryAdviceView::AskAboutChange {
                        by: by.as_ref().map(device),
                        at_ms: millis(*at),
                    }
                }
                s::RecoveryAdvice::MustReplace { by, at, .. } => RecoveryAdviceView::MustReplace {
                    by: by.as_ref().map(device),
                    at_ms: millis(*at),
                },
                s::RecoveryAdvice::MustReplaceAnyway => RecoveryAdviceView::MustReplaceAnyway,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RemovalOutcomeView {
    Done,
    /// Account state changed before commit so the removal no longer matches what the user
    /// confirmed. Target devices may already be locked out; re-plan and confirm. Any new
    /// recovery key the user already wrote down is retained.
    ConfirmAgain,
}

// ----- Push notifications ------------------------------------------------------------------

/// APNs environment: `Development` for Xcode debug builds, `Production` for TestFlight
/// and App Store builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PushEnvironmentView {
    Development,
    Production,
}

/// Decrypted alert notification payload. The host app formats the final copy.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct PushedAlertView {
    /// Stable alert and notification identifier.
    pub id: String,
    pub fire_at_ms: i64,
    pub title: String,
    pub location: Option<String>,
    pub time: PushedAlertTime,
    pub is_snooze: bool,
    /// The event's call when the alert was made. A link too long for the alert is left out, so
    /// `None` doesn't mean that the event has no call.
    pub call: Option<ConferenceView>,
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PushedAlertTime {
    Timed { start_ms: i64, end_ms: i64 },
    AllDay { dates: AllDayDates },
}

/// Redacts event fields to prevent leaking private calendar data in logs.
impl std::fmt::Debug for PushedAlertView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PushedAlertView({}, ..)", self.id)
    }
}

impl From<s::ReceivedAlert> for PushedAlertView {
    fn from(alert: s::ReceivedAlert) -> Self {
        let content = alert.content;
        let timing = content.event.map(|event| event.timing);
        Self {
            id: alert.id.to_string(),
            fire_at_ms: millis(alert.send_at),
            title: content.title,
            call: crate::calls::call_in_alert(content.call.as_deref(), content.location.as_deref()),
            location: content.location,
            time: match content.time {
                s::AlertTime::Timed { start, end } => PushedAlertTime::Timed {
                    start_ms: millis(start),
                    end_ms: millis(end),
                },
                s::AlertTime::AllDay { start, end } => PushedAlertTime::AllDay {
                    dates: AllDayDates {
                        start: start.into(),
                        end: end.into(),
                    },
                },
            },
            is_snooze: matches!(timing, Some(s::AlertTiming::Snoozed { .. })),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PushResultView {
    /// Display unless `already_handled` is true (already shown or dismissed on this device).
    Alert {
        alert: PushedAlertView,
        already_handled: bool,
    },
    /// Remove delivered notifications matching these identifiers.
    Dismissed { alert_ids: Vec<String> },
    /// Background sync completed; listeners have been notified of changes.
    Synced,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AlertedEventView {
    pub event_id: String,
    pub key: String,
}

/// Standalone entry point for the iOS Notification Service Extension to decrypt a pushed
/// alert from its JSON `userInfo` payload.
///
/// Only reads the `sync-alert-keys` item from `secrets`, which must reside in a shared
/// Keychain access group. On failure, leave the notification's fallback text ("Upcoming event").
#[uniffi::export]
pub fn open_pushed_alert(
    payload: Vec<u8>,
    secrets: Arc<dyn SecretStore>,
) -> Result<PushedAlertView> {
    let now = Timestamp::now().as_second();
    Ok(app::open_alert(&Secrets(secrets), &payload, now)?.into())
}

// ----- Sync methods ------------------------------------------------------------------------

fn device_id(id: &str) -> Result<s::DeviceId> {
    id.parse().map_err(|_| SyncError::Internal {
        message: "invalid device ID".to_string(),
    })
}

#[uniffi::export]
impl DazeEngine {
    pub fn sync_state(&self) -> SyncState {
        self.app.sync_status().into()
    }

    /// Replaces the sync state listener, or clears it when `None`.
    pub fn set_sync_listener(&self, listener: Option<Arc<dyn SyncStateListener>>) {
        let listener = listener.map(|one| Arc::new(Listener(one)) as Arc<dyn app::SyncListener>);
        self.app.set_sync_listener(listener);
    }

    /// Generates a draft recovery key for account creation, key replacement, or a removal
    /// that requires rotation. Takes effect only when passed to one of those operations.
    pub fn draft_recovery_key(&self) -> Result<Arc<RecoveryKey>> {
        Ok(Arc::new(RecoveryKey(self.app.draft_recovery_key()?)))
    }

    /// On a new iPhone: parses the invite QR code shown by a Mac in the account. `name` is
    /// the device name visible to other devices.
    pub fn scan_invite(&self, code: String, name: String) -> Result<Arc<JoiningDevice>> {
        let joining = self.app.scan_invite(&code, &name)?;
        Ok(Arc::new(JoiningDevice(Attempt::new(joining, joining_code))))
    }

    /// On an iPhone already in the account: parses the QR code shown by a new Mac. Prompt
    /// the user to confirm before calling `approve_mac`, as the Mac gains full account access.
    pub fn scan_mac_code(&self, code: String) -> Result<Arc<ScannedMac>> {
        let scanned = self.app.scan_mac_code(&code)?;
        Ok(Arc::new(ScannedMac(Arc::new(tokio::sync::Mutex::new(
            scanned,
        )))))
    }

    /// Resolves the local occurrence for an alert identifier (for opening or snoozing from
    /// a notification). Returns `None` if the event is missing or not yet synced. For pushed
    /// alerts, call `handle_push` with the payload first.
    pub fn alerted_event(&self, alert_id: String) -> Result<Option<AlertedEventView>> {
        let event = self.app.alerted_event(&alert_id)?;
        Ok(event.map(|(id, key)| AlertedEventView {
            event_id: id.0,
            key: key.to_string(),
        }))
    }
}

#[uniffi::export]
impl DazeEngine {
    /// Runs a full sync round immediately. Call on app foreground and network reconnect;
    /// local changes sync automatically. No-op when not in an account.
    pub async fn sync_now(&self) -> Result<()> {
        Ok(self.app.sync_now().await?)
    }

    // ----- Joining -----

    /// Creates a new sync account with this device. `invite_code` is required if enforced
    /// by the server; `name` is shown to other devices. After transient `Offline` or `Busy`
    /// errors, setup continues automatically in `SettingUp` phase.
    pub async fn create_sync_account(
        &self,
        invite_code: Option<String>,
        name: String,
        recovery_key: Arc<WrittenRecoveryKey>,
    ) -> Result<()> {
        let key = recovery_key.0.clone();
        Ok(self.app.create_account(invite_code, name, key).await?)
    }

    /// Recovers an existing account using the recovery key when no other device is available.
    /// Show the device list afterward so the user can remove lost devices.
    pub async fn recover_sync_account(&self, recovery_key: String, name: String) -> Result<()> {
        Ok(self.app.recover(recovery_key, name).await?)
    }

    /// On a new Mac: starts a pairing session and generates a QR code for an iPhone to scan.
    pub async fn show_joining_code(&self, name: String) -> Result<Arc<JoiningDevice>> {
        let joining = self.app.show_joining_code(name).await?;
        Ok(Arc::new(JoiningDevice(Attempt::new(joining, joining_code))))
    }

    /// Polls whether this device has been admitted. Continue polling after `Offline`, `Busy`,
    /// or `SecretsUnavailable`; any other error terminates the attempt.
    ///
    /// `PairingCodeUsed` and `PairingNotGenuine` are security alarms: instruct the user to
    /// inspect the device list on the device that displayed the code.
    pub async fn check_joining(&self, joining: Arc<JoiningDevice>) -> Result<bool> {
        let progress = self.app.check_joining(joining.0.inner.clone()).await;
        joining.0.update(joining_code).await;
        Ok(progress? == s::JoinProgress::Joined)
    }

    /// Cancels the pairing session immediately on the server (optional; sessions expire automatically).
    pub async fn cancel_joining(&self, joining: Arc<JoiningDevice>) -> Result<()> {
        Ok(self.app.cancel_joining(joining.0.inner.clone()).await?)
    }

    // ----- Approving devices -----

    /// Approves the scanned Mac and returns its device ID. Safe to retry on `Offline` or `Busy`.
    pub async fn approve_mac(&self, scanned: Arc<ScannedMac>) -> Result<String> {
        Ok(self.app.approve_mac(scanned.0.clone()).await?.to_string())
    }

    /// On a Mac in the account: starts a pairing invite for a new iPhone to scan.
    pub async fn show_invite(&self) -> Result<Arc<PhoneInvite>> {
        let invite = self.app.show_invite().await?;
        Ok(Arc::new(PhoneInvite(Attempt::new(invite, invite_code))))
    }

    /// Polls whether an iPhone claimed the invite, approves it if genuine, and returns its
    /// device ID (`None` while waiting). Error semantics match `check_joining`.
    pub async fn check_invite(&self, invite: Arc<PhoneInvite>) -> Result<Option<String>> {
        let progress = self.app.check_invite(invite.0.inner.clone()).await;
        invite.0.update(invite_code).await;
        Ok(match progress? {
            s::InviteProgress::Waiting => None,
            s::InviteProgress::Added(id) => Some(id.to_string()),
        })
    }

    /// Cancels the invite immediately on the server (optional; invites expire automatically).
    pub async fn cancel_invite(&self, invite: Arc<PhoneInvite>) -> Result<()> {
        Ok(self.app.cancel_invite(invite.0.inner.clone()).await?)
    }

    // ----- Devices -----

    /// Returns the account's device list (works offline without server-only metadata).
    pub async fn devices(&self) -> Result<Arc<DeviceList>> {
        Ok(Arc::new(DeviceList(self.app.devices().await?)))
    }

    /// Records explicit user confirmation of every device and recovery key change in `list`
    /// (do not call merely on view appearance). Covers only the snapshot in `list`. Unrecognized
    /// devices must be removed before calling this so recovery key rotation rules apply. If
    /// `list` had `is_alarming`, clears the alarm unless the server list is still untrusted.
    pub async fn mark_devices_reviewed(&self, list: Arc<DeviceList>) -> Result<()> {
        Ok(self.app.mark_reviewed(list.0.clone()).await?)
    }

    /// Locks out an unlisted device reported only by the server.
    pub async fn remove_unlisted_device(&self, device_id: String) -> Result<()> {
        let id = self::device_id(&device_id)?;
        Ok(self.app.remove_unlisted(id).await?)
    }

    pub async fn rename_this_device(&self, name: String) -> Result<()> {
        Ok(self.app.rename_this_device(name).await?)
    }

    /// Computes a removal plan without modifying state. A device cannot remove itself (use
    /// `leave_sync_account`). Passing an empty list rotates keys (and repairs an untrusted
    /// device list). `DeviceListNotTrusted` means this device cannot repair the list; repair
    /// from another device or forget and re-pair this one.
    pub async fn plan_removal(&self, device_ids: Vec<String>) -> Result<Arc<Removal>> {
        let ids: Result<Vec<_>> = device_ids.iter().map(|id| device_id(id)).collect();
        let removal = self.app.plan_removal(ids?).await?;
        Ok(Arc::new(Removal(Arc::new(removal))))
    }

    /// Executes a planned removal. `confirmed_ids` must match `removal.remaining` shown to
    /// the user. `new_recovery_key` is required for `MustReplace` and `MustReplaceAnyway`;
    /// otherwise pass `None` (passing a key when not needed fails with `Internal` without
    /// making changes). Resumes automatically after `Offline` or `Busy`.
    pub async fn remove_devices(
        &self,
        removal: Arc<Removal>,
        confirmed_ids: Vec<String>,
        new_recovery_key: Option<Arc<WrittenRecoveryKey>>,
    ) -> Result<RemovalOutcomeView> {
        let ids: Result<Vec<_>> = confirmed_ids.iter().map(|id| device_id(id)).collect();
        let key = new_recovery_key.map(|key| key.0.clone());
        let outcome = self
            .app
            .remove_devices(removal.0.clone(), ids?, key)
            .await?;
        Ok(outcome.into())
    }

    /// Aborts an unfinished removal that can no longer complete as confirmed.
    pub async fn abandon_removal(&self) -> Result<()> {
        Ok(self.app.abandon_removal().await?)
    }

    /// Replaces the recovery key, invalidating the previous key immediately. If the previous
    /// key may have been exposed, run a key-rotation-only removal instead to rotate the
    /// account key as well.
    pub async fn replace_recovery_key(&self, new_key: Arc<WrittenRecoveryKey>) -> Result<()> {
        Ok(self.app.replace_recovery_key(new_key.0.clone()).await?)
    }

    // ----- Leaving -----

    /// Signs this device out of the account while keeping local data. Another device must
    /// still remove this device (shown with `has_left`) to rotate the account key; if no
    /// other device remains, only the recovery key can regain access.
    pub async fn leave_sync_account(&self) -> Result<()> {
        Ok(self.app.leave_account().await?)
    }

    /// Permanently deletes the sync account and all server data for all devices.
    /// Local data on each device is preserved.
    pub async fn delete_sync_account(&self) -> Result<()> {
        Ok(self.app.delete_account().await?)
    }

    /// Clears local sync state for a device already out of the account so it can be paired
    /// again. Local calendar data is preserved.
    pub async fn forget_sync_account(&self) -> Result<()> {
        Ok(self.app.forget_account().await?)
    }

    // ----- Push notifications -----

    /// Registers this device's APNs token. Call on every launch and after joining; identical
    /// tokens are deduplicated.
    pub async fn set_push_token(
        &self,
        token: Vec<u8>,
        environment: PushEnvironmentView,
    ) -> Result<()> {
        Ok(self.app.set_push_token(token, environment.into()).await?)
    }

    /// Unregisters the push token when the user disables notifications.
    pub async fn remove_push_token(&self) -> Result<()> {
        Ok(self.app.remove_push_token().await?)
    }

    /// Processes an incoming push notification's JSON `userInfo` payload. Returns once all
    /// triggered fetches complete so background tasks can finish.
    ///
    /// Also call before `alerted_event`, `dismiss_alert`, or `snooze_alert` when handling
    /// user actions on a pushed alert notification so the engine recognizes the alert even
    /// if the app was not running when it arrived.
    pub async fn handle_push(&self, payload: Vec<u8>) -> Result<PushResultView> {
        Ok(match self.app.handle_push(payload).await? {
            app::PushResult::Alert {
                alert,
                already_handled,
            } => PushResultView::Alert {
                alert: alert.into(),
                already_handled,
            },
            app::PushResult::Dismissed(alert_ids) => PushResultView::Dismissed { alert_ids },
            app::PushResult::Synced => PushResultView::Synced,
        })
    }
}
