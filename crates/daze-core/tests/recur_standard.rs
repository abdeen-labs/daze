//! Repeating events checked against RFC 5545 itself: first the examples it prints, then many
//! generated rules compared with a slow, literal reading of its text.

mod recur_support;

use daze_core::recur::expand;
use jiff::ToSpan;
use jiff::civil::{Date, DateTime, Weekday, date};
use jiff::tz::TimeZone;
use recur_support::*;

// ---- The examples of section 3.8.5.3 ----

/// Reads dates written as `1997-09: 2-30; 1997-10: 1,15`.
fn days(text: &str) -> Vec<Date> {
    let mut days = Vec::new();
    for part in text.split(';') {
        let (month, list) = part.trim().split_once(": ").unwrap();
        for item in list.split(',') {
            let (first, last) = item.split_once('-').unwrap_or((item, item));
            for day in first.parse::<i8>().unwrap()..=last.parse().unwrap() {
                days.push(format!("{month}-{day:02}").parse().unwrap());
            }
        }
    }
    days
}

/// Every example whose occurrences are all at 9:00, with the dates the RFC prints. Where it
/// gives two rules for the same dates, both are here. Where it leaves out dates in between
/// ("2,4,6,8...24,26,28,30") they are filled in.
#[rustfmt::skip]
const EXAMPLES: &[(&str, &str, &str)] = &[
    ("1997-09-02", "FREQ=DAILY;COUNT=10", "1997-09: 2-11"),
    ("1997-09-02", "FREQ=DAILY;UNTIL=19971224T000000Z",
        "1997-09: 2-30; 1997-10: 1-31; 1997-11: 1-30; 1997-12: 1-23"),
    ("1997-09-02", "FREQ=DAILY;INTERVAL=2",
        "1997-09: 2,4,6,8,10,12,14,16,18,20,22,24,26,28,30; \
         1997-10: 2,4,6,8,10,12,14,16,18,20,22,24,26,28,30; \
         1997-11: 1,3,5,7,9,11,13,15,17,19,21,23,25,27,29; 1997-12: 1,3"),
    ("1997-09-02", "FREQ=DAILY;INTERVAL=10;COUNT=5", "1997-09: 2,12,22; 1997-10: 2,12"),
    ("1998-01-01", "FREQ=YEARLY;UNTIL=20000131T140000Z;BYMONTH=1;BYDAY=SU,MO,TU,WE,TH,FR,SA",
        "1998-01: 1-31; 1999-01: 1-31; 2000-01: 1-31"),
    ("1998-01-01", "FREQ=DAILY;UNTIL=20000131T140000Z;BYMONTH=1",
        "1998-01: 1-31; 1999-01: 1-31; 2000-01: 1-31"),
    ("1997-09-02", "FREQ=WEEKLY;COUNT=10",
        "1997-09: 2,9,16,23,30; 1997-10: 7,14,21,28; 1997-11: 4"),
    ("1997-09-02", "FREQ=WEEKLY;UNTIL=19971224T000000Z",
        "1997-09: 2,9,16,23,30; 1997-10: 7,14,21,28; 1997-11: 4,11,18,25; 1997-12: 2,9,16,23"),
    ("1997-09-02", "FREQ=WEEKLY;INTERVAL=2;WKST=SU",
        "1997-09: 2,16,30; 1997-10: 14,28; 1997-11: 11,25; 1997-12: 9,23; 1998-01: 6,20; \
         1998-02: 3,17"),
    ("1997-09-02", "FREQ=WEEKLY;UNTIL=19971007T000000Z;WKST=SU;BYDAY=TU,TH",
        "1997-09: 2,4,9,11,16,18,23,25,30; 1997-10: 2"),
    ("1997-09-02", "FREQ=WEEKLY;COUNT=10;WKST=SU;BYDAY=TU,TH",
        "1997-09: 2,4,9,11,16,18,23,25,30; 1997-10: 2"),
    ("1997-09-01", "FREQ=WEEKLY;INTERVAL=2;UNTIL=19971224T000000Z;WKST=SU;BYDAY=MO,WE,FR",
        "1997-09: 1,3,5,15,17,19,29; 1997-10: 1,3,13,15,17,27,29,31; \
         1997-11: 10,12,14,24,26,28; 1997-12: 8,10,12,22"),
    ("1997-09-02", "FREQ=WEEKLY;INTERVAL=2;COUNT=8;WKST=SU;BYDAY=TU,TH",
        "1997-09: 2,4,16,18,30; 1997-10: 2,14,16"),
    ("1997-09-05", "FREQ=MONTHLY;COUNT=10;BYDAY=1FR",
        "1997-09: 5; 1997-10: 3; 1997-11: 7; 1997-12: 5; 1998-01: 2; 1998-02: 6; 1998-03: 6; \
         1998-04: 3; 1998-05: 1; 1998-06: 5"),
    ("1997-09-05", "FREQ=MONTHLY;UNTIL=19971224T000000Z;BYDAY=1FR",
        "1997-09: 5; 1997-10: 3; 1997-11: 7; 1997-12: 5"),
    ("1997-09-07", "FREQ=MONTHLY;INTERVAL=2;COUNT=10;BYDAY=1SU,-1SU",
        "1997-09: 7,28; 1997-11: 2,30; 1998-01: 4,25; 1998-03: 1,29; 1998-05: 3,31"),
    ("1997-09-22", "FREQ=MONTHLY;COUNT=6;BYDAY=-2MO",
        "1997-09: 22; 1997-10: 20; 1997-11: 17; 1997-12: 22; 1998-01: 19; 1998-02: 16"),
    ("1997-09-28", "FREQ=MONTHLY;BYMONTHDAY=-3",
        "1997-09: 28; 1997-10: 29; 1997-11: 28; 1997-12: 29; 1998-01: 29; 1998-02: 26"),
    ("1997-09-02", "FREQ=MONTHLY;COUNT=10;BYMONTHDAY=2,15",
        "1997-09: 2,15; 1997-10: 2,15; 1997-11: 2,15; 1997-12: 2,15; 1998-01: 2,15"),
    ("1997-09-30", "FREQ=MONTHLY;COUNT=10;BYMONTHDAY=1,-1",
        "1997-09: 30; 1997-10: 1,31; 1997-11: 1,30; 1997-12: 1,31; 1998-01: 1,31; 1998-02: 1"),
    ("1997-09-10", "FREQ=MONTHLY;INTERVAL=18;COUNT=10;BYMONTHDAY=10,11,12,13,14,15",
        "1997-09: 10-15; 1999-03: 10-13"),
    ("1997-09-02", "FREQ=MONTHLY;INTERVAL=2;BYDAY=TU",
        "1997-09: 2,9,16,23,30; 1997-11: 4,11,18,25; 1998-01: 6,13,20,27; 1998-03: 3,10,17,24,31"),
    ("1997-06-10", "FREQ=YEARLY;COUNT=10;BYMONTH=6,7",
        "1997-06: 10; 1997-07: 10; 1998-06: 10; 1998-07: 10; 1999-06: 10; 1999-07: 10; \
         2000-06: 10; 2000-07: 10; 2001-06: 10; 2001-07: 10"),
    ("1997-03-10", "FREQ=YEARLY;INTERVAL=2;COUNT=10;BYMONTH=1,2,3",
        "1997-03: 10; 1999-01: 10; 1999-02: 10; 1999-03: 10; 2001-01: 10; 2001-02: 10; \
         2001-03: 10; 2003-01: 10; 2003-02: 10; 2003-03: 10"),
    ("1997-01-01", "FREQ=YEARLY;INTERVAL=3;COUNT=10;BYYEARDAY=1,100,200",
        "1997-01: 1; 1997-04: 10; 1997-07: 19; 2000-01: 1; 2000-04: 9; 2000-07: 18; \
         2003-01: 1; 2003-04: 10; 2003-07: 19; 2006-01: 1"),
    ("1997-05-19", "FREQ=YEARLY;BYDAY=20MO", "1997-05: 19; 1998-05: 18; 1999-05: 17"),
    ("1997-05-12", "FREQ=YEARLY;BYWEEKNO=20;BYDAY=MO", "1997-05: 12; 1998-05: 11; 1999-05: 17"),
    ("1997-03-13", "FREQ=YEARLY;BYMONTH=3;BYDAY=TH",
        "1997-03: 13,20,27; 1998-03: 5,12,19,26; 1999-03: 4,11,18,25"),
    ("1997-06-05", "FREQ=YEARLY;BYDAY=TH;BYMONTH=6,7,8",
        "1997-06: 5,12,19,26; 1997-07: 3,10,17,24,31; 1997-08: 7,14,21,28; \
         1998-06: 4,11,18,25; 1998-07: 2,9,16,23,30; 1998-08: 6,13,20,27; \
         1999-06: 3,10,17,24; 1999-07: 1,8,15,22,29; 1999-08: 5,12,19,26"),
    // The RFC excludes the start here, which isn't a Friday the 13th.
    ("1997-09-02", "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13",
        "1998-02: 13; 1998-03: 13; 1998-11: 13; 1999-08: 13; 2000-10: 13"),
    ("1997-09-13", "FREQ=MONTHLY;BYDAY=SA;BYMONTHDAY=7,8,9,10,11,12,13",
        "1997-09: 13; 1997-10: 11; 1997-11: 8; 1997-12: 13; 1998-01: 10; 1998-02: 7; \
         1998-03: 7; 1998-04: 11; 1998-05: 9; 1998-06: 13"),
    ("1996-11-05", "FREQ=YEARLY;INTERVAL=4;BYMONTH=11;BYDAY=TU;BYMONTHDAY=2,3,4,5,6,7,8",
        "1996-11: 5; 2000-11: 7; 2004-11: 2"),
    ("1997-09-04", "FREQ=MONTHLY;COUNT=3;BYDAY=TU,WE,TH;BYSETPOS=3",
        "1997-09: 4; 1997-10: 7; 1997-11: 6"),
    ("1997-09-29", "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-2",
        "1997-09: 29; 1997-10: 30; 1997-11: 27; 1997-12: 30; 1998-01: 29; 1998-02: 26; \
         1998-03: 30"),
    ("1997-08-05", "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO", "1997-08: 5,10,19,24"),
    ("1997-08-05", "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU", "1997-08: 5,17,19,31"),
    ("2007-01-15", "FREQ=MONTHLY;BYMONTHDAY=15,30;COUNT=5",
        "2007-01: 15,30; 2007-02: 15; 2007-03: 15,30"),
];

