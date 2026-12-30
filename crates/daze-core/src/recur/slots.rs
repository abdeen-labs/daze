//! Generating the slots of a series: where its rules, extra dates and exclusions place
//! occurrences, before overrides are applied. See [`super::frame`] for what a slot is.

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

use jiff::ToSpan;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::budget::{Budget, too_much};
use super::days::{Days, Next};
use super::frame::{Frame, Kind, Target};
use super::rule::{Freq, Rule};
use crate::error::{Error, Result};
use crate::model::{Event, Recurrence};

/// The most occurrences one series may have in one query. An event every five minutes for
/// 90 days fits; an event every second doesn't, and couldn't be shown anyway.
const MAX_SLOTS: usize = 50_000;
/// What starting to expand a rule costs, apart from the dates it finds.
const VISIT_WORK: usize = 10;
const MAX_RULES: usize = 64;

/// Calls `found` with each slot in `lo..=hi` that a rule produces, roughly in order (a
/// daylight saving gap can swap two on the same day).
///
/// With `from_start` the series start is always the rule's first occurrence, whether it
/// matches or not, and uses up one of `COUNT`. That is what RFC 5545 says about `COUNT`
/// ("the DTSTART property value always counts as the first occurrence"), and Google shows
/// the unmatched start too. Exclusion rules don't get this: they only remove what they match.
///
/// Returns false when the rule has no dates after this range either.
fn visit(
    rule: &Rule,
    frame: &Frame,
    budget: &Budget,
    (lo, hi): (i64, i64),
    from_start: bool,
    found: &mut dyn FnMut(i64) -> Result<()>,
) -> Result<bool> {
    budget.spend(VISIT_WORK)?;
    if hi < frame.start_slot {
        return Ok(true);
    }
    if from_start && lo <= frame.start_slot {
        found(frame.start_slot)?;
    }
    let mut left = rule.count.unwrap_or(u32::MAX);
    if from_start {
        left -= 1;
    }
    let hi = match rule.until {
        Some(until) => hi.min(frame.until(until)?),
        None => hi,
    };
    let mut walk = Walk {
        rule,
        frame,
        lo,
        hi,
        from_start,
        left,
        budget,
        dry: false,
        found,
    };
    // The rrule crate's own notes say a hostile rule may make it panic.
    catch_unwind(AssertUnwindSafe(|| {
        if rule.freq.is_sub_daily() {
            walk.real_time()
        } else {
            walk.calendar_days()
        }
    }))
    .unwrap_or_else(|_| {
        Err(Error::InvalidRecurrence(
            "the rule couldn't be expanded".to_string(),
        ))
    })?;
    Ok(!walk.dry)
}

struct Walk<'a> {
    rule: &'a Rule,
    frame: &'a Frame,
    lo: i64,
    /// Already cut off at `UNTIL`.
    hi: i64,
    from_start: bool,
    /// How many occurrences `COUNT` still allows.
    left: u32,
    budget: &'a Budget,
    /// The rule ran out of dates before the end of the range.
    dry: bool,
    found: &'a mut dyn FnMut(i64) -> Result<()>,
}

