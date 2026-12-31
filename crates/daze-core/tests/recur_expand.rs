//! Expanding events into occurrences.

mod recur_support;

use std::time::{Duration, Instant};

use daze_core::Error;
use daze_core::model::{EventStatus, EventTime, OccurrenceKey, Window, Zone};
use daze_core::recur::{expand, occurrence_time, series_bounds};
use jiff::ToSpan;
use recur_support::*;

fn all(event: &daze_core::model::Event) -> Vec<String> {
    dates(event, "2000-01-01", "2060-01-01")
}

// ---- A series with a moved occurrence, across daylight saving changes ----

#[test]
fn a_weekly_event_with_a_moved_occurrence_survives_both_daylight_saving_changes() {
    let event = series(
        timed("2027-03-01T09:00", "2027-03-01T09:30", NEW_YORK),
        &["FREQ=WEEKLY;BYDAY=MO"],
    );
    // Monday March 22 moves to Wednesday March 24 at 15:00.
    let moved = override_of(
        &event,
        "20270322T130000Z",
        timed("2027-03-24T15:00", "2027-03-24T15:30", NEW_YORK),
        "Standup, moved",
    );
    let overrides = [moved.clone()];
    let device = tz(NEW_YORK);

    let spring = expand(
        &event,
        &overrides,
        window("2027-03-01", "2027-04-01"),
        &device,
    )
    .unwrap();
    assert_eq!(
        local(&spring, NEW_YORK),
        [
            "2027-03-01T09:00",
            "2027-03-08T09:00",
            "2027-03-15T09:00",
            "2027-03-24T15:00",
            "2027-03-29T09:00",
        ]
    );
    assert_eq!(
        starts(&spring),
        [
            "2027-03-01T14:00:00Z",
            "2027-03-08T14:00:00Z",
            "2027-03-15T13:00:00Z",
            "2027-03-24T19:00:00Z",
            "2027-03-29T13:00:00Z",
        ]
    );
    assert_eq!(
        keys(&spring),
        [
            "20270301T140000Z",
            "20270308T140000Z",
            "20270315T130000Z",
            "20270322T130000Z",
            "20270329T130000Z",
        ]
    );
    for occurrence in &spring {
        let is_moved = occurrence.key == key("20270322T130000Z");
        assert_eq!(occurrence.is_override, is_moved);
        let row = if is_moved { &moved.id } else { &event.id };
        assert_eq!(&occurrence.event_id, row);
        assert_eq!(occurrence.series_id.as_ref(), Some(&event.id));
        assert_eq!(
            occurrence.end.duration_since(occurrence.start).as_mins(),
            30
        );
    }

    let autumn = expand(
        &event,
        &overrides,
        window("2027-10-30", "2027-11-16"),
        &device,
    )
    .unwrap();
    assert_eq!(
        starts(&autumn),
        [
            "2027-11-01T13:00:00Z",
            "2027-11-08T14:00:00Z",
            "2027-11-15T14:00:00Z",
        ]
    );
    assert_eq!(
        local(&autumn, NEW_YORK),
        ["2027-11-01T09:00", "2027-11-08T09:00", "2027-11-15T09:00"]
    );

    // Keys and instants are the same whatever window or device asks.
    let year = expand(
        &event,
        &overrides,
        window("2027-01-01", "2028-01-01"),
        &tz("Asia/Tokyo"),
    )
    .unwrap();
    for occurrence in spring.iter().chain(&autumn) {
        assert!(year.contains(occurrence));
    }
    assert_eq!(year.len(), 44);
}

// ---- Daylight saving ----

#[test]
fn a_time_skipped_by_spring_forward_shifts_later_and_is_not_dropped() {
    let event = series(
        timed("2027-03-07T02:30", "2027-03-07T03:30", NEW_YORK),
        &["FREQ=WEEKLY"],
    );
    let found = expand_in(&event, "2027-03-07", "2027-03-23", NEW_YORK);
    assert_eq!(
        starts(&found),
        [
            "2027-03-07T07:30:00Z",
            "2027-03-14T07:30:00Z",
            "2027-03-21T06:30:00Z",
        ]
    );
    assert_eq!(
        local(&found, NEW_YORK),
        ["2027-03-07T02:30", "2027-03-14T03:30", "2027-03-21T02:30"]
    );
    assert!(
        found
            .iter()
            .all(|o| o.end.duration_since(o.start).as_mins() == 60),
        "the shifted occurrence keeps its length"
    );
}

#[test]
fn a_time_repeated_by_fall_back_happens_once_at_the_first_of_the_two() {
    let event = series(
        timed("2027-10-31T01:30", "2027-10-31T01:45", NEW_YORK),
        &["FREQ=WEEKLY"],
    );
    let found = expand_in(&event, "2027-10-31", "2027-11-16", NEW_YORK);
    assert_eq!(
        starts(&found),
        [
            "2027-10-31T05:30:00Z",
            "2027-11-07T05:30:00Z",
            "2027-11-14T06:30:00Z",
        ]
    );
}

