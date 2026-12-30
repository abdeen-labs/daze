//! Working out what to tell the system's store for an edit or a deletion.
//!
//! EventKit has two spans, "this event" and "this and future events", and Daze has three
//! scopes. They map like this:
//!
//! | Scope | Regular occurrence | Occurrence changed on its own |
//! |---|---|---|
//! | This event | it, this event | it, this event |
//! | This and following | it, future events | it, this event; then the next regular one, future events |
//! | All events | the first one, future events | it, this event; then the first one, future events |
//!
//! Three things follow from that:
//!
//! - **Only what the user changed is written.** An edit made on one occurrence and saved on
//!   another must not carry the first one's date or its own title along, and fields that Daze
//!   doesn't show (a place on the map, travel time, alarms) stay as they are.
//! - **A changed occurrence is never saved with "future events"**, because since iOS 16 that
//!   gives its content to all that follow.
//! - **Times are moved, not copied.** Dragging the tenth occurrence an hour later moves the
//!   first one an hour later on its own day. [`recur::edit_occurrence`] works that out, and
//!   the repeat rule that goes with it: a Monday series moved to Tuesday has to repeat on
//!   Tuesdays, and EventKit doesn't see to that.

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, ToSpan};

use super::ICloudProvider;
use super::read::{Found, out_of_range};
use crate::error::{Error, Result};
use crate::model::{
    Availability, Event, EventAlerts, EventTime, OccurrenceKey, Recurrence, Zone, to_civil,
};
use crate::platform::{SystemChange, SystemEdit, SystemRemoval, SystemSpan};
use crate::provider::{Located, SaveRequest, SaveTarget, WriteContext, stored};
use crate::recur::{self, EditScope, rrule_to_system};
use crate::store::LiveAlerts;

/// What to write, in order.
pub(super) struct SavePlan {
    pub edits: Vec<SystemEdit>,
    /// Which edit is for the event that has the saved content.
    pub main: usize,
}

impl ICloudProvider {
    pub(super) fn plan_new(&self, request: &SaveRequest<'_>) -> Result<SavePlan> {
        let zone = request.context.device_zone;
        let event = stored::with_first_match(request.event, zone)?;
        let mut changes = vec![
            SystemChange::Calendar(self.system_id(&request.calendar.id)?),
            SystemChange::Title(event.title.clone()),
            time_change(&event.time, zone)?,
        ];
        for (value, change) in [
            (&event.location, SystemChange::Location as fn(_) -> _),
            (&event.notes, SystemChange::Notes),
            (&event.url, SystemChange::Url),
        ] {
            if value.is_some() {
                changes.push(change(value.clone()));
            }
        }
        if event.availability == Availability::Free && request.calendar.capabilities.availability {
            changes.push(SystemChange::IsFree(true));
        }
        if event.recurrence.is_some() {
            changes.push(rule_change(event.recurrence.as_ref(), &event.time, zone)?);
        }
        Ok(SavePlan {
            edits: vec![SystemEdit {
                target: None,
                span: SystemSpan::ThisEvent,
                changes,
            }],
            main: 0,
        })
    }

