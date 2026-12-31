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

/// Actionable sync warnings and alerts.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncAttention {
    /// This device can no longer sync with the account: it was removed, the account was
    /// deleted, too many updates were missed, or the server's device list failed verification.
    /// Do not distinguish between these causes. Offer `sign_out_of_sync_account`, after which
    /// the device can re-join. Clears automatically if a valid device list arrives.
    SignedOut,
    /// A device not in the signed device list used the recovery key. Offer
    /// `replace_recovery_key`.
    RecoveryKeyUsed,
    /// Devices approved by another device that have not been acknowledged here. Show the
    /// device list and call `acknowledge_devices` with the devices shown to the user.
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
            A::SignedOut => Self::SignedOut,
            A::RecoveryKeyUsed => Self::RecoveryKeyUsed,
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

/// Newly generated recovery key. Display `text` for the user to save, then pass this key to
/// the operation that activates it. Never log or persist the text, and copy to the clipboard
/// only on explicit user action.
#[derive(uniffi::Object)]
pub struct RecoveryKey(Arc<s::RecoveryKeyDraft>);

#[uniffi::export]
impl RecoveryKey {
    /// Nine hyphen-separated four-character groups.
    pub fn text(&self) -> String {
        self.0.text().to_string()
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
    /// True if approved by another device and not yet acknowledged on this device.
    pub is_new: bool,
    /// `None` when offline.
    pub kind: Option<DeviceKind>,
}

fn views(devices: &[s::DeviceInfo]) -> Vec<DeviceView> {
    let name = |id| {
        let one = devices.iter().find(|device| device.id == id);
        one.map(|device| device.name.clone())
    };
    let view = |device: &s::DeviceInfo| DeviceView {
        id: device.id.to_string(),
        name: device.name.clone(),
        added_by: match device.added_by {
            s::AddedBy::Itself => AddedByView::Itself,
            s::AddedBy::Device(id) => AddedByView::Device {
                id: id.to_string(),
                name: name(id),
            },
            s::AddedBy::RecoveryKey => AddedByView::RecoveryKey,
        },
        added_ms: millis(device.added_at),
        is_this_device: device.is_this_device,
        is_new: device.is_new,
        kind: device.is_iphone.map(kind_of),
    };
    devices.iter().map(view).collect()
}

fn kind_of(is_iphone: bool) -> DeviceKind {
    if is_iphone {
        DeviceKind::Iphone
    } else {
        DeviceKind::Mac
    }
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
    /// Conference link captured when the alert was scheduled. Omitted if it did not fit in the
    /// encrypted payload budget, so `None` does not imply the event has no conference link.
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
    /// that requires one. Takes effect only when passed to one of those operations.
    pub fn draft_recovery_key(&self) -> Result<Arc<RecoveryKey>> {
        Ok(Arc::new(RecoveryKey(Arc::new(
            self.app.draft_recovery_key()?,
        ))))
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

    /// Re-reads system calendars, refreshes all due calendars, and publishes updated alerts.
    /// Intended for background app refresh: waits until all work completes before returning.
    /// Still refreshes calendars without a sync server or account (skipping alert publishing).
    pub async fn refresh_everything(&self) -> Result<()> {
        Ok(self.app.refresh_everything().await?)
    }

    // ----- Joining -----

    /// Creates a new sync account with this device. `invite_code` is required if enforced
    /// by the server; `name` is shown to other devices. After transient `Offline` or `Busy`
    /// errors, setup continues automatically in `SettingUp` phase.
    pub async fn create_sync_account(
        &self,
        invite_code: Option<String>,
        name: String,
        recovery_key: Arc<RecoveryKey>,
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

    /// Returns the devices in the account (when offline, uses the last verified list).
    /// Excludes devices that have signed out or are being removed.
    pub async fn devices(&self) -> Result<Vec<DeviceView>> {
        Ok(views(&self.app.devices().await?))
    }

    /// Marks the given devices as acknowledged so they are no longer flagged as new. Pass
    /// only device IDs shown to the user.
    pub async fn acknowledge_devices(&self, device_ids: Vec<String>) -> Result<()> {
        let ids: Result<Vec<_>> = device_ids.iter().map(|id| device_id(id)).collect();
        Ok(self.app.acknowledge_devices(ids?).await?)
    }

    pub async fn rename_this_device(&self, name: String) -> Result<()> {
        Ok(self.app.rename_this_device(name).await?)
    }

    /// Returns true if removing this device requires a new recovery key because the device
    /// knows the current key or an unlisted device used it.
    pub async fn removal_needs_recovery_key(&self, device_id: String) -> Result<bool> {
        let id = self::device_id(&device_id)?;
        Ok(self.app.removal_needs_recovery_key(id).await?)
    }

    /// Removes another device from the account and rotates the account key. To sign out this
    /// device, use `sign_out_of_sync_account`.
    ///
    /// Fails with `NewRecoveryKeyNeeded` if a new recovery key is required and none was
    /// provided (this may only be discovered during the call); prompt the user to save a new
    /// key and retry with it. After `Offline` or `Busy`, no state has changed. Returns once
    /// the server locks out the target device; remaining steps resume automatically, even
    /// after a crash.
    pub async fn remove_device(
        &self,
        device_id: String,
        new_recovery_key: Option<Arc<RecoveryKey>>,
    ) -> Result<()> {
        let id = self::device_id(&device_id)?;
        let key = new_recovery_key.map(|key| key.0.clone());
        Ok(self.app.remove_device(id, key).await?)
    }

    /// Replaces the recovery key, invalidating the previous key immediately. Also rotates the
    /// account key and revokes unlisted devices if needed.
    pub async fn replace_recovery_key(&self, new_key: Arc<RecoveryKey>) -> Result<()> {
        Ok(self.app.replace_recovery_key(new_key.0.clone()).await?)
    }

    // ----- Leaving -----

    /// Signs this device out while preserving local calendars, rules, and settings. Remaining
    /// devices rotate the account key automatically; if no other device remains, only the
    /// recovery key can restore access. Also clears `SyncAttention::SignedOut` and succeeds
    /// offline in that state; otherwise, `Offline` leaves state unchanged.
    pub async fn sign_out_of_sync_account(&self) -> Result<()> {
        Ok(self.app.sign_out().await?)
    }

    /// Permanently deletes the sync account and all server data for all devices.
    /// Local data on each device is preserved.
    pub async fn delete_sync_account(&self) -> Result<()> {
        Ok(self.app.delete_account().await?)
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
