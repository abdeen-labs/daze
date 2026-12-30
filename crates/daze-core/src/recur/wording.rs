//! Repeat rules in words, for the ones the editor has no controls for.
//!
//! The wording follows `RepeatRuleView.summary` in the app, which does the same for the rules
//! the editor does have controls for.

use std::collections::BTreeSet;

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;

use super::frame::{Frame, Kind};
use super::rule::{ByDay, Freq, Rule};
use crate::model::{EventTime, Recurrence};

/// What a rule is called when there are no words for it.
const CUSTOM: &str = "Custom";

/// More times of day than this are only counted.
const MOST_TIMES: usize = 6;

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// How a series that starts at `start` repeats, in English and without a period: "Every 2
/// weeks on Monday and Thursday, 10 times". A rule that can't be put in words makes it
/// "Custom", because leaving a part out would say something untrue.
pub fn describe_recurrence(recurrence: &Recurrence, start: &EventTime) -> String {
    in_words(recurrence, start).unwrap_or_else(|| CUSTOM.to_string())
}

fn in_words(recurrence: &Recurrence, start: &EventTime) -> Option<String> {
    // As for the editor's rules, the device's zone makes no difference to the dates.
    let frame = Frame::new(start, &TimeZone::UTC).ok()?;
    let rules = |texts: &[String]| -> Option<Vec<String>> {
        let each = texts.iter().map(|text| rule_words(text, &frame));
        each.collect()
    };
    let mut words = capitalized(&rules(&recurrence.rules)?.join("; "));
    let first = frame.key(frame.start_slot).ok()?;
    let extra: BTreeSet<_> = recurrence
        .extra_dates
        .iter()
        .filter(|key| **key != first)
        .collect();
    let dates = match extra.len() {
        0 => String::new(),
        1 => "1 more date".to_string(),
        more => format!("{more} more dates"),
    };
    match (words.is_empty(), dates.is_empty()) {
        (true, true) => return None,
        (true, false) => words = format!("On its first date and {dates}"),
        (false, false) => words = format!("{words}, plus {dates}"),
        (false, true) => {}
    }
    if !recurrence.exclusion_rules.is_empty() {
        let except = rules(&recurrence.exclusion_rules)?.join(" and ");
        words = format!("{words}, except {except}");
    }
    Some(words)
}

/// One rule, starting in lower case.
fn rule_words(text: &str, frame: &Frame) -> Option<String> {
    let rule = Rule::parse(text).ok()?;
    let mut words = pattern(&rule, frame)?;
    let ends = rule
        .until
        .map(|until| frame.last_day(until).ok())
        .map(|last| last.map(date_words));
    let ends = match ends {
        Some(None) => return None,
        Some(Some(last)) => Some(last),
        None => None,
    };
    match rule.count {
        Some(1) => words.push_str(", 1 time"),
        Some(count) => words.push_str(&format!(", {count} times")),
        None => {}
    }
    if let Some(last) = ends {
        words.push_str(&format!(" until {last}"));
    }
    Some(words)
}

fn pattern(rule: &Rule, frame: &Frame) -> Option<String> {
    let start = frame.start;
    let mut rule = rule.clone();
    let times = coarsen(&mut rule, start, frame.kind == Kind::AllDay)?;
    let rule = rule.filled(start);
    let every = |unit: &str| match rule.interval {
        1 => format!("every {unit}"),
        many => format!("every {many} {unit}s"),
    };
    let in_months = if rule.by_month.is_empty() {
        String::new()
    } else {
        format!(" in {}", months(&rule))
    };
    let words = match rule.freq {
        Freq::Secondly => every("second") + &limits(&rule)? + &in_months,
        Freq::Minutely => every("minute") + &limits(&rule)? + &in_months,
        Freq::Hourly => every("hour") + &limits(&rule)? + &in_months,
        Freq::Daily => every("day") + &limits(&rule)? + &in_months,
        Freq::Weekly => {
            let days = weekly_days(&rule)?;
            match kind_of_day(&days).as_str() {
                kind @ ("day" | "weekday") if rule.interval == 1 => {
                    format!("every {kind}{in_months}")
                }
                _ => format!("{} on {}{in_months}", every("week"), names(&days, "and")),
            }
        }
        Freq::Monthly => format!(
            "{} on {}{in_months}",
            every("month"),
            month_days(&rule, "")?
        ),
        Freq::Yearly => format!("{} on {}", every("year"), year_days(&rule)?),
    };
    Some(words + &times)
}

