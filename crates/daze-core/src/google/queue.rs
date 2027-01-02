//! In-memory Google outbox queue and edit planning.
//!
//! Edits for the same event (or series and its overrides) share an `event_key` and flush in
//! strict order. Edits for different events are independent. Consecutive unsent edits to the
//! same event are coalesced into a single request.

use std::collections::{BTreeMap, HashMap};

use jiff::Timestamp;
use serde_json::{Value, json};

use super::edit::{self, Chain, Change, Edit, Entry, Field, Op};
use super::event::{self, Palette, Reader, merge};
use super::{GoogleProvider, SYNC_TOKEN};
use crate::error::{DraftField, Error, Result};
use crate::model::{
    AccountId, Attendee, Calendar, CalendarId, Changes, Event, EventId, EventStatus, Mirror,
    OccurrenceKey, OverrideOf, RsvpStatus, SourceKind,
};
use crate::moving::Company;
use crate::provider::stored::{plan_delete, plan_save};
use crate::provider::{Located, SaveRequest, SaveTarget, WriteContext};
use crate::recur::EditScope;
use crate::store::{Batch, EditState, MirrorNote, NewEdit, OutboxId, QueuedEdit};

/// Marks an entry that isn't stored yet. Stored ones count from 1.
const NEW: OutboxId = OutboxId(0);

/// All unsent edits, with the changes made to them so far.
pub(super) struct Queue {
    pub entries: Vec<Entry>,
    pub calendars: HashMap<CalendarId, Calendar>,
    palette: Palette,
    before: HashMap<i64, QueuedEdit>,
    pub batch: Batch,
}

impl Queue {
    pub fn load(google: &GoogleProvider) -> Result<Self> {
        let mut calendars = google.store.calendars()?;
        calendars.retain(|calendar| calendar.source == SourceKind::Google);
        let ids: Vec<CalendarId> = calendars.iter().map(|one| one.id.clone()).collect();
        let rows = google.store.queued_edits(&ids)?;
        let mut batch = Batch::default();
        let mut entries = Vec::new();
        for row in rows.iter().cloned() {
            let id = row.id;
            match Entry::read(row) {
                Some(entry) => entries.push(entry),
                None => {
                    log::warn!("unsent edit {} is damaged and was dropped", id.0);
                    batch.complete.push(id);
                }
            }
        }
        Ok(Self {
            entries,
            calendars: calendars
                .into_iter()
                .map(|calendar| (calendar.id.clone(), calendar))
                .collect(),
            palette: google.palette()?,
            before: rows.into_iter().map(|row| (row.id.0, row)).collect(),
            batch,
        })
    }

    pub fn calendar(&self, id: &CalendarId) -> Result<&Calendar> {
        self.calendars
            .get(id)
            .ok_or_else(|| Error::NotFound(format!("calendar {id}")))
    }

