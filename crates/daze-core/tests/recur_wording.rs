//! What rules the editor has no controls for are called.

use daze_core::model::{EventTime, OccurrenceKey, Recurrence, Zone};
use daze_core::recur::describe_recurrence;

fn timed(start: &str) -> EventTime {
    let start: jiff::civil::DateTime = start.parse().unwrap();
    EventTime::Timed {
        start,
        start_zone: Zone::named("America/New_York"),
        end: start
            .checked_add(jiff::SignedDuration::from_mins(30))
            .unwrap(),
        end_zone: Zone::named("America/New_York"),
    }
}

/// For an event at 9:00 on Friday, January 29, 2027 in New York.
fn words(rule: &str) -> String {
    let recurrence = Recurrence {
        rules: vec![rule.to_string()],
        ..Recurrence::default()
    };
    describe_recurrence(&recurrence, &timed("2027-01-29T09:00"))
}

#[test]
fn rules_are_worded_like_the_editors_own() {
    for (rule, expected) in [
        // Weeks
        (
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TH;WKST=TU;COUNT=10",
            "Every 2 weeks on Monday and Thursday, 10 times",
        ),
        (
            "FREQ=WEEKLY;BYDAY=MO,WE,FR;BYMONTH=1,2",
            "Every week on Monday, Wednesday, and Friday in January and February",
        ),
        ("FREQ=WEEKLY;BYMONTH=6", "Every week on Friday in June"),
        (
            "FREQ=WEEKLY;BYDAY=TU,TH;BYSETPOS=-1;WKST=WE",
            "Every week on Tuesday",
        ),
        (
            "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR;COUNT=1",
            "Every weekday, 1 time",
        ),
        // Days
        ("FREQ=DAILY;BYMONTH=1", "Every day in January"),
        (
            "FREQ=DAILY;INTERVAL=3;BYDAY=MO,TU",
            "Every 3 days if it is a Monday or Tuesday",
        ),
        ("FREQ=DAILY;BYMONTHDAY=1", "Every month on the 1st"),
        // Months
        (
            "FREQ=MONTHLY;BYMONTHDAY=1,15,-1",
            "Every month on the 1st, 15th, and last day",
        ),
        (
            "FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=-2",
            "Every 2 months on the second to last day",
        ),
        (
            "FREQ=MONTHLY;BYDAY=1MO,3MO",
            "Every month on the first and third Monday",
        ),
        (
            "FREQ=MONTHLY;BYDAY=2TU,-1FR",
            "Every month on the second Tuesday and the last Friday",
        ),
        ("FREQ=MONTHLY;BYDAY=TU", "Every week on Tuesday"),
        (
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;UNTIL=20270331T130000Z",
            "Every month on the last weekday until March 31, 2027",
        ),
        (
            "FREQ=MONTHLY;BYDAY=SA,SU;BYSETPOS=1",
            "Every month on the first weekend day",
        ),
        (
            "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13",
            "Every month on the 13th if it is a Friday",
        ),
        (
            "FREQ=MONTHLY;BYDAY=FR;BYSETPOS=2,-1",
            "Every month on the second and last Friday",
        ),
        (
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYMONTHDAY=13,14,15;BYSETPOS=-1",
            "Every month on the last weekday among the 13th to 15th",
        ),
        // Years
        (
            "FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=3",
            "Every year on March 3",
        ),
        (
            "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH",
            "Every year on the fourth Thursday of November",
        ),
        (
            "FREQ=MONTHLY;BYMONTH=11;BYDAY=4TH",
            "Every year on the fourth Thursday of November",
        ),
        (
            "FREQ=YEARLY;BYMONTH=3,9;BYDAY=-1SU",
            "Every year on the last Sunday of March and September",
        ),
        (
            "FREQ=YEARLY;BYMONTH=1,7",
            "Every year on the 29th of January and July",
        ),
        (
            "FREQ=YEARLY;INTERVAL=4;BYMONTH=11;BYDAY=TU;BYMONTHDAY=2,3,4,5,6,7,8",
            "Every 4 years on the 2nd to 8th of November if it is a Tuesday",
        ),
        (
            "FREQ=YEARLY;BYDAY=20MO",
            "Every year on the 20th Monday of the year",
        ),
        (
            "FREQ=YEARLY;BYDAY=FR;BYSETPOS=-1",
            "Every year on the last Friday of the year",
        ),
        (
            "FREQ=YEARLY;BYYEARDAY=1,100,-1",
            "Every year on the first, 100th, and last days of the year",
        ),
        ("FREQ=YEARLY;BYWEEKNO=20", "Every year on Friday of week 20"),
        (
            "FREQ=YEARLY;BYWEEKNO=1,-1;BYDAY=MO",
            "Every year on Monday of week 1 and the last week of the year",
        ),
        (
            "FREQ=YEARLY;INTERVAL=2;BYMONTHDAY=15",
            "Every 2 years on the 15th of every month",
        ),
        // Times of day
        ("FREQ=DAILY;BYHOUR=9,17", "Every day at 9:00 AM and 5:00 PM"),
        (
            "FREQ=WEEKLY;BYDAY=MO;BYHOUR=0,12;BYMINUTE=30",
            "Every week on Monday at 12:30 AM and 12:30 PM",
        ),
        (
            "FREQ=WEEKLY;BYHOUR=9;BYMINUTE=0;BYSECOND=0",
            "Every week on Friday",
        ),
        (
            "FREQ=DAILY;BYHOUR=8,9,10,11;BYMINUTE=0,30",
            "Every day, 8 times a day",
        ),
        ("FREQ=HOURLY;INTERVAL=2", "Every 2 hours"),
        (
            "FREQ=HOURLY;BYMINUTE=0,30;BYDAY=SA",
            "Every hour at 0 and 30 minutes past the hour if it is a Saturday",
        ),
        (
            "FREQ=HOURLY;BYHOUR=9,10;BYDAY=MO",
            "Every week on Monday at 9:00 AM and 10:00 AM",
        ),
        (
            "FREQ=MINUTELY;INTERVAL=20;BYHOUR=9,10",
            "Every 20 minutes in the 9 AM and 10 AM hours",
        ),
        (
            "FREQ=MINUTELY;BYHOUR=14;BYMINUTE=0,20,40",
            "Every day at 2:00 PM, 2:20 PM, and 2:40 PM",
        ),
    ] {
        assert_eq!(words(rule), expected, "{rule}");
    }
}