    /// The plan has no edits when nothing changes as far as the store is concerned.
    pub(super) fn plan_change(
        &self,
        request: &SaveRequest<'_>,
        target: &SaveTarget<'_>,
        found: &Found,
    ) -> Result<SavePlan> {
        let zone = request.context.device_zone;
        let located = target.located;
        let content = if target.only_time {
            Vec::new()
        } else {
            content_changes(&located.event, request.event)
        };
        let calendar = request
            .move_to
            .map(|id| self.system_id(id).map(SystemChange::Calendar))
            .transpose()?;

        let Some(series) = &located.series else {
            let event = stored::with_first_match(request.event, zone)?;
            let mut changes = content;
            changes.extend(calendar);
            if event.time != located.time {
                changes.push(time_change(&event.time, zone)?);
            }
            let mut span = SystemSpan::ThisEvent;
            if event.recurrence.is_some() {
                changes.push(rule_change(event.recurrence.as_ref(), &event.time, zone)?);
                span = SystemSpan::FutureEvents;
            }
            return Ok(SavePlan::one(found, span, changes));
        };

        let edited_time = &request.event.time;
        let mut own_changes = content.clone();
        if *edited_time != located.time {
            own_changes.push(time_change(edited_time, zone)?);
        }
        if target.scope == EditScope::ThisEvent {
            if calendar.is_some() {
                return Err(stored::occurrence_cant_move());
            }
            return Ok(SavePlan::one(found, SystemSpan::ThisEvent, own_changes));
        }

        let new_rule = request.event.recurrence != series.recurrence;
        let new_time = *edited_time != located.time;
        let mut changes = content.clone();
        changes.extend(calendar);
        if changes.is_empty() && !new_rule && !new_time {
            return Ok(SavePlan::nothing());
        }

        // Occurrences changed on their own keep their content and only take the edit.
        let mut leading = Vec::new();
        if found.is_detached {
            leading.push(edit(found, SystemSpan::ThisEvent, own_changes.clone()));
        }
        let anchor = match target.scope {
            EditScope::AllEvents => {
                let first = self.first(found)?.ok_or_else(|| {
                    Error::NotFound(format!("the first occurrence of {}", series.id))
                })?;
                if !first.is_detached {
                    Some(first)
                } else {
                    if first.reference != found.reference {
                        let mut own = content.clone();
                        let time = shift_like(first.time(), &located.time, edited_time)?;
                        if time != *first.time() {
                            own.push(time_change(&time, zone)?);
                        }
                        leading.push(edit(&first, SystemSpan::ThisEvent, own));
                    }
                    self.next_regular(&first)?
                }
            }
            _ if found.is_detached => self.next_regular(found)?,
            _ => Some(found.clone()),
        };
        let Some(anchor) = anchor else {
            // Nothing regular is left to take the edit. A new rule can then only go on the
            // occurrence itself.
            if new_rule && let Some(last) = leading.last_mut() {
                last.span = SystemSpan::FutureEvents;
                last.changes.push(rule_change(
                    request.event.recurrence.as_ref(),
                    edited_time,
                    zone,
                )?);
            }
            leading.retain(|edit| !edit.changes.is_empty());
            return Ok(SavePlan {
                main: leading.len().saturating_sub(1),
                edits: leading,
            });
        };

        if new_rule || new_time {
            let (time, rule) = self.reshape(request, target, found, &anchor, new_rule)?;
            if time != *anchor.time() {
                changes.push(time_change(&time, zone)?);
            }
            if let Some(rule) = rule {
                changes.push(rule_change(rule.as_ref(), &time, zone)?);
            }
        }
        leading.push(edit(&anchor, SystemSpan::FutureEvents, changes));
        leading.retain(|edit| !edit.changes.is_empty());
        Ok(SavePlan {
            main: leading.len().saturating_sub(1),
            edits: leading,
        })
    }