#[test]
fn a_zone_that_changes_at_midnight_keeps_every_occurrence() {
    // Cuba went from 00:00 to 01:00 on 2025-03-09 and from 01:00 back to 00:00 on
    // 2025-11-02. Past dates, because Cuba's future changes have been rewritten before.
    const HAVANA: &str = "America/Havana";
    let timed_event = series(
        timed("2025-03-08T00:00", "2025-03-08T00:30", HAVANA),
        &["FREQ=DAILY"],
    );
    let spring = expand_in(&timed_event, "2025-03-08", "2025-03-11", HAVANA);
    assert_eq!(
        local(&spring, HAVANA),
        ["2025-03-08T00:00", "2025-03-09T01:00", "2025-03-10T00:00"]
    );
    let autumn = expand_in(&timed_event, "2025-11-01", "2025-11-04", HAVANA);
    assert_eq!(
        starts(&autumn),
        [
            "2025-11-01T04:00:00Z",
            "2025-11-02T04:00:00Z",
            "2025-11-03T05:00:00Z",
        ]
    );

    let day_event = series(all_day("2025-03-08", "2025-03-09"), &["FREQ=DAILY"]);
    let spring = expand_in(&day_event, "2025-03-08", "2025-03-11", HAVANA);
    assert_eq!(keys(&spring), ["20250308", "20250309", "20250310"]);
    assert_eq!(
        starts(&spring),
        [
            "2025-03-08T05:00:00Z",
            "2025-03-09T05:00:00Z",
            "2025-03-10T04:00:00Z",
        ]
    );
    assert_eq!(spring[0].end, spring[1].start);
    assert_eq!(spring[1].end, spring[2].start);
}

#[test]
fn an_overnight_event_ends_at_the_same_clock_time_when_the_clocks_change() {
    let event = series(
        timed("2027-03-12T22:00", "2027-03-13T06:00", NEW_YORK),
        &["FREQ=DAILY"],
    );
    for (from, to, hours) in [
        ("2027-03-14", "2027-03-15", 7),
        ("2027-11-07", "2027-11-08", 9),
        ("2027-11-08", "2027-11-09", 8),
    ] {
        let found = expand_in(&event, from, to, NEW_YORK);
        let night = found.last().unwrap();
        let end = tz(NEW_YORK).to_datetime(night.end);
        assert_eq!((end.hour(), end.minute()), (6, 0));
        assert_eq!(
            night.end.duration_since(night.start).as_hours(),
            hours,
            "{from}"
        );
    }
}

#[test]
fn an_end_in_another_zone_is_resolved_there() {
    // Leaves New York at 20:00, lands in London at 08:00. On March 14 only New York has
    // changed its clocks, so the flight is an hour longer on paper.
    let event = series(
        EventTime::Timed {
            start: "2027-03-12T20:00".parse().unwrap(),
            start_zone: Zone::named(NEW_YORK),
            end: "2027-03-13T08:00".parse().unwrap(),
            end_zone: Zone::named("Europe/London"),
        },
        &["FREQ=DAILY;COUNT=3"],
    );
    let found = expand_in(&event, "2027-03-01", "2027-04-01", NEW_YORK);
    let hours: Vec<_> = found
        .iter()
        .map(|o| o.end.duration_since(o.start).as_hours())
        .collect();
    assert_eq!(hours, [7, 7, 8]);
}

#[test]
fn an_hourly_event_happens_every_real_hour_across_both_changes() {
    let event = series(
        timed("2027-03-13T12:00", "2027-03-13T12:15", NEW_YORK),
        &["FREQ=HOURLY"],
    );
    for (from, to) in [("2027-03-14", "2027-03-15"), ("2027-11-07", "2027-11-08")] {
        let found = expand_in(&event, from, to, NEW_YORK);
        assert_eq!(found.len(), 24);
        for pair in found.windows(2) {
            assert_eq!(pair[1].start.duration_since(pair[0].start).as_mins(), 60);
        }
        for occurrence in &found {
            assert_eq!(
                occurrence.end.duration_since(occurrence.start).as_mins(),
                15
            );
        }
        let mut distinct = keys(&found);
        distinct.dedup();
        assert_eq!(distinct.len(), 24);
    }
}

#[test]
fn an_hourly_rule_filters_by_local_hour() {
    let event = series(
        timed("2027-03-12T09:00", "2027-03-12T09:15", NEW_YORK),
        &["FREQ=HOURLY;BYHOUR=9,17;BYDAY=FR,SA,SU"],
    );
    assert_eq!(
        local(
            &expand_in(&event, "2027-03-12", "2027-03-20", NEW_YORK),
            NEW_YORK
        ),
        [
            "2027-03-12T09:00",
            "2027-03-12T17:00",
            "2027-03-13T09:00",
            "2027-03-13T17:00",
            "2027-03-14T09:00",
            "2027-03-14T17:00",
            "2027-03-19T09:00",
            "2027-03-19T17:00",
        ]
    );
}

#[test]
fn sub_daily_rules_honor_interval_count_and_named_minutes() {
    let start = timed("2027-06-01T09:10", "2027-06-01T09:15", NEW_YORK);
    let times = |rule: &str, from: &str, to: &str| {
        local(
            &expand_in(&series(start.clone(), &[rule]), from, to, NEW_YORK),
            NEW_YORK,
        )
    };
    assert_eq!(
        times(
            "FREQ=MINUTELY;INTERVAL=90;COUNT=4",
            "2027-06-01",
            "2027-07-01"
        ),
        [
            "2027-06-01T09:10",
            "2027-06-01T10:40",
            "2027-06-01T12:10",
            "2027-06-01T13:40",
        ]
    );
    // The 100th occurrence is 99 hours after the first, seen from a later window.
    assert_eq!(
        times("FREQ=HOURLY;COUNT=100", "2027-06-05", "2027-07-01")
            .last()
            .unwrap(),
        "2027-06-05T12:10"
    );
    assert_eq!(
        times(
            "FREQ=HOURLY;BYMINUTE=0,10,40;COUNT=5",
            "2027-06-01",
            "2027-07-01"
        ),
        [
            "2027-06-01T09:10",
            "2027-06-01T09:40",
            "2027-06-01T10:00",
            "2027-06-01T10:10",
            "2027-06-01T10:40",
        ]
    );
    assert_eq!(
        times(
            "FREQ=MINUTELY;BYHOUR=9;BYMINUTE=10,20;COUNT=3",
            "2027-06-01",
            "2027-07-01"
        ),
        ["2027-06-01T09:10", "2027-06-01T09:20", "2027-06-02T09:10"]
    );
    assert_eq!(
        times(
            "FREQ=HOURLY;BYMINUTE=0,10,40;BYSETPOS=-1;COUNT=3",
            "2027-06-01",
            "2027-07-01"
        ),
        ["2027-06-01T09:10", "2027-06-01T09:40", "2027-06-01T10:40"]
    );
}

