//! Repeat rules in the terms of the system's calendar store.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::frame::{Frame, Kind, timestamp};
use super::repeat::by_day_text;
use super::rule::{ByDay, Freq, Rule, WEEKDAY_CODES, utc_text};
use crate::error::{Error, Result};
use crate::model::{EventTime, to_civil, to_instant};
use crate::platform::{SystemFrequency, SystemRule, SystemRuleEnd, SystemWeekday};

/// Writes a rule of the system's store as an `RRULE` body. `start` is any occurrence of the
/// series: it only says how the end is written.
pub(crate) fn rrule_from_system(
    rule: &SystemRule,
    start: &EventTime,
    device_zone: &TimeZone,
) -> Result<String> {
    let mut text = match rule.frequency {
        SystemFrequency::Daily => "FREQ=DAILY",
        SystemFrequency::Weekly => "FREQ=WEEKLY",
        SystemFrequency::Monthly => "FREQ=MONTHLY",
        SystemFrequency::Yearly => "FREQ=YEARLY",
    }
    .to_string();
    if rule.interval > 1 {
        text.push_str(&format!(";INTERVAL={}", rule.interval));
    }
    let days: Vec<String> = rule
        .days_of_week
        .iter()
        .map(|day| {
            by_day_text(ByDay {
                weekday: monday_offset(day.weekday),
                nth: day.week_number as i16,
            })
        })
        .collect();
    let numbers = |list: &[i32]| list.iter().map(i32::to_string).collect::<Vec<_>>();
    for (name, values) in [
        ("BYDAY", days),
        ("BYMONTHDAY", numbers(&rule.days_of_month)),
        ("BYMONTH", numbers(&rule.months_of_year)),
        ("BYWEEKNO", numbers(&rule.weeks_of_year)),
        ("BYYEARDAY", numbers(&rule.days_of_year)),
        ("BYSETPOS", numbers(&rule.set_positions)),
    ] {
        if !values.is_empty() {
            text.push_str(&format!(";{name}={}", values.join(",")));
        }
    }
    // Monday is what a rule without WKST means, and 0 is the store's "not set".
    if !matches!(rule.first_day_of_week, 0 | 2) {
        let code = WEEKDAY_CODES[monday_offset(rule.first_day_of_week) as usize];
        text.push_str(&format!(";WKST={code}"));
    }
    match rule.end {
        SystemRuleEnd::Never => {}
        SystemRuleEnd::Count(count) => text.push_str(&format!(";COUNT={count}")),
        SystemRuleEnd::Until(last) => {
            // The other two kinds of time have no instants of their own, so the store gives
            // them in the device's zone.
            let last = match Frame::new(start, device_zone)?.kind {
                Kind::Zoned => utc_text(last.as_second())?,
                Kind::Floating => to_civil(last, device_zone)
                    .strftime("%Y%m%dT%H%M%S")
                    .to_string(),
                Kind::AllDay => last_date(last, device_zone).strftime("%Y%m%d").to_string(),
            };
            text.push_str(&format!(";UNTIL={last}"));
        }
    }
    Ok(text)
}

/// The other way around. The store has no rules for times of day.
pub(crate) fn rrule_to_system(
    text: &str,
    start: &EventTime,
    device_zone: &TimeZone,
) -> Result<SystemRule> {
    let rule = Rule::parse(text)?;
    let unsupported =
        || Error::InvalidRecurrence("iCloud calendars can't hold this repeat rule".to_string());
    if !(rule.by_hour.is_empty() && rule.by_minute.is_empty() && rule.by_second.is_empty()) {
        return Err(unsupported());
    }
    let end = match (rule.count, rule.until) {
        (Some(count), _) => SystemRuleEnd::Count(count),
        (None, None) => SystemRuleEnd::Never,
        (None, Some(until)) => {
            let frame = Frame::new(start, device_zone)?;
            let last = frame.until(until)?;
            SystemRuleEnd::Until(match frame.kind {
                Kind::Zoned => timestamp(last)?,
                Kind::Floating => to_instant(frame.civil(last)?, device_zone)?,
                // Noon is on the right day whether the store goes on to read the date in
                // the device's zone or in UTC.
                Kind::AllDay => to_instant(frame.civil(last)?.date().at(12, 0, 0, 0), device_zone)?,
            })
        }
    };
    Ok(SystemRule {
        frequency: match rule.freq {
            Freq::Daily => SystemFrequency::Daily,
            Freq::Weekly => SystemFrequency::Weekly,
            Freq::Monthly => SystemFrequency::Monthly,
            Freq::Yearly => SystemFrequency::Yearly,
            _ => return Err(unsupported()),
        },
        interval: rule.interval,
        days_of_week: rule
            .by_day
            .iter()
            .map(|day| SystemWeekday {
                weekday: (day.weekday as u8 + 1) % 7 + 1,
                week_number: day.nth.into(),
            })
            .collect(),
        days_of_month: rule.by_month_day.iter().map(|n| (*n).into()).collect(),
        months_of_year: rule.by_month.iter().map(|n| (*n).into()).collect(),
        weeks_of_year: rule.by_week_no.iter().map(|n| (*n).into()).collect(),
        days_of_year: rule.by_year_day.iter().map(|n| (*n).into()).collect(),
        set_positions: rule.by_set_pos.clone(),
        first_day_of_week: (rule.week_start as u8 + 1) % 7 + 1,
        end,
    })
}

/// The date an all-day rule ends on. Whether the store means a date's midnight in UTC or in
/// the device's zone isn't documented, and only the former falls on a UTC midnight.
fn last_date(last: Timestamp, device_zone: &TimeZone) -> Date {
    let in_utc = to_civil(last, &TimeZone::UTC);
    if in_utc == in_utc.date().at(0, 0, 0, 0) {
        in_utc.date()
    } else {
        to_civil(last, device_zone).date()
    }
}

/// Days after Monday, from the store's numbers, which start with Sunday as 1.
fn monday_offset(weekday: u8) -> i8 {
    ((i32::from(weekday) + 5) % 7) as i8
}
