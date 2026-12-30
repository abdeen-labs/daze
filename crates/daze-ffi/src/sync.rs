//! The Daze account: the user's devices, what they share, and pushes.
//!
//! An account has no name and no password. It is the devices in it and a recovery key on paper.
//! What travels through the server is encrypted so that only the devices can read it.
//!
//! Without a server in [`EngineConfig`](crate::EngineConfig) the state is `Off`, and every
//! method here but the listeners fails with [`SyncError::NoServer`].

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

/// Which alert server to use.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncServerConfig {
    /// `alerts.example.com`, with a port if it isn't the usual one. No scheme and no path. This
    /// computer's own addresses are reached over HTTP, for a server run while developing.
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

/// Where this device stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncPhase {
    /// Opened without a server. Show nothing about accounts.
    Off,
    /// The device can create an account, join one or recover one.
    NoAccount,
    /// The account is being created, or what is on this device is being combined with it. It
    /// goes on by itself.
    SettingUp,
    Member,
}

/// Why the last sync didn't get through. Nothing is lost, and it is tried again by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncTrouble {
    Offline,
    ServerBusy,
    /// Before the first unlock after a restart.
    SecretsUnavailable,
    /// Anything else. The log says what.
    Failed,
}

/// Something the user has to know or do. A removal "of no device" is `plan_removal` with an
/// empty list: it replaces the account key.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncAttention {
    /// The server's device list isn't a continuation of the one this device trusts. Somebody may
    /// be tampering. Offer to repair it: a removal of no device, or of one the user suspects.
    DeviceListAlarm,
    /// The server lets in a device that none of the user's devices approved. Show the devices.
    UnlistedDevices,
    /// Somebody outside the account has used the recovery key. Offer a removal of no device,
    /// which will ask for a new one.
    RecoveryKeyExposed,
    /// Another device removed this one. Offer to forget the account here and to pair again.
    RemovedFromAccount,
    /// The same, but only the server says so. Say it that way, and keep everything until the
    /// user decides.
    ServerSaysRemoved,
    /// The server doesn't know this device; most likely the account was deleted on another one.
    /// Offer to forget the account here.
    NotRecognized,
    /// Too much happened while this device was away. Offer to forget the account here and to
    /// pair again. Nothing on this device is lost.
    PairAgain,
    /// A device left the account and still has its key. Offer to remove it. If no device in the
    /// list `has_left`, offer a removal of no device.
    RemovalNeeded,
    /// A removal that was begun here isn't what the user agreed to anymore. Plan it again and
    /// show them, or offer to drop it with `abandon_removal`.
    RemovalUnfinished,
    /// These lost access when the device list was repaired. The user's own have to be paired
    /// again.
    DevicesLeftOut { names: Vec<String> },
    /// These joined since the user last looked at the devices. Show the devices.
    NewDevices { names: Vec<String> },
    /// Another device has a newer version of Daze, and something can't be read without it.
    UpdateNeeded,
    /// The account has no room for the alerts of more calendars. Some won't reach the iPhone
    /// unless Daze is open there.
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
    /// `None` before the first time since Daze was opened.
    pub last_synced_ms: Option<i64>,
    pub trouble: Option<SyncTrouble>,
    /// The most serious first.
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

/// Implemented by the app to hear about sync. Both are called on a background thread; don't
/// call back into the engine from inside them.
#[uniffi::export(foreign)]
pub trait SyncStateListener: Send + Sync {
    fn sync_changed(&self, state: SyncState);
    /// The user dismissed these on another device: take their notifications away.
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

// ----- The recovery key ----------------------------------------------------------------------

/// A new recovery key, for the user to write down. Show `text`, hide it, ask for the two groups
/// in `groups_to_confirm`, and pass what they type to `confirm`. Keep the object until then, and
/// nothing of the text anywhere: not in a log, a file or the clipboard.
#[derive(uniffi::Object)]
pub struct RecoveryKey(s::RecoveryKeyDraft);

/// Proof that the user has written a recovery key down.
#[derive(uniffi::Object)]
pub struct WrittenRecoveryKey(Arc<s::ConfirmedRecoveryKey>);

#[uniffi::export]
impl RecoveryKey {
    /// Nine groups of four characters, with a hyphen between them.
    pub fn text(&self) -> String {
        self.0.text().to_string()
    }

    /// Which two groups to ask for, counted from 0.
    pub fn groups_to_confirm(&self) -> Vec<u32> {
        let groups = self.0.groups_to_confirm();
        groups.iter().map(|group| *group as u32).collect()
    }