#[test]
fn the_examples_in_the_standard_give_the_dates_it_prints() {
    for (start, rule, printed) in EXAMPLES {
        let mut event = series(
            timed(
                &format!("{start}T09:00"),
                &format!("{start}T10:00"),
                NEW_YORK,
            ),
            &[rule],
        );
        let expected = days(printed);
        if !printed.starts_with(&start[..7]) {
            exclude(&mut event, &[&start.replace('-', "")]);
        }
        // An endless rule is printed up to some date, so only that much can be compared.
        let is_endless = !rule.contains("COUNT") && !rule.contains("UNTIL");
        let last = *expected.last().unwrap();
        let end = if is_endless {
            last.tomorrow().unwrap()
        } else {
            last + 20.years()
        };
        let found = expand_in(&event, "1996-01-01", &end.to_string(), NEW_YORK);
        let expected: Vec<_> = expected.iter().map(|day| format!("{day}T09:00")).collect();
        assert_eq!(local(&found, NEW_YORK), expected, "{rule} from {start}");
    }
}

#[test]
fn the_examples_in_the_standard_give_the_times_it_prints() {
    let every_twenty_minutes: Vec<_> = (2..=3)
        .flat_map(|day| (9..=16).map(move |hour| (day, hour)))
        .flat_map(|(day, hour)| [0, 20, 40].map(|minute| (day, hour, minute)))
        .collect();
    let on_the_second = |times: &[(i32, i32)]| -> Vec<_> {
        times
            .iter()
            .map(|(hour, minute)| (2, *hour, *minute))
            .collect()
    };
    for (rule, expected) in [
        // As corrected by erratum 3883. The RFC printed 17:00 UTC, which is 1 PM there.
        (
            "FREQ=HOURLY;INTERVAL=3;UNTIL=19970902T210000Z",
            on_the_second(&[(9, 0), (12, 0), (15, 0)]),
        ),
        (
            "FREQ=MINUTELY;INTERVAL=15;COUNT=6",
            on_the_second(&[(9, 0), (9, 15), (9, 30), (9, 45), (10, 0), (10, 15)]),
        ),
        (
            "FREQ=MINUTELY;INTERVAL=90;COUNT=4",
            on_the_second(&[(9, 0), (10, 30), (12, 0), (13, 30)]),
        ),
        (
            "FREQ=DAILY;BYHOUR=9,10,11,12,13,14,15,16;BYMINUTE=0,20,40",
            every_twenty_minutes.clone(),
        ),
        (
            "FREQ=MINUTELY;INTERVAL=20;BYHOUR=9,10,11,12,13,14,15,16",
            every_twenty_minutes,
        ),
    ] {
        let event = series(
            timed("1997-09-02T09:00", "1997-09-02T09:10", NEW_YORK),
            &[rule],
        );
        let found = expand_in(&event, "1997-09-01", "1997-09-04", NEW_YORK);
        let expected: Vec<_> = expected
            .iter()
            .map(|(day, hour, minute)| format!("1997-09-{day:02}T{hour:02}:{minute:02}"))
            .collect();
        assert_eq!(local(&found, NEW_YORK), expected, "{rule}");
    }
}

