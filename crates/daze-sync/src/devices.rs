//! Signed device list queries, review confirmation, recovery key replacement, and push tokens.

use std::collections::BTreeSet;

use daze_crypto::{AddedBy, DeviceId, RosterDevice, RosterPin, VerifiedRoster};
use daze_proto::{DevicesResponse, ErrorCode, Platform, ReplaceRecoveryRequest};
use daze_proto::{PushEnvironment, PushRegistration, Sensitive};

use crate::account::ConfirmedRecoveryKey;
use crate::client::{Dropped, ROUNDS, Session, store_reviewed};
use crate::convert::device_in;
use crate::state::{meta, space};
use crate::suspects::Suspects;
use crate::transport::Call;
use crate::{Error, Result, SyncClient};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: DeviceId,
    /// Empty until the device publishes its name.
    pub name: String,
    pub added_by: AddedBy,
    /// Unix seconds.
    pub added_at: i64,
    pub is_this_device: bool,
    /// True until confirmed on this device (all other devices start as new on freshly
    /// paired or recovered devices).
    pub is_new: bool,
    /// Server-reported platform, or `None` when offline or absent from the server list.
    pub is_iphone: Option<bool>,
    /// True if the device signed out or was dropped by the server while still holding
    /// the account key; offer removal to rotate keys.
    pub has_left: bool,
}

