//! Editing and deleting occurrences of a series.
//!
//! Nothing here touches stored rows. Each function returns the [`Changes`] that turn the old
//! rows into the new ones, and these always hold: overrides share the `uid` of the series
//! they name, no override is left without its series, and `sequence` goes up on every
//! existing row that changes.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, ToSpan};

use super::frame::{Frame, Kind, Target, plus};
use super::repeat::{by_day_text, month_position};
use super::rule::{ByDay, Freq, Rule, WEEKDAY_CODES, rewrite};
use super::slots::Series;
use super::{read_overrides, shown_time};
use crate::error::{Error, Result};
use crate::model::{
    Changes, Event, EventId, EventTime, OccurrenceKey, OverrideOf, Recurrence, Zone,
};

/// Which occurrences an edit applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditScope {
    ThisEvent,
    ThisAndFollowing,
    AllEvents,
}

const YEAR: i64 = 366 * 86_400;

fn unsupported(why: &str) -> Error {
    Error::InvalidRecurrence(why.to_string())
}

/// Apply an edit to one occurrence of a series. `edited` describes that occurrence as the
/// user wants it: its content, and its `time` (the new time of *this* occurrence, on the
/// clock, starting from what [`super::occurrence_time`] gives). For the two wider scopes
/// `edited.recurrence` is the rule the user wants from here on, or `None` to stop repeating.
///
/// For the wider scopes:
///
/// - Only the rules of `edited.recurrence` are used. Extra and excluded dates always come
///   from `series`, because no editor shows them.
/// - A rule left as it was follows a move: a Monday series moved to Tuesday repeats on
///   Tuesdays. Rules that can't follow (several month days, `BYSETPOS` and the like) make
///   the edit fail with [`Error::InvalidRecurrence`].
/// - A `COUNT` left as it was still means the total, so a series split after 4 of 10 goes on
///   for 6. A changed `COUNT` counts from this occurrence.
/// - When the user picks a new pattern that this start doesn't match, the series starts at
///   the pattern's first match instead of keeping a stray first occurrence.
/// - A detached occurrence keeps its custom time; the series shifts only by the delta made
///   in this edit.
pub fn edit_occurrence(
    series: &Event,
    overrides: &[Event],
    key: &OccurrenceKey,
    scope: EditScope,
    edited: &Event,
    device_zone: &TimeZone,
) -> Result<Changes> {
    edited.time.validate(device_zone)?;
    let context = Context::new(series, overrides, key, device_zone)?;
    match scope {
        EditScope::ThisEvent => context.edit_this(edited),
        EditScope::AllEvents => context.reshape(edited, false),
        EditScope::ThisAndFollowing => match context.head()? {
            None => context.reshape(edited, false),
            Some(head) => {
                let mut changes = context.reshape(edited, true)?;
                changes.upsert.insert(0, head);
                Ok(changes)
            }
        },
    }
}

/// Delete one occurrence of a series, it and everything after it, or the whole series.
/// The series row itself is deleted when no occurrence would be left.
pub fn delete_occurrence(
    series: &Event,
    overrides: &[Event],
    key: &OccurrenceKey,
    scope: EditScope,
    device_zone: &TimeZone,
) -> Result<Changes> {
    let whole_series = Changes {
        upsert: Vec::new(),
        delete: vec![series.id.clone()],
    };
    if scope == EditScope::AllEvents {
        return Ok(whole_series);
    }
    let context = Context::new(series, overrides, key, device_zone)?;
    let slot = context.slot;
    let (remaining, delete) = match scope {
        EditScope::ThisEvent => {
            let mut row = series.clone();
            row.sequence += 1;
            if let Some(recurrence) = &mut row.recurrence {
                let key = context.series.frame.key(slot)?;
                if !recurrence.excluded_dates.contains(&key) {
                    recurrence.excluded_dates.push(key);
                }
            }
            (Some(row), context.rows(|at| at == slot))
        }
        _ => (context.head()?, context.rows(|at| at >= slot)),
    };
    let Some(row) = remaining else {
        return Ok(whole_series);
    };
    let kept: Vec<Event> = overrides
        .iter()
        .filter(|row| !delete.contains(&row.id))
        .cloned()
        .collect();
    if !has_occurrences(&row, &kept, device_zone)? {
        return Ok(whole_series);
    }
    Ok(Changes {
        upsert: vec![row],
        delete,
    })
}

