//! Record, dismissal, and snoozed-alert synchronization.

use daze_crypto::{ONE_OFF_CALENDAR_KEY, RecordContent, RecordKind};
use daze_proto::{
    Blob, CalendarId, ChangesResponse, EncryptedRecord, ErrorCode, MAX_RECORDS_PER_REQUEST,
    PutRecord, PutRecordResult, PutRecordsRequest, PutRecordsResponse,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use crate::alerts::AlertSet;
use crate::client::{ROUNDS, Session};
use crate::convert::{open_record, record_in, record_out};
use crate::custody::{AlertKeys, Identity, PendingRemoval};
use crate::devices::unlisted;
use crate::handled::{self, DismissedAlert};
use crate::receive::{self, PushNotice, ReceivedAlert};
use crate::records::{Entry, Incoming, writer_name};
use crate::state::{meta, space};
use crate::transport::Call;
use crate::{Error, Result, SyncClient};

/// Max raw encrypted payload bytes per batch request (keeps Base64 + JSON below server's 8 MiB limit).
pub(crate) const MAX_BATCH_BYTES: usize = 4 * 1024 * 1024;

/// Host callback invoked to apply incoming remote records.
pub trait RecordSink: Send + Sync {
    /// Open a host database transaction and call [`crate::records::receive`]. Invoked with
    /// no internal locks held; may fire multiple times per sync round under contention.
    fn receive(&self) -> Result<()>;
}

/// Summary of state changes and warnings discovered during a sync round.
#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    /// Remote alert dismissals whose local notifications should be withdrawn.
    pub dismissed: Vec<DismissedAlert>,
    /// Opaque calendar IDs whose server alert sets changed remotely (compare via
    /// [`crate::AlertIds::calendar`]); re-publish any matching local calendar soon.
    pub alert_sets_changed: Vec<CalendarId>,
    /// True if remote snoozed alerts changed; see [`crate::alerts::one_offs`].
    pub one_offs_changed: bool,
    /// True if the account key rotated since the last sync; refresh [`SyncClient::alert_ids`],
    /// re-publish calendars in [`crate::alerts::unpublished`], and re-check Google channels.
    pub key_changed: bool,
    /// Names of unreviewed devices to surface to the user.
    pub new_devices: Vec<String>,
    /// See [`crate::DeviceList::is_alarming`].
    pub roster_alarm: bool,
    /// See [`crate::DeviceList::dropped`]; repeated until reviewed.
    pub dropped_devices: Vec<String>,
    /// True if the server reports devices absent from the signed roster (see
    /// [`crate::DeviceList::unlisted`]). **Warn the user.**
    pub unlisted_devices: bool,
    /// True if an unlisted device used the active recovery key. **Warn the user** and offer
    /// a key-rotation-only removal (or at minimum [`SyncClient::replace_recovery_key`]).
    pub recovery_key_exposed: bool,
    /// True if a removed/departed device still holds the account key; offer removal of devices
    /// with [`crate::DeviceInfo::has_left`], or a key-rotation-only removal if none are listed.
    pub removal_needed: bool,
    /// True if a locally started removal is pending; call [`SyncClient::resume_removal`].
    pub removal_unfinished: bool,
    /// True if that pending removal is a roster repair.
    pub repair_unfinished: bool,
    /// True if a record requires a newer version of Daze.
    pub needs_update: bool,
    /// Number of local record changes still queued after hitting conflict retry limits.
    pub waiting: usize,
    /// Number of local changes deferred because the server holds an unauthenticated record
    /// in their slot (retried on future syncs, never blindly overwritten).
    pub unreadable: usize,
    /// Non-transient error encountered during exchange (e.g., host sink failure). **Still act
    /// on all other fields of the report**, as device and security checks already ran.
    pub incomplete: Option<Error>,
}

/// Server change-feed pagination cursor.
#[derive(Serialize, Deserialize, Clone, Copy)]
struct Cursor {
    generation: u32,
    since: u64,
    /// True while performing a full scan from `since = 0` (allows tombstoning absent records).
    from_start: bool,
}

