//! Repeating events: expanding a series into occurrences, and the three ways to edit one
//! (this event, this and following, all events).
//!
//! - [`expand`] turns a stored event into the occurrences in a window.
//! - [`edit_occurrence`] and [`delete_occurrence`] work out which rows an edit changes.
//! - [`repeat_rule_from_rrule`] and [`repeat_rule_to_rrule`] translate between rule text and
//!   the editor's choices, and [`describe_recurrence`] words the rules it has no choices for.
//!
//! What a series means:
//!
//! - Its occurrences are the union of its rules and extra dates, minus its exclusion rules
//!   and excluded dates. The series start is always the first occurrence, even when no rule
//!   matches it, and it uses up one of a rule's `COUNT`. Exclusions can still remove it.
//! - Wall-clock time stays fixed across daylight saving changes, and `model::to_instant`
//!   decides what a skipped or repeated time means. Rules finer than daily count real time.
//! - An override wins over an exclusion of the same occurrence, because some feeds write
//!   both for an occurrence that was moved.
//!
//! The parts, from the bottom up: `rule` parses a rule, `days` finds the dates it falls on,
//! `slots` turns those into occurrences of a series, and `budget` limits the work.

mod budget;
mod days;
mod edit;
mod frame;
mod repeat;
mod rule;
mod slots;
mod system;
mod wording;

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use jiff::tz::TimeZone;

pub use edit::{EditScope, delete_occurrence, edit_occurrence};
pub use repeat::{repeat_rule_from_rrule, repeat_rule_to_rrule};
pub(crate) use system::{rrule_from_system, rrule_to_system};
pub use wording::describe_recurrence;

use crate::error::{Error, Result};
use crate::model::{
    AllDaySpan, Event, EventStatus, EventTime, Occurrence, OccurrenceKey, Window, Zone,
};
use frame::{Frame, Kind};
use slots::Series;

/// Expands an event into occurrences overlapping `window`, ordered by start time.
///
/// Single events are returned regardless of status so canceled feed events can still be
/// rendered as canceled. Fails with [`Error::InvalidRecurrence`] if a rule is invalid or
/// exceeds the expansion budget.
pub fn expand(
    event: &Event,
    overrides: &[Event],
    window: Window,
    device_zone: &TimeZone,
) -> Result<Vec<Occurrence>> {
    if event.recurrence.is_none() {
        return Ok(expand_single(event, window, device_zone)?
            .into_iter()
            .collect());
    }
    let series = Series::new(event, device_zone)?;
    let (lo, hi) = series.frame.reach(window.start, window.end);
    let (overrides, mut slots) = read_overrides(&series, overrides, Some((lo, hi)))?;
    let real_time = series.counts_real_time();
    let mut occurrences = Vec::new();

    for (slot, row) in overrides.current {
        slots.remove(&slot);
        if row.is_cancelled() {
            continue;
        }
        occurrences.extend(place_override(
            row,
            &event.id,
            series.frame.key(slot)?,
            window,
            device_zone,
        )?);
    }
    for slot in slots {
        let (start, end) = series.frame.instants(slot, real_time, device_zone)?;
        if !window.overlaps(start, end) {
            continue;
        }
        let all_day = match series.frame.kind {
            Kind::AllDay => {
                let first = series.frame.civil(slot)?;
                Some(AllDaySpan {
                    start: first.date(),
                    end: frame::plus(first, series.frame.length)?.date(),
                })
            }
            _ => None,
        };
        occurrences.push(Occurrence {
            event_id: event.id.clone(),
            series_id: Some(event.id.clone()),
            key: series.frame.key(slot)?,
            start,
            end,
            all_day,
            is_override: false,
        });
    }
    occurrences.sort_by(|a, b| (a.start, &a.key).cmp(&(b.start, &b.key)));
    Ok(occurrences)
}