// ---- All-day and floating events ----

#[test]
fn changing_the_device_zone_moves_all_day_instants_but_not_keys() {
    let event = series(all_day("2027-03-12", "2027-03-14"), &["FREQ=WEEKLY"]);
    let in_zone = |zone: &str| expand_in(&event, "2027-03-10", "2027-03-25", zone);
    let (tokyo, new_york) = (in_zone("Asia/Tokyo"), in_zone(NEW_YORK));
    assert_eq!(keys(&tokyo), ["20270312", "20270319"]);
    assert_eq!(keys(&tokyo), keys(&new_york));
    assert_eq!(
        starts(&tokyo),
        ["2027-03-11T15:00:00Z", "2027-03-18T15:00:00Z"]
    );
    assert_eq!(
        starts(&new_york),
        ["2027-03-12T05:00:00Z", "2027-03-19T04:00:00Z"]
    );
    let span = new_york[1].all_day.unwrap();
    assert_eq!(span.start.to_string(), "2027-03-19");
    assert_eq!(span.end.to_string(), "2027-03-21");
    assert_eq!(new_york[1].end, at("2027-03-21T04:00:00Z"));
}

#[test]
fn a_floating_series_keeps_its_clock_time_on_any_device() {
    let event = series(
        floating("2027-03-13T08:00", "2027-03-13T09:00"),
        &["FREQ=DAILY;COUNT=2"],
    );
    let tokyo = expand_in(&event, "2027-03-01", "2027-04-01", "Asia/Tokyo");
    let new_york = expand_in(&event, "2027-03-01", "2027-04-01", NEW_YORK);
    assert_eq!(keys(&tokyo), ["20270313T080000", "20270314T080000"]);
    assert_eq!(keys(&tokyo), keys(&new_york));
    assert_eq!(
        starts(&tokyo),
        ["2027-03-12T23:00:00Z", "2027-03-13T23:00:00Z"]
    );
    assert_eq!(
        starts(&new_york),
        ["2027-03-13T13:00:00Z", "2027-03-14T12:00:00Z"]
    );
}

// ---- Single events ----

#[test]
fn a_single_event_is_keyed_by_its_own_start() {
    for (time, expected) in [
        (
            timed("2027-03-15T09:00", "2027-03-15T10:00", NEW_YORK),
            "20270315T130000Z",
        ),
        (
            floating("2027-03-15T09:00", "2027-03-15T10:00"),
            "20270315T090000",
        ),
        (all_day("2027-03-15", "2027-03-16"), "20270315"),
    ] {
        let event = single(time);
        let found = expand_in(&event, "2027-03-15", "2027-03-17", NEW_YORK);
        assert_eq!(keys(&found), [expected]);
        assert_eq!(found[0].series_id, None);
        assert!(!found[0].is_override);
        assert!(expand_in(&event, "2027-03-17", "2027-03-18", NEW_YORK).is_empty());
    }
}

#[test]
fn an_occurrence_already_under_way_when_the_window_opens_is_included() {
    let event = series(
        timed("2027-01-04T09:00", "2027-01-08T17:00", NEW_YORK),
        &["FREQ=MONTHLY;BYDAY=1MO"],
    );
    let found = expand_in(&event, "2027-02-04", "2027-02-05", NEW_YORK);
    assert_eq!(local(&found, NEW_YORK), ["2027-02-01T09:00"]);
    assert!(expand_in(&event, "2027-02-06", "2027-02-07", NEW_YORK).is_empty());
}

// ---- Overrides and exclusions ----

fn weekly() -> daze_core::model::Event {
    series(
        timed("2027-06-07T09:00", "2027-06-07T10:00", NEW_YORK),
        &["FREQ=WEEKLY"],
    )
}

#[test]
fn an_override_crosses_the_window_edge_with_its_new_time() {
    let event = weekly();
    let out = override_of(
        &event,
        "20270614T130000Z",
        timed("2027-08-01T09:00", "2027-08-01T10:00", NEW_YORK),
        "Later",
    );
    let into = override_of(
        &event,
        "20280306T140000Z",
        timed("2027-06-16T09:00", "2027-06-16T10:00", NEW_YORK),
        "Earlier",
    );
    let overrides = [out, into];
    let device = tz(NEW_YORK);
    let june = expand(
        &event,
        &overrides,
        window("2027-06-12", "2027-06-20"),
        &device,
    )
    .unwrap();
    assert_eq!(keys(&june), ["20280306T140000Z"]);
    assert_eq!(local(&june, NEW_YORK), ["2027-06-16T09:00"]);
    let march = expand(
        &event,
        &overrides,
        window("2028-03-05", "2028-03-08"),
        &device,
    )
    .unwrap();
    assert!(march.is_empty());
}

#[test]
fn a_cancelled_override_removes_its_occurrence() {
    let event = weekly();
    let mut cancelled = override_of(&event, "20270614T130000Z", event.time.clone(), "");
    cancelled.status = EventStatus::Cancelled;
    let found = expand(
        &event,
        &[cancelled],
        window("2027-06-01", "2027-06-25"),
        &tz(NEW_YORK),
    )
    .unwrap();
    assert_eq!(keys(&found), ["20270607T130000Z", "20270621T130000Z"]);
}