/// Whether anything of a series is left to show.
fn has_occurrences(event: &Event, overrides: &[Event], device_zone: &TimeZone) -> Result<bool> {
    let series = Series::new(event, device_zone)?;
    let current = read_overrides(&series, overrides, None)?.0.current;
    if current.values().any(|row| !row.is_cancelled()) {
        return Ok(true);
    }
    // Look further and further out, so an endless series answers at once.
    let start = series
        .extra
        .iter()
        .copied()
        .fold(series.frame.start_slot, i64::min);
    let mut from = start;
    for reach in [86_400, 31 * 86_400, YEAR, 10 * YEAR, 100 * YEAR] {
        let to = start.saturating_add(reach);
        match series.slots(from, to) {
            Ok(slots) if slots.iter().all(|slot| current.contains_key(slot)) => {}
            // Too many to list is certainly some.
            _ => return Ok(true),
        }
        from = to + 1;
    }
    Ok(false)
}

/// The start and end of an event on the clock. Whole days run from midnight to midnight.
fn on_the_clock(time: &EventTime) -> (DateTime, DateTime) {
    match time {
        EventTime::AllDay { start, end } => (start.at(0, 0, 0, 0), end.at(0, 0, 0, 0)),
        EventTime::Timed { start, end, .. } => (*start, *end),
    }
}

fn zones(time: &EventTime) -> Option<(Zone, Zone)> {
    match time {
        EventTime::AllDay { .. } => None,
        EventTime::Timed {
            start_zone,
            end_zone,
            ..
        } => Some((start_zone.clone(), end_zone.clone())),
    }
}

/// The inverse of [`on_the_clock`] and [`zones`].
fn build_time(start: DateTime, end: DateTime, zones: Option<(Zone, Zone)>) -> EventTime {
    match zones {
        None => EventTime::AllDay {
            start: start.date(),
            end: end.date(),
        },
        Some((start_zone, end_zone)) => EventTime::Timed {
            start,
            start_zone,
            end,
            end_zone,
        },
    }
}

fn whole_days(from: Date, to: Date) -> i64 {
    to.duration_since(from).as_hours() / 24
}

fn plus_days(date: Date, days: i64) -> Result<Date> {
    date.checked_add(days.days())
        .map_err(|e| Error::InvalidTime(e.to_string()))
}

/// The series an edit applies to and the occurrence it was made on.
struct Context<'a> {
    series: Series<'a>,
    overrides: &'a [Event],
    /// The slot each override row names.
    rows: Vec<(i64, &'a Event)>,
    /// The override in force for each slot.
    current: BTreeMap<i64, &'a Event>,
    slot: i64,
    device_zone: &'a TimeZone,
}

impl<'a> Context<'a> {
    fn new(
        series: &'a Event,
        overrides: &'a [Event],
        key: &OccurrenceKey,
        device_zone: &'a TimeZone,
    ) -> Result<Self> {
        let series = Series::new(series, device_zone)?;
        let read = read_overrides(&series, overrides, None)?.0;
        let slot = series.resolve(series.frame.target(key)?)?;
        let exists = match read.current.get(&slot) {
            Some(row) => !row.is_cancelled(),
            None => series.has_slot(slot)?,
        };
        if !exists {
            return Err(Error::NotFound(format!("occurrence {key}")));
        }
        Ok(Self {
            series,
            overrides,
            rows: read.rows,
            current: read.current,
            slot,
            device_zone,
        })
    }

    /// The IDs of every override row whose slot passes, outdated duplicates included.
    fn rows(&self, wanted: impl Fn(i64) -> bool) -> Vec<EventId> {
        self.rows
            .iter()
            .filter(|(slot, _)| wanted(*slot))
            .map(|(_, row)| row.id.clone())
            .collect()
    }

    fn edit_this(&self, edited: &Event) -> Result<Changes> {
        let existing = self.current.get(&self.slot).copied();
        let row = self.override_row(edited, existing)?;
        let delete = self
            .rows(|at| at == self.slot)
            .into_iter()
            .filter(|id| *id != row.id)
            .collect();
        Ok(Changes {
            upsert: vec![row],
            delete,
        })
    }

