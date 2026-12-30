//! Dates and times as assistants read and write them.

use daze_core::model::{EventTime, Window, Zone, to_civil, to_instant};
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use super::{Outcome, ToolError};

/// The current time, and the zone that a call's times are in.
pub(super) struct Clock {
    pub now: Timestamp,
    pub zone: TimeZone,
    /// The IANA name of `zone`.
    pub name: String,
    /// The device's zone, which all-day events and events without a zone follow.
    pub device: TimeZone,
}

impl Clock {
    pub fn new(now: Timestamp, zone: Option<&str>, device: &str) -> Outcome<Self> {
        let find = |name: &str| {
            TimeZone::get(name).map_err(|_| {
                ToolError(format!(
                    "There is no time zone {name:?}. Use an IANA name such as America/New_York."
                ))
            })
        };
        let zone = find(zone.unwrap_or(device))?;
        Ok(Self {
            now,
            name: zone.iana_name().unwrap_or("UTC").to_string(),
            zone,
            device: find(device)?,
        })
    }

    pub fn show(&self, instant: Timestamp) -> String {
        show(to_civil(instant, &self.zone))
    }

    pub fn today(&self) -> Date {
        to_civil(self.now, &self.zone).date()
    }

    /// From the start of `first` to the end of `last`.
    pub fn days(&self, first: Date, last: Date) -> Outcome<Window> {
        let after = last.checked_add(1.day()).map_err(|_| out_of_range())?;
        Ok(Window::new(
            self.instant(first.at(0, 0, 0, 0))?,
            self.instant(after.at(0, 0, 0, 0))?,
        ))
    }

    pub fn instant(&self, civil: DateTime) -> Outcome<Timestamp> {
        to_instant(civil, &self.zone).map_err(|_| out_of_range())
    }

    /// Reads a time of the day. One with an offset is an instant, and is moved to this zone.
    pub fn moment(&self, field: &str, text: &str) -> Outcome<DateTime> {
        let text = text.trim();
        if let Ok(instant) = text.parse::<Timestamp>() {
            return Ok(to_civil(instant, &self.zone));
        }
        let has_time = text.contains(['T', 't', ' ']);
        match text.parse::<DateTime>() {
            Ok(civil) if has_time => Ok(civil),
            Ok(_) => Err(ToolError(format!(
                "{field} needs a time, such as 2027-03-14T09:00. For an all-day event, use \
                 first_date and last_date instead."
            ))),
            Err(_) => Err(ToolError(format!(
                "{field} isn't a date and time. Write it like 2027-03-14T09:00."
            ))),
        }
    }

    /// The same moment as `civil` in this zone, on the clock of `zone`.
    pub fn on_clock_of(&self, civil: DateTime, zone: &Zone) -> Outcome<DateTime> {
        let zone = zone.resolve(&self.device)?;
        if zone == self.zone {
            return Ok(civil);
        }
        Ok(to_civil(self.instant(civil)?, &zone))
    }
}

pub(super) fn out_of_range() -> ToolError {
    "That date is out of range.".into()
}

/// To the minute, unless there are seconds.
pub(super) fn show(civil: DateTime) -> String {
    let format = if civil.second() == 0 {
        "%Y-%m-%dT%H:%M"
    } else {
        "%Y-%m-%dT%H:%M:%S"
    };
    civil.strftime(format).to_string()
}

pub(super) fn date(field: &str, text: &str) -> Outcome<Date> {
    let text = text.trim();
    // A date with a time would parse too, and its time would be lost.
    let parsed = (text.len() == 10).then(|| text.parse().ok()).flatten();
    parsed.ok_or_else(|| {
        ToolError(format!(
            "{field} isn't a date. Write it like 2027-03-14, without a time."
        ))
    })
}

/// The first and last day of a range. Without a last day, it is the first.
pub(super) fn range(first: &str, last: Option<&str>, most: i32) -> Outcome<(Date, Date)> {
    let first = date("first_date", first)?;
    let last = last.map_or(Ok(first), |last| date("last_date", last))?;
    if last < first {
        return Err("last_date is before first_date.".into());
    }
    if first.duration_until(last).as_hours() / 24 >= i64::from(most) {
        return Err(ToolError(format!(
            "That range is too long. Ask for at most {most} days at a time."
        )));
    }
    Ok((first, last))
}

pub(super) fn time_of_day(field: &str, text: &str) -> Outcome<Time> {
    let text = text.trim();
    let parsed = Time::strptime("%H:%M", text).ok();
    parsed.ok_or_else(|| ToolError(format!("{field} isn't a time. Write it like 09:00.")))
}

/// The last day an all-day event covers. The engine counts to the day after it.
pub(super) fn last_day(end: Date) -> Date {
    end.yesterday().unwrap_or(end)
}

pub(super) fn all_day(first: Date, last: Date) -> Outcome<EventTime> {
    Ok(EventTime::AllDay {
        start: first,
        end: last.tomorrow().map_err(|_| out_of_range())?,
    })
}
