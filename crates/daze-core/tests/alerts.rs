//! The alert rules engine: precedence, conditions, fire times and alert IDs.

use daze_core::alerts::{AlertContext, alert_id, fire_time, plan, resolve_specs, rule_matches};
use daze_core::model::*;
use jiff::Timestamp;
use jiff::civil::{Date, DateTime, date};
use jiff::tz::TimeZone;

const KEY: &[u8] = b"an id key for tests";
const NEW_YORK: &str = "America/New_York";

fn tz(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap()
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn before(minutes: u32) -> AlertSpec {
    AlertSpec::Before { minutes }
}

fn on_day(days_before: u32, minute_of_day: u16) -> AlertSpec {
    AlertSpec::OnDay {
        days_before,
        minute_of_day,
    }
}

/// An event with its one occurrence, as seen by a device in `device`.
fn single(time: EventTime, device: &TimeZone) -> (Event, Occurrence) {
    let event = Event::new("cal".into(), "Event", time.clone());
    let start = time.start_instant(device).unwrap();
    let (key, all_day) = match time {
        EventTime::AllDay { start, end } => {
            (OccurrenceKey::Date(start), Some(AllDaySpan { start, end }))
        }
        EventTime::Timed {
            start: civil,
            start_zone: Zone::Floating,
            ..
        } => (OccurrenceKey::Floating(civil), None),
        EventTime::Timed { .. } => (OccurrenceKey::Instant(start), None),
    };
    let occurrence = Occurrence {
        event_id: event.id.clone(),
        series_id: None,
        key,
        start,
        end: event.time.end_instant(device).unwrap(),
        all_day,
        is_override: false,
    };
    (event, occurrence)
}

fn timed(start: DateTime, minutes: i64, zone: &str, device: &TimeZone) -> (Event, Occurrence) {
    let zone = Zone::named(zone);
    single(
        EventTime::Timed {
            start,
            start_zone: zone.clone(),
            end: start + jiff::SignedDuration::from_mins(minutes),
            end_zone: zone,
        },
        device,
    )
}

fn all_day(start: Date, end: Date, device: &TimeZone) -> (Event, Occurrence) {
    single(EventTime::AllDay { start, end }, device)
}

/// A one-hour meeting at 09:00 UTC on a day with nothing special about it.
fn meeting() -> (Event, Occurrence) {
    timed(date(2027, 6, 2).at(9, 0, 0, 0), 60, "UTC", &TimeZone::UTC)
}

fn holiday() -> (Event, Occurrence) {
    all_day(date(2027, 6, 2), date(2027, 6, 3), &TimeZone::UTC)
}

fn calendar(default_alerts: Option<AlertDefaults>) -> Calendar {
    Calendar {
        id: "cal".into(),
        source: SourceKind::Local,
        account_id: None,
        remote_id: None,
        name: "Calendar".into(),
        color: "#336699".into(),
        visible: true,
        sort_order: 0,
        default_alerts,
        muted: false,
        link: None,
        google: None,
        capabilities: Capabilities::for_source(SourceKind::Local),
    }
}

fn defaults(timed: &[AlertSpec], all_day: &[AlertSpec]) -> AlertDefaults {
    AlertDefaults {
        timed: timed.to_vec(),
        all_day: all_day.to_vec(),
    }
}

fn rule(id: &str, priority: i64, action: RuleAction, alerts: &[AlertSpec]) -> AlertRule {
    AlertRule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        priority,
        calendars: None,
        conditions: Vec::new(),
        action,
        alerts: alerts.to_vec(),
    }
}

fn rule_when(condition: Condition) -> AlertRule {
    AlertRule {
        conditions: vec![condition],
        ..rule("rule", 0, RuleAction::Add, &[before(1)])
    }
}

/// Resolves with an app default of 30 minutes, or 08:00 on the day for all-day events.
fn resolve(
    (event, occurrence): &(Event, Occurrence),
    calendar: &Calendar,
    rules: &[AlertRule],
) -> Vec<AlertSpec> {
    let ctx = AlertContext {
        calendar,
        rules,
        app_defaults: &defaults(&[before(30)], &[on_day(0, 480)]),
        device_zone: &TimeZone::UTC,
        id_key: KEY,
    };
    resolve_specs(event, occurrence, &ctx)
}

