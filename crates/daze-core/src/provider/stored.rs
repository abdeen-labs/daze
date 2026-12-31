//! What the store-backed sources share: reading occurrences out of the device database, and
//! working out which rows an edit changes.

use std::collections::HashMap;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use super::{Everything, Located, SaveRequest, SaveTarget, WriteContext};
use crate::error::{DraftField, Error, Result};
use crate::model::{
    AllDaySpan, CalendarId, Changes, Event, EventId, EventTime, Occurrence, OccurrenceKey,
    OverrideOf, Recurrence, Window, Zone,
};
use crate::recur::{self, EditScope};
use crate::store::{Store, TextFilter, WholeEvent};

/// Calls `found` for every non-canceled occurrence overlapping `window`, along with the
/// event supplying its content and its parent series (if repeating). Events that fail
/// recurrence expansion are passed to `failed` instead of aborting the query. `filter` limits
/// the events as in [`Store::matching_events_in_range`].
pub fn for_each_occurrence(
    store: &Store,
    calendars: &[CalendarId],
    window: Window,
    filter: Option<&TextFilter<'_>>,
    device_zone: &TimeZone,
    found: &mut dyn FnMut(&Occurrence, &Event, Option<&Event>),
    failed: &mut dyn FnMut(&Event, &Error),
) -> Result<()> {
    let stored = store.matching_events_in_range(window, Some(calendars), filter)?;
    for mut event in stored.singles.into_iter().chain(stored.orphan_overrides) {
        if event.is_cancelled() {
            continue;
        }
        if event.is_override() {
            // A stray repeat rule on an override means nothing.
            event.recurrence = None;
        }
        match recur::expand(&event, &[], window, device_zone) {
            Ok(occurrences) => {
                for occurrence in &occurrences {
                    found(occurrence, &event, None);
                }
            }
            Err(error) => failed(&event, &error),
        }
    }
    for series in stored.series {
        let (event, overrides) = (series.event, series.overrides);
        if event.is_cancelled() {
            continue;
        }
        let occurrences = match recur::expand(&event, &overrides, window, device_zone) {
            Ok(occurrences) => occurrences,
            Err(error) => {
                failed(&event, &error);
                continue;
            }
        };
        let by_id: HashMap<&EventId, &Event> = overrides.iter().map(|row| (&row.id, row)).collect();
        for occurrence in &occurrences {
            let content = by_id.get(&occurrence.event_id).copied().unwrap_or(&event);
            found(occurrence, content, Some(&event));
        }
    }
    Ok(())
}

/// Finds one occurrence by its event (a single event, a series or an override) and key.
/// `None` when the event isn't in the database; [`Error::NotFound`] when the event is there
/// but no longer has that occurrence. An event that doesn't repeat is found whatever the key,
/// since it has only one occurrence and moving it changes its key.
pub fn locate(
    store: &Store,
    event_id: &EventId,
    key: Option<&OccurrenceKey>,
    device_zone: &TimeZone,
) -> Result<Option<Located>> {
    let Some(mut row) = store.event(event_id)? else {
        return Ok(None);
    };
    let series = match &row.override_of {
        Some(of) => store
            .event(&of.series_id)?
            .filter(|series| series.is_series() && series.calendar_id == row.calendar_id),
        None if row.is_series() => Some(row.clone()),
        None => None,
    };
    let Some(series) = series else {
        row.recurrence = None;
        let everything = Window::new(Timestamp::MIN, Timestamp::MAX);
        let occurrence = recur::expand(&row, &[], everything, device_zone)?
            .pop()
            .ok_or_else(|| Error::NotFound(format!("event {event_id}")))?;
        return Ok(Some(Located {
            occurrence,
            time: row.time.clone(),
            event: row,
            series: None,
            overrides: Vec::new(),
        }));
    };

    let key = match (key, &row.override_of) {
        (Some(key), _) => key.clone(),
        (None, Some(of)) => of.key.clone(),
        (None, None) => {
            return Err(Error::InvalidData(format!(
                "event {event_id} repeats, so its occurrence has to be named"
            )));
        }
    };
    let overrides = store.overrides(&series.calendar_id, &series.id)?;
    let time = recur::occurrence_time(&series, &overrides, &key, device_zone)?;
    let occurrence = occurrence_at(&series, &overrides, &key, &time, device_zone)?;
    let event = overrides
        .iter()
        .find(|row| row.id == occurrence.event_id)
        .unwrap_or(&series)
        .clone();
    Ok(Some(Located {
        occurrence,
        time,
        event,
        series: Some(series),
        overrides,
    }))
}