    pub fn reader(&self, id: &CalendarId) -> Result<Reader<'_>> {
        Ok(Reader {
            calendar: self.calendar(id)?,
            palette: &self.palette,
        })
    }

    /// Writes everything that changed since the queue was loaded, all or nothing.
    pub fn commit(mut self, google: &GoogleProvider) -> Result<()> {
        let mut kept = Vec::new();
        for entry in &self.entries {
            if entry.row.id == NEW {
                self.batch.enqueue.push(NewEdit {
                    calendar_id: entry.row.calendar_id.clone(),
                    event_key: entry.row.event_key.clone(),
                    payload: edit::payload(&entry.edit)?,
                });
                continue;
            }
            let row = entry.written()?;
            kept.push(row.id.0);
            if self.before.get(&row.id.0) != Some(&row) {
                self.batch.update.push(row);
            }
        }
        let gone = self.before.keys().filter(|id| !kept.contains(id));
        self.batch.complete.extend(gone.map(|id| OutboxId(*id)));
        google.store.commit(&self.batch).map(|_| ())
    }

    pub fn upsert(&mut self, row: Event) {
        let changes = self.changes(&row.calendar_id.clone());
        changes.delete.retain(|id| *id != row.id);
        changes.upsert.retain(|one| one.id != row.id);
        changes.upsert.push(row);
    }

    pub fn delete(&mut self, calendar: &CalendarId, id: EventId) {
        let changes = self.changes(calendar);
        changes.upsert.retain(|one| one.id != id);
        if !changes.delete.contains(&id) {
            changes.delete.push(id);
        }
    }

    fn changes(&mut self, calendar: &CalendarId) -> &mut Changes {
        let at = self
            .batch
            .changes
            .iter()
            .position(|(id, _)| id == calendar)
            .unwrap_or_else(|| {
                let changes = (calendar.clone(), Changes::default());
                self.batch.changes.push(changes);
                self.batch.changes.len() - 1
            });
        &mut self.batch.changes[at].1
    }

    /// The key of the edits an event's next one has to wait for.
    fn key(&self, calendar: &CalendarId, series: &str) -> String {
        self.entries
            .iter()
            .rev()
            .find(|entry| {
                entry.edit.series_id() == series
                    && !entry.edit.is_calendar()
                    && self.touches(entry, calendar)
            })
            .map_or_else(
                || format!("{calendar}/{series}"),
                |entry| entry.row.event_key.clone(),
            )
    }

    /// Whether the entry's event is in this calendar, before or after it is sent.
    fn touches(&self, entry: &Entry, calendar: &CalendarId) -> bool {
        entry.row.calendar_id == *calendar
            || matches!(&entry.edit.op, Op::Move { from } if from == calendar)
    }

    /// The key of an event's unsent edits, if it has any.
    pub fn key_of(&self, calendar: &CalendarId, google_id: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|entry| entry.edit.google_id == google_id && self.touches(entry, calendar))
            .map(|entry| entry.row.event_key.clone())
    }

    /// Takes an event's edits out. Put them back with [`Queue::put_chain`].
    pub fn take_chain(&mut self, key: &str, google_id: &str) -> Chain {
        let (taken, rest) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|one| one.row.event_key == key && one.edit.google_id == google_id);
        self.entries = rest;
        Chain { entries: taken }
    }

    pub fn put_chain(&mut self, chain: Chain) {
        self.entries.extend(chain.entries);
        // New ones have no number yet and come last, in the order they were made.
        self.entries.sort_by_key(|entry| match entry.row.id {
            NEW => i64::MAX,
            id => id.0,
        });
    }

    /// Where the series will be once every edit under this key is sent.
    pub fn home(&self, key: &str, series: &str, otherwise: &CalendarId) -> CalendarId {
        self.entries
            .iter()
            .rev()
            .filter(|entry| entry.row.event_key == key && entry.edit.series_id() == series)
            .find(|entry| matches!(entry.edit.op, Op::Move { .. }))
            .map_or_else(|| otherwise.clone(), |entry| entry.row.calendar_id.clone())
    }

    fn add(&mut self, calendar: &CalendarId, key: &str, mut edit: Edit) {
        let same =
            |entry: &Entry| entry.row.event_key == key && entry.edit.google_id == edit.google_id;
        let last_of_key = self
            .entries
            .iter()
            .rposition(|entry| entry.row.event_key == key);
        let last = self.entries.iter().rposition(same);
        if let (Op::Patch { changes, .. }, Some(at)) = (&edit.op, last) {
            let timely = !changes.contains_key(&Field::Time) || last_of_key == Some(at);
            let earlier = &mut self.entries[at];
            let can = matches!(earlier.edit.op, Op::Insert { .. } | Op::Patch { .. });
            if can && timely && earlier.is_unsent() && earlier.row.calendar_id == *calendar {
                edit::absorb(&mut earlier.edit.op, changes.clone());
                earlier.edit.title.clone_from(&edit.title);
                earlier.edit.notify |= edit.notify;
                if earlier.row.state == EditState::Failed {
                    // The user may just have corrected what was wrong with it.
                    earlier.retry();
                }
                let empty = matches!(&earlier.edit.op, Op::Patch { changes, gone: None } if changes.is_empty());
                if empty {
                    let server = self.entries.remove(at).edit.server;
                    let next = self.entries.iter_mut().find(|entry| {
                        entry.row.event_key == key && entry.edit.google_id == edit.google_id
                    });
                    if let Some(next) = next {
                        next.edit.server = server;
                    }
                }
                return;
            }
        }
        if last.is_some() {
            edit.server = None;
        }
        self.entries.push(Entry {
            row: QueuedEdit {
                id: NEW,
                calendar_id: calendar.clone(),
                event_key: key.to_string(),
                payload: Value::Null,
                attempts: 0,
                last_error: None,
                state: EditState::Queued,
                retry_at: None,
            },
            edit,
        });
    }

    /// Drops what an event's deletion makes pointless. Returns whether Google can know the
    /// event, and what it last said about it.
    fn forget(&mut self, key: &str, google_id: &str) -> (bool, Option<Value>) {
        let mut known = true;
        let mut server = None;
        self.entries.retain(|entry| {
            let own = entry.row.event_key == key
                && (entry.edit.google_id == google_id
                    || entry.edit.series.as_deref() == Some(google_id));
            if !own {
                return true;
            }
            if entry.edit.google_id == google_id && entry.edit.server.is_some() {
                server.clone_from(&entry.edit.server);
            }
            let drop = entry.is_unsent() && !matches!(entry.edit.op, Op::Move { .. });
            if drop && matches!(entry.edit.op, Op::Insert { .. }) && entry.edit.series.is_none() {
                known = false;
            }
            !drop
        });
        (known, server)
    }

    /// Stores an event as it will be once its unsent edits are sent, or removes it.
    /// `calendar` is where it is if nothing in the queue moves it.
    pub fn write_row(
        &mut self,
        google: &GoogleProvider,
        calendar: &CalendarId,
        resource: Option<&Value>,
        google_id: &str,
    ) -> Result<Option<Event>> {
        let id = EventId::for_provider(calendar, google_id);
        let gone = |resource: &&Value| {
            event::is_cancelled(resource) && event::series_of(resource).is_none()
        };
        let Some(resource) = resource.filter(|resource| !gone(resource)) else {
            self.delete(calendar, id);
            if crate::mirroring::mark_in(google_id).is_some() {
                let spent = MirrorNote::Spent(calendar.clone(), google_id.to_string());
                self.batch.mirrored.push(spent);
            }
            return Ok(None);
        };
        let previous = google.store.event(&id)?;
        let row = self.reader(calendar)?.event(resource, previous.as_ref());
        let Some(row) = row else {
            log::warn!("an event in calendar {calendar} was left out: no usable time");
            return Ok(None);
        };
        self.upsert(row.clone());
        Ok(Some(row))
    }
}

impl Entry {
    pub fn retry(&mut self) {
        self.row.state = EditState::Queued;
        self.row.attempts = 0;
        self.row.last_error = None;
        self.row.retry_at = None;
    }
}

fn raw(event: &Event) -> Option<Value> {
    serde_json::from_str(event.raw.as_deref()?).ok()
}

/// Synthesizes Google's representation of an unmodified occurrence from its parent series.
fn plain_occurrence(series: &Value, google_id: &str, key: &OccurrenceKey, at: &Event) -> Value {
    let mut resource = series.clone();
    let time = super::event::write::time(&json!({}), &at.time, at);
    merge(
        &mut resource,
        &json!({
            "id": google_id,
            "recurringEventId": series["id"],
            "originalStartTime": event::write_key(key),
            "recurrence": null,
            // An occurrence has a version of its own, which Daze hasn't seen.
            "etag": null,
            "start": time["start"],
            "end": time["end"],
        }),
    );
    resource
}