fn holds_in(condition: Condition, (event, occurrence): &(Event, Occurrence), zone: &str) -> bool {
    rule_matches(&rule_when(condition), event, occurrence, &tz(zone))
}

fn holds(condition: Condition, subject: &(Event, Occurrence)) -> bool {
    holds_in(condition, subject, "UTC")
}

fn attendee(is_self: bool, rsvp: RsvpStatus) -> Attendee {
    Attendee {
        person: Person {
            name: None,
            email: None,
        },
        rsvp,
        is_self,
        is_organizer: false,
        is_optional: false,
        is_resource: false,
        comment: None,
    }
}

// Precedence

#[test]
fn the_example_in_the_spec_holds() {
    let day_before = on_day(1, 540);
    let meetings = calendar(Some(defaults(&[before(10), before(5)], &[day_before])));
    let personal = calendar(Some(defaults(&[before(60)], &[day_before])));
    let rules = [AlertRule {
        conditions: vec![Condition::HasLocation(true)],
        ..rule("location", 0, RuleAction::Add, &[before(120)])
    }];

    let plain = meeting();
    let mut located = meeting();
    located.0.location = Some("Room 4".into());

    assert_eq!(resolve(&plain, &meetings, &rules), [before(10), before(5)]);
    assert_eq!(resolve(&plain, &personal, &rules), [before(60)]);
    assert_eq!(
        resolve(&located, &meetings, &rules),
        [before(10), before(5), before(120)]
    );
    assert_eq!(
        resolve(&located, &personal, &rules),
        [before(60), before(120)]
    );
    assert_eq!(resolve(&holiday(), &meetings, &rules), [day_before]);
    assert_eq!(resolve(&holiday(), &personal, &rules), [day_before]);
    // "Any event with a location" includes all-day ones.
    let mut trip = holiday();
    trip.0.location = Some("Lisbon".into());
    assert_eq!(resolve(&trip, &personal, &rules), [day_before, before(120)]);
}

#[test]
fn the_app_default_applies_when_the_calendar_has_none() {
    let calendar = calendar(None);
    assert_eq!(resolve(&meeting(), &calendar, &[]), [before(30)]);
    assert_eq!(resolve(&holiday(), &calendar, &[]), [on_day(0, 480)]);
}

#[test]
fn the_calendar_default_beats_the_app_default() {
    let calendar = calendar(Some(defaults(&[before(10)], &[on_day(1, 540)])));
    assert_eq!(resolve(&meeting(), &calendar, &[]), [before(10)]);
    assert_eq!(resolve(&holiday(), &calendar, &[]), [on_day(1, 540)]);
}

#[test]
fn an_empty_calendar_default_means_no_alerts_but_rules_still_add() {
    // Only the timed half is empty, to show that the two halves are independent.
    let calendar = calendar(Some(defaults(&[], &[on_day(1, 540)])));
    assert!(resolve(&meeting(), &calendar, &[]).is_empty());
    assert_eq!(resolve(&holiday(), &calendar, &[]), [on_day(1, 540)]);
    let add = rule("add", 0, RuleAction::Add, &[before(120)]);
    assert_eq!(resolve(&meeting(), &calendar, &[add]), [before(120)]);
}

#[test]
fn a_replace_rule_beats_the_calendar_default() {
    let calendar = calendar(Some(defaults(&[before(10)], &[])));
    let replace = rule("r", 0, RuleAction::Replace, &[before(45)]);
    assert_eq!(resolve(&meeting(), &calendar, &[replace]), [before(45)]);
    let silence = rule("r", 0, RuleAction::Replace, &[]);
    assert!(resolve(&meeting(), &calendar, &[silence]).is_empty());
}

#[test]
fn the_highest_priority_replace_rule_wins() {
    let low = rule("a", 1, RuleAction::Replace, &[before(1)]);
    let high = rule("b", 2, RuleAction::Replace, &[before(2)]);
    let calendar = calendar(None);
    for rules in [[low.clone(), high.clone()], [high, low]] {
        assert_eq!(resolve(&meeting(), &calendar, &rules), [before(2)]);
    }
}

