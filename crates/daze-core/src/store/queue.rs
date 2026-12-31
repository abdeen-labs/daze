//! Per-event ordered outbox queue and atomic batch commits for two-way synced providers.

use jiff::Timestamp;
use rusqlite::{Connection, Row, params};
use serde_json::Value;

use super::events::{self, missing_calendar};
use super::{
    EventMove, MirrorNote, Store, from_json, from_micros, mirroring, moves, skip_damaged, to_json,
};
use crate::error::Result;
use crate::model::{Calendar, CalendarId, Changes, Event, EventId};

/// Monotonically increasing outbox entry identifier; IDs are never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutboxId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditState {
    /// Ready to send once earlier entries for the same event complete.
    Queued,
    /// In flight (or was in flight when the app exited); may have already reached the server.
    Sending,
    /// Conflicting remote edit; requires user resolution.
    Conflict,
    /// Permanently rejected by the server until retried or discarded by the user.
    Failed,
}

impl EditState {
    const ALL: [(Self, &str); 4] = [
        (Self::Queued, "queued"),
        (Self::Sending, "sending"),
        (Self::Conflict, "conflict"),
        (Self::Failed, "failed"),
    ];

    fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(state, _)| *state == self)
            .map_or("queued", |(_, name)| name)
    }
}

/// An outbox entry with everything needed to decide whether it can be sent.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedEdit {
    pub id: OutboxId,
    pub calendar_id: CalendarId,
    /// Edits with the same key are sent strictly in order.
    pub event_key: String,
    pub payload: Value,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub state: EditState,
    pub retry_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewEdit {
    pub calendar_id: CalendarId,
    pub event_key: String,
    pub payload: Value,
}

/// Writes that belong together. [`Store::commit`] does all of them or none.
#[derive(Debug, Clone, Default)]
pub struct Batch {
    /// Snoozed alerts of the first event go to the second.
    pub renamed: Vec<(EventId, EventId)>,
    /// The calendar's entire new contents, as in [`Store::replace_calendar_events`].
    pub replace: Option<(CalendarId, Vec<Event>)>,
    pub changes: Vec<(CalendarId, Changes)>,
    /// Rows to replace. A calendar that no longer exists is left alone.
    pub calendars: Vec<Calendar>,
    /// Calendars to delete with everything in them.
    pub remove_calendars: Vec<CalendarId>,
    pub complete: Vec<OutboxId>,
    /// Entries whose payload, state, attempts, error and time to retry changed.
    pub update: Vec<QueuedEdit>,
    pub enqueue: Vec<NewEdit>,
    /// `None` removes the setting.
    pub settings: Vec<(CalendarId, String, Option<Value>)>,
    /// Mirroring outcomes recorded alongside this batch.
    pub mirrored: Vec<MirrorNote>,
    /// Events in `changes` that replace one in another calendar.
    pub moves: Vec<EventMove>,
}

fn read_edit(row: &Row) -> Result<QueuedEdit> {
    let id: i64 = row.get(0)?;
    let name = id.to_string();
    let state: String = row.get(6)?;
    Ok(QueuedEdit {
        id: OutboxId(id),
        calendar_id: CalendarId(row.get(1)?),
        event_key: row.get(2)?,
        // A damaged entry stays in line, so that it is reported and nothing overtakes it.
        payload: skip_damaged(from_json(row, 3, "outbox entry", &name)).unwrap_or(Value::Null),
        attempts: row.get(4)?,
        last_error: row.get(5)?,
        state: EditState::ALL
            .iter()
            .find(|(_, name)| *name == state)
            .map_or(EditState::Queued, |(state, _)| *state),
        retry_at: row
            .get::<_, Option<i64>>(7)?
            .map(|micros| from_micros(micros, "outbox entry", &name))
            .transpose()?,
    })
}

fn update(conn: &Connection, edit: &QueuedEdit) -> Result<()> {
    conn.prepare_cached(
        "UPDATE outbox SET payload = ?2, attempts = ?3, last_error = ?4, state = ?5, retry_at = ?6
         WHERE id = ?1",
    )?
    .execute(params![
        edit.id.0,
        to_json(&edit.payload)?,
        edit.attempts,
        edit.last_error,
        edit.state.name(),
        edit.retry_at.map(Timestamp::as_microsecond),
    ])?;
    Ok(())
}

impl Store {
    /// Every unsent edit in these calendars, in the order they were made.
    pub fn queued_edits(&self, calendars: &[CalendarId]) -> Result<Vec<QueuedEdit>> {
        let calendars = to_json(&calendars)?;
        self.read(|tx| {
            let mut statement = tx.prepare_cached(
                "SELECT id, calendar_id, event_key, payload, attempts, last_error, state, retry_at
                 FROM outbox WHERE calendar_id IN (SELECT value FROM json_each(?1)) ORDER BY id",
            )?;
            let mut rows = statement.query([calendars])?;
            let mut edits = Vec::new();
            while let Some(row) = rows.next()? {
                edits.push(read_edit(row)?);
            }
            Ok(edits)
        })
    }

    /// Does everything in the batch, all or nothing. Returns the numbers of the new entries.
    pub fn commit(&self, batch: &Batch) -> Result<Vec<OutboxId>> {
        self.write(|tx| {
            for (from, to) in &batch.renamed {
                tx.execute(
                    "UPDATE one_off_alerts SET event_id = ?2 WHERE event_id = ?1",
                    [from.as_str(), to.as_str()],
                )?;
            }
            if let Some((calendar, rows)) = &batch.replace {
                events::replace(tx, calendar, rows)?;
            }
            for (calendar, changes) in &batch.changes {
                events::apply(tx, changes, calendar)?;
            }
            for calendar in &batch.calendars {
                tx.execute(
                    "UPDATE calendars SET json = ?2 WHERE id = ?1 AND json <> ?2",
                    [calendar.id.as_str(), &to_json(calendar)?],
                )?;
            }
            for id in &batch.complete {
                tx.execute("DELETE FROM outbox WHERE id = ?1", [id.0])?;
            }
            for edit in &batch.update {
                update(tx, edit)?;
            }
            let mut added = Vec::new();
            for edit in &batch.enqueue {
                tx.prepare_cached(
                    "INSERT INTO outbox (calendar_id, event_key, payload) VALUES (?1, ?2, ?3)",
                )?
                .execute(params![
                    edit.calendar_id.as_str(),
                    edit.event_key,
                    to_json(&edit.payload)?
                ])
                .map_err(|e| missing_calendar(e, &edit.calendar_id))?;
                added.push(OutboxId(tx.last_insert_rowid()));
            }
            for (calendar, key, value) in &batch.settings {
                match value {
                    Some(value) => tx
                        .prepare_cached(
                            "INSERT INTO calendar_settings (calendar_id, key, json)
                             VALUES (?1, ?2, ?3)
                             ON CONFLICT (calendar_id, key) DO UPDATE SET json = excluded.json
                             WHERE json <> excluded.json",
                        )?
                        .execute(params![calendar.as_str(), key, to_json(value)?])
                        .map_err(|e| missing_calendar(e, calendar))?,
                    None => tx.execute(
                        "DELETE FROM calendar_settings WHERE calendar_id = ?1 AND key = ?2",
                        [calendar.as_str(), key],
                    )?,
                };
            }
            for note in &batch.mirrored {
                mirroring::note(tx, note)?;
            }
            for event in &batch.moves {
                moves::add(tx, event)?;
            }
            for calendar in &batch.remove_calendars {
                tx.execute("DELETE FROM calendars WHERE id = ?1", [calendar.as_str()])?;
            }
            Ok(added)
        })
    }
}
