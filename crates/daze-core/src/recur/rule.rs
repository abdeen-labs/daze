//! One `RRULE` or `EXRULE`, parsed into fields.

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use crate::error::{Error, Result};
use crate::model::to_instant;

/// The longest rule accepted. Every legal list in full (all year days, minutes and
/// seconds) fits; anything longer is garbage or an attack.
const MAX_RULE_LEN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Freq {
    Secondly,
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Freq {
    pub fn is_sub_daily(self) -> bool {
        self < Freq::Daily
    }
}

/// One `BYDAY` entry. `nth` is 0 for every such weekday, otherwise its position in the
/// month or year, counted from the end when negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ByDay {
    /// Days after Monday, which unlike jiff's `Weekday` can be sorted.
    pub weekday: i8,
    pub nth: i16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Until {
    Date(Date),
    Local(DateTime),
    /// Seconds since the Unix epoch.
    Utc(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rule {
    pub freq: Freq,
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<Until>,
    pub by_second: Vec<u8>,
    pub by_minute: Vec<u8>,
    pub by_hour: Vec<u8>,
    pub by_day: Vec<ByDay>,
    pub by_month_day: Vec<i8>,
    pub by_year_day: Vec<i16>,
    pub by_week_no: Vec<i8>,
    pub by_month: Vec<u8>,
    pub by_set_pos: Vec<i32>,
    /// Days after Monday.
    pub week_start: i8,
}

fn invalid(why: impl std::fmt::Display) -> Error {
    Error::InvalidRecurrence(why.to_string())
}

/// Splits a rule body into its `NAME=value` parts, names in upper case.
fn parts(text: &str) -> Result<Vec<(String, &str)>> {
    if text.len() > MAX_RULE_LEN {
        return Err(invalid("the rule is too long"));
    }
    text.trim()
        .split(';')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            part.split_once('=')
                .map(|(name, value)| (name.trim().to_ascii_uppercase(), value.trim()))
                .ok_or_else(|| invalid(format!("not a rule part: {part}")))
        })
        .collect()
}

/// Rewrites some parts of a rule and leaves the rest of its text alone, so anything the
/// engine doesn't model survives an edit. `None` removes a part.
pub(super) fn rewrite(text: &str, changes: &[(&str, Option<String>)]) -> Result<String> {
    let mut out = Vec::new();
    for (name, value) in parts(text)? {
        match changes.iter().find(|(changed, _)| *changed == name) {
            None => out.push(format!("{name}={value}")),
            Some((_, Some(new))) => out.push(format!("{name}={new}")),
            Some((_, None)) => {}
        }
    }
    for (name, value) in changes {
        let prefix = format!("{name}=");
        if let Some(value) = value
            && !out.iter().any(|part| part.starts_with(&prefix))
        {
            out.push(format!("{prefix}{value}"));
        }
    }
    Ok(out.join(";"))
}

pub(super) const WEEKDAY_CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

fn weekday(code: &str) -> Result<i8> {
    WEEKDAY_CODES
        .iter()
        .position(|known| known.eq_ignore_ascii_case(code))
        .map(|offset| offset as i8)
        .ok_or_else(|| invalid(format!("not a weekday: {code}")))
}

/// A comma-separated list of numbers in `min..=max`, sorted and without repeats.
fn numbers<T: TryFrom<i64> + Ord>(name: &str, text: &str, min: i64, max: i64) -> Result<Vec<T>> {
    let mut list = text
        .split(',')
        .map(|item| {
            let item = item.trim();
            let number: i64 = item
                .parse()
                .map_err(|_| invalid(format!("{name} is not a number: {item}")))?;
            // Every list that allows negatives counts from either end, so 0 means nothing.
            if number < min || number > max || (min < 0 && number == 0) {
                return Err(invalid(format!("{name} is out of range: {number}")));
            }
            T::try_from(number).map_err(|_| invalid(format!("{name} is out of range: {number}")))
        })
        .collect::<Result<Vec<T>>>()?;
    list.sort_unstable();
    list.dedup();
    Ok(list)
}

fn by_day(text: &str) -> Result<Vec<ByDay>> {
    let mut list = text
        .split(',')
        .map(|item| {
            let item = item.trim();
            let split = item
                .len()
                .checked_sub(2)
                .filter(|at| item.is_char_boundary(*at))
                .ok_or_else(|| invalid(format!("not a weekday: {item}")))?;
            let (nth, code) = item.split_at(split);
            let nth: i16 = match nth {
                "" => 0,
                nth => match nth.parse() {
                    Ok(nth) if nth != 0 && (-53..=53).contains(&nth) => nth,
                    _ => return Err(invalid(format!("not a weekday position: {item}"))),
                },
            };
            Ok(ByDay {
                weekday: weekday(code)?,
                nth,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    list.sort_unstable();
    list.dedup();
    Ok(list)
}

fn until(text: &str) -> Result<Until> {
    let bad = |_| invalid(format!("not an UNTIL date: {text}"));
    let upper = text.to_ascii_uppercase();
    if let Some(utc) = upper.strip_suffix('Z') {
        let civil = DateTime::strptime("%Y%m%dT%H%M%S", utc).map_err(bad)?;
        return Ok(Until::Utc(to_instant(civil, &TimeZone::UTC)?.as_second()));
    }
    if upper.contains('T') {
        return DateTime::strptime("%Y%m%dT%H%M%S", &upper)
            .map(Until::Local)
            .map_err(bad);
    }
    Date::strptime("%Y%m%d", &upper)
        .map(Until::Date)
        .map_err(bad)
}

/// A positive whole number. One too large for the type saturates: a count of ten billion
/// means "forever" just as well as four billion does.
fn positive(name: &str, text: &str) -> Result<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid(format!("{name} is not a number: {text}")));
    }
    match text.parse::<u32>() {
        Ok(0) => Err(invalid(format!("{name} can't be 0"))),
        Ok(number) => Ok(number),
        Err(_) => Ok(u32::MAX),
    }
}

impl Rule {
    pub fn parse(text: &str) -> Result<Rule> {
        let parts = parts(text)?;
        let freq = match parts.iter().find(|(name, _)| name == "FREQ") {
            Some((_, value)) => match value.to_ascii_uppercase().as_str() {
                "SECONDLY" => Freq::Secondly,
                "MINUTELY" => Freq::Minutely,
                "HOURLY" => Freq::Hourly,
                "DAILY" => Freq::Daily,
                "WEEKLY" => Freq::Weekly,
                "MONTHLY" => Freq::Monthly,
                "YEARLY" => Freq::Yearly,
                _ => return Err(invalid(format!("unknown frequency: {value}"))),
            },
            None => return Err(invalid("the rule has no FREQ")),
        };
        let mut rule = Rule {
            freq,
            interval: 1,
            count: None,
            until: None,
            by_second: Vec::new(),
            by_minute: Vec::new(),
            by_hour: Vec::new(),
            by_day: Vec::new(),
            by_month_day: Vec::new(),
            by_year_day: Vec::new(),
            by_week_no: Vec::new(),
            by_month: Vec::new(),
            by_set_pos: Vec::new(),
            week_start: 0,
        };
        for (index, (name, value)) in parts.iter().enumerate() {
            if parts[..index].iter().any(|(earlier, _)| earlier == name) {
                return Err(invalid(format!("{name} appears twice")));
            }
            match name.as_str() {
                "FREQ" => {}
                "INTERVAL" => rule.interval = positive(name, value)?,
                "COUNT" => rule.count = Some(positive(name, value)?),
                "UNTIL" => rule.until = Some(until(value)?),
                "BYSECOND" => {
                    rule.by_second = numbers(name, value, 0, 60)?;
                    // 60 is a leap second, which neither jiff nor any clock here can show.
                    rule.by_second.iter_mut().for_each(|s| *s = (*s).min(59));
                    rule.by_second.dedup();
                }
                "BYMINUTE" => rule.by_minute = numbers(name, value, 0, 59)?,
                "BYHOUR" => rule.by_hour = numbers(name, value, 0, 23)?,
                "BYDAY" => rule.by_day = by_day(value)?,
                "BYMONTHDAY" => rule.by_month_day = numbers(name, value, -31, 31)?,
                "BYYEARDAY" => rule.by_year_day = numbers(name, value, -366, 366)?,
                "BYWEEKNO" => rule.by_week_no = numbers(name, value, -53, 53)?,
                "BYMONTH" => rule.by_month = numbers(name, value, 1, 12)?,
                "BYSETPOS" => rule.by_set_pos = numbers(name, value, -366, 366)?,
                "WKST" => rule.week_start = weekday(value)?,
                // RFC 7529. The Gregorian calendar and skipping invalid dates are what the
                // engine does anyway; any other value would give wrong dates.
                "RSCALE" if value.eq_ignore_ascii_case("GREGORIAN") => {}
                "SKIP" if value.eq_ignore_ascii_case("OMIT") => {}
                name if name.starts_with("X-") => {}
                _ => return Err(invalid(format!("unsupported rule part: {name}={value}"))),
            }
        }

        // The combinations RFC 5545 rules out.
        let forbidden = (!rule.by_week_no.is_empty() && freq != Freq::Yearly)
            || (!rule.by_year_day.is_empty()
                && matches!(freq, Freq::Daily | Freq::Weekly | Freq::Monthly))
            || (!rule.by_month_day.is_empty() && freq == Freq::Weekly);
        if forbidden {
            return Err(invalid("the rule combines parts that don't go together"));
        }
        // A weekday position only means something within a month or a year. Feeds write
        // `FREQ=WEEKLY;BYDAY=1MO` anyway, and mean every Monday.
        let positions =
            freq == Freq::Monthly || (freq == Freq::Yearly && rule.by_week_no.is_empty());
        if !positions {
            rule.by_day.iter_mut().for_each(|day| day.nth = 0);
            rule.by_day.dedup();
        }
        Ok(rule)
    }

    /// Spells out what the rule leaves to the series start, such as the weekday of a plain
    /// `FREQ=WEEKLY`. After this the rule's dates no longer depend on the start, except for
    /// the phase of `INTERVAL`.
    pub fn filled(&self, start: DateTime) -> Rule {
        let mut rule = self.clone();
        if rule.freq.is_sub_daily() {
            return rule;
        }
        let no_day_part =
            rule.by_day.is_empty() && rule.by_month_day.is_empty() && rule.by_year_day.is_empty();
        if no_day_part {
            let weekday = ByDay {
                weekday: start.weekday().to_monday_zero_offset(),
                nth: 0,
            };
            match rule.freq {
                Freq::Weekly => rule.by_day = vec![weekday],
                Freq::Monthly => rule.by_month_day = vec![start.day()],
                Freq::Yearly if !rule.by_week_no.is_empty() => rule.by_day = vec![weekday],
                Freq::Yearly => {
                    rule.by_month_day = vec![start.day()];
                    if rule.by_month.is_empty() {
                        rule.by_month = vec![start.month() as u8];
                    }
                }
                _ => {}
            }
        }
        for (list, value) in [
            (&mut rule.by_hour, start.hour()),
            (&mut rule.by_minute, start.minute()),
            (&mut rule.by_second, start.second()),
        ] {
            if list.is_empty() {
                *list = vec![value as u8];
            }
        }
        rule
    }

    /// Whether the rule is nothing but an hourly or finer step, so that the position of an
    /// occurrence follows from its time without going through the ones before it.
    pub fn is_plain_step(&self) -> bool {
        self.freq.is_sub_daily()
            && self.by_second.is_empty()
            && self.by_minute.is_empty()
            && self.by_hour.is_empty()
            && self.by_day.is_empty()
            && self.by_month_day.is_empty()
            && self.by_year_day.is_empty()
            && self.by_month.is_empty()
            && self.by_set_pos.is_empty()
    }

    /// Whether the rule can place more than one occurrence on a day.
    pub fn repeats_within_a_day(&self) -> bool {
        self.freq.is_sub_daily()
            || self.by_hour.len() > 1
            || self.by_minute.len() > 1
            || self.by_second.len() > 1
    }

    /// Whether `BYMONTH` allows the month `date` is in.
    pub fn matches_month(&self, date: Date) -> bool {
        self.by_month.is_empty() || self.by_month.contains(&(date.month() as u8))
    }

    /// Whether `date` has a position (such as "last Friday") that `BYDAY` asks for.
    fn matches_weekday(&self, date: Date) -> bool {
        if self.by_day.is_empty() {
            return true;
        }
        let weekday = date.weekday().to_monday_zero_offset();
        // RFC 5545: in a yearly rule the position counts within the month when BYMONTH is
        // there, and within the year when it isn't.
        let (day, len) = if self.freq == Freq::Yearly && self.by_month.is_empty() {
            (date.day_of_year(), date.days_in_year())
        } else {
            (i16::from(date.day()), i16::from(date.days_in_month()))
        };
        let from_start = (day - 1) / 7 + 1;
        let from_end = -((len - day) / 7 + 1);
        self.by_day.iter().any(|by| {
            by.weekday == weekday && (by.nth == 0 || by.nth == from_start || by.nth == from_end)
        })
    }

    /// Whether `date` is in a week that `BYWEEKNO` asks for. A week belongs to the year that
    /// has at least four of its days, so its fourth day decides.
    fn matches_week(&self, date: Date) -> bool {
        if self.by_week_no.is_empty() {
            return true;
        }
        let into_week = (date.weekday().to_monday_zero_offset() - self.week_start).rem_euclid(7);
        let fourth = date.saturating_add((3 - i64::from(into_week)).days());
        let (day, len) = (fourth.day_of_year(), fourth.days_in_year());
        let from_start = (day - 1) / 7 + 1;
        let from_end = -((len - day) / 7 + 1);
        self.by_week_no
            .iter()
            .any(|week| [from_start, from_end].contains(&i16::from(*week)))
    }

    /// Whether `BYMONTHDAY` allows `date`, counting from either end of its month.
    fn matches_month_day(&self, date: Date) -> bool {
        self.by_month_day.is_empty()
            || self.by_month_day.contains(&date.day())
            || self
                .by_month_day
                .contains(&(date.day() - date.days_in_month() - 1))
    }

    /// Whether `BYYEARDAY` allows `date`, counting from either end of its year.
    fn matches_year_day(&self, date: Date) -> bool {
        self.by_year_day.is_empty()
            || self.by_year_day.contains(&date.day_of_year())
            || self
                .by_year_day
                .contains(&(date.day_of_year() - date.days_in_year() - 1))
    }

    /// Whether the rule's date parts allow `date`, leaving out `BYSETPOS` and the phase of
    /// `INTERVAL`, which depend on more than the date.
    pub fn matches_date(&self, date: Date) -> bool {
        self.matches_month(date)
            && self.matches_month_day(date)
            && self.matches_year_day(date)
            && self.matches_weekday(date)
            && self.matches_week(date)
    }
}

/// The iCalendar UTC form of an instant.
pub(super) fn utc_text(second: i64) -> Result<String> {
    Timestamp::from_second(second)
        .map(|instant| instant.strftime("%Y%m%dT%H%M%SZ").to_string())
        .map_err(|e| Error::InvalidTime(e.to_string()))
}