#[test]
fn replace_rules_of_equal_priority_are_decided_by_id() {
    let a = rule("a", 1, RuleAction::Replace, &[before(1)]);
    let b = rule("b", 1, RuleAction::Replace, &[before(2)]);
    let calendar = calendar(None);
    for rules in [[a.clone(), b.clone()], [b, a]] {
        assert_eq!(resolve(&meeting(), &calendar, &rules), [before(1)]);
    }
}

#[test]
fn add_rules_apply_from_above_and_below_the_winning_replace_rule() {
    let rules = [
        rule("below", 1, RuleAction::Add, &[before(1)]),
        rule("replace", 2, RuleAction::Replace, &[before(2)]),
        rule("above", 3, RuleAction::Add, &[before(3)]),
    ];
    assert_eq!(
        resolve(&meeting(), &calendar(None), &rules),
        [before(2), before(3), before(1)]
    );
}

#[test]
fn a_replace_rule_that_does_not_match_leaves_the_default() {
    let replace = AlertRule {
        conditions: vec![Condition::AllDay(true)],
        ..rule("r", 9, RuleAction::Replace, &[before(1)])
    };
    assert_eq!(
        resolve(&meeting(), &calendar(None), &[replace]),
        [before(30)]
    );
}

#[test]
fn custom_alerts_ignore_rules_and_defaults() {
    let calendar = calendar(Some(defaults(&[before(10)], &[])));
    let rules = [
        rule("replace", 1, RuleAction::Replace, &[before(1)]),
        rule("add", 2, RuleAction::Add, &[before(2)]),
    ];
    let mut subject = meeting();
    subject.0.alerts = EventAlerts::Custom(vec![before(7)]);
    assert_eq!(resolve(&subject, &calendar, &rules), [before(7)]);
    subject.0.alerts = EventAlerts::Custom(vec![]);
    assert!(resolve(&subject, &calendar, &rules).is_empty());
}

#[test]
fn a_disabled_rule_does_nothing() {
    let disabled = AlertRule {
        enabled: false,
        ..rule("r", 0, RuleAction::Replace, &[before(1)])
    };
    assert_eq!(
        resolve(&meeting(), &calendar(None), &[disabled]),
        [before(30)]
    );
}

#[test]
fn a_rule_covers_only_the_calendars_in_its_scope() {
    let scoped = |calendars: &[&str]| AlertRule {
        calendars: Some(calendars.iter().map(|id| CalendarId::from(*id)).collect()),
        ..rule("r", 0, RuleAction::Replace, &[before(1)])
    };
    let calendar = calendar(None);
    let resolve = |rule| resolve(&meeting(), &calendar, &[rule]);
    assert_eq!(resolve(scoped(&["other", "cal"])), [before(1)]);
    assert_eq!(resolve(scoped(&["other"])), [before(30)]);
    assert_eq!(resolve(scoped(&[])), [before(30)]);
}

#[test]
fn an_alert_from_two_places_appears_once() {
    let add = rule("add", 0, RuleAction::Add, &[before(30), before(5)]);
    assert_eq!(
        resolve(&meeting(), &calendar(None), &[add]),
        [before(30), before(5)]
    );
    let mut subject = meeting();
    subject.0.alerts = EventAlerts::Custom(vec![before(7), before(3), before(7)]);
    assert_eq!(
        resolve(&subject, &calendar(None), &[]),
        [before(7), before(3)]
    );
}