#[test]
fn the_newest_of_two_overrides_for_one_occurrence_wins() {
    let event = weekly();
    let time = |hour: &str| {
        timed(
            &format!("2027-06-14T{hour}:00"),
            &format!("2027-06-14T{hour}:30"),
            NEW_YORK,
        )
    };
    let mut newer = override_of(&event, "20270614T130000Z", time("15"), "Newer");
    newer.sequence = 5;
    let older = override_of(&event, "20270614T130000Z", time("11"), "Older");
    let found = expand(
        &event,
        &[newer.clone(), older],
        window("2027-06-14", "2027-06-15"),
        &tz(NEW_YORK),
    )
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].event_id, newer.id);
}

#[test]
fn a_bare_date_matches_the_timed_occurrence_on_that_local_day() {
    // 21:00 in New York is already the next day in UTC, so the local day must decide.
    let mut event = series(
        timed("2027-06-07T21:00", "2027-06-07T22:00", NEW_YORK),
        &["FREQ=WEEKLY"],
    );
    exclude(&mut event, &["20270614"]);
    let moved = override_of(
        &event,
        "20270621",
        timed("2027-06-22T08:00", "2027-06-22T09:00", NEW_YORK),
        "Moved",
    );
    let found = expand(
        &event,
        &[moved],
        window("2027-06-07", "2027-06-30"),
        &tz(NEW_YORK),
    )
    .unwrap();
    assert_eq!(
        local(&found, NEW_YORK),
        ["2027-06-07T21:00", "2027-06-22T08:00", "2027-06-28T21:00"]
    );
    assert_eq!(found[1].key, key("20270622T010000Z"));
}

#[test]
fn exclusions_on_an_all_day_series_match_however_they_are_typed() {
    let mut event = series(all_day("2027-06-01", "2027-06-02"), &["FREQ=DAILY;COUNT=5"]);
    exclude(
        &mut event,
        &["20270602", "20270603T000000Z", "20270604T000000"],
    );
    assert_eq!(all(&event), ["20270601", "20270605"]);
}

#[test]
fn extra_dates_join_the_series_once() {
    let mut event = weekly();
    // The second repeats an occurrence the rule already gives.
    add_dates(
        &mut event,
        &["20270609T180000Z", "20270614T130000Z", "20270617"],
    );
    let found = expand_in(&event, "2027-06-01", "2027-06-20", NEW_YORK);
    assert_eq!(
        local(&found, NEW_YORK),
        [
            "2027-06-07T09:00",
            "2027-06-09T14:00",
            "2027-06-14T09:00",
            "2027-06-17T09:00"
        ]
    );
}

#[test]
fn excluded_dates_beat_extra_dates_and_can_remove_the_start() {
    let mut event = series(all_day("2027-06-01", "2027-06-02"), &["FREQ=DAILY;COUNT=3"]);
    add_dates(&mut event, &["20270620", "20270621"]);
    exclude(&mut event, &["20270601", "20270620"]);
    assert_eq!(all(&event), ["20270602", "20270603", "20270621"]);
}

#[test]
fn a_series_of_extra_dates_needs_no_rule() {
    let mut event = series(all_day("2027-06-01", "2027-06-02"), &[]);
    add_dates(&mut event, &["20270704"]);
    assert_eq!(all(&event), ["20270601", "20270704"]);
}

#[test]
fn an_exclusion_rule_removes_what_it_matches() {
    let mut event = series(all_day("2027-06-01", "2027-06-02"), &["FREQ=DAILY;COUNT=8"]);
    event.recurrence.as_mut().unwrap().exclusion_rules = vec!["FREQ=WEEKLY;BYDAY=SA,SU".into()];
    assert_eq!(
        all(&event),
        [
            "20270601", "20270602", "20270603", "20270604", "20270607", "20270608"
        ]
    );
}

#[test]
fn several_rules_are_joined() {
    let event = series(
        all_day("2027-06-01", "2027-06-02"),
        &[
            "FREQ=MONTHLY;BYMONTHDAY=1;COUNT=3",
            "FREQ=MONTHLY;BYMONTHDAY=1,15;UNTIL=20270715",
        ],
    );
    assert_eq!(
        all(&event),
        ["20270601", "20270615", "20270701", "20270715", "20270801"]
    );
}

// ---- Rules ----

fn all_day_rule(start: &str, rule: &str) -> Vec<String> {
    let end = start
        .parse::<jiff::civil::Date>()
        .unwrap()
        .tomorrow()
        .unwrap();
    all(&series(all_day(start, &end.to_string()), &[rule]))
}