/// Rewrites a rule in the largest unit that gives the same dates, so that "every minute, but
/// only in minute 0 of hour 9" is worded as "every day at 9:00 AM". Returns the times of day,
/// or nothing when they are only the start's own.
fn coarsen(rule: &mut Rule, start: DateTime, all_day: bool) -> Option<String> {
    let picks = !rule.by_set_pos.is_empty();
    if rule.freq.is_sub_daily() {
        if picks {
            return None;
        }
        if rule.interval == 1 {
            // What the finer unit leaves open comes from the start.
            if rule.freq == Freq::Secondly && !rule.by_second.is_empty() {
                rule.freq = Freq::Minutely;
            }
            if rule.freq == Freq::Minutely && !rule.by_minute.is_empty() {
                if rule.by_second.is_empty() {
                    rule.by_second = vec![start.second() as u8];
                }
                rule.freq = Freq::Hourly;
            }
            if rule.freq == Freq::Hourly && !rule.by_hour.is_empty() {
                if rule.by_minute.is_empty() {
                    rule.by_minute = vec![start.minute() as u8];
                }
                rule.freq = Freq::Daily;
            }
        }
        if rule.freq.is_sub_daily() {
            return Some(String::new());
        }
    }
    let times = times(rule, start, all_day);
    if picks && times.len() > 1 {
        // The positions count times and not days.
        return None;
    }
    let whole_weeks = rule.by_day.iter().all(|day| day.nth == 0);
    if rule.interval == 1 && !picks {
        if rule.freq == Freq::Daily {
            rule.freq = if !rule.by_year_day.is_empty() {
                Freq::Yearly
            } else if !rule.by_month_day.is_empty() {
                Freq::Monthly
            } else if !rule.by_day.is_empty() {
                Freq::Weekly
            } else {
                Freq::Daily
            };
        }
        let only_weekdays = !rule.by_day.is_empty()
            && whole_weeks
            && rule.by_month_day.is_empty()
            && rule.by_year_day.is_empty()
            && rule.by_week_no.is_empty();
        if only_weekdays && matches!(rule.freq, Freq::Monthly | Freq::Yearly) {
            rule.freq = Freq::Weekly;
        }
        let any_month = rule.by_month.is_empty()
            && !rule.by_month_day.is_empty()
            && rule.by_year_day.is_empty()
            && rule.by_week_no.is_empty();
        if any_month && whole_weeks && rule.freq == Freq::Yearly {
            rule.freq = Freq::Monthly;
        }
    }
    // Positions count within each month here and within the whole year there.
    if rule.interval == 1
        && rule.freq == Freq::Monthly
        && !rule.by_month.is_empty()
        && (!picks || rule.by_month.len() == 1)
    {
        rule.freq = Freq::Yearly;
    }
    Some(match times.as_slice() {
        [only] if *only == start.time() => String::new(),
        [] => String::new(),
        few if few.len() <= MOST_TIMES => {
            let few: Vec<_> = few.iter().map(|time| clock(*time)).collect();
            format!(" at {}", list(&few, "and"))
        }
        many => format!(", {} times a day", many.len()),
    })
}

fn times(rule: &Rule, start: DateTime, all_day: bool) -> Vec<Time> {
    if all_day {
        return Vec::new();
    }
    let or = |list: &[u8], own: i8| match list {
        [] => vec![own],
        list => list.iter().map(|value| *value as i8).collect(),
    };
    let mut times = Vec::new();
    for hour in or(&rule.by_hour, start.hour()) {
        for minute in or(&rule.by_minute, start.minute()) {
            for second in or(&rule.by_second, start.second()) {
                times.extend(Time::new(hour, minute, second, 0));
            }
        }
    }
    times
}

