//! Turning a feed's `TZID` into a zone the engine can compute with.
//!
//! In order: an IANA name; an IANA name behind a vendor prefix; a Windows zone name; a hint
//! inside the matching `VTIMEZONE`; that `VTIMEZONE`'s own rules; the feed's
//! `X-WR-TIMEZONE`. If all of that fails the time is treated as floating.
//!
//! A zone known only by its rules is matched to an IANA zone that behaves the same, because
//! a repeating event has to stay in a zone to repeat correctly. Only when nothing matches
//! are its times converted to UTC.

use std::collections::HashMap;
use std::rc::Rc;

use jiff::civil::{Date, DateTime, Weekday, date};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use windows_timezones::WindowsTimezone;

use super::lines::{Props, RawZone};
use super::values::{RawMoment, parse_offset, seconds_later};
use super::{Warnings, quoted};
use crate::error::{Error, Result};
use crate::model::to_instant;

/// Looking up a name nobody knows is slow, so a feed only gets so many tries.
const MAX_TZIDS: usize = 1_000;
const MAX_TZID_BYTES: usize = 255;
/// Changes per zone that don't follow a yearly rule.
const MAX_ONSETS: usize = 5_000;
const MAX_YEARLY: usize = 32;

/// The year whose offsets are compared to recognize a zone by its rules.
const SAMPLE_YEAR: i16 = 2027;

/// One zone for each daylight saving rule in use, and for each offset that isn't a whole
/// number of hours. The first match wins, so the most populous come first.
const KNOWN_RULES: &[&str] = &[
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
    "Europe/London",
    "Europe/Berlin",
    "Europe/Athens",
    "Australia/Sydney",
    "Australia/Adelaide",
    "Pacific/Auckland",
    "America/Anchorage",
    "America/Adak",
    "America/Halifax",
    "America/St_Johns",
    "America/Santiago",
    "America/Havana",
    "America/Nuuk",
    "America/Miquelon",
    "Atlantic/Azores",
    "Europe/Chisinau",
    "Asia/Jerusalem",
    "Asia/Beirut",
    "Africa/Cairo",
    "Africa/Casablanca",
    "Pacific/Easter",
    "Pacific/Chatham",
    "Pacific/Norfolk",
    "Australia/Lord_Howe",
    "Asia/Kolkata",
    "Asia/Kathmandu",
    "Asia/Kabul",
    "Asia/Tehran",
    "Asia/Yangon",
    "Australia/Darwin",
    "Australia/Eucla",
    "Pacific/Marquesas",
];

/// `X-MICROSOFT-CDO-TZID` values (Microsoft's `CdoTimeZoneId`), indexed by number.
const CDO_ZONES: &[&str] = &[
    "UTC",
    "Europe/London",
    "Europe/Lisbon",
    "Europe/Paris",
    "Europe/Berlin",
    "Europe/Bucharest",
    "Europe/Prague",
    "Europe/Athens",
    "America/Sao_Paulo",
    "America/Halifax",
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
    "America/Anchorage",
    "Pacific/Honolulu",
    "Pacific/Pago_Pago",
    "Pacific/Auckland",
    "Australia/Brisbane",
    "Australia/Adelaide",
    "Asia/Tokyo",
    "Asia/Singapore",
    "Asia/Bangkok",
    "Asia/Kolkata",
    "Asia/Dubai",
    "Asia/Tehran",
    "Asia/Baghdad",
    "Asia/Jerusalem",
    "America/St_Johns",
    "Atlantic/Azores",
    "Atlantic/South_Georgia",
    "Africa/Monrovia",
    "America/Argentina/Buenos_Aires",
    "America/Caracas",
    "America/Indiana/Indianapolis",
    "America/Bogota",
    "America/Regina",
    "America/Mexico_City",
    "America/Phoenix",
    "Pacific/Kwajalein",
    "Pacific/Fiji",
    "Asia/Magadan",
    "Australia/Hobart",
    "Pacific/Guam",
    "Australia/Darwin",
    "Asia/Shanghai",
    "Asia/Almaty",
    "Asia/Karachi",
    "Asia/Kabul",
    "Africa/Cairo",
    "Africa/Harare",
    "Europe/Moscow",
];