impl Walk<'_> {
    /// Counts one occurrence and reports it if it is in range. Returns whether to go on.
    fn emit(&mut self, slot: i64) -> Result<bool> {
        if self.left == 0 {
            return Ok(false);
        }
        if self.rule.count.is_some() {
            self.left -= 1;
        }
        if (self.lo..=self.hi).contains(&slot) {
            (self.found)(slot)?;
        }
        Ok(true)
    }

    /// Daily and longer rules, expanded on the calendar: the wall-clock time stays fixed
    /// and `to_instant` decides what happens around a daylight saving change.
    fn calendar_days(&mut self) -> Result<()> {
        let frame = self.frame;
        let rule = self.rule.filled(frame.start);
        let start = frame.start.date();
        // A day of slack on each side, because a gap can push a slot past midnight.
        let lo_day = match frame.civil(self.lo.max(frame.start_slot)) {
            Ok(civil) => civil.date().saturating_sub(1.day()),
            Err(_) => return Ok(()),
        };
        let hi_day = frame
            .civil(self.hi)
            .map_or(Date::MAX, |civil| civil.date().saturating_add(1.day()));

        // iCalendar says to ignore times of day on an all-day event.
        let mut times: Vec<i64> = Vec::new();
        if frame.kind == Kind::AllDay {
            times.push(0);
        } else {
            self.budget
                .spend(rule.by_hour.len() * rule.by_minute.len() * rule.by_second.len())?;
            for hour in &rule.by_hour {
                for minute in &rule.by_minute {
                    for second in &rule.by_second {
                        times.push(
                            i64::from(*hour) * 3600 + i64::from(*minute) * 60 + i64::from(*second),
                        );
                    }
                }
            }
        }

        // A counted rule has to be walked from the beginning to know where it ends.
        let from = if rule.count.is_some() {
            start
        } else {
            lo_day.max(start)
        };
        let mut days = Days::new(&rule, start, from)?;

        if rule.by_set_pos.is_empty() {
            while self.left > 0 {
                let day = match days.next(hi_day, self.budget)? {
                    Next::Date(day) => day,
                    end => {
                        self.dry = end == Next::Dry;
                        break;
                    }
                };
                if day > start && day < lo_day {
                    if rule.count.is_some() {
                        self.left = self.left.saturating_sub(times.len() as u32);
                    }
                    continue;
                }
                if day < start {
                    continue;
                }
                for time in &times {
                    if !self.on_the_clock(day, *time)? {
                        return Ok(());
                    }
                }
            }
            return Ok(());
        }

        // A set needs its whole period, which can run on for up to a year past the range.
        let last = hi_day.saturating_add(366.days());
        let mut next = days.next(last, self.budget)?;
        while let Next::Date(first) = next {
            if first > hi_day {
                return Ok(());
            }
            let period = days.period(first);
            let mut set = vec![first];
            loop {
                next = days.next(last, self.budget)?;
                match next {
                    Next::Date(day) if days.period(day) == period => set.push(day),
                    _ => break,
                }
            }
            self.budget.spend(rule.by_set_pos.len())?;
            for index in positions(&rule.by_set_pos, set.len() * times.len()) {
                let (day, time) = (set[index / times.len()], times[index % times.len()]);
                if !self.on_the_clock(day, time)? {
                    return Ok(());
                }
            }
        }
        self.dry = next == Next::Dry;
        Ok(())
    }

    fn on_the_clock(&mut self, day: Date, time: i64) -> Result<bool> {
        self.budget.spend(1)?;
        let civil = day.at(
            (time / 3600) as i8,
            (time / 60 % 60) as i8,
            (time % 60) as i8,
            0,
        );
        if civil < self.frame.start || (self.from_start && civil == self.frame.start) {
            return Ok(true);
        }
        let slot = self.frame.slot(civil)?;
        self.emit(slot)
    }

    /// Hourly and finer rules. These count real time: an hourly event happens every real
    /// hour, so on the day the clocks go forward it skips the missing hour on the clock and
    /// on the day they go back it happens twice in the repeated one. `BYxxx` parts look at
    /// the local time of each step. A floating series has no real time to count, so its
    /// steps are on the clock.
    fn real_time(&mut self) -> Result<()> {
        let (rule, frame) = (self.rule, self.frame);
        if frame.kind == Kind::AllDay {
            return Err(Error::InvalidRecurrence(
                "an all-day event can't repeat within a day".to_string(),
            ));
        }
        let unit = match rule.freq {
            Freq::Hourly => 3600,
            Freq::Minutely => 60,
            _ => 1,
        };
        let step = i64::from(rule.interval) * unit;
        // Offsets within one hour or minute, when the rule names them.
        let seconds_named = rule.freq != Freq::Secondly && !rule.by_second.is_empty();
        let minutes_named = rule.freq == Freq::Hourly && !rule.by_minute.is_empty();
        let mut offsets = Vec::new();
        if seconds_named || minutes_named {
            let own = |named: &[u8], own: i8| {
                if named.is_empty() {
                    vec![own as u8]
                } else {
                    named.to_vec()
                }
            };
            let minutes = match rule.freq {
                Freq::Hourly => own(&rule.by_minute, frame.start.minute()),
                _ => vec![0],
            };
            let seconds = own(&rule.by_second, frame.start.second());
            self.budget.spend(minutes.len() * seconds.len())?;
            for minute in minutes {
                for second in &seconds {
                    offsets.push(i64::from(minute) * 60 + i64::from(*second));
                }
            }
        }
        // Every step has the same offsets, so BYSETPOS always picks the same ones.
        let named = !offsets.is_empty();
        if !named {
            offsets.push(0);
        }
        if !rule.by_set_pos.is_empty() {
            offsets = positions(&rule.by_set_pos, offsets.len())
                .into_iter()
                .map(|index| offsets[index])
                .collect();
            if offsets.is_empty() {
                self.dry = true;
                return Ok(());
            }
        }
        let mut index = 0;
        if rule.count.is_none() || rule.is_plain_step() {
            index = ((self.lo - frame.start_slot) / step - 1).max(0);
            if rule.count.is_some() {
                // Every step is an occurrence, and the start is one of those counted.
                let skipped = u32::try_from(index).unwrap_or(u32::MAX);
                let start_counted = u32::from(self.from_start && index > 0);
                self.left = self.left.saturating_sub(skipped - start_counted);
            }
        }
        loop {
            let at = index
                .checked_mul(step)
                .and_then(|offset| frame.start_slot.checked_add(offset));
            // An hour of slack: the named offsets can come before the step itself.
            let Some(at) = at.filter(|at| *at <= self.hi.saturating_add(3600)) else {
                return Ok(());
            };
            if self.left == 0 {
                return Ok(());
            }
            self.budget.spend(1)?;
            let Ok(civil) = frame.civil(at) else {
                return Ok(());
            };
            let into_minute = i64::from(civil.second());
            let into_hour = i64::from(civil.minute()) * 60 + into_minute;
            let allows = |list: &[u8], value: i8| list.is_empty() || list.contains(&(value as u8));

            // When a whole day, hour or minute is out, go straight to the next one.
            let resume = if !rule.matches_date(civil.date()) {
                match civil.date().checked_add(1.day()) {
                    Ok(tomorrow) => Some(frame.slot(tomorrow.at(0, 0, 0, 0))?),
                    Err(_) => return Ok(()),
                }
            } else if !allows(&rule.by_hour, civil.hour()) {
                Some(at - into_hour + 3600)
            } else if rule.freq != Freq::Hourly && !allows(&rule.by_minute, civil.minute()) {
                Some(at - into_minute + 60)
            } else if rule.freq == Freq::Secondly && !allows(&rule.by_second, civil.second()) {
                Some(at + 1)
            } else {
                None
            };
            if let Some(resume) = resume {
                let steps = (resume - frame.start_slot + step - 1).div_euclid(step);
                index = steps.max(index + 1);
                continue;
            }

            let base = if !named {
                at
            } else if rule.freq == Freq::Hourly {
                at - into_hour
            } else {
                at - into_minute
            };
            self.budget.spend(offsets.len())?;
            for slot in offsets.iter().map(|offset| base + offset) {
                let start = frame.start_slot;
                if slot < start || (self.from_start && slot == start) {
                    continue;
                }
                if !self.emit(slot)? {
                    return Ok(());
                }
            }
            index += 1;
        }
    }
}

