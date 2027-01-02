//! Device-local persistence for cross-calendar event moves and calendar merges.

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use super::events::{self, missing_calendar};
use super::{Store, from_json, skip_damaged, to_json};
use crate::error::Result;
use crate::model::{CalendarId, Event, EventId, OccurrenceKey};

/// Pending cross-calendar move whose destination copy has been created while the source remains.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventMove {
    pub from: Departure,
    /// Destination calendar ID.
    pub calendar: CalendarId,
    /// Destination event `uid`, preserved across same-account moves.
    pub uid: String,
}

/// Identifies the source event or series suffix to delete once the move completes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Departure {
    pub calendar: CalendarId,
    /// Root event ID (the series ID for repeating events, or the event ID for single events).
    pub event: EventId,
    /// Anchor occurrence key.
    pub key: OccurrenceKey,
    /// When true, only occurrences at or after `key` are moving.
    pub only_following: bool,
    /// When true, only the occurrence at `key` is being removed from the series.
    #[serde(default)]
    pub only_this: bool,
    pub notify_guests: bool,
}

impl Departure {
    /// Returns whether the occurrence `(id, key)` is hidden by this pending departure.
    pub fn includes(&self, id: &EventId, key: &OccurrenceKey) -> bool {
        self.event == *id
            && (!self.only_following || *key >= self.key)
            && (!self.only_this || *key == self.key)
    }
}

/// Stored [`EventMove`] paired with its database row ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingMove {
    pub id: i64,
    pub event: EventMove,
}

/// Active merge moving all events from `source` into `destination`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarMerge {
    pub source: CalendarId,
    pub destination: CalendarId,
    pub state: MergeState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeState {
    /// Estimated number of events still to be moved as of the last scan.
    pub left: u32,
    /// Event IDs that failed to move and will not be retried.
    pub refused: Vec<EventId>,
    /// Populated when only unmovable events remain, keeping the source calendar intact.
    pub stuck: Option<StuckEvents>,
}

/// Counts of events that a merge cannot move.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckEvents {
    /// Events skipped because moving them would send cancellations or decline invitations.
    pub with_others: u32,
    /// Events the destination calendar cannot represent or rejected.
    pub unsupported: u32,
}

/// Root event paired with its modified occurrences (if repeating).
#[derive(Debug, Clone, PartialEq)]
pub struct WholeEvent {
    pub event: Event,
    /// Ordered by occurrence key.
    pub overrides: Vec<Event>,
}

pub(super) fn add(conn: &Connection, event: &EventMove) -> Result<()> {
    let source = &event.from.calendar;
    conn.prepare_cached("INSERT INTO event_moves (source_id, json) VALUES (?1, ?2)")?
        .execute([source.as_str(), &to_json(event)?])
        .map_err(|e| missing_calendar(e, source))?;
    Ok(())
}

impl Store {
    /// Returns all incomplete event moves, oldest first.
    pub fn pending_moves(&self) -> Result<Vec<PendingMove>> {
        self.read(|tx| {
            let mut statement =
                tx.prepare_cached("SELECT id, json FROM event_moves ORDER BY id")?;
            let mut rows = statement.query([])?;
            let mut moves = Vec::new();
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let event = skip_damaged(from_json(row, 1, "move", &id.to_string()));
                moves.extend(event.map(|event| PendingMove { id, event }));
            }
            Ok(moves)
        })
    }

    pub fn add_move(&self, event: &EventMove) -> Result<()> {
        self.write(|tx| add(tx, event))
    }

    pub fn end_move(&self, id: i64) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM event_moves WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    pub fn merges(&self) -> Result<Vec<CalendarMerge>> {
        self.read(|tx| {
            let mut statement = tx.prepare_cached(
                "SELECT source_id, destination_id, json FROM calendar_merges ORDER BY source_id",
            )?;
            let mut rows = statement.query([])?;
            let mut merges = Vec::new();
            while let Some(row) = rows.next()? {
                let source: String = row.get(0)?;
                let state = from_json(row, 2, "merge", &source);
                merges.push(CalendarMerge {
                    destination: CalendarId(row.get(1)?),
                    state: skip_damaged(state).unwrap_or_default(),
                    source: CalendarId(source),
                });
            }
            Ok(merges)
        })
    }

    /// Starts a merge for `merge.source`, or replaces an existing one.
    pub fn set_merge(&self, merge: &CalendarMerge) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT INTO calendar_merges (source_id, destination_id, json) VALUES (?1, ?2, ?3)
                 ON CONFLICT (source_id) DO UPDATE
                 SET destination_id = excluded.destination_id, json = excluded.json",
                params![
                    merge.source.as_str(),
                    merge.destination.as_str(),
                    to_json(&merge.state)?
                ],
            )
            .map_err(|e| missing_calendar(e, &merge.destination))?;
            Ok(())
        })
    }

    /// Persists updated merge progress; no-ops if the merge was already stopped.
    pub fn update_merge(&self, source: &CalendarId, state: &MergeState) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE calendar_merges SET json = ?2 WHERE source_id = ?1 AND json <> ?2",
                [source.as_str(), &to_json(state)?],
            )?;
            Ok(())
        })
    }

    /// Removes the merge record for `source` and returns whether one existed.
    pub fn end_merge(&self, source: &CalendarId) -> Result<bool> {
        self.write(|tx| {
            let sql = "DELETE FROM calendar_merges WHERE source_id = ?1";
            Ok(tx.execute(sql, [source.as_str()])? > 0)
        })
    }

    /// Loads all events in `calendar` grouped with their overrides, along with the count of
    /// unreadable rows. Orphan overrides without a parent series are returned as standalone events.
    pub fn whole_events(&self, calendar: &CalendarId) -> Result<(Vec<WholeEvent>, u32)> {
        self.read(|tx| {
            let count: u32 = tx.query_row(
                "SELECT count(*) FROM events WHERE calendar_id = ?1",
                [calendar.as_str()],
                |row| row.get(0),
            )?;
            // Base events precede overrides in query order.
            let rows = events::all_in(tx, calendar)?;
            let damaged = count - rows.len() as u32;
            let mut whole: Vec<WholeEvent> = Vec::new();
            let mut series = std::collections::HashMap::new();
            for event in rows {
                let parent = event.override_of.as_ref();
                match parent.and_then(|of| series.get(&of.series_id)) {
                    Some(at) => {
                        let parent: &mut WholeEvent = &mut whole[*at];
                        parent.overrides.push(event);
                    }
                    None => {
                        if event.is_series() && !event.is_override() {
                            series.insert(event.id.clone(), whole.len());
                        }
                        whole.push(WholeEvent {
                            event,
                            overrides: Vec::new(),
                        });
                    }
                }
            }
            for event in &mut whole {
                let key = |row: &Event| row.override_of.as_ref().map(|of| of.key.clone());
                event.overrides.sort_by_key(key);
            }
            Ok((whole, damaged))
        })
    }
}