/// What a rule that steps through days or less leaves out, apart from months.
fn limits(rule: &Rule) -> Option<String> {
    if !rule.by_set_pos.is_empty() {
        return None;
    }
    let mut words = String::new();
    if rule.freq.is_sub_daily() {
        let past = |values: &[u8], unit: &str, whole: &str| {
            let numbers: Vec<_> = values.iter().map(u8::to_string).collect();
            let unit = if values == [1] {
                unit.to_string()
            } else {
                format!("{unit}s")
            };
            format!(" at {} {unit} past the {whole}", list(&numbers, "and"))
        };
        if !rule.by_second.is_empty() {
            let only_zero = rule.by_second == [0] && !rule.by_minute.is_empty();
            if !only_zero {
                words += &past(&rule.by_second, "second", "minute");
            }
        }
        if !rule.by_minute.is_empty() {
            words += &past(&rule.by_minute, "minute", "hour");
        }
        if !rule.by_hour.is_empty() {
            let hours: Vec<_> = rule.by_hour.iter().map(|hour| hour_words(*hour)).collect();
            let unit = if hours.len() == 1 { "hour" } else { "hours" };
            words += &format!(" in the {} {unit}", list(&hours, "and"));
        }
    }
    let mut only = Vec::new();
    if !rule.by_year_day.is_empty() {
        only.push(days_of_year(rule));
    }
    if !rule.by_month_day.is_empty() {
        only.push(numbered(&rule.by_month_day, "or"));
    }
    if !rule.by_day.is_empty() {
        only.push(one_of(&rule.by_day)?);
    }
    if !only.is_empty() {
        words += &format!(" if it is {}", only.join(" and "));
    }
    Some(words)
}

/// The weekdays of a weekly rule. `BYSETPOS` picks from them in the order of the week.
fn weekly_days(rule: &Rule) -> Option<Vec<ByDay>> {
    let mut days = rule.by_day.clone();
    if rule.by_set_pos.is_empty() {
        return Some(days);
    }
    if !rule.by_month.is_empty() {
        // A week can be partly in a month that is left out, and then others are picked.
        return None;
    }
    days.sort_by_key(|day| (day.weekday - rule.week_start).rem_euclid(7));
    let count = days.len() as i32;
    let mut picked: Vec<ByDay> = rule
        .by_set_pos
        .iter()
        .map(|at| if *at > 0 { at - 1 } else { count + at })
        .filter_map(|at| days.get(usize::try_from(at).ok()?).copied())
        .collect();
    picked.sort_unstable();
    picked.dedup();
    (!picked.is_empty()).then_some(picked)
}

/// The days of a month: "the 1st and 15th", "the last weekday", "the 13th if it is a Friday".
/// `of` says of which, as in "the 1st of March".
fn month_days(rule: &Rule, of: &str) -> Option<String> {
    let numbers = &rule.by_month_day;
    if !rule.by_set_pos.is_empty() {
        let which = positions(rule);
        if rule.by_day.iter().any(|day| day.nth != 0) {
            return None;
        }
        let kind = match rule.by_day.as_slice() {
            [] => "day".to_string(),
            days => kind_of_day(days),
        };
        return Some(if numbers.is_empty() {
            format!("the {which} {kind}{of}")
        } else {
            format!("the {which} {kind} among {}{of}", numbered(numbers, "and"))
        });
    }
    match (numbers.is_empty(), rule.by_day.is_empty()) {
        (true, true) => None,
        (false, true) => Some(numbered(numbers, "and") + of),
        (true, false) => Some(placed_weekdays(&rule.by_day, "and") + of),
        (false, false) => Some(format!(
            "{}{of} if it is {}",
            numbered(numbers, "and"),
            one_of(&rule.by_day)?
        )),
    }
}

