//! The dates a daily or longer rule falls on.
//!
//! A rule names periods of time and days inside them. `FREQ` and `INTERVAL` pick the
//! periods, such as every second week counted from the one the series starts in, and the
//! `BYxxx` parts pick the days. [`Days`] works the same way: it goes from one period to the
//! next and tests each day of it with [`Rule::matches_date`]. It gives the days of a period
//! together, because that is the set `BYSETPOS` counts in.
//!
//! The dates of a [filled](Rule::filled) rule depend on the start of the series only through
//! the phase of `INTERVAL`, so [`Days`] can begin at any period in phase instead of walking
//! there from the start.
//!
//! The year of a yearly rule is always the calendar year, even with `BYWEEKNO`. The two
//! differ around New Year: January 1, 2027 is in week 53 of 2026. RFC 5545 doesn't say
//! whether `INTERVAL` and `BYSETPOS` should count that day with 2026 or with 2027, and
//! calendar apps disagree. Daze counts it with 2027, so `FREQ=YEARLY;INTERVAL=2;BYWEEKNO=53`
//! starting in 2026 doesn't fall on it.

use jiff::SignedDuration;
use jiff::civil::Date;

use super::budget::Budget;
use super::rule::{Freq, Rule};
use crate::error::Result;

/// Walks through the periods (days, weeks, months or years) of a daily or longer rule.
///
/// Periods are numbered from the one the series starts in, which is 0.
pub(super) struct Days<'a> {
    rule: &'a Rule,
    start: Date,
    /// How many days the series start is into its week.
    into_week: i64,
    /// The next period to look at. Always a multiple of the interval.
    next: i64,
    /// How many periods in a row had no matching day.
    empty: i64,
    /// The matching days of the last period looked at.
    found: Vec<Date>,
}

/// What [`Days::next`] found.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next<'a> {
    /// Every matching day of the next period that has any, in order. The first ones can be
    /// before the start of the series, and the last ones after the date asked for.
    Period(&'a [Date]),
    /// The periods that are left begin after the last date asked for.
    PastEnd,
    /// The rule has no more dates at all, so asking about a later range is pointless.
    Dry,
}

fn days_between(from: Date, to: Date) -> i64 {
    to.duration_since(from).as_hours() / 24
}

/// Months since the start of the year 0.
fn month_number(date: Date) -> i64 {
    i64::from(date.year()) * 12 + i64::from(date.month()) - 1
}

impl<'a> Days<'a> {
    /// Begins at the period `from` is in, or at the one in phase before it. `from` must be
    /// on or after the series' `start`.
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

    /// The number of the period a date is in.
    fn period_of(&self, date: Date) -> i64 {
        match self.rule.freq {
            Freq::Weekly => (days_between(self.start, date) + self.into_week).div_euclid(7),
            Freq::Monthly => month_number(date) - month_number(self.start),
            Freq::Yearly => i64::from(date.year()) - i64::from(self.start.year()),
            _ => days_between(self.start, date),
        }
    }

    /// The first and last day of a period, or `None` when it is past the last year that
    /// dates can have.
    fn span(&self, period: i64) -> Option<(Date, Date)> {
        // Days counted from the start. A week can be cut short by either end of the calendar.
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
        // Past the end, `day` gives the last date there is, which is in an earlier period.
        (self.period_of(first) == period).then_some((first, last))
    }

    /// How many periods there are in 400 years.
    ///
    /// The calendar repeats exactly after that time, because it is also a whole number of
    /// weeks. Whatever the interval, this many periods in a row that are in phase go through
    /// every combination of date, weekday and leap year the rule will ever meet. If none of
    /// them has a matching day, none ever will.
    fn periods_in_a_cycle(&self) -> i64 {
        match self.rule.freq {
            Freq::Weekly => 20_871,
            Freq::Monthly => 4_800,
            Freq::Yearly => 400,
            _ => 146_097,
        }
    }

    /// The matching days of the next period that has any, unless it begins after `last`.
    ///
    /// Every period is charged before it is looked at, whether or not it has a matching day,
    /// so a rule that never matches still stops.
    pub fn next(&mut self, last: Date, budget: &Budget) -> Result<Next<'_>> {
        // A year costs as much as the months in it.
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

    /// Collects the matching days from `first` to `last`.
    fn find(&mut self, first: Date, last: Date) {
        let mut day = Some(first);
        while let Some(date) = day.filter(|date| *date <= last) {
            // A month the rule leaves out is passed over whole.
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