    /// Takes the two groups in the order that `groups_to_confirm` has them. Fails with
    /// `RecoveryKeyMismatch`; the user can try again, or look again.
    pub fn confirm(&self, first: String, second: String) -> Result<Arc<WrittenRecoveryKey>> {
        let key = self.0.confirm([&first, &second])?;
        Ok(Arc::new(WrittenRecoveryKey(Arc::new(key))))
    }
}

// ----- Pairing -----------------------------------------------------------------------------

/// The attempt and the text of its code. The text is kept beside it, because the attempt is
/// locked while it waits for the server.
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

/// This device on its way into an account. Call `check_joining` about once a second.
#[derive(uniffi::Object)]
pub struct JoiningDevice(Attempt<s::Joining>);

#[uniffi::export]
impl JoiningDevice {
    /// On a Mac, the text for the QR code. Take the code off the screen when this is `None`:
    /// it is used up. Always `None` on an iPhone. Never log it.
    pub fn code(&self) -> Option<String> {
        self.0.shown().clone()
    }
}

/// A code with which this Mac lets an iPhone into its account. Call `check_invite` about once a
/// second.
#[derive(uniffi::Object)]
pub struct PhoneInvite(Attempt<s::Invite>);

#[uniffi::export]
impl PhoneInvite {
    /// The text for the QR code. Take the code off the screen when this is `None`. Never log it.
    pub fn code(&self) -> Option<String> {
        self.0.shown().clone()
    }
}

/// The code of a new Mac, as an iPhone in the account has read it.
#[derive(uniffi::Object)]
pub struct ScannedMac(Arc<tokio::sync::Mutex<s::ScannedMacCode>>);

// ----- Devices -----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AddedByView {
    /// It created the account.
    Itself,
    /// Another device let it in. `name` is `None` if that one is gone, and empty if it hasn't
    /// told its name yet.
    Device { id: String, name: Option<String> },
    /// It joined with the recovery key.
    RecoveryKey,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceView {
    pub id: String,
    /// Empty until the device has told it.
    pub name: String,
    pub added_by: AddedByView,
    pub added_ms: i64,
    pub is_this_device: bool,
    /// The user hasn't confirmed it on this device yet. Point it out. On a device that was just
    /// paired or recovered, that is every other one, until `mark_devices_reviewed` or a removal.
    pub is_new: bool,
    /// `None` when the server couldn't be asked or doesn't have the device.
    pub kind: Option<DeviceKind>,
    /// It signed out but still has the account key. Offer to remove it.
    pub has_left: bool,
}

/// One the server lets in without the approval of any device of the account. All of this is
/// only what the server says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnlistedDeviceView {
    pub id: String,
    pub kind: DeviceKind,
    pub added_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceListView {
    pub devices: Vec<DeviceView>,
    /// The server's list can't be trusted, and this is the last one that could. Warn the user,
    /// and offer a repair: `plan_removal` with a device they suspect, or with none.
    pub is_alarming: bool,
    /// Warn the user about these and offer `remove_unlisted_device`, and after it a removal of
    /// no device. One that has just joined with the recovery key is here for a few seconds.
    pub unlisted: Vec<UnlistedDeviceView>,
    /// Names of devices that lost access in a repair. The user's own have to be paired again.
    pub left_out: Vec<String>,
    /// Every time the recovery key was replaced since the user last reviewed the devices, oldest
    /// first, whoever did it. Ask whether each was them before `mark_devices_reviewed`, which
    /// vouches for all of these. If one wasn't, remove the device that did it instead. While
    /// `is_alarming`, these are from the last list that could be trusted, like the devices, and
    /// there may be later ones.
    pub key_changes: Vec<RecoveryKeyChangeView>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RecoveryKeyChangeView {
    /// The device that did it, or `None` if it isn't known.
    pub by: Option<ListedDeviceView>,
    /// Whether that device is still in the account. If not, it was removed since.
    pub by_is_member: bool,
    /// By that device's clock.
    pub at_ms: i64,
}

/// The devices as they were read. Pass it to `mark_devices_reviewed` when the user has seen
/// them, so that it covers just what they saw.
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

/// A device as the signed list has it.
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

/// What the removal means for the recovery key. `by` is the device that replaced it, if known.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RecoveryAdviceView {
    /// It stays, and there is nothing to say about it. For a stolen device, suggest a new one.
    Keep,
    /// It stays, but it was replaced since the user last looked at the devices. Ask whether
    /// that was them. If not, plan again and remove that device too.
    AskAboutChange {
        by: Option<ListedDeviceView>,
        at_ms: i64,
    },
    /// A device that is out or going replaced it, so somebody else knows the present one. Have
    /// the user write down a new one and pass it to `remove_devices`.
    MustReplace {
        by: Option<ListedDeviceView>,
        at_ms: i64,
    },
    /// A new one is needed because a device that is out or going has used the present one, or
    /// because the device list has to be repaired.
    MustReplaceAnyway,
}

/// What a removal would do. Show all of it before asking for the go-ahead.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemovalView {
    /// It also writes the device list anew, because the server's can't be trusted. Say so, and
    /// that devices added recently may have to be paired again.
    pub is_repair: bool,
    /// These go: the ones asked for, and any that they brought in.
    pub leaving: Vec<ListedDeviceView>,
    /// These stay and get the new key. Ask the user whether they know every one. If they don't,
    /// plan again and remove that one too.
    pub remaining: Vec<ListedDeviceView>,
    /// Those the server lets in on its own go as well.
    pub unlisted: Vec<UnlistedDeviceView>,
    /// Those of `leaving` that go only because of who let them in. If they are the user's, they
    /// can be paired again.
    pub in_doubt: Vec<ListedDeviceView>,
    /// One that is leaving had thrown these out. If they are the user's, they can be paired
    /// again.
    pub wrongly_removed: Vec<ListedDeviceView>,
    /// Ask whether these are the user's and should be paired again. There needn't be anything
    /// wrong.
    pub perhaps_wrongly_removed: Vec<ListedDeviceView>,
    pub recovery: RecoveryAdviceView,
}

