//! `DATE`, `DATE-TIME`, `DURATION` and `UTC-OFFSET` values.

use jiff::SignedDuration;
use jiff::civil::{Date, DateTime, Time};

use crate::error::{Error, Result};

const SECONDS_PER_DAY: i64 = 86_400;

/// A date or time as written, before any zone is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RawMoment {
    Date(Date),
    Local(DateTime),
    Utc(DateTime),
}

impl RawMoment {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let invalid = || {
            let short: String = text.chars().take(40).collect();
            Error::InvalidTime(format!("can't read \"{short}\" as a date or time"))
        };
        let (date, time) = match text.split_once(['T', 't']) {
            Some((date, time)) => (date, Some(time)),
            None => (text, None),
        };
        if date.len() != 8 {
            return Err(invalid());
        }
        let part = |text: &str, from: usize, to: usize| -> Result<i16> {
            text.get(from..to)
                .filter(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|digits| digits.parse().ok())
                .ok_or_else(invalid)
        };
        let date = Date::new(
            part(date, 0, 4)?,
            part(date, 4, 6)? as i8,
            part(date, 6, 8)? as i8,
        )
        .map_err(|_| invalid())?;
        let Some(time) = time else {
            return Ok(RawMoment::Date(date));
        };
        let (time, is_utc) = match time.strip_suffix(['Z', 'z']) {
            Some(time) => (time, true),
            None => (time, false),
        };
        let seconds = match time.len() {
            // Some exporters leave the seconds out.
            4 => 0,
            // 60 is a leap second, which the RFC says to read as 59.
            6 => part(time, 4, 6)?.min(59),
            _ => return Err(invalid()),
        };
        let time = Time::new(
            part(time, 0, 2)? as i8,
            part(time, 2, 4)? as i8,
            seconds as i8,
            0,
        )
        .map_err(|_| invalid())?;
        let civil = date.to_datetime(time);
        Ok(if is_utc {
            RawMoment::Utc(civil)
        } else {
            RawMoment::Local(civil)
        })
    }
}

/// A `DURATION`. Days and weeks are calendar days; the rest is exact time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Duration {
    pub days: i64,
    pub seconds: i64,
}

impl Duration {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let invalid = || {
            let short: String = text.chars().take(40).collect();
            Error::InvalidTime(format!("can't read \"{short}\" as a duration"))
        };
        let (sign, body) = match text.strip_prefix('-') {
            Some(body) => (-1, body),
            None => (1, text.strip_prefix('+').unwrap_or(text)),
        };
        let body = body.strip_prefix(['P', 'p']).ok_or_else(invalid)?;
        let (mut days, mut seconds) = (0i64, 0i64);
        let mut number: Option<i64> = None;
        let mut in_time = false;
        let mut parts = 0;
        for c in body.chars() {
            if let Some(digit) = c.to_digit(10) {
                let value = number.unwrap_or(0) * 10 + i64::from(digit);
                // Far longer than any event, and small enough that nothing below overflows.
                if value > 1_000_000_000 {
                    return Err(invalid());
                }
                number = Some(value);
                continue;
            }
            if c.eq_ignore_ascii_case(&'T') && !in_time && number.is_none() {
                in_time = true;
                continue;
            }
            let value = number.take().ok_or_else(invalid)?;
            match (c.to_ascii_uppercase(), in_time) {
                ('W', false) => days += value * 7,
                ('D', false) => days += value,
                ('H', true) => seconds += value * 3_600,
                ('M', true) => seconds += value * 60,
                ('S', true) => seconds += value,
                _ => return Err(invalid()),
            }
            parts += 1;
            if parts > 8 {
                return Err(invalid());
            }
        }
        if parts == 0 || number.is_some() {
            return Err(invalid());
        }
        Ok(Self {
            days: sign * days,
            seconds: sign * seconds,
        })
    }

    /// For an all-day event, whose length can only be whole days.
    pub fn whole_days(&self) -> i64 {
        self.days + self.seconds / SECONDS_PER_DAY
    }
}

/// An offset such as `-0800` or `+053000`, in seconds east of UTC.
pub(super) fn parse_offset(text: &str) -> Option<i32> {
    let text = text.trim();
    let (sign, digits) = match text.split_at_checked(1)? {
        ("+", digits) => (1, digits),
        ("-", digits) => (-1, digits),
        _ => return None,
    };
    if !matches!(digits.len(), 4 | 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |from: usize| -> i32 {
        digits
            .get(from..from + 2)
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    };
    let seconds = part(0) * 3_600 + part(2) * 60 + part(4);
    (seconds <= 24 * 3_600).then_some(sign * seconds)
}

pub(super) fn days_later(civil: DateTime, days: i64) -> Result<DateTime> {
    let seconds = days
        .checked_mul(SECONDS_PER_DAY)
        .ok_or_else(|| Error::InvalidTime("the event is too long".to_string()))?;
    seconds_later(civil, seconds)
}

pub(super) fn seconds_later(civil: DateTime, seconds: i64) -> Result<DateTime> {
    civil
        .checked_add(SignedDuration::from_secs(seconds))
        .map_err(|e| Error::InvalidTime(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn dates_and_times_are_read_in_every_form() {
        let civil = date(2027, 3, 14).at(9, 5, 7, 0);
        assert_eq!(
            RawMoment::parse("20270314").unwrap(),
            RawMoment::Date(date(2027, 3, 14))
        );
        assert_eq!(
            RawMoment::parse("20270314T090507").unwrap(),
            RawMoment::Local(civil)
        );
        assert_eq!(
            RawMoment::parse("20270314T090507Z").unwrap(),
            RawMoment::Utc(civil)
        );
        for bad in [
            "",
            "T",
            "2027",
            "20271399",
            "20270314T",
            "20270314T99",
            "2027031é",
            "20270314T0905é",
            "+0270314",
        ] {
            assert!(RawMoment::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn durations_keep_days_apart_from_exact_time() {
        let read = |text| Duration::parse(text).map(|d| (d.days, d.seconds)).ok();
        assert_eq!(read("PT1H30M"), Some((0, 5_400)));
        assert_eq!(read("P1DT12H"), Some((1, 43_200)));
        assert_eq!(read("P2W"), Some((14, 0)));
        assert_eq!(read("-PT15M"), Some((0, -900)));
        for bad in ["", "P", "PT", "P1", "1H", "P1H", "PT99999999999999999999H"] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }

    #[test]
    fn offsets_are_read_in_seconds() {
        assert_eq!(parse_offset("-0800"), Some(-28_800));
        assert_eq!(parse_offset("+0530"), Some(19_800));
        assert_eq!(parse_offset("0530"), None);
        assert_eq!(parse_offset("+9999"), None);
    }
}
