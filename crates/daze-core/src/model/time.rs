//! How Daze represents when an event happens.
//!
//! Events keep their wall-clock time and the zone it is anchored in, never a bare UTC
//! instant. That is what keeps a weekly 09:00 meeting at 09:00 across a daylight saving
//! change. Instants are computed on demand with [`to_instant`].

use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// The zone a wall-clock time is anchored in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Zone {
    /// No zone: the time means the same wall-clock time wherever the device is.
    Floating,
    /// An IANA zone name such as `America/New_York`, or `UTC`.
    Named(String),
}

impl Zone {
    pub fn utc() -> Self {
        Zone::Named("UTC".to_string())
    }

    pub fn named(name: impl Into<String>) -> Self {
        Zone::Named(name.into())
    }

    /// The jiff zone to compute with. A floating time uses the device's zone.
    pub fn resolve(&self, device_zone: &TimeZone) -> Result<TimeZone> {
        match self {
            Zone::Floating => Ok(device_zone.clone()),
            Zone::Named(name) => {
                TimeZone::get(name).map_err(|_| Error::UnknownTimeZone(name.clone()))
            }
        }
    }
}

/// The instant a wall-clock time denotes in a zone.
///
/// This is the engine's single daylight saving policy (jiff's "compatible" rule, which
/// matches RFC 5545): a time skipped by a spring-forward shifts later by the size of the gap
/// (02:30 becomes 03:30), and a time repeated by a fall-back means the first of the two.
pub fn to_instant(civil: DateTime, zone: &TimeZone) -> Result<Timestamp> {
    zone.to_ambiguous_timestamp(civil)
        .compatible()
        .map_err(|e| Error::InvalidTime(e.to_string()))
}

/// The wall-clock time an instant shows in a zone.
pub fn to_civil(instant: Timestamp, zone: &TimeZone) -> DateTime {
    zone.to_datetime(instant)
}

/// When an event starts and ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventTime {
    /// Whole days. `end` is exclusive, so a one-day event has `end == start + 1 day`.
    /// All-day events have no zone: they cover those calendar dates wherever the device is.
    AllDay { start: Date, end: Date },
    /// A start and end on the clock. `end` is exclusive and may be in a different zone
    /// (a flight, for example).
    Timed {
        start: DateTime,
        start_zone: Zone,
        end: DateTime,
        end_zone: Zone,
    },
}

impl EventTime {
    pub fn is_all_day(&self) -> bool {
        matches!(self, EventTime::AllDay { .. })
    }

    /// The zone the start is anchored in. All-day events are floating.
    pub fn start_zone(&self) -> &Zone {
        match self {
            EventTime::AllDay { .. } => &Zone::Floating,
            EventTime::Timed { start_zone, .. } => start_zone,
        }
    }

    /// The start as an instant. All-day events start at local midnight on the device.
    pub fn start_instant(&self, device_zone: &TimeZone) -> Result<Timestamp> {
        match self {
            EventTime::AllDay { start, .. } => to_instant(start.at(0, 0, 0, 0), device_zone),
            EventTime::Timed {
                start, start_zone, ..
            } => to_instant(*start, &start_zone.resolve(device_zone)?),
        }
    }

    /// The (exclusive) end as an instant. All-day events end at local midnight on the device.
    pub fn end_instant(&self, device_zone: &TimeZone) -> Result<Timestamp> {
        match self {
            EventTime::AllDay { end, .. } => to_instant(end.at(0, 0, 0, 0), device_zone),
            EventTime::Timed { end, end_zone, .. } => {
                to_instant(*end, &end_zone.resolve(device_zone)?)
            }
        }
    }