#[test]
fn rules_fall_on_the_dates_rfc_5545_gives() {
    for (start, rule, expected) in [
        (
            "2027-01-31",
            "FREQ=MONTHLY;COUNT=4",
            "20270131 20270331 20270531 20270731",
        ),
        (
            "2027-01-31",
            "FREQ=MONTHLY;BYMONTHDAY=31;COUNT=3",
            "20270131 20270331 20270531",
        ),
        (
            "2027-01-31",
            "FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=3",
            "20270131 20270228 20270331",
        ),
        (
            "2028-02-29",
            "FREQ=YEARLY;COUNT=3",
            "20280229 20320229 20360229",
        ),
        (
            "2027-01-19",
            "FREQ=MONTHLY;BYDAY=3TU;COUNT=3",
            "20270119 20270216 20270316",
        ),
        (
            "2027-01-29",
            "FREQ=MONTHLY;BYDAY=-1FR;COUNT=3",
            "20270129 20270226 20270326",
        ),
        (
            "2027-01-04",
            "FREQ=MONTHLY;BYDAY=-5MO,TH;BYSETPOS=1;COUNT=3",
            "20270104 20270107 20270204",
        ),
        (
            "2027-11-25",
            "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH;COUNT=2",
            "20271125 20281123",
        ),
        (
            "2027-05-17",
            "FREQ=YEARLY;BYWEEKNO=20;COUNT=2",
            "20270517 20280515",
        ),
        (
            "2027-06-01",
            "FREQ=DAILY;INTERVAL=10;COUNT=3",
            "20270601 20270611 20270621",
        ),
        // RFC 5545's own example of why WKST matters.
        (
            "1997-08-05",
            "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO",
            "",
        ),
        (
            "2027-08-03",
            "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO",
            "20270803 20270808 20270817 20270822",
        ),
        (
            "2027-08-03",
            "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU",
            "20270803 20270815 20270817 20270829",
        ),
        // The last workday of the month.
        (
            "2027-01-29",
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3",
            "20270129 20270226 20270331",
        ),
        // Plain and positioned weekdays mixed: every Thursday, and the second to last Saturday.
        (
            "2027-05-06",
            "FREQ=MONTHLY;BYDAY=TH,-2SA;COUNT=6",
            "20270506 20270513 20270520 20270522 20270527 20270603",
        ),
        // Friday the 13th.
        (
            "2027-08-13",
            "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13;COUNT=2",
            "20270813 20281013",
        ),
    ] {
        let expected: Vec<_> = expected.split_whitespace().collect();
        assert_eq!(all_day_rule(start, rule), expected, "{rule} from {start}");
    }
}

#[test]
fn a_set_position_counts_the_whole_first_week_not_just_what_follows_the_start() {
    // The week's first day is Monday, before the Wednesday start, so the first match after
    // the start is the following Monday.
    assert_eq!(
        all_day_rule(
            "2027-06-02",
            "FREQ=WEEKLY;BYDAY=MO,WE,FR;BYSETPOS=1;COUNT=3"
        ),
        ["20270602", "20270607", "20270614"]
    );
}

#[test]
fn a_start_the_rule_does_not_match_is_shown_and_counted() {
    assert_eq!(
        all_day_rule("2027-06-01", "FREQ=WEEKLY;BYDAY=FR;COUNT=3"),
        ["20270601", "20270604", "20270611"]
    );
}

#[test]
fn a_count_is_not_restarted_by_a_later_window() {
    let event = series(
        timed("2027-01-01T09:00", "2027-01-01T10:00", NEW_YORK),
        &["FREQ=DAILY;COUNT=100"],
    );
    let whole = expand_in(&event, "2027-01-01", "2028-01-01", NEW_YORK);
    assert_eq!(whole.len(), 100);
    let middle = expand_in(&event, "2027-02-01", "2027-02-11", NEW_YORK);
    assert_eq!(middle, whole[31..41]);
    let end = expand_in(&event, "2027-04-01", "2028-01-01", NEW_YORK);
    assert_eq!(end, whole[90..]);
}

#[test]
fn a_count_covers_several_times_a_day() {
    let event = series(
        timed("2027-01-01T09:00", "2027-01-01T10:00", NEW_YORK),
        &["FREQ=DAILY;BYHOUR=9,13,17;COUNT=31"],
    );
    let end = expand_in(&event, "2027-01-10", "2028-01-01", NEW_YORK);
    assert_eq!(
        local(&end, NEW_YORK),
        [
            "2027-01-10T09:00",
            "2027-01-10T13:00",
            "2027-01-10T17:00",
            "2027-01-11T09:00"
        ]
    );
}

#[test]
fn until_is_inclusive_for_every_type_of_start() {
    let count = |time: EventTime, until: &str| {
        let event = series(time, &[&format!("FREQ=DAILY;UNTIL={until}")]);
        expand_in(&event, "2027-03-01", "2027-04-01", NEW_YORK).len()
    };
    // Across the March 14 change: 09:00 on March 15 is 13:00 UTC, not 14:00.
    let zoned = timed("2027-03-12T09:00", "2027-03-12T10:00", NEW_YORK);
    assert_eq!(count(zoned.clone(), "20270315T130000Z"), 4);
    assert_eq!(count(zoned.clone(), "20270315T125959Z"), 3);
    let floats = floating("2027-03-12T09:00", "2027-03-12T10:00");
    assert_eq!(count(floats.clone(), "20270315T090000"), 4);
    assert_eq!(count(floats, "20270315T085959"), 3);
    let day = all_day("2027-03-12", "2027-03-13");
    assert_eq!(count(day.clone(), "20270315"), 4);

    // Mistyped values, which feeds contain.
    assert_eq!(count(zoned.clone(), "20270315"), 4);
    assert_eq!(count(zoned.clone(), "20270315T090000"), 4);
    assert_eq!(count(zoned, "20270315T085959"), 3);
    assert_eq!(count(day, "20270315T000000Z"), 4);
}

#[test]
fn an_until_before_the_start_leaves_only_the_start() {
    assert_eq!(
        all_day_rule("2027-06-01", "FREQ=DAILY;UNTIL=20270101"),
        ["20270601"]
    );
}

#[test]
fn a_rule_that_never_matches_leaves_only_the_start() {
    assert_eq!(
        all_day_rule("2027-06-01", "FREQ=MONTHLY;BYMONTH=2;BYMONTHDAY=30"),
        ["20270601"]
    );
}

#[test]
fn an_interval_of_any_size_is_counted_from_the_start() {
    let far = |rule: &str| {
        dates(
            &series(all_day("1800-01-31", "1800-02-01"), &[rule]),
            "1800-01-01",
            "2200-01-01",
        )
    };
    // 100,000 days, 10,000 weeks, and 2,724 months.
    assert_eq!(far("FREQ=DAILY;INTERVAL=100000"), ["18000131", "20731115"]);
    assert_eq!(
        far("FREQ=WEEKLY;INTERVAL=10000"),
        ["18000131", "19910927", "21830523"]
    );
    assert_eq!(far("FREQ=MONTHLY;INTERVAL=2724"), ["18000131", "20270131"]);
    // Intervals exceeding the maximum representable year and integer range.
    for freq in ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"] {
        for interval in ["70000000", "4294967295", "99999999999999999999"] {
            let rule = format!("FREQ={freq};INTERVAL={interval}");
            assert_eq!(far(&rule), ["18000131"], "{rule}");
        }
    }
}

