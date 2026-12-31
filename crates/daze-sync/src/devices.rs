//! Device list management, recovery key exposure tracking, and push token registration.
//!
//! # Known devices
//!
//! Devices added by another member are surfaced to the user as new until confirmed via
//! [`SyncClient::acknowledge_devices`]. Devices already present when this device joined, as well
//! as devices this device approved itself, are treated as known.
//!
//! # Recovery key exposure
//!
//! The server grants API access to an unlisted device only when it authenticates with the
//! recovery key. A legitimate recovering device appends itself to the signed roster immediately
//! afterward. A device that fails to do so holds both the recovery key and the account key and
//! may be unauthorized. Any such observation is persisted immediately so later server responses
//! cannot erase it, and remains active until the device appears in the signed roster or the
//! recovery key is replaced.
//!
//! Warnings are suppressed for [`RECOVERING_SECONDS`] to allow legitimate recovery to complete.
//! While an exposure is unresolved, automatic account key rotation is paused: rotating would
//! revoke a legitimately recovering device, whereas an unauthorized device could still obtain
//! the next key using the recovery key.

use daze_crypto::{AddedBy, DeviceId, RosterDevice, VerifiedRoster};
use daze_proto::{DevicesResponse, ErrorCode, Platform, ReplaceRecoveryRequest};
use daze_proto::{PushEnvironment, PushRegistration, Sensitive};
use serde::{Deserialize, Serialize};

use crate::account::RecoveryKeyDraft;
use crate::client::{ROUNDS, Session};
use crate::convert::device_in;
use crate::custody::PendingRemoval;
use crate::state::{State, meta, space};
use crate::transport::Call;
use crate::{Error, Result, SyncClient};

/// Grace period for a recovery-authenticated device to append itself to the signed roster
/// before warning the user.
const RECOVERING_SECONDS: u64 = 5 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: DeviceId,
    /// Empty until the device publishes its name.
    pub name: String,
    pub added_by: AddedBy,
    /// Unix seconds.
    pub added_at: i64,
    pub is_this_device: bool,
    /// Added by another device and not yet acknowledged on this device.
    pub is_new: bool,
    /// Server-reported platform, or `None` when offline.
    pub is_iphone: Option<bool>,
}

/// Recorded observation of a device that may have unauthorized possession of a recovery key.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct Exposure {
    device: String,
    /// Hex-encoded public login key identifying the exposed recovery key.
    login_key: String,
    /// Unix timestamp in seconds according to this device's clock.
    seen_at: i64,
    /// True if the device was a roster member that was revoked; false if it was never listed
    /// (and may still be completing recovery).
    was_member: bool,
}