fn year_days(rule: &Rule) -> Option<String> {
    let picks = !rule.by_set_pos.is_empty();
    let mut only = Vec::new();
    if !rule.by_week_no.is_empty() || !rule.by_year_day.is_empty() {
        if picks {
            return None;
        }
        let days = if rule.by_week_no.is_empty() {
            if !rule.by_day.is_empty() {
                only.push(one_of(&rule.by_day)?);
            }
            days_of_year(rule)
        } else {
            if !rule.by_year_day.is_empty() {
                only.push(days_of_year(rule));
            }
            let days = match rule.by_day.as_slice() {
                [] => "every day".to_string(),
                days => names(days, "and"),
            };
            format!("{days} of {}", weeks(&rule.by_week_no))
        };
        if !rule.by_month_day.is_empty() {
            only.push(numbered(&rule.by_month_day, "or"));
        }
        let mut words = days;
        if !only.is_empty() {
            words += &format!(" if it is {}", only.join(" and "));
        }
        if !rule.by_month.is_empty() {
            words += &format!(" in {}", months(rule));
        }
        return Some(words);
    }
    if rule.by_month.is_empty() {
        return match (rule.by_month_day.is_empty(), picks) {
            (true, _) => month_days(rule, " of the year"),
            (false, true) => None,
            // The position of a weekday counts within the year.
            (false, false) if rule.by_day.iter().any(|day| day.nth != 0) => None,
            (false, false) => month_days(rule, " of every month"),
        };
    }
    if picks && rule.by_month.len() > 1 {
        return None;
    }
    if let ([month], [day], []) = (
        rule.by_month.as_slice(),
        rule.by_month_day.as_slice(),
        rule.by_day.as_slice(),
    ) && *day > 0
        && !picks
    {
        return Some(format!("{} {day}", month_name(*month)));
    }
    month_days(rule, &format!(" of {}", months(rule)))
}

// ----- Pieces ------------------------------------------------------------------------------

/// "A", "A and B" or "A, B, and C".
fn list(items: &[String], joiner: &str) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} {joiner} {two}"),
        [most @ .., last] => format!("{}, {joiner} {last}", most.join(", ")),
    }
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

fn weekday_name(day: ByDay) -> &'static str {
    WEEKDAYS[day.weekday.rem_euclid(7) as usize]
}

fn names(days: &[ByDay], joiner: &str) -> String {
    let names: Vec<_> = days.iter().map(|day| weekday_name(*day).into()).collect();
    list(&names, joiner)
}

/// One word for a set of weekdays if there is one, otherwise "Monday or Tuesday".
fn kind_of_day(days: &[ByDay]) -> String {
    let set: Vec<i8> = days.iter().map(|day| day.weekday).collect();
    match set.as_slice() {
        [0, 1, 2, 3, 4, 5, 6] => "day".to_string(),
        [0, 1, 2, 3, 4] => "weekday".to_string(),
        [5, 6] => "weekend day".to_string(),
        _ => names(days, "or"),
    }
}

/// "a Monday or Tuesday" or "the first Friday or the last Monday", to end "if it is".
fn one_of(days: &[ByDay]) -> Option<String> {
    let (every, placed) = (
        days.iter().all(|day| day.nth == 0),
        days.iter().all(|day| day.nth != 0),
    );
    match (every, placed) {
        (true, _) => Some(format!("a {}", kind_of_day(days))),
        (_, true) => Some(placed_weekdays(days, "or")),
        _ => None,
    }
}

/// "the first and third Monday", "every Thursday and the last Friday".
fn placed_weekdays(days: &[ByDay], joiner: &str) -> String {
    let every: Vec<ByDay> = days.iter().filter(|day| day.nth == 0).copied().collect();
    let mut groups = Vec::new();
    if !every.is_empty() {
        groups.push(match kind_of_day(&every).as_str() {
            kind @ ("day" | "weekday" | "weekend day") => format!("every {kind}"),
            _ => format!("every {}", names(&every, "and")),
        });
    }
    for weekday in 0..7 {
        let same: Vec<ByDay> = days
            .iter()
            .filter(|day| day.weekday == weekday && day.nth != 0)
            .copied()
            .collect();
        if let Some(day) = same.first() {
            let which = from_the_start(same.iter().map(|day| i32::from(day.nth)));
            groups.push(format!(
                "the {} {}",
                list(&which, joiner),
                weekday_name(*day)
            ));
        }
    }
    list(&groups, joiner)
}

