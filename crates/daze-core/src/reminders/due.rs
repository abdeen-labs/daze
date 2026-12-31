//! Reminder due date and time-zone conversion.

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use crate::error::{Error, Result};
use crate::model::{EventTime, OccurrenceKey, Zone, to_civil, to_instant};
use crate::platform::SystemDue;

/// Due date or local date-time in the device's time zone, to minute precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReminderDue {
    /// Date-only due value; represents the same calendar date in any time zone.
    Date(Date),
    At(DateTime),
}

impl ReminderDue {
    pub fn date(self) -> Date {
        match self {
            ReminderDue::Date(date) => date,
            ReminderDue::At(time) => time.date(),
        }
    }
}

/// Due date stored with its own time zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Due {
    Date(Date),
    At(DateTime, Zone),
}

impl Due {
    /// Parses `SystemDue`, returning `None` for invalid dates. Unknown time zones fall back to
    /// floating so the reminder still displays at its stored wall time.
    pub fn read(due: &SystemDue) -> Option<Self> {
        let small = |value: i32| i8::try_from(value).ok();
        let year = i16::try_from(due.year).ok()?;
        let date = Date::new(year, small(due.month)?, small(due.day)?).ok()?;
        let Some((hour, minute, _)) = due.time else {
            return Some(Due::Date(date));
        };
        let time = jiff::civil::Time::new(small(hour)?, small(minute)?, 0, 0).ok()?;
        let zone = due
            .time_zone
            .as_ref()
            .filter(|name| TimeZone::get(name).is_ok());
        Some(Due::At(
            date.to_datetime(time),
            zone.map_or(Zone::Floating, Zone::named),
        ))
    }

    pub fn write(&self) -> SystemDue {
        let (date, time, zone) = match self {
            Due::Date(date) => (*date, None, None),
            Due::At(at, zone) => {
                let time = (at.hour().into(), at.minute().into(), 0);
                let zone = match zone {
                    Zone::Floating => None,
                    Zone::Named(name) => Some(name.clone()),
                };
                (at.date(), Some(time), zone)
            }
        };
        SystemDue {
            year: date.year().into(),
            month: date.month().into(),
            day: date.day().into(),
            time,
            time_zone: zone,
        }
    }

    /// Resolves a user-selected due value while preserving an existing timed reminder's zone kind
    /// (named stays named, floating stays floating). Newly timed reminders use the device zone
    /// because iCloud web shifts floating times.
    pub fn chosen(due: ReminderDue, before: Option<&Due>, device: &Device) -> Result<Self> {
        let at = match due {
            ReminderDue::Date(date) => return Ok(Due::Date(date)),
            ReminderDue::At(at) => at,
        };
        Ok(match before {
            Some(Due::At(_, Zone::Floating)) => Due::At(at, Zone::Floating),
            Some(Due::At(_, zone @ Zone::Named(_))) => {
                let instant = to_instant(at, &device.zone)?;
                Due::At(
                    to_civil(instant, &zone.resolve(&device.zone)?),
                    zone.clone(),
                )
            }
            _ => Due::At(at, Zone::named(&device.name)),
        })
    }

    /// Calendar date in the reminder's own time zone.
    pub fn date(&self) -> Date {
        match self {
            Due::Date(date) => *date,
            Due::At(at, _) => at.date(),
        }
    }

    /// Resolved instant for timed reminders, or `None` for date-only reminders.
    pub fn instant(&self, device_zone: &TimeZone) -> Option<Timestamp> {
        match self {
            Due::Date(_) => None,
            Due::At(at, zone) => to_instant(*at, &zone.resolve(device_zone).ok()?).ok(),
        }
    }

    /// Converts the due value to the device's local clock.
    pub fn here(&self, device_zone: &TimeZone) -> ReminderDue {
        match (self, self.instant(device_zone)) {
            (Due::Date(date), _) => ReminderDue::Date(*date),
            (Due::At(at, Zone::Floating), _) | (Due::At(at, _), None) => ReminderDue::At(*at),
            (Due::At(..), Some(instant)) => ReminderDue::At(to_civil(instant, device_zone)),
        }
    }

    /// Timestamp when the reminder becomes overdue (start of the next day for date-only).
    pub fn overdue_from(&self, device_zone: &TimeZone) -> Option<Timestamp> {
        match self {
            Due::Date(date) => {
                let next = date.checked_add(1.day()).ok()?;
                to_instant(next.at(0, 0, 0, 0), device_zone).ok()
            }
            Due::At(..) => self.instant(device_zone),
        }
    }

    /// Stable key distinguishing instances of a repeating reminder.
    pub fn key(&self) -> String {
        let floating = |at: &DateTime| OccurrenceKey::Floating(*at);
        match self {
            Due::Date(date) => OccurrenceKey::Date(*date),
            Due::At(at, _) => self
                .instant(&TimeZone::UTC)
                .filter(|_| !self.is_floating())
                .map_or_else(|| floating(at), OccurrenceKey::Instant),
        }
        .to_string()
    }

    fn is_floating(&self) -> bool {
        matches!(self, Due::At(_, Zone::Floating))
    }

    /// Converts to [`EventTime`] for recurrence rule conversion.
    pub fn as_event_time(&self) -> Result<EventTime> {
        Ok(match self {
            Due::Date(date) => EventTime::AllDay {
                start: *date,
                end: date
                    .checked_add(1.day())
                    .map_err(|e| Error::InvalidTime(e.to_string()))?,
            },
            Due::At(at, zone) => EventTime::Timed {
                start: *at,
                start_zone: zone.clone(),
                end: *at,
                end_zone: zone.clone(),
            },
        })
    }
}

/// Device time zone context.
#[derive(Clone)]
pub struct Device {
    pub zone: TimeZone,
    /// IANA time zone name.
    pub name: String,
}
