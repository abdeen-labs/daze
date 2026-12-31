//! Date and time parsing and formatting for MCP tools.

use daze_core::model::{EventTime, Window, Zone, to_civil, to_instant};
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use super::{Outcome, ToolError};

/// Current timestamp and effective time zone for a tool call.
pub(super) struct Clock {
    pub now: Timestamp,
    pub zone: TimeZone,
    /// IANA name of `zone`.
    pub name: String,
    /// Device time zone, used for all-day and floating events.
    pub device: TimeZone,
}

impl Clock {
    pub fn new(now: Timestamp, zone: Option<&str>, device: &str) -> Outcome<Self> {
        let find = |name: &str| {
            TimeZone::get(name).map_err(|_| {
                ToolError(format!(
                    "Unknown time zone {name:?}. Use an IANA name such as America/New_York."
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

    /// Returns the half-open window from the start of `first` through the end of `last`.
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

    /// Parses a date-time string. Values with an explicit offset are converted into `self.zone`.
    pub fn moment(&self, field: &str, text: &str) -> Outcome<DateTime> {
        let text = text.trim();
        if let Ok(instant) = text.parse::<Timestamp>() {
            return Ok(to_civil(instant, &self.zone));
        }
        let has_time = text.contains(['T', 't', ' ']);
        match text.parse::<DateTime>() {
            Ok(civil) if has_time => Ok(civil),
            Ok(_) => Err(ToolError(format!(
                "{field} requires a time, such as 2027-03-14T09:00. For an all-day event, use \
                 first_date and last_date instead."
            ))),
            Err(_) => Err(ToolError(format!(
                "Invalid date-time for {field}. Use ISO format such as 2027-03-14T09:00."
            ))),
        }
    }

    /// Converts `civil` from `self.zone` into wall-clock time in `zone`.
    pub fn on_clock_of(&self, civil: DateTime, zone: &Zone) -> Outcome<DateTime> {
        let zone = zone.resolve(&self.device)?;
        if zone == self.zone {
            return Ok(civil);
        }
        Ok(to_civil(self.instant(civil)?, &zone))
    }
}

pub(super) fn out_of_range() -> ToolError {
    "Date is out of range.".into()
}

/// Formats a civil date-time to minutes, or to seconds when non-zero.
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
    // Reject date-times here so a time component is not silently discarded.
    let parsed = (text.len() == 10).then(|| text.parse().ok()).flatten();
    parsed.ok_or_else(|| {
        ToolError(format!(
            "Invalid date for {field}. Use YYYY-MM-DD (for example, 2027-03-14) without a time."
        ))
    })
}

/// Parses an inclusive date range (defaulting `last` to `first`) up to `most` days.
pub(super) fn range(first: &str, last: Option<&str>, most: i32) -> Outcome<(Date, Date)> {
    let first = date("first_date", first)?;
    let last = last.map_or(Ok(first), |last| date("last_date", last))?;
    if last < first {
        return Err("last_date cannot be before first_date.".into());
    }
    if first.duration_until(last).as_hours() / 24 >= i64::from(most) {
        return Err(ToolError(format!(
            "Date range is too long. Request at most {most} days at a time."
        )));
    }
    Ok((first, last))
}

pub(super) fn time_of_day(field: &str, text: &str) -> Outcome<Time> {
    let text = text.trim();
    let parsed = Time::strptime("%H:%M", text).ok();
    parsed.ok_or_else(|| {
        ToolError(format!(
            "Invalid time for {field}. Use HH:MM (for example, 09:00)."
        ))
    })
}

/// Converts an engine exclusive end date to an inclusive last date.
pub(super) fn last_day(end: Date) -> Date {
    end.yesterday().unwrap_or(end)
}

pub(super) fn all_day(first: Date, last: Date) -> Outcome<EventTime> {
    Ok(EventTime::AllDay {
        start: first,
        end: last.tomorrow().map_err(|_| out_of_range())?,
    })
}
