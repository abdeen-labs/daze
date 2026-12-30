use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::events::missing_calendar;
use super::{Store, from_json, to_json};
use crate::error::{Error, Result};
use crate::model::CalendarId;

/// An outbox entry's number. Later entries have higher ones, and none is ever reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OutboxId(pub i64);

/// An edit made on this device that its provider hasn't received yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutboxEntry {
    pub id: OutboxId,
    pub calendar_id: CalendarId,
    /// Means something only to the calendar's provider.
    pub payload: Value,
    /// How many times sending it has failed.
    pub attempts: u32,
    pub last_error: Option<String>,
}

fn read_entry(row: &Row) -> Result<OutboxEntry> {
    let id: i64 = row.get(0)?;
    Ok(OutboxEntry {
        id: OutboxId(id),
        calendar_id: CalendarId(row.get(1)?),
        payload: from_json(row, 2, "outbox entry", &id.to_string())?,
        attempts: row.get(3)?,
        last_error: row.get(4)?,
    })
}

pub(super) fn enqueue(
    conn: &Connection,
    calendar_id: &CalendarId,
    payload: &Value,
) -> Result<OutboxId> {
    conn.execute(
        "INSERT INTO outbox (calendar_id, payload) VALUES (?1, ?2)",
        params![calendar_id.as_str(), to_json(payload)?],
    )
    .map_err(|e| missing_calendar(e, calendar_id))?;
    Ok(OutboxId(conn.last_insert_rowid()))
}

impl Store {
    /// Adds an edit to the end of the queue. To store the edit's effect here at the same
    /// time, use [`Store::apply_changes_and_enqueue`].
    pub fn enqueue_outbox(&self, calendar_id: &CalendarId, payload: &Value) -> Result<OutboxId> {
        self.write(|tx| enqueue(tx, calendar_id, payload))
    }

    /// The oldest unsent entry, of one calendar or of all. It stays queued until
    /// [`Store::complete_outbox`].
    ///
    /// A damaged entry is an error, not skipped, since sending the edits after it could put
    /// them out of order. The error names its number; completing that discards it.
    pub fn next_outbox_entry(
        &self,
        calendar_id: Option<&CalendarId>,
    ) -> Result<Option<OutboxEntry>> {
        const COLUMNS: &str = "id, calendar_id, payload, attempts, last_error";
        self.read(|tx| {
            let entry = match calendar_id {
                Some(calendar) => tx
                    .prepare_cached(&format!(
                        "SELECT {COLUMNS} FROM outbox WHERE calendar_id = ?1 ORDER BY id LIMIT 1"
                    ))?
                    .query_row([calendar.as_str()], |row| Ok(read_entry(row)))
                    .optional()?,
                None => tx
                    .prepare_cached(&format!("SELECT {COLUMNS} FROM outbox ORDER BY id LIMIT 1"))?
                    .query_row([], |row| Ok(read_entry(row)))
                    .optional()?,
            };
            entry.transpose()
        })
    }

    /// Removes an entry that was sent, or that is being given up on. Returns whether it was
    /// still queued.
    pub fn complete_outbox(&self, id: OutboxId) -> Result<bool> {
        self.write(|tx| Ok(tx.execute("DELETE FROM outbox WHERE id = ?1", [id.0])? > 0))
    }

    /// Counts a failed attempt and keeps the reason. The entry keeps its place in line.
    pub fn record_outbox_failure(&self, id: OutboxId, error: &str) -> Result<()> {
        self.write(|tx| {
            let updated = tx.execute(
                "UPDATE outbox SET attempts = attempts + 1, last_error = ?2 WHERE id = ?1",
                params![id.0, error],
            )?;
            if updated == 0 {
                return Err(Error::NotFound(format!("outbox entry {}", id.0)));
            }
            Ok(())
        })
    }

    /// How many edits are waiting, for one calendar or for all.
    pub fn outbox_count(&self, calendar_id: Option<&CalendarId>) -> Result<usize> {
        self.read(|tx| {
            Ok(tx
                .prepare_cached("SELECT count(*) FROM outbox WHERE ?1 IS NULL OR calendar_id = ?1")?
                .query_row([calendar_id.map(CalendarId::as_str)], |row| row.get(0))?)
        })
    }
}