    /// The override row that gives this occurrence the edited content and time.
    ///
    /// The provider's handle, version tag and payload describe a stored row, so they come
    /// from the override being replaced and never from the series.
    fn override_row(&self, edited: &Event, existing: Option<&Event>) -> Result<Event> {
        let series = self.series.event;
        let key = self.series.frame.key(self.slot)?;
        let id = existing.map_or_else(
            || {
                let id = EventId::for_override(&series.id, &key);
                // When a series is shifted, its overrides keep their IDs and get other keys.
                let is_taken = self.overrides.iter().any(|row| row.id == id);
                if is_taken { EventId::generate() } else { id }
            },
            |row| row.id.clone(),
        );
        Ok(Event {
            id,
            calendar_id: series.calendar_id.clone(),
            uid: series.uid.clone(),
            remote_id: existing.and_then(|row| row.remote_id.clone()),
            etag: existing.and_then(|row| row.etag.clone()),
            raw: existing.and_then(|row| row.raw.clone()),
            created_at: existing.and_then(|row| row.created_at),
            sequence: existing.map_or(series.sequence, |row| row.sequence.max(series.sequence)) + 1,
            recurrence: None,
            override_of: Some(OverrideOf {
                series_id: series.id.clone(),
                key,
            }),
            ..edited.clone()
        })
    }

    /// The series cut off just before this occurrence, or `None` if that leaves nothing.
    fn head(&self) -> Result<Option<Event>> {
        let (series, slot) = (&self.series, self.slot);
        let frame = &series.frame;
        if slot <= frame.start_slot && series.extra.iter().all(|extra| *extra >= slot) {
            return Ok(None);
        }
        // Prefer the end of the day before, which is what the editor and Google write. That
        // isn't possible when an earlier occurrence falls on the same day.
        let mut cut = slot - 1;
        let day_before = plus_days(frame.civil(slot)?.date(), -1)?;
        let day_end = frame.day(day_before)?.1;
        if series.slots_with_excluded(day_end + 1, cut)?.is_empty() {
            cut = day_end;
        }
        let mut row = series.event.clone();
        row.sequence += 1;
        let mut recurrence = series.recurrence.clone();
        for (text, rule) in recurrence.rules.iter_mut().zip(&series.rules) {
            if let Some(until) = rule.until
                && frame.until(until)? <= cut
            {
                continue;
            }
            if let Some(count) = rule.count
                && series.count_before(rule, slot)? >= count
            {
                continue;
            }
            // Counting only what is left would do as well, but an end date also holds if
            // the provider counts an unmatched start differently.
            let until = Some(frame.until_text(cut)?);
            *text = rewrite(text, &[("COUNT", None), ("UNTIL", until)])?;
        }
        let mut keys = series.extra.iter();
        recurrence
            .extra_dates
            .retain(|_| keys.next().is_some_and(|at| *at < slot));
        let today = frame.civil(slot)?.date();
        let mut targets = series.excluded.iter();
        recurrence.excluded_dates.retain(|_| {
            targets.next().is_some_and(|target| match target {
                Target::Slot(at) => *at < slot,
                Target::Day(date) => *date <= today,
            })
        });
        row.recurrence = Some(recurrence);

        let later = self.rows(|at| at >= slot);
        let earlier: Vec<Event> = self
            .overrides
            .iter()
            .filter(|row| !later.contains(&row.id))
            .cloned()
            .collect();
        Ok(has_occurrences(&row, &earlier, self.device_zone)?.then_some(row))
    }