#[derive(Clone)]
pub(super) enum Resolved {
    /// An IANA name and its zone.
    Named(String, TimeZone),
    /// A zone that exists only in this feed.
    Custom(Rc<CustomZone>),
    Unknown,
}

pub(super) struct ZoneResolver {
    definitions: HashMap<String, RawZone>,
    feed_zone: Option<(String, TimeZone)>,
    seen: HashMap<String, Resolved>,
}

impl ZoneResolver {
    pub fn new(definitions: Vec<RawZone>, feed_zone: Option<&str>) -> Self {
        Self {
            definitions: definitions
                .into_iter()
                .filter_map(|zone| Some((zone.props.value("TZID")?.trim().to_string(), zone)))
                .collect(),
            feed_zone: feed_zone.and_then(by_name),
            seen: HashMap::new(),
        }
    }

    /// Warns the first time a zone has to be guessed.
    pub fn resolve(&mut self, tzid: &str, warnings: &mut Warnings) -> Resolved {
        if let Some(known) = self.seen.get(tzid) {
            return known.clone();
        }
        if self.seen.len() >= MAX_TZIDS || tzid.len() > MAX_TZID_BYTES {
            return self.fallback();
        }
        let resolved = self.look_up(tzid, warnings);
        self.seen.insert(tzid.to_string(), resolved.clone());
        resolved
    }

    fn look_up(&self, tzid: &str, warnings: &mut Warnings) -> Resolved {
        if let Some((name, tz)) = by_name(tzid) {
            return Resolved::Named(name, tz);
        }
        let label = quoted(tzid);
        if let Some(definition) = self.definitions.get(tzid) {
            if let Some((name, tz)) = by_hint(&definition.props) {
                return Resolved::Named(name, tz);
            }
            if let Some(rules) = CustomZone::read(definition) {
                if let Some((name, tz)) = rules.same_as(self.feed_zone.as_ref()) {
                    warnings.push(format!(
                        "Time zone {label} has the rules of {name}; used that"
                    ));
                    return Resolved::Named(name, tz);
                }
                warnings.push(format!(
                    "Time zone {label} matches no known zone; converted its times to UTC, so \
                     repeating events may shift by an hour or a day"
                ));
                return Resolved::Custom(Rc::new(rules));
            }
        }
        let fallback = self.fallback();
        warnings.push(match &fallback {
            Resolved::Named(name, _) => {
                format!("Time zone {label} is unknown; used the feed's own zone, {name}")
            }
            _ => format!("Time zone {label} is unknown; kept its times without a zone"),
        });
        fallback
    }

    fn fallback(&self) -> Resolved {
        match &self.feed_zone {
            Some((name, tz)) => Resolved::Named(name.clone(), tz.clone()),
            None => Resolved::Unknown,
        }
    }
}

/// An IANA name, an IANA name behind a vendor prefix, or a Windows name.
fn by_name(tzid: &str) -> Option<(String, TimeZone)> {
    let tzid = tzid.trim().trim_matches('"');
    if tzid.is_empty() || tzid.len() > MAX_TZID_BYTES {
        return None;
    }
    if let Some(found) = by_iana_name(tzid) {
        return Some(found);
    }
    // "/mozilla.org/20050126_1/Europe/Berlin", "tzone://Microsoft/Utc". Longest first, so
    // that three-part names such as "America/Indiana/Knox" are found whole.
    let mut rest = tzid;
    for _ in 0..8 {
        let Some((_, tail)) = rest.split_once('/') else {
            break;
        };
        rest = tail;
        if let Some(found) = by_iana_name(rest) {
            return Some(found);
        }
    }
    let windows: WindowsTimezone = tzid.parse().ok()?;
    by_iana_name(windows.tzdb_id())
}

fn by_iana_name(name: &str) -> Option<(String, TimeZone)> {
    if name.is_empty() {
        return None;
    }
    let tz = TimeZone::get(name).ok().filter(|tz| !tz.is_unknown())?;
    // The lookup ignores case; keep the official spelling.
    let name = tz.iana_name()?.to_string();
    Some((name, tz))
}

