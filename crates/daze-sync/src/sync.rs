//! Exchanging records, dismissals and snoozed alerts with the other devices.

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

/// Of encrypted bytes in one request. Base64 and the rest stay below the server's 8 MiB.
pub(crate) const MAX_BATCH_BYTES: usize = 4 * 1024 * 1024;

/// The app's side of a sync.
pub trait RecordSink: Send + Sync {
    /// Changes from other devices are waiting. Open a transaction on the app's database and
    /// call [`crate::records::receive`] in it. Called without any lock held, and more than once
    /// if other devices are busy too.
    fn receive(&self) -> Result<()>;
}

/// What a sync found out, for the app to act on.
#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    /// Remove these notifications.
    pub dismissed: Vec<DismissedAlert>,
    /// Calendars whose alerts another device has changed. If one of them is on this device, its
    /// alerts should be published from here too before long: the other device may have taken
    /// away some that it only doesn't know of. Compare with [`crate::AlertIds::calendar`].
    pub alert_sets_changed: Vec<CalendarId>,
    /// Other devices snoozed something or took it back: see [`crate::alerts::one_offs`].
    pub one_offs_changed: bool,
    /// The account key was replaced since the last sync, and all alerts have new IDs. Ask for
    /// [`SyncClient::alert_ids`] again, publish every calendar in
    /// [`crate::alerts::unpublished`], and see to the Google channels.
    pub key_changed: bool,
    /// Devices the user hasn't been shown yet, by name. Tell them.
    pub new_devices: Vec<String>,
    /// See [`crate::DeviceList::is_alarming`].
    pub roster_alarm: bool,
    /// See [`crate::DeviceList::dropped`]. They are in every report until the user was told.
    pub dropped_devices: Vec<String>,
    /// The server has devices that aren't in the signed list: see
    /// [`crate::DeviceList::unlisted`]. **Warn the user.**
    pub unlisted_devices: bool,
    /// A device that never was in the signed list knows the recovery key in force. **Tell the user**, and offer a removal of no device, or at least
    /// [`SyncClient::replace_recovery_key`].
    pub recovery_key_exposed: bool,
    /// A device that is out still has the account key. Offer to remove those that
    /// [`crate::DeviceInfo::has_left`]. If there are none, it was an unlisted one: offer a removal
    /// of no device.
    pub removal_needed: bool,
    /// A removal was begun here and isn't done. Call [`SyncClient::resume_removal`].
    pub removal_unfinished: bool,
    /// That removal writes over a device list that can't be trusted.
    pub repair_unfinished: bool,
    /// Something can only be read by a newer version of Daze.
    pub needs_update: bool,
    /// How many local changes are still not uploaded, because other devices kept changing the
    /// same records. The next sync goes on.
    pub waiting: usize,
    /// How many of those wait because the server has something in their place that no device of
    /// this account can have written. They are tried again with every sync, and never written over
    /// it. Everything else goes on.
    pub unreadable: usize,
    /// Why this sync didn't get through, for a reason that waiting won't change, such as the app
    /// failing to take over a record. **Act on the rest of the report all the same**: whatever is
    /// said about devices and keys was found out in spite of it.
    pub incomplete: Option<Error>,
}

/// How far this device has read the server's list of changes.
#[derive(Serialize, Deserialize, Clone, Copy)]
struct Cursor {
    generation: u32,
    since: u64,
    /// It began at the start, and records that don't turn up by the end are deleted.
    from_start: bool,
}