/// The indexes `BYSETPOS` picks out of a set, in order.
fn positions(by_set_pos: &[i32], len: usize) -> Vec<usize> {
    let picked: BTreeSet<usize> = by_set_pos
        .iter()
        .filter_map(|position| {
            let distance = position.unsigned_abs() as usize;
            if *position > 0 {
                (distance <= len).then(|| distance - 1)
            } else {
                len.checked_sub(distance)
            }
        })
        .collect();
    picked.into_iter().collect()
}

/// A series with everything parsed.
pub(super) struct Series<'a> {
    pub event: &'a Event,
    pub recurrence: &'a Recurrence,
    pub frame: Frame,
    pub rules: Vec<Rule>,
    exclusion_rules: Vec<Rule>,
    pub extra: Vec<i64>,
    pub excluded: Vec<Target>,
    /// Shared by everything asked of this series, so that many rules or many overrides
    /// can't multiply the work.
    budget: Budget,
}

impl<'a> Series<'a> {
    pub fn new(event: &'a Event, device_zone: &TimeZone) -> Result<Self> {
        let recurrence = event.recurrence.as_ref().ok_or_else(|| {
            Error::InvalidRecurrence(format!("event {} doesn't repeat", event.id))
        })?;
        if recurrence.rules.len() + recurrence.exclusion_rules.len() > MAX_RULES {
            return Err(Error::InvalidRecurrence("too many rules".to_string()));
        }
        let frame = Frame::new(&event.time, device_zone)?;
        let parse = |rules: &[String]| -> Result<Vec<Rule>> {
            rules.iter().map(|text| Rule::parse(text)).collect()
        };
        let mut extra = Vec::new();
        for key in &recurrence.extra_dates {
            extra.push(match frame.target(key)? {
                Target::Slot(slot) => slot,
                Target::Day(date) => frame.slot(date.to_datetime(frame.start.time()))?,
            });
        }
        Ok(Self {
            event,
            recurrence,
            rules: parse(&recurrence.rules)?,
            exclusion_rules: parse(&recurrence.exclusion_rules)?,
            extra,
            excluded: recurrence
                .excluded_dates
                .iter()
                .map(|key| frame.target(key))
                .collect::<Result<_>>()?,
            frame,
            budget: Budget::new(),
        })
    }

