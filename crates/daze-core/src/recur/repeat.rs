//! Translating between rule text and the choices in the event editor.

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

use super::frame::Frame;
use super::rule::{ByDay, Freq, Rule, WEEKDAY_CODES};
use crate::error::{Error, Result};
use crate::model::{EventTime, Frequency, MonthlyMode, RepeatEnd, RepeatRule, Weekday};

const WEEKDAYS: [Weekday; 7] = [
    Weekday::Monday,
    Weekday::Tuesday,
    Weekday::Wednesday,
    Weekday::Thursday,
    Weekday::Friday,
    Weekday::Saturday,
    Weekday::Sunday,
];

fn offset(weekday: Weekday) -> usize {
    WEEKDAYS
        .iter()
        .position(|known| *known == weekday)
        .unwrap_or(0)
}

/// A date's weekday position in its month, the way the editor names it: "last" whenever it
/// is the last one, otherwise first to fourth. The fourth Friday of a month with four is
/// therefore "last", never "fourth".
pub(super) fn month_position(date: Date) -> ByDay {
    let last = date.day() + 7 > date.days_in_month();
    ByDay {
        weekday: date.weekday().to_monday_zero_offset(),
        nth: if last {
            -1
        } else {
            i16::from((date.day() - 1) / 7 + 1)
        },
    }
}

pub(super) fn by_day_text(day: ByDay) -> String {
    let code = WEEKDAY_CODES[day.weekday.rem_euclid(7) as usize];
    match day.nth {
        0 => code.to_string(),
        nth => format!("{nth}{code}"),
    }
}

/// Whether weeks beginning on `week_start` group these weekdays the way Monday weeks do.
fn like_monday_weeks(days: &[ByDay], week_start: i8) -> bool {
    days.iter().all(|day| day.weekday >= week_start)
        || days.iter().all(|day| day.weekday < week_start)
}

/// The editor's structured view of an `RRULE` body. `None` means the rule is outside what
/// the simple editor offers ("Custom"), and must be left untouched.
///
/// The conversion keeps the meaning, not the spelling: `FREQ=WEEKLY;INTERVAL=1` comes back
/// as `FREQ=WEEKLY`, and an `UNTIL` in the middle of a day comes back as the end of the last
/// day it allows. Rules made by [`repeat_rule_to_rrule`] come back exactly.
pub fn repeat_rule_from_rrule(rule: &str, start: &EventTime) -> Option<RepeatRule> {
    let rule = Rule::parse(rule).ok()?;
    // The device's zone only matters for the instants of floating and all-day events, and
    // nothing below looks at those.
    let frame = Frame::new(start, &TimeZone::UTC).ok()?;
    from_parsed(&rule, &frame, frame.start)
}

fn from_parsed(rule: &Rule, frame: &Frame, start: DateTime) -> Option<RepeatRule> {
    let unsupported = !rule.by_set_pos.is_empty()
        || !rule.by_year_day.is_empty()
        || !rule.by_week_no.is_empty()
        || !rule.by_hour.is_empty()
        || !rule.by_minute.is_empty()
        || !rule.by_second.is_empty();
    if unsupported {
        return None;
    }
    let day = start.date();
    let no_days = rule.by_day.is_empty() && rule.by_month_day.is_empty();
    let mut weekdays = Vec::new();
    let mut monthly = MonthlyMode::DayOfMonth;
    let frequency = match rule.freq {
        Freq::Daily if no_days && rule.by_month.is_empty() => Frequency::Daily,
        Freq::Weekly if rule.by_month.is_empty() => {
            if rule.interval > 1 && !like_monday_weeks(&rule.by_day, rule.week_start) {
                return None;
            }
            weekdays = rule
                .by_day
                .iter()
                .map(|day| WEEKDAYS[day.weekday as usize])
                .collect();
            Frequency::Weekly
        }
        Freq::Monthly if rule.by_month.is_empty() => {
            if rule.by_day.is_empty() {
                if !no_days && rule.by_month_day != [day.day()] {
                    return None;
                }
            } else {
                if !rule.by_month_day.is_empty() || rule.by_day != [month_position(day)] {
                    return None;
                }
                monthly = MonthlyMode::WeekdayOfMonth;
            }
            Frequency::Monthly
        }
        Freq::Yearly if rule.by_day.is_empty() => {
            let month_fits = rule.by_month.is_empty() || rule.by_month == [day.month() as u8];
            // Without BYMONTH, BYMONTHDAY means that day in every month.
            let day_fits = rule.by_month_day.is_empty()
                || (rule.by_month_day == [day.day()] && !rule.by_month.is_empty());
            if !month_fits || !day_fits {
                return None;
            }
            Frequency::Yearly
        }
        _ => return None,
    };
    let end = match (rule.count, rule.until) {
        (None, None) => RepeatEnd::Never,
        (Some(count), None) => RepeatEnd::Count(count),
        (None, Some(until)) => RepeatEnd::Until(frame.last_day(until).ok()?),
        (Some(_), Some(_)) => return None,
    };
    Some(RepeatRule {
        frequency,
        interval: rule.interval,
        weekdays,
        monthly,
        end,
    })
}

/// Writes the editor's choices as an `RRULE` body for a series starting at `start`.
///
/// `weekdays` only counts for a weekly rule and `monthly` only for a monthly one.
pub fn repeat_rule_to_rrule(
    rule: &RepeatRule,
    start: &EventTime,
    device_zone: &TimeZone,
) -> Result<String> {
    let invalid = |why: &str| Err(Error::InvalidRecurrence(why.to_string()));
    let frame = Frame::new(start, device_zone)?;
    let day = frame.start.date();
    if rule.interval == 0 || rule.interval > u32::from(u16::MAX) {
        return invalid("the interval must be between 1 and 65535");
    }
    let mut text = match rule.frequency {
        Frequency::Daily => "FREQ=DAILY",
        Frequency::Weekly => "FREQ=WEEKLY",
        Frequency::Monthly => "FREQ=MONTHLY",
        Frequency::Yearly => "FREQ=YEARLY",
    }
    .to_string();
    if rule.interval > 1 {
        text.push_str(&format!(";INTERVAL={}", rule.interval));
    }
    if rule.frequency == Frequency::Weekly && !rule.weekdays.is_empty() {
        let mut offsets: Vec<_> = rule.weekdays.iter().map(|day| offset(*day)).collect();
        offsets.sort_unstable();
        offsets.dedup();
        let codes: Vec<_> = offsets.iter().map(|at| WEEKDAY_CODES[*at]).collect();
        text.push_str(&format!(";BYDAY={}", codes.join(",")));
    }
    if rule.frequency == Frequency::Monthly && rule.monthly == MonthlyMode::WeekdayOfMonth {
        text.push_str(&format!(";BYDAY={}", by_day_text(month_position(day))));
    }
    match rule.end {
        RepeatEnd::Never => {}
        RepeatEnd::Count(0) => return invalid("a series needs at least one occurrence"),
        RepeatEnd::Count(count) => text.push_str(&format!(";COUNT={count}")),
        RepeatEnd::Until(last) if last < day => {
            return invalid("a series can't end before it starts");
        }
        RepeatEnd::Until(last) => {
            text.push_str(&format!(";UNTIL={}", frame.until_day_text(last)?));
        }
    }
    Ok(text)
}
