//! Progress of moves between calendars and of merges, both only of interest to this device.

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use super::events::{self, missing_calendar};
use super::{Store, from_json, skip_damaged, to_json};
use crate::error::Result;
use crate::model::{CalendarId, Event, EventId, OccurrenceKey};

/// An event that was created again in another calendar and has yet to leave the old one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventMove {
    pub from: Departure,
    /// The calendar it goes to.
    pub calendar: CalendarId,
    /// The new event's `uid`, which it keeps wherever it goes within its account.
    pub uid: String,
}

/// What leaves a calendar when its replacement is safe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Departure {
    pub calendar: CalendarId,
    /// The series, or the event that doesn't repeat.
    pub event: EventId,
    /// An occurrence of it.
    pub key: OccurrenceKey,
    /// Only the occurrences from `key` on leave.
    pub only_following: bool,
    pub notify_guests: bool,
}

impl Departure {
    /// Whether an occurrence of the event `id` is among what leaves.
    pub fn includes(&self, id: &EventId, key: &OccurrenceKey) -> bool {
        self.event == *id && (!self.only_following || *key >= self.key)
    }
}

/// A stored [`EventMove`] and its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingMove {
    pub id: i64,
    pub event: EventMove,
}

/// A calendar whose events go to another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarMerge {
    pub source: CalendarId,
    pub destination: CalendarId,
    pub state: MergeState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeState {
    /// How many events are still to be moved, as of the last look.
    pub left: u32,
    /// Events that couldn't be moved and aren't tried again.
    pub refused: Vec<EventId>,
    /// Set when only events that can't be moved are left. The calendar is then kept.
    pub stuck: Option<StuckEvents>,
}

/// Events that a merge leaves where they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckEvents {
    /// Moving these would send cancellations or decline invitations.
    pub with_others: u32,
    /// The other calendar can't hold these, or refused them.
    pub unsupported: u32,
}

/// An event with its changed occurrences, if it repeats.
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
    /// Every move that isn't complete, oldest first.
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

    /// Starts a merge, or replaces the one of the same calendar.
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

    /// Notes how far a merge is. One that was stopped in the meantime stays stopped.
    pub fn update_merge(&self, source: &CalendarId, state: &MergeState) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE calendar_merges SET json = ?2 WHERE source_id = ?1 AND json <> ?2",
                [source.as_str(), &to_json(state)?],
            )?;
            Ok(())
        })
    }

    /// Returns whether there was one.
    pub fn end_merge(&self, source: &CalendarId) -> Result<bool> {
        self.write(|tx| {
            let sql = "DELETE FROM calendar_merges WHERE source_id = ?1";
            Ok(tx.execute(sql, [source.as_str()])? > 0)
        })
    }

    /// Everything in a calendar, with how many rows couldn't be read. An override without its
    /// series counts as an event of its own.
    pub fn whole_events(&self, calendar: &CalendarId) -> Result<(Vec<WholeEvent>, u32)> {
        self.read(|tx| {
            let count: u32 = tx.query_row(
                "SELECT count(*) FROM events WHERE calendar_id = ?1",
                [calendar.as_str()],
                |row| row.get(0),
            )?;
            // Overrides come last.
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