// ---- Week numbers ----

const WHOLE_WEEK: &str = "BYDAY=MO,TU,WE,TH,FR,SA,SU";

#[test]
fn week_numbers_agree_with_the_iso_calendar() {
    let start = date(2015, 1, 1);
    for week in [1i8, 2, 20, 52, 53, -1, -2, -53] {
        let rule = format!("FREQ=YEARLY;BYWEEKNO={week};{WHOLE_WEEK}");
        let event = series(all_day("2015-01-01", "2015-01-02"), &[&rule]);
        let expected: Vec<_> = start
            .series(1.day())
            .take_while(|day| day.year() < 2060)
            .filter(|day| {
                let iso = day.iso_week_date();
                let from_end = iso.week() - iso.weeks_in_year() - 1;
                *day == start || iso.week() == week || from_end == week
            })
            .map(|day| day.strftime("%Y%m%d").to_string())
            .collect();
        assert_eq!(
            dates(&event, "2015-01-01", "2060-01-01"),
            expected,
            "week {week}"
        );
    }
}

#[test]
fn an_interval_with_week_numbers_goes_by_calendar_years() {
    // Week 53 of 2026 ends on January 3, 2027, and 2027 is a year the rule leaves out. The
    // standard doesn't say what should happen to those three days, and calendar apps differ.
    let rule = format!("FREQ=YEARLY;INTERVAL=2;BYWEEKNO=53;{WHOLE_WEEK}");
    let event = series(all_day("2026-12-28", "2026-12-29"), &[&rule]);
    assert_eq!(
        dates(&event, "2026-01-01", "2033-06-01"),
        [
            "20261228", "20261229", "20261230", "20261231", // 2026
            "20321227", "20321228", "20321229", "20321230", "20321231", // 2032
        ]
    );
}