/// A removal that the user can agree to.
#[derive(uniffi::Object)]
pub struct Removal(Arc<s::Removal>);

#[uniffi::export]
impl Removal {
    pub fn view(&self) -> RemovalView {
        let it = &self.0;
        // Every device that a list names, to say who added whom.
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
    /// Something changed meanwhile, so that it isn't what the user agreed to. The devices may
    /// be locked out already. Plan again and show the user. A new recovery key that they wrote
    /// down is remembered.
    ConfirmAgain,
}

// ----- Pushes ------------------------------------------------------------------------------

/// Which of Apple's push services a token is for: `Development` for a build that was run from
/// Xcode, `Production` for one from TestFlight or the App Store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PushEnvironmentView {
    Development,
    Production,
}

/// What the notification of a pushed alert says. The app writes the wording.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct PushedAlertView {
    /// Also the notification's identifier, and what the calls for alerts take.
    pub id: String,
    pub fire_at_ms: i64,
    pub title: String,
    pub location: Option<String>,
    pub time: PushedAlertTime,
    pub is_snooze: bool,
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PushedAlertTime {
    Timed { start_ms: i64, end_ms: i64 },
    AllDay { dates: AllDayDates },
}

/// Prints nothing of the event, so that it can't end up in a log.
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
    /// Show it, unless this device already did or the user dismissed it.
    Alert {
        alert: PushedAlertView,
        already_handled: bool,
    },
    /// Take the notifications with these identifiers away.
    Dismissed { alert_ids: Vec<String> },
    /// Something was fetched. The listeners have heard what changed.
    Synced,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AlertedEventView {
    pub event_id: String,
    pub key: String,
}

/// For the iPhone's notification extension, which needs nothing else from this library: opens
/// the alert in a push. `payload` is the push's `userInfo` as JSON.
///
/// `secrets` is asked only for the item `sync-alert-keys`, which has to be in a Keychain group
/// that the app and the extension share. If this fails for any reason, leave the notification as
/// it came: it says "Upcoming event".
#[uniffi::export]
pub fn open_pushed_alert(
    payload: Vec<u8>,
    secrets: Arc<dyn SecretStore>,
) -> Result<PushedAlertView> {
    let now = Timestamp::now().as_second();
    Ok(app::open_alert(&Secrets(secrets), &payload, now)?.into())
}

// ----- Calls -------------------------------------------------------------------------------

fn device_id(id: &str) -> Result<s::DeviceId> {
    id.parse().map_err(|_| SyncError::Internal {
        message: "not a device ID".to_string(),
    })
}

#[uniffi::export]
impl DazeEngine {
    pub fn sync_state(&self) -> SyncState {
        self.app.sync_status().into()
    }

    /// Replaces the listener for sync. `None` removes it.
    pub fn set_sync_listener(&self, listener: Option<Arc<dyn SyncStateListener>>) {
        let listener = listener.map(|one| Arc::new(Listener(one)) as Arc<dyn app::SyncListener>);
        self.app.set_sync_listener(listener);
    }

    /// Makes a recovery key: before creating an account, to replace the present one, or for a
    /// removal that needs a new one. It takes effect only with one of those.
    pub fn draft_recovery_key(&self) -> Result<Arc<RecoveryKey>> {
        Ok(Arc::new(RecoveryKey(self.app.draft_recovery_key()?)))
    }