    /// The time the anchor of a wider edit gets, and the rule if it has to change.
    fn reshape(
        &self,
        request: &SaveRequest<'_>,
        target: &SaveTarget<'_>,
        found: &Found,
        anchor: &Found,
        new_rule: bool,
    ) -> Result<(EventTime, Option<Option<Recurrence>>)> {
        let zone = request.context.device_zone;
        let (before, after) = (&target.located.time, &request.event.time);
        // Following an occurrence that was changed on its own, the split is at the next
        // regular one, and that is where a count has to be counted from.
        let moved_split = found.is_detached && target.scope == EditScope::ThisAndFollowing;
        let (key, shown, edited_time, overrides) = if moved_split {
            let time = shift_like(anchor.time(), before, after)?;
            (anchor.key(), anchor.time(), time, Vec::new())
        } else {
            let overrides = if found.is_detached {
                vec![target.located.event.clone()]
            } else {
                Vec::new()
            };
            (found.key(), before, after.clone(), overrides)
        };

        let first = match target.scope {
            EditScope::AllEvents => anchor.clone(),
            // A series' own first occurrence says what its count and interval start from.
            _ => self.first(found)?.unwrap_or_else(|| anchor.clone()),
        };
        let mut series = Event::new(request.calendar.id.clone(), "", first.scheduled_time(zone)?);
        series.recurrence = target
            .located
            .series
            .as_ref()
            .and_then(|series| series.recurrence.clone());
        let outcome = |time: &EventTime, recurrence: &Option<Recurrence>| {
            let mut edited = series.clone();
            edited.time = time.clone();
            edited.recurrence = recurrence.clone();
            let changes =
                recur::edit_occurrence(&series, &overrides, key, target.scope, &edited, zone)?;
            // A split leaves a shortened original under the old ID.
            let rows = || changes.upsert.iter().filter(|row| !row.is_override());
            rows()
                .find(|row| row.id != series.id)
                .or_else(|| rows().next())
                .cloned()
                .ok_or_else(|| Error::Other("an edit changed nothing".to_string()))
        };
        let result = outcome(&edited_time, &request.event.recurrence);
        let same_day = clock(before).0.date() == clock(after).0.date();
        let row = match result {
            Ok(row) => row,
            // The store has an occurrence where Daze's reading of the rule has none. The
            // rule can stay as it is as long as the days do.
            Err(Error::NotFound(_)) if !new_rule && same_day => {
                return Ok((shift_like(anchor.time(), before, after)?, None));
            }
            Err(error) => return Err(error),
        };
        // Splitting alone also rewrites a count, which the store does by itself. Only what
        // the edit adds to that has to be written.
        let untouched = outcome(shown, &series.recurrence)?;
        let rules = |row: &Event| row.recurrence.as_ref().map(|r| r.rules.clone());
        let rule = (new_rule || rules(&row) != rules(&untouched)).then_some(row.recurrence);
        Ok((row.time, rule))
    }

    pub(super) fn plan_delete(
        &self,
        located: &Located,
        found: &Found,
        scope: EditScope,
    ) -> Result<Vec<SystemRemoval>> {
        let removal = |found: &Found, span| SystemRemoval {
            target: found.reference.clone(),
            span,
        };
        let single = located.series.is_none() || scope == EditScope::ThisEvent;
        if single {
            return Ok(vec![removal(found, SystemSpan::ThisEvent)]);
        }
        let start = match scope {
            EditScope::AllEvents => self
                .first(found)?
                .ok_or_else(|| Error::NotFound(format!("event {}", located.event.id)))?,
            _ => found.clone(),
        };
        let mut removals = Vec::new();
        if found.is_detached {
            removals.push(removal(found, SystemSpan::ThisEvent));
        }
        if start.is_detached {
            if start.reference != found.reference {
                removals.push(removal(&start, SystemSpan::ThisEvent));
            }
            if let Some(next) = self.next_regular(&start)? {
                removals.push(removal(&next, SystemSpan::FutureEvents));
            }
        } else {
            removals.push(removal(&start, SystemSpan::FutureEvents));
        }
        Ok(removals)
    }
}

impl SavePlan {
    fn nothing() -> Self {
        Self {
            edits: Vec::new(),
            main: 0,
        }
    }

    fn one(found: &Found, span: SystemSpan, changes: Vec<SystemChange>) -> Self {
        let mut plan = Self::nothing();
        if !changes.is_empty() {
            plan.edits.push(edit(found, span, changes));
        }
        plan
    }
}

fn edit(found: &Found, span: SystemSpan, changes: Vec<SystemChange>) -> SystemEdit {
    SystemEdit {
        target: Some(found.reference.clone()),
        span,
        changes,
    }
}