// ---- A literal reading of section 3.3.10 ----

/// The same numbers on every run, so a failure can be repeated.
struct Dice(u64);

impl Dice {
    /// A number from `low` to `high`.
    fn roll(&mut self, low: i64, high: i64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        low + (self.0 >> 20) as i64 % (high - low + 1)
    }

    fn chance(&mut self, percent: i64) -> bool {
        self.roll(1, 100) <= percent
    }

    fn one<T: Clone>(&mut self, list: &[T]) -> T {
        list[self.roll(0, list.len() as i64 - 1) as usize].clone()
    }

    /// Up to `most` numbers from 1 to `high`, some of them negative.
    fn either_way(&mut self, most: i64, high: i64) -> Vec<i64> {
        let count = self.roll(1, most);
        sorted((0..count).map(|_| self.roll(1, high) * self.one(&[1, 1, -1])))
    }
}

fn sorted<T: Ord>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut items: Vec<_> = items.collect();
    items.sort();
    items.dedup();
    items
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

const WEEK: [(&str, Weekday); 7] = [
    ("MO", Weekday::Monday),
    ("TU", Weekday::Tuesday),
    ("WE", Weekday::Wednesday),
    ("TH", Weekday::Thursday),
    ("FR", Weekday::Friday),
    ("SA", Weekday::Saturday),
    ("SU", Weekday::Sunday),
];