    /// Whether occurrences are placed by counting real time.
    pub fn counts_real_time(&self) -> bool {
        self.rules.iter().any(|rule| rule.freq.is_sub_daily())
    }

    /// Returns the slots produced by a single rule in `[lo, hi]`, including `DTSTART`.
    pub fn rule_slots(&self, rule: &Rule, lo: i64, hi: i64) -> Result<BTreeSet<i64>> {
        self.collect(rule, lo, hi, true)
    }

    fn collect(&self, rule: &Rule, lo: i64, hi: i64, start: bool) -> Result<BTreeSet<i64>> {
        let mut slots = BTreeSet::new();
        visit(
            rule,
            &self.frame,
            &self.budget,
            (lo, hi),
            start,
            &mut |slot| {
                slots.insert(slot);
                if slots.len() > MAX_SLOTS {
                    return Err(too_much());
                }
                Ok(())
            },
        )?;
        Ok(slots)
    }

    /// Returns the first slot matching `rule` in `[lo, hi]`, excluding an unmatched `DTSTART`.
    pub fn first_match(&self, rule: &Rule, lo: i64, hi: i64) -> Result<Option<i64>> {
        Ok(self.collect(rule, lo, hi, false)?.first().copied())
    }

    /// How many of a rule's occurrences come before a slot, up to its `COUNT`.
    pub fn count_before(&self, rule: &Rule, slot: i64) -> Result<u32> {
        let mut count = 0;
        let range = (self.frame.start_slot, slot.saturating_sub(1));
        visit(rule, &self.frame, &self.budget, range, true, &mut |_| {
            count += 1;
            Ok(())
        })?;
        Ok(count)
    }

    /// The last slot of a rule, or `None` when it never ends (or ends too far away to find).
    pub fn last_slot(&self, rule: &Rule) -> Result<Option<i64>> {
        if rule.count.is_none() {
            return rule
                .until
                .map(|until| Ok(self.frame.until(until)?.max(self.frame.start_slot)))
                .transpose();
        }
        let mut last = self.frame.start_slot;
        let all = (last, i64::MAX / 2);
        let walked = visit(rule, &self.frame, &self.budget, all, true, &mut |slot| {
            last = last.max(slot);
            Ok(())
        });
        Ok(walked.ok().map(|_| last))
    }

    /// The slots in `lo..=hi` before `excluded_dates` are taken out.
    pub fn slots_with_excluded(&self, lo: i64, hi: i64) -> Result<BTreeSet<i64>> {
        self.slots_within(vec![(lo, hi)])
    }

