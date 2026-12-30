//! Integration tests for `Engine::search_events`.

mod engine_support;

use daze_core::engine::{CalendarPatch, OccurrenceItem, Repeat};
use daze_core::model::*;
use daze_core::recur::EditScope::*;
use engine_support::system::*;
use engine_support::*;
use jiff::Timestamp;

const NOW: &str = "2027-03-10T12:00";

fn search_at(bench: &Bench, query: &str, now: &str) -> Vec<OccurrenceItem> {
    bench.engine.search_events(query, ny(now), 50).unwrap()
}

fn listed(found: &[OccurrenceItem]) -> Vec<String> {
    found
        .iter()
        .map(|o| format!("{} {}", local(o.start, NEW_YORK), o.title))
        .collect()
}

fn search(bench: &Bench, query: &str) -> Vec<String> {
    listed(&search_at(bench, query, NOW))
}

/// Timed 09:00–10:00 event on `day`.
fn morning(day: &str) -> EventTime {
    timed(&format!("{day}T09:00"), &format!("{day}T10:00"))
}

fn rename(bench: &Bench, start: &str, title: &str) {
    let o = bench.find(start);
    let mut draft = bench.engine.draft_for_editing(&o.event_id, &o.key).unwrap();
    draft.title = title.to_string();
    bench.engine.save_event(&draft, ThisEvent).unwrap();
}

fn attendee(name: &str, email: &str) -> Attendee {
    Attendee {
        person: Person {
            name: Some(name.to_string()),
            email: Some(email.to_string()),
        },
        rsvp: RsvpStatus::Accepted,
        is_self: false,
        is_organizer: false,
        is_optional: false,
        is_resource: false,
        comment: None,
    }
}

