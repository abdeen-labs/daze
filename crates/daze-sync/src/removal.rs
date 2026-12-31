//! Changing the account key, to remove devices and to replace a recovery key that others know.
//!
//! Three things lead to it: [`SyncClient::remove_device`], a
//! [`SyncClient::replace_recovery_key`] while someone else has the present one, and a device that
//! signed out, which [`SyncClient::sync`] follows up without asking or telling anyone.
//!
//! It goes in rounds, and each works out anew what there is to do: every device in the signed
//! list stays, except the ones that the user picked and those that the server doesn't have
//! anymore. Whatever else the server lists is locked out. Then the server freezes the account,
//! this device encrypts everything again, and the server puts all of it in force at once. If
//! the devices or the list have changed meanwhile, the next round takes over.
//!
//! # Interruptions
//!
//! What the user asked for, a new recovery key included, is in the Keychain before the server
//! hears of it. Until the server has put the new key in force, devices have been locked out and
//! nothing else has happened, so the next sync simply starts over with another key. If only the
//! server's last answer was lost, the next request finds that the key has changed and fetches it
//! the way every other device does.
//!
//! # When it takes a new recovery key
//!
//! - A device that is being removed knows the present one: it joined with it, or set it (see
//!   [`daze_crypto::VerifiedRoster::recovery_key_known_to`]).
//! - Someone who isn't in the list has used it (see [`crate::devices`]).
//!
//! Without a new one, either could come straight back. A device that signed out by itself is no
//! reason to replace it.

use std::collections::{BTreeMap, HashSet};

use daze_crypto::{DeviceId, RecoveryKey, Rotation, VerifiedRoster};
use daze_proto::{
    AlertSetsResponse, Bytes, ChangesResponse, CommitRotationRequest, CommitRotationResponse,
    DeviceKey, EncryptedAlert, EncryptedRecord, ErrorCode, MAX_ALERTS_PER_REQUEST, RotationId,
    StageAlertsRequest, StageRecordsRequest, StagedAlertSet, StartRotationRequest,
    StartRotationResponse,
};

use crate::account::RecoveryKeyDraft;
use crate::client::{ROUNDS, Session, Turn};
use crate::content::{AlertIds, AlertedEvent};
use crate::convert::{
    alert_in, alert_out, calendar_in, calendar_out, device_in, device_out, fixed, record_in,
    record_out,
};
use crate::custody::{Identity, PendingRemoval, REMOVAL_SECRET};
use crate::devices::{ServerDevices, was_listed};
use crate::sync::in_batches;
use crate::transport::Call;
use crate::{Error, Result, SyncClient};

/// Maximum retry attempts when an alert set changes while reading it during rotation.
const READ_ATTEMPTS: usize = 3;

/// What there is to do, going by the devices and the list as they are now.
pub(crate) struct Work {
    /// To take off the signed list.
    leaving: Vec<DeviceId>,
    /// To lock out at the server first.
    lock_out: Vec<DeviceId>,
    /// To put in force.
    recovery: Option<RecoveryKey>,
    /// It takes a new recovery key, and there is none.
    lacks_recovery_key: bool,
}

