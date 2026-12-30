//! When a reminder is due.

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use crate::error::{Error, Result};
use crate::model::{EventTime, OccurrenceKey, Zone, to_civil, to_instant};
use crate::platform::SystemDue;

/// A due date on the clock of this device, to the minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReminderDue {
    /// A date without a time. It is that date wherever the device is.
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

/// A due date as the reminder has it, in its own zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Due {
    Date(Date),
    At(DateTime, Zone),
}

impl Due {
    /// `None` for components that aren't a date. A zone this device doesn't know counts as no
    /// zone, so the reminder at least shows at the time it says.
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

    /// The due date the user chose. A timed reminder keeps the kind of time it had: one with
    /// another zone stays in that zone, and one without a zone stays without. A new time is in
    /// the device's zone, because iCloud shows times without one shifted in the browser.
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

    /// In its own zone.
    pub fn date(&self) -> Date {
        match self {
            Due::Date(date) => *date,
            Due::At(at, _) => at.date(),
        }
    }

    /// The instant of a time, or `None` for a date.
    pub fn instant(&self, device_zone: &TimeZone) -> Option<Timestamp> {
        match self {
            Due::Date(_) => None,
            Due::At(at, zone) => to_instant(*at, &zone.resolve(device_zone).ok()?).ok(),
        }
    }

    /// On the clock of this device.
    pub fn here(&self, device_zone: &TimeZone) -> ReminderDue {
        match (self, self.instant(device_zone)) {
            (Due::Date(date), _) => ReminderDue::Date(*date),
            (Due::At(at, Zone::Floating), _) | (Due::At(at, _), None) => ReminderDue::At(*at),
            (Due::At(..), Some(instant)) => ReminderDue::At(to_civil(instant, device_zone)),
        }
    }

    /// From when on the reminder is late: a date only once it is over.
    pub fn overdue_from(&self, device_zone: &TimeZone) -> Option<Timestamp> {
        match self {
            Due::Date(date) => {
                let next = date.checked_add(1.day()).ok()?;
                to_instant(next.at(0, 0, 0, 0), device_zone).ok()
            }
            Due::At(..) => self.instant(device_zone),
        }
    }

    /// Tells the instances of a repeating reminder apart.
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

    /// As the time of an event, which is what repeat rules are read and written against.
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

/// Where this device is.
#[derive(Clone)]
pub struct Device {
    pub zone: TimeZone,
    /// Its IANA name.
    pub name: String,
}