    /// Applies an edit to the whole series, or with `split` to a new series that takes over
    /// from this occurrence on. The caller adds the shortened original.
    fn reshape(&self, edited: &Event, split: bool) -> Result<Changes> {
        let old = &self.series;
        let from = if split {
            self.slot
        } else {
            old.frame.start_slot
        };
        let shift = Shift::new(self, from, edited)?;
        let recurrence = self.new_rules(edited, &shift, split)?;

        let mut row = edited.clone();
        row.override_of = None;
        row.calendar_id = old.event.calendar_id.clone();
        if split {
            row.id = EventId::generate();
            row.uid = row.id.0.clone();
            row.remote_id = None;
            row.etag = None;
            row.created_at = None;
            row.sequence = 0;
            // `raw` stays, so the provider can carry over fields Daze doesn't show.
            row.raw = old.event.raw.clone();
        } else {
            row.id = old.event.id.clone();
            row.uid = old.event.uid.clone();
            row.remote_id = old.event.remote_id.clone();
            row.etag = old.event.etag.clone();
            row.created_at = old.event.created_at;
            row.sequence = old.event.sequence + 1;
            row.raw = old.event.raw.clone();
        }
        row.time = shift.time.clone();

        let Some(NewRules {
            recurrence,
            new_pattern,
            new_end,
        }) = recurrence
        else {
            row.recurrence = None;
            if split {
                row.time = edited.time.clone();
            }
            return Ok(Changes {
                upsert: vec![row],
                delete: self.rows(|at| !split || at >= from),
            });
        };
        row.recurrence = Some(recurrence);
        if !new_pattern && shift.days != 0 {
            let start = on_the_clock(&row.time).0.date();
            let rules = self.uneven_rules(&row)?;
            let moved = whole_days(start, shift.settle(&rules, start));
            row.time = shifted_days(&row.time, moved)?;
        } else if new_pattern {
            row.time = self.start_on_pattern(&row)?;
        }

        // A plain change of content or end leaves every key as it is.
        let same_slots = !split && !new_pattern && shift.is_none;
        let must_match = new_pattern || new_end;
        let new = Series::new(&row, self.device_zone)?;
        // Finds out now, rather than on the next draw, if the result can't be expanded.
        new.slots(new.frame.start_slot, new.frame.start_slot)?;
        let rules = if new_pattern {
            Vec::new()
        } else {
            self.uneven_rules(&row)?
        };
        let map = |slot: i64| -> Result<i64> {
            if shift.is_none {
                return Ok(slot);
            }
            let civil = plus(old.frame.nominal(slot)?, shift.delta)?;
            let time = if new.frame.kind == Kind::AllDay {
                jiff::civil::Time::midnight()
            } else {
                civil.time()
            };
            new.frame
                .slot(shift.settle(&rules, civil.date()).to_datetime(time))
        };
        let in_scope = |slot: i64| !split || slot >= from;

        // Where every changed or excluded occurrence goes. Checking all of them against the
        // new rules at once walks those rules once instead of once for each.
        let mut old_excluded = BTreeSet::new();
        let mut excluded_days = Vec::new();
        for target in &old.excluded {
            match target {
                Target::Slot(slot) => {
                    old_excluded.insert(*slot);
                }
                Target::Day(date) => excluded_days.push(old.frame.day(*date)?),
            }
        }
        if !same_slots || must_match {
            old_excluded.extend(old.slots_within(excluded_days)?);
        }
        let mut moved_to = BTreeMap::new();
        for slot in self.current.keys().chain(&old_excluded) {
            if in_scope(*slot) {
                moved_to.insert(*slot, map(*slot)?);
            }
        }
        if must_match {
            let places = moved_to.values().map(|slot| (*slot, *slot)).collect();
            let matching = new.slots_within(places)?;
            moved_to.retain(|_, slot| matching.contains(slot));
        }

        let mut upsert = Vec::new();
        let mut delete = Vec::new();
        let superseded: Vec<EventId> = self
            .rows(in_scope)
            .into_iter()
            .filter(|id| !self.current.values().any(|row| row.id == *id))
            .collect();
        delete.extend(superseded);
        for (slot, current) in &self.current {
            if !in_scope(*slot) {
                continue;
            }
            let Some(mapped) = moved_to.get(slot).copied() else {
                delete.push(current.id.clone());
                continue;
            };
            let regular = shown_time(&new, mapped, self.device_zone)?;
            let is_target = *slot == self.slot;
            let mut moved = if is_target {
                if edited.time == regular || edited.time == nominal_time(&new, mapped)? {
                    // It no longer differs from the series, which has its content now.
                    delete.push(current.id.clone());
                    continue;
                }
                let mut moved = self.override_row(edited, Some(current))?;
                moved.sequence = current.sequence;
                moved
            } else {
                (*current).clone()
            };
            // An override that only changed the content follows the series to its new time.
            let unmoved = current.time == shown_time(old, *slot, self.device_zone)?
                || current.time == nominal_time(old, *slot)?;
            if !is_target && unmoved && !shift.is_none {
                moved.time = regular;
            }
            moved.uid = row.uid.clone();
            moved.override_of = Some(OverrideOf {
                series_id: row.id.clone(),
                key: new.frame.key(mapped)?,
            });
            if split {
                moved.remote_id = None;
                moved.etag = None;
            }
            if same_slots && !is_target {
                continue;
            }
            if moved != **current {
                moved.sequence = current.sequence + 1;
                upsert.push(moved);
            }
        }

        let excluded: BTreeSet<i64> = old_excluded
            .iter()
            .filter_map(|slot| moved_to.get(slot).copied())
            .collect();
        let keys = excluded
            .into_iter()
            .map(|slot| new.frame.key(slot))
            .collect::<Result<Vec<_>>>()?;
        drop(new);
        if let Some(recurrence) = &mut row.recurrence {
            recurrence.excluded_dates = if same_slots && !must_match {
                old.recurrence.excluded_dates.clone()
            } else {
                keys
            };
        }
        upsert.insert(0, row);
        Ok(Changes { upsert, delete })
    }

