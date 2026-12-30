//! The editor's structured view of a rule.

mod recur_support;

use daze_core::Error;
use daze_core::model::{EventTime, Frequency, MonthlyMode, RepeatEnd, RepeatRule, Weekday};
use daze_core::recur::{repeat_rule_from_rrule, repeat_rule_to_rrule};
use recur_support::*;

/// Friday, January 29, 2027: the fifth and last Friday of its month.
fn friday() -> EventTime {
    timed("2027-01-29T09:00", "2027-01-29T10:00", NEW_YORK)
}

fn plain(frequency: Frequency) -> RepeatRule {
    RepeatRule {
        frequency,
        interval: 1,
        weekdays: Vec::new(),
        monthly: MonthlyMode::DayOfMonth,
        end: RepeatEnd::Never,
    }
}

fn to_text(rule: &RepeatRule, start: &EventTime) -> String {
    repeat_rule_to_rrule(rule, start, &tz("Asia/Tokyo")).unwrap()
}

#[test]
fn every_choice_in_the_editor_round_trips() {
    let starts = [
        friday(),
        timed("2027-01-19T23:30", "2027-01-20T00:30", "Asia/Tokyo"),
        timed("2028-02-29T00:00", "2028-02-29T01:00", "America/Havana"),
        floating("2027-02-26T08:00", "2027-02-26T09:00"),
        all_day("2027-01-31", "2027-02-01"),
    ];
    let mut choices = Vec::new();
    for frequency in [
        Frequency::Daily,
        Frequency::Weekly,
        Frequency::Monthly,
        Frequency::Yearly,
    ] {
        choices.push(plain(frequency));
    }
    choices.push(RepeatRule {
        weekdays: vec![Weekday::Monday, Weekday::Friday, Weekday::Sunday],
        ..plain(Frequency::Weekly)
    });
    choices.push(RepeatRule {
        monthly: MonthlyMode::WeekdayOfMonth,
        ..plain(Frequency::Monthly)
    });
    for start in &starts {
        for choice in &choices {
            for interval in [1, 2, 13] {
                for end in [
                    RepeatEnd::Never,
                    RepeatEnd::Count(7),
                    RepeatEnd::Until("2028-03-01".parse().unwrap()),
                ] {
                    let rule = RepeatRule {
                        interval,
                        end,
                        ..choice.clone()
                    };
                    let text = to_text(&rule, start);
                    assert_eq!(
                        repeat_rule_from_rrule(&text, start),
                        Some(rule.clone()),
                        "{text}"
                    );
                    let again = repeat_rule_from_rrule(&text, start).unwrap();
                    assert_eq!(to_text(&again, start), text);
                }
            }
        }
    }
}

#[test]
fn the_text_is_what_other_calendars_expect() {
    let friday = friday();
    let weekday = RepeatRule {
        monthly: MonthlyMode::WeekdayOfMonth,
        ..plain(Frequency::Monthly)
    };
    assert_eq!(to_text(&weekday, &friday), "FREQ=MONTHLY;BYDAY=-1FR");
    let third_tuesday = timed("2027-01-19T09:00", "2027-01-19T10:00", NEW_YORK);
    assert_eq!(to_text(&weekday, &third_tuesday), "FREQ=MONTHLY;BYDAY=3TU");
    let weekly = RepeatRule {
        interval: 2,
        weekdays: vec![Weekday::Friday, Weekday::Monday],
        ..plain(Frequency::Weekly)
    };
    assert_eq!(
        to_text(&weekly, &friday),
        "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR"
    );

    let until = RepeatRule {
        end: RepeatEnd::Until("2027-03-20".parse().unwrap()),
        ..plain(Frequency::Daily)
    };
    // The end of March 20 in New York, whatever the device's zone.
    assert_eq!(
        to_text(&until, &friday),
        "FREQ=DAILY;UNTIL=20270321T035959Z"
    );
    let day = all_day("2027-01-29", "2027-01-30");
    assert_eq!(to_text(&until, &day), "FREQ=DAILY;UNTIL=20270320");
    let floats = floating("2027-01-29T09:00", "2027-01-29T10:00");
    assert_eq!(to_text(&until, &floats), "FREQ=DAILY;UNTIL=20270320T235959");
}

