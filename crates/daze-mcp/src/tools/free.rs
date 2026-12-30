//! Finds time that nothing blocks.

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
/// A result ends after the day on which it reaches this many.
const MOST_SLOTS: usize = 100;
const USUAL_MINUTES: u32 = 30;

pub(super) const TOOLS: &[Spec] = &[Spec {
    name: "find_free_time",
    title: "Find free time",
    description: "Finds the gaps between events within working hours, from now on. Events shown \
                  as free and invitations the user declined don't count. An all-day event that \
                  is shown as busy blocks its whole days, which are then listed.",
    changes: false,
    destroys: false,
    about_reminders: false,
    schemas: schemas::<FindFreeTime, FreeTime>,
    run: |reach, arguments| run(arguments, |input| find(reach, &input)),
}];

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FindFreeTime {
    /// The first day, such as 2027-03-14.
    first_date: String,
    /// The last day, which is included. Without it, only the first day. At most 92 days.
    last_date: Option<String>,
    /// The shortest gap that is useful, in minutes. 30 by default.
    min_minutes: Option<u32>,
    /// When each day begins, such as 09:00, which is the default.
    day_start: Option<String>,
    /// When each day ends. 17:00 by default. 24:00 is midnight at the end of the day.
    day_end: Option<String>,
    /// The days of the week to look at. Monday to Friday by default.
    weekdays: Option<Vec<WeekdayName>>,
    /// Only events in these calendars count. Without it, all that the user shows in Daze.
    calendar_ids: Option<Vec<String>>,
    /// The IANA zone of the days and hours. The user's own by default.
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
    /// The current time.
    now: String,
    /// The zone of every time here.
    time_zone: String,
    free: Vec<Slot>,
    /// Days that an all-day event blocks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    blocked_dates: Vec<String>,
    /// There is more free time than is listed. Ask again with this as first_date.
    #[serde(skip_serializing_if = "Option::is_none")]
    continue_from: Option<String>,
    /// Calendars that couldn't be read just now. The user may be busy at these times.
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

/// The hours to look at, on the clock. No end is midnight at the end of the day.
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
        return Err("day_end has to be later than day_start.".into());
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
    // Yesterday's gaps are of no use to anyone.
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

/// What is left of a span without the busy times, which are sorted by their start.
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