impl SyncClient {
    /// Brings this device and the server up to date with each other: first what was queued
    /// here, then what is new there, then the records changed here.
    ///
    /// Call it at launch, after local changes, on a [`PushNotice::Sync`], when the app comes to
    /// the front, and every few minutes while it runs: other devices' changes to records don't
    /// announce themselves. If it fails, nothing is lost, and the next one goes on. A failure that
    /// may come again each time is in [`SyncReport::incomplete`] instead, so that it can't hide
    /// what the user has to be warned of.
    pub async fn sync(&self, sink: &dyn RecordSink) -> Result<SyncReport> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        let mut report = SyncReport::default();
        let failure = match self.exchange(&mut session, sink, &mut report).await {
            Err(error) if error.is_temporary() => return Err(error),
            exchanged => exchanged.err(),
        };
        let server = match self.server_devices(&mut session).await {
            // The first failure is likely why.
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
            // Whichever call it was that noticed.
            report.key_changed = state.get(space::META, meta::KEY_CHANGED)?.is_some();
            state.delete(space::META, meta::KEY_CHANGED)?;
            // One from this run counts even if a good roster came after it.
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
            // The name can wait. The warning can't.
            Err(Error::RosterNotTrusted) => report.roster_alarm = true,
            Err(Error::DeviceListFull) => log::warn!("there is no room for this device's name"),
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
                // Before the cursor moves on, or an interruption would hide the change.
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
                        // By its ID, so that one that can't be opened isn't overlooked.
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
                        // Nobody can do anything with it, so it mustn't stop the rest.
                        Err(error) => log::error!("a record can't be read: {error}"),
                    }
                }
                if !page.more && cursor.from_start {
                    for (_, mut entry) in state.read_all::<Entry>(space::RECORDS)? {
                        entry.left_behind(generation);
                        entry.save(state)?;
                    }
                    cursor.from_start = false;
                }
                // As far as it goes: until the end is reached, reading begins again there.
                state.write(space::META, meta::CURSOR, &cursor)?;
                handled::take_dismissals(state, &page.dismissals, now)
            })?;
            report.dismissed.extend(dismissed);
            if let Some(record) = roster {
                match self.accept_roster(session, record) {
                    // The rest of the data is as good as before.
                    Err(Error::RosterNotTrusted) => report.roster_alarm = true,
                    done => done?,
                }
            }
            if !page.more {
                return Ok(());
            }
        }
    }

    /// Uploads the changes. One goes over what the server has only if this device has merged that
    /// into it, or if a device of the account wrote it and it makes no sense. A record that can't
    /// be authenticated is neither. Its change is set aside until the next sync, with the version
    /// it was based on, so the server can't pass an edit over by showing garbage in its place.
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
                // Too much would come back. Nothing was stored.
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

    /// The next changes to upload, oldest first. Their encrypted form is stored before it is
    /// sent, so that every attempt sends the same.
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
                    // Made and deleted before anyone else heard of it.
                    entry.drop_change();
                    entry.save(state)?;
                    continue;
                }
                let kind = RecordKind(entry.kind);
                let id = ids.record_id(kind, &entry.key);
                if entry.prepared(generation).is_none() {
                    let Some(version) = entry.version.checked_add(1) else {
                        log::error!("a record has no room for another version");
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
                        // Without something newer to merge with, this would go on forever.
                        if record.id != sent.id || record.version <= sent.base_version {
                            return Err(Error::UnexpectedAnswer);
                        }
                        let (id, sealed) = (record_in(record.id), &record.sealed.0);
                        if !record_key.is_authentic(id, record.version, sealed) {
                            log::error!("a record isn't from this account");
                            set_aside.insert(entry_id.clone());
                            continue;
                        }
                        match open_record(&session.identity.key, record) {
                            Ok(content) => {
                                entry.arrived(incoming(generation, record.version, content), &me);
                            }
                            Err(daze_crypto::Error::UnsupportedVersion(_)) => entry.needs_update(),
                            Err(error) => {
                                log::error!("a record makes no sense: {error}");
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

    /// Acts on what [`receive::read_push`] made of a push. A `Sync` still needs a
    /// [`SyncClient::sync`], and the calendars in question fetched from their source.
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
                // A device that isn't a member has nothing to dismiss, nor a list to keep.
                self.identity()?;
                self.state
                    .within(|state| handled::take_dismissals(state, dismissals, now))
                    .map(PushOutcome::Dismissed)
            }
            PushNotice::Sync { .. } => Ok(PushOutcome::Sync),
        }
    }

    /// Which of these calendars, given by their stable keys, a [`PushNotice::Sync`] is about.
    /// All of them, if it names one that isn't among them: it may be new, or have its ID from
    /// before a rotation.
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

/// What came of [`SyncClient::handle_push`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// Noted as delivered.
    Alert {
        alert: ReceivedAlert,
        /// This device had shown or dismissed it before.
        already_handled: bool,
    },
    /// Remove these notifications.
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

/// Records in parts that fit into requests.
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
