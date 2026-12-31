//! Outbox integration for mirrored event copies sent to Google Calendar.
//!
//! Copies go through the standard outbox for ordering, backoff, and quota handling, but never
//! prompt the user: on conflict the rule wins, edits to deleted copies are dropped, and
//! rejections are recorded for the rule ([`MirrorNote`]).

use std::collections::HashSet;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::GoogleProvider;
use super::http::ApiError;
use super::queue::{Queue, Writer};
use crate::error::{Error, Result};
use crate::mirroring::{self, plan::Action};
use crate::model::{Calendar, CalendarId, Event, EventId, Mirror, MirroringRuleId};
use crate::provider::WriteContext;
use crate::store::{MirrorNote, OutboxId};

/// Returns the first unused `uid` generation available for a copy in Google Calendar.
fn free_uid(
    google: &GoogleProvider,
    calendar: &CalendarId,
    rule: &MirroringRuleId,
    mark: &Mirror,
    spent: &mut HashSet<String>,
) -> Result<String> {
    let mut generation = 0;
    loop {
        let uid = mirroring::uid(rule, mark, generation);
        let row = EventId::for_provider(calendar, &uid);
        if !spent.contains(&uid) && google.store.event(&row)?.is_none() {
            return Ok(uid);
        }
        generation += 1;
    }
}

impl GoogleProvider {
    /// Persists and queues planned copy actions atomically. Caller must hold the editing lock.
    pub(crate) fn write_copies(
        &self,
        calendar: &Calendar,
        rule: &MirroringRuleId,
        actions: Vec<Action>,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Result<()> {
        let context = WriteContext {
            device_zone: zone,
            now,
            // Copies have no attendees; source attendees must not be notified.
            notify_guests: false,
        };
        let id = &calendar.id;
        let mut spent = self.store.spent_uids(id)?;
        let mut writer = Writer::new(self, calendar, &context, None)?;
        for action in actions {
            match action {
                Action::Create(event) => {
                    self.create(&mut writer, (id, rule), event, &mut spent)?;
                }
                // Removing single-occurrence overrides in Google requires multiple requests
                // relying on undocumented IDs, whereas recreating the series takes two. A copy
                // released by a deleted rule is left untouched, including any modified occurrences.
                Action::Update { before, after }
                    if after.mirror.is_some() && before.has_strays(&after) =>
                {
                    writer.next_copy(after.mirror.clone(), Some(before.event.clone()));
                    let old = writer.remove_copy(&before.event);
                    spent.extend(old);
                    self.create(&mut writer, (id, rule), after, &mut spent)?;
                }
                Action::Update { before, after } => {
                    let mark = before.event.mirror.clone().or_else(|| after.mirror.clone());
                    let mark = mark.or_else(|| mirroring::mark_in(&before.event.uid));
                    writer.next_copy(mark, Some(before.event));
                    writer.write_copy(after)?;
                }
                Action::Delete(before) => {
                    let mark = before.event.mirror.clone();
                    let mark = mark.or_else(|| mirroring::mark_in(&before.event.uid));
                    writer.next_copy(mark, Some(before.event.clone()));
                    spent.extend(writer.remove_copy(&before.event));
                }
            }
        }
        writer.queue.commit(self)
    }

    fn create(
        &self,
        writer: &mut Writer<'_>,
        (calendar, rule): (&CalendarId, &MirroringRuleId),
        mut event: Event,
        spent: &mut HashSet<String>,
    ) -> Result<()> {
        let Some(mark) = event.mirror.clone() else {
            return Err(Error::Other("mirrored copy requires a marker".into()));
        };
        let uid = free_uid(self, calendar, rule, &mark, spent)?;
        event.id = EventId::for_provider(calendar, &uid);
        event.remote_id = Some(uid);
        event.etag = None;
        event.raw = None;
        writer.next_copy(Some(mark), None);
        writer.write_copy(event)
    }

    /// Returns the number of queued copy writes for `calendar`.
    pub(crate) fn unsent_copies(&self, calendar: &CalendarId) -> Result<usize> {
        let queue = Queue::load(self)?;
        let entries = queue
            .entries
            .iter()
            .filter(|entry| entry.row.calendar_id == *calendar && entry.edit.mirror.is_some());
        Ok(entries.count())
    }

    /// Returns Google event IDs in `calendar` that have unsent edits in the outbox.
    pub(crate) fn unsent_events(&self, calendar: &CalendarId) -> Result<HashSet<String>> {
        let queue = Queue::load(self)?;
        let entries = queue.entries.iter();
        Ok(entries
            .filter(|entry| entry.row.calendar_id == *calendar)
            .map(|entry| entry.edit.series_id().to_string())
            .collect())
    }

    /// Reverts a rejected copy edit back to server state and records the rejection.
    pub(super) fn give_up_copy(
        &self,
        mut queue: Queue,
        id: OutboxId,
        mark: Mirror,
        error: &ApiError,
    ) -> Result<()> {
        let Some(entry) = queue.entries.iter().find(|entry| entry.row.id == id) else {
            return Ok(());
        };
        let key = entry.row.event_key.clone();
        let google_id = entry.edit.google_id.clone();
        let calendar = entry.row.calendar_id.clone();
        let chain = queue.take_chain(&key, &google_id);
        let server = Some(chain.server()).filter(|server| server["id"].is_string());
        queue.write_row(self, &calendar, server.as_ref(), &google_id)?;
        // An event Google rejected on creation was never created, so its ID was not consumed.
        queue.batch.mirrored.clear();
        let reason = error.sentence().to_string();
        queue.batch.mirrored.push(MirrorNote::Refused(mark, reason));
        queue.commit(self)
    }
}