fn positions(rule: &Rule) -> String {
    list(&from_the_start(rule.by_set_pos.iter().copied()), "and")
}

/// Positions as words, those that count from the end last.
fn from_the_start(numbers: impl Iterator<Item = i32>) -> Vec<String> {
    let mut numbers: Vec<i32> = numbers.collect();
    numbers.sort_by_key(|number| (*number < 0, *number));
    numbers.into_iter().map(position).collect()
}

fn position(number: i32) -> String {
    let word = match number.unsigned_abs() {
        1 => "first".to_string(),
        2 => "second".to_string(),
        3 => "third".to_string(),
        4 => "fourth".to_string(),
        5 => "fifth".to_string(),
        many => ordinal(many),
    };
    match number {
        -1 => "last".to_string(),
        ..-1 => format!("{word} to last"),
        _ => word,
    }
}

fn ordinal(number: u32) -> String {
    let ending = match (number % 100, number % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{number}{ending}")
}

/// "the 1st, 15th, and last day". Three or more in a row become "the 1st to 7th".
fn numbered(days: &[i8], joiner: &str) -> String {
    let from_start: Vec<u32> = days
        .iter()
        .filter_map(|day| u32::try_from(*day).ok())
        .collect();
    let mut items = Vec::new();
    for run in from_start.chunk_by(|a, b| a + 1 == *b) {
        match run {
            [first, _, .., last] => {
                items.push(format!("{} to {}", ordinal(*first), ordinal(*last)));
            }
            few => items.extend(few.iter().map(|day| ordinal(*day))),
        }
    }
    let from_end = days.iter().filter(|day| **day < 0);
    items.extend(from_end.map(|day| format!("{} day", position((*day).into()))));
    format!("the {}", list(&items, joiner))
}

fn days_of_year(rule: &Rule) -> String {
    let days = from_the_start(rule.by_year_day.iter().map(|day| i32::from(*day)));
    let unit = if days.len() == 1 { "day" } else { "days" };
    format!("the {} {unit} of the year", list(&days, "and"))
}

/// "week 20", "weeks 1 and 2", "the last week of the year".
fn weeks(weeks: &[i8]) -> String {
    let counted: Vec<_> = weeks
        .iter()
        .filter(|week| **week > 0)
        .map(i8::to_string)
        .collect();
    let mut items = Vec::new();
    match counted.len() {
        0 => {}
        1 => items.push(format!("week {}", counted[0])),
        _ => items.push(format!("weeks {}", list(&counted, "and"))),
    }
    let from_end = weeks.iter().filter(|week| **week < 0);
    items.extend(from_end.map(|week| format!("the {} week of the year", position((*week).into()))));
    list(&items, "and")
}

fn month_name(month: u8) -> &'static str {
    MONTHS[usize::from(month.clamp(1, 12)) - 1]
}

fn months(rule: &Rule) -> String {
    let names: Vec<_> = rule
        .by_month
        .iter()
        .map(|m| month_name(*m).into())
        .collect();
    list(&names, "and")
}

fn date_words(date: Date) -> String {
    let month = month_name(date.month() as u8);
    format!("{month} {}, {}", date.day(), date.year())
}

fn half_day(hour: i8) -> (i8, &'static str) {
    let half = if hour < 12 { "AM" } else { "PM" };
    ((hour + 11) % 12 + 1, half)
}

fn hour_words(hour: u8) -> String {
    let (hour, half) = half_day(hour as i8);
    format!("{hour} {half}")
}

fn clock(time: Time) -> String {
    let (hour, half) = half_day(time.hour());
    match time.second() {
        0 => format!("{hour}:{:02} {half}", time.minute()),
        second => format!("{hour}:{:02}:{second:02} {half}", time.minute()),
    }
}