#[test]
fn a_rule_with_centuries_between_its_dates_is_still_followed() {
    // 2100, 2200, and 2300 are not leap years.
    let rule = "FREQ=YEARLY;INTERVAL=100;BYMONTH=2;BYMONTHDAY=29;COUNT=3";
    let event = series(all_day("2000-02-29", "2000-03-01"), &[rule]);
    assert_eq!(
        dates(&event, "2000-01-01", "4000-01-01"),
        ["20000229", "24000229", "28000229"]
    );
}

// ---- Editor and index helpers ----

#[test]
fn occurrence_time_gives_the_clock_time_of_one_occurrence() {
    let event = weekly();
    let moved_to = timed("2027-06-15T11:00", "2027-06-15T12:00", NEW_YORK);
    let moved = [override_of(
        &event,
        "20270614T130000Z",
        moved_to.clone(),
        "Moved",
    )];
    let time = |k: &str| occurrence_time(&event, &moved, &key(k), &tz("Asia/Tokyo"));
    assert_eq!(
        time("20271108T140000Z").unwrap(),
        timed("2027-11-08T09:00", "2027-11-08T10:00", NEW_YORK)
    );
    assert_eq!(time("20270614T130000Z").unwrap(), moved_to);
    assert!(matches!(time("20270615T130000Z"), Err(Error::NotFound(_))));
}

#[test]
fn bounds_contain_every_occurrence_and_are_open_only_for_endless_series() {
    let device = tz(NEW_YORK);
    for (rule, endless) in [
        ("FREQ=DAILY", true),
        ("FREQ=DAILY;COUNT=40", false),
        ("FREQ=WEEKLY;UNTIL=20270801T000000Z", false),
        ("FREQ=HOURLY;COUNT=30", false),
    ] {
        let event = series(
            timed("2027-06-07T22:00", "2027-06-08T06:00", NEW_YORK),
            &[rule],
        );
        let early = override_of(
            &event,
            "20270609T020000Z",
            timed("2027-05-01T09:00", "2027-05-01T10:00", NEW_YORK),
            "Early",
        );
        let overrides = [early];
        let bounds = series_bounds(&event, &overrides, &device).unwrap();
        assert_eq!(bounds.end.is_none(), endless, "{rule}");
        let found = expand(
            &event,
            &overrides,
            window("2027-01-01", "2028-01-01"),
            &device,
        );
        for occurrence in found.unwrap() {
            assert!(occurrence.start >= bounds.start);
            assert!(bounds.end.is_none_or(|end| occurrence.end <= end));
        }
    }
}

#[test]
fn a_counted_series_with_no_dates_after_its_start_ends_there() {
    // 2027-07-01 is a Thursday.
    for rule in [
        "FREQ=DAILY;INTERVAL=7;BYDAY=FR;COUNT=2",
        "FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30;COUNT=2",
        "FREQ=MONTHLY;BYMONTH=2;BYMONTHDAY=30;COUNT=2",
        "FREQ=YEARLY;BYMONTH=1;BYYEARDAY=200;COUNT=2",
    ] {
        let event = series(all_day("2027-07-01", "2027-07-02"), &[rule]);
        let end = series_bounds(&event, &[], &tz("UTC")).unwrap().end;
        assert!(
            end.is_some_and(|end| end < at("2027-07-05T00:00:00Z")),
            "{rule}: {end:?}"
        );
    }
}

// ---- Hostile input ----

#[test]
fn unusable_rules_are_errors() {
    let long = format!("FREQ=DAILY;BYHOUR={}", "1,".repeat(100_000));
    for rule in [
        "",
        ";;;",
        "garbage",
        "FREQ=",
        "FREQ=FORTNIGHTLY",
        "INTERVAL=2",
        "FREQ=DAILY;INTERVAL=0",
        "FREQ=DAILY;INTERVAL=-1",
        "FREQ=DAILY;COUNT=0",
        "FREQ=DAILY;COUNT=ten",
        "FREQ=DAILY;FREQ=WEEKLY",
        "FREQ=DAILY;UNTIL=tomorrow",
        "FREQ=DAILY;UNTIL=20271399",
        "FREQ=DAILY;BYHOUR=24",
        "FREQ=DAILY;BYHOUR=",
        "FREQ=MONTHLY;BYMONTHDAY=0",
        "FREQ=MONTHLY;BYMONTHDAY=32",
        "FREQ=MONTHLY;BYDAY=99MO",
        "FREQ=MONTHLY;BYDAY=0MO",
        "FREQ=WEEKLY;BYDAY=\u{1F4A5}",
        "FREQ=WEEKLY;BYDAY=M",
        "FREQ=WEEKLY;BYMONTHDAY=3",
        "FREQ=DAILY;BYWEEKNO=3",
        "FREQ=DAILY\nRRULE:FREQ=SECONDLY",
        "FREQ=YEARLY;RSCALE=CHINESE",
        &long,
    ] {
        let event = series(
            timed("2027-06-07T09:00", "2027-06-07T10:00", NEW_YORK),
            &[rule],
        );
        let result = expand(&event, &[], window("2027-06-01", "2027-07-01"), &tz("UTC"));
        let shown: String = rule.chars().take(60).collect();
        assert!(
            matches!(result, Err(Error::InvalidRecurrence(_))),
            "{shown}: {result:?}"
        );
    }
}

