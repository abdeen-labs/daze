//! The account's devices, by the signed list that the server can't change, and the recovery key.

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
    /// Empty until the device has named itself.
    pub name: String,
    pub added_by: AddedBy,
    /// Unix seconds.
    pub added_at: i64,
    pub is_this_device: bool,
    /// The user hasn't confirmed it on this device yet. Point it out. On a device that has just
    /// come in, that is every other one.
    pub is_new: bool,
    /// As the server says, or `None` if it couldn't be asked or doesn't have the device.
    pub is_iphone: Option<bool>,
    /// It signed out, or the server alone dropped it, but it still has the account key. Offer to
    /// remove it.
    pub has_left: bool,
}

#[derive(Debug, Clone)]
pub struct DeviceList {
    pub devices: Vec<DeviceInfo>,
    /// The server's last list couldn't be read or wasn't a continuation of the one this device
    /// trusts. **Warn the user.** What is shown here, with the changes of the recovery key, is the
    /// trusted one, so a device in
    /// [`DeviceList::unlisted`] may be the user's own, added in what can't be read.
    ///
    /// If it stays so, offer [`SyncClient::plan_removal`], which repairs the list: with the
    /// device that the user suspects, or with none.
    pub is_alarming: bool,
    /// Devices that the server lets in although no device of the account signed for them.
    /// **Warn the user** and offer [`SyncClient::remove_unlisted`]. One that is only just coming
    /// in with the recovery key is here for a few seconds. One that stays may have the account
    /// key, if whoever runs it had the recovery key. So replace both afterward: that is a
    /// [removal](SyncClient::plan_removal) of no device.
    pub unlisted: Vec<UnlistedDevice>,
    /// Names of devices that lost access when another device repaired the list, because it
    /// didn't know them. **Tell the user**: their own have to be paired again. They are here
    /// until [`SyncClient::mark_reviewed`].
    pub dropped: Vec<String>,
    /// Every time the recovery key was replaced since the user last reviewed this list, oldest
    /// first. **Ask whether each was them** before [`SyncClient::mark_reviewed`], which vouches for
    /// all of these. If one wasn't, have them remove the device that did it.
    ///
    /// If the user never reviewed the list on this device, it goes back to the start of the account,
    /// or to where they typed the key on this one.
    pub key_changes: Vec<RecoveryKeyChange>,
    shown: RosterPin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryKeyChange {
    /// Always known, since the list keeps those that were removed.
    pub by: Option<RosterDevice>,
    /// Whether it is still in the account.
    pub by_is_member: bool,
    /// Unix seconds, by that device's clock.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlistedDevice {
    pub id: DeviceId,
    /// This and the time are only what the server says.
    pub is_iphone: bool,
    /// Unix seconds.
    pub added_at: i64,
}

/// The ID of a device, and the login key of the recovery key that was in force.
type Exposure = ([u8; 16], String);

fn login_key(session: &Session) -> String {
    let key = session.roster.recovery().login_key();
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What the server says, which proves nothing.
pub(crate) struct ServerDevices {
    pub devices: Vec<daze_proto::Device>,
    /// A device was removed there, and the account key hasn't been replaced yet.
    pub rotation_needed: bool,
    /// Since the recovery key was last replaced.
    pub removed: Vec<daze_proto::DeviceId>,
    /// The version of the roster that came with it, if it was refused.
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
    /// The devices in the account, after syncing the list.
    ///
    /// Once the user has seen it, call [`SyncClient::mark_reviewed`]. Until then, a removal
    /// treats what is new as suspect if a device that is being removed did it.
    pub async fn devices(&self) -> Result<DeviceList> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        let server = self.server_devices(&mut session).await?;
        let mut list = self.device_list(&session, Some(&server.devices))?;
        list.is_alarming |= server.refused_roster.is_some();
        Ok(list)
    }

    /// The same without the server, as this device last saw it.
    pub fn known_devices(&self) -> Result<DeviceList> {
        let mut identity = self.identity()?;
        let mut roster = self.known_roster(&identity);
        if roster.is_err() {
            // The key was replaced between the two.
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

    /// The server's list, after taking over the roster that comes with it. If the roster is
    /// refused, the session keeps the one trusted before, and the list is still worth comparing
    /// with that.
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

    /// Remembers which devices outside the list, there now or removed, may know the recovery key
    /// in force. Every call that deletes a device from the server comes through here first.
    ///
    /// The server reports the removed ones too, so that every device learns of one that another
    /// removed. They are remembered here as well, so that it can't take that back.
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

    /// Whether a device that never was in the list is known to have used the recovery key in
    /// force. Only replacing the key ends that. One that joined with the key and was removed is
    /// for the device that removes it to judge: see [`crate::removal`].
    pub(crate) fn recovery_key_exposed(&self, session: &Session) -> Result<bool> {
        let exposed: Option<BTreeSet<Exposure>> = self
            .state
            .within(|state| state.read(space::META, meta::EXPOSED))?;
        let login = login_key(session);
        // One that is in the list by now was only just coming in.
        Ok(exposed.unwrap_or_default().iter().any(|(device, key)| {
            *key == login && !was_listed(session, DeviceId::from_bytes(*device))
        }))
    }

    /// Call this once the user has looked at `list`, recognizes every device in it and says that
    /// every change of the recovery key was theirs. It covers just what is in `list`. **Not when
    /// it only appears on the screen**: from here on, a device in it counts as the user's own. If
    /// they don't recognize one, have them remove it first. Only then does that ask for a new
    /// recovery key if the device came in with the present one.
    pub async fn mark_reviewed(&self, list: &DeviceList) -> Result<()> {
        let _turn = self.turn.lock().await;
        let mut identity = self.identity()?;
        let roster = self.known_roster(&identity)?;
        // What isn't in the roster can't be reviewed, and is reported until it is gone.
        if !roster.contains(&list.shown) || list.shown.sequence() < identity.reviewed_pin.sequence()
        {
            return Ok(());
        }
        let shown: Vec<DeviceId> = list.devices.iter().map(|device| device.id).collect();
        self.state.within(|state| {
            let dropped: Option<Vec<Dropped>> = state.read(space::META, meta::DROPPED)?;
            // One that came since the list was made is still to be told.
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

    /// Has the server lock out a device of [`DeviceList::unlisted`]. That is quick, but it may
    /// still have the account key and the recovery key. **Go on with
    /// [`SyncClient::plan_removal`] for no device**, which replaces both. Until the recovery key
    /// is replaced, every other removal requires a new one too.
    pub async fn remove_unlisted(&self, id: DeviceId) -> Result<()> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        // Also during an alarm: the user was shown it by the list that is still trusted.
        let on_server = self.server_devices(&mut session).await?.devices;
        if !unlisted(&session, &on_server).iter().any(|it| it.id == id) {
            // It is gone, or listed by now. A listed one takes a removal.
            return Ok(());
        }
        let path = format!("/v1/devices/{id}");
        Ok(self
            .transport
            .delete_if_there(&session.identity.device, &path)
            .await?)
    }

    /// Changes what the other devices call this one. Offline, it happens at the next sync. Fails
    /// with [`Error::DeviceListFull`] if there is no room for it.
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

    /// Signs the wanted name into the roster if it has another.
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

    /// Uploads a roster with an entry of this device's. `false` if another device was first;
    /// the session then has the roster to start over from.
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

    /// Replaces the recovery key. The old one stops working at once. After a temporary error,
    /// call it again with the same key: the user has it on paper now.
    pub async fn replace_recovery_key(&self, new: &ConfirmedRecoveryKey) -> Result<()> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        self.update_roster(&mut session).await?;
        for _ in 0..ROUNDS {
            let recipient = new.0.recipient();
            // An earlier attempt got through.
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

    /// Tells the server where to push to. Call it at every launch, with the token that Apple
    /// gives the app each time; it is stored nowhere here.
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

    /// For when the user turns notifications off on this device.
    pub async fn remove_push_token(&self) -> Result<()> {
        let identity = self.identity()?;
        Ok(self
            .transport
            .delete_if_there(&identity.device, "/v1/devices/me/push-token")
            .await?)
    }
}