/// See [`CalendarProvider::everything`](super::CalendarProvider::everything).
pub fn everything(
    store: &Store,
    calendar: &CalendarId,
    device_zone: &TimeZone,
) -> Result<Everything> {
    let (whole, mut unreadable) = store.whole_events(calendar)?;
    let mut events = Vec::with_capacity(whole.len());
    for whole in whole {
        // What is left of an event that was deleted shows nothing.
        if whole.event.is_cancelled() {
            continue;
        }
        match locate_whole(whole, device_zone) {
            Ok(located) => events.push(located),
            Err(_) => unreadable += 1,
        }
    }
    Ok(Everything { events, unreadable })
}

/// The event at its start. A series is taken to have an occurrence there, which is enough to
/// change or delete all of it.
pub fn locate_whole(whole: WholeEvent, device_zone: &TimeZone) -> Result<Located> {
    let WholeEvent {
        mut event,
        overrides,
    } = whole;
    if event.is_override() {
        event.recurrence = None;
    }
    let time = event.time.clone();
    let start = time.start_instant(device_zone)?;
    let end = time.end_instant(device_zone)?;
    let all_day = match &time {
        EventTime::AllDay { start, end } => Some(AllDaySpan {
            start: *start,
            end: *end,
        }),
        EventTime::Timed { .. } => None,
    };
    let is_series = event.is_series();
    Ok(Located {
        occurrence: Occurrence {
            event_id: event.id.clone(),
            series_id: is_series.then(|| event.id.clone()),
            key: start_key(&time, device_zone)?,
            start,
            end: end.max(start),
            all_day,
            is_override: false,
        },
        time,
        series: is_series.then(|| event.clone()),
        event,
        overrides,
    })
}

/// The occurrence a series has under a key, given the time it shows.
fn occurrence_at(
    series: &Event,
    overrides: &[Event],
    key: &OccurrenceKey,
    time: &EventTime,
    device_zone: &TimeZone,
) -> Result<Occurrence> {
    // The time on the clock is ambiguous on a night the clocks go back, and the key of an
    // occurrence that hasn't moved is exact. Between them they find either.
    let mut starts = vec![time.start_instant(device_zone)?];
    if let OccurrenceKey::Instant(instant) = key {
        starts.push(*instant);
    }
    let second = SignedDuration::from_secs(1);
    let out_of_range = |e: jiff::Error| Error::InvalidTime(e.to_string());
    for start in starts {
        let window = Window::new(
            start.checked_sub(second).map_err(out_of_range)?,
            start.checked_add(second).map_err(out_of_range)?,
        );
        let found = recur::expand(series, overrides, window, device_zone)?
            .into_iter()
            .find(|occurrence| occurrence.key == *key);
        if let Some(occurrence) = found {
            return Ok(occurrence);
        }
    }
    Err(Error::NotFound(format!("occurrence {key}")))
}

/// The rows a save changes.
#[derive(Debug, Clone, PartialEq)]
pub struct SavePlan {
    pub changes: Changes,
    /// The event that has the saved content.
    pub saved: EventId,
}

pub fn plan_save(request: &SaveRequest<'_>) -> Result<SavePlan> {
    let WriteContext {
        device_zone, now, ..
    } = request.context;
    let mut plan = match &request.target {
        None => create(request.event, device_zone)?,
        Some(target) => match &target.located.series {
            None => change_single(request.event, &target.located.event, device_zone)?,
            Some(series) => {
                if request.move_to.is_some() && target.scope == EditScope::ThisEvent {
                    return Err(occurrence_cant_move());
                }
                change_series(request.event, series, target, device_zone)?
            }
        },
    };
    for row in &mut plan.changes.upsert {
        row.updated_at = Some(now);
        row.created_at.get_or_insert(now);
    }
    Ok(plan)
}

pub fn plan_delete(
    target: &Located,
    scope: EditScope,
    context: &WriteContext<'_>,
) -> Result<Changes> {
    match &target.series {
        None => Ok(Changes {
            upsert: Vec::new(),
            delete: vec![target.event.id.clone()],
        }),
        Some(series) => recur::delete_occurrence(
            series,
            &target.overrides,
            &target.occurrence.key,
            scope,
            context.device_zone,
        ),
    }
}

pub(crate) fn occurrence_cant_move() -> Error {
    Error::InvalidDraft {
        field: DraftField::Calendar,
        message: "cannot move a single occurrence to another calendar without its series"
            .to_string(),
    }
}

fn create(event: &Event, device_zone: &TimeZone) -> Result<SavePlan> {
    let mut row = with_first_match(event, device_zone)?;
    row.sequence = 0;
    Ok(save_one(row))
}