    /// The slots inside any of the ranges, before `excluded_dates` are taken out. Much
    /// cheaper than asking for one range at a time, because each rule is expanded once
    /// for ranges close together, and once in all when it has to be counted.
    pub fn slots_within(&self, mut ranges: Vec<(i64, i64)>) -> Result<BTreeSet<i64>> {
        ranges.retain(|(lo, hi)| lo <= hi);
        ranges.sort_unstable();
        ranges.dedup_by(|next, kept| {
            let overlaps = next.0 <= kept.1;
            if overlaps {
                kept.1 = kept.1.max(next.1);
            }
            overlaps
        });
        let wanted = |slot: i64| {
            let after = ranges.partition_point(|(lo, _)| *lo <= slot);
            after > 0 && slot <= ranges[after - 1].1
        };
        let mut slots = BTreeSet::new();
        let start = self.frame.start_slot;
        slots.extend(
            self.extra
                .iter()
                .chain([&start])
                .filter(|slot| wanted(**slot)),
        );
        for rule in &self.rules {
            self.expand_ranges(rule, &ranges, true, &mut |slot| {
                if wanted(slot) {
                    slots.insert(slot);
                }
                if slots.len() > MAX_SLOTS {
                    return Err(too_much());
                }
                Ok(())
            })?;
        }
        if slots.len() > MAX_SLOTS {
            return Err(too_much());
        }
        for rule in &self.exclusion_rules {
            if slots.is_empty() {
                break;
            }
            self.expand_ranges(rule, &ranges, false, &mut |slot| {
                slots.remove(&slot);
                Ok(())
            })?;
        }
        Ok(slots)
    }

    /// Visits a rule's slots in sorted ranges, and possibly some in between.
    fn expand_ranges(
        &self,
        rule: &Rule,
        ranges: &[(i64, i64)],
        from_start: bool,
        found: &mut dyn FnMut(i64) -> Result<()>,
    ) -> Result<()> {
        // How far apart two ranges can be before starting over beats walking across.
        let gap = match rule.freq {
            _ if rule.count.is_some() && !rule.is_plain_step() => i64::MAX,
            Freq::Secondly => 0,
            Freq::Minutely => 3600,
            Freq::Hourly => 86_400,
            _ => 31 * 86_400,
        };
        for near in ranges.chunk_by(|a, b| b.0.saturating_sub(a.1) <= gap) {
            let span = (near[0].0, near[near.len() - 1].1);
            if !visit(rule, &self.frame, &self.budget, span, from_start, found)? {
                break;
            }
        }
        Ok(())
    }

    /// The slots in `lo..=hi`, all exclusions applied.
    pub fn slots(&self, lo: i64, hi: i64) -> Result<BTreeSet<i64>> {
        self.without_excluded(self.slots_with_excluded(lo, hi)?)
    }

    fn without_excluded(&self, mut slots: BTreeSet<i64>) -> Result<BTreeSet<i64>> {
        for target in &self.excluded {
            match target {
                Target::Slot(slot) => {
                    slots.remove(slot);
                }
                Target::Day(date) => {
                    let (first, last) = self.frame.day(*date)?;
                    while let Some(slot) = first_in(&slots, first, last) {
                        slots.remove(&slot);
                    }
                }
            }
        }
        Ok(slots)
    }

    pub fn has_slot(&self, slot: i64) -> Result<bool> {
        Ok(self.slots(slot, slot)?.contains(&slot))
    }

    /// The slot a target names. A bare date on a timed series means the first occurrence
    /// that day, or the series' time of day when there is none.
    pub fn resolve(&self, target: Target) -> Result<i64> {
        Ok(self.resolve_and_expand(&[target], None)?.0[0])
    }

    /// The slot each target names, and the slots in a range with all exclusions applied,
    /// found together in one pass over the rules.
    pub fn resolve_and_expand(
        &self,
        targets: &[Target],
        range: Option<(i64, i64)>,
    ) -> Result<(Vec<i64>, BTreeSet<i64>)> {
        let mut ranges: Vec<(i64, i64)> = range.into_iter().collect();
        for target in targets {
            if let Target::Day(date) = target {
                ranges.push(self.frame.day(*date)?);
            }
        }
        let mut slots = self.slots_within(ranges)?;
        let resolved = targets
            .iter()
            .map(|target| match target {
                Target::Slot(slot) => Ok(*slot),
                Target::Day(date) => {
                    let (first, last) = self.frame.day(*date)?;
                    match first_in(&slots, first, last) {
                        Some(slot) => Ok(slot),
                        None => self.frame.slot(date.to_datetime(self.frame.start.time())),
                    }
                }
            })
            .collect::<Result<_>>()?;
        match range {
            Some((lo, hi)) => slots.retain(|slot| (lo..=hi).contains(slot)),
            None => slots.clear(),
        }
        Ok((resolved, self.without_excluded(slots)?))
    }
}

fn first_in(slots: &BTreeSet<i64>, first: i64, last: i64) -> Option<i64> {
    if first > last {
        return None;
    }
    slots.range(first..=last).next().copied()
}
