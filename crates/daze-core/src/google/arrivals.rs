//! Cross-calendar events arriving in Google Calendar from another source or account.
//!
//! The original event is deleted only after Google accepts the new event and all of its
//! modified occurrences, since an insert may be rejected or queued offline for days.

use super::GoogleProvider;
use super::edit::Op;
use super::queue::{Queue, Writer};
use crate::error::{Error, Result};
use crate::model::{Calendar, CalendarId, Changes, EventId};
use crate::moving::Arrival;
use crate::provider::WriteContext;
use crate::store::{EditState, EventMove, OutboxId};

/// Delivery status of a newly moved event queued for Google Calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    Waiting,
    /// Rejected by Google; remains blocked unless the user retries it.
    Refused(OutboxId),
    Arrived,
    /// No longer queued and not present in the local store.
    Gone,
}

pub(super) fn adopt(
    google: &GoogleProvider,
    calendar: &Calendar,
    arrival: &Arrival,
    context: &WriteContext<'_>,
) -> Result<EventId> {
    let mut writer = Writer::new(google, calendar, context, None)?;
    let event = &arrival.whole.event;
    let rows = std::iter::once(event).chain(&arrival.whole.overrides);
    writer.write(Changes {
        upsert: rows.cloned().collect(),
        delete: Vec::new(),
    })?;
    let id = writer.id(&event.id);
    for (old, new) in &arrival.renamed {
        let new = writer.id(new);
        writer.queue.batch.renamed.push((old.clone(), new));
    }
    let stored = writer.queue.batch.changes.iter();
    let uid = stored
        .flat_map(|(_, changes)| &changes.upsert)
        .find(|row| row.id == id)
        .map(|row| row.uid.clone())
        .ok_or_else(|| Error::Other("failed to write moved event".to_string()))?;
    if let Some(from) = arrival.from.clone() {
        writer.queue.batch.moves.push(EventMove {
            from,
            calendar: calendar.id.clone(),
            uid,
        });
    }
    writer.queue.commit(google)?;
    Ok(id)
}

impl GoogleProvider {
    /// Returns the delivery status of the event with `uid` created in `calendar`, tracking it
    /// even if it was subsequently moved to another calendar in the same account.
    pub(crate) fn delivery(&self, calendar: &Calendar, uid: &str) -> Result<Delivery> {
        let queue = Queue::load(self)?;
        let own = |id: &CalendarId| {
            let calendar_of = queue.calendars.get(id);
            calendar_of.is_some_and(|one| one.account_id == calendar.account_id)
        };
        let mut waits = false;
        for entry in &queue.entries {
            if entry.edit.is_calendar()
                || entry.edit.series_id() != uid
                || !own(&entry.row.calendar_id)
            {
                continue;
            }
            waits = true;
            let is_insert = matches!(entry.edit.op, Op::Insert { .. });
            if is_insert && entry.row.state == EditState::Failed {
                return Ok(Delivery::Refused(entry.row.id));
            }
        }
        if waits {
            return Ok(Delivery::Waiting);
        }
        for id in queue.calendars.keys().filter(|id| own(id)) {
            if !self.store.events_by_uid(id, uid)?.is_empty() {
                return Ok(Delivery::Arrived);
            }
        }
        Ok(Delivery::Gone)
    }

    /// Returns events currently queued to move out of `calendar` within the same account, paired
    /// with the outbox ID if Google rejected the move.
    pub(crate) fn leaving(
        &self,
        calendar: &CalendarId,
    ) -> Result<Vec<(EventId, Option<OutboxId>)>> {
        let queue = Queue::load(self)?;
        let moves = queue
            .entries
            .iter()
            .filter(|entry| matches!(&entry.edit.op, Op::Move { from } if from == calendar));
        Ok(moves
            .map(|entry| {
                let is_refused = entry.row.state == EditState::Failed;
                (
                    EventId::for_provider(calendar, &entry.edit.google_id),
                    is_refused.then_some(entry.row.id),
                )
            })
            .collect())
    }
}
