//! Finding the dates a rule falls on, with the `rrule` crate.
//!
//! The crate only ever sees midnights in UTC and the rule's date parts. That avoids its
//! trouble with daylight saving changes, and four more of its limits are worked around
//! here and in [`super::rule`]:
//!
//! - It intersects a mixed `BYDAY` such as `TH,-2SA` instead of joining the two, and it
//!   rejects some legal positions (`-5MO`). It gets the plain weekdays, and the positions
//!   are checked afterwards.
//! - It misses the days in January that belong to the last week of some years, so
//!   `BYWEEKNO` is checked afterwards as well.
//! - It counts `BYSETPOS` in a first week cut short by the series start, so `BYSETPOS` is
//!   applied by the caller to whole periods.
//! - It always starts from `DTSTART`. Since the dates of a rule that has been
//!   [filled](super::rule::Rule::filled) only depend on the start through the phase of
//!   `INTERVAL`, a rule without `COUNT` can begin at any period in phase, close to the
//!   window. That is what makes an old daily series cheap.

use chrono::{Datelike, TimeZone as _};
use jiff::ToSpan;
use jiff::civil::Date;
use rrule::{NWeekday, RRule, RRuleSet, RRuleSetIter, Tz};

use super::budget::Budget;
use super::rule::{Freq, Rule};
use crate::error::{Error, Result};

/// The dates of a daily or longer rule in order, starting with the first period (day,
/// week, month or year) that isn't wholly before a given date.
pub(super) struct Days<'a> {
    rule: &'a Rule,
    dates: RRuleSetIter,
    /// The start of the week the series starts in, which numbers the weeks.
    first_week: Date,
    /// The period the crate has reached, for charging the empty ones it stepped over.
    reached: i64,
}

fn bad_date(e: impl std::fmt::Display) -> Error {
    Error::InvalidRecurrence(format!("a date is out of range: {e}"))
}

fn days_between(from: Date, to: Date) -> i64 {
    to.duration_since(from).as_hours() / 24
}

impl<'a> Days<'a> {
    /// `from` picks where to begin. It must be on or after the series' `start`.
    pub fn new(rule: &'a Rule, start: Date, from: Date) -> Result<Self> {
        let interval = i64::from(rule.interval);
        let into_week = (start.weekday().to_monday_zero_offset() - rule.week_start).rem_euclid(7);
        let first_week = start.saturating_sub(i64::from(into_week).days());
        let month_number = |date: Date| i64::from(date.year()) * 12 + i64::from(date.month()) - 1;
        // The latest period in phase with the start that isn't after `from`.
        let in_phase = |elapsed: i64| elapsed.div_euclid(interval).max(0) * interval;
        let anchor = match rule.freq {
            Freq::Weekly => {
                let weeks = in_phase(days_between(first_week, from) / 7);
                first_week
                    .checked_add((weeks * 7).days())
                    .map_err(bad_date)?
            }
            Freq::Monthly => {
                let month =
                    month_number(start) + in_phase(month_number(from) - month_number(start));
                Date::new(
                    month.div_euclid(12) as i16,
                    month.rem_euclid(12) as i8 + 1,
                    1,
                )
                .map_err(bad_date)?
            }
            Freq::Yearly => {
                let years = in_phase(i64::from(from.year()) - i64::from(start.year()));
                Date::new((i64::from(start.year()) + years) as i16, 1, 1).map_err(bad_date)?
            }
            _ => start
                .checked_add(in_phase(days_between(start, from)).days())
                .map_err(bad_date)?,
        };

        let frequency = match rule.freq {
            Freq::Weekly => rrule::Frequency::Weekly,
            Freq::Monthly => rrule::Frequency::Monthly,
            Freq::Yearly => rrule::Frequency::Yearly,
            _ => rrule::Frequency::Daily,
        };
        let weekday =
            |offset: i8| chrono::Weekday::try_from(offset as u8).unwrap_or(chrono::Weekday::Mon);
        let mut weekdays: Vec<_> = rule.by_day.iter().map(|day| day.weekday).collect();
        weekdays.dedup();
        let months: Vec<_> = rule
            .by_month
            .iter()
            .filter_map(|month| chrono::Month::try_from(*month).ok())
            .collect();
        let interval = u16::try_from(rule.interval)
            .map_err(|_| Error::InvalidRecurrence("INTERVAL is too large".to_string()))?;
        let bridged = RRule::new(frequency)
            .interval(interval)
            .week_start(weekday(rule.week_start))
            .by_month(&months)
            .by_month_day(rule.by_month_day.clone())
            .by_year_day(rule.by_year_day.clone())
            .by_weekday(
                weekdays
                    .into_iter()
                    .map(|offset| NWeekday::Every(weekday(offset)))
                    .collect(),
            );
        let midnight = Tz::UTC
            .with_ymd_and_hms(
                i32::from(anchor.year()),
                anchor.month() as u32,
                anchor.day() as u32,
                0,
                0,
                0,
            )
            .single()
            .ok_or_else(|| bad_date(anchor))?;
        let bridged = bridged
            .validate(midnight)
            .map_err(|e| Error::InvalidRecurrence(e.to_string()))?;
        // `limit` makes the crate give up after 100,000 empty periods in a row. Its iterator
        // doesn't say that it did, but this rule has no end of its own, so the iterator
        // ending always means that there is nothing more within reach.
        let dates = RRuleSet::new(midnight).rrule(bridged).limit().into_iter();
        let mut days = Self {
            rule,
            dates,
            first_week,
            reached: 0,
        };
        days.reached = days.period(anchor);
        Ok(days)
    }