impl SyncClient {
    /// Runs a full sync round: drains queued mutations, pulls remote changes, and pushes
    /// local record edits.
    ///
    /// Invoke on launch, after local edits, on [`PushNotice::Sync`], on app foreground, and
    /// periodically while active. Non-transient exchange errors are returned via
    /// [`SyncReport::incomplete`] so security warnings are never masked.
    pub async fn sync(&self, sink: &dyn RecordSink) -> Result<SyncReport> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        let mut report = SyncReport::default();
        let failure = match self.exchange(&mut session, sink, &mut report).await {
            Err(error) if error.is_temporary() => return Err(error),
            exchanged => exchanged.err(),
        };
        let server = match self.server_devices(&mut session).await {
            // Surface the root exchange failure if fetching devices also fails.
            Err(error) => return Err(failure.unwrap_or(error)),
            Ok(server) => server,
        };
        report.incomplete = failure;
        report.roster_alarm |= server.refused_roster.is_some();
        report.unlisted_devices = !unlisted(&session, &server.devices).is_empty();
        report.recovery_key_exposed = self.recovery_key_exposed(&session)?;

        let now = self.runtime.now();
        AlertKeys::forget_former(&*self.secrets, &session.identity.key, now)?;
        self.state.within(|state| {
            handled::forget_old(state, now)?;
            report.waiting = state.list(space::OUTBOX)?.len();
            // Consume key-change flag regardless of which earlier call triggered `catch_up`.
            report.key_changed = state.get(space::META, meta::KEY_CHANGED)?.is_some();
            state.delete(space::META, meta::KEY_CHANGED)?;
            // Preserve any roster alarm triggered earlier in this round even if a valid roster followed.
            report.roster_alarm |= state
                .read::<bool>(space::META, meta::ROSTER_ALARM)?
                .unwrap_or_default();
            Ok(())
        })?;
        let known = self.known_devices()?;
        report.dropped_devices = known.dropped;
        report.new_devices = known
            .devices
            .into_iter()
            .filter(|device| device.is_new)
            .map(|device| device.name)
            .collect();
        let pending = PendingRemoval::load(&*self.secrets)?;
        report.removal_unfinished = pending.is_some();
        report.repair_unfinished = pending.is_some_and(|pending| pending.repair);
        report.removal_needed = server.rotation_needed && !report.removal_unfinished;
        Ok(report)
    }

    async fn exchange(
        &self,
        session: &mut Session,
        sink: &dyn RecordSink,
        report: &mut SyncReport,
    ) -> Result<()> {
        self.work_off_queue(session).await?;
        self.pull(session, report).await?;
        self.push(session, sink, report).await?;
        match self.apply_name(session).await {
            // Do not let name publishing obscure roster alarms or fail the round when full.
            Err(Error::RosterNotTrusted) => report.roster_alarm = true,
            Err(Error::DeviceListFull) => {
                log::warn!("device list full; skipping device name update")
            }
            done => done?,
        }
        Ok(())
    }

    async fn pull(&self, session: &mut Session, report: &mut SyncReport) -> Result<()> {
        let generation = session.generation();
        let me = writer_name(session.me());
        let roster_id = session.roster_id();
        let one_offs = session.ids().calendar(ONE_OFF_CALENDAR_KEY);
        let stored: Option<Cursor> = self
            .state
            .within(|state| state.read(space::META, meta::CURSOR))?;
        let mut cursor = stored
            .filter(|cursor| cursor.generation == generation)
            .unwrap_or(Cursor {
                generation,
                since: 0,
                from_start: true,
            });
        loop {
            let path = format!("/v1/changes?since={}&generation={generation}", cursor.since);
            let page: ChangesResponse = self.transport.get(&session.identity.device, &path).await?;
            if page.more && page.cursor <= cursor.since {
                return Err(Error::UnexpectedAnswer);
            }
            cursor.since = page.cursor;
            if page
                .alert_sets
                .iter()
                .any(|set| set.calendar_id == one_offs)
            {
                // Fetch before advancing cursor so crashes cannot miss snooze changes.
                report.one_offs_changed |= self.fetch_one_offs(session).await?;
            }
            let copies = self
                .state
                .within(|state| state.read_all::<AlertSet>(space::ALERT_SETS))?;
            let own: HashMap<CalendarId, u64> = copies
                .into_iter()
                .filter(|(_, set)| set.generation == generation)
                .map(|(key, set)| (session.ids().calendar(&key), set.revision))
                .collect();
            for set in &page.alert_sets {
                let is_news = own
                    .get(&set.calendar_id)
                    .is_none_or(|copy| *copy < set.revision);
                if is_news && set.calendar_id != one_offs {
                    report.alert_sets_changed.push(set.calendar_id);
                }
            }
            let mut roster = None;
            let now = self.runtime.now();
            let dismissed = self.state.within(|state| {
                for record in &page.records {
                    if record.id == roster_id {
                        // Match by ID before decrypting so an unreadable roster still triggers verification/alarm.
                        roster = Some(record);
                        continue;
                    }
                    match open_record(&session.identity.key, record) {
                        Ok(content) => {
                            let mut entry = Entry::load(state, content.kind, &content.key)?;
                            entry.arrived(incoming(generation, record.version, content), &me);
                            report.needs_update |= entry.is_newer();
                            entry.save(state)?;
                        }
                        // Skip unreadable records so the remaining records still sync.
                        Err(error) => {
                            // Only believe the format is newer if an account member wrote it.
                            report.needs_update |=
                                matches!(error, daze_crypto::Error::UnsupportedVersion(_))
                                    && session.identity.key.record_key().is_authentic(
                                        record_in(record.id),
                                        record.version,
                                        &record.sealed.0,
                                    );
                            log::error!("failed to decrypt or parse record: {error}");
                        }
                    }
                }
                if !page.more && cursor.from_start {
                    for (_, mut entry) in state.read_all::<Entry>(space::RECORDS)? {
                        entry.left_behind(generation);
                        entry.save(state)?;
                    }
                    cursor.from_start = false;
                }
                // Checkpoint pagination progress after each page.
                state.write(space::META, meta::CURSOR, &cursor)?;
                handled::take_dismissals(state, &page.dismissals, now)
            })?;
            report.dismissed.extend(dismissed);
            if let Some(record) = roster {
                match self.accept_roster(session, record) {
                    // Surface alarm without aborting remaining data sync.
                    Err(Error::RosterNotTrusted) => report.roster_alarm = true,
                    done => done?,
                }
            }
            if !page.more {
                return Ok(());
            }
        }
    }

    /// Uploads queued local record edits. Only overwrites remote state after merging it (or
    /// when an authenticated member wrote a malformed record); unauthenticated server payloads
    /// are set aside without overwriting so a malicious server cannot trick clients into
    /// discarding concurrent peer edits.
    async fn push(
        &self,
        session: &mut Session,
        sink: &dyn RecordSink,
        report: &mut SyncReport,
    ) -> Result<()> {
        let mut set_aside = HashSet::new();
        let mut most = MAX_RECORDS_PER_REQUEST;
        let mut conflicts = 0;
        while conflicts < ROUNDS {
            let waiting = self
                .state
                .within(|state| Ok(!state.list(space::INBOX)?.is_empty()))?;
            if waiting {
                sink.receive()?;
            }
            let batch = self.prepare_batch(session, most, &set_aside)?;
            if batch.is_empty() {
                break;
            }
            let request = PutRecordsRequest {
                generation: session.generation(),
                records: batch.iter().map(|(_, record)| record.clone()).collect(),
            };
            let answer: Call<PutRecordsResponse> = self
                .transport
                .ask(&session.identity.device, "/v1/records", &request)
                .await;
            let results = match answer {
                // Halve batch size when request/response exceeds server limits.
                Err(failure) if failure.is(ErrorCode::TooLarge) && batch.len() > 1 => {
                    most = batch.len() / 2;
                    continue;
                }
                answer => answer?.results,
            };
            if results.len() != batch.len() {
                return Err(Error::UnexpectedAnswer);
            }
            let stale = |result: &PutRecordResult| matches!(result, PutRecordResult::Stale { .. });
            conflicts += usize::from(results.iter().any(stale));
            self.note_results(session, &batch, results, &mut set_aside)?;
            report.unreadable = set_aside.len();
        }
        Ok(())
    }

    /// Prepares the next batch of outbound edits in FIFO order, persisting sealed bytes
    /// before transmission for retry idempotency.
    fn prepare_batch(
        &self,
        session: &Session,
        most: usize,
        set_aside: &HashSet<String>,
    ) -> Result<Vec<(String, PutRecord)>> {
        let generation = session.generation();
        let me = writer_name(session.me());
        let members: Vec<String> = session
            .roster
            .devices()
            .iter()
            .map(|device| writer_name(device.keys.id()))
            .collect();
        let key = &session.identity.key;
        let (ids, record_key) = (key.id_key(), key.record_key());
        let now = self.runtime.now();
        let mut rng = self.runtime.rng();
        self.state.within(|state| {
            let mut changes = state.read_all::<u64>(space::OUTBOX)?;
            changes.sort_by_key(|(_, number)| *number);
            let mut batch = Vec::new();
            let mut bytes = 0;
            for (entry_id, _) in changes {
                if set_aside.contains(&entry_id) {
                    continue;
                }
                let Some(mut entry) = state.read::<Entry>(space::RECORDS, &entry_id)? else {
                    state.delete(space::OUTBOX, &entry_id)?;
                    continue;
                };
                if !entry.can_be_sent() {
                    continue;
                }
                if entry.is_nothing() {
                    // Created and deleted locally before ever being uploaded.
                    entry.drop_change();
                    entry.save(state)?;
                    continue;
                }
                let kind = RecordKind(entry.kind);
                let id = ids.record_id(kind, &entry.key);
                if entry.prepared(generation).is_none() {
                    let Some(version) = entry.version.checked_add(1) else {
                        log::error!("record version overflow; skipping upload");
                        continue;
                    };
                    let write = state.next_number(now)?;
                    let (body, writes) = entry.content(&me, write, &members)?;
                    let content = RecordContent {
                        kind,
                        key: entry.key.clone(),
                        body,
                    };
                    let sealed = record_key.seal(id, version, &content, &mut rng)?;
                    entry.begin(write, writes, generation, Blob(sealed));
                    entry.save(state)?;
                }
                let Some((base_version, sealed)) = entry.prepared(generation) else {
                    continue;
                };
                if !batch.is_empty() && bytes + sealed.0.len() > MAX_BATCH_BYTES {
                    break;
                }
                bytes += sealed.0.len();
                let record = PutRecord {
                    id: record_out(id),
                    base_version,
                    sealed: sealed.clone(),
                };
                batch.push((entry_id, record));
                if batch.len() >= most {
                    break;
                }
            }
            Ok(batch)
        })
    }

    fn note_results(
        &self,
        session: &Session,
        batch: &[(String, PutRecord)],
        results: Vec<PutRecordResult>,
        set_aside: &mut HashSet<String>,
    ) -> Result<()> {
        let generation = session.generation();
        let me = writer_name(session.me());
        let record_key = session.identity.key.record_key();
        self.state.within(|state| {
            for ((entry_id, sent), result) in batch.iter().zip(&results) {
                let mut entry: Entry = state
                    .read(space::RECORDS, entry_id)?
                    .ok_or(Error::Damaged)?;
                match result {
                    PutRecordResult::Stored { version } => {
                        if sent.base_version.checked_add(1) != Some(*version) {
                            return Err(Error::UnexpectedAnswer);
                        }
                        entry.stored();
                    }
                    PutRecordResult::Stale { current: None } => entry.missing(),
                    PutRecordResult::Stale {
                        current: Some(record),
                    } => {
                        // Require strictly newer version for the same record ID to guarantee progress.
                        if record.id != sent.id || record.version <= sent.base_version {
                            return Err(Error::UnexpectedAnswer);
                        }
                        let (id, sealed) = (record_in(record.id), &record.sealed.0);
                        if !record_key.is_authentic(id, record.version, sealed) {
                            log::error!("rejected unauthenticated record from server");
                            set_aside.insert(entry_id.clone());
                            continue;
                        }
                        match open_record(&session.identity.key, record) {
                            Ok(content) => {
                                entry.arrived(incoming(generation, record.version, content), &me);
                            }
                            Err(daze_crypto::Error::UnsupportedVersion(_)) => entry.needs_update(),
                            Err(error) => {
                                log::error!("ignoring malformed authenticated record: {error}");
                                entry.senseless(record.version);
                            }
                        }
                    }
                }
                entry.save(state)?;
            }
            Ok(())
        })
    }

    /// Processes a parsed [`PushNotice`]. On [`PushOutcome::Sync`], callers should run
    /// [`SyncClient::sync`] and refresh any affected external calendars.
    pub async fn handle_push(&self, notice: &PushNotice) -> Result<PushOutcome> {
        let now = self.runtime.now();
        match notice {
            PushNotice::Alert(alert) => {
                let keys = AlertKeys::load(&*self.secrets)?;
                let received = receive::open(&keys.ok_or(Error::NotSetUp)?, alert, now)?;
                let handled = self.state.within(|state| {
                    let handled = handled::get(state, received.id, received.send_at)?;
                    let event = received.content.event.as_ref();
                    handled::delivered(state, received.id, received.send_at, event, now)?;
                    Ok(handled)
                })?;
                Ok(PushOutcome::Alert {
                    already_handled: handled.is_some(),
                    alert: received,
                })
            }
            PushNotice::Dismissed(dismissals) => {
                // Require active membership before mutating handled state.
                self.identity()?;
                self.state
                    .within(|state| handled::take_dismissals(state, dismissals, now))
                    .map(PushOutcome::Dismissed)
            }
            PushNotice::Sync { .. } => Ok(PushOutcome::Sync),
        }
    }

    /// Maps opaque calendar IDs in a [`PushNotice::Sync`] back to matching stable keys.
    /// Falls back to returning all `calendars` if any ID is unrecognized (e.g., new calendar
    /// or pre-rotation ID).
    pub fn calendars_in(&self, notice: &PushNotice, calendars: &[String]) -> Result<Vec<String>> {
        let PushNotice::Sync {
            calendars: named,
            google,
        } = notice
        else {
            return Ok(Vec::new());
        };
        let ids = Identity::load(&*self.secrets)?
            .ok_or(Error::NotSetUp)?
            .key
            .id_key();
        let ids = crate::AlertIds::new(ids);
        let known: Vec<String> = calendars
            .iter()
            .filter(|key| named.contains(&ids.calendar(key)))
            .cloned()
            .collect();
        if known.len() < named.len() || named.is_empty() && *google {
            return Ok(calendars.to_vec());
        }
        Ok(known)
    }
}

/// Outcome of [`SyncClient::handle_push`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// Alert decrypted and marked delivered.
    Alert {
        alert: ReceivedAlert,
        /// True if already delivered or dismissed on this device.
        already_handled: bool,
    },
    /// Withdraw matching notifications.
    Dismissed(Vec<DismissedAlert>),
    Sync,
}

fn incoming(generation: u32, version: u64, content: RecordContent) -> Incoming {
    Incoming {
        generation,
        version,
        body: content.body,
    }
}

/// Splits records into request-sized batches bounded by count and byte size.
pub(crate) fn in_batches(records: Vec<EncryptedRecord>) -> Vec<Vec<EncryptedRecord>> {
    let mut batches: Vec<Vec<EncryptedRecord>> = Vec::new();
    let mut bytes = 0;
    for record in records {
        let size = record.sealed.0.len();
        match batches.last_mut() {
            Some(batch)
                if batch.len() < MAX_RECORDS_PER_REQUEST && bytes + size <= MAX_BATCH_BYTES =>
            {
                bytes += size;
                batch.push(record);
            }
            _ => {
                bytes = size;
                batches.push(vec![record]);
            }
        }
    }
    batches
}
