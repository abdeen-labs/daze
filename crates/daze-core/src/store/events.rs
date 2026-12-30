use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, Row, ffi, params};
use serde::Deserialize;
use serde_json::Value;

use super::bounds::Bounds;
use super::outbox::{self, OutboxId};
use super::{Store, from_json, skip_damaged, to_json};
use crate::error::{Error, Result};
use crate::model::{Attendee, CalendarId, Changes, Event, EventId, Window};

/// What [`Store::events_in_range`] found, in no particular order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventsInRange {
    pub singles: Vec<Event>,
    pub series: Vec<StoredSeries>,
    /// Overrides in range that have no series stored: a sync hasn't delivered it yet, or a
    /// feed left it out.
    pub orphan_overrides: Vec<Event>,
}

/// A series with every one of its overrides, including those outside the range asked for:
/// expanding the series needs them to know which occurrences to leave out.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSeries {
    pub event: Event,
    /// Ordered by occurrence key.
    pub overrides: Vec<Event>,
}

/// Text fields of a stored event, deserialized cheaply without loading the full [`Event`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct EventText {
    pub title: String,
    pub notes: Option<String>,
    pub location: Option<String>,
    pub attendees: Vec<Attendee>,
}

/// Predicate for filtering stored events by their text fields.
pub type TextFilter<'a> = dyn Fn(&EventText) -> bool + 'a;

/// The index is named because the planner has no statistics to go on, and would otherwise
/// favor `events_by_uid` when given calendars, reading everything they contain.
pub(super) const RANGE_SQL: &str = "
    SELECT id, json, kind, calendar_id, series_id FROM events INDEXED BY events_by_range
    WHERE upper_bound > ?1 AND lower_bound < ?2
      AND (?3 IS NULL OR calendar_id IN (SELECT value FROM json_each(?3)))";

/// Expects the ID and JSON as the first two columns.
fn read_event(row: &Row) -> Result<Event> {
    let id: String = row.get(0)?;
    from_json(row, 1, "event", &id)
}

pub(super) fn read_events(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<Event>> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    let mut events = Vec::new();
    while let Some(row) = rows.next()? {
        events.extend(skip_damaged(read_event(row)));
    }
    Ok(events)
}

pub(super) const OVERRIDES_SQL: &str = "
    SELECT id, json FROM events WHERE series_id = ?1 AND calendar_id = ?2
    ORDER BY occurrence_key, id";

fn overrides_of(conn: &Connection, calendar_id: &str, series_id: &str) -> Result<Vec<Event>> {
    read_events(conn, OVERRIDES_SQL, [series_id, calendar_id])
}

/// The calendar an event is stored in, or `None` if it isn't stored.
fn calendar_of(conn: &Connection, id: &EventId) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT calendar_id FROM events WHERE id = ?1")?
        .query_row([id.as_str()], |row| row.get(0))
        .optional()?)
}

/// Rejects an override of a series in another calendar. Run it once everything else in the
/// transaction is done, so the order of the rows within one write makes no difference.
fn check_series(conn: &Connection, events: &[Event]) -> Result<()> {
    for event in events {
        let Some(of) = &event.override_of else {
            continue;
        };
        let stored = calendar_of(conn, &of.series_id)?;
        if stored.is_some_and(|calendar| calendar != event.calendar_id.as_str()) {
            return Err(Error::InvalidData(format!(
                "event {} overrides {}, which belongs to another calendar",
                event.id, of.series_id
            )));
        }
    }
    Ok(())
}