#[test]
fn an_override_is_judged_by_its_own_content() {
    let (series, series_occurrence) = meeting();
    let mut moved = series.clone();
    moved.id = "override".into();
    moved.location = Some("Paris".into());
    moved.override_of = Some(OverrideOf {
        series_id: series.id.clone(),
        key: series_occurrence.key.clone(),
    });
    let moved_occurrence = Occurrence {
        event_id: moved.id.clone(),
        series_id: Some(series.id.clone()),
        start: at("2027-06-02T15:00:00Z"),
        end: at("2027-06-02T16:00:00Z"),
        is_override: true,
        ..series_occurrence.clone()
    };
    let rules = [AlertRule {
        conditions: vec![Condition::HasLocation(true)],
        ..rule("location", 0, RuleAction::Add, &[before(120)])
    }];
    let calendar = calendar(None);
    let ctx = AlertContext {
        calendar: &calendar,
        rules: &rules,
        app_defaults: &defaults(&[before(30)], &[]),
        device_zone: &TimeZone::UTC,
        id_key: KEY,
    };

    let from_series = plan(&series, &series_occurrence, &ctx).unwrap();
    assert_eq!(from_series.len(), 1);
    let from_override = plan(&moved, &moved_occurrence, &ctx).unwrap();
    assert_eq!(from_override.len(), 2);
    assert_eq!(from_override[0].spec, before(120));
    assert_eq!(from_override[0].fire_at, at("2027-06-02T13:00:00Z"));
    assert_eq!(from_override[0].event_id, moved.id);
    // Moving an occurrence keeps the IDs of its alerts, so an upload replaces the old ones.
    assert_eq!(from_override[1].id, from_series[0].id);
}

// Conditions

#[test]
fn a_rule_needs_every_condition_and_an_empty_list_always_matches() {
    let (event, occurrence) = meeting();
    let matches = |conditions: Vec<Condition>| {
        let rule = AlertRule {
            conditions,
            ..rule("r", 0, RuleAction::Add, &[])
        };
        rule_matches(&rule, &event, &occurrence, &TimeZone::UTC)
    };
    let title = |text: &str| Condition::TitleContains(text.into());
    assert!(matches(vec![]));
    assert!(matches(vec![Condition::AllDay(false), title("event")]));
    assert!(!matches(vec![Condition::AllDay(false), title("other")]));
}

#[test]
fn all_day_condition() {
    assert!(holds(Condition::AllDay(true), &holiday()));
    assert!(!holds(Condition::AllDay(false), &holiday()));
    assert!(holds(Condition::AllDay(false), &meeting()));
    assert!(!holds(Condition::AllDay(true), &meeting()));
}

#[test]
fn guests_condition_does_not_count_the_user() {
    let mut subject = meeting();
    subject.0.attendees = vec![attendee(true, RsvpStatus::Accepted)];
    assert!(holds(Condition::HasGuests(false), &subject));
    assert!(!holds(Condition::HasGuests(true), &subject));
    subject
        .0
        .attendees
        .push(attendee(false, RsvpStatus::NeedsAction));
    assert!(holds(Condition::HasGuests(true), &subject));
    assert!(!holds(Condition::HasGuests(false), &subject));
}

#[test]
fn location_condition_treats_blank_as_none() {
    let mut subject = meeting();
    for blank in [None, Some(""), Some(" \n\t")] {
        subject.0.location = blank.map(String::from);
        assert!(holds(Condition::HasLocation(false), &subject));
        assert!(!holds(Condition::HasLocation(true), &subject));
    }
    subject.0.location = Some("Room 4".into());
    assert!(holds(Condition::HasLocation(true), &subject));
    assert!(!holds(Condition::HasLocation(false), &subject));
}

#[test]
fn video_link_condition_looks_at_the_conference() {
    let mut subject = meeting();
    subject.0.url = Some("https://example.com".into());
    assert!(holds(Condition::HasVideoLink(false), &subject));
    assert!(!holds(Condition::HasVideoLink(true), &subject));
    subject.0.conference = Some(Conference {
        url: "https://meet.example.com/abc".into(),
        label: None,
    });
    assert!(holds(Condition::HasVideoLink(true), &subject));
    assert!(!holds(Condition::HasVideoLink(false), &subject));
}

#[test]
fn rsvp_condition_uses_only_the_users_own_reply() {
    use RsvpStatus::*;
    let mut subject = meeting();
    let all = vec![NeedsAction, Accepted, Tentative, Declined];
    assert!(!holds(Condition::Rsvp(all.clone()), &subject));
    subject.0.attendees = vec![attendee(false, Accepted)];
    assert!(!holds(Condition::Rsvp(all), &subject));
    subject.0.attendees.push(attendee(true, Tentative));
    assert!(holds(Condition::Rsvp(vec![Accepted, Tentative]), &subject));
    assert!(!holds(Condition::Rsvp(vec![Accepted]), &subject));
    assert!(!holds(Condition::Rsvp(vec![]), &subject));
}