/// The time a series gives an occurrence.
fn occurrence_of(series: &Event, key: &OccurrenceKey, zone: &jiff::tz::TimeZone) -> Result<Event> {
    let mut at = series.clone();
    at.time = crate::recur::occurrence_time(series, &[], key, zone)?;
    at.recurrence = None;
    Ok(at)
}

/// Turns rows that an edit changes into rows with Google's IDs, and into requests.
pub(super) struct Writer<'a> {
    pub queue: Queue,
    calendar: Calendar,
    zone: &'a jiff::tz::TimeZone,
    notify: bool,
    /// Stored rows the edit started from.
    before: Vec<Event>,
    /// Final rows of series, by the ID the plan gave them.
    series: HashMap<EventId, Event>,
    ids: HashMap<EventId, EventId>,
    /// Google attachment metadata from the stored rows.
    files: Vec<Value>,
    key: Option<String>,
    /// Marker of the mirrored copy currently being written, if any.
    mirror: Option<Mirror>,
}

impl<'a> Writer<'a> {
    pub fn new(
        google: &GoogleProvider,
        calendar: &Calendar,
        context: &WriteContext<'a>,
        located: Option<&Located>,
    ) -> Result<Self> {
        let mut before = Vec::new();
        if let Some(located) = located {
            before.extend(located.series.clone());
            before.extend(located.overrides.iter().cloned());
            if !before.iter().any(|row| row.id == located.event.id) {
                before.push(located.event.clone());
            }
        }
        Ok(Self {
            queue: Queue::load(google)?,
            calendar: calendar.clone(),
            zone: context.device_zone,
            notify: context.notify_guests,
            series: before
                .iter()
                .filter(|row| !row.is_override())
                .map(|row| (row.id.clone(), row.clone()))
                .collect(),
            files: before
                .iter()
                .filter_map(raw)
                .flat_map(|resource| {
                    event::attachments_of(&resource)
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .collect(),
            before,
            ids: HashMap::new(),
            key: None,
            mirror: None,
        })
    }

    /// Resets writer state for the next mirrored copy, given its previously stored `before` row.
    pub fn next_copy(&mut self, mirror: Option<Mirror>, before: Option<Event>) {
        self.mirror = mirror;
        self.key = None;
        self.series.clear();
        self.ids.clear();
        self.before = before.into_iter().collect();
    }

    pub fn write_copy(&mut self, copy: Event) -> Result<()> {
        self.write(Changes {
            upsert: vec![copy],
            delete: Vec::new(),
        })
    }

    /// Deletes a copy and returns its Google event ID if it existed on Google (marking the ID spent).
    pub fn remove_copy(&mut self, copy: &Event) -> Option<String> {
        let google_id = copy.remote_id.clone().unwrap_or_default();
        let calendar = self.calendar.id.clone();
        let is_known = self.delete_event(copy, &google_id);
        self.queue.delete(&calendar, copy.id.clone());
        is_known.then(|| {
            let spent = MirrorNote::Spent(calendar, google_id.clone());
            self.queue.batch.mirrored.push(spent);
            google_id
        })
    }

    fn key(&mut self, series: &str) -> String {
        let (queue, calendar) = (&self.queue, &self.calendar.id);
        self.key
            .get_or_insert_with(|| queue.key(calendar, series))
            .clone()
    }

    fn patch(
        &mut self,
        google_id: &str,
        series: Option<&str>,
        resource: &Value,
        etag: Option<String>,
        changes: BTreeMap<Field, Change>,
        title: &str,
    ) {
        if changes.is_empty() {
            return;
        }
        let key = self.key(series.unwrap_or(google_id));
        self.queue.add(
            &self.calendar.id.clone(),
            &key,
            Edit {
                google_id: google_id.to_string(),
                series: series.map(str::to_string),
                op: Op::Patch {
                    changes,
                    gone: None,
                },
                etag,
                server: Some(resource.clone()),
                notify: self.notify,
                title: title.to_string(),
                mirror: self.mirror.clone(),
            },
        );
    }

    /// Converts an edited Google resource back into a stored [`Event`], preserving local fields.
    fn finish(&self, resource: &Value, wanted: &Event, etag: Option<String>) -> Result<Event> {
        let row = self
            .queue
            .reader(&self.calendar.id)?
            .event(resource, None)
            .ok_or_else(|| {
                Error::InvalidData("event has no usable start or end time".to_string())
            })?;
        Ok(Event {
            alerts: wanted.alerts.clone(),
            sequence: wanted.sequence,
            created_at: wanted.created_at,
            updated_at: wanted.updated_at,
            etag,
            ..row
        })
    }

    pub fn write(&mut self, mut changes: Changes) -> Result<()> {
        // A new series has to be complete before the old one is cut short: if Google refuses
        // it, nothing is lost. Occurrences come after the series they belong to.
        let is_known = |id: &EventId| self.before.iter().any(|row| row.id == *id);
        changes.upsert.sort_by_key(|row| match &row.override_of {
            None if !is_known(&row.id) => 0,
            Some(of) if !is_known(&of.series_id) => 1,
            None => 2,
            Some(_) => 3,
        });
        let mut shifted = false;
        for row in &changes.upsert {
            match &row.override_of {
                None => shifted |= self.write_event(row)?,
                Some(of) => self.write_occurrence(row, of)?,
            }
        }
        for id in &changes.delete {
            let Some(old) = self.before.iter().find(|row| row.id == *id).cloned() else {
                continue;
            };
            let google_id = old.remote_id.clone().unwrap_or_default();
            match &old.override_of {
                None => {
                    self.delete_event(&old, &google_id);
                }
                Some(of) => self.reset_occurrence(&old, of, &google_id, shifted)?,
            }
            self.queue.delete(&self.calendar.id.clone(), id.clone());
        }
        Ok(())
    }

    /// Returns whether an existing event's time or rule changed.
    fn write_event(&mut self, row: &Event) -> Result<bool> {
        let old = self.before.iter().find(|old| old.id == row.id).cloned();
        let (resource, etag, shifted) = match &old {
            Some(old) => {
                let google_id = old.remote_id.clone().unwrap_or_default();
                let server = raw(old).unwrap_or_else(|| json!({ "id": google_id }));
                let reader = self.queue.reader(&self.calendar.id)?;
                let changes = edit::changes(&reader, &server, old, row, &self.files)?;
                let shifted = changes.contains_key(&Field::Time);
                let mut op = Op::Insert {
                    body: server.clone(),
                };
                edit::absorb(&mut op, changes.clone());
                let Op::Insert { body } = op else {
                    return Ok(false);
                };
                self.patch(
                    &google_id,
                    None,
                    &server,
                    old.etag.clone(),
                    changes,
                    &row.title,
                );
                (body, old.etag.clone(), shifted)
            }
            None => {
                // Copies use deterministic IDs so every device generates the same Google event ID.
                let chosen = row.remote_id.clone().filter(|_| self.mirror.is_some());
                let google_id = chosen.unwrap_or_else(event::new_event_id);
                let reader = self.queue.reader(&self.calendar.id)?;
                let body =
                    edit::new_resource(&reader, &google_id, row, raw(row).as_ref(), &self.files)?;
                let key = self.key(&google_id);
                self.queue.add(
                    &self.calendar.id.clone(),
                    &key,
                    Edit {
                        google_id,
                        series: None,
                        op: Op::Insert { body: body.clone() },
                        etag: None,
                        server: None,
                        notify: self.notify,
                        title: row.title.clone(),
                        mirror: self.mirror.clone(),
                    },
                );
                (body, None, false)
            }
        };
        let done = self.finish(&resource, row, etag)?;
        self.ids.insert(row.id.clone(), done.id.clone());
        self.series.insert(row.id.clone(), done.clone());
        self.queue.upsert(done);
        Ok(shifted)
    }

    fn write_occurrence(&mut self, row: &Event, of: &OverrideOf) -> Result<()> {
        let series = self
            .series
            .get(&of.series_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("event {}", of.series_id)))?;
        let series_id = series.remote_id.clone().unwrap_or_default();
        let old = self.before.iter().find(|old| old.id == row.id).cloned();
        // Google may have named it differently than Daze would.
        let same = old
            .as_ref()
            .filter(|old| old.override_of.as_ref() == Some(of) && old.remote_id.is_some());
        let google_id = match same {
            Some(old) => old.remote_id.clone().unwrap_or_default(),
            None => event::instance_id(&series_id, &of.key),
        };
        let reader = self.queue.reader(&self.calendar.id)?;
        let (server, base) = match same {
            Some(old) => (raw(old), old.clone()),
            None => {
                let at = occurrence_of(&series, &of.key, self.zone)?;
                let series = raw(&series).unwrap_or_default();
                let server = plain_occurrence(&series, &google_id, &of.key, &at);
                let base = reader.event(&server, None).unwrap_or(at);
                (Some(server), base)
            }
        };
        let server = server.unwrap_or_else(|| json!({ "id": google_id }));
        let mut wanted = row.clone();
        if same.is_none() && wanted.alerts == crate::model::EventAlerts::Inherit {
            // "Inherit" on an occurrence means what its series has.
            wanted.alerts = base.alerts.clone();
        }
        let changes = edit::changes(&reader, &server, &base, &wanted, &self.files)?;
        let mut op = Op::Insert {
            body: server.clone(),
        };
        edit::absorb(&mut op, changes.clone());
        let Op::Insert { body } = op else {
            return Ok(());
        };
        let etag = same.and_then(|old| old.etag.clone());
        self.patch(
            &google_id,
            Some(&series_id),
            &server,
            etag.clone(),
            changes,
            &row.title,
        );
        let done = self.finish(&body, row, etag)?;
        if let Some(old) = old.filter(|old| old.id != done.id) {
            let key = self.key(&series_id);
            if let Some(google_id) = &old.remote_id {
                self.queue.forget(&key, google_id);
            }
            self.queue.delete(&self.calendar.id.clone(), old.id.clone());
            self.queue.batch.renamed.push((old.id, done.id.clone()));
        }
        self.ids.insert(row.id.clone(), done.id.clone());
        self.queue.upsert(done);
        Ok(())
    }

    /// Returns whether the event may already exist on Google.
    fn delete_event(&mut self, old: &Event, google_id: &str) -> bool {
        let key = self.key(google_id);
        let (known, server) = self.queue.forget(&key, google_id);
        if known {
            self.queue.add(
                &self.calendar.id.clone(),
                &key,
                Edit {
                    google_id: google_id.to_string(),
                    series: None,
                    op: Op::Delete,
                    etag: None,
                    server: server.or_else(|| raw(old)),
                    notify: self.notify,
                    title: old.title.clone(),
                    mirror: self.mirror.clone(),
                },
            );
        }
        known
    }

    /// An occurrence that no longer differs from its series, or no longer exists.
    fn reset_occurrence(
        &mut self,
        old: &Event,
        of: &OverrideOf,
        google_id: &str,
        shifted: bool,
    ) -> Result<()> {
        let Some(series) = self.series.get(&of.series_id).cloned() else {
            return Ok(());
        };
        let series_id = series.remote_id.clone().unwrap_or_default();
        let key = self.key(&series_id);
        // Google drops the occurrences that a new time or rule no longer has.
        if shifted || !series.is_series() || !self.ids.contains_key(&of.series_id) {
            self.queue.forget(&key, google_id);
            return Ok(());
        }
        let at = occurrence_of(&series, &of.key, self.zone)?;
        let server = raw(old).unwrap_or_default();
        let changes = edit::changes(
            &self.queue.reader(&self.calendar.id)?,
            &server,
            old,
            &at,
            &self.files,
        )?;
        self.patch(
            google_id,
            Some(&series_id),
            &server,
            old.etag.clone(),
            changes,
            &series.title,
        );
        Ok(())
    }

    pub fn id(&self, id: &EventId) -> EventId {
        self.ids.get(id).unwrap_or(id).clone()
    }

    /// Moves an event and everything about it to another calendar.
    fn relocate(&mut self, id: &EventId, to: &CalendarId) -> Result<EventId> {
        let from = self.calendar.id.clone();
        let mut rows: Vec<Event> = Vec::new();
        let written = self
            .queue
            .batch
            .changes
            .iter()
            .filter(|(calendar, _)| *calendar == from)
            .flat_map(|(_, changes)| &changes.upsert)
            .cloned();
        rows.extend(written);
        let deleted: Vec<EventId> = self.queue.changes(&from).delete.clone();
        for row in &self.before {
            if !deleted.contains(&row.id) && !rows.iter().any(|one| one.id == row.id) {
                rows.push(row.clone());
            }
        }
        rows.retain(|row| {
            row.id == *id
                || row
                    .override_of
                    .as_ref()
                    .is_some_and(|of| of.series_id == *id)
        });
        let event = rows
            .iter()
            .find(|row| row.id == *id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("event {id}")))?;
        let google_id = event.remote_id.clone().unwrap_or_default();
        let key = self.key(&google_id);
        // Google Calendar API only allows moving default-type events.
        // https://developers.google.com/workspace/calendar/api/v3/reference/events/move
        if event.event_type != crate::model::EventType::Default {
            return Err(Error::InvalidDraft {
                field: DraftField::Calendar,
                message: "only standard events can be moved to another calendar".to_string(),
            });
        }
        for row in &rows {
            self.queue.delete(&from, row.id.clone());
        }
        for row in &rows {
            let moved = rehomed(row, to);
            self.queue
                .batch
                .renamed
                .push((row.id.clone(), moved.id.clone()));
            self.queue.upsert(moved);
        }
        let unsent = self.queue.entries.iter_mut().find(|entry| {
            entry.row.event_key == key
                && entry.edit.google_id == google_id
                && matches!(entry.edit.op, Op::Insert { .. })
                && entry.is_unsent()
        });
        if unsent.is_some() {
            // Google hasn't heard of it, so it can be created there in the first place.
            for entry in &mut self.queue.entries {
                if entry.row.event_key == key && entry.edit.series_id() == google_id {
                    entry.row.calendar_id = to.clone();
                    entry.row.id = NEW;
                }
            }
        } else {
            self.queue.add(
                to,
                &key,
                Edit {
                    google_id: google_id.clone(),
                    series: None,
                    op: Op::Move { from },
                    etag: None,
                    server: raw(&event),
                    notify: self.notify,
                    title: event.title.clone(),
                    mirror: None,
                },
            );
        }
        Ok(EventId::for_provider(to, &google_id))
    }
}