fn expand_single(
    event: &Event,
    window: Window,
    device_zone: &TimeZone,
) -> Result<Option<Occurrence>> {
    if let Some(replaces) = &event.override_of {
        if event.is_cancelled() {
            return Ok(None);
        }
        return place_override(
            event,
            &replaces.series_id,
            replaces.key.clone(),
            window,
            device_zone,
        );
    }
    let frame = Frame::new(&event.time, device_zone)?;
    let mut occurrence = place(event, window, device_zone)?;
    if let Some(occurrence) = &mut occurrence {
        occurrence.key = frame.key(frame.start_slot)?;
    }
    Ok(occurrence)
}

fn place_override(
    row: &Event,
    series_id: &crate::model::EventId,
    key: OccurrenceKey,
    window: Window,
    device_zone: &TimeZone,
) -> Result<Option<Occurrence>> {
    Ok(
        place(row, window, device_zone)?.map(|occurrence| Occurrence {
            series_id: Some(series_id.clone()),
            key,
            is_override: true,
            ..occurrence
        }),
    )
}

/// A row at its own stored time, if that overlaps the window.
fn place(event: &Event, window: Window, device_zone: &TimeZone) -> Result<Option<Occurrence>> {
    let start = event.time.start_instant(device_zone)?;
    let mut end = event.time.end_instant(device_zone)?.max(start);
    let mut all_day = None;
    if let EventTime::AllDay { start: first, .. } = &event.time {
        let frame = Frame::new(&event.time, device_zone)?;
        let span = AllDaySpan {
            start: *first,
            end: frame::plus(frame.start, frame.length)?.date(),
        };
        end = crate::model::to_instant(span.end.at(0, 0, 0, 0), device_zone)?;
        all_day = Some(span);
    }
    Ok(window.overlaps(start, end).then(|| Occurrence {
        event_id: event.id.clone(),
        series_id: None,
        key: OccurrenceKey::Instant(start),
        start,
        end,
        all_day,
        is_override: false,
    }))
}

/// The most override rows one series may have: every occurrence of a daily event changed for
/// more than thirteen years.
const MAX_OVERRIDES: usize = 5_000;

/// The override rows of a series, with the slots their keys name.
struct Overrides<'e> {
    /// Every row, outdated duplicates included.
    rows: Vec<(i64, &'e Event)>,
    /// The override in force for each slot. A feed can hold several revisions of one; the
    /// highest `SEQUENCE` counts, and the later row when they tie.
    current: BTreeMap<i64, &'e Event>,
}

/// Works out which occurrences the overrides replace and, in the same pass over the rules,
/// the slots in `range`.
fn read_overrides<'e>(
    series: &Series<'_>,
    overrides: &'e [Event],
    range: Option<(i64, i64)>,
) -> Result<(Overrides<'e>, BTreeSet<i64>)> {
    if overrides.len() > MAX_OVERRIDES {
        return Err(Error::InvalidRecurrence(format!(
            "more than {MAX_OVERRIDES} changed occurrences"
        )));
    }
    let mut events = Vec::new();
    let mut targets = Vec::new();
    for row in overrides {
        if let Some(replaces) = &row.override_of {
            events.push(row);
            targets.push(series.frame.target(&replaces.key)?);
        }
    }
    let (resolved, slots) = series.resolve_and_expand(&targets, range)?;
    let rows: Vec<_> = resolved.into_iter().zip(events).collect();
    let mut current: BTreeMap<i64, &Event> = BTreeMap::new();
    for (slot, row) in &rows {
        match current.get(slot) {
            Some(other) if other.sequence > row.sequence => {}
            _ => {
                current.insert(*slot, row);
            }
        }
    }
    Ok((Overrides { rows, current }, slots))
}

