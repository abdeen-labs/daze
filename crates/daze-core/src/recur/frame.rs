//! The timeline a series lives on.
//!
//! A zoned series is computed in real instants. An all-day or floating series has no
//! instants until a device zone is chosen, so its wall-clock times are treated as if they
//! were UTC and only turned into real instants at the very end. Both are then plain
//! seconds, called a *slot* here, and one slot corresponds to exactly one
//! [`OccurrenceKey`]. Keys therefore never depend on the device zone.

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan};

use super::rule::{Until, utc_text};
use crate::error::{Error, Result};
use crate::model::{EventTime, OccurrenceKey, Zone, to_civil, to_instant};

const DAY: i64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    AllDay,
    Zoned,
    Floating,
}

#[derive(Debug, Clone)]
pub(super) struct Frame {
    pub kind: Kind,
    /// The zone slots are computed in: the start's own, or UTC as described above.
    pub zone: TimeZone,
    /// The wall-clock start of the series, to the second.
    pub start: DateTime,
    pub start_slot: i64,
    /// End minus start on the clock, even when the two are in different zones.
    pub length: SignedDuration,
    /// End minus start in real time.
    exact_length: i64,
    end_zone: Zone,
}

/// What an exclusion or an override points at. Feeds sometimes name a timed occurrence by
/// its date alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Slot(i64),
    Day(Date),
}

pub(super) fn timestamp(second: i64) -> Result<Timestamp> {
    Timestamp::from_second(second).map_err(|e| Error::InvalidTime(e.to_string()))
}

/// Adds clock time, reporting an overflow instead of panicking.
pub(super) fn plus(civil: DateTime, seconds: SignedDuration) -> Result<DateTime> {
    civil
        .checked_add(seconds)
        .map_err(|e| Error::InvalidTime(e.to_string()))
}

fn whole_seconds(civil: DateTime) -> Result<DateTime> {
    civil
        .with()
        .subsec_nanosecond(0)
        .build()
        .map_err(|e| Error::InvalidTime(e.to_string()))
}

impl Frame {
    pub fn new(time: &EventTime, device_zone: &TimeZone) -> Result<Frame> {
        match time {
            EventTime::AllDay { start, end } => {
                // A feed can leave out the end or repeat the start; that means one day.
                let end = (*end).max(start.saturating_add(1.day()));
                let length = end.duration_since(*start);
                let start = start.at(0, 0, 0, 0);
                Ok(Frame {
                    kind: Kind::AllDay,
                    zone: TimeZone::UTC,
                    start,
                    start_slot: to_instant(start, &TimeZone::UTC)?.as_second(),
                    length,
                    exact_length: length.as_secs(),
                    end_zone: Zone::Floating,
                })
            }
            EventTime::Timed {
                start,
                start_zone,
                end,
                end_zone,
            } => {
                let (kind, zone) = match start_zone {
                    Zone::Floating => (Kind::Floating, TimeZone::UTC),
                    Zone::Named(_) => (Kind::Zoned, start_zone.resolve(device_zone)?),
                };
                let start = whole_seconds(*start)?;
                let end = whole_seconds(*end)?;
                let real_start = to_instant(start, &start_zone.resolve(device_zone)?)?;
                let real_end = to_instant(end, &end_zone.resolve(device_zone)?)?;
                let length = end.duration_since(start);
                // Starting inside a gap can put the end first; the clock length still holds.
                let exact_length = match real_end.as_second() - real_start.as_second() {
                    seconds if seconds < 0 && start_zone == end_zone => length.as_secs(),
                    seconds => seconds,
                };
                Ok(Frame {
                    kind,
                    start_slot: to_instant(start, &zone)?.as_second(),
                    zone,
                    start,
                    length,
                    exact_length: exact_length.max(0),
                    end_zone: end_zone.clone(),
                })
            }
        }
    }

    pub fn slot(&self, civil: DateTime) -> Result<i64> {
        Ok(to_instant(civil, &self.zone)?.as_second())
    }

    /// The wall-clock time a slot shows. For an occurrence that daylight saving pushed out
    /// of a gap, this is the time after the push.
    pub fn civil(&self, slot: i64) -> Result<DateTime> {
        Ok(to_civil(timestamp(slot)?, &self.zone))
    }

    /// The wall-clock time the series asks for at a slot. It differs from
    /// [`Self::civil`] only when daylight saving pushed the occurrence out of a gap.
    pub fn nominal(&self, slot: i64) -> Result<DateTime> {
        let shown = self.civil(slot)?;
        let asked = shown.date().to_datetime(self.start.time());
        Ok(if self.slot(asked)? == slot {
            asked
        } else {
            shown
        })
    }

    pub fn key(&self, slot: i64) -> Result<OccurrenceKey> {
        Ok(match self.kind {
            Kind::AllDay => OccurrenceKey::Date(self.civil(slot)?.date()),
            Kind::Zoned => OccurrenceKey::Instant(timestamp(slot)?),
            Kind::Floating => OccurrenceKey::Floating(self.civil(slot)?),
        })
    }