/// The same event in another calendar.
pub(super) fn rehomed(row: &Event, to: &CalendarId) -> Event {
    let mut row = row.clone();
    row.calendar_id = to.clone();
    row.id = EventId::for_provider(to, row.remote_id.as_deref().unwrap_or_default());
    if let Some(of) = &mut row.override_of {
        of.series_id = EventId::for_provider(to, &row.uid);
    }
    row
}

/// Splitting a recurring series (`ThisAndFollowing`) creates a new series. When the original
/// series is an external invitation, the new series is owned by the user and would otherwise
/// re-invite all of the organizer's attendees. Retain only guests newly added by the user.
fn keep_split_private(changes: &mut Changes, located: &Located) {
    let Some(series) = &located.series else {
        return;
    };
    if located.whole().company() != Company::Organizer {
        return;
    }
    let stored = || std::iter::once(series).chain(&located.overrides);
    let was_invited = |one: &Attendee| {
        one.is_self
            || one.is_organizer
            || stored().flat_map(|row| &row.attendees).any(|other| {
                let emails = (&one.person.email, &other.person.email);
                matches!(emails, (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
            })
    };
    let made: Vec<EventId> = (changes.upsert.iter())
        .filter(|row| !row.is_override() && row.id != series.id)
        .map(|row| row.id.clone())
        .collect();
    for row in &mut changes.upsert {
        let root = (row.override_of.as_ref()).map_or(&row.id, |of| &of.series_id);
        if !made.contains(root) {
            continue;
        }
        row.attendees.retain(|one| !was_invited(one));
        row.organizer = None;
        row.raw = (row.raw.as_deref()).and_then(|raw| event::portable(raw, true));
    }
}

pub(super) fn save(google: &GoogleProvider, request: &SaveRequest<'_>) -> Result<EventId> {
    let context = request.context;
    let mut event = request.event.clone();
    let device_zone = context.device_zone.iana_name().unwrap_or("UTC");
    event.time = event::anchored(&event.time, device_zone);
    let mut plan = plan_save(&SaveRequest {
        event: &event,
        target: request
            .target
            .as_ref()
            .map(|target| SaveTarget { ..*target }),
        ..*request
    })?;
    let located = request.target.as_ref().map(|target| target.located);
    if let Some(located) = located {
        keep_split_private(&mut plan.changes, located);
    }
    let mut writer = Writer::new(google, request.calendar, &context, located)?;
    writer.write(plan.changes)?;
    let mut saved = writer.id(&plan.saved);
    if let Some(to) = request.move_to {
        saved = writer.relocate(&saved, to)?;
    }
    writer.queue.commit(google)?;
    Ok(saved)
}

pub(super) fn delete(
    google: &GoogleProvider,
    calendar: &Calendar,
    target: &Located,
    scope: EditScope,
    context: &WriteContext<'_>,
) -> Result<()> {
    let changes = match &target.series {
        // Google represents a deleted occurrence as a canceled instance rather than an EXDATE.
        Some(series) if scope == EditScope::ThisEvent => Changes {
            upsert: vec![Event {
                id: if target.event.is_override() {
                    target.event.id.clone()
                } else {
                    EventId::generate()
                },
                time: target.time.clone(),
                recurrence: None,
                override_of: Some(OverrideOf {
                    series_id: series.id.clone(),
                    key: target.occurrence.key.clone(),
                }),
                status: EventStatus::Cancelled,
                updated_at: Some(context.now),
                ..target.event.clone()
            }],
            delete: Vec::new(),
        },
        _ => plan_delete(target, scope, context)?,
    };
    let mut writer = Writer::new(google, calendar, context, Some(target))?;
    writer.write(changes)?;
    writer.queue.commit(google)
}

pub(super) fn reply(
    google: &GoogleProvider,
    calendar: &Calendar,
    located: &Located,
    scope: EditScope,
    rsvp: RsvpStatus,
    comment: Option<&str>,
    context: WriteContext<'_>,
) -> Result<EventId> {
    let answered = |event: &Event| {
        let mut event = event.clone();
        for own in event.attendees.iter_mut().filter(|one| one.is_self) {
            own.rsvp = rsvp;
            if let Some(comment) = comment {
                own.comment = Some(comment.trim().to_string()).filter(|text| !text.is_empty());
            }
        }
        event.updated_at = Some(context.now);
        event
    };
    if located.series.is_none() || scope == EditScope::ThisEvent {
        let mut event = answered(&located.event);
        event.time = located.time.clone();
        return save(
            google,
            &SaveRequest {
                calendar,
                event: &event,
                target: Some(SaveTarget {
                    located,
                    scope,
                    only_time: false,
                }),
                move_to: None,
                context,
            },
        );
    }
    if scope == EditScope::ThisAndFollowing {
        return Err(Error::InvalidData(
            "Google Calendar only supports replying to this event or all events, not this and \
             following"
                .to_string(),
        ));
    }
    let mut writer = Writer::new(google, calendar, &context, Some(located))?;
    let rows = located.series.iter().chain(
        located
            .overrides
            .iter()
            .filter(|row| !row.is_cancelled() && row.self_rsvp().is_some()),
    );
    let changes = Changes {
        upsert: rows.map(answered).collect(),
        delete: Vec::new(),
    };
    writer.write(changes)?;
    writer.queue.commit(google)?;
    Ok(located.event.id.clone())
}

pub(super) fn remove_calendar(google: &GoogleProvider, calendar: &Calendar) -> Result<()> {
    let mut queue = Queue::load(google)?;
    let id = &calendar.id;
    // What wasn't sent is about to be deleted anyway.
    queue.entries.retain(|entry| entry.row.calendar_id != *id);
    let mut calendar = queue.calendar(id)?.clone();
    if let Some(state) = &mut calendar.google {
        state.removing = true;
    }
    let title = calendar.name.clone();
    queue.batch.calendars.push(calendar);
    queue.batch.replace = Some((id.clone(), Vec::new()));
    queue
        .batch
        .settings
        .push((id.clone(), SYNC_TOKEN.to_string(), None));
    queue.add(
        id,
        &calendar_key(id),
        calendar_edit(Op::RemoveCalendar, title),
    );
    queue.commit(google)
}

fn calendar_key(id: &CalendarId) -> String {
    format!("calendar/{id}")
}

fn calendar_edit(op: Op, title: String) -> Edit {
    Edit {
        google_id: String::new(),
        series: None,
        op,
        etag: None,
        server: None,
        notify: false,
        title,
        mirror: None,
    }
}

impl GoogleProvider {
    /// Changes a calendar's name, color, visibility or default alerts, here and on Google. The
    /// caller holds the editing lock.
    pub fn update_calendar(
        &self,
        before: &Calendar,
        change: impl FnOnce(&mut Calendar),
    ) -> Result<Calendar> {
        let mut queue = Queue::load(self)?;
        let mut after = queue.calendar(&before.id)?.clone();
        let before = after.clone();
        change(&mut after);
        let mut reminders = None;
        let timed = |calendar: &Calendar| {
            let defaults = calendar.default_alerts.as_ref();
            defaults.map(|defaults| defaults.timed.clone())
        };
        if let (Some(specs), Some(state)) = (timed(&after), &mut after.google)
            && Some(&specs) != timed(&before).as_ref()
        {
            let list = event::write_reminders(&specs, false, &state.reminders);
            if list != state.reminders {
                state.reminders = list.clone();
                reminders = Some(list);
            }
        }
        if let Some(state) = &mut after.google
            && after.visible
            && !before.visible
        {
            state.hidden = false;
        }
        let op = Op::Calendar {
            name: (after.name != before.name).then(|| after.name.clone()),
            color: (after.color != before.color).then(|| after.color.clone()),
            visible: (after.visible != before.visible).then_some(after.visible),
            reminders,
        };
        let nothing = Op::Calendar {
            name: None,
            color: None,
            visible: None,
            reminders: None,
        };
        if op != nothing {
            let key = calendar_key(&after.id);
            queue.add(&after.id, &key, calendar_edit(op, after.name.clone()));
        }
        queue.batch.calendars.push(after.clone());
        queue.commit(self)?;
        Ok(after)
    }

    pub(crate) fn has_sendable(&self, account: &AccountId, now: Timestamp) -> Result<bool> {
        let queue = Queue::load(self)?;
        Ok(queue.next(account, now, false).is_some())
    }
}

impl Queue {
    /// The first entry that can be sent: nothing it depends on is in front of it.
    pub fn next(&self, account: &AccountId, now: Timestamp, force: bool) -> Option<&Entry> {
        let mut blocked: Vec<&str> = Vec::new();
        for entry in &self.entries {
            let key = entry.row.event_key.as_str();
            let own = self
                .calendars
                .get(&entry.row.calendar_id)
                .is_some_and(|calendar| calendar.account_id.as_ref() == Some(account));
            if !own || blocked.contains(&key) {
                continue;
            }
            let waits = entry.row.retry_at.is_some_and(|at| at > now) && !force;
            let stuck = matches!(entry.row.state, EditState::Conflict | EditState::Failed);
            if !waits && !stuck {
                return Some(entry);
            }
            blocked.push(key);
        }
        None
    }
}

// ----- What the user has to decide ---------------------------------------------------------

/// An edit that Google hasn't taken and won't without the user.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub id: OutboxId,
    pub calendar_id: CalendarId,
    /// `None` when it is about the calendar itself.
    pub event_id: Option<EventId>,
    pub title: String,
    pub kind: ProblemKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProblemKind {
    Conflict(Conflict),
    /// Google refused it, for this reason.
    Refused(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// The event was deleted elsewhere. `fields` is then what the user had changed.
    pub deleted: bool,
    pub fields: Vec<ConflictField>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConflictField {
    pub field: Field,
    pub mine: Value,
    /// Null when the event was deleted.
    pub theirs: Value,
}

impl GoogleProvider {
    /// Every edit that waits for the user, oldest first.
    pub fn problems(&self) -> Result<Vec<Problem>> {
        let queue = Queue::load(self)?;
        let mut problems = Vec::new();
        for entry in &queue.entries {
            let kind = match (entry.row.state, &entry.edit.op) {
                (EditState::Conflict, Op::Patch { changes, gone }) => {
                    let fields = changes
                        .iter()
                        .filter(|(_, change)| gone.is_some() || change.theirs.is_some())
                        .map(|(field, change)| ConflictField {
                            field: *field,
                            mine: change.mine.clone(),
                            theirs: change.theirs.clone().unwrap_or(Value::Null),
                        })
                        .collect();
                    ProblemKind::Conflict(Conflict {
                        deleted: gone.is_some(),
                        fields,
                    })
                }
                (EditState::Failed, _) => {
                    ProblemKind::Refused(entry.row.last_error.clone().unwrap_or_default())
                }
                _ => continue,
            };
            let calendar = queue.home(
                &entry.row.event_key,
                entry.edit.series_id(),
                &entry.row.calendar_id,
            );
            problems.push(Problem {
                id: entry.row.id,
                event_id: (!entry.edit.is_calendar())
                    .then(|| EventId::for_provider(&calendar, &entry.edit.google_id)),
                calendar_id: calendar,
                title: entry.edit.title.clone(),
                kind,
            });
        }
        Ok(problems)
    }

    /// Settles a conflict: for each field that clashes, whether the user's value stays. The
    /// caller holds the editing lock.
    pub fn resolve(&self, id: OutboxId, keep_mine: &BTreeMap<Field, bool>) -> Result<()> {
        let mut queue = Queue::load(self)?;
        let entry = queue.problem(id, EditState::Conflict)?;
        let (key, google_id) = (entry.row.event_key.clone(), entry.edit.google_id.clone());
        let Op::Patch {
            changes,
            gone: None,
        } = &mut entry.edit.op
        else {
            return Err(Error::InvalidData(
                "this event was deleted remotely; choose whether to restore or discard it"
                    .to_string(),
            ));
        };
        for (field, change) in changes.iter_mut() {
            let Some(theirs) = change.theirs.take() else {
                continue;
            };
            let keep = keep_mine.get(field).ok_or_else(|| {
                Error::InvalidData("choose a resolution for every conflicting field".to_string())
            })?;
            match (keep, field) {
                (true, _) => change.base = theirs,
                // The guests that nobody else touched are still the user's to change.
                (false, Field::Guests) => take_their_guests(change, &theirs),
                (false, _) => change.mine = change.base.clone(),
            }
        }
        changes.retain(|_, change| change.mine != change.base);
        let done = changes.is_empty();
        entry.retry();
        let mut chain = queue.take_chain(&key, &google_id);
        let server = chain.server();
        let calendar = chain.entries[0].row.calendar_id.clone();
        if done {
            chain.entries.retain(|entry| entry.row.id != id);
            chain.rebase(&server, &queue.reader(&calendar)?);
        }
        let resource = if chain.entries.is_empty() {
            Some(server)
        } else {
            chain.outcome()
        };
        queue.put_chain(chain);
        let home = queue.home(&key, series_or(&resource, &google_id), &calendar);
        queue.write_row(self, &home, resource.as_ref(), &google_id)?;
        queue.commit(self)
    }

    /// Settles the conflict of an event that was deleted elsewhere. Restoring it makes a new
    /// event with the user's version, because a deleted one can't be brought back. The caller
    /// holds the editing lock.
    pub fn resolve_deleted(&self, id: OutboxId, restore: bool) -> Result<()> {
        let mut queue = Queue::load(self)?;
        let entry = queue.problem(id, EditState::Conflict)?.clone();
        let (key, google_id) = (entry.row.event_key.clone(), entry.edit.google_id.clone());
        let Op::Patch {
            gone: Some(gone), ..
        } = &entry.edit.op
        else {
            return Err(Error::InvalidData(
                "this event has not been deleted".to_string(),
            ));
        };
        let gone = gone.clone();
        let calendar = entry.row.calendar_id.clone();
        let home = queue.home(&key, entry.edit.series_id(), &calendar);
        let chain = queue.take_chain(&key, &google_id);
        let row_id = EventId::for_provider(&home, &google_id);
        if restore && let Some(kept) = chain.outcome() {
            let reader = queue.reader(&home)?;
            let mut event = reader
                .event(&kept, self.store.event(&row_id)?.as_ref())
                .ok_or_else(|| {
                    Error::InvalidData("event has no usable start or end time".to_string())
                })?;
            event.override_of = None;
            event.status = EventStatus::Confirmed;
            let new_id = event::new_event_id();
            let body = edit::new_resource(&reader, &new_id, &event, Some(&kept), &[])?;
            let row = reader.event(&body, None).ok_or_else(|| {
                Error::InvalidData("event has no usable start or end time".to_string())
            })?;
            let row = Event {
                alerts: event.alerts,
                ..row
            };
            queue.batch.renamed.push((row_id.clone(), row.id.clone()));
            let title = row.title.clone();
            queue.upsert(row);
            let new_key = format!("{home}/{new_id}");
            queue.add(
                &home,
                &new_key,
                Edit {
                    google_id: new_id,
                    series: None,
                    op: Op::Insert { body },
                    etag: None,
                    server: None,
                    // Preserve the notification setting from the edit being restored.
                    notify: entry.edit.notify,
                    title,
                    mirror: None,
                },
            );
        }
        // Keep a canceled override row for deleted occurrences so the series skips that slot.
        queue.write_row(self, &home, Some(&gone), &google_id)?;
        queue.commit(self)
    }

    /// Tries an edit again that Google refused. The caller holds the editing lock.
    pub fn retry(&self, id: OutboxId) -> Result<()> {
        let mut queue = Queue::load(self)?;
        queue.problem(id, EditState::Failed)?.retry();
        queue.commit(self)
    }

    /// Gives up the unsent changes to an event and to the rest of its series, and shows what
    /// Google has. The caller holds the editing lock.
    pub fn discard(&self, id: OutboxId) -> Result<()> {
        let mut queue = Queue::load(self)?;
        let entry = queue
            .entries
            .iter()
            .find(|entry| entry.row.id == id)
            .ok_or_else(|| Error::NotFound(format!("unsent edit {}", id.0)))?;
        let key = entry.row.event_key.clone();
        if entry.edit.is_calendar() {
            let calendar = queue.calendar(&entry.row.calendar_id)?.clone();
            queue.entries.retain(|entry| entry.row.event_key != key);
            queue.commit(self)?;
            // The next look at the whole list brings back what Google has.
            if let Some(account) = &calendar.account_id {
                self.store.update_account(account, |account| {
                    account.list_token = None;
                    account.listed_at = None;
                })?;
            }
            return Ok(());
        }
        let entries: Vec<Entry> = queue
            .entries
            .extract_if(.., |entry| entry.row.event_key == key)
            .collect();
        if entries
            .iter()
            .any(|entry| entry.row.state == EditState::Sending)
        {
            return Err(Error::Other(
                "this change is currently syncing; try again in a moment".to_string(),
            ));
        }
        let mut moved_back: Vec<(String, CalendarId, CalendarId)> = Vec::new();
        for entry in &entries {
            if let Op::Move { from } = &entry.edit.op {
                let row = &entry.row;
                moved_back.push((
                    entry.edit.google_id.clone(),
                    row.calendar_id.clone(),
                    from.clone(),
                ));
            }
        }
        for (series, now, original) in moved_back.into_iter().rev() {
            let id = EventId::for_provider(&now, &series);
            let mut rows = self.store.overrides(&now, &id)?;
            rows.extend(self.store.event(&id)?);
            for row in rows {
                queue.delete(&now, row.id.clone());
                queue.upsert(rehomed(&row, &original));
            }
        }
        let mut seen: Vec<&str> = Vec::new();
        for entry in &entries {
            let google_id = entry.edit.google_id.as_str();
            if seen.contains(&google_id) {
                continue;
            }
            seen.push(google_id);
            let calendar = match &entry.edit.op {
                Op::Move { from } => from,
                _ => &entry.row.calendar_id,
            };
            // Without a version of its own, an occurrence is what its series says.
            let gone = match &entry.edit.op {
                Op::Patch { gone, .. } => gone.as_ref(),
                _ => None,
            };
            let server = gone
                .or(entry.edit.server.as_ref())
                .filter(|server| server["etag"].is_string() || event::series_of(server).is_none());
            queue.write_row(self, calendar, server, google_id)?;
        }
        queue.commit(self)
    }

    /// How many edits of a calendar haven't reached Google.
    pub fn unsent(&self) -> Result<HashMap<CalendarId, u32>> {
        let queue = Queue::load(self)?;
        let mut counts = HashMap::new();
        for entry in &queue.entries {
            *counts.entry(entry.row.calendar_id.clone()).or_insert(0) += 1;
        }
        Ok(counts)
    }
}

impl Queue {
    fn problem(&mut self, id: OutboxId, state: EditState) -> Result<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.row.id == id && entry.row.state == state)
            .ok_or_else(|| Error::NotFound(format!("unsent edit {}", id.0)))
    }
}

fn series_or<'a>(resource: &'a Option<Value>, google_id: &'a str) -> &'a str {
    let series = resource.as_ref().and_then(event::series_of);
    series.unwrap_or(google_id)
}

/// Keeps Google's version of the guests that both sides changed.
fn take_their_guests(change: &mut Change, theirs: &Value) {
    let (Some(base), Some(mine), Some(now)) = (
        change.base.as_object_mut(),
        change.mine.as_object_mut(),
        theirs.as_object(),
    ) else {
        return;
    };
    let emails: Vec<String> = base.keys().chain(mine.keys()).cloned().collect();
    for email in emails {
        let theirs = now.get(&email);
        if base.get(&email) == theirs {
            continue;
        }
        for list in [&mut *base, &mut *mine] {
            match theirs {
                Some(value) => list.insert(email.clone(), value.clone()),
                None => list.remove(&email),
            };
        }
    }
}