/// The time of one occurrence as the clock shows it, in the event's own zones: what an
/// editor opened on that occurrence should start from.
pub fn occurrence_time(
    series: &Event,
    overrides: &[Event],
    key: &OccurrenceKey,
    device_zone: &TimeZone,
) -> Result<EventTime> {
    let series = Series::new(series, device_zone)?;
    let slot = series.resolve(series.frame.target(key)?)?;
    match read_overrides(&series, overrides, None)?
        .0
        .current
        .get(&slot)
    {
        Some(row) if row.is_cancelled() => Err(Error::NotFound(format!("occurrence {key}"))),
        Some(row) => Ok(row.time.clone()),
        None if series.has_slot(slot)? => shown_time(&series, slot, device_zone),
        None => Err(Error::NotFound(format!("occurrence {key}"))),
    }
}

/// The displayed start and end of a slot, without looking at overrides.
fn shown_time(series: &Series<'_>, slot: i64, device_zone: &TimeZone) -> Result<EventTime> {
    let start = series.frame.civil(slot)?;
    Ok(match &series.event.time {
        EventTime::AllDay { .. } => EventTime::AllDay {
            start: start.date(),
            end: frame::plus(start, series.frame.length)?.date(),
        },
        EventTime::Timed {
            start_zone,
            end_zone,
            ..
        } => {
            // A floating time shows the same clock reading on every device, so its end must
            // not pick up a daylight saving change of the zone this device happens to be in.
            let end = if *start_zone == Zone::Floating && *end_zone == Zone::Floating {
                frame::plus(start, series.frame.length)?
            } else {
                let real_time = series.counts_real_time();
                let (_, end) = series.frame.instants(slot, real_time, device_zone)?;
                crate::model::to_civil(end, &end_zone.resolve(device_zone)?)
            };
            EventTime::Timed {
                start,
                start_zone: start_zone.clone(),
                end,
                end_zone: end_zone.clone(),
            }
        }
    })
}

/// The span of time a series can touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeriesBounds {
    /// No occurrence starts before this.
    pub start: Timestamp,
    /// No occurrence ends after this. `None` when the series goes on forever.
    pub end: Option<Timestamp>,
}

/// Bounds for finding the series that could have an occurrence in a window without
/// expanding them all. Single events work too.
///
/// The bounds are safe rather than tight. They already include a day of slack at each end
/// for all-day and floating events, whose instants move with the device's zone, so stored
/// bounds stay right wherever the device goes.
pub fn series_bounds(
    event: &Event,
    overrides: &[Event],
    device_zone: &TimeZone,
) -> Result<SeriesBounds> {
    const SLACK: i64 = 26 * 3600;
    let mut start = event.time.start_instant(device_zone)?.as_second();
    let mut end = Some(event.time.end_instant(device_zone)?.as_second().max(start));
    if event.recurrence.is_some() {
        let series = Series::new(event, device_zone)?;
        let mut last = Some(series.frame.start_slot);
        for rule in &series.rules {
            last = match (last, series.last_slot(rule)?) {
                (Some(last), Some(slot)) => Some(last.max(slot)),
                _ => None,
            };
        }
        for slot in &series.extra {
            let (from, _) = series.frame.instants(*slot, false, device_zone)?;
            start = start.min(from.as_second());
            last = last.map(|last| last.max(*slot));
        }
        end = match last {
            Some(last) => {
                // Not every bound is a real slot, so allow for either way of measuring length.
                let clock = series.frame.instants(last, false, device_zone)?.1;
                let real = series.frame.instants(last, true, device_zone)?.1;
                Some(clock.max(real).as_second())
            }
            None => None,
        };
        for row in overrides {
            if row.status == EventStatus::Cancelled {
                continue;
            }
            let from = row.time.start_instant(device_zone)?.as_second();
            let to = row.time.end_instant(device_zone)?.as_second().max(from);
            start = start.min(from);
            end = end.map(|end| end.max(to));
        }
    }
    let clamp = |second: i64| {
        Timestamp::from_second(second).unwrap_or(if second < 0 {
            Timestamp::MIN
        } else {
            Timestamp::MAX
        })
    };
    Ok(SeriesBounds {
        start: clamp(start.saturating_sub(SLACK)),
        end: end.map(|end| clamp(end.saturating_add(SLACK))),
    })
}
