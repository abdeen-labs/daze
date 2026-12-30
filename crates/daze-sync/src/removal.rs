//! Removing a device: a new account key for the others, and everything encrypted again.
//!
//! 1. [`SyncClient::plan_removal`] says what would remain. **Show the user every remaining
//!    device** and whatever else [`Removal`] has to say.
//! 2. If [`Removal::recovery`] is [`RecoveryAdvice::MustReplace`], have the user write down a
//!    new recovery key ([`SyncClient::draft_recovery_key`]).
//! 3. [`SyncClient::remove_devices`] does the rest.
//!
//! # Interruptions
//!
//! What the user agreed to is stored first, with the new recovery key. Until the server commits,
//! nothing has changed except that the removed devices are locked out, and an interrupted
//! removal starts over, with another new account key: the half-finished one on the server is
//! replaced or forgotten. If only the answer to the commit was lost, the server has this
//! device's own encrypted copy of the new key, and the next call of any kind fetches it, just as
//! the other devices do. Either way [`SyncClient::resume_removal`] finishes the job, and asks
//! the user again only if the devices that would remain aren't the ones they agreed to.
//!
//! # Removing nobody
//!
//! An empty list of devices replaces only the account key and the recovery key, always both. It
//! is for after [`SyncClient::remove_unlisted`]: a device that got in with the recovery key and
//! never signed itself into the list has both. It is done once there is a new account key and
//! the new recovery key is in force, whatever the server says about the need for it.
//!
//! # When the recovery key has to go too
//!
//! Whoever knows it gets back in. But writing down a new one is a burden on the user, so
//! [`SyncClient::plan_removal`] demands it only on evidence, never because something can't be
//! explained:
//!
//! - an untrusted device replaced the key;
//! - a device was on the server that never was in the signed list, even if it is gone by now. It
//!   got in with the recovery key;
//! - who goes, or was thrown out by one that goes, may have come in with a recovery key, and the
//!   user hasn't confirmed on this device that it is theirs. `suspects.rs` states the rule;
//! - it is a repair;
//! - no device is to be removed: the user is asking for new keys.
//!
//! Removing any other device keeps the key, no matter which devices do it and in what order.
//! Agreeing to a removal confirms every device that stays.
//!
//! # A device list that can't be trusted
//!
//! Any device in the account can write garbage over the list, and could so prevent its own
//! removal. A removal then *repairs* the list: it goes on from the last one this device
//! verified. Whatever other devices changed since is lost, which [`Removal::is_repair`] and
//! [`Removal::unlisted`] are there to tell the user. Other devices accept that only within the
//! limits that [`daze_crypto::roster`] describes, and say which devices were dropped.

use std::collections::{BTreeMap, HashSet};

use daze_crypto::{AddedBy, Confirmed, DeviceId, RemovalPlan, RosterDevice, Rotation, Untrusted};
use daze_proto::{
    AlertSetsResponse, Bytes, ChangesResponse, CommitRotationRequest, CommitRotationResponse,
    DeviceKey, EncryptedAlert, EncryptedRecord, ErrorCode, MAX_ALERTS_PER_REQUEST, RotationId,
    StageAlertsRequest, StageRecordsRequest, StagedAlertSet, StartRotationRequest,
    StartRotationResponse,
};

use crate::account::ConfirmedRecoveryKey;
use crate::client::{Confirmation, ROUNDS, Session, Turn};
use crate::content::{AlertIds, AlertedEvent};
use crate::convert::{
    alert_in, alert_out, calendar_in, calendar_out, device_in, device_out, fixed, record_in,
    record_out,
};
use crate::custody::{PendingRemoval, REMOVAL_SECRET};
use crate::devices::{ServerDevices, UnlistedDevice, unlisted};
use crate::suspects::Suspects;
use crate::sync::in_batches;
use crate::transport::Call;
use crate::{Error, Result, SyncClient};

/// How often a set of alerts is read again if it changes on the way.
const READ_ATTEMPTS: usize = 3;