#[test]
fn absurd_rules_finish_quickly_whatever_they_give() {
    let list = |to: u32| (0..to).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let every_second = format!(
        "FREQ=YEARLY;BYMONTHDAY=1,2,3,4,5,6,7;BYHOUR={};BYMINUTE={};BYSECOND={}",
        list(24),
        list(60),
        list(60)
    );
    let positions = format!("{every_second};BYSETPOS=1,-1,366,-366");
    let counted = format!("{every_second};COUNT=4000000000");
    let rules = [
        "FREQ=SECONDLY",
        "FREQ=SECONDLY;COUNT=4294967295",
        "FREQ=SECONDLY;COUNT=99999999999999999999;BYDAY=MO",
        "FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=SECONDLY;INTERVAL=4294967295",
        "FREQ=SECONDLY;INTERVAL=7;BYSECOND=59;BYMINUTE=59;BYHOUR=23;BYMONTHDAY=31",
        "FREQ=MINUTELY;BYSECOND=1,2,3;BYSETPOS=-1",
        "FREQ=MINUTELY;INTERVAL=1440;BYHOUR=3",
        "FREQ=HOURLY;INTERVAL=24;BYHOUR=3",
        "FREQ=DAILY;COUNT=4294967295",
        "FREQ=DAILY;INTERVAL=65535",
        "FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=WEEKLY;INTERVAL=65535;BYDAY=MO,SU",
        "FREQ=MONTHLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=MONTHLY;BYDAY=1MO;BYMONTHDAY=31",
        "FREQ=MONTHLY;INTERVAL=65535",
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30,31;BYDAY=MO",
        "FREQ=YEARLY;INTERVAL=65535",
        "FREQ=YEARLY;BYYEARDAY=366;BYMONTH=1",
        &every_second,
        &positions,
        &counted,
    ];
    let windows = [
        window("2027-06-01", "2027-09-01"),
        window("9999-01-01", "9999-12-01"),
        Window::new(jiff::Timestamp::MIN, jiff::Timestamp::MAX),
    ];
    let mut slowest = (Duration::ZERO, "");
    for start in ["0001-01-01", "2027-06-07", "9999-12-29"] {
        for rule in rules {
            let time = timed(
                &format!("{start}T09:00"),
                &format!("{start}T10:00"),
                NEW_YORK,
            );
            let event = series(time, &[rule]);
            for window in windows {
                let began = Instant::now();
                let _ = expand(&event, &[], window, &tz(NEW_YORK));
                let _ = series_bounds(&event, &[], &tz(NEW_YORK));
                let took = began.elapsed();
                if took > slowest.0 {
                    slowest = (took, rule);
                }
                assert!(took < Duration::from_secs(10), "{rule} took {took:?}");
            }
        }
    }
    println!(
        "slowest: {:?} for {}",
        slowest.0,
        &slowest.1[..slowest.1.len().min(60)]
    );
}

#[test]
fn events_at_the_edges_of_time_do_not_panic() {
    for (start, end) in [
        ("-009999-01-02T00:00", "-009999-01-02T01:00"),
        ("9999-12-30T00:00", "9999-12-30T01:00"),
        ("0001-01-01T00:00", "9999-12-29T00:00"),
        ("2027-06-07T09:00", "2027-06-01T09:00"),
    ] {
        for rule in [
            "FREQ=DAILY",
            "FREQ=WEEKLY;BYDAY=SU",
            "FREQ=MONTHLY",
            "FREQ=YEARLY",
            "FREQ=HOURLY",
        ] {
            let event = series(timed(start, end, "UTC"), &[rule]);
            for window in [
                window("2027-06-01", "2027-07-01"),
                Window::new(jiff::Timestamp::MIN, jiff::Timestamp::MAX),
            ] {
                let _ = expand(&event, &[], window, &tz("Pacific/Kiritimati"));
                let _ = expand(&event, &[], window, &tz("Pacific/Pago_Pago"));
            }
        }
    }
}

#[test]
fn an_unknown_zone_is_reported() {
    let event = series(
        timed("2027-06-07T09:00", "2027-06-07T10:00", "Mars/Base"),
        &["FREQ=DAILY"],
    );
    let result = expand(&event, &[], window("2027-06-01", "2027-07-01"), &tz("UTC"));
    assert_eq!(result, Err(Error::UnknownTimeZone("Mars/Base".into())));
}

/// Runs a hostile recurrence case and asserts it completes promptly. Each case is bounded by
/// the shared budget of 250,000 dates, times, and periods per query (a second or two at most
/// in debug builds), whereas unbounded expansion would inspect tens of millions.
fn promptly<T>(what: &str, run: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let result = run();
    let took = began.elapsed();
    println!("{what}: {took:?}");
    assert!(took < Duration::from_secs(5), "{what} took {took:?}");
    result
}

#[test]
fn dates_a_filter_rejects_count_against_the_budget_and_the_window() {
    // No month has a 53rd weekday, so every candidate day is inspected and rejected across all
    // 64 rules allowed on a series.
    let never = "FREQ=YEARLY;BYMONTH=1,2,3,4,5,6,7,8,9,10,11,12;\
                 BYDAY=53MO,53TU,53WE,53TH,53FR,53SA,53SU";
    let start = timed("0001-01-01T09:00", "0001-01-01T10:00", NEW_YORK);
    let window = window("2027-06-01", "2027-09-01");
    let device = tz(NEW_YORK);

    // Without COUNT, each rule stops at the end of the query window.
    let endless = series(start.clone(), &[never; 64]);
    let found = promptly("rejected dates, windowed", || {
        expand(&endless, &[], window, &device)
    });
    assert_eq!(found, Ok(Vec::new()));

    // With COUNT, each rule starts in year 1 and scans 400 years before proving no date matches
    // (4,800 months per rule; 64 rules exceed the shared budget).
    let counted = format!("{never};COUNT=5");
    let counted = series(start, &[counted.as_str(); 64]);
    let found = promptly("rejected dates, counted", || {
        expand(&counted, &[], window, &device)
    });
    assert!(matches!(found, Err(Error::InvalidRecurrence(_))));
}