    /// The recurrence of the reshaped series, without exclusions. `None` when it no longer
    /// repeats.
    fn new_rules(&self, edited: &Event, shift: &Shift, split: bool) -> Result<Option<NewRules>> {
        let old = &self.series;
        let Some(wanted) = &edited.recurrence else {
            return Ok(None);
        };
        let edited_frame = Frame::new(&edited.time, self.device_zone)?;
        let parsed = wanted
            .rules
            .iter()
            .map(|text| Rule::parse(text))
            .collect::<Result<Vec<_>>>()?;
        let new_pattern = parsed.len() != old.rules.len()
            || parsed
                .iter()
                .zip(&old.rules)
                .any(|(new, rule)| !same_pattern(new, rule, old.frame.start))
            || wanted.exclusion_rules != old.recurrence.exclusion_rules;
        let mut new_end = false;
        let mut rules = Vec::new();
        for (index, (text, rule)) in wanted.rules.iter().zip(&parsed).enumerate() {
            let was = old.rules.get(index);
            let mut text = text.clone();
            if let (true, false, Some(was)) = (split, new_pattern, was) {
                // One of several rules can have run out before this occurrence.
                let last = was.until.map(|until| old.frame.until(until)).transpose()?;
                let counted = was.count.map(|_| old.count_before(was, self.slot));
                if last.is_some_and(|last| last < self.slot)
                    || (counted.transpose()?).is_some_and(|before| Some(before) >= was.count)
                {
                    continue;
                }
            }
            let in_rule = match was {
                Some(was) if split && !new_pattern => {
                    let matches = old.first_match(was, self.slot, self.slot)?.is_some();
                    if !matches {
                        text = self.detach(&text, was, shift)?;
                    }
                    matches
                        || old
                            .rule_slots(was, self.slot, self.slot)?
                            .contains(&self.slot)
                }
                _ => true,
            };
            if !new_pattern {
                text = shift.follow(&text, &Rule::parse(&text)?)?;
            }
            let same_count = was.is_some_and(|was| was.count == rule.count);
            let same_until = was.is_none_or(|was| was.until == rule.until)
                || was.is_some_and(|was| same_last_day(was, &old.frame, rule, &edited_frame));
            new_end |= !same_count || !same_until;
            if let (true, true, Some(was), Some(count)) = (split, same_count, was, rule.count) {
                let left = count.saturating_sub(old.count_before(was, self.slot)?);
                if left == 0 {
                    continue;
                }
                // The new start uses up one of the count, even for a rule it isn't from.
                let left = left.saturating_add(u32::from(!in_rule));
                text = rewrite(&text, &[("COUNT", Some(left.to_string()))])?;
            }
            if let (true, Some(until), false) = (same_until, rule.until, shift.is_none) {
                let was = was.unwrap_or(rule);
                let until = was.until.unwrap_or(until);
                let new_frame = Frame::new(&shift.time, self.device_zone)?;
                let until = if was.repeats_within_a_day() {
                    let last = old.frame.civil(old.frame.until(until)?)?;
                    new_frame.until_text(new_frame.slot(plus(last, shift.delta)?)?)?
                } else {
                    let last = old.frame.last_day(until)?;
                    new_frame.until_day_text(plus_days(last, shift.days)?)?
                };
                text = rewrite(&text, &[("UNTIL", Some(until))])?;
            }
            rules.push(text);
        }

        let mut exclusion_rules = wanted.exclusion_rules.clone();
        if !new_pattern {
            for text in &mut exclusion_rules {
                let rule = Rule::parse(text)?;
                if split {
                    if rule.count.is_some() {
                        return Err(unsupported(
                            "cannot split a series with a counted exclusion rule",
                        ));
                    }
                    *text = self.detach(text, &rule, shift)?;
                }
                *text = shift.follow(text, &Rule::parse(text)?)?;
            }
        }

        let new_frame = Frame::new(&shift.time, self.device_zone)?;
        let mut extra_dates = Vec::new();
        for slot in &old.extra {
            if split && *slot <= self.slot {
                continue;
            }
            let slot = if shift.is_none {
                *slot
            } else {
                new_frame.slot(plus(old.frame.nominal(*slot)?, shift.delta)?)?
            };
            extra_dates.push(new_frame.key(slot)?);
        }
        if rules.is_empty() && extra_dates.is_empty() {
            return Ok(None);
        }
        Ok(Some(NewRules {
            recurrence: Recurrence {
                rules,
                exclusion_rules,
                extra_dates,
                excluded_dates: Vec::new(),
            },
            new_pattern,
            new_end,
        }))
    }