/// What removing devices would do. The user has to see and confirm it.
#[derive(Debug, Clone)]
pub struct Removal {
    asked: Vec<DeviceId>,
    /// The device list on the server can't be trusted, and this writes over it. **Tell the
    /// user**, and that devices added recently may be lost by it: see [`Removal::unlisted`]. If
    /// it leaves the culprit in the account, it can happen again.
    pub is_repair: bool,
    /// Devices that only the server lists. They are locked out too. **Show them.** In a repair
    /// they may be the user's own, and have to be paired again then.
    pub unlisted: Vec<UnlistedDevice>,
    /// **Show all of these**, by name, with when and by whom each was added. Every one gets the
    /// new account key. If the user doesn't recognize one, plan again and remove it too.
    pub remaining: Vec<RosterDevice>,
    /// The devices that go: those asked for, and any they brought in since the user last looked.
    pub leaving: Vec<RosterDevice>,
    /// Those of `leaving` that go only because a device that had itself been removed, perhaps
    /// wrongly, had brought them in. If they are the user's
    /// own, they can be paired again; say so.
    pub in_doubt: Vec<RosterDevice>,
    /// Devices that one of those leaving had thrown out. If they are the user's own, they can be
    /// paired again; say so.
    pub wrongly_removed: Vec<RosterDevice>,
    /// Only on a device that came in with the recovery key and whose user hasn't reviewed the
    /// devices: those that were ever thrown out by a device that isn't in the account anymore
    /// or is leaving now. **Ask the user** if they are theirs and should be paired again. That
    /// other device may simply have been retired later, so there needn't be anything wrong.
    pub perhaps_wrongly_removed: Vec<RosterDevice>,
    pub recovery: RecoveryAdvice,
    /// The recovery key in force, by its public login key.
    recovery_login: [u8; 32],
}

/// What the removal means for the recovery key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryAdvice {
    /// It stays as it is. If the device was stolen, advise a new one all the same: the thief can
    /// have learned what is needed to forge a backup copy.
    Keep,
    /// It stays, but it was replaced since the user last looked. **Ask if that was them.** If
    /// not, plan again and remove that device too.
    AskAboutChange { by: Option<RosterDevice>, at: i64 },
    /// A device that isn't trusted had replaced it, so whoever has that device knows the present
    /// one. The removal needs a new one.
    MustReplace {
        by: Option<RosterDevice>,
        at: i64,
        /// Why that device isn't trusted.
        reason: Untrusted,
    },
    /// The removal needs a new one, because a device that is out or going may know the present one:
    /// it came in through a recovery key, or was let in by one that did, and the user hasn't
    /// confirmed that it is theirs, or it never was in the list. Or the list can't be read, or no
    /// device is to be removed, only the keys replaced.
    MustReplaceAnyway,
}