#[test]
fn a_set_position_does_not_rebuild_its_set_at_every_step() {
    let sixty = (0..60).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let rule = format!("FREQ=HOURLY;BYMINUTE={sixty};BYSECOND={sixty};BYSETPOS=1");
    let event = series(
        timed("2027-01-01T00:00", "2027-01-01T00:01", "UTC"),
        &[&rule],
    );
    // 43,824 hours of 3,600 candidates each would be 158 million. The candidates are built
    // once, so this is one unit of work for each hour, plus one for each it picks.
    let found = promptly("set positions", || {
        expand(&event, &[], window("2027-01-01", "2032-01-01"), &tz("UTC"))
    });
    assert_eq!(found.unwrap().len(), 43_824);

    // With 64 such rules, 10 billion candidates, the third one runs out of the 250,000.
    let start = timed("2027-01-01T00:00", "2027-01-01T00:01", "UTC");
    let event = series(start, &[rule.as_str(); 64]);
    let found = promptly("set positions, 64 rules", || {
        expand(&event, &[], window("2027-01-01", "2032-01-01"), &tz("UTC"))
    });
    assert!(matches!(found, Err(Error::InvalidRecurrence(_))));
}

#[test]
fn many_overrides_share_one_pass_over_the_rules_and_are_capped() {
    // Each override names its occurrence by date alone, so its slot has to be looked up in
    // a rule that can only be counted from 1980.
    let first: jiff::civil::Date = "1980-01-01".parse().unwrap();
    let build = |rules: &[&str], overrides: usize| {
        let event = series(
            timed("1980-01-01T09:00", "1980-01-01T10:00", NEW_YORK),
            rules,
        );
        let rows: Vec<_> = (0..overrides)
            .map(|n| {
                let day = first.checked_add((n as i64 * 3).days()).unwrap();
                let name = day.strftime("%Y%m%d").to_string();
                let time = timed(&format!("{day}T15:00"), &format!("{day}T16:00"), NEW_YORK);
                override_of(&event, &name, time, "Changed")
            })
            .collect();
        (event, rows)
    };
    let year = window("2020-01-01", "2021-01-01");
    let device = tz(NEW_YORK);

    // At the cap of 5,000 overrides: one walk of 15,000 days instead of 5,000 of them.
    let (event, rows) = build(&["FREQ=DAILY;COUNT=20000"], 5_000);
    let found = promptly("5,000 overrides", || expand(&event, &rows, year, &device)).unwrap();
    assert_eq!(found.len(), 366);
    assert_eq!(found.iter().filter(|o| o.is_override).count(), 122);

    // Many rules share the budget: 64 walks of 15,000 days don't fit in 250,000.
    let (event, rows) = build(&["FREQ=DAILY;COUNT=20000"; 64], 5_000);
    let found = promptly("5,000 overrides, 64 rules", || {
        expand(&event, &rows, year, &device)
    });
    assert!(matches!(found, Err(Error::InvalidRecurrence(_))));

    let (event, rows) = build(&["FREQ=DAILY;COUNT=20000"], 5_001);
    let found = promptly("5,001 overrides", || expand(&event, &rows, year, &device));
    assert!(matches!(found, Err(Error::InvalidRecurrence(_))));
}

#[test]
fn many_excluded_dates_do_not_each_go_through_every_occurrence() {
    let mut event = series(
        timed("2027-06-01T00:00", "2027-06-01T00:01", "UTC"),
        &["FREQ=MINUTELY"],
    );
    // 20,000 exclusions over 40,000 occurrences would be 800 million comparisons.
    exclude(&mut event, &["20270610"; 20_000]);
    let found = promptly("excluded dates", || {
        expand(&event, &[], window("2027-06-01", "2027-06-29"), &tz("UTC"))
    });
    assert_eq!(found.unwrap().len(), 27 * 1440);
}

// ---- Speed ----

#[test]
fn a_twenty_year_old_daily_series_expands_a_month_quickly() {
    for rule in ["FREQ=DAILY", "FREQ=DAILY;COUNT=20000"] {
        let event = series(
            timed("2007-06-01T09:00", "2007-06-01T09:30", NEW_YORK),
            &[rule],
        );
        let month = window("2027-06-01", "2027-07-01");
        let device = tz(NEW_YORK);
        assert_eq!(expand(&event, &[], month, &device).unwrap().len(), 30);
        let began = Instant::now();
        for _ in 0..100 {
            expand(&event, &[], month, &device).unwrap();
        }
        let each = began.elapsed() / 100;
        println!("{rule}: {each:?} per month");
        assert!(each < Duration::from_millis(100), "{rule} took {each:?}");
    }
}

#[test]
fn every_day_of_a_year_is_found_whichever_month_asks() {
    let event = series(
        timed("2020-01-01T09:00", "2020-01-01T10:00", NEW_YORK),
        &["FREQ=DAILY"],
    );
    let mut day: jiff::civil::Date = "2027-01-01".parse().unwrap();
    let mut found: Vec<OccurrenceKey> = Vec::new();
    while day.year() == 2027 {
        let next = day.checked_add(1.month()).unwrap();
        let month = expand_in(&event, &day.to_string(), &next.to_string(), NEW_YORK);
        found.extend(month.into_iter().map(|o| o.key));
        day = next;
    }
    found.dedup();
    assert_eq!(found.len(), 365);
}