    /// On a new iPhone: reads the code on the screen of a Mac in the account. `name` is what the
    /// other devices will call this one.
    pub fn scan_invite(&self, code: String, name: String) -> Result<Arc<JoiningDevice>> {
        let joining = self.app.scan_invite(&code, &name)?;
        Ok(Arc::new(JoiningDevice(Attempt::new(joining, joining_code))))
    }

    /// On an iPhone in the account: reads the code on a new Mac's screen. Ask the user whether
    /// they want to add this Mac before `approve_mac`: it gets to see everything.
    pub fn scan_mac_code(&self, code: String) -> Result<Arc<ScannedMac>> {
        let scanned = self.app.scan_mac_code(&code)?;
        Ok(Arc::new(ScannedMac(Arc::new(tokio::sync::Mutex::new(
            scanned,
        )))))
    }

    /// The occurrence that an alert is for, to open or to snooze it from a notification. `None`
    /// if the event is gone or hasn't reached this device. For a pushed alert, call
    /// `handle_push` with its payload first.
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
    /// Syncs now, and returns when that is done. Call it when the app comes to the front and
    /// when the network is back; changes are synced by themselves. Without an account it does
    /// nothing.
    pub async fn sync_now(&self) -> Result<()> {
        Ok(self.app.sync_now().await?)
    }

    // ----- Joining -----

    /// Creates an account with this device in it. `invite_code` is for servers that ask for
    /// one, and `name` is what other devices will call this one. After `Offline` or `Busy` it
    /// goes on by itself: the phase is `SettingUp`.
    pub async fn create_sync_account(
        &self,
        invite_code: Option<String>,
        name: String,
        recovery_key: Arc<WrittenRecoveryKey>,
    ) -> Result<()> {
        let key = recovery_key.0.clone();
        Ok(self.app.create_account(invite_code, name, key).await?)
    }

    /// Joins the account with the recovery key, for a user who has none of their devices.
    /// Afterwards show the devices, so that the user can remove those they lost.
    pub async fn recover_sync_account(&self, recovery_key: String, name: String) -> Result<()> {
        Ok(self.app.recover(recovery_key, name).await?)
    }

    /// On a new Mac: makes the code for an iPhone in the account to scan.
    pub async fn show_joining_code(&self, name: String) -> Result<Arc<JoiningDevice>> {
        let joining = self.app.show_joining_code(name).await?;
        Ok(Arc::new(JoiningDevice(Attempt::new(joining, joining_code))))
    }

    /// Whether this device was let in. After `Offline`, `Busy` or `SecretsUnavailable` go on
    /// checking; any other error ends this attempt.
    ///
    /// `PairingCodeUsed` and `PairingNotGenuine` are alarms: somebody else may have used the
    /// code. Tell the user to look at the devices on the one that showed it.
    pub async fn check_joining(&self, joining: Arc<JoiningDevice>) -> Result<bool> {
        let progress = self.app.check_joining(joining.0.inner.clone()).await;
        joining.0.update(joining_code).await;
        Ok(progress? == s::JoinProgress::Joined)
    }

    /// Gives up. Not needed, but the server then forgets the code at once.
    pub async fn cancel_joining(&self, joining: Arc<JoiningDevice>) -> Result<()> {
        Ok(self.app.cancel_joining(joining.0.inner.clone()).await?)
    }

    // ----- Letting another device in -----

    /// Lets the Mac in and returns its ID. Call it again after `Offline` or `Busy`.
    pub async fn approve_mac(&self, scanned: Arc<ScannedMac>) -> Result<String> {
        Ok(self.app.approve_mac(scanned.0.clone()).await?.to_string())
    }

    /// On a Mac in the account: makes the code for a new iPhone to scan.
    pub async fn show_invite(&self) -> Result<Arc<PhoneInvite>> {
        let invite = self.app.show_invite().await?;
        Ok(Arc::new(PhoneInvite(Attempt::new(invite, invite_code))))
    }

    /// Lets the iPhone in if it has read the code, and returns its ID then. `None` while
    /// waiting. Errors are as for `check_joining`.
    pub async fn check_invite(&self, invite: Arc<PhoneInvite>) -> Result<Option<String>> {
        let progress = self.app.check_invite(invite.0.inner.clone()).await;
        invite.0.update(invite_code).await;
        Ok(match progress? {
            s::InviteProgress::Waiting => None,
            s::InviteProgress::Added(id) => Some(id.to_string()),
        })
    }