#[test]
fn an_until_inside_a_day_reads_as_the_last_day_it_allows() {
    let end = |until: &str| {
        let rule = format!("FREQ=DAILY;UNTIL={until}");
        match repeat_rule_from_rrule(&rule, &friday()).unwrap().end {
            RepeatEnd::Until(date) => date.to_string(),
            other => panic!("{other:?}"),
        }
    };
    // 09:00 in New York on March 20 is 13:00 UTC.
    assert_eq!(end("20270320T130000Z"), "2027-03-20");
    assert_eq!(end("20270320T125959Z"), "2027-03-19");
    assert_eq!(end("20270320"), "2027-03-20");
}

#[test]
fn equivalent_spellings_are_recognized() {
    for (rule, frequency) in [
        ("freq=daily;interval=1", Frequency::Daily),
        ("FREQ=WEEKLY;WKST=SU;BYDAY=FR", Frequency::Weekly),
        (
            "FREQ=WEEKLY;WKST=SU;INTERVAL=2;BYDAY=TU,FR",
            Frequency::Weekly,
        ),
        ("FREQ=MONTHLY;BYMONTHDAY=29", Frequency::Monthly),
        ("FREQ=YEARLY;BYMONTH=1;BYMONTHDAY=29", Frequency::Yearly),
        ("FREQ=YEARLY;BYMONTH=1", Frequency::Yearly),
    ] {
        let read = repeat_rule_from_rrule(rule, &friday());
        assert_eq!(read.map(|r| r.frequency), Some(frequency), "{rule}");
    }
}

#[test]
fn rules_the_editor_cannot_show_are_custom() {
    for rule in [
        "garbage",
        "FREQ=HOURLY",
        "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR",
        "FREQ=DAILY;BYHOUR=9,17",
        "FREQ=DAILY;COUNT=3;UNTIL=20270320",
        // Sunday weeks group Sunday with the days after it, Monday weeks don't.
        "FREQ=WEEKLY;INTERVAL=2;WKST=SU;BYDAY=FR,SU",
        "FREQ=MONTHLY;BYMONTHDAY=15",
        "FREQ=MONTHLY;BYMONTHDAY=-1",
        "FREQ=MONTHLY;BYDAY=FR",
        "FREQ=MONTHLY;BYDAY=2FR",
        "FREQ=MONTHLY;BYDAY=1FR,3FR",
        "FREQ=MONTHLY;BYDAY=FR;BYSETPOS=-1",
        "FREQ=YEARLY;BYMONTHDAY=29",
        "FREQ=YEARLY;BYMONTH=1,7",
        "FREQ=YEARLY;BYMONTH=1;BYDAY=-1FR",
    ] {
        assert_eq!(repeat_rule_from_rrule(rule, &friday()), None, "{rule}");
    }
    // On the fourth and last Friday the editor's one weekday choice means "last", so a rule
    // that says "fourth" must not be shown as that.
    let fourth = timed("2027-02-26T09:00", "2027-02-26T10:00", NEW_YORK);
    assert_eq!(
        repeat_rule_from_rrule("FREQ=MONTHLY;BYDAY=4FR", &fourth),
        None
    );
    assert!(repeat_rule_from_rrule("FREQ=MONTHLY;BYDAY=-1FR", &fourth).is_some());
}

#[test]
fn impossible_choices_are_refused() {
    for rule in [
        RepeatRule {
            interval: 0,
            ..plain(Frequency::Daily)
        },
        RepeatRule {
            interval: 100_000,
            ..plain(Frequency::Daily)
        },
        RepeatRule {
            end: RepeatEnd::Count(0),
            ..plain(Frequency::Daily)
        },
        RepeatRule {
            end: RepeatEnd::Until("2027-01-28".parse().unwrap()),
            ..plain(Frequency::Daily)
        },
    ] {
        let result = repeat_rule_to_rrule(&rule, &friday(), &tz("UTC"));
        assert!(
            matches!(result, Err(Error::InvalidRecurrence(_))),
            "{rule:?}"
        );
    }
}
