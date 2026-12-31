//! Period-by-period date generation for daily and coarser recurrence rules.
//!
//! A rule selects periods via `FREQ` and `INTERVAL` (for example, every second week starting
//! from the week of `DTSTART`) and selects dates within each period via its `BYxxx` parts.
//! [`Days`] advances period by period and filters dates with [`Rule::matches_date`], yielding
//! each period's matching dates together so `BYSETPOS` can index the complete period set.
//!
//! For a [filled](Rule::filled) rule, matching dates depend on `DTSTART` only through the
//! `INTERVAL` phase, allowing [`Days`] to jump directly to any in-phase period instead of
//! iterating from `DTSTART`.
//!
//! Yearly rules always partition by calendar year, even when `BYWEEKNO` is present. Around
//! New Year, calendar years and ISO week-years can differ (for example, January 1, 2027 falls
//! in ISO week 53 of 2026). RFC 5545 leaves ambiguous whether `INTERVAL` and `BYSETPOS` group
//! such dates with 2026 or 2027, and calendar clients disagree; Daze groups them by calendar
//! year, so `FREQ=YEARLY;INTERVAL=2;BYWEEKNO=53` starting in 2026 excludes January 1, 2027.

use jiff::SignedDuration;
use jiff::civil::Date;

use super::budget::Budget;
use super::rule::{Freq, Rule};
use crate::error::Result;

/// Iterates over the periods (days, weeks, months, or years) of a daily or coarser rule.
///
/// Periods are zero-indexed starting from the period containing `DTSTART`.
pub(super) struct Days<'a> {
    rule: &'a Rule,
    start: Date,
    /// Offset in days of `start` from the beginning of its week (per `WKST`).
    into_week: i64,
    /// Next period index to inspect; always a multiple of `rule.interval`.
    next: i64,
    /// Consecutive in-phase periods that produced no matching dates.
    empty: i64,
    /// Matching dates collected for the most recently inspected period.
    found: Vec<Date>,
}

/// Result of advancing [`Days::next`].
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next<'a> {
    /// Sorted matching dates for the next non-empty period. May include dates before `DTSTART`
    /// or after the requested end date.
    Period(&'a [Date]),
    /// All remaining periods begin after the requested end date.
    PastEnd,
    /// The rule cannot produce any further dates, so later ranges need not be searched.
    Dry,
}

fn days_between(from: Date, to: Date) -> i64 {
    to.duration_since(from).as_hours() / 24
}

/// Zero-based month index since year 0.
fn month_number(date: Date) -> i64 {
    i64::from(date.year()) * 12 + i64::from(date.month()) - 1
}

impl<'a> Days<'a> {
    /// Starts at the period containing `from`, or the nearest in-phase period preceding it.
    /// `from` must be on or after `start`.
    pub fn new(rule: &'a Rule, start: Date, from: Date) -> Self {
        let into_week = (start.weekday().to_monday_zero_offset() - rule.week_start).rem_euclid(7);
        let mut days = Self {
            rule,
            start,
            into_week: i64::from(into_week),
            next: 0,
            empty: 0,
            found: Vec::new(),
        };
        let elapsed = days.period_of(from);
        days.next = elapsed - elapsed % i64::from(rule.interval);
        days
    }

    /// Returns the zero-based period index containing `date`.
    fn period_of(&self, date: Date) -> i64 {
        match self.rule.freq {
            Freq::Weekly => (days_between(self.start, date) + self.into_week).div_euclid(7),
            Freq::Monthly => month_number(date) - month_number(self.start),
            Freq::Yearly => i64::from(date.year()) - i64::from(self.start.year()),
            _ => days_between(self.start, date),
        }
    }

    /// Returns the inclusive `(first, last)` date span of `period`, or `None` if `period`
    /// overflows the supported date range.
    fn span(&self, period: i64) -> Option<(Date, Date)> {
        // Clamp week boundaries to the representable date range.
        let day = |offset: i64| {
            self.start
                .saturating_add(SignedDuration::from_hours(offset * 24))
        };
        let (first, last) = match self.rule.freq {
            Freq::Weekly => {
                let first = period * 7 - self.into_week;
                (day(first), day(first + 6))
            }
            Freq::Monthly => {
                let month = month_number(self.start) + period;
                let year = i16::try_from(month.div_euclid(12)).ok()?;
                let first = Date::new(year, month.rem_euclid(12) as i8 + 1, 1).ok()?;
                (first, first.last_of_month())
            }
            Freq::Yearly => {
                let year = i16::try_from(i64::from(self.start.year()) + period).ok()?;
                let first = Date::new(year, 1, 1).ok()?;
                (first, first.last_of_year())
            }
            _ => (day(period), day(period)),
        };
        // If `day` saturated at the date limit, `first` belongs to an earlier period.
        (self.period_of(first) == period).then_some((first, last))
    }

    /// Number of periods in a 400-year Gregorian cycle.
    ///
    /// Because 400 Gregorian years contain an exact number of weeks (146,097 days = 20,871
    /// weeks), this many consecutive in-phase periods cover every combination of date, weekday,
    /// and leap year regardless of `INTERVAL`. If none match, the rule will never match again.
    fn periods_in_a_cycle(&self) -> i64 {
        match self.rule.freq {
            Freq::Weekly => 20_871,
            Freq::Monthly => 4_800,
            Freq::Yearly => 400,
            _ => 146_097,
        }
    }

    /// Advances to the next period with matching dates, stopping if a period starts after `last`.
    ///
    /// Each inspected period is charged to `budget` before scanning, ensuring unsatisfiable
    /// rules still terminate within budget.
    pub fn next(&mut self, last: Date, budget: &Budget) -> Result<Next<'_>> {
        // Charge yearly periods by their 12 months.
        let cost = if self.rule.freq == Freq::Yearly {
            12
        } else {
            1
        };
        self.found.clear();
        while self.found.is_empty() {
            if self.empty == self.periods_in_a_cycle() {
                return Ok(Next::Dry);
            }
            let Some((first_day, last_day)) = self.span(self.next) else {
                return Ok(Next::Dry);
            };
            if first_day > last {
                return Ok(Next::PastEnd);
            }
            budget.spend(cost)?;
            self.find(first_day, last_day);
            self.next += i64::from(self.rule.interval);
            self.empty += 1;
        }
        self.empty = 0;
        Ok(Next::Period(&self.found))
    }

    /// Appends all dates matching `self.rule` in `first..=last` to `self.found`.
    fn find(&mut self, first: Date, last: Date) {
        let mut day = Some(first);
        while let Some(date) = day.filter(|date| *date <= last) {
            // Skip entire months excluded by BYMONTH.
            let done = if !self.rule.matches_month(date) {
                date.last_of_month()
            } else {
                if self.rule.matches_date(date) {
                    self.found.push(date);
                }
                date
            };
            day = done.tomorrow().ok();
        }
    }
}