#[derive(Debug, Clone)]
pub struct DeviceList {
    pub devices: Vec<DeviceInfo>,
    /// True if the server's latest roster was unreadable or did not descend from this
    /// device's trusted list. **Warn the user.** `devices` and `key_changes` reflect the
    /// last trusted roster, so entries in [`DeviceList::unlisted`] may be legitimate
    /// recently added devices.
    ///
    /// If persistent, offer [`SyncClient::plan_removal`] (with a suspected device or an
    /// empty list) to repair the roster.
    pub is_alarming: bool,
    /// Devices accepted by the server without an entry in the signed roster. **Warn the
    /// user** and offer [`SyncClient::remove_unlisted`]. A device mid-recovery appears here
    /// briefly; a persistent unlisted device may hold the account and recovery keys, so
    /// follow up with a key-rotation-only [`SyncClient::plan_removal`].
    pub unlisted: Vec<UnlistedDevice>,
    /// Names of devices dropped when another device repaired the roster. **Notify the user**
    /// that any belonging to them must be paired again. Cleared by [`SyncClient::mark_reviewed`].
    pub dropped: Vec<String>,
    /// Recovery key replacements since the last review on this device, oldest first.
    /// **Ask the user to verify each change** before calling [`SyncClient::mark_reviewed`];
    /// if unrecognized, remove the acting device instead.
    ///
    /// If never reviewed on this device, covers changes since account creation or since
    /// this device recovered with the key.
    pub key_changes: Vec<RecoveryKeyChange>,
    shown: RosterPin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryKeyChange {
    /// Acting device (retained in the roster even after removal).
    pub by: Option<RosterDevice>,
    /// Whether the acting device is still a member.
    pub by_is_member: bool,
    /// Unix seconds according to the acting device's clock.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlistedDevice {
    pub id: DeviceId,
    /// Unverified server-reported platform.
    pub is_iphone: bool,
    /// Unverified server-reported timestamp (Unix seconds).
    pub added_at: i64,
}

/// Pair of `(device_id, recovery_login_key_hex)` recording an unlisted recovery-key use.
type Exposure = ([u8; 16], String);

fn login_key(session: &Session) -> String {
    let key = session.roster.recovery().login_key();
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Unverified device metadata returned by the server.
pub(crate) struct ServerDevices {
    pub devices: Vec<daze_proto::Device>,
    /// True if a device was removed on the server and key rotation has not yet run.
    pub rotation_needed: bool,
    /// Devices removed since the recovery key was last replaced.
    pub removed: Vec<daze_proto::DeviceId>,
    /// Version of the accompanying roster if verification failed.
    pub refused_roster: Option<u64>,
}

pub(crate) fn unlisted(session: &Session, server: &[daze_proto::Device]) -> Vec<UnlistedDevice> {
    server
        .iter()
        .filter(|device| session.roster.find(device_in(device.id)).is_none())
        .map(|device| UnlistedDevice {
            id: device_in(device.id),
            is_iphone: device.platform == Platform::Ios,
            added_at: device.added_at,
        })
        .collect()
}

fn was_listed(session: &Session, id: DeviceId) -> bool {
    session.roster.find(id).is_some() || session.roster.find_removed(id).is_some()
}

impl SyncClient {
    /// Fetches the current device list from the server and verifies the signed roster.
    ///
    /// Call [`SyncClient::mark_reviewed`] once the user confirms all entries; until then,
    /// unconfirmed devices admitted by a removed device are treated as suspect.
    pub async fn devices(&self) -> Result<DeviceList> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        let server = self.server_devices(&mut session).await?;
        let mut list = self.device_list(&session, Some(&server.devices))?;
        list.is_alarming |= server.refused_roster.is_some();
        Ok(list)
    }

    /// Returns the last locally cached device list without contacting the server.
    pub fn known_devices(&self) -> Result<DeviceList> {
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
        self.device_list(&session, None)
    }

    fn device_list(
        &self,
        session: &Session,
        server: Option<&[daze_proto::Device]>,
    ) -> Result<DeviceList> {
        let mut reviewed: Vec<String> = Vec::new();
        let mut is_alarming = false;
        let mut dropped: Vec<Dropped> = Vec::new();
        let roster = &session.roster;
        let mut key_changes = Vec::new();
        self.state.within(|state| {
            key_changes = Suspects::new(session, state)?.key_changes();
            reviewed = crate::client::reviewed(state)?;
            is_alarming = state
                .read(space::META, meta::ROSTER_ALARM)?
                .unwrap_or_default();
            dropped = state.read(space::META, meta::DROPPED)?.unwrap_or_default();
            Ok(())
        })?;
        let info = |device: &RosterDevice| {
            let id = device.keys.id();
            let on_server =
                server.and_then(|devices| devices.iter().find(|device| device_in(device.id) == id));
            DeviceInfo {
                id,
                name: device.name.clone(),
                added_by: device.added_by,
                added_at: device.added_at,
                is_this_device: id == session.me(),
                is_new: id != session.me() && !reviewed.contains(&id.to_string()),
                is_iphone: on_server.map(|device| device.platform == Platform::Ios),
                has_left: server.is_some() && on_server.is_none(),
            }
        };
        Ok(DeviceList {
            devices: session.roster.devices().iter().map(info).collect(),
            is_alarming,
            unlisted: server.map_or_else(Vec::new, |server| unlisted(session, server)),
            dropped: dropped.into_iter().map(|device| device.name).collect(),
            key_changes: key_changes
                .into_iter()
                .map(|change| {
                    let member = roster.find(change.by);
                    let by = member.or_else(|| roster.find_removed(change.by));
                    RecoveryKeyChange {
                        by: by.cloned(),
                        by_is_member: member.is_some(),
                        at: change.at,
                    }
                })
                .collect(),
            shown: session.roster.head(),
        })
    }

    /// Fetches the server's device list and verifies the accompanying roster. If verification
    /// fails, `session` retains the prior trusted roster so callers can still diff against it.
    pub(crate) async fn server_devices(&self, session: &mut Session) -> Result<ServerDevices> {
        let answer: DevicesResponse = self
            .transport
            .get(&session.identity.device, "/v1/devices")
            .await?;
        let server = ServerDevices {
            refused_roster: self.try_accept_roster(session, &answer.roster)?,
            devices: answer.devices,
            rotation_needed: answer.rotation_needed,
            removed: answer.removed,
        };
        self.note_exposure(session, &server)?;
        Ok(server)
    }

    /// Persists unlisted active or server-removed devices that may know the active recovery key.
    /// Persisted locally so a malicious server cannot retroactively hide prior exposure.
    fn note_exposure(&self, session: &Session, server: &ServerDevices) -> Result<()> {
        let there = server.devices.iter().map(|device| &device.id);
        let found: Vec<Exposure> = there
            .chain(&server.removed)
            .filter(|id| !was_listed(session, device_in(**id)))
            .map(|id| (id.0, login_key(session)))
            .collect();
        if found.is_empty() {
            return Ok(());
        }
        self.state.within(|state| {
            let mut exposed: BTreeSet<Exposure> =
                state.read(space::META, meta::EXPOSED)?.unwrap_or_default();
            let before = exposed.len();
            exposed.extend(found.iter().cloned());
            if exposed.len() > before {
                state.write(space::META, meta::EXPOSED, &exposed)?;
            }
            Ok(())
        })
    }

    /// Returns true if an unlisted device is known to have used the active recovery key.
    /// Cleared only by replacing the recovery key. Listed devices that joined via recovery
    /// are evaluated separately during removal; see [`crate::removal`].
    pub(crate) fn recovery_key_exposed(&self, session: &Session) -> Result<bool> {
        let exposed: Option<BTreeSet<Exposure>> = self
            .state
            .within(|state| state.read(space::META, meta::EXPOSED))?;
        let login = login_key(session);
        // Ignore devices that finished writing themselves into the signed roster.
        Ok(exposed.unwrap_or_default().iter().any(|(device, key)| {
            *key == login && !was_listed(session, DeviceId::from_bytes(*device))
        }))
    }

    /// Records explicit user confirmation of every device and recovery key change in `list`
    /// (**do not call merely when the screen appears**). Covers only the snapshot in `list`.
    /// Remove any unrecognized device before calling this so recovery key rotation triggers
    /// if that device joined with the current key.
    pub async fn mark_reviewed(&self, list: &DeviceList) -> Result<()> {
        let _turn = self.turn.lock().await;
        let mut identity = self.identity()?;
        let roster = self.known_roster(&identity)?;
        // Ignore stale snapshots or snapshots not descended from the current trusted roster.
        if !roster.contains(&list.shown) || list.shown.sequence() < identity.reviewed_pin.sequence()
        {
            return Ok(());
        }
        let shown: Vec<DeviceId> = list.devices.iter().map(|device| device.id).collect();
        self.state.within(|state| {
            let dropped: Option<Vec<Dropped>> = state.read(space::META, meta::DROPPED)?;
            // Retain any newly dropped devices added after `list` was captured.
            let mut untold = dropped.unwrap_or_default();
            for name in &list.dropped {
                if let Some(at) = untold.iter().position(|device| device.name == *name) {
                    untold.remove(at);
                }
            }
            state.write(space::META, meta::DROPPED, &untold)?;
            store_reviewed(state, &shown)
        })?;
        identity.reviewed_pin = list.shown;
        identity.never_reviewed = false;
        identity.save(&*self.secrets)
    }

    /// Immediately revokes server access for an unlisted device from [`DeviceList::unlisted`].
    /// **Follow up with a key-rotation-only [`SyncClient::plan_removal`]** to rotate both
    /// the account key and recovery key; until replaced, any subsequent removal also requires
    /// a new recovery key.
    pub async fn remove_unlisted(&self, id: DeviceId) -> Result<()> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        // Allowed even during a roster alarm, evaluated against the last trusted roster.
        let on_server = self.server_devices(&mut session).await?.devices;
        if !unlisted(&session, &on_server).iter().any(|it| it.id == id) {
            // Already removed or now present in the signed roster (which requires full removal).
            return Ok(());
        }
        let path = format!("/v1/devices/{id}");
        Ok(self
            .transport
            .delete_if_there(&session.identity.device, &path)
            .await?)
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
            self.trust(session, roster, version, true)?;
            return Ok(true);
        }
        self.update_roster(session).await?;
        Ok(false)
    }

    /// Replaces the recovery key, invalidating the previous key immediately. Safe to retry
    /// with the same key after a temporary error.
    pub async fn replace_recovery_key(&self, new: &ConfirmedRecoveryKey) -> Result<()> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        self.update_roster(&mut session).await?;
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
                    return self.trust(&mut session, roster, version, true);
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