    /// Prepares a rule for a new series whose start isn't one of the rule's own dates (an
    /// extra date, or a date from another rule): what it took from the old start has to be
    /// spelled out, or it would take it from the new one.
    fn detach(&self, text: &str, rule: &Rule, shift: &Shift) -> Result<String> {
        let frame = &self.series.frame;
        let start = frame.start;
        let here = frame.civil(self.slot)?;
        let interval = i64::from(rule.interval);
        let month = |date: Date| i64::from(date.year()) * 12 + i64::from(date.month());
        let week = |date: Date| {
            let monday = Date::constant(2001, 1, 1);
            (whole_days(monday, date) - i64::from(rule.week_start)).div_euclid(7)
        };
        let elapsed = match rule.freq {
            Freq::Yearly => i64::from(here.year()) - i64::from(start.year()),
            Freq::Monthly => month(here.date()) - month(start.date()),
            Freq::Weekly => week(here.date()) - week(start.date()),
            Freq::Daily => whole_days(start.date(), here.date()),
            // Steps are counted in seconds from the start here.
            Freq::Hourly => (self.slot - frame.start_slot) / 3600,
            Freq::Minutely => (self.slot - frame.start_slot) / 60,
            Freq::Secondly => self.slot - frame.start_slot,
        };
        let off_step = match rule.freq {
            Freq::Hourly => (self.slot - frame.start_slot) % 3600 != 0,
            Freq::Minutely => (self.slot - frame.start_slot) % 60 != 0,
            _ => false,
        };
        // The interval would be counted from the new start and hit other dates.
        if elapsed % interval != 0 || off_step {
            return Err(unsupported("cannot split this series at this occurrence"));
        }
        if rule.freq.is_sub_daily() {
            return Ok(text.to_string());
        }
        if !shift.is_none {
            return Err(unsupported(
                "cannot move this occurrence along with following occurrences",
            ));
        }
        let filled = rule.filled(start);
        let list = |values: Vec<String>| (!values.is_empty()).then(|| values.join(","));
        let numbers = |values: &[u8]| list(values.iter().map(u8::to_string).collect());
        let mut changes = vec![
            (
                "BYDAY",
                list(filled.by_day.iter().map(|day| by_day_text(*day)).collect()),
            ),
            (
                "BYMONTHDAY",
                list(filled.by_month_day.iter().map(i8::to_string).collect()),
            ),
            ("BYMONTH", numbers(&filled.by_month)),
        ];
        if frame.kind != Kind::AllDay && here.time() != start.time() {
            changes.push(("BYHOUR", numbers(&filled.by_hour)));
            changes.push(("BYMINUTE", numbers(&filled.by_minute)));
            changes.push(("BYSECOND", numbers(&filled.by_second)));
        }
        rewrite(text, &changes)
    }

    /// The rules of a row if they are all monthly or yearly, and so may need
    /// [`Shift::settle`]; otherwise none.
    fn uneven_rules(&self, row: &Event) -> Result<Vec<Rule>> {
        let start = Frame::new(&row.time, self.device_zone)?.start;
        let texts = row
            .recurrence
            .iter()
            .flat_map(|recurrence| &recurrence.rules);
        let rules = texts
            .map(|text| Ok(Rule::parse(text)?.filled(start)))
            .collect::<Result<Vec<_>>>()?;
        let uneven = |rule: &Rule| matches!(rule.freq, Freq::Monthly | Freq::Yearly);
        Ok(if rules.iter().all(uneven) {
            rules
        } else {
            Vec::new()
        })
    }

    /// The row's time, moved ahead to the first date its new pattern allows.
    fn start_on_pattern(&self, row: &Event) -> Result<EventTime> {
        let new = Series::new(row, self.device_zone)?;
        let start = new.frame.start_slot;
        for (from, to) in [(0, 0), (0, 31), (31, 366), (366, 8 * 366 + 1)] {
            let (from, to) = (start + from * 86_400, start + to * 86_400);
            let mut first: Option<i64> = None;
            for rule in &new.rules {
                if let Some(slot) = new.first_match(rule, from, to)? {
                    first = Some(first.map_or(slot, |first| first.min(slot)));
                }
            }
            if let Some(slot) = first {
                return if slot == start {
                    Ok(row.time.clone())
                } else {
                    nominal_time(&new, slot)
                };
            }
        }
        Ok(row.time.clone())
    }
}

struct NewRules {
    recurrence: Recurrence,
    /// The user picked other dates, as opposed to only another end.
    new_pattern: bool,
    new_end: bool,
}