fn by_hint(props: &Props) -> Option<(String, TimeZone)> {
    if let Some(found) = props.value("X-LIC-LOCATION").and_then(by_name) {
        return Some(found);
    }
    let number: usize = props.value("X-MICROSOFT-CDO-TZID")?.trim().parse().ok()?;
    by_iana_name(CDO_ZONES.get(number)?)
}

/// A change of offset at a local time, which is written in the offset before the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Onset {
    at: DateTime,
    from: i32,
    to: i32,
}

/// An observance that begins on the same rule each year.
#[derive(Debug, Clone)]
struct Yearly {
    first: DateTime,
    from: i32,
    to: i32,
    month: i8,
    day: YearlyDay,
    /// The last change, as UTC wall time.
    until: Option<DateTime>,
}

#[derive(Debug, Clone, Copy)]
enum YearlyDay {
    /// The nth weekday of the month; negative counts from the end.
    Nth(i8, Weekday),
    /// The first such weekday on or after this day of the month.
    OnOrAfter(i8, Weekday),
    Day(i8),
}

/// The rules of a `VTIMEZONE`.
#[derive(Debug, Clone)]
pub(super) struct CustomZone {
    /// Sorted.
    onsets: Vec<Onset>,
    yearly: Vec<Yearly>,
}

impl CustomZone {
    fn read(definition: &RawZone) -> Option<Self> {
        let mut onsets = Vec::new();
        let mut yearly = Vec::new();
        for props in &definition.observances {
            let offset = |name| props.value(name).and_then(parse_offset);
            let (Some(to), Some(first)) = (
                offset("TZOFFSETTO"),
                props.value("DTSTART").and_then(local_time),
            ) else {
                continue;
            };
            let from = offset("TZOFFSETFROM").unwrap_or(to);
            onsets.push(Onset {
                at: first,
                from,
                to,
            });
            for value in props
                .all("RDATE")
                .flat_map(|prop| prop.value.split(','))
                .take(MAX_ONSETS)
            {
                if let Some(at) = local_time(value) {
                    onsets.push(Onset { at, from, to });
                }
            }
            for rule in props.all("RRULE") {
                if yearly.len() < MAX_YEARLY
                    && let Some(rule) = Yearly::read(&rule.value, first, from, to)
                {
                    yearly.push(rule);
                }
            }
            if onsets.len() > MAX_ONSETS {
                break;
            }
        }
        onsets.sort();
        (!onsets.is_empty()).then_some(Self { onsets, yearly })
    }

    /// The instant a wall-clock time denotes, under the same daylight saving policy as
    /// [`to_instant`]: the offset before the change applies to a skipped time, and to a
    /// repeated time's first pass.
    pub fn to_instant(&self, civil: DateTime) -> Result<Timestamp> {
        let index = self.onsets.partition_point(|onset| onset.at <= civil);
        let single = index.checked_sub(1).map(|index| self.onsets[index]);
        let latest = self
            .yearly
            .iter()
            .filter_map(|rule| rule.latest(civil))
            .chain(single)
            .max();
        let offset = match latest {
            Some(onset) => {
                let gap = i64::from(onset.to) - i64::from(onset.from);
                let since = civil.duration_since(onset.at).as_secs();
                if since < gap { onset.from } else { onset.to }
            }
            None => self.onsets[0].from,
        };
        let utc = civil
            .checked_sub(SignedDuration::from_secs(i64::from(offset)))
            .map_err(|e| Error::InvalidTime(e.to_string()))?;
        to_instant(utc, &TimeZone::UTC)
    }