fn login_key(roster: &VerifiedRoster) -> String {
    let key = roster.recovery().login_key();
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Unverified device metadata returned by the server.
pub(crate) struct ServerDevices {
    pub devices: Vec<daze_proto::Device>,
    /// True if a device was removed on the server and key rotation has not yet run.
    pub rotation_needed: bool,
}

impl ServerDevices {
    pub fn find(&self, id: DeviceId) -> Option<&daze_proto::Device> {
        self.devices
            .iter()
            .find(|device| device_in(device.id) == id)
    }
}

pub(crate) fn was_listed(roster: &VerifiedRoster, id: DeviceId) -> bool {
    roster.find(id).is_some() || roster.find_removed(id).is_some()
}

impl SyncClient {
    /// Returns the active devices in the account, falling back to the last verified local roster
    /// when the server is unreachable.
    pub async fn devices(&self) -> Result<Vec<DeviceInfo>> {
        let turn = self.turn.lock().await;
        let listed = async {
            let mut session = self.refresh(&turn).await?;
            let server = self.server_devices(&mut session).await?;
            self.list(&session, Some(&server))
        };
        match listed.await {
            Err(error) if error.is_temporary() => self.known_devices(),
            listed => listed,
        }
    }

    /// Returns the last locally verified device list without contacting the server.
    pub fn known_devices(&self) -> Result<Vec<DeviceInfo>> {
        let mut identity = self.identity()?;
        let mut roster = self.known_roster(&identity);
        if roster.is_err() {
            // Retry once if a concurrent key rotation ran between reading identity and roster.
            identity = self.identity()?;
            roster = self.known_roster(&identity);
        }
        let session = Session {
            identity,
            roster: roster?,
            roster_version: 0,
        };
        self.list(&session, None)
    }

    /// Builds the user-visible device list, excluding devices that have signed out or have a
    /// pending removal (their signed roster removal follows automatically with key rotation).
    pub(crate) fn list(
        &self,
        session: &Session,
        server: Option<&ServerDevices>,
    ) -> Result<Vec<DeviceInfo>> {
        let me = session.me();
        let known: Vec<String> = self
            .state
            .within(|state| state.read(space::META, meta::KNOWN_DEVICES))?
            .unwrap_or_default();
        let going = PendingRemoval::load(&*self.secrets)?.map_or(Vec::new(), |it| it.remove);
        let is_there = |device: &&RosterDevice| {
            let id = device.keys.id();
            let is_gone = server.is_some_and(|server| server.find(id).is_none());
            id == me || !is_gone && !going.contains(&id)
        };
        let devices = session.roster.devices().iter().filter(is_there);
        let info = |device: &RosterDevice| {
            let id = device.keys.id();
            let on_server = server.and_then(|server| server.find(id));
            DeviceInfo {
                id,
                name: device.name.clone(),
                added_by: device.added_by,
                added_at: device.added_at,
                is_this_device: id == me,
                is_new: id != me
                    && device.added_by != AddedBy::Device(me)
                    && !known.contains(&id.to_string()),
                is_iphone: on_server.map(|device| device.platform == Platform::Ios),
            }
        };
        Ok(devices.map(info).collect())
    }

    /// Marks the specified devices as acknowledged so they are no longer flagged as new. Pass
    /// only devices displayed to the user.
    pub async fn acknowledge_devices(&self, devices: &[DeviceId]) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.identity()?;
        self.state.within(|state| {
            let known: Option<Vec<String>> = state.read(space::META, meta::KNOWN_DEVICES)?;
            let mut known = known.unwrap_or_default();
            for id in devices.iter().map(DeviceId::to_string) {
                if !known.contains(&id) {
                    known.push(id);
                }
            }
            state.write(space::META, meta::KNOWN_DEVICES, &known)
        })
    }

    /// Fetches the server's device list, verifies the accompanying signed roster, and records
    /// any unlisted devices.
    pub(crate) async fn server_devices(&self, session: &mut Session) -> Result<ServerDevices> {
        let answer: DevicesResponse = self
            .transport
            .get(&session.identity.device, "/v1/devices")
            .await?;
        self.accept_roster(session, &answer.roster)?;
        let on_server = answer.devices.iter().map(|device| &device.id);
        let unlisted: Vec<DeviceId> = on_server
            .chain(&answer.removed)
            .map(|id| device_in(*id))
            .filter(|id| !was_listed(&session.roster, *id))
            .collect();
        self.note_exposure(session, &unlisted, false)?;
        Ok(ServerDevices {
            devices: answer.devices,
            rotation_needed: answer.rotation_needed,
        })
    }

    /// Persists exposure records for devices that may possess the current recovery key without
    /// authorization.
    pub(crate) fn note_exposure(
        &self,
        session: &Session,
        devices: &[DeviceId],
        was_member: bool,
    ) -> Result<()> {
        if devices.is_empty() {
            return Ok(());
        }
        let login_key = login_key(&session.roster);
        self.state.within(|state| {
            let mut all = exposures(state)?;
            let before = all.len();
            // Prune exposure records for previously replaced recovery keys.
            all.retain(|it| it.login_key == login_key);
            let mut has_changed = all.len() != before;
            for device in devices.iter().map(DeviceId::to_string) {
                let is_noted = |it: &Exposure| it.device == device && it.was_member == was_member;
                if !all.iter().any(is_noted) {
                    all.push(Exposure {
                        device,
                        login_key: login_key.clone(),
                        seen_at: self.runtime.now(),
                        was_member,
                    });
                    has_changed = true;
                }
            }
            if has_changed {
                state.write(space::META, meta::EXPOSURES, &all)?;
            }
            Ok(())
        })
    }

    /// Returns active exposure records for the current recovery key.
    fn present_exposures(&self, session: &Session) -> Result<Vec<Exposure>> {
        let login_key = login_key(&session.roster);
        let mut all = self.state.within(exposures)?;
        all.retain(|exposure| {
            let id = exposure.device.parse().ok();
            let is_listed = id.is_some_and(|id| was_listed(&session.roster, id));
            exposure.login_key == login_key && (exposure.was_member || !is_listed)
        });
        Ok(all)
    }

    pub(crate) fn recovery_key_exposed(&self, session: &Session) -> Result<bool> {
        Ok(!self.present_exposures(session)?.is_empty())
    }

    /// Returns true if an unresolved recovery key exposure should be reported to the user,
    /// excluding unlisted devices still within the [`RECOVERING_SECONDS`] grace period.
    pub(crate) fn recovery_key_misused(&self, session: &Session) -> Result<bool> {
        let now = self.runtime.now();
        let is_certain = |exposure: &Exposure| {
            exposure.was_member || now.abs_diff(exposure.seen_at) >= RECOVERING_SECONDS
        };
        Ok(self.present_exposures(session)?.iter().any(is_certain))
    }

    /// Updates this device's display name (deferred until next sync if offline).
    /// Fails with [`Error::DeviceListFull`] if the roster is at capacity.
    pub async fn rename_this_device(&self, name: &str) -> Result<()> {
        if name.len() > daze_crypto::roster::MAX_DEVICE_NAME_LEN {
            return Err(Error::TooLarge);
        }
        let turn = self.turn.lock().await;
        self.identity()?;
        self.state
            .within(|state| state.write(space::META, meta::DEVICE_NAME, name))?;
        match self.refresh(&turn).await {
            Ok(mut session) => match self.apply_name(&mut session).await {
                Err(error) if error.is_temporary() => Ok(()),
                done => done,
            },
            Err(error) if error.is_temporary() => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Publishes the pending local device name to the signed roster if it differs.
    pub(crate) async fn apply_name(&self, session: &mut Session) -> Result<()> {
        let name: Option<String> = self
            .state
            .within(|state| state.read(space::META, meta::DEVICE_NAME))?;
        let Some(name) = name else { return Ok(()) };
        for _ in 0..ROUNDS {
            let me = session.roster.find(session.me());
            if me.is_none_or(|me| me.name == name) {
                return Ok(());
            }
            let device = &session.identity.device;
            let roster = session
                .roster
                .with_name(device, &name, self.runtime.now())?;
            if self.write_roster(session, roster).await? {
                return Ok(());
            }
        }
        Err(Error::Busy { retry_after: None })
    }

    /// Uploads a locally signed roster update; returns `false` and refreshes `session` on conflict.
    async fn write_roster(&self, session: &mut Session, roster: VerifiedRoster) -> Result<bool> {
        let record = self.seal_roster(session, &roster)?;
        if self.put_roster(session, record).await? {
            let version = session.roster_version + 1;
            self.trust(session, roster, version)?;
            return Ok(true);
        }
        self.update_roster(session).await?;
        Ok(false)
    }

    /// Replaces the recovery key, invalidating the previous key. Safe to retry with the same key
    /// after a temporary error.
    ///
    /// If another device holds the previous recovery key or a key rotation is already due, this
    /// also rotates the account key and revokes unlisted devices. As with
    /// [`SyncClient::remove_device`], once started, rotation completes automatically on future
    /// syncs.
    pub async fn replace_recovery_key(&self, new: &RecoveryKeyDraft) -> Result<()> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        let server = self.server_devices(&mut session).await?;
        let unfinished = PendingRemoval::load(&*self.secrets)?;
        if unfinished.is_some()
            || self.recovery_key_exposed(&session)?
            || self.is_key_change_due(&session, &server)
        {
            let wanted = PendingRemoval {
                recovery_key: Some(new.0.to_text()),
                ..unfinished.clone().unwrap_or_default()
            };
            return self
                .request(&turn, session, server, unfinished, wanted)
                .await;
        }
        for _ in 0..ROUNDS {
            let recipient = new.0.recipient();
            // Idempotent if a prior attempt succeeded before its response arrived.
            if *session.roster.recovery() == recipient {
                return Ok(());
            }
            let identity = &session.identity;
            let now = self.runtime.now();
            let roster = session
                .roster
                .with_recovery(&identity.device, recipient, now)?;
            let request = ReplaceRecoveryRequest {
                recovery: self.recovery_setup(&identity.key, &roster)?,
                roster: self.seal_roster(&session, &roster)?,
            };
            let answer: Call<()> = self
                .transport
                .tell(&identity.device, "PUT", "/v1/recovery", &request)
                .await;
            match answer {
                Ok(()) => {
                    let version = session.roster_version + 1;
                    return self.trust(&mut session, roster, version);
                }
                Err(failure) if failure.is(ErrorCode::StaleVersion) => {
                    self.update_roster(&mut session).await?;
                }
                Err(failure) => return Err(failure.error),
            }
        }
        Err(Error::Busy { retry_after: None })
    }

    /// Registers this device's APNs token on the server. Call on every launch; the token
    /// is not persisted locally.
    pub async fn set_push_token(&self, token: &[u8], environment: PushEnvironment) -> Result<()> {
        let identity = self.identity()?;
        let token = token.iter().map(|byte| format!("{byte:02x}")).collect();
        let registration = PushRegistration {
            token: Sensitive(token),
            environment,
        };
        Ok(self
            .transport
            .tell(
                &identity.device,
                "PUT",
                "/v1/devices/me/push-token",
                &registration,
            )
            .await?)
    }

    /// Unregisters this device's push token when notifications are disabled.
    pub async fn remove_push_token(&self) -> Result<()> {
        let identity = self.identity()?;
        Ok(self
            .transport
            .delete_if_there(&identity.device, "/v1/devices/me/push-token")
            .await?)
    }
}

fn exposures(state: &dyn State) -> Result<Vec<Exposure>> {
    Ok(state
        .read(space::META, meta::EXPOSURES)?
        .unwrap_or_default())
}