/// Callers must finish with [`check_series`].
fn write_event(conn: &Connection, event: &Event) -> Result<()> {
    let stored = calendar_of(conn, &event.id)?;
    if stored.is_some_and(|calendar| calendar != event.calendar_id.as_str()) {
        return Err(Error::InvalidData(format!(
            "event {} already belongs to another calendar",
            event.id
        )));
    }
    let bounds = Bounds::of(event);
    let (kind, series_id, key) = match (&event.override_of, &event.recurrence) {
        (Some(of), _) => (
            "override",
            Some(of.series_id.as_str()),
            Some(of.key.to_string()),
        ),
        (None, Some(_)) => ("series", None, None),
        (None, None) => ("single", None, None),
    };
    // An unchanged row isn't rewritten, so refreshing a feed that is the same as before
    // doesn't count as a change. The bounds are compared too, in case a later version of
    // the app computes them differently.
    conn.prepare_cached(
        "INSERT INTO events
             (id, calendar_id, uid, kind, series_id, occurrence_key,
              lower_bound, upper_bound, json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (id) DO UPDATE SET
             uid = excluded.uid, kind = excluded.kind, series_id = excluded.series_id,
             occurrence_key = excluded.occurrence_key,
             lower_bound = excluded.lower_bound, upper_bound = excluded.upper_bound,
             json = excluded.json
         WHERE json <> excluded.json
            OR lower_bound <> excluded.lower_bound
            OR upper_bound <> excluded.upper_bound",
    )?
    .execute(params![
        event.id.as_str(),
        event.calendar_id.as_str(),
        event.uid,
        kind,
        series_id,
        key,
        bounds.lower,
        bounds.upper,
        to_json(event)?,
    ])
    .map_err(|e| missing_calendar(e, &event.calendar_id))?;
    Ok(())
}

/// Turns SQLite's bare "FOREIGN KEY constraint failed" into an error that says what's wrong.
pub(super) fn missing_calendar(error: rusqlite::Error, id: &CalendarId) -> Error {
    match error.sqlite_error() {
        Some(e) if e.extended_code.get() == ffi::SQLITE_CONSTRAINT_FOREIGNKEY => {
            Error::NotFound(format!("calendar {id}"))
        }
        _ => error.into(),
    }
}

/// Overrides and one-off alerts go with the row, by trigger.
fn delete_event(conn: &Connection, calendar_id: &CalendarId, id: &EventId) -> Result<bool> {
    let deleted = conn
        .prepare_cached("DELETE FROM events WHERE id = ?1 AND calendar_id = ?2")?
        .execute([id.as_str(), calendar_id.as_str()])?;
    if deleted == 0 && calendar_of(conn, id)?.is_some() {
        return Err(Error::InvalidData(format!(
            "event {id} belongs to another calendar, not {calendar_id}"
        )));
    }
    Ok(deleted > 0)
}

fn check_owner(event: &Event, calendar_id: &CalendarId) -> Result<()> {
    if event.calendar_id == *calendar_id {
        return Ok(());
    }
    Err(Error::InvalidData(format!(
        "event {} belongs to calendar {}, not {calendar_id}",
        event.id, event.calendar_id
    )))
}

pub(super) fn apply(conn: &Connection, changes: &Changes, calendar_id: &CalendarId) -> Result<()> {
    let upserted: HashSet<&EventId> = changes.upsert.iter().map(|event| &event.id).collect();
    if let Some(id) = changes.delete.iter().find(|id| upserted.contains(id)) {
        return Err(Error::InvalidData(format!(
            "event {id} is both stored and deleted by the same change"
        )));
    }
    // Storing first lets a change move an override to another series and delete the old one:
    // by the time the old series goes, the override is no longer its to take along.
    for event in &changes.upsert {
        check_owner(event, calendar_id)?;
        write_event(conn, event)?;
    }
    for id in &changes.delete {
        delete_event(conn, calendar_id, id)?;
    }
    check_series(conn, &changes.upsert)
}

/// See [`Store::move_event`].
fn relocate(tx: &Connection, id: &EventId, to: &CalendarId) -> Result<()> {
    let Some(from) = calendar_of(tx, id)? else {
        return Err(Error::NotFound(format!("event {id}")));
    };
    if from == to.as_str() {
        return Ok(());
    }
    let mut moving = Vec::new();
    let mut is_series = false;
    {
        let mut statement = tx.prepare_cached(
            "SELECT id, json, kind FROM events
             WHERE id = ?1 OR (series_id = ?1 AND calendar_id = ?2)",
        )?;
        let mut rows = statement.query([id.as_str(), &from])?;
        while let Some(row) = rows.next()? {
            let row_id: String = row.get(0)?;
            if row_id == id.as_str() && row.get::<_, String>(2)? == "override" {
                return Err(Error::InvalidData(format!(
                    "event {id} overrides one occurrence and can't leave its series"
                )));
            }
            is_series |= row.get::<_, String>(2)? == "series";
            moving.push((row_id, read_event(row)?));
        }
    }
    if is_series
        && tx
            .prepare_cached("SELECT 1 FROM events WHERE series_id = ?1 AND calendar_id = ?2")?
            .exists([id.as_str(), to.as_str()])?
    {
        return Err(Error::InvalidData(format!(
            "calendar {to} already holds overrides that name event {id} as their series"
        )));
    }
    for (row_id, mut event) in moving {
        event.calendar_id = to.clone();
        tx.prepare_cached("UPDATE events SET calendar_id = ?2, json = ?3 WHERE id = ?1")?
            .execute([&row_id, to.as_str(), &to_json(&event)?])
            .map_err(|e| missing_calendar(e, to))?;
    }
    Ok(())
}

/// See [`Store::replace_calendar_events`].
pub(super) fn replace(tx: &Connection, calendar_id: &CalendarId, events: &[Event]) -> Result<()> {
    let mut incoming = HashSet::new();
    for event in events {
        check_owner(event, calendar_id)?;
        if !incoming.insert(event.id.as_str()) {
            return Err(Error::InvalidData(format!(
                "event {} appears twice",
                event.id
            )));
        }
    }
    if !tx
        .prepare_cached("SELECT 1 FROM calendars WHERE id = ?1")?
        .exists([calendar_id.as_str()])?
    {
        return Err(Error::NotFound(format!("calendar {calendar_id}")));
    }
    let existing = tx
        .prepare_cached("SELECT id FROM events WHERE calendar_id = ?1")?
        .query_map([calendar_id.as_str()], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    for id in existing.into_iter().map(EventId) {
        if !incoming.contains(id.as_str()) {
            delete_event(tx, calendar_id, &id)?;
        }
    }
    for event in events {
        write_event(tx, event)?;
    }
    check_series(tx, events)
}

pub(super) fn one(conn: &Connection, id: &EventId) -> Result<Option<Event>> {
    conn.prepare_cached("SELECT id, json FROM events WHERE id = ?1")?
        .query_row([id.as_str()], |row| Ok(read_event(row)))
        .optional()?
        .transpose()
}

pub(super) fn all_in(conn: &Connection, calendar_id: &CalendarId) -> Result<Vec<Event>> {
    read_events(
        conn,
        "SELECT id, json FROM events WHERE calendar_id = ?1
         ORDER BY series_id IS NOT NULL, id",
        [calendar_id.as_str()],
    )
}

pub(super) fn by_uid(conn: &Connection, calendar_id: &CalendarId, uid: &str) -> Result<Vec<Event>> {
    // NULL, the key of anything but an override, sorts first.
    read_events(
        conn,
        "SELECT id, json FROM events WHERE calendar_id = ?1 AND uid = ?2
         ORDER BY occurrence_key, id",
        [calendar_id.as_str(), uid],
    )
}

/// See [`StoreTransaction::upsert_event`](super::StoreTransaction::upsert_event).
pub(super) fn store(conn: &Connection, event: &Event) -> Result<()> {
    if calendar_of(conn, &event.id)?.is_some() {
        relocate(conn, &event.id, &event.calendar_id)?;
    }
    write_event(conn, event)?;
    check_series(conn, std::slice::from_ref(event))
}

impl Store {
    pub fn event(&self, id: &EventId) -> Result<Option<Event>> {
        self.read(|tx| one(tx, id))
    }

    /// Inserts the event, or replaces the row with the same ID. Its calendar must exist.
    ///
    /// An event already stored in another calendar is an error; use [`Store::move_event`].
    /// So is an override of a series in another calendar. An override's series need not
    /// exist, though. A row with both `override_of` and `recurrence` is treated as an
    /// override.
    pub fn upsert_event(&self, event: &Event) -> Result<()> {
        self.upsert_events(std::slice::from_ref(event))
    }

    /// Like [`Store::upsert_event`] for several events, all or nothing.
    pub fn upsert_events(&self, events: &[Event]) -> Result<()> {
        self.write(|tx| {
            events.iter().try_for_each(|event| write_event(tx, event))?;
            check_series(tx, events)
        })
    }

    /// Moves a single event, or a series with all of its overrides, to another calendar, all
    /// or nothing. This and [`Store::apply_changes_and_move`] are the only ways an event
    /// changes calendar.
    ///
    /// Only `calendar_id` changes: IDs and one-off alerts stay, and so do provider fields such
    /// as `etag`. Edits already in the outbox stay queued for the old calendar. Moving an
    /// event to the calendar it is in does nothing.
    ///
    /// [`Error::NotFound`] if the event or the calendar doesn't exist. An override by itself
    /// is [`Error::InvalidData`], since it can't leave its series. A damaged row among those
    /// to move is an error too, because leaving it behind would separate it from its series.
    /// So is moving a series to a calendar that already holds overrides naming it: they came
    /// from somewhere else, and would start replacing its occurrences.
    pub fn move_event(&self, id: &EventId, to: &CalendarId) -> Result<()> {
        self.write(|tx| relocate(tx, id, to))
    }

    /// Applies an edit in `calendar_id`, then moves the event `id` to another calendar as
    /// [`Store::move_event`] does, all or nothing. For saving an editor in which both the
    /// event and its calendar were changed.
    pub fn apply_changes_and_move(
        &self,
        changes: &Changes,
        calendar_id: &CalendarId,
        id: &EventId,
        to: &CalendarId,
    ) -> Result<()> {
        self.write(|tx| {
            apply(tx, changes, calendar_id)?;
            relocate(tx, id, to)
        })
    }

    /// Deletes the event, its overrides if it is a series, and their one-off alerts.
    /// Returns whether it existed. An event stored in a calendar other than `calendar_id` is
    /// an error.
    pub fn delete_event(&self, calendar_id: &CalendarId, id: &EventId) -> Result<bool> {
        self.write(|tx| delete_event(tx, calendar_id, id))
    }

    /// Stores and deletes everything in `changes`, all or nothing. Every event in it must
    /// belong to `calendar_id`, those to delete included. Deleting an event that is already
    /// gone is fine. An ID in both lists is an error.
    ///
    /// Overrides follow their series only when it is deleted. A change that turns a series
    /// into a single event must delete the overrides itself.
    pub fn apply_changes(&self, changes: &Changes, calendar_id: &CalendarId) -> Result<()> {
        self.write(|tx| apply(tx, changes, calendar_id))
    }

    /// Applies an offline edit and queues it for sending in one transaction, so the edit
    /// can't show up here and never reach the provider, or the reverse. `calendar_id` limits
    /// the changes as in [`Store::apply_changes`].
    pub fn apply_changes_and_enqueue(
        &self,
        changes: &Changes,
        calendar_id: &CalendarId,
        payload: &Value,
    ) -> Result<OutboxId> {
        self.write(|tx| {
            apply(tx, changes, calendar_id)?;
            outbox::enqueue(tx, calendar_id, payload)
        })
    }

    /// Makes `events` the calendar's entire contents, all or nothing. On failure the old
    /// events stay.
    ///
    /// Rows whose ID appears again are updated in place, so their snoozed alerts survive a
    /// refresh. Every event must belong to `calendar_id` and have an ID of its own that no
    /// other calendar uses, and no override may name another calendar's event as its series.
    pub fn replace_calendar_events(
        &self,
        calendar_id: &CalendarId,
        events: &[Event],
    ) -> Result<()> {
        self.write(|tx| replace(tx, calendar_id, events))
    }

    /// The overrides of a series in this calendar, ordered by occurrence key.
    pub fn overrides(&self, calendar_id: &CalendarId, series_id: &EventId) -> Result<Vec<Event>> {
        self.read(|tx| overrides_of(tx, calendar_id.as_str(), series_id.as_str()))
    }

    /// Every row in the calendar with this `uid`: the single event or series first, then its
    /// overrides by occurrence key, since they share it.
    pub fn events_by_uid(&self, calendar_id: &CalendarId, uid: &str) -> Result<Vec<Event>> {
        self.read(|tx| by_uid(tx, calendar_id, uid))
    }

    /// Everything that could appear in `window`, whatever zone the device is in: singles that
    /// may overlap it, series that may have an occurrence in it, and series with an override
    /// that was moved into it. `calendars` limits the search; `None` is all of them.
    ///
    /// This returns too much rather than too little. All-day and floating events have no
    /// fixed instant, so stored bounds are padded by 26 hours a side, and a series that ends
    /// by count is treated as endless. Expand and clip the result to get exact occurrences.
    pub fn events_in_range(
        &self,
        window: Window,
        calendars: Option<&[CalendarId]>,
    ) -> Result<EventsInRange> {
        self.matching_events_in_range(window, calendars, None)
    }

    /// Like [`Store::events_in_range`], returning only events that satisfy `filter`. A series
    /// is included with all of its overrides if either the series or any in-range override matches.
    pub fn matching_events_in_range(
        &self,
        window: Window,
        calendars: Option<&[CalendarId]>,
        filter: Option<&TextFilter<'_>>,
    ) -> Result<EventsInRange> {
        let calendars = calendars.map(|ids| to_json(&ids)).transpose()?;
        // Bounds are whole seconds. Rounding the start down and the end up keeps the window
        // from losing the fraction.
        let start = window.start.as_second() - 1;
        let end = window.end.as_second() + 1;

        self.read(|tx| {
            let mut found = EventsInRange::default();
            // By calendar as well as ID, so an override that names another calendar's series
            // counts as an orphan.
            let mut seen_series = HashSet::new();
            let mut parents = Vec::new();

            let mut statement = tx.prepare_cached(RANGE_SQL)?;
            let mut rows = statement.query(params![start, end, calendars])?;
            while let Some(row) = rows.next()? {
                if let Some(filter) = filter {
                    let id: String = row.get(0)?;
                    let text = skip_damaged(from_json(row, 1, "event", &id));
                    if !text.is_some_and(|text| filter(&text)) {
                        continue;
                    }
                }
                match row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)? {
                    "single" => found.singles.extend(skip_damaged(read_event(row))),
                    "series" => {
                        // Marked as seen even if damaged, or its overrides would look like
                        // orphans.
                        seen_series.insert((row.get::<_, String>(0)?, row.get::<_, String>(3)?));
                        if let Some(event) = skip_damaged(read_event(row)) {
                            found.series.push(StoredSeries {
                                event,
                                overrides: Vec::new(),
                            });
                        }
                    }
                    _ => {
                        let series: (String, String) = (row.get(4)?, row.get(3)?);
                        parents.push((series, row.get::<_, String>(0)?));
                    }
                }
            }

            for (series, override_id) in parents {
                if seen_series.contains(&series) {
                    continue;
                }
                let mut statement = tx.prepare_cached(
                    "SELECT id, json FROM events
                     WHERE id = ?1 AND calendar_id = ?2 AND kind = 'series'",
                )?;
                let mut rows = statement.query([&series.0, &series.1])?;
                if let Some(row) = rows.next()? {
                    if let Some(event) = skip_damaged(read_event(row)) {
                        found.series.push(StoredSeries {
                            event,
                            overrides: Vec::new(),
                        });
                    }
                    seen_series.insert(series);
                } else {
                    found.orphan_overrides.extend(read_events(
                        tx,
                        "SELECT id, json FROM events WHERE id = ?1",
                        [override_id],
                    )?);
                }
            }

            for series in &mut found.series {
                let StoredSeries { event, overrides } = series;
                *overrides = overrides_of(tx, event.calendar_id.as_str(), event.id.as_str())?;
            }
            Ok(found)
        })
    }
}