#[test]
fn every_word_has_to_be_somewhere_in_the_event() {
    let store = daze_core::store::Store::open_in_memory().unwrap();
    let mut calendar = Bench::new().engine.calendars().unwrap().remove(0);
    calendar.id = "own".into();
    calendar.name = "Family".to_string();
    store.upsert_calendar(&calendar).unwrap();
    let mut event = Event::new("own".into(), "Quarterly review", morning("2027-03-12"));
    event.location = Some("Harbor Lane".to_string());
    event.notes = Some("Bring \"samples\"\nand the plan".to_string());
    event.attendees = vec![
        attendee("Priya Nair", "pn@example.com"),
        Attendee {
            is_self: true,
            ..attendee("Robin Vale", "robin@example.com")
        },
        Attendee {
            is_resource: true,
            ..attendee("Projector 7", "p7@example.com")
        },
    ];
    // Raw provider payload not exposed in the UI.
    event.raw = Some(r#"{"summary":"hidden"}"#.to_string());
    store.upsert_event(&event).unwrap();
    let bench = Bench::with_store(store);

    let finds = |query: &str| !search(&bench, query).is_empty();
    for query in [
        "review",
        "  REV  ",
        "harbor",
        "\"samples\"",
        "nair",
        "PN@example",
        "plan priya quarterly lane",
    ] {
        assert!(finds(query), "{query}");
    }
    for query in [
        "",
        " \n",
        "review budget",
        // Must not match across field boundaries.
        "reviewharbor",
        "family",
        "robin",
        "projector",
        "hidden",
    ] {
        assert!(!finds(query), "{query}");
    }
}

#[test]
fn accents_and_case_make_no_difference_in_either_direction() {
    let bench = Bench::new();
    bench.add("Café with ZOË", morning("2027-03-12"));
    bench.add("Cafe solo", morning("2027-03-13"));
    // Same accent encoded as a combining mark.
    bench.add("CAFE\u{301} noir", morning("2027-03-14"));
    bench.add("Ёлка", morning("2027-03-15"));
    bench.add("ガス", morning("2027-03-16"));
    for query in ["cafe", "CAFÉ", "cafe\u{301}"] {
        assert_eq!(search(&bench, query).len(), 3, "{query}");
    }
    assert_eq!(
        search(&bench, "zoe café"),
        ["2027-03-12T09:00 Café with ZOË"]
    );
    assert_eq!(search(&bench, "елка"), ["2027-03-15T09:00 Ёлка"]);
    // Without the dakuten voicing mark, this is a different word.
    assert_eq!(search(&bench, "カス"), [] as [&str; 0]);
}

#[test]
fn upcoming_events_come_soonest_first_and_then_past_ones_latest_first() {
    let bench = Bench::new();
    bench.add("Trip long ago", morning("2026-03-09"));
    bench.add("Trip last year", morning("2026-03-12"));
    bench.add("Trip yesterday", morning("2027-03-09"));
    bench.add("Trip over", timed("2027-03-10T11:00", "2027-03-10T12:00"));
    bench.add(
        "Trip under way",
        timed("2027-03-08T09:00", "2027-03-10T12:01"),
    );
    bench.add("Trip today", all_day("2027-03-10", "2027-03-11"));
    bench.add("Trip tomorrow", morning("2027-03-11"));
    bench.add("Trip far off", morning("2029-03-09"));
    bench.add("Trip too far off", morning("2029-03-11"));
    let expected = [
        "2027-03-08T09:00 Trip under way",
        "2027-03-10T00:00 Trip today",
        "2027-03-11T09:00 Trip tomorrow",
        "2029-03-09T09:00 Trip far off",
        "2027-03-10T11:00 Trip over",
        "2027-03-09T09:00 Trip yesterday",
        "2026-03-12T09:00 Trip last year",
    ];
    assert_eq!(search(&bench, "trip"), expected);
    // Truncation applies after sorting, not in scan order.
    for limit in [0, 1, 5] {
        let found = bench.engine.search_events("trip", ny(NOW), limit).unwrap();
        assert_eq!(listed(&found), expected[..limit]);
    }
}

#[test]
fn a_repeating_event_is_found_once_at_its_next_occurrence_or_else_its_last() {
    let bench = Bench::new();
    let mut draft = bench.draft("Class", morning("2027-03-01"));
    let Repeat::Rule(mut rule) = weekly() else {
        unreachable!()
    };
    rule.end = RepeatEnd::Count(3);
    draft.repeat = Repeat::Rule(rule);
    bench.engine.save_event(&draft, AllEvents).unwrap();

    let at = |now: &str| listed(&search_at(&bench, "class", now));
    assert_eq!(at("2027-02-01T00:00"), ["2027-03-01T09:00 Class"]);
    assert_eq!(at("2027-03-08T09:30"), ["2027-03-08T09:00 Class"]);
    assert_eq!(at("2027-03-08T10:00"), ["2027-03-15T09:00 Class"]);
    assert_eq!(at("2027-09-01T00:00"), ["2027-03-15T09:00 Class"]);

    // Returned event ID and occurrence key resolve to the matching occurrence.
    let found = &search_at(&bench, "class", NOW)[0];
    let detail = bench.engine.event_detail(&found.event_id, &found.key);
    assert_eq!(detail.unwrap().start, ny("2027-03-15T09:00"));
}

#[test]
fn occurrences_changed_on_their_own_are_found_by_their_own_text() {
    let bench = Bench::new();
    bench.add_weekly("Standup", morning("2027-03-01"));
    rename(&bench, "2027-03-15T09:00", "Retro");
    rename(&bench, "2027-03-22T09:00", "Standup and demo");
    rename(&bench, "2027-04-05T09:00", "Retro with Ana");

    // Skip the renamed override even though it is earlier; the matching override represents the series.
    assert_eq!(
        search(&bench, "standup"),
        ["2027-03-22T09:00 Standup and demo"]
    );
    assert_eq!(
        search(&bench, "demo"),
        ["2027-03-22T09:00 Standup and demo"]
    );
    assert_eq!(
        search(&bench, "retro"),
        ["2027-03-15T09:00 Retro", "2027-04-05T09:00 Retro with Ana"]
    );
}

#[test]
fn hidden_calendars_and_deleted_occurrences_are_left_out() {
    let bench = Bench::new();
    bench.add_weekly("Standup", morning("2027-03-08"));
    let next = bench.find("2027-03-15T09:00");
    bench
        .engine
        .delete_event(&next.event_id, &next.key, ThisEvent)
        .unwrap();
    assert_eq!(search(&bench, "standup"), ["2027-03-22T09:00 Standup"]);

    let hidden = CalendarPatch {
        visible: Some(false),
        ..CalendarPatch::default()
    };
    bench
        .engine
        .update_calendar(&bench.personal(), &hidden)
        .unwrap();
    assert_eq!(search(&bench, "standup"), [] as [&str; 0]);
}

#[test]
fn icloud_events_are_found_by_the_same_rules() {
    let (bench, system) = icloud_bench();
    system.add(repeating(
        system_event(
            "work",
            "sync",
            "Team sync",
            "2027-03-01T09:00",
            "2027-03-01T09:30",
        ),
        weekly_rule(),
    ));
    system.detach("sync", "2027-03-15T09:00", |event| {
        event.title = "Offsite".to_string();
    });
    system.detach("sync", "2027-03-22T09:00", |event| {
        event.title = "Team sync, long".to_string();
    });
    system.detach("sync", "2027-03-29T09:00", |event| {
        event.title = "Offsite dinner".to_string();
    });
    bench.add("Sync the clocks", morning("2027-03-12"));
    assert_eq!(
        search(&bench, "sync"),
        [
            "2027-03-12T09:00 Sync the clocks",
            "2027-03-22T09:00 Team sync, long"
        ]
    );
    assert_eq!(
        search(&bench, "offsite"),
        [
            "2027-03-15T09:00 Offsite",
            "2027-03-29T09:00 Offsite dinner"
        ]
    );

    // Continued typing must not re-query EventKit.
    let reads = system.reads();
    search_at(&bench, "offsite d", "2027-03-10T12:05");
    assert_eq!(system.reads(), reads);
}

#[test]
fn a_time_at_the_end_of_the_calendar_is_no_error() {
    let bench = Bench::new();
    bench.add("Trip", morning("2027-03-12"));
    for now in [Timestamp::MIN, Timestamp::MAX] {
        assert_eq!(bench.engine.search_events("trip", now, 5).unwrap(), []);
    }
}