/// Whether two rules fall on the same dates, ends aside.
fn same_pattern(a: &Rule, b: &Rule, start: DateTime) -> bool {
    let bare = |rule: &Rule| Rule {
        count: None,
        until: None,
        week_start: if rule.interval == 1
            && rule.by_week_no.is_empty()
            && rule.by_set_pos.is_empty()
        {
            0
        } else {
            rule.week_start
        },
        ..rule.filled(start)
    };
    bare(a) == bare(b)
}

/// Whether two `UNTIL`s allow the same days, though written differently.
fn same_last_day(a: &Rule, a_frame: &Frame, b: &Rule, b_frame: &Frame) -> bool {
    match (a.until, b.until) {
        (Some(until_a), Some(until_b)) if !a.repeats_within_a_day() => {
            matches!(
                (a_frame.last_day(until_a), b_frame.last_day(until_b)),
                (Ok(a), Ok(b)) if a == b
            )
        }
        _ => false,
    }
}

/// The time the series asks for at a slot, before daylight saving adjusts it.
fn nominal_time(series: &Series<'_>, slot: i64) -> Result<EventTime> {
    let start = series.frame.nominal(slot)?;
    let end = plus(start, series.frame.length)?;
    Ok(build_time(start, end, zones(&series.event.time)))
}

fn shifted_days(time: &EventTime, days: i64) -> Result<EventTime> {
    let (start, end) = on_the_clock(time);
    let by = SignedDuration::from_hours(days * 24);
    Ok(build_time(plus(start, by)?, plus(end, by)?, zones(time)))
}

/// Checks that a series time doesn't end before it starts. `EventTime::validate` compares
/// instants, which is wrong for a series that begins on the night the clocks go forward:
/// 02:30 to 03:00 is a fine pattern although that night has no 02:30.
fn check_length(time: &EventTime, device_zone: &TimeZone) -> Result<()> {
    match time {
        EventTime::Timed {
            start,
            start_zone,
            end,
            end_zone,
        } if start_zone == end_zone && end >= start => Ok(()),
        time => time.validate(device_zone),
    }
}

/// How an edit moves the occurrences of a series, all by the same amount on the clock.
struct Shift {
    /// The new time of the first occurrence in scope.
    time: EventTime,
    delta: SignedDuration,
    /// The same move in calendar days.
    days: i64,
    /// Where the edited occurrence itself lands, which rules like "the 15th" follow.
    target: Date,
    new_clock: bool,
    /// The time didn't change at all.
    is_none: bool,
}

impl Shift {
    fn new(context: &Context<'_>, from: i64, edited: &Event) -> Result<Shift> {
        let series = &context.series;
        let regular = nominal_time(series, context.slot)?;
        let base = nominal_time(series, from)?;
        let current = context.current.get(&context.slot);
        let shown = match current {
            Some(row) => row.time.clone(),
            None => shown_time(series, context.slot, context.device_zone)?,
        };
        let (base_start, base_end) = on_the_clock(&base);
        let time = if edited.time == shown || (current.is_none() && edited.time == regular) {
            base.clone()
        } else {
            let (shown_start, shown_end) = on_the_clock(&shown);
            let (start, end) = on_the_clock(&edited.time);
            let days = whole_days(shown_start.date(), start.date());
            if shown.is_all_day() == edited.time.is_all_day() {
                let new_start = plus(base_start, start.duration_since(shown_start))?;
                let new_end = plus(base_end, end.duration_since(shown_end))?;
                let zones = if zones(&shown) == zones(&edited.time) {
                    zones(&base)
                } else {
                    zones(&edited.time)
                };
                build_time(new_start, new_end, zones)
            } else {
                // Between all-day and timed there is no clock time to compare, so the days
                // move and the edited time of day applies.
                let new_start = plus_days(base_start.date(), days)?.to_datetime(start.time());
                let new_end = plus(new_start, end.duration_since(start))?;
                build_time(new_start, new_end, zones(&edited.time))
            }
        };
        check_length(&time, context.device_zone)?;
        let new_start = on_the_clock(&time).0;
        let days = whole_days(base_start.date(), new_start.date());
        Ok(Shift {
            delta: new_start.duration_since(base_start),
            days,
            target: plus_days(on_the_clock(&regular).0.date(), days)?,
            new_clock: new_start.time() != base_start.time(),
            is_none: time == base,
            time,
        })
    }

