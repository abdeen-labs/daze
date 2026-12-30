//! Device removal, account key rotation, and data re-encryption.
//!
//! 1. Call [`SyncClient::plan_removal`] to compute the removal impact. **Show the user
//!    every remaining device** and all warnings in [`Removal`].
//! 2. If [`Removal::recovery`] requires a new key, have the user record and confirm one via
//!    [`SyncClient::draft_recovery_key`].
//! 3. Execute via [`SyncClient::remove_devices`].
//!
//! # Crash recovery and interruptions
//!
//! Confirmation state (including any new recovery key) is persisted to Keychain first.
//! Until the server commits the rotation, only device lockouts have taken effect, so an
//! interrupted rotation safely restarts with a fresh account key (overwriting or abandoning
//! the uncommitted staging state). If the commit response itself was lost, the next server
//! call observes the new generation and fetches this device's wrapped key just like other
//! members. [`SyncClient::resume_removal`] drives completion and only returns
//! [`RemovalOutcome::ConfirmAgain`] if the remaining device set diverged from confirmation.
//!
//! # Key-rotation-only removal (empty target list)
//!
//! Passing an empty device list rotates both the account key and the recovery key—used after
//! [`SyncClient::remove_unlisted`] when an unlisted device may hold both keys. Completes once
//! both keys advance regardless of the server's `rotation_needed` flag.
//!
//! # When recovery key rotation is mandatory
//!
//! To avoid burdening the user unnecessarily, [`SyncClient::plan_removal`] mandates a new
//! recovery key strictly when evidence shows potential compromise:
//!
//! - an untrusted device replaced the recovery key;
//! - an unlisted device ever authenticated on the server (even if already removed), proving
//!   knowledge of the recovery key;
//! - a departing device (or one removed by a departing device) has an unconfirmed recovery-key
//!   lineage per `suspects.rs`;
//! - this operation is a roster repair;
//! - the target list is empty (explicit full key rotation).
//!
//! Removing any other device preserves the recovery key. Confirming a removal also confirms
//! every remaining device on this device.
//!
//! # Roster repair
//!
//! Because any member can overwrite the roster record with garbage to block its own removal,
//! planning against an untrusted server roster *repairs* from this device's last verified
//! roster. Changes made by other devices after that point are lost (surfaced via
//! [`Removal::is_repair`] and [`Removal::unlisted`]); peer devices validate repairs under
//! the rules in `daze_crypto::roster` and report any dropped devices.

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

/// Maximum retry attempts when an alert set changes while reading it during rotation.
const READ_ATTEMPTS: usize = 3;

/// Planned device removal awaiting user confirmation.
#[derive(Debug, Clone)]
pub struct Removal {
    asked: Vec<DeviceId>,
    /// True if overwriting an untrusted server roster. **Warn the user** that recently added
    /// devices may lose access (see [`Removal::unlisted`]) and that leaving the malicious
    /// device in the account allows repeat tampering.
    pub is_repair: bool,
    /// Unlisted server devices that will also be locked out. **Display to the user**; during
    /// a repair these may include legitimate recently added devices that must be re-paired.
    pub unlisted: Vec<UnlistedDevice>,
    /// **Display every device** (name, added timestamp, and `added_by`) because each receives
    /// the new account key. Re-plan if the user does not recognize any entry.
    pub remaining: Vec<RosterDevice>,
    /// Devices being removed: requested targets plus unconfirmed devices they admitted.
    pub leaving: Vec<RosterDevice>,
    /// Subset of `leaving` removed only because of an untrusted or previously removed
    /// introducer. Inform the user that legitimate devices here can be re-paired.
    pub in_doubt: Vec<RosterDevice>,
    /// Devices previously removed by a departing device. Inform the user that legitimate
    /// devices here can be re-paired.
    pub wrongly_removed: Vec<RosterDevice>,
    /// Populated only on unreviewed recovered devices: devices removed earlier by a device
    /// that is already gone or departing now. **Ask the user** whether any belong to them
    /// and should be re-paired (this can simply reflect normal device retirement).
    pub perhaps_wrongly_removed: Vec<RosterDevice>,
    pub recovery: RecoveryAdvice,
    /// Active recovery key's public login key at planning time.
    recovery_login: [u8; 32],
}

/// Recovery key guidance for a planned removal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryAdvice {
    /// Current recovery key remains valid. For stolen devices, still advise optional
    /// replacement because the thief had access to the recovery recipient metadata.
    Keep,
    /// Current key remains valid, but was replaced since the last review. **Ask the user to
    /// confirm**; if unrecognized, re-plan and remove the acting device too.
    AskAboutChange { by: Option<RosterDevice>, at: i64 },
    /// An untrusted device replaced the recovery key; a new recovery key is required.
    MustReplace {
        by: Option<RosterDevice>,
        at: i64,
        /// Reason the acting device is untrusted.
        reason: Untrusted,
    },
    /// A new recovery key is required because a departing/removed device has an unconfirmed
    /// recovery-key lineage, an unlisted device used the key, the roster is being repaired,
    /// or this is an explicit key-rotation-only removal.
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
    /// Account state changed before commit (e.g., a device joined or the recovery key changed)
    /// so the removal no longer matches what the user confirmed. Target devices may already
    /// be locked out; re-plan and confirm (if targets were already removed elsewhere but key
    /// rotation is still needed, plan with an empty list). Any confirmed new recovery key is
    /// retained across retries.
    ConfirmAgain,
}