fn change_single(edited: &Event, stored: &Event, device_zone: &TimeZone) -> Result<SavePlan> {
    let mut row = with_first_match(edited, device_zone)?;
    row.sequence = stored.sequence + 1;
    Ok(save_one(row))
}

fn save_one(row: Event) -> SavePlan {
    SavePlan {
        saved: row.id.clone(),
        changes: Changes {
            upsert: vec![row],
            delete: Vec::new(),
        },
    }
}

/// An event that starts to repeat begins on the first date its rule falls on: "every
/// Tuesday" entered on a Monday has no Monday occurrence. `recur` does this whenever a series
/// gets a new rule, so the event is treated as a series that so far has only its start.
pub(super) fn with_first_match(event: &Event, device_zone: &TimeZone) -> Result<Event> {
    if event.recurrence.is_none() {
        return Ok(event.clone());
    }
    let mut once = event.clone();
    once.recurrence = Some(Recurrence::default());
    let key = start_key(&event.time, device_zone)?;
    recur::edit_occurrence(&once, &[], &key, EditScope::AllEvents, event, device_zone)?
        .upsert
        .pop()
        .ok_or_else(|| Error::Other("a new series came out empty".to_string()))
}

fn change_series(
    edited: &Event,
    series: &Event,
    target: &SaveTarget<'_>,
    device_zone: &TimeZone,
) -> Result<SavePlan> {
    let located = target.located;
    let mut changes = recur::edit_occurrence(
        series,
        &located.overrides,
        &located.occurrence.key,
        target.scope,
        edited,
        device_zone,
    )?;
    // The wider scopes give the content to the series itself, or to the new series that a
    // split makes. The shortened original keeps the old ID.
    let saved = changes
        .upsert
        .iter()
        .filter(|row| target.scope == EditScope::ThisEvent || !row.is_override())
        .find(|row| row.id != series.id)
        .or_else(|| changes.upsert.iter().find(|row| row.id == series.id))
        .cloned()
        .ok_or_else(|| Error::Other("an edit changed nothing".to_string()))?;
    if target.only_time && target.scope != EditScope::ThisEvent && located.event.is_override() {
        keep_content(
            &mut changes,
            &located.event,
            &saved,
            &edited.time,
            device_zone,
        )?;
    }
    Ok(SavePlan {
        saved: saved.id,
        changes,
    })
}

/// Dragging a series by an occurrence that has a title or notes of its own must not wipe
/// them. `recur` takes the edited content as meant for every occurrence, so the override
/// comes back with the series' content, or not at all when its time is regular again.
fn keep_content(
    changes: &mut Changes,
    before: &Event,
    series: &Event,
    time: &EventTime,
    device_zone: &TimeZone,
) -> Result<()> {
    if let Some(row) = changes.upsert.iter_mut().find(|row| row.id == before.id) {
        *row = Event {
            uid: row.uid.clone(),
            remote_id: row.remote_id.clone(),
            etag: row.etag.clone(),
            sequence: row.sequence,
            time: row.time.clone(),
            override_of: row.override_of.clone(),
            ..before.clone()
        };
        return Ok(());
    }
    if series.is_series() && changes.delete.contains(&before.id) {
        changes.delete.retain(|id| *id != before.id);
        let is_split = before
            .override_of
            .as_ref()
            .is_some_and(|of| of.series_id != series.id);
        changes.upsert.push(Event {
            uid: series.uid.clone(),
            remote_id: before.remote_id.clone().filter(|_| !is_split),
            etag: before.etag.clone().filter(|_| !is_split),
            sequence: before.sequence + 1,
            time: time.clone(),
            override_of: Some(OverrideOf {
                series_id: series.id.clone(),
                key: start_key(time, device_zone)?,
            }),
            ..before.clone()
        });
    }
    Ok(())
}

/// The key of an occurrence that is where its rule put it.
pub(super) fn start_key(time: &EventTime, device_zone: &TimeZone) -> Result<OccurrenceKey> {
    let invalid = |e: jiff::Error| Error::InvalidTime(e.to_string());
    Ok(match time {
        EventTime::AllDay { start, .. } => OccurrenceKey::Date(*start),
        EventTime::Timed {
            start,
            start_zone: Zone::Floating,
            ..
        } => OccurrenceKey::Floating(start.with().subsec_nanosecond(0).build().map_err(invalid)?),
        // Keys are whole seconds.
        EventTime::Timed { .. } => OccurrenceKey::Instant(
            Timestamp::from_second(time.start_instant(device_zone)?.as_second())
                .map_err(invalid)?,
        ),
    })
}