/// Better no words than wrong ones.
#[test]
fn a_rule_without_true_words_is_custom() {
    for rule in [
        // Two of a week's times rather than two of its days.
        "FREQ=WEEKLY;BYDAY=MO,TU;BYHOUR=9,17;BYSETPOS=2",
        // The last Friday of the two months together, so only June's.
        "FREQ=YEARLY;BYMONTH=3,6;BYDAY=FR;BYSETPOS=-1",
        "FREQ=WEEKLY;BYDAY=MO,FR;BYMONTH=3;BYSETPOS=1",
        "FREQ=FORTNIGHTLY",
    ] {
        assert_eq!(words(rule), "Custom", "{rule}");
    }
}

#[test]
fn several_rules_and_extra_dates_are_all_mentioned() {
    let key = |text: &str| -> OccurrenceKey { text.parse().unwrap() };
    let mut recurrence = Recurrence {
        rules: vec![
            "FREQ=WEEKLY;BYDAY=MO".to_string(),
            "FREQ=MONTHLY;BYMONTHDAY=1".to_string(),
        ],
        exclusion_rules: vec!["FREQ=YEARLY;BYMONTH=8;BYDAY=1MO".to_string()],
        // The first is the start itself, 9:00 in New York.
        extra_dates: vec![
            key("20270129T140000Z"),
            key("20270203T140000Z"),
            key("20270210T140000Z"),
        ],
        ..Recurrence::default()
    };
    let start = timed("2027-01-29T09:00");
    assert_eq!(
        describe_recurrence(&recurrence, &start),
        "Every week on Monday; every month on the 1st, plus 2 more dates, except every year on \
         the first Monday of August"
    );
    recurrence.rules.clear();
    recurrence.exclusion_rules.clear();
    recurrence.extra_dates.pop();
    assert_eq!(
        describe_recurrence(&recurrence, &start),
        "On its first date and 1 more date"
    );
}