    /// Checks that the event doesn't end before it starts and that its zones exist.
    pub fn validate(&self, device_zone: &TimeZone) -> Result<()> {
        match self {
            EventTime::AllDay { start, end } => {
                if end <= start {
                    return Err(Error::InvalidTime(
                        "an all-day event must cover at least one day".to_string(),
                    ));
                }
            }
            EventTime::Timed { .. } => {
                if self.end_instant(device_zone)? < self.start_instant(device_zone)? {
                    return Err(Error::InvalidTime(
                        "an event can't end before it starts".to_string(),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Names one occurrence of a series by where the repeat rule originally placed it.
///
/// This is iCalendar's `RECURRENCE-ID` and Google's `originalStartTime`. It stays the same
/// when the occurrence is moved, and it is the same on every device, which is why alert IDs
/// are built from it. A non-repeating event's key is its own start.
///
/// The text form is the iCalendar basic format: `20270314` for an all-day occurrence,
/// `20270314T130000Z` for an instant, and `20270314T090000` for a floating time. Instants
/// are kept to whole seconds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum OccurrenceKey {
    /// An all-day occurrence.
    Date(Date),
    /// A timed occurrence in a named zone, as the instant it was scheduled for.
    Instant(Timestamp),
    /// A timed occurrence with no zone.
    Floating(DateTime),
}

impl std::fmt::Display for OccurrenceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OccurrenceKey::Date(date) => write!(f, "{}", date.strftime("%Y%m%d")),
            OccurrenceKey::Instant(instant) => {
                write!(f, "{}", instant.strftime("%Y%m%dT%H%M%SZ"))
            }
            OccurrenceKey::Floating(civil) => write!(f, "{}", civil.strftime("%Y%m%dT%H%M%S")),
        }
    }
}

impl FromStr for OccurrenceKey {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let invalid = || Error::InvalidTime(format!("not an occurrence key: {text}"));
        if !text.contains('T') {
            return Date::strptime("%Y%m%d", text)
                .map(OccurrenceKey::Date)
                .map_err(|_| invalid());
        }
        match text.strip_suffix('Z') {
            Some(utc) => {
                let civil = DateTime::strptime("%Y%m%dT%H%M%S", utc).map_err(|_| invalid())?;
                to_instant(civil, &TimeZone::UTC).map(OccurrenceKey::Instant)
            }
            None => DateTime::strptime("%Y%m%dT%H%M%S", text)
                .map(OccurrenceKey::Floating)
                .map_err(|_| invalid()),
        }
    }
}

impl From<OccurrenceKey> for String {
    fn from(key: OccurrenceKey) -> String {
        key.to_string()
    }
}

impl TryFrom<String> for OccurrenceKey {
    type Error = Error;

    fn try_from(text: String) -> Result<Self> {
        text.parse()
    }
}

/// A half-open span of time, `start <= t < end`. Queries for a visible range use this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub start: Timestamp,
    pub end: Timestamp,
}

impl Window {
    pub fn new(start: Timestamp, end: Timestamp) -> Self {
        Self { start, end }
    }

    /// Whether `[start, end)` overlaps this window. An event with no length counts as
    /// overlapping when its start is inside the window.
    pub fn overlaps(&self, start: Timestamp, end: Timestamp) -> bool {
        if start == end {
            return start >= self.start && start < self.end;
        }
        start < self.end && end > self.start
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn occurrence_key_text_round_trips() {
        for text in ["20270314", "20270314T130000Z", "20270314T090000"] {
            let key: OccurrenceKey = text.parse().unwrap();
            assert_eq!(key.to_string(), text);
        }
        assert!("2027-03-14".parse::<OccurrenceKey>().is_err());
    }

    #[test]
    fn a_skipped_time_shifts_later_and_a_repeated_time_is_the_first() {
        let new_york = TimeZone::get("America/New_York").unwrap();
        // 02:30 doesn't exist on 2027-03-14; it becomes 03:30 EDT, which is 07:30 UTC.
        let gap = to_instant(date(2027, 3, 14).at(2, 30, 0, 0), &new_york).unwrap();
        assert_eq!(gap.to_string(), "2027-03-14T07:30:00Z");
        // 01:30 happens twice on 2027-11-07; the first is EDT, which is 05:30 UTC.
        let fold = to_instant(date(2027, 11, 7).at(1, 30, 0, 0), &new_york).unwrap();
        assert_eq!(fold.to_string(), "2027-11-07T05:30:00Z");
    }

    #[test]
    fn a_window_is_half_open() {
        let at = |text: &str| text.parse::<Timestamp>().unwrap();
        let window = Window::new(at("2027-01-01T00:00:00Z"), at("2027-01-02T00:00:00Z"));
        assert!(window.overlaps(at("2026-12-31T23:00:00Z"), at("2027-01-01T00:30:00Z")));
        assert!(!window.overlaps(at("2026-12-31T23:00:00Z"), at("2027-01-01T00:00:00Z")));
        assert!(!window.overlaps(at("2027-01-02T00:00:00Z"), at("2027-01-02T01:00:00Z")));
        assert!(window.overlaps(at("2027-01-01T00:00:00Z"), at("2027-01-01T00:00:00Z")));
    }
}