#[test]
fn event_type_condition() {
    let mut subject = meeting();
    subject.0.event_type = EventType::FocusTime;
    let one_of = |types: &[EventType]| Condition::EventType(types.to_vec());
    assert!(holds(
        one_of(&[EventType::Birthday, EventType::FocusTime]),
        &subject
    ));
    assert!(!holds(one_of(&[EventType::Default]), &subject));
    assert!(!holds(one_of(&[]), &subject));
}

#[test]
fn title_condition_ignores_case_in_any_script() {
    let mut subject = meeting();
    let mut title_contains = |title: &str, text: &str| {
        subject.0.title = title.into();
        holds(Condition::TitleContains(text.into()), &subject)
    };
    assert!(title_contains("Weekly Standup", "STANDUP"));
    assert!(!title_contains("Weekly Standup", "retro"));
    assert!(title_contains("CAFÉ mit Zoë", "café MIT ZOË"));
    assert!(title_contains("Обед с Анной", "ОБЕД"));
    assert!(title_contains("Straße", "STRASSE"));
    // A sigma at the end of a word has its own lowercase form.
    assert!(title_contains("ΟΔΟΣ", "οδοσ"));
    assert!(title_contains("οδός", "ΟΔΌΣ"));
    assert!(!title_contains("cafe", "café"));
}

#[test]
fn a_blank_title_condition_never_matches() {
    for blank in ["", "  "] {
        let condition = Condition::TitleContains(blank.into());
        assert!(!holds(condition, &meeting()));
    }
}

#[test]
fn duration_condition_includes_its_limit() {
    let subject = meeting();
    let duration = |comparison, minutes| Condition::Duration {
        comparison,
        minutes,
    };
    assert!(holds(duration(Comparison::AtLeast, 60), &subject));
    assert!(!holds(duration(Comparison::AtLeast, 61), &subject));
    assert!(holds(duration(Comparison::AtMost, 60), &subject));
    assert!(!holds(duration(Comparison::AtMost, 59), &subject));

    let mut longer = meeting();
    longer.1.end = at("2027-06-02T10:00:30Z");
    assert!(!holds(duration(Comparison::AtMost, 60), &longer));
}

#[test]
fn duration_of_a_timed_event_is_elapsed_time_across_a_daylight_saving_change() {
    // 01:00 to 04:00 on the clock, but only two hours pass.
    let subject = timed(
        date(2027, 3, 14).at(1, 0, 0, 0),
        180,
        NEW_YORK,
        &tz(NEW_YORK),
    );
    let at_least = |minutes| Condition::Duration {
        comparison: Comparison::AtLeast,
        minutes,
    };
    assert!(holds(at_least(120), &subject));
    assert!(!holds(at_least(121), &subject));
}

#[test]
fn duration_of_an_all_day_event_counts_whole_days() {
    // These dates are 23 and 25 hours long in New York.
    for (start, end) in [
        (date(2027, 3, 14), date(2027, 3, 15)),
        (date(2027, 11, 7), date(2027, 11, 8)),
    ] {
        let subject = all_day(start, end, &tz(NEW_YORK));
        for comparison in [Comparison::AtLeast, Comparison::AtMost] {
            assert!(holds(
                Condition::Duration {
                    comparison,
                    minutes: 1440
                },
                &subject
            ));
        }
    }
}

fn time_of_day(from_minute: u16, to_minute: u16) -> Condition {
    Condition::TimeOfDay {
        from_minute,
        to_minute,
    }
}

fn starting_at(hour: i8, minute: i8, second: i8) -> (Event, Occurrence) {
    let start = date(2027, 6, 2).at(hour, minute, second, 0);
    timed(start, 30, "UTC", &TimeZone::UTC)
}

#[test]
fn time_of_day_includes_its_start_and_excludes_its_end() {
    let morning = || time_of_day(9 * 60, 12 * 60);
    assert!(!holds(morning(), &starting_at(8, 59, 59)));
    assert!(holds(morning(), &starting_at(9, 0, 0)));
    assert!(holds(morning(), &starting_at(11, 59, 59)));
    assert!(!holds(morning(), &starting_at(12, 0, 0)));
}

