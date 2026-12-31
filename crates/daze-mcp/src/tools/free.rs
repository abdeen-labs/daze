//! Finds available time slots between busy events.

use std::collections::BTreeSet;

use daze_core::engine::OccurrenceItem;
use daze_core::model::{RsvpStatus, Weekday};
use jiff::civil::{Date, Time};
use jiff::{Timestamp, ToSpan};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

use super::moment::{self, Clock};
use super::read::around;
use super::{Outcome, Reach, Spec, run, schemas};

const MOST_DAYS: i32 = 92;
/// Stops after completing the day that reaches this slot count.
const MOST_SLOTS: usize = 100;
const USUAL_MINUTES: u32 = 30;

pub(super) const TOOLS: &[Spec] = &[Spec {
    name: "find_free_time",
    title: "Find free time",
    description: "Finds open time slots between busy events within working hours, starting from \
                  now. Events marked as free and declined invitations do not block time. Busy \
                  all-day events block their entire days and are listed in blocked_dates.",
    changes: false,
    destroys: false,
    about_reminders: false,
    schemas: schemas::<FindFreeTime, FreeTime>,
    run: |reach, arguments| run(arguments, |input| find(reach, &input)),
}];

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FindFreeTime {
    /// First date to check (inclusive), e.g., 2027-03-14.
    first_date: String,
    /// Last date to check (inclusive). Defaults to first_date. Maximum range is 92 days.
    last_date: Option<String>,
    /// Minimum slot duration in minutes. Defaults to 30.
    min_minutes: Option<u32>,
    /// Start of working hours in HH:MM format. Defaults to 09:00.
    day_start: Option<String>,
    /// End of working hours in HH:MM format. Defaults to 17:00. Use 24:00 for end of day.
    day_end: Option<String>,
    /// Days of the week to include. Defaults to Monday through Friday.
    weekdays: Option<Vec<WeekdayName>>,
    /// Limit checks to these calendar IDs. Defaults to all calendars visible in Daze.
    calendar_ids: Option<Vec<String>>,
    /// IANA time zone for dates and working hours. Defaults to the user's device time zone.
    time_zone: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub(super) enum WeekdayName {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl From<WeekdayName> for Weekday {
    fn from(day: WeekdayName) -> Self {
        match day {
            WeekdayName::Monday => Weekday::Monday,
            WeekdayName::Tuesday => Weekday::Tuesday,
            WeekdayName::Wednesday => Weekday::Wednesday,
            WeekdayName::Thursday => Weekday::Thursday,
            WeekdayName::Friday => Weekday::Friday,
            WeekdayName::Saturday => Weekday::Saturday,
            WeekdayName::Sunday => Weekday::Sunday,
        }
    }
}

impl WeekdayName {
    fn of(date: Date) -> Self {
        use jiff::civil::Weekday as Day;
        match date.weekday() {
            Day::Monday => Self::Monday,
            Day::Tuesday => Self::Tuesday,
            Day::Wednesday => Self::Wednesday,
            Day::Thursday => Self::Thursday,
            Day::Friday => Self::Friday,
            Day::Saturday => Self::Saturday,
            Day::Sunday => Self::Sunday,
        }
    }
}

#[derive(Serialize, JsonSchema)]
struct FreeTime {
    /// Current time.
    now: String,
    /// IANA time zone for all timestamps in this response.
    time_zone: String,
    free: Vec<Slot>,
    /// Dates blocked by busy all-day events.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    blocked_dates: Vec<String>,
    /// More slots are available. Call again with this value as first_date.
    #[serde(skip_serializing_if = "Option::is_none")]
    continue_from: Option<String>,
    /// Calendars that could not be read; the user may be busy during listed slots.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unread_calendars: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct Slot {
    start: String,
    end: String,
    minutes: i64,
}

/// Daily working-hours window. `end: None` represents midnight at the end of the day (24:00).
struct Hours {
    start: Time,
    end: Option<Time>,
}

fn hours(input: &FindFreeTime) -> Outcome<Hours> {
    let read = |field, text: &Option<String>, usual| match text {
        Some(text) => moment::time_of_day(field, text),
        None => Ok(usual),
    };
    let start = read("day_start", &input.day_start, Time::constant(9, 0, 0, 0))?;
    let end = match input.day_end.as_deref().map(str::trim) {
        Some("24:00") => None,
        _ => Some(read(
            "day_end",
            &input.day_end,
            Time::constant(17, 0, 0, 0),
        )?),
    };
    if end.is_some_and(|end| end <= start) {
        return Err("day_end must be later than day_start.".into());
    }
    Ok(Hours { start, end })
}

fn blocks(item: &OccurrenceItem) -> bool {
    !item.is_free && item.rsvp != Some(RsvpStatus::Declined)
}

fn find(reach: &Reach<'_>, input: &FindFreeTime) -> Outcome<FreeTime> {
    let clock = reach.clock(input.time_zone.as_deref())?;
    let (first, last) = moment::range(&input.first_date, input.last_date.as_deref(), MOST_DAYS)?;
    let hours = hours(input)?;
    let shortest = i64::from(input.min_minutes.unwrap_or(USUAL_MINUTES).max(1));
    let is_wanted = |date: Date| {
        let day = WeekdayName::of(date);
        match &input.weekdays {
            Some(days) => days.contains(&day),
            None => !matches!(day, WeekdayName::Saturday | WeekdayName::Sunday),
        }
    };
    let calendars = reach.chosen(input.calendar_ids.as_deref())?;
    let found = reach
        .engine
        .occurrences_in(&calendars, around(clock.days(first, last)?))?;

    let mut blocked = BTreeSet::new();
    let mut busy = Vec::new();
    for item in found
        .items
        .iter()
        .filter(|item| reach.includes(item) && blocks(item))
    {
        match item.all_day {
            Some(days) => blocked.extend(
                days.start
                    .max(first)
                    .series(1.day())
                    .take_while(|date| *date < days.end && *date <= last),
            ),
            None => busy.push((item.start, item.end)),
        }
    }
    busy.sort();

    let mut free = Vec::new();
    let mut continue_from = None;
    // Skip dates in the past.
    for date in first.max(clock.today()).series(1.day()) {
        if date > last {
            break;
        }
        if free.len() >= MOST_SLOTS {
            continue_from = Some(date.to_string());
            break;
        }
        if !is_wanted(date) || blocked.contains(&date) {
            continue;
        }
        let (start, end) = opening(&clock, &hours, date)?;
        for (start, end) in gaps(start.max(next_minute(clock.now)), end, &busy) {
            let minutes = end.duration_since(start).as_mins();
            if minutes >= shortest {
                free.push(Slot {
                    start: clock.show(start),
                    end: clock.show(end),
                    minutes,
                });
            }
        }
    }
    Ok(FreeTime {
        free,
        blocked_dates: blocked
            .into_iter()
            .filter(|date| is_wanted(*date))
            .map(|date| date.to_string())
            .collect(),
        continue_from,
        unread_calendars: reach.names(&found.unread),
        now: clock.show(clock.now),
        time_zone: clock.name,
    })
}

fn opening(clock: &Clock, hours: &Hours, date: Date) -> Outcome<(Timestamp, Timestamp)> {
    let end = match hours.end {
        Some(end) => clock.instant(date.to_datetime(end))?,
        None => clock.days(date, date)?.end,
    };
    Ok((clock.instant(date.to_datetime(hours.start))?, end))
}

fn next_minute(now: Timestamp) -> Timestamp {
    let seconds = now.as_second();
    let whole = seconds.div_euclid(60) * 60;
    if whole == seconds && now.subsec_nanosecond() == 0 {
        return now;
    }
    Timestamp::from_second(whole + 60).unwrap_or(now)
}

/// Returns free intervals within `[start, end)` after subtracting sorted `busy` intervals.
fn gaps(
    start: Timestamp,
    end: Timestamp,
    busy: &[(Timestamp, Timestamp)],
) -> Vec<(Timestamp, Timestamp)> {
    let mut gaps = Vec::new();
    let mut from = start;
    for &(busy_start, busy_end) in busy {
        if busy_start >= end {
            break;
        }
        if busy_start > from {
            gaps.push((from, busy_start));
        }
        from = from.max(busy_end);
    }
    if from < end {
        gaps.push((from, end));
    }
    gaps
}