impl RecoveryAdvice {
    pub fn needs_new_key(&self) -> bool {
        matches!(self, Self::MustReplace { .. } | Self::MustReplaceAnyway)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalOutcome {
    Done,
    /// It isn't what the user agreed to anymore: a device was added meanwhile, or the recovery
    /// key was replaced. The devices to be removed may already be locked out. Plan again and
    /// show the user the new [`Removal`]. If the devices to be removed aren't in the list
    /// anymore, another device removed them, but the recovery key still has to be replaced: plan
    /// a removal of no device. A new recovery key that the user wrote down is remembered, and
    /// used if one is still needed.
    ConfirmAgain,
}

impl SyncClient {
    /// Works out what removing these devices leaves. This device can't remove itself; see
    /// [`SyncClient::leave`]. With no devices, only the keys are replaced. If the device list
    /// can't be trusted, this repairs it. See the [module documentation](self).
    ///
    /// [`Error::RosterNotTrusted`] means that this device can't even do that: another one has to,
    /// or this one has to be paired again.
    pub async fn plan_removal(&self, devices: &[DeviceId]) -> Result<Removal> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        let server = self.server_devices(&mut session).await?;
        let unlisted = unlisted(&session, &server.devices);
        let is_repair = server.refused_roster.is_some();
        let plan = self.plan_with_keys(&session, devices, is_repair)?;
        let suspects = self.state.within(|state| Suspects::new(&session, state))?;
        describe(devices, &plan, &session, &suspects, unlisted, is_repair)
    }

    /// Removes the devices in `removal`. `confirmed` are the IDs of the devices that the user was
    /// shown and agreed to keep. `new_recovery_key` is needed if the removal says so, unless an
    /// earlier attempt already had one. If it doesn't say so, passing one fails with
    /// [`Error::RecoveryKeyNotNeeded`], and nothing is done.
    ///
    /// After a temporary error, or a restart, [`SyncClient::resume_removal`] goes on.
    pub async fn remove_devices(
        &self,
        removal: &Removal,
        confirmed: &[DeviceId],
        new_recovery_key: Option<&ConfirmedRecoveryKey>,
    ) -> Result<RemovalOutcome> {
        let turn = self.turn.lock().await;
        let generation = self.identity()?.key.generation();
        let must_replace = removal.recovery.needs_new_key();
        let earlier = PendingRemoval::load(&*self.secrets)?;
        let recovery_key = match new_recovery_key {
            _ if !must_replace => None,
            Some(key) => Some(key.0.to_text()),
            None => earlier
                .as_ref()
                .and_then(|pending| pending.recovery_key.clone()),
        };
        if must_replace && recovery_key.is_none() {
            return Err(Error::NewRecoveryKeyNeeded);
        }
        if !must_replace && new_recovery_key.is_some() {
            // It would be ignored, and the user would trust in a key that opens nothing.
            return Err(Error::RecoveryKeyNotNeeded);
        }
        let remaining: HashSet<DeviceId> = ids(&removal.remaining);
        if confirmed.iter().copied().collect::<HashSet<_>>() != remaining {
            return Ok(RemovalOutcome::ConfirmAgain);
        }
        PendingRemoval {
            remove: removal.asked.clone(),
            keep: confirmed.to_vec(),
            recovery_shown: removal.recovery_login,
            recovery_key,
            committed: earlier.and_then(|pending| pending.committed),
            repair: removal.is_repair,
            unlisted: removal.unlisted.iter().map(|device| device.id).collect(),
            generation,
        }
        .save(&*self.secrets)?;
        self.carry_out(&turn).await
    }

    /// Goes on with a removal that was interrupted. `None` if there is none. Call it when
    /// [`crate::SyncReport::removal_unfinished`] says so.
    pub async fn resume_removal(&self) -> Result<Option<RemovalOutcome>> {
        let turn = self.turn.lock().await;
        if PendingRemoval::load(&*self.secrets)?.is_none() {
            return Ok(None);
        }
        self.carry_out(&turn).await.map(Some)
    }

    /// Gives up on a removal that isn't done. Devices that are locked out stay so.
    pub async fn abandon_removal(&self) -> Result<()> {
        let turn = self.turn.lock().await;
        // It may have gone through after all, and then the new key must be fetched first.
        self.refresh(&turn).await?;
        Ok(self.secrets.delete(REMOVAL_SECRET)?)
    }

    async fn carry_out(&self, turn: &Turn<'_>) -> Result<RemovalOutcome> {
        for _ in 0..ROUNDS {
            let mut session = self.refresh(turn).await?;
            // If an earlier commit went through, getting the new key has cleared this away.
            let Some(mut pending) = PendingRemoval::load(&*self.secrets)? else {
                return Ok(RemovalOutcome::Done);
            };
            let on_server = self.server_devices(&mut session).await?;
            let refused = on_server.refused_roster;
            let unlisted = unlisted(&session, &on_server.devices);
            // A repair costs more than the user agreed to.
            if refused.is_some() && !pending.repair {
                return Ok(RemovalOutcome::ConfirmAgain);
            }
            // In a repair it may be the user's own.
            let is_shown = |device: &UnlistedDevice| pending.unlisted.contains(&device.id);
            if refused.is_some() && !unlisted.iter().all(is_shown) {
                return Ok(RemovalOutcome::ConfirmAgain);
            }
            let Some(plan) = self.plan_pending(&session, &pending, &on_server)? else {
                self.secrets.delete(REMOVAL_SECRET)?;
                return Ok(RemovalOutcome::Done);
            };
            if !is_confirmed(&plan, &session, &pending) {
                return Ok(RemovalOutcome::ConfirmAgain);
            }
            // Whatever the server lists beyond the devices to keep goes, also what isn't in the
            // roster at all. It must never be given a key.
            for device in &on_server.devices {
                if !pending.keep.contains(&device_in(device.id)) {
                    let path = format!("/v1/devices/{}", device.id);
                    self.transport
                        .delete_if_there(&session.identity.device, &path)
                        .await?;
                }
            }
            let start = StartRotationRequest {
                generation: session.generation(),
            };
            let started: StartRotationResponse = self
                .transport
                .ask(&session.identity.device, "/v1/rotations", &start)
                .await?;
            let id = started.rotation_id;
            let done = self.rotate(&mut session, &mut pending, refused, id).await;
            match done {
                Ok(true) => return Ok(RemovalOutcome::Done),
                Ok(false) => {}
                Err(error) => {
                    // Lets the others write again at once instead of in ten minutes. If this
                    // doesn't arrive, that is what happens.
                    if !matches!(error, Error::Offline) {
                        self.abandon(&session, id).await;
                    }
                    return Err(error);
                }
            }
            self.abandon(&session, id).await;
        }
        Err(Error::Busy { retry_after: None })
    }

    /// The plan for what the user agreed to, as things are now. `None` if nothing is left to do.
    fn plan_pending(
        &self,
        session: &Session,
        pending: &PendingRemoval,
        on_server: &ServerDevices,
    ) -> Result<Option<RemovalPlan>> {
        let still_there: Vec<DeviceId> = pending
            .remove
            .iter()
            .copied()
            .filter(|id| session.roster.find(*id).is_some())
            .collect();
        // Another device may have done it. But a new recovery key that the user has written down
        // has to come into force, whatever else has changed: they rely on it. Once it has, there
        // is no pending removal.
        // Nor is it done if whoever is out can come back with the present one, or if it was all
        // about the account key and that is still the same. The server isn't asked about that.
        let old_key = pending.remove.is_empty() && session.generation() <= pending.generation;
        if still_there.is_empty()
            && !old_key
            && pending.recovery_key.is_none()
            && !self.recovery_key_exposed(session)?
        {
            return Ok(None);
        }
        let plan =
            self.plan_with_keys(session, &still_there, on_server.refused_roster.is_some())?;
        Ok(Some(if pending.recovery_key.is_some() {
            plan.requiring_new_recovery_key()
        } else {
            plan
        }))
    }

    /// The plan, with a new recovery key if someone who is out or going may know the present one
    /// and isn't known to be the user, or if nobody was asked to go. The plan by itself doesn't
    /// know the former: see [`crate::suspects`].
    fn plan_with_keys(
        &self,
        session: &Session,
        remove: &[DeviceId],
        is_repair: bool,
    ) -> Result<RemovalPlan> {
        let suspects = self.state.within(|state| Suspects::new(session, state))?;
        let plan = plan(session, &suspects, remove, is_repair)?;
        let is_known =
            suspects.may_know_recovery_key(&plan) || self.recovery_key_exposed(session)?;
        Ok(if is_known || remove.is_empty() {
            plan.requiring_new_recovery_key()
        } else {
            plan
        })
    }

    async fn abandon(&self, session: &Session, id: RotationId) {
        let path = format!("/v1/rotations/{id}");
        let _ = self.transport.delete(&session.identity.device, &path).await;
    }

    /// Everything between the start of a rotation and its commit. `false` if something changed
    /// that it is based on, or if it isn't known whether it went through. `refused` is the
    /// version of the roster to repair, if it needs that.
    async fn rotate(
        &self,
        session: &mut Session,
        pending: &mut PendingRemoval,
        refused: Option<u64>,
        id: RotationId,
    ) -> Result<bool> {
        // Nobody can come in anymore, except that a device finishes a recovery. One that came in
        // just before has to be seen now: if another device deletes it, the commit goes through.
        let head = session.roster.head();
        let on_server = self.server_devices(session).await?;
        if on_server.refused_roster != refused || session.roster.head() != head {
            return Ok(false);
        }
        let Some(plan) = self.plan_pending(session, pending, &on_server)? else {
            return Ok(false);
        };
        if !is_confirmed(&plan, session, pending) {
            return Ok(false);
        }
        let device = &session.identity.device;
        let now = self.runtime.now();
        let mut rng = self.runtime.rng();
        let roster = match plan.confirm(&pending.keep, device, now)? {
            Confirmed::Ready(roster) => roster,
            Confirmed::NeedsRecoveryKey(incomplete) => {
                let key = pending
                    .recovery_key
                    .as_ref()
                    .ok_or(Error::NewRecoveryKeyNeeded)?;
                let key = daze_crypto::RecoveryKey::from_text(key)?;
                incomplete.with_recovery_key(&key, device, now)?
            }
        };
        let rotation = Rotation::start(&session.identity.key, roster, &mut rng)?;
        let record_count = self.move_records(session, &rotation, id).await?;
        let alert_count = self.move_alerts(session, &rotation, id).await?;

        let version = refused.unwrap_or(session.roster_version);
        if version == u64::MAX {
            return Err(Error::UnexpectedAnswer);
        }
        let roster = rotation.roster(version, &mut rng)?;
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
        // From here on the answer may be lost. This is how the roster is recognized then.
        pending.committed = Some(remaining.head());
        pending.save(&*self.secrets)?;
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
        // As the other devices do it, except that nobody has to be asked for the key.
        let new = crate::custody::Identity {
            key: rotation.new_key().clone(),
            device: daze_crypto::DeviceKeys::from_bytes(&device.expose_bytes()[..])?,
            sync_pin: remaining.head(),
            reviewed_pin: remaining.head(),
            never_reviewed: false,
        };
        let confirmed = Confirmation {
            pin: remaining.head(),
            devices: pending.keep.clone(),
        };
        self.change_key(
            &session.identity,
            &new,
            remaining,
            commit.roster.version,
            Some(confirmed),
        )?;
        Ok(true)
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
                    // Unreadable, or under an ID that isn't its own. If that could stop a
                    // removal, a stolen device would only have to write garbage to stay.
                    Err(error) => log::error!("a record is left out of a rotation: {error}"),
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
                    // A removed device can have stored anything anywhere. Only an alert that is
                    // where its content belongs goes on. So sets can't run into each other,
                    // and no alert can take another's place.
                    Err(error) => {
                        log::error!("an alert is left out of a rotation: {error}");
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
            // Two sets under one ID would make every commit fail.
            if !staged.insert(calendar_id) {
                log::error!("a second set for a calendar is left out of a rotation");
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

fn ids(devices: &[RosterDevice]) -> HashSet<DeviceId> {
    devices.iter().map(|device| device.keys.id()).collect()
}

fn plan(
    session: &Session,
    suspects: &Suspects,
    remove: &[DeviceId],
    is_repair: bool,
) -> Result<RemovalPlan> {
    let roster = &session.roster;
    let remove = [remove, &suspects.brought_in_by(remove)].concat();
    let reviewed = &session.identity.reviewed_pin;
    Ok(if is_repair {
        roster.plan_repair(session.me(), &remove, reviewed)?
    } else {
        roster.plan_removal(session.me(), &remove, reviewed)?
    })
}

fn thrown_out(plan: &RemovalPlan) -> Vec<RosterDevice> {
    let wrongly = plan.wrongly_removed().iter();
    wrongly.map(|it| it.device.clone()).collect()
}

/// Whether the plan is the one that the user saw.
fn is_confirmed(plan: &RemovalPlan, session: &Session, pending: &PendingRemoval) -> bool {
    let recovery = if plan.needs_new_recovery_key() {
        pending.recovery_key.is_some()
    } else {
        // One that somebody has set since is still to be asked about.
        *session.roster.recovery().login_key() == pending.recovery_shown
    };
    recovery && ids(plan.remaining()) == pending.keep.iter().copied().collect()
}

fn describe(
    asked: &[DeviceId],
    plan: &RemovalPlan,
    session: &Session,
    suspects: &Suspects,
    unlisted: Vec<UnlistedDevice>,
    is_repair: bool,
) -> Result<Removal> {
    let find = |id| {
        let roster = &session.roster;
        roster.find(id).or_else(|| roster.find_removed(id)).cloned()
    };
    let changes = plan.recovery_changes();
    let untrusted = changes
        .iter()
        .find_map(|change| Some((change, change.untrusted?)));
    let unconfirmed = suspects.key_changes();
    let recovery = match (untrusted, unconfirmed.last()) {
        (Some((change, reason)), _) if plan.needs_new_recovery_key() => {
            RecoveryAdvice::MustReplace {
                by: find(change.changed_by),
                at: change.changed_at,
                reason,
            }
        }
        _ if plan.needs_new_recovery_key() => RecoveryAdvice::MustReplaceAnyway,
        (_, Some(change)) => RecoveryAdvice::AskAboutChange {
            by: find(change.by),
            at: change.at,
        },
        _ => RecoveryAdvice::Keep,
    };
    let roster = &session.roster;
    let me = roster.find(session.me());
    let is_recovered = me.is_some_and(|me| me.added_by == AddedBy::RecoveryKey);
    let perhaps_wrongly_removed = if session.identity.never_reviewed && is_recovered {
        // The reviewed entry is where this device's knowledge begins, which hides all before it.
        let remove = [asked, &suspects.brought_in_by(asked)].concat();
        let all = roster.plan_removal(session.me(), &remove, &roster.origin())?;
        thrown_out(&all)
    } else {
        Vec::new()
    };
    Ok(Removal {
        asked: asked.to_vec(),
        is_repair,
        unlisted,
        remaining: plan.remaining().to_vec(),
        leaving: plan.removed().to_vec(),
        in_doubt: plan.in_doubt().to_vec(),
        wrongly_removed: thrown_out(plan),
        perhaps_wrongly_removed,
        recovery,
        recovery_login: *session.roster.recovery().login_key(),
    })
}