#[test]
fn time_of_day_wraps_past_midnight() {
    let night = || time_of_day(22 * 60, 6 * 60);
    assert!(!holds(night(), &starting_at(21, 59, 0)));
    assert!(holds(night(), &starting_at(22, 0, 0)));
    assert!(holds(night(), &starting_at(0, 0, 0)));
    assert!(holds(night(), &starting_at(5, 59, 0)));
    assert!(!holds(night(), &starting_at(6, 0, 0)));
}

#[test]
fn time_of_day_can_run_to_midnight_and_equal_ends_are_empty() {
    for evening in [time_of_day(18 * 60, 0), time_of_day(18 * 60, 1440)] {
        assert!(holds(evening.clone(), &starting_at(23, 59, 0)));
        assert!(!holds(evening, &starting_at(0, 0, 0)));
    }
    assert!(!holds(time_of_day(540, 540), &starting_at(9, 0, 0)));
}

#[test]
fn time_of_day_reads_the_devices_clock() {
    // 09:00 UTC is 18:00 in Tokyo.
    let evening = || time_of_day(18 * 60, 19 * 60);
    assert!(holds_in(evening(), &meeting(), "Asia/Tokyo"));
    assert!(!holds_in(evening(), &meeting(), "UTC"));
}

#[test]
fn time_of_day_never_matches_an_all_day_event() {
    assert!(!holds(time_of_day(0, 1440), &holiday()));
}

// Fire times

fn fires((event, occurrence): &(Event, Occurrence), spec: AlertSpec, device: &str) -> String {
    fire_time(spec, event, occurrence, &tz(device))
        .unwrap()
        .to_string()
}

#[test]
fn minutes_before_a_timed_event_are_elapsed_minutes_across_a_daylight_saving_change() {
    let device = tz(NEW_YORK);
    // 09:00 EDT, hours after clocks went forward: a day earlier is 08:00 EST.
    let spring = timed(date(2027, 3, 14).at(9, 0, 0, 0), 60, NEW_YORK, &device);
    assert_eq!(fires(&spring, before(0), NEW_YORK), "2027-03-14T13:00:00Z");
    assert_eq!(
        fires(&spring, before(1440), NEW_YORK),
        "2027-03-13T13:00:00Z"
    );
    // 09:00 EST after clocks went back.
    let fall = timed(date(2027, 11, 7).at(9, 0, 0, 0), 60, NEW_YORK, &device);
    assert_eq!(fires(&fall, before(1440), NEW_YORK), "2027-11-06T14:00:00Z");
}

#[test]
fn minutes_before_an_all_day_event_count_from_local_midnight() {
    let subject = all_day(date(2027, 3, 15), date(2027, 3, 16), &tz(NEW_YORK));
    assert_eq!(fires(&subject, before(0), NEW_YORK), "2027-03-15T04:00:00Z");
    // The day before is 23 hours long, so 24 hours earlier is 23:00 on the 13th.
    assert_eq!(
        fires(&subject, before(1440), NEW_YORK),
        "2027-03-14T04:00:00Z"
    );
}

#[test]
fn a_time_the_day_before_keeps_its_wall_clock_across_a_daylight_saving_change() {
    let device = tz(NEW_YORK);
    let nine = on_day(1, 540);
    // The 13th is still EST (09:00 is 14:00 UTC), the 14th is EDT.
    let timed_event = timed(date(2027, 3, 14).at(9, 0, 0, 0), 60, NEW_YORK, &device);
    assert_eq!(fires(&timed_event, nine, NEW_YORK), "2027-03-13T14:00:00Z");
    let all_day_event = all_day(date(2027, 3, 14), date(2027, 3, 15), &device);
    assert_eq!(
        fires(&all_day_event, nine, NEW_YORK),
        "2027-03-13T14:00:00Z"
    );
    // The 6th of November is EDT, the 7th is EST.
    let fall = all_day(date(2027, 11, 7), date(2027, 11, 8), &device);
    assert_eq!(fires(&fall, nine, NEW_YORK), "2027-11-06T13:00:00Z");
}