impl SyncClient {
    /// Plans a device removal without mutating state. A device cannot remove itself (use
    /// [`SyncClient::leave`]). Passing an empty slice rotates keys; against an untrusted
    /// server roster, plans a repair. See the [module documentation](self).
    ///
    /// Fails with [`Error::RosterNotTrusted`] if this device has no trusted base roster
    /// to repair from (repair from another device or re-pair this one).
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

    /// Executes a planned removal. `confirmed` must match `removal.remaining` shown to the
    /// user. `new_recovery_key` is required when `removal.recovery.needs_new_key()` (unless
    /// retained from an earlier interrupted attempt) and rejected with
    /// [`Error::RecoveryKeyNotNeeded`] otherwise.
    ///
    /// After a temporary error or restart, resume via [`SyncClient::resume_removal`].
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
            // Reject unused key so the user does not rely on a key that was never installed.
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

    /// Resumes an interrupted removal, returning `Ok(None)` if none is pending. Call when
    /// [`crate::SyncReport::removal_unfinished`] is true.
    pub async fn resume_removal(&self) -> Result<Option<RemovalOutcome>> {
        let turn = self.turn.lock().await;
        if PendingRemoval::load(&*self.secrets)?.is_none() {
            return Ok(None);
        }
        self.carry_out(&turn).await.map(Some)
    }

    /// Cancels an unfinished removal. Any devices already locked out on the server remain so.
    pub async fn abandon_removal(&self) -> Result<()> {
        let turn = self.turn.lock().await;
        // Refresh first in case a prior commit succeeded and rotated the account key.
        self.refresh(&turn).await?;
        Ok(self.secrets.delete(REMOVAL_SECRET)?)
    }

    async fn carry_out(&self, turn: &Turn<'_>) -> Result<RemovalOutcome> {
        for _ in 0..ROUNDS {
            let mut session = self.refresh(turn).await?;
            // `catch_up` clears `REMOVAL_SECRET` if a prior commit already succeeded.
            let Some(mut pending) = PendingRemoval::load(&*self.secrets)? else {
                return Ok(RemovalOutcome::Done);
            };
            let on_server = self.server_devices(&mut session).await?;
            let refused = on_server.refused_roster;
            let unlisted = unlisted(&session, &on_server.devices);
            // Require re-confirmation if a repair became necessary after initial planning.
            if refused.is_some() && !pending.repair {
                return Ok(RemovalOutcome::ConfirmAgain);
            }
            // During a repair, newly appeared unlisted devices might be legitimate user devices.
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
            // Lock out every server device outside `pending.keep` (including unlisted devices)
            // before starting rotation so none can receive the new key.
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
                    // Best-effort abort so other devices unfreeze immediately instead of waiting for timeout.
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

    /// Re-plans a pending removal against current state; returns `None` if already satisfied.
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
        // Do not short-circuit if a user-written recovery key has not been installed yet,
        // if an unlisted exposure remains unresolved, or if a key-rotation-only removal has
        // not yet advanced past `pending.generation`.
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

    /// Plans a removal and upgrades it to require a new recovery key when suspect lineage,
    /// unlisted exposure, or an empty target list demands it.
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

    /// Runs staging and commit for a started rotation. Returns `false` if inputs changed
    /// concurrently or commit outcome is uncertain. `refused` is the untrusted roster version
    /// to overwrite during a repair.
    async fn rotate(
        &self,
        session: &mut Session,
        pending: &mut PendingRemoval,
        refused: Option<u64>,
        id: RotationId,
    ) -> Result<bool> {
        // Re-check server devices after freeze; catches any device that joined right before the freeze.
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
        // Record committed roster pin before sending so `catch_up` recognizes success if the response drops.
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
        // Switch directly to the newly committed key without round-tripping `/v1/devices/me/key`.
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

/// Returns true if `plan` still matches the devices and recovery key state the user confirmed.
fn is_confirmed(plan: &RemovalPlan, session: &Session, pending: &PendingRemoval) -> bool {
    let recovery = if plan.needs_new_recovery_key() {
        pending.recovery_key.is_some()
    } else {
        // Require re-confirmation if the recovery key changed after planning.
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
        // On unreviewed recovered devices, `reviewed_pin` sits at join time, hiding prior removals.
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