    /// Rewrites an unchanged rule so it follows shifted dates.
    fn follow(&self, text: &str, rule: &Rule) -> Result<String> {
        let cant = || {
            Err(unsupported(
                "this repeat rule cannot be shifted automatically; update the rule or edit only \
                 this occurrence",
            ))
        };
        let mut changes: Vec<(&str, Option<String>)> = Vec::new();
        if self.new_clock && !self.time.is_all_day() {
            let clock = on_the_clock(&self.time).0.time();
            for (name, list, value) in [
                ("BYHOUR", &rule.by_hour, clock.hour()),
                ("BYMINUTE", &rule.by_minute, clock.minute()),
                ("BYSECOND", &rule.by_second, clock.second()),
            ] {
                match list.as_slice() {
                    [] => {}
                    [old] if *old == value as u8 => {}
                    [_] if !rule.freq.is_sub_daily() => {
                        changes.push((name, Some(value.to_string())));
                    }
                    _ => return cant(),
                }
            }
        }
        if self.days == 0 {
            return rewrite(text, &changes);
        }
        if !rule.by_set_pos.is_empty()
            || !rule.by_year_day.is_empty()
            || !rule.by_week_no.is_empty()
        {
            return cant();
        }
        let rotate = |weekday: i8| (i64::from(weekday) + self.days).rem_euclid(7) as i8;
        let rotated = |days: &[ByDay]| {
            let mut days: Vec<ByDay> = days
                .iter()
                .map(|day| ByDay {
                    weekday: rotate(day.weekday),
                    nth: 0,
                })
                .collect();
            days.sort_unstable();
            let days: Vec<_> = days.into_iter().map(by_day_text).collect();
            days.join(",")
        };
        let has_positions = rule.by_day.iter().any(|day| day.nth != 0);
        let target = self.target;
        match rule.freq {
            Freq::Monthly | Freq::Yearly => {
                let start = on_the_clock(&self.time).0.date();
                match rule.by_month.as_slice() {
                    [] => {}
                    [_] if rule.freq == Freq::Yearly => {
                        changes.push(("BYMONTH", Some(target.month().to_string())));
                    }
                    _ => return cant(),
                }
                match (rule.by_day.as_slice(), rule.by_month_day.as_slice()) {
                    // The date comes from the series start. The start can land on another
                    // day of the month than the edited occurrence did (the 31st of January
                    // and of March), and it is the edited one the user looked at.
                    ([], []) => {
                        let same_month =
                            rule.freq == Freq::Monthly || start.month() == target.month();
                        if start.day() != target.day() || !same_month {
                            changes.push(("BYMONTHDAY", Some(target.day().to_string())));
                            if rule.freq == Freq::Yearly {
                                changes.push(("BYMONTH", Some(target.month().to_string())));
                            }
                        }
                    }
                    ([], [day]) => {
                        let still_last = *day == -1 && target.day() == target.days_in_month();
                        let day = if still_last { -1 } else { target.day() };
                        changes.push(("BYMONTHDAY", Some(day.to_string())));
                    }
                    ([day], []) if day.nth != 0 => {
                        if rule.freq == Freq::Yearly && rule.by_month.is_empty() {
                            return cant();
                        }
                        let mut position = month_position(target);
                        // "Fourth" stays "fourth" even where the fourth is also the last.
                        if day.nth > 0 && target.day() <= 28 {
                            position.nth = i16::from((target.day() - 1) / 7 + 1);
                        }
                        changes.push(("BYDAY", Some(by_day_text(position))));
                    }
                    (days, []) if !has_positions => changes.push(("BYDAY", Some(rotated(days)))),
                    _ => return cant(),
                }
            }
            _ => {
                if !rule.by_month_day.is_empty() || !rule.by_month.is_empty() {
                    return cant();
                }
                if !rule.by_day.is_empty() {
                    changes.push(("BYDAY", Some(rotated(&rule.by_day))));
                }
                // With an interval, days belong together by week, so the week moves too.
                if rule.freq == Freq::Weekly && rule.interval > 1 && rule.by_day.len() > 1 {
                    let week_start = WEEKDAY_CODES[rotate(rule.week_start) as usize];
                    changes.push(("WKST", Some(week_start.to_string())));
                }
            }
        }
        rewrite(text, &changes)
    }

    /// Where a moved date belongs under the moved rule.
    ///
    /// Monthly and yearly patterns don't move evenly: the day after the third Tuesday is
    /// usually, but not always, the third Wednesday. This finds the date within a week that
    /// the rule does fall on, so exclusions and overrides stay with their occurrence.
    fn settle(&self, rules: &[Rule], date: Date) -> Date {
        if self.days == 0 {
            return date;
        }
        (0..=7)
            .flat_map(|distance| [distance, -distance])
            .map(|days: i64| date.saturating_add(days.days()))
            .find(|near| rules.iter().any(|rule| rule.matches_date(*near)))
            .unwrap_or(date)
    }
}