#[test]
fn a_skipped_alert_time_shifts_later_and_a_repeated_one_is_the_first() {
    let device = tz(NEW_YORK);
    let gap = date(2027, 3, 14);
    let fold = date(2027, 11, 7);
    for subject in [
        timed(gap.at(12, 0, 0, 0), 60, NEW_YORK, &device),
        all_day(gap, date(2027, 3, 15), &device),
    ] {
        assert_eq!(
            fires(&subject, on_day(0, 150), NEW_YORK),
            "2027-03-14T07:30:00Z"
        );
    }
    for subject in [
        timed(fold.at(12, 0, 0, 0), 60, NEW_YORK, &device),
        all_day(fold, date(2027, 11, 8), &device),
    ] {
        assert_eq!(
            fires(&subject, on_day(0, 90), NEW_YORK),
            "2027-11-07T05:30:00Z"
        );
    }
}

#[test]
fn a_time_of_day_alert_uses_the_events_own_date_and_zone_for_a_timed_event() {
    // 20:00 on June 1 in New York is already June 2 in Tokyo, where the device is.
    let subject = timed(
        date(2027, 6, 1).at(20, 0, 0, 0),
        60,
        NEW_YORK,
        &tz("Asia/Tokyo"),
    );
    assert_eq!(
        fires(&subject, on_day(0, 540), "Asia/Tokyo"),
        "2027-06-01T13:00:00Z"
    );
}

#[test]
fn a_time_of_day_alert_uses_the_devices_zone_for_floating_and_all_day_events() {
    let start = date(2027, 6, 2).at(15, 0, 0, 0);
    let time = EventTime::Timed {
        start,
        start_zone: Zone::Floating,
        end: date(2027, 6, 2).at(16, 0, 0, 0),
        end_zone: Zone::Floating,
    };
    for (device, expected) in [
        ("Asia/Tokyo", "2027-06-01T00:00:00Z"),
        (NEW_YORK, "2027-06-01T13:00:00Z"),
    ] {
        let floating = single(time.clone(), &tz(device));
        assert_eq!(fires(&floating, on_day(1, 540), device), expected);
        let whole_day = all_day(date(2027, 6, 2), date(2027, 6, 3), &tz(device));
        assert_eq!(fires(&whole_day, on_day(1, 540), device), expected);
    }
}

#[test]
fn an_impossible_alert_is_an_error() {
    let (mut event, occurrence) = meeting();
    for spec in [on_day(0, 1440), on_day(u32::MAX, 0)] {
        let result = fire_time(spec, &event, &occurrence, &TimeZone::UTC);
        assert!(
            matches!(result, Err(daze_core::Error::InvalidTime(_))),
            "{spec:?}"
        );
    }
    event.time = EventTime::Timed {
        start: date(2027, 6, 2).at(9, 0, 0, 0),
        start_zone: Zone::named("Nowhere/Special"),
        end: date(2027, 6, 2).at(10, 0, 0, 0),
        end_zone: Zone::utc(),
    };
    let result = fire_time(on_day(0, 0), &event, &occurrence, &TimeZone::UTC);
    assert_eq!(
        result,
        Err(daze_core::Error::UnknownTimeZone("Nowhere/Special".into()))
    );
}

// Planning

fn plan_custom(
    subject: &(Event, Occurrence),
    specs: &[AlertSpec],
    device: &TimeZone,
) -> Vec<PlannedAlert> {
    let mut event = subject.0.clone();
    event.alerts = EventAlerts::Custom(specs.to_vec());
    let ctx = AlertContext {
        calendar: &calendar(None),
        rules: &[],
        app_defaults: &AlertDefaults::default(),
        device_zone: device,
        id_key: KEY,
    };
    plan(&event, &subject.1, &ctx).unwrap()
}

