//! Account key rotation for device removal and compromised recovery key replacement.
//!
//! Rotation is triggered in three cases: [`SyncClient::remove_device`],
//! [`SyncClient::replace_recovery_key`] while the current recovery key is exposed or a rotation
//! is pending, and a device signing itself out (which [`SyncClient::sync`] completes
//! automatically without user interaction).
//!
//! Rotation runs in retry rounds, recomputing the required actions on each round: every device
//! in the signed roster remains except those selected by the user and those already absent from
//! the server. Any other device reported by the server is revoked first. The server then freezes
//! account writes while this device re-encrypts all records and alerts and commits the new key
//! atomically. If the device set or roster changes concurrently, the next round retries.
//!
//! # Crash and network recovery
//!
//! The pending removal request (including any replacement recovery key) is persisted in Keychain
//! before contacting the server. Until commit succeeds, only server-side device revocations have
//! taken effect, so the next sync safely restarts rotation with a fresh key. If only the commit
//! response is lost, the next request observes the incremented generation and fetches the
//! rotated key like any other device.
//!
//! # When a new recovery key is required
//!
//! - A device being removed knows the current recovery key because it joined with it or set it
//!   (see [`daze_crypto::VerifiedRoster::recovery_key_known_to`]).
//! - An unlisted device has used the current recovery key (see [`crate::devices`]).
//!
//! Without replacing the recovery key, either device could rejoin. A voluntary sign-out does not
//! require replacing the recovery key.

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

/// Rotation actions computed from the current server device set and signed roster.
pub(crate) struct Work {
    /// Devices to remove from the signed roster.
    leaving: Vec<DeviceId>,
    /// Devices to revoke on the server before starting rotation.
    lock_out: Vec<DeviceId>,
    /// Replacement recovery key to activate on commit.
    recovery: Option<RecoveryKey>,
    /// True when rotation requires a new recovery key that has not been provided.
    lacks_recovery_key: bool,
}

impl SyncClient {
    /// Returns whether removing `device` requires supplying a new recovery key.
    pub async fn removal_needs_recovery_key(&self, device: DeviceId) -> Result<bool> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        self.server_devices(&mut session).await?;
        self.needs_recovery_key(&session, device)
    }

    fn needs_recovery_key(&self, session: &Session, device: DeviceId) -> Result<bool> {
        let unfinished = PendingRemoval::load(&*self.secrets)?;
        if unfinished.is_some_and(|it| it.recovery_key.is_some()) {
            // A replacement recovery key is already queued for activation.
            return Ok(false);
        }
        Ok(session.roster.recovery_key_known_to(device) || self.recovery_key_exposed(session)?)
    }

    /// Removes another device from the account and rotates the account key.
    ///
    /// Fails with [`Error::NewRecoveryKeyNeeded`] if a new recovery key is required and none was
    /// supplied (including if exposure is discovered during this call); retry with a draft key.
    /// Any supplied recovery key is always activated once accepted, since the user has already
    /// recorded it.
    ///
    /// On a [temporary](Error::is_temporary) error before server revocation, no state changes.
    /// Once the server has revoked the device, this method succeeds even if the connection drops,
    /// and key rotation finishes on the next [`SyncClient::sync`].
    pub async fn remove_device(
        &self,
        device: DeviceId,
        new_recovery_key: Option<&RecoveryKeyDraft>,
    ) -> Result<()> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        if device == session.me() {
            // Self-removal must use `sign_out`.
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

    /// Persists and executes `wanted`. If the operation fails before the server observes any
    /// mutation, restores the previous `unfinished` state.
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
                log::info!("account key rotation deferred to next sync: {error}");
                Ok(())
            }
            done => done,
        }
    }

    /// Returns true if a removed or signed-out device still holds the current account key.
    pub(crate) fn is_key_change_due(&self, session: &Session, server: &ServerDevices) -> bool {
        let is_gone = |id| id != session.me() && server.find(id).is_none();
        let mut members = session.roster.devices().iter();
        server.rotation_needed || members.any(|device| is_gone(device.keys.id()))
    }

    /// Computes pending rotation work, returning `None` (and clearing any pending removal) if no
    /// rotation is needed.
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
                // Unlisted devices may still be completing recovery; only revoke them when
                // replacing the recovery key or if they were previously in the roster.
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

    /// Runs account key rotation retry rounds, setting `is_told` once any server mutation may
    /// have occurred.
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
            // Also detects whether a commit with a lost response actually succeeded.
            session = self.refresh(turn).await?;
            server = self.server_devices(&mut session).await?;
        }
        Err(Error::Busy { retry_after: None })
    }

    async fn abandon(&self, session: &Session, id: RotationId) {
        let path = format!("/v1/rotations/{id}");
        let _ = self.transport.delete(&session.identity.device, &path).await;
    }

    /// Aborts the pending removal when a new recovery key is required. Any already-revoked
    /// devices remain revoked, and recovery key exposure remains recorded until replaced.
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

    /// Stages re-encrypted data and commits an open rotation. Returns `false` if concurrent
    /// state changes require another retry round.
    async fn rotate(&self, session: &mut Session, id: RotationId) -> Result<bool> {
        // Account writes are now frozen, but a device may have joined immediately beforehand.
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
            // Persist before sending so success is recognized even if the response is lost.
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

    /// Constructs the updated signed roster. Returns `None` if the supplied recovery key was
    /// already used and replaced earlier in the roster history.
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