/// A rule as the standard describes it. An empty list is a part that isn't there.
struct Plain {
    every: Every,
    interval: i64,
    count: Option<usize>,
    until: Option<DateTime>,
    months: Vec<i64>,
    week_numbers: Vec<i64>,
    year_days: Vec<i64>,
    month_days: Vec<i64>,
    /// Places in [`WEEK`], each with a position or 0.
    weekdays: Vec<(usize, i64)>,
    hours: Vec<i64>,
    set_positions: Vec<i64>,
    /// A place in [`WEEK`].
    week_start: usize,
}

/// Which one of its kind `day` is from `first` up to but not including `next`, going in
/// steps of seven days: counted from the front, and counted from the back as a negative.
fn places(day: Date, first: Date, next: Date) -> [i64; 2] {
    let front = (0i64..).take_while(|weeks| day - (weeks * 7).days() >= first);
    let back = (0i64..).take_while(|weeks| day + (weeks * 7).days() < next);
    [front.count() as i64, -(back.count() as i64)]
}

/// Whether `day` is the `nth` day from `first` up to but not including `next`.
fn is_nth_day(day: Date, nth: i64, first: Date, next: Date) -> bool {
    if nth > 0 {
        first + (nth - 1).days() == day
    } else {
        next + nth.days() == day
    }
}

impl Plain {
    fn random(dice: &mut Dice, start: Date) -> Plain {
        let every = dice.one(&[
            Every::Day,
            Every::Week,
            Every::Month,
            Every::Month,
            Every::Year,
            Every::Year,
            Every::Year,
        ]);
        let mut rule = Plain {
            every,
            interval: dice.one(&[1, 1, 1, 2, 2, 3, 5]),
            count: None,
            until: None,
            months: Vec::new(),
            week_numbers: Vec::new(),
            year_days: Vec::new(),
            month_days: Vec::new(),
            weekdays: Vec::new(),
            hours: Vec::new(),
            set_positions: Vec::new(),
            week_start: dice.roll(0, 6) as usize,
        };
        if dice.chance(30) {
            rule.months = sorted((0..dice.roll(1, 5)).map(|_| dice.roll(1, 12)));
        }
        if every == Every::Year && dice.chance(30) {
            rule.week_numbers = if dice.chance(50) {
                dice.one(&[vec![1], vec![53], vec![-1], vec![-53, 1], vec![1, 52, 53]])
            } else {
                dice.either_way(4, 53)
            };
        }
        if every == Every::Year && dice.chance(15) {
            rule.year_days = dice.either_way(20, 366);
        }
        if every != Every::Week && dice.chance(30) {
            rule.month_days = dice.either_way(6, 31);
        }
        if dice.chance(60) {
            // Positions belong to monthly and yearly rules, and not beside week numbers.
            let most = match every {
                Every::Month => 5,
                Every::Year if !rule.week_numbers.is_empty() => 0,
                Every::Year if rule.months.is_empty() => 53,
                Every::Year => 5,
                _ => 0,
            };
            rule.weekdays = sorted((0..dice.roll(1, 5)).map(|_| {
                let nth = if most > 0 && dice.chance(50) {
                    dice.roll(1, most) * dice.one(&[1, -1])
                } else {
                    0
                };
                (dice.roll(0, 6) as usize, nth)
            }));
        }
        if dice.chance(15) {
            rule.hours = sorted((0..3).map(|_| dice.roll(0, 23)));
        }
        if dice.chance(25) {
            let high = dice.one(&[1, 3, 10]);
            rule.set_positions = dice.either_way(2, high);
        }
        if dice.chance(20) {
            rule.count = Some(dice.roll(1, 40) as usize);
        } else if dice.chance(15) {
            let last = start + dice.roll(-10, 3000).days();
            rule.until = Some(last.at(9, 0, 0, 0));
        }
        rule
    }