    /// An IANA zone with the same offsets all year, trying the feed's own zone first.
    fn same_as(&self, feed_zone: Option<&(String, TimeZone)>) -> Option<(String, TimeZone)> {
        let noons: Vec<DateTime> = date(self.sample_year(), 1, 1)
            .series(jiff::Span::new().days(1))
            .take(365)
            .map(|day| day.at(12, 0, 0, 0))
            .collect();
        let instants = noons
            .iter()
            .map(|noon| self.to_instant(*noon))
            .collect::<Result<Vec<_>>>()
            .ok()?;
        let matches = |tz: &TimeZone| {
            noons
                .iter()
                .zip(&instants)
                .all(|(noon, instant)| to_instant(*noon, tz).as_ref() == Ok(instant))
        };
        if let Some((name, tz)) = feed_zone
            && matches(tz)
        {
            return Some((name.clone(), tz.clone()));
        }
        let fixed_hours = (-14..=12).map(|hours| match hours {
            0 => "UTC".to_string(),
            // The sign is reversed in these names: Etc/GMT+5 is five hours behind UTC.
            _ => format!("Etc/GMT{hours:+}"),
        });
        KNOWN_RULES
            .iter()
            .map(|name| name.to_string())
            .chain(fixed_hours)
            .filter_map(|name| by_iana_name(&name))
            .find(|(_, tz)| matches(tz))
    }

    /// Some exporters describe only the year they need, without a yearly rule. Such a zone
    /// has to be compared in that year.
    fn sample_year(&self) -> i16 {
        let last = self.onsets[self.onsets.len() - 1].at.year();
        let changes = self.onsets.iter().filter(|o| o.at.year() == last).count();
        let is_ongoing = self.yearly.iter().any(|rule| rule.until.is_none());
        if !is_ongoing && changes > 1 && (1970..=2100).contains(&last) {
            last
        } else {
            SAMPLE_YEAR
        }
    }
}

impl Yearly {
    /// Reads the rules `VTIMEZONE`s use. Anything else is ignored, which leaves the
    /// observance's first onset in force.
    fn read(rule: &str, first: DateTime, from: i32, to: i32) -> Option<Self> {
        let mut parts: HashMap<String, &str> = HashMap::new();
        for part in rule.split(';').take(16) {
            let (name, value) = part.split_once('=')?;
            parts.insert(name.trim().to_ascii_uppercase(), value.trim());
        }
        let interval = parts.get("INTERVAL").copied().unwrap_or("1");
        if !parts.get("FREQ")?.eq_ignore_ascii_case("YEARLY") || interval != "1" {
            return None;
        }
        let month = match parts.get("BYMONTH") {
            Some(month) => month.parse().ok().filter(|m| (1..=12).contains(m))?,
            None => first.month(),
        };
        let month_day = parts.get("BYMONTHDAY").and_then(|days| {
            days.split(',')
                .filter_map(|day| day.parse::<i8>().ok())
                .min()
        });
        let day = match parts.get("BYDAY") {
            Some(by_day) => {
                let (nth, weekday) = by_day.split_at_checked(by_day.len().checked_sub(2)?)?;
                let weekday = weekday_from(weekday)?;
                match (nth, month_day) {
                    ("", Some(day)) => YearlyDay::OnOrAfter(day, weekday),
                    _ => YearlyDay::Nth(nth.parse().ok()?, weekday),
                }
            }
            None => YearlyDay::Day(month_day.unwrap_or(first.day())),
        };
        let mut until = match parts.get("UNTIL") {
            Some(text) => Some(match RawMoment::parse(text).ok()? {
                RawMoment::Utc(civil) => civil,
                RawMoment::Local(civil) => seconds_later(civil, -i64::from(from)).ok()?,
                RawMoment::Date(day) => day.at(23, 59, 59, 0),
            }),
            None => None,
        };
        if let Some(count) = parts.get("COUNT") {
            let years: i16 = count.parse().ok()?;
            let last = first.year().checked_add(years.checked_sub(1)?)?;
            until = Some(Date::new(last, 12, 31).ok()?.at(23, 59, 59, 0));
        }
        Some(Self {
            first,
            from,
            to,
            month,
            day,
            until,
        })
    }

    /// The most recent change at or before a local time.
    fn latest(&self, civil: DateTime) -> Option<Onset> {
        let year = match self.until {
            Some(until) => civil.year().min(until.year().saturating_add(1)),
            None => civil.year(),
        };
        // The last change before `until` can be up to two calendar years back.
        (0..3)
            .filter_map(|back| self.in_year(year.checked_sub(back)?))
            .find(|at| {
                let is_allowed = self.until.is_none_or(|until| {
                    seconds_later(*at, -i64::from(self.from)).is_ok_and(|utc| utc <= until)
                });
                *at <= civil && *at >= self.first && is_allowed
            })
            .map(|at| Onset {
                at,
                from: self.from,
                to: self.to,
            })
    }