#[test]
fn a_plan_is_sorted_by_fire_time_and_complete() {
    let subject = meeting();
    let specs = [before(5), on_day(1, 540), before(60)];
    let planned = plan_custom(&subject, &specs, &TimeZone::UTC);
    let order: Vec<AlertSpec> = planned.iter().map(|alert| alert.spec).collect();
    assert_eq!(order, [on_day(1, 540), before(60), before(5)]);

    let (event, occurrence) = &subject;
    assert_eq!(
        planned[2],
        PlannedAlert {
            id: alert_id(KEY, &event.uid, &occurrence.key, before(5)),
            event_id: event.id.clone(),
            key: occurrence.key.clone(),
            spec: before(5),
            fire_at: at("2027-06-02T08:55:00Z"),
            occurrence_start: occurrence.start,
            occurrence_end: occurrence.end,
        }
    );
}

#[test]
fn a_plan_keeps_alerts_during_the_event_and_drops_those_from_its_end_on() {
    // The meeting runs from 09:00 to 10:00.
    let specs = [on_day(0, 599), on_day(0, 600), on_day(0, 601), before(0)];
    let kept: Vec<AlertSpec> = plan_custom(&meeting(), &specs, &TimeZone::UTC)
        .iter()
        .map(|alert| alert.spec)
        .collect();
    assert_eq!(kept, [before(0), on_day(0, 599)]);
}

#[test]
fn an_event_with_no_length_keeps_its_at_start_alert_and_drops_later_ones() {
    let start = date(2027, 6, 2).at(9, 0, 0, 0);
    let subject = timed(start, 0, "UTC", &TimeZone::UTC);
    let specs = [before(0), before(1), on_day(0, 541)];
    let kept: Vec<AlertSpec> = plan_custom(&subject, &specs, &TimeZone::UTC)
        .iter()
        .map(|alert| alert.spec)
        .collect();
    assert_eq!(kept, [before(1), before(0)]);
}

// IDs

#[test]
fn two_devices_give_the_same_alert_the_same_id() {
    let time = EventTime::AllDay {
        start: date(2027, 6, 2),
        end: date(2027, 6, 3),
    };
    let ids: Vec<Vec<String>> = [("Asia/Tokyo", "cal"), (NEW_YORK, "another")]
        .into_iter()
        .map(|(zone, calendar_id)| {
            let device = tz(zone);
            // `single` generates a new row ID each time.
            let (mut event, occurrence) = single(time.clone(), &device);
            event.uid = "shared@example.com".into();
            event.calendar_id = calendar_id.into();
            plan_custom(&(event, occurrence), &[on_day(1, 540), before(15)], &device)
                .into_iter()
                .map(|alert| alert.id)
                .collect()
        })
        .collect();
    assert_eq!(ids[0].len(), 2);
    assert_eq!(ids[0], ids[1]);
}

#[test]
fn every_input_changes_the_id() {
    let key = |text: &str| text.parse::<OccurrenceKey>().unwrap();
    let ids = [
        alert_id(KEY, "uid", &key("20270602"), before(10)),
        alert_id(b"other key", "uid", &key("20270602"), before(10)),
        alert_id(KEY, "uid2", &key("20270602"), before(10)),
        alert_id(KEY, "uid", &key("20270603"), before(10)),
        alert_id(KEY, "uid", &key("20270602T000000"), before(10)),
        alert_id(KEY, "uid", &key("20270602T000000Z"), before(10)),
        alert_id(KEY, "uid", &key("20270602"), before(11)),
        alert_id(KEY, "uid", &key("20270602"), on_day(0, 10)),
        alert_id(KEY, "uid", &key("20270602"), on_day(10, 0)),
    ];
    let distinct: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(distinct.len(), ids.len());
}

/// The expected values were computed separately, with Python's `hmac` module. If this fails,
/// the encoding changed and devices on different versions would send every alert twice: fix
/// the code, not the test.
#[test]
fn the_id_encoding_never_changes() {
    let id_key: Vec<u8> = (0..32).collect();
    for (key, spec, expected) in [
        (
            "20270314T130000Z",
            before(10),
            "dae836d5a9638164992ca4d27c620c15",
        ),
        (
            "20270314",
            on_day(1, 540),
            "11f4f0b7e0aff4d7d20857df821b987f",
        ),
        (
            "20270314T090000",
            before(10),
            "99f0e2f0c5fb8d993b6ac6776e180e44",
        ),
    ] {
        let key = key.parse().unwrap();
        assert_eq!(
            alert_id(&id_key, "standup@example.com", &key, spec),
            expected
        );
    }
}