    /// Gives up. Not needed, but the server then forgets the code at once.
    pub async fn cancel_invite(&self, invite: Arc<PhoneInvite>) -> Result<()> {
        Ok(self.app.cancel_invite(invite.0.inner.clone()).await?)
    }

    // ----- Devices -----

    /// The account's devices. Works offline, without what only the server knows.
    pub async fn devices(&self) -> Result<Arc<DeviceList>> {
        Ok(Arc::new(DeviceList(self.app.devices().await?)))
    }

    /// Call it when the user has said that they know all of these devices and that every change of
    /// the recovery key was theirs, not when the list only appears on the screen. It covers just
    /// what is in `list`, not what came since. A device they don't know has to be removed first: only then does the
    /// removal ask for a new recovery key if that device came in with the present one. If `list`
    /// has the alarm, this also ends that, unless the list still isn't in order.
    pub async fn mark_devices_reviewed(&self, list: Arc<DeviceList>) -> Result<()> {
        Ok(self.app.mark_reviewed(list.0.clone()).await?)
    }

    /// Locks out a device that only the server lists.
    pub async fn remove_unlisted_device(&self, device_id: String) -> Result<()> {
        let id = self::device_id(&device_id)?;
        Ok(self.app.remove_unlisted(id).await?)
    }

    pub async fn rename_this_device(&self, name: String) -> Result<()> {
        Ok(self.app.rename_this_device(name).await?)
    }

    /// Works out what removing these devices means. Changes nothing yet. This device can't
    /// remove itself: see `leave_sync_account`. With none, only the keys are replaced, and the
    /// device list is repaired if it has to be. `DeviceListNotTrusted` means that this device
    /// can't do that, and another has to; if there is none, forget the account here and pair
    /// again.
    pub async fn plan_removal(&self, device_ids: Vec<String>) -> Result<Arc<Removal>> {
        let ids: Result<Vec<_>> = device_ids.iter().map(|id| device_id(id)).collect();
        let removal = self.app.plan_removal(ids?).await?;
        Ok(Arc::new(Removal(Arc::new(removal))))
    }

    /// Removes the devices. `confirmed_ids` are those of `remaining` that the user was shown and
    /// agreed to keep. `new_recovery_key` is needed if the removal says `MustReplace` or
    /// `MustReplaceAnyway`. Otherwise pass `None`: the present one stays, and a new one would never
    /// open anything, so the call fails with `Internal` and does nothing.
    ///
    /// After `Offline` or `Busy` it goes on by itself.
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

    /// Drops a removal that was begun and can't be finished as the user agreed.
    pub async fn abandon_removal(&self) -> Result<()> {
        Ok(self.app.abandon_removal().await?)
    }

    /// The former recovery key stops working at once. If somebody else may have seen it, a
    /// removal of no device is what helps: it replaces the account key as well.
    pub async fn replace_recovery_key(&self, new_key: Arc<WrittenRecoveryKey>) -> Result<()> {
        Ok(self.app.replace_recovery_key(new_key.0.clone()).await?)
    }

    // ----- Leaving -----

    /// Takes this device out of the account. Everything on it stays. Another device then has to
    /// finish, by removing the one that `has_left`; say so. If there is none, say that only the
    /// recovery key leads back in.
    pub async fn leave_sync_account(&self) -> Result<()> {
        Ok(self.app.leave_account().await?)
    }

    /// Deletes the account for all devices, and everything on the server. There is no way back.
    /// Each device keeps what it has.
    pub async fn delete_sync_account(&self) -> Result<()> {
        Ok(self.app.delete_account().await?)
    }

    /// For a device that is out already: forgets the account, so that it can be paired again.
    /// Everything on it stays.
    pub async fn forget_sync_account(&self) -> Result<()> {
        Ok(self.app.forget_account().await?)
    }

    // ----- Pushes -----

    /// Tells the server where to send this device's pushes. Call it with the token at every
    /// launch and once the device has joined; the same token again sends nothing.
    pub async fn set_push_token(
        &self,
        token: Vec<u8>,
        environment: PushEnvironmentView,
    ) -> Result<()> {
        Ok(self.app.set_push_token(token, environment.into()).await?)
    }

    /// For when the user turned notifications off.
    pub async fn remove_push_token(&self) -> Result<()> {
        Ok(self.app.remove_push_token().await?)
    }

    /// Acts on a push. `payload` is its `userInfo` as JSON. When this returns, everything it was
    /// about has been fetched, and a background task can end.
    ///
    /// Also call it when the user acts on the notification of a pushed alert, before
    /// `alerted_event`, `dismiss_alert` or `snooze_alert`: Daze then knows the alert, even if it
    /// wasn't running when it came.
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