    fn in_year(&self, year: i16) -> Option<DateTime> {
        let day = match self.day {
            YearlyDay::Nth(nth, weekday) => Date::new(year, self.month, 1)
                .ok()?
                .nth_weekday_of_month(nth, weekday)
                .ok()?,
            YearlyDay::OnOrAfter(day, weekday) => {
                let earliest = Date::new(year, self.month, day).ok()?;
                let ahead = earliest.weekday().until(weekday);
                earliest
                    .checked_add(SignedDuration::from_hours(24 * i64::from(ahead)))
                    .ok()?
            }
            YearlyDay::Day(day) => Date::new(year, self.month, day).ok()?,
        };
        Some(day.to_datetime(self.first.time()))
    }
}

fn local_time(text: &str) -> Option<DateTime> {
    match RawMoment::parse(text.split('/').next()?).ok()? {
        RawMoment::Local(civil) | RawMoment::Utc(civil) => Some(civil),
        RawMoment::Date(date) => Some(date.at(0, 0, 0, 0)),
    }
}

fn weekday_from(text: &str) -> Option<Weekday> {
    Some(match text.to_ascii_uppercase().as_str() {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_of(tzid: &str) -> Option<String> {
        by_name(tzid).map(|(name, _)| name)
    }

    #[test]
    fn names_resolve_through_vendor_prefixes_and_windows_names() {
        for (tzid, expected) in [
            ("America/New_York", "America/New_York"),
            ("america/new_york", "America/New_York"),
            ("/mozilla.org/20050126_1/Europe/Berlin", "Europe/Berlin"),
            (
                "/freeassociation.sourceforge.net/Tzfile/America/Indiana/Knox",
                "America/Indiana/Knox",
            ),
            ("tzone://Microsoft/Utc", "UTC"),
            ("Pacific Standard Time", "America/Los_Angeles"),
            ("W. Europe Standard Time", "Europe/Berlin"),
        ] {
            assert_eq!(name_of(tzid).as_deref(), Some(expected), "{tzid}");
        }
        assert_eq!(name_of("Customized Time Zone"), None);
        assert_eq!(name_of("Etc/Unknown"), None);
        assert_eq!(name_of(""), None);
    }

    #[test]
    fn every_built_in_zone_name_exists() {
        for name in KNOWN_RULES.iter().chain(CDO_ZONES) {
            assert!(by_iana_name(name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_custom_zone_agrees_with_the_real_one_around_its_changes() {
        let rule = |text, first: DateTime, from, to| Yearly::read(text, first, from, to).unwrap();
        let spring = date(2007, 3, 11).at(2, 0, 0, 0);
        let fall = date(2007, 11, 4).at(2, 0, 0, 0);
        let zone = CustomZone {
            onsets: vec![
                Onset {
                    at: spring,
                    from: -18_000,
                    to: -14_400,
                },
                Onset {
                    at: fall,
                    from: -14_400,
                    to: -18_000,
                },
            ],
            yearly: vec![
                rule("FREQ=YEARLY;BYMONTH=3;BYDAY=2SU", spring, -18_000, -14_400),
                // The same rule as BYDAY=1SU, in the older style some exporters use.
                rule(
                    "FREQ=YEARLY;BYMONTH=11;BYMONTHDAY=1,2,3,4,5,6,7;BYDAY=SU",
                    fall,
                    -14_400,
                    -18_000,
                ),
            ],
        };
        let new_york = TimeZone::get("America/New_York").unwrap();
        for day in [date(2027, 3, 14), date(2027, 11, 7), date(2030, 7, 1)] {
            for quarter in 0..96 {
                let civil = day.at(quarter / 4, quarter % 4 * 15, 0, 0);
                assert_eq!(
                    zone.to_instant(civil).unwrap(),
                    to_instant(civil, &new_york).unwrap(),
                    "{civil}"
                );
            }
        }
        assert_eq!(zone.same_as(None).unwrap().0, "America/New_York");
    }
}