fn content_changes(before: &Event, after: &Event) -> Vec<SystemChange> {
    let mut changes = Vec::new();
    if before.title != after.title {
        changes.push(SystemChange::Title(after.title.clone()));
    }
    if before.location != after.location {
        changes.push(SystemChange::Location(after.location.clone()));
    }
    if before.notes != after.notes {
        changes.push(SystemChange::Notes(after.notes.clone()));
    }
    if before.url != after.url {
        changes.push(SystemChange::Url(after.url.clone()));
    }
    if before.availability != after.availability {
        changes.push(SystemChange::IsFree(
            after.availability == Availability::Free,
        ));
    }
    changes
}

fn time_change(time: &EventTime, device_zone: &TimeZone) -> Result<SystemChange> {
    let start = time.start_instant(device_zone)?;
    let end = time.end_instant(device_zone)?;
    let second = SignedDuration::from_secs(1);
    Ok(SystemChange::Time {
        start,
        end: if time.is_all_day() {
            end.checked_sub(second).map_err(out_of_range)?
        } else {
            end.max(start)
        },
        all_day: time.is_all_day(),
        // The store has one zone for each event. An end in another zone keeps its moment.
        time_zone: match time.start_zone() {
            Zone::Named(name) => Some(name.clone()),
            Zone::Floating => None,
        },
    })
}

fn rule_change(
    recurrence: Option<&Recurrence>,
    time: &EventTime,
    device_zone: &TimeZone,
) -> Result<SystemChange> {
    let Some(recurrence) = recurrence else {
        return Ok(SystemChange::Rule(None));
    };
    let [rule] = recurrence.rules.as_slice() else {
        return Err(Error::InvalidRecurrence(
            "an iCloud event can only have one repeat rule".to_string(),
        ));
    };
    let rule = rrule_to_system(rule, time, device_zone)?;
    Ok(SystemChange::Rule(Some(rule)))
}

fn clock(time: &EventTime) -> (DateTime, DateTime) {
    match time {
        EventTime::AllDay { start, end } => (start.at(0, 0, 0, 0), end.at(0, 0, 0, 0)),
        EventTime::Timed { start, end, .. } => (*start, *end),
    }
}

/// Changes `time` the way `before` was changed into `after`.
fn shift_like(time: &EventTime, before: &EventTime, after: &EventTime) -> Result<EventTime> {
    if before == after {
        return Ok(time.clone());
    }
    let plus = |civil: DateTime, by| civil.checked_add(by).map_err(out_of_range);
    let ((start, end), (old_start, old_end), (new_start, new_end)) =
        (clock(time), clock(before), clock(after));
    let same_kind =
        time.is_all_day() == after.is_all_day() && before.is_all_day() == after.is_all_day();
    let (start, end) = if same_kind {
        let start = plus(start, new_start.duration_since(old_start))?;
        let end = plus(end, new_end.duration_since(old_end))?;
        (start, end.max(start))
    } else {
        let days = days_between(old_start.date(), new_start.date());
        let day = start
            .date()
            .checked_add(days.days())
            .map_err(out_of_range)?;
        let start = day.to_datetime(new_start.time());
        (start, plus(start, new_end.duration_since(new_start))?)
    };
    Ok(match after {
        EventTime::AllDay { .. } => EventTime::AllDay {
            start: start.date(),
            end: end.date().max(start.date().saturating_add(1.day())),
        },
        EventTime::Timed {
            start_zone,
            end_zone,
            ..
        } => {
            let same_zone = before.start_zone() == start_zone && same_kind;
            let zone = |new: &Zone| if same_zone { time.start_zone() } else { new }.clone();
            EventTime::Timed {
                start,
                start_zone: zone(start_zone),
                end,
                end_zone: zone(end_zone),
            }
        }
    })
}

fn days_between(from: Date, to: Date) -> i64 {
    to.duration_since(from).as_hours() / 24
}