    /// Reads a key, including one whose type doesn't fit the series.
    pub fn target(&self, key: &OccurrenceKey) -> Result<Target> {
        let slot = match (self.kind, key) {
            (Kind::AllDay, key) => {
                let date = match key {
                    OccurrenceKey::Date(date) => *date,
                    OccurrenceKey::Floating(civil) => civil.date(),
                    // Midnight UTC of the day, which is how such feeds write a date.
                    OccurrenceKey::Instant(instant) => to_civil(*instant, &TimeZone::UTC).date(),
                };
                self.slot(date.at(0, 0, 0, 0))?
            }
            (_, OccurrenceKey::Date(date)) => return Ok(Target::Day(*date)),
            (_, OccurrenceKey::Instant(instant)) => instant.as_second(),
            (_, OccurrenceKey::Floating(civil)) => self.slot(whole_seconds(*civil)?)?,
        };
        Ok(Target::Slot(slot))
    }

    /// The first and last second of a day on this timeline.
    pub fn day(&self, date: Date) -> Result<(i64, i64)> {
        let first = self.slot(date.at(0, 0, 0, 0))?;
        Ok((first, self.end_of_day(date)?))
    }

    fn end_of_day(&self, date: Date) -> Result<i64> {
        self.slot(date.at(23, 59, 59, 0))
    }

    /// The last slot an `UNTIL` allows.
    ///
    /// RFC 5545 wants the value typed like the start, and feeds don't always comply. A date
    /// on a timed series allows that whole day, a local time on a zoned series is read in
    /// the series' zone, and an all-day series only looks at the date.
    pub fn until(&self, until: Until) -> Result<i64> {
        let date = match (self.kind, until) {
            (_, Until::Date(date)) => date,
            (Kind::AllDay, Until::Local(civil)) => civil.date(),
            (Kind::AllDay, Until::Utc(second)) => self.civil(second)?.date(),
            (_, Until::Local(civil)) => return self.slot(civil),
            (_, Until::Utc(second)) => return Ok(second),
        };
        self.end_of_day(date)
    }

    /// Writes an `UNTIL` value typed the way this series needs it.
    pub fn until_text(&self, slot: i64) -> Result<String> {
        Ok(match self.kind {
            Kind::AllDay => self.civil(slot)?.strftime("%Y%m%d").to_string(),
            Kind::Zoned => utc_text(slot)?,
            Kind::Floating => self.civil(slot)?.strftime("%Y%m%dT%H%M%S").to_string(),
        })
    }

    /// The `UNTIL` value that allows occurrences up to and including a day.
    pub fn until_day_text(&self, date: Date) -> Result<String> {
        self.until_text(self.end_of_day(date)?)
    }

    /// The last day an occurrence at the series' time of day may start on under `until`.
    pub fn last_day(&self, until: Until) -> Result<Date> {
        let last = self.until(until)?;
        let date = self.civil(last)?.date();
        if self.slot(date.to_datetime(self.start.time()))? <= last {
            return Ok(date);
        }
        date.checked_sub(1.day())
            .map_err(|e| Error::InvalidTime(e.to_string()))
    }

    /// The real start and end of the occurrence at a slot.
    ///
    /// The end keeps the series' length on the clock rather than its length in real time:
    /// a 22:00 to 06:00 event ends at 06:00 on the night the clocks change, too. The length
    /// is measured from the time the occurrence actually shows, so 02:30 to 03:30 pushed to
    /// 03:30 by a gap ends at 04:30 instead of vanishing. When the slot isn't what the clock
    /// time on its own means (the second 01:30 of a night the clocks go back, reached by an
    /// hourly rule), clock arithmetic could end it before it starts, so the real length is
    /// used. The same goes for rules finer than daily, which count real time throughout.
    pub fn instants(
        &self,
        slot: i64,
        real_time: bool,
        device_zone: &TimeZone,
    ) -> Result<(Timestamp, Timestamp)> {
        let civil = self.civil(slot)?;
        let start = match self.kind {
            Kind::Zoned => timestamp(slot)?,
            _ => to_instant(civil, device_zone)?,
        };
        let on_the_clock = !real_time && self.slot(civil)? == slot;
        let end = if on_the_clock {
            to_instant(
                plus(civil, self.length)?,
                &self.end_zone.resolve(device_zone)?,
            )?
        } else {
            timestamp(start.as_second().saturating_add(self.exact_length))?
        };
        Ok((start, end.max(start)))
    }

    /// The span of slots whose occurrences could overlap a span of real time. Generous: the
    /// caller checks the real overlap afterwards.
    pub fn reach(&self, from: Timestamp, to: Timestamp) -> (i64, i64) {
        // Two days cover any difference between zones, on both ends.
        let length = self.length.as_secs().max(self.exact_length).max(0);
        (
            from.as_second().saturating_sub(length + 2 * DAY),
            to.as_second().saturating_add(2 * DAY),
        )
    }
}