    fn text(&self) -> String {
        let list = |numbers: &[i64]| {
            let numbers: Vec<_> = numbers.iter().map(i64::to_string).collect();
            numbers.join(",")
        };
        let every = match self.every {
            Every::Day => "DAILY",
            Every::Week => "WEEKLY",
            Every::Month => "MONTHLY",
            Every::Year => "YEARLY",
        };
        let weekdays: Vec<_> = self
            .weekdays
            .iter()
            .map(|(day, nth)| match nth {
                0 => WEEK[*day].0.to_string(),
                nth => format!("{nth}{}", WEEK[*day].0),
            })
            .collect();
        let count = self.count.map(|count| count.to_string());
        let until = self
            .until
            .map(|until| until.strftime("%Y%m%dT%H%M%SZ").to_string());
        let mut text = format!(
            "FREQ={every};INTERVAL={};WKST={}",
            self.interval, WEEK[self.week_start].0
        );
        for (name, value) in [
            ("BYMONTH", list(&self.months)),
            ("BYWEEKNO", list(&self.week_numbers)),
            ("BYYEARDAY", list(&self.year_days)),
            ("BYMONTHDAY", list(&self.month_days)),
            ("BYDAY", weekdays.join(",")),
            ("BYHOUR", list(&self.hours)),
            ("BYSETPOS", list(&self.set_positions)),
            ("COUNT", count.unwrap_or_default()),
            ("UNTIL", until.unwrap_or_default()),
        ] {
            if !value.is_empty() {
                text.push_str(&format!(";{name}={value}"));
            }
        }
        text
    }

    /// Whether a new day, week, month or year begins on `day`.
    fn begins_period(&self, day: Date) -> bool {
        match self.every {
            Every::Day => true,
            Every::Week => day.weekday() == WEEK[self.week_start].1,
            Every::Month => day.day() == 1,
            Every::Year => day.day() == 1 && day.month() == 1,
        }
    }

    /// "Week number one of the calendar year is the first week that contains at least four
    /// (4) days in that calendar year", which is the week January 4 is in.
    fn week_one(&self, year: i16) -> Date {
        let mut day = date(year, 1, 4);
        while day.weekday() != WEEK[self.week_start].1 {
            day = day.yesterday().unwrap();
        }
        day
    }

    /// Asks each part of the rule in turn whether it allows `day`.
    fn allows(&self, day: Date, start: Date) -> bool {
        if !self.months.is_empty() && !self.months.contains(&day.month().into()) {
            return false;
        }
        // The first day of the month or year `day` is in, and of the one after it.
        let month = || (day.first_of_month(), day.first_of_month() + 1.month());
        let year = || (day.first_of_year(), day.first_of_year() + 1.year());
        if !self.month_days.is_empty() {
            let (first, next) = month();
            let mut asked = self.month_days.iter();
            if !asked.any(|nth| is_nth_day(day, *nth, first, next)) {
                return false;
            }
        }
        if !self.year_days.is_empty() {
            let (first, next) = year();
            let mut asked = self.year_days.iter();
            if !asked.any(|nth| is_nth_day(day, *nth, first, next)) {
                return false;
            }
        }
        if !self.weekdays.is_empty() {
            let by_month = self.every == Every::Month || !self.months.is_empty();
            let is_place = |nth: &i64| {
                let (first, next) = if by_month { month() } else { year() };
                places(day, first, next).contains(nth)
            };
            let fits = self.weekdays.iter().any(|(weekday, nth)| {
                WEEK[*weekday].1 == day.weekday() && (*nth == 0 || is_place(nth))
            });
            if !fits {
                return false;
            }
        }
        if !self.week_numbers.is_empty() {
            // The first days of January can be in the last week of the year before, and the
            // last ones of December in the first week of the year after.
            let fits = (day.year() - 1..=day.year() + 1).any(|year| {
                let (first, next) = (self.week_one(year), self.week_one(year + 1));
                let numbers = places(day, first, next);
                first <= day && day < next && numbers.iter().any(|n| self.week_numbers.contains(n))
            });
            if !fits {
                return false;
            }
        }
        // "If BYDAY, BYMONTHDAY [...] are not specified, the appropriate day [...] would have
        // been retrieved from the DTSTART property."
        if self.weekdays.is_empty() && self.month_days.is_empty() && self.year_days.is_empty() {
            let has_months = !self.months.is_empty();
            return match self.every {
                Every::Day => true,
                Every::Week => day.weekday() == start.weekday(),
                Every::Month => day.day() == start.day(),
                Every::Year if !self.week_numbers.is_empty() => day.weekday() == start.weekday(),
                Every::Year => {
                    day.day() == start.day() && (has_months || day.month() == start.month())
                }
            };
        }
        true
    }