/// Where the occurrence `key` names went when its series was moved.
fn moved_key(
    key: &OccurrenceKey,
    before: &EventTime,
    after: &EventTime,
    device_zone: &TimeZone,
) -> Result<OccurrenceKey> {
    let start = match key {
        OccurrenceKey::Date(date) => date.at(0, 0, 0, 0),
        OccurrenceKey::Floating(civil) => *civil,
        OccurrenceKey::Instant(at) => to_civil(*at, &before.start_zone().resolve(device_zone)?),
    };
    let time = if before.is_all_day() {
        EventTime::AllDay {
            start: start.date(),
            end: start.date().saturating_add(1.day()),
        }
    } else {
        EventTime::Timed {
            start,
            start_zone: before.start_zone().clone(),
            end: start,
            end_zone: before.start_zone().clone(),
        }
    };
    stored::start_key(&shift_like(&time, before, after)?, device_zone)
}

/// Brings the alerts Daze keeps for an event in line with a saved edit. Returns what the
/// event has now, and what a series split off from it has.
pub(super) fn follow_edit(
    alerts: &LiveAlerts,
    request: &SaveRequest<'_>,
    target: &SaveTarget<'_>,
    is_split: bool,
) -> Result<(LiveAlerts, LiveAlerts)> {
    let WriteContext { device_zone, .. } = request.context;
    let located = target.located;
    let key = &located.occurrence.key;
    let mut kept = alerts.clone();
    let mut split = LiveAlerts::default();
    let edited = match &request.event.alerts {
        EventAlerts::Inherit => None,
        EventAlerts::Custom(specs) => Some(specs.clone()),
    };
    // The located event has the alerts that apply to it, wherever they were set.
    let is_new = !target.only_time && request.event.alerts != located.event.alerts;

    if located.series.is_none() {
        if is_new {
            kept.all = edited;
        }
        return Ok((kept, split));
    }
    if target.scope == EditScope::ThisEvent {
        if is_new {
            kept.one.retain(|(at, _)| at != key);
            kept.one.extend(edited.map(|specs| (key.clone(), specs)));
        }
        return Ok((kept, split));
    }

    let (before, after) = (&located.time, &request.event.time);
    let follows = target.scope == EditScope::ThisAndFollowing;
    let in_scope = |at: &OccurrenceKey| !follows || at >= key;
    let new_key = moved_key(key, before, after, device_zone)?;
    let effective = kept.of_series(key).cloned();
    if before != after || is_split {
        let mut moved = LiveAlerts::default();
        let (inside, outside) = kept.one.into_iter().partition(|(at, _)| in_scope(at));
        kept.one = outside;
        moved.one = inside;
        let (inside, outside) = kept.from.into_iter().partition(|(at, _)| in_scope(at));
        kept.from = outside;
        moved.from = inside;
        for (at, _) in &mut moved.one {
            *at = moved_key(at, before, after, device_zone)?;
        }
        for (at, _) in &mut moved.from {
            *at = moved_key(at, before, after, device_zone)?;
        }
        if is_split {
            moved.all = effective;
            split = moved;
        } else {
            kept.one.extend(moved.one);
            kept.from.extend(moved.from);
        }
    }
    if is_new {
        let owner = if is_split { &mut split } else { &mut kept };
        owner.one.retain(|(at, _)| *at != new_key);
        if is_split || !follows {
            owner.all = edited;
            owner.from.clear();
        } else {
            owner.from.retain(|(at, _)| *at < new_key);
            owner.from.push((new_key, edited));
        }
    }
    kept.from.sort_by(|a, b| a.0.cmp(&b.0));
    Ok((kept, split))
}

/// The same for a deletion that leaves something of the series.
pub(super) fn follow_delete(
    alerts: &LiveAlerts,
    key: &OccurrenceKey,
    scope: EditScope,
) -> LiveAlerts {
    let mut kept = alerts.clone();
    let is_gone = |at: &OccurrenceKey| match scope {
        EditScope::ThisEvent => at == key,
        _ => at >= key,
    };
    kept.one.retain(|(at, _)| !is_gone(at));
    if scope != EditScope::ThisEvent {
        kept.from.retain(|(at, _)| !is_gone(at));
    }
    kept
}
