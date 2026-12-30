//! Copies made by mirroring rules, on their way to Google.
//!
//! They go through the outbox like any edit, with its order, backoff and quota handling. What
//! differs is that nobody is asked about them: on a conflict the rule wins, an edit of a copy that
//! is gone is dropped, and a refusal is noted for the rule ([`MirrorNote`]).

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

/// The first `uid` that Google may still take for a copy.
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
    /// Stores and queues what a mirroring rule decided, all or nothing. The caller holds the
    /// editing lock.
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
            // Copies have no guests, and the source's have nothing to do with them.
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
                // Undoing single occurrences on Google takes several requests, some of which
                // depend on IDs that aren't documented. A new series takes two. A copy that the rule
                // lets go of stays what it is, changed occurrences included.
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
            return Err(Error::Other("a copy without a mark can't be made".into()));
        };
        let uid = free_uid(self, calendar, rule, &mark, spent)?;
        event.id = EventId::for_provider(calendar, &uid);
        event.remote_id = Some(uid);
        event.etag = None;
        event.raw = None;
        writer.next_copy(Some(mark), None);
        writer.write_copy(event)
    }

    /// How many copies wait to be sent to a calendar.
    pub(crate) fn unsent_copies(&self, calendar: &CalendarId) -> Result<usize> {
        let queue = Queue::load(self)?;
        let entries = queue
            .entries
            .iter()
            .filter(|entry| entry.row.calendar_id == *calendar && entry.edit.mirror.is_some());
        Ok(entries.count())
    }

    /// Google's IDs of the events in a calendar that have unsent edits.
    pub(crate) fn unsent_events(&self, calendar: &CalendarId) -> Result<HashSet<String>> {
        let queue = Queue::load(self)?;
        let entries = queue.entries.iter();
        Ok(entries
            .filter(|entry| entry.row.calendar_id == *calendar)
            .map(|entry| entry.edit.series_id().to_string())
            .collect())
    }

    /// Takes back what Google refused of a copy, so that it shows what Google has, and notes it.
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
        // One that Google refused to make was never there, so its ID is still good.
        queue.batch.mirrored.clear();
        let reason = error.sentence().to_string();
        queue.batch.mirrored.push(MirrorNote::Refused(mark, reason));
        queue.commit(self)
    }
}