    /// Goes over every day from the start and keeps what the rule allows, up to `end` or a
    /// little past it.
    fn occurrences(&self, start: DateTime, end: Date) -> Vec<DateTime> {
        let mut day = start.date();
        while !self.begins_period(day) {
            day = day.yesterday().unwrap();
        }
        // The start is always the first occurrence.
        let mut found = vec![start];
        let mut period = 0;
        let mut set = Vec::new();
        while day <= end {
            if period % self.interval == 0 && self.allows(day, start.date()) {
                if self.hours.is_empty() {
                    set.push(day.to_datetime(start.time()));
                }
                for hour in &self.hours {
                    set.push(day.at(*hour as i8, start.minute(), 0, 0));
                }
            }
            day = day.tomorrow().unwrap();
            if !self.begins_period(day) {
                continue;
            }
            // The period is over, so its set is complete.
            period += 1;
            let size = set.len() as i64;
            for (index, moment) in set.drain(..).enumerate() {
                let index = index as i64;
                let is_picked = self.set_positions.is_empty()
                    || self.set_positions.contains(&(index + 1))
                    || self.set_positions.contains(&(index - size));
                if !is_picked || moment <= start {
                    continue;
                }
                if self.count == Some(found.len()) || self.until.is_some_and(|last| moment > last) {
                    return found;
                }
                found.push(moment);
            }
        }
        found
    }
}

#[test]
fn generated_rules_agree_with_a_day_by_day_reading_of_the_standard() {
    let mut dice = Dice(5545);
    let utc = TimeZone::UTC;
    let mut repeating = 0;
    const RULES: usize = 700;
    for number in 0..RULES {
        let first = date(1995, 1, 1) + dice.roll(0, 12_000).days();
        let rule = Plain::random(&mut dice, first);
        let start = first.at(9, 30, 0, 0);
        let years = if number % 10 == 0 { 30 } else { 5 };
        let end = first + years.years();
        let expected = rule.occurrences(start, end + 1.year());
        repeating += usize::from(expected.len() > 2);

        let text = rule.text();
        let time = timed(&start.to_string(), &(start + 1.minute()).to_string(), "UTC");
        let event = series(time, &[&text]);
        // Everything, and then a window that opens long after the start.
        let late = first + (years * 300).days();
        for (from, to) in [(first, end), (late, late + 100.days())] {
            let found = expand(
                &event,
                &[],
                window(&from.to_string(), &to.to_string()),
                &utc,
            );
            let found: Vec<DateTime> = found
                .unwrap()
                .iter()
                .map(|occurrence| utc.to_datetime(occurrence.start))
                .collect();
            let expected: Vec<_> = expected
                .iter()
                .filter(|moment| from <= moment.date() && moment.date() < to)
                .copied()
                .collect();
            assert_eq!(found, expected, "{text} from {start}, {from} to {to}");
        }
    }
    assert!(repeating > RULES * 2 / 3, "only {repeating} rules repeat");
}