    /// A number shared by the dates in one period of the rule, for `BYSETPOS`.
    pub fn period(&self, date: Date) -> i64 {
        match self.rule.freq {
            Freq::Weekly => days_between(self.first_week, date).div_euclid(7),
            Freq::Monthly => i64::from(date.year()) * 12 + i64::from(date.month()),
            Freq::Yearly => i64::from(date.year()),
            _ => days_between(self.first_week, date),
        }
    }
}

/// What [`Days::next`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Next {
    Date(Date),
    /// The next date, if there is one, is after the last one asked for.
    PastEnd,
    /// The rule has no more dates within reach, so asking about a later range is pointless.
    Dry,
}

impl Days<'_> {
    /// The next date up to and including `last`.
    ///
    /// Every date the crate gives is charged and checked against `last` before this module's
    /// own filters see it, so a rule whose dates are all rejected still stops. Periods the
    /// crate went through without giving a date are charged too, though only once it comes
    /// back: a single call can cost its limit of 100,000 periods and no more.
    pub fn next(&mut self, last: Date, budget: &Budget) -> Result<Next> {
        const CRATE_LIMIT: i64 = 100_000;
        // The crate looks at each day of a year, which costs more than a day or a month.
        let weight = if self.rule.freq == Freq::Yearly {
            12
        } else {
            1
        };
        let interval = i64::from(self.rule.interval);
        loop {
            let date = self.dates.next().and_then(|next| {
                let year = i16::try_from(next.year()).ok()?;
                Date::new(year, next.month() as i8, next.day() as i8).ok()
            });
            let Some(date) = date else {
                let left = (self.period(Date::MAX) - self.reached) / interval;
                budget.spend((left.clamp(1, CRATE_LIMIT) * weight) as usize)?;
                return Ok(Next::Dry);
            };
            let period = self.period(date);
            let stepped = (period - self.reached) / interval;
            self.reached = period;
            budget.spend((stepped * weight).max(1) as usize)?;
            if date > last {
                return Ok(Next::PastEnd);
            }
            if self.rule.matches_weekday(date) && self.rule.matches_week(date) {
                return Ok(Next::Date(date));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    /// Every date in the range that the rule's own predicate allows, one day at a time.
    fn by_hand(rule: &Rule, start: Date, until: Date) -> Vec<Date> {
        start
            .series(1.day())
            .take_while(|day| *day < until)
            .filter(|day| rule.matches_date(*day))
            .collect()
    }

    /// The dates from `from` up to but not including `until`.
    fn found(rule: &Rule, start: Date, begin: Date, from: Date, until: Date) -> Vec<Date> {
        let budget = Budget::new();
        let mut days = Days::new(rule, start, begin).unwrap();
        let mut found = Vec::new();
        while let Next::Date(day) = days.next(until.yesterday().unwrap(), &budget).unwrap() {
            found.push(day);
        }
        found.retain(|day| *day >= from);
        found
    }

    #[test]
    fn the_crate_and_a_day_by_day_check_agree() {
        let start = date(2023, 1, 1);
        let until = date(2033, 1, 1);
        for text in [
            "FREQ=DAILY",
            "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR",
            "FREQ=DAILY;BYMONTH=2,3;BYMONTHDAY=-1,1",
            "FREQ=WEEKLY;BYDAY=TU,SU",
            "FREQ=WEEKLY;BYDAY=MO,SA;WKST=WE;BYMONTH=1,12",
            "FREQ=MONTHLY;BYMONTHDAY=31",
            "FREQ=MONTHLY;BYMONTHDAY=-1,-31,15",
            "FREQ=MONTHLY;BYDAY=TH,-2SA",
            "FREQ=MONTHLY;BYDAY=-5MO,5FR",
            "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13",
            "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
            "FREQ=YEARLY;BYDAY=20MO,-1SU,-53WE",
            "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH",
            "FREQ=YEARLY;BYYEARDAY=1,60,366,-1,-366",
            "FREQ=YEARLY;BYDAY=TU",
            "FREQ=YEARLY;BYWEEKNO=1,-1;BYDAY=SA,MO;WKST=SU",
        ] {
            let rule = Rule::parse(text).unwrap().filled(start.at(0, 0, 0, 0));
            for from in [start, date(2027, 5, 19)] {
                let found = found(&rule, start, from, from, until);
                assert_eq!(found, by_hand(&rule, from, until), "{text} from {from}");
            }
        }
    }

    #[test]
    fn week_numbers_agree_with_the_iso_calendar() {
        let start = date(2015, 1, 1);
        let until = date(2060, 1, 1);
        for week in [1i8, 2, 20, 52, 53, -1, -2, -53] {
            let text = format!("FREQ=YEARLY;BYWEEKNO={week};BYDAY=MO,TU,WE,TH,FR,SA,SU");
            let rule = Rule::parse(&text).unwrap().filled(start.at(0, 0, 0, 0));
            let found = found(&rule, start, start, start, until);
            let expected: Vec<_> = start
                .series(1.day())
                .take_while(|day| *day < until)
                .filter(|day| {
                    let iso = day.iso_week_date();
                    iso.week() == week || iso.week() - iso.weeks_in_year() - 1 == week
                })
                .collect();
            assert_eq!(found, expected, "week {week}");
        }
    }

    #[test]
    fn starting_near_the_window_keeps_the_interval_in_phase() {
        let start = date(2001, 1, 31);
        for text in [
            "FREQ=DAILY;INTERVAL=11",
            "FREQ=WEEKLY;INTERVAL=3;BYDAY=MO,WE,SU",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=SU",
            "FREQ=MONTHLY;INTERVAL=5",
            "FREQ=YEARLY;INTERVAL=3",
        ] {
            let rule = Rule::parse(text).unwrap().filled(start.at(0, 0, 0, 0));
            let from = date(2027, 6, 1);
            let until = date(2047, 6, 1);
            let dates = |begin| found(&rule, start, begin, from, until);
            assert!(!dates(from).is_empty());
            assert_eq!(dates(start), dates(from), "{text}");
        }
    }

    #[test]
    fn dates_the_filters_reject_are_charged_and_stop_at_the_last_date() {
        // The crate gives every day of every year, and at most two of each year pass.
        let start = date(1, 1, 1);
        let rule = Rule::parse("FREQ=YEARLY;BYDAY=53MO,-53TU,53WE,-53TH,53FR,-53SA,53SU")
            .unwrap()
            .filled(start.at(0, 0, 0, 0));
        // Asking for ten years costs at most the days in them, plus the periods.
        let budget = Budget::new();
        let mut days = Days::new(&rule, start, start).unwrap();
        while let Next::Date(_) = days.next(date(10, 12, 31), &budget).unwrap() {}
        assert!(budget.spent() <= 11 * (366 + 12), "{}", budget.spent());
        // Asking for all of them runs out of budget instead of going through 3.6 million.
        let budget = Budget::new();
        let mut days = Days::new(&rule, start, start).unwrap();
        let end = loop {
            match days.next(Date::MAX, &budget) {
                Ok(Next::Date(_)) => {}
                other => break other,
            }
        };
        assert!(matches!(end, Err(Error::InvalidRecurrence(_))));
    }
}
