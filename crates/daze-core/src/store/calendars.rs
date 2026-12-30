use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Store, from_json, skip_damaged, to_json};
use crate::error::{Error, Result};
use crate::model::{Calendar, CalendarId};

const COLUMNS: &str = "id, sort_order, json";

fn read_calendar(row: &Row) -> Result<Calendar> {
    let id: String = row.get(0)?;
    let mut calendar: Calendar = from_json(row, 2, "calendar", &id)?;
    calendar.sort_order = row.get(1)?;
    Ok(calendar)
}

pub(super) fn all(conn: &Connection) -> Result<Vec<Calendar>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM calendars ORDER BY sort_order, id"
    ))?;
    let mut rows = statement.query([])?;
    let mut calendars = Vec::new();
    while let Some(row) = rows.next()? {
        calendars.extend(skip_damaged(read_calendar(row)));
    }
    Ok(calendars)
}

pub(super) fn upsert(conn: &Connection, calendar: &Calendar) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO calendars (id, sort_order, json) VALUES (?1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE
         SET sort_order = excluded.sort_order, json = excluded.json",
    )?
    .execute(params![
        calendar.id.as_str(),
        calendar.sort_order,
        to_json(calendar)?
    ])?;
    Ok(())
}

pub(super) fn delete(conn: &Connection, id: &CalendarId) -> Result<bool> {
    Ok(conn.execute("DELETE FROM calendars WHERE id = ?1", [id.as_str()])? > 0)
}

impl Store {
    /// Every calendar, in sidebar order.
    pub fn calendars(&self) -> Result<Vec<Calendar>> {
        self.read(|tx| all(tx))
    }

    pub fn calendar(&self, id: &CalendarId) -> Result<Option<Calendar>> {
        self.read(|tx| {
            tx.prepare_cached(&format!("SELECT {COLUMNS} FROM calendars WHERE id = ?1"))?
                .query_row([id.as_str()], |row| Ok(read_calendar(row)))
                .optional()?
                .transpose()
        })
    }

    /// Inserts the calendar, or replaces the one with the same ID and keeps its events.
    pub fn upsert_calendar(&self, calendar: &Calendar) -> Result<()> {
        self.write(|tx| upsert(tx, calendar))
    }

    /// Changes a stored calendar and returns the result. Reading and writing are one
    /// transaction, so a refresh that finishes while the user renames the calendar can't undo
    /// the rename, nor bring back a calendar that was just deleted. A change that leaves the
    /// calendar as it was writes nothing. The ID and `sort_order` can't be changed this way.
    pub fn update_calendar(
        &self,
        id: &CalendarId,
        change: impl FnOnce(&mut Calendar),
    ) -> Result<Calendar> {
        self.write(|tx| {
            let stored = tx
                .prepare_cached(&format!("SELECT {COLUMNS} FROM calendars WHERE id = ?1"))?
                .query_row([id.as_str()], |row| Ok(read_calendar(row)))
                .optional()?
                .transpose()?
                .ok_or_else(|| Error::NotFound(format!("calendar {id}")))?;
            let mut calendar = stored.clone();
            change(&mut calendar);
            calendar.id = stored.id.clone();
            calendar.sort_order = stored.sort_order;
            if calendar != stored {
                tx.execute(
                    "UPDATE calendars SET json = ?2 WHERE id = ?1",
                    [id.as_str(), &to_json(&calendar)?],
                )?;
            }
            Ok(calendar)
        })
    }

    /// Deletes the calendar with its events, their one-off alerts, its settings and its
    /// unsent edits. Returns whether it existed.
    ///
    /// Alert rules that name it are kept, and simply match nothing there. One-off alerts for
    /// iCloud events are kept too: those events have no row to tie them to the calendar.
    pub fn delete_calendar(&self, id: &CalendarId) -> Result<bool> {
        self.write(|tx| delete(tx, id))
    }

    /// Puts calendars in this order, renumbering `sort_order` from 0. Any calendar left out
    /// goes after the listed ones, in its current order.
    pub fn reorder_calendars(&self, order: &[CalendarId]) -> Result<()> {
        self.write(|tx| {
            let current = tx
                .prepare("SELECT id FROM calendars ORDER BY sort_order, id")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            let mut listed = HashSet::new();
            for id in order {
                if !current.contains(&id.0) {
                    return Err(Error::NotFound(format!("calendar {id}")));
                }
                if !listed.insert(id.as_str()) {
                    return Err(Error::InvalidData(format!("calendar {id} is listed twice")));
                }
            }
            let rest = current.iter().map(String::as_str);
            let rest = rest.filter(|id| !listed.contains(id));
            let mut statement = tx.prepare(
                "UPDATE calendars SET sort_order = ?2 WHERE id = ?1 AND sort_order <> ?2",
            )?;
            for (position, id) in (0i64..).zip(order.iter().map(CalendarId::as_str).chain(rest)) {
                statement.execute(params![id, position])?;
            }
            Ok(())
        })
    }
}