impl SyncClient {
    /// Whether removing this device takes a new recovery key.
    pub async fn removal_needs_recovery_key(&self, device: DeviceId) -> Result<bool> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        self.server_devices(&mut session).await?;
        self.needs_recovery_key(&session, device)
    }

    fn needs_recovery_key(&self, session: &Session, device: DeviceId) -> Result<bool> {
        let unfinished = PendingRemoval::load(&*self.secrets)?;
        if unfinished.is_some_and(|it| it.recovery_key.is_some()) {
            // One is about to come into force.
            return Ok(false);
        }
        Ok(session.roster.recovery_key_known_to(device) || self.recovery_key_exposed(session)?)
    }

    /// Removes another device from the account and changes the account key.
    ///
    /// Fails with [`Error::NewRecoveryKeyNeeded`] if it takes a new recovery key and there is
    /// none, which can also come up only now; call it again with one. A new key that is passed
    /// always comes into force, since the user has written it down.
    ///
    /// After a [temporary](Error::is_temporary) error nothing has changed. Once the server has locked the device out,
    /// this succeeds even if the connection breaks: the rest follows with the next
    /// [`SyncClient::sync`].
    pub async fn remove_device(
        &self,
        device: DeviceId,
        new_recovery_key: Option<&RecoveryKeyDraft>,
    ) -> Result<()> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        if device == session.me() {
            // That is what signing out is for.
            return Err(Error::Crypto(daze_crypto::Error::InvalidRoster));
        }
        let server = self.server_devices(&mut session).await?;
        if new_recovery_key.is_none() && self.needs_recovery_key(&session, device)? {
            return Err(Error::NewRecoveryKeyNeeded);
        }
        let unfinished = PendingRemoval::load(&*self.secrets)?;
        let mut wanted = unfinished.clone().unwrap_or_default();
        if !wanted.remove.contains(&device) {
            wanted.remove.push(device);
        }
        if let Some(key) = new_recovery_key {
            wanted.recovery_key = Some(key.0.to_text());
        }
        self.request(&turn, session, server, unfinished, wanted)
            .await
    }

    /// Carries out what the user `wanted`. If that fails before the server has heard of it,
    /// what was `unfinished` before is all that remains.
    pub(crate) async fn request(
        &self,
        turn: &Turn<'_>,
        session: Session,
        server: ServerDevices,
        unfinished: Option<PendingRemoval>,
        wanted: PendingRemoval,
    ) -> Result<()> {
        wanted.save(&*self.secrets)?;
        let mut is_told = false;
        match self
            .change_account_key(turn, session, server, &mut is_told)
            .await
        {
            Err(error) if !is_told => {
                match unfinished {
                    Some(unfinished) => unfinished.save(&*self.secrets)?,
                    None => self.secrets.delete(REMOVAL_SECRET)?,
                }
                Err(error)
            }
            Err(error) if error.is_temporary() => {
                log::info!("the account key will be changed with the next sync: {error}");
                Ok(())
            }
            done => done,
        }
    }

    /// Whether a device has left that still has the account key.
    pub(crate) fn is_key_change_due(&self, session: &Session, server: &ServerDevices) -> bool {
        let is_gone = |id| id != session.me() && server.find(id).is_none();
        let mut members = session.roster.devices().iter();
        server.rotation_needed || members.any(|device| is_gone(device.keys.id()))
    }

    /// `None` if the account key can stay, which also settles what the user asked for.
    pub(crate) fn work(&self, session: &Session, server: &ServerDevices) -> Result<Option<Work>> {
        let unfinished = PendingRemoval::load(&*self.secrets)?;
        let is_unfinished = unfinished.is_some();
        let pending = unfinished.unwrap_or_default();
        let (me, roster) = (session.me(), &session.roster);
        let is_picked = |id: DeviceId| id != me && pending.remove.contains(&id);
        let leaving: Vec<DeviceId> = roster
            .devices()
            .iter()
            .map(|device| device.keys.id())
            .filter(|id| *id != me && (is_picked(*id) || server.find(*id).is_none()))
            .collect();
        let recovery = pending
            .recovery_key
            .as_ref()
            .map(|text| RecoveryKey::from_text(text))
            .transpose()?
            .filter(|key| *roster.recovery() != key.recipient());

        let on_server = server.devices.iter().map(|device| device_in(device.id));
        let lock_out: Vec<DeviceId> = on_server
            .filter(|id| {
                // One that isn't in the list may still be recovering. Only a new recovery key
                // makes it clear that it isn't to stay.
                let is_stranger =
                    roster.find(*id).is_none() && (recovery.is_some() || was_listed(roster, *id));
                *id != me && (is_picked(*id) || is_stranger)
            })
            .collect();

        let mut picked = leaving.iter().filter(|id| is_picked(**id));
        let lacks_recovery_key = recovery.is_none()
            && (picked.any(|id| roster.recovery_key_known_to(*id))
                || self.recovery_key_exposed(session)?);
        let is_wanted =
            recovery.is_some() || leaving.iter().chain(&lock_out).any(|id| is_picked(*id));
        let is_due = self.is_key_change_due(session, server);
        if !is_wanted && (lacks_recovery_key || !is_due) {
            if is_unfinished {
                self.secrets.delete(REMOVAL_SECRET)?;
            }
            return Ok(None);
        }
        Ok(Some(Work {
            leaving,
            lock_out,
            recovery,
            lacks_recovery_key,
        }))
    }

    /// `is_told` is set as soon as the server may have done something about it.
    pub(crate) async fn change_account_key(
        &self,
        turn: &Turn<'_>,
        mut session: Session,
        mut server: ServerDevices,
        is_told: &mut bool,
    ) -> Result<()> {
        for _ in 0..ROUNDS {
            let Some(work) = self.work(&session, &server)? else {
                return Ok(());
            };
            let device = &session.identity.device;
            for id in &work.lock_out {
                let path = format!("/v1/devices/{id}");
                let done = self.transport.delete_if_there(device, &path).await;
                *is_told |= may_have_happened(&done);
                done?;
            }
            let start = StartRotationRequest {
                generation: session.generation(),
            };
            let started: Call<StartRotationResponse> =
                self.transport.ask(device, "/v1/rotations", &start).await;
            *is_told |= may_have_happened(&started);
            let id = started?.rotation_id;
            match self.rotate(&mut session, id).await {
                Ok(true) => return Ok(()),
                Ok(false) => self.abandon(&session, id).await,
                Err(error) => {
                    // Best-effort abort so other devices unfreeze immediately instead of waiting for timeout.
                    if !matches!(error, Error::Offline) {
                        self.abandon(&session, id).await;
                    }
                    return Err(error);
                }
            }
            // This also finds out whether a commit whose answer was lost has succeeded.
            session = self.refresh(turn).await?;
            server = self.server_devices(&mut session).await?;
        }
        Err(Error::Busy { retry_after: None })
    }

    async fn abandon(&self, session: &Session, id: RotationId) {
        let path = format!("/v1/rotations/{id}");
        let _ = self.transport.delete(&session.identity.device, &path).await;
    }

    /// Gives up what the user asked for, because it takes a new recovery key. The devices that
    /// were locked out stay out, and the matter of the recovery key stays open.
    fn give_up(&self, session: &Session, leaving: &[DeviceId]) -> Result<bool> {
        let knows = |id: &&DeviceId| session.roster.recovery_key_known_to(**id);
        let picked = PendingRemoval::load(&*self.secrets)?.map_or(Vec::new(), |it| it.remove);
        let exposed: Vec<DeviceId> = leaving
            .iter()
            .filter(knows)
            .filter(|id| picked.contains(id))
            .copied()
            .collect();
        self.note_exposure(session, &exposed, true)?;
        self.secrets.delete(REMOVAL_SECRET)?;
        Err(Error::NewRecoveryKeyNeeded)
    }

    /// Runs staging and commit for a started rotation. Returns `false` if something changed
    /// meanwhile, so that it takes another round.
    async fn rotate(&self, session: &mut Session, id: RotationId) -> Result<bool> {
        // The account is frozen now, but someone may have joined right before that.
        let server = self.server_devices(session).await?;
        let Some(work) = self.work(session, &server)? else {
            return Ok(false);
        };
        if work.lacks_recovery_key {
            return self.give_up(session, &work.leaving);
        }
        if !work.lock_out.is_empty() {
            return Ok(false);
        }
        let device = &session.identity.device;
        let Some(roster) = self.sign_changes(session, &work)? else {
            return self.give_up(session, &work.leaving);
        };
        let mut rng = self.runtime.rng();
        let rotation = Rotation::start(&session.identity.key, roster, &mut rng)?;
        let record_count = self.move_records(session, &rotation, id).await?;
        let alert_count = self.move_alerts(session, &rotation, id).await?;

        if session.roster_version == u64::MAX {
            return Err(Error::UnexpectedAnswer);
        }
        let roster = rotation.roster(session.roster_version, &mut rng)?;
        let mut keys = Vec::new();
        for (device, sealed) in rotation.seal_to_devices(device, &mut rng)? {
            keys.push(DeviceKey {
                device_id: device_out(device),
                sealed_key: fixed(&sealed.to_bytes())?,
            });
        }
        let remaining = rotation.remaining();
        let commit = CommitRotationRequest {
            keys,
            roster: EncryptedRecord {
                id: record_out(roster.id),
                version: roster.version,
                sealed: daze_proto::Blob(roster.sealed),
            },
            recovery_login_key: Bytes(*remaining.recovery().login_key()),
            wrapped_key: fixed(&rotation.wrap_for_recovery(&mut rng)?.to_bytes())?,
            record_count,
            alert_count,
        };
        if let Some(mut pending) = PendingRemoval::load(&*self.secrets)? {
            // Before sending, so that success is recognized even if the answer gets lost.
            pending.committed = Some(remaining.head());
            pending.save(&*self.secrets)?;
        }
        let path = format!("/v1/rotations/{id}/commit");
        let answer: Call<CommitRotationResponse> = self.transport.ask(device, &path, &commit).await;
        match answer {
            Ok(_) => {}
            Err(failure)
                if failure.is(ErrorCode::DeviceSetMismatch)
                    || failure.is(ErrorCode::StaleVersion)
                    || failure.is(ErrorCode::NotFound) =>
            {
                return Ok(false);
            }
            Err(failure) => return Err(failure.error),
        }
        // Switch directly to the newly committed key without round-tripping `/v1/devices/me/key`.
        let new = Identity {
            key: rotation.new_key().clone(),
            device: daze_crypto::DeviceKeys::from_bytes(&device.expose_bytes()[..])?,
            sync_pin: remaining.head(),
        };
        self.change_key(&session.identity, &new, remaining, commit.roster.version)?;
        Ok(true)
    }

    /// The signed list as it is to be. `None` if the new recovery key isn't new: it was in
    /// force before and has been replaced since.
    fn sign_changes(&self, session: &Session, work: &Work) -> Result<Option<VerifiedRoster>> {
        let (device, now) = (&session.identity.device, self.runtime.now());
        let mut roster = session.roster.clone();
        if !work.leaving.is_empty() {
            roster = roster.without(device, &work.leaving, now)?;
        }
        let Some(key) = &work.recovery else {
            return Ok(Some(roster));
        };
        match roster.with_recovery(device, key.recipient(), now) {
            Err(daze_crypto::Error::InvalidRoster) => Ok(None),
            replaced => Ok(Some(replaced?)),
        }
    }

    async fn move_records(
        &self,
        session: &Session,
        rotation: &Rotation,
        id: RotationId,
    ) -> Result<u64> {
        let device = &session.identity.device;
        let generation = session.generation();
        let path = format!("/v1/rotations/{id}/records");
        let (mut since, mut moved) = (0, HashSet::new());
        loop {
            let from = format!("/v1/changes?since={since}&generation={generation}");
            let page: ChangesResponse = self.transport.get(device, &from).await?;
            let mut records = Vec::new();
            for record in &page.records {
                let resealed = rotation.record(
                    record_in(record.id),
                    record.version,
                    &record.sealed.0,
                    &mut self.runtime.rng(),
                );
                match resealed {
                    Ok(Some(new)) if moved.insert(record_out(new.id)) => {
                        records.push(EncryptedRecord {
                            id: record_out(new.id),
                            version: new.version,
                            sealed: daze_proto::Blob(new.sealed),
                        });
                    }
                    Ok(_) => {}
                    // Skip unreadable or mismatched-ID records so a compromised device cannot DoS its own removal.
                    Err(error) => {
                        log::error!("skipping invalid record during key rotation: {error}")
                    }
                }
            }
            for records in in_batches(records) {
                self.transport
                    .tell(device, "POST", &path, &StageRecordsRequest { records })
                    .await?;
            }
            if !page.more {
                return Ok(moved.len() as u64);
            }
            if page.cursor <= since {
                return Err(Error::UnexpectedAnswer);
            }
            since = page.cursor;
        }
    }

    async fn move_alerts(
        &self,
        session: &Session,
        rotation: &Rotation,
        id: RotationId,
    ) -> Result<u64> {
        let device = &session.identity.device;
        let path = format!("/v1/rotations/{id}/alerts");
        let sets: AlertSetsResponse = self.transport.get(device, "/v1/alert-sets").await?;
        let now = self.runtime.now();
        let mut staged = HashSet::new();
        let mut count = 0;
        for set in sets.sets {
            let mut read = None;
            for _ in 0..READ_ATTEMPTS {
                read = self.fetch_alerts(session, set.calendar_id, 0).await?;
                if read.is_some() {
                    break;
                }
            }
            let (revision, _, alerts, _) = read.ok_or(Error::Busy { retry_after: None })?;
            let mut moved: BTreeMap<daze_proto::AlertId, EncryptedAlert> = BTreeMap::new();
            let mut calendar_id = None;
            for alert in alerts.iter().filter(|alert| alert.expires_at > now) {
                let resealed = rotation.alert(
                    calendar_in(set.calendar_id),
                    alert_in(alert.id),
                    alert.version,
                    &alert.sealed.0,
                    |ids, event| {
                        let id = AlertIds::new(ids.clone()).id(&AlertedEvent::from(event));
                        id.map(alert_in)
                    },
                    &mut self.runtime.rng(),
                );
                let new = match resealed {
                    Ok(Some(new)) => new,
                    Ok(None) => continue,
                    // Drop alerts whose content does not match their calendar/alert ID to prevent cross-set pollution.
                    Err(error) => {
                        log::error!("skipping invalid alert during key rotation: {error}");
                        continue;
                    }
                };
                calendar_id = Some(calendar_out(new.calendar));
                moved.insert(
                    alert_out(new.alert),
                    EncryptedAlert {
                        id: alert_out(new.alert),
                        version: new.version,
                        send_at: alert.send_at,
                        expires_at: alert.expires_at,
                        sealed: daze_proto::Blob(new.sealed),
                    },
                );
            }
            let Some(calendar_id) = calendar_id else {
                continue;
            };
            // Deduplicate target calendar IDs so staging never fails commit validation.
            if !staged.insert(calendar_id) {
                log::error!("skipping duplicate alert set during key rotation");
                continue;
            }
            count += moved.len() as u64;
            let moved: Vec<EncryptedAlert> = moved.into_values().collect();
            for alerts in moved.chunks(MAX_ALERTS_PER_REQUEST) {
                let request = StageAlertsRequest {
                    sets: vec![StagedAlertSet {
                        calendar_id,
                        revision,
                        alerts: alerts.to_vec(),
                    }],
                };
                self.transport.tell(device, "POST", &path, &request).await?;
            }
        }
        Ok(count)
    }
}

fn may_have_happened<T>(answer: &Call<T>) -> bool {
    match answer {
        Ok(_) => true,
        Err(failure) => failure.uncertain,
    }
}
