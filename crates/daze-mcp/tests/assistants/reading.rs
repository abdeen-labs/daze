use daze_core::engine::{EventExtras, Repeat};
use daze_core::recur::EditScope;
use daze_mcp::Access;
use serde_json::json;

use super::engine_support::{all_day, timed, timed_in};
use super::{Daze, starts, text};

#[test]
fn events_are_listed_by_day_with_the_time_and_zone_they_are_in() {
    let daze = Daze::new();
    daze.add("Late", timed("2027-01-05T23:00", "2027-01-06T01:00"));
    daze.add(
        "Call",
        timed_in("2027-01-06T09:00", "2027-01-06T10:00", "Europe/Berlin"),
    );
    daze.add("Trip", all_day("2027-01-05", "2027-01-08"));
    daze.add("Next", timed("2027-01-07T00:00", "2027-01-07T01:00"));
    let mut client = daze.client(Access::View);

    let day = client.ok("list_events", json!({"first_date": "2027-01-06"}));
    assert_eq!(day["now"], "2027-01-01T07:00");
    assert_eq!(day["time_zone"], "America/New_York");
    assert_eq!(day["more"], false);
    let events = day["events"].as_array().unwrap();
    assert_eq!(
        starts(events),
        [
            "2027-01-05 Trip",
            "2027-01-05T23:00 Late",
            "2027-01-06T03:00 Call"
        ]
    );
    // The last day it covers, not the one after it.
    assert_eq!(events[0]["last_date"], "2027-01-07");
    assert!(events[0].get("end").is_none());
    assert_eq!(events[1]["end"], "2027-01-06T01:00");
}

/// In Auckland, January 6 begins on January 5 at 6:00 in New York.
#[test]
fn another_zone_moves_times_but_not_all_day_events() {
    let daze = Daze::new();
    daze.add("Before", timed("2027-01-05T05:00", "2027-01-05T06:00"));
    daze.add("After", timed("2027-01-05T06:00", "2027-01-05T07:00"));
    daze.add("Fifth", all_day("2027-01-05", "2027-01-06"));
    daze.add("Sixth", all_day("2027-01-06", "2027-01-07"));
    daze.add("Seventh", all_day("2027-01-07", "2027-01-08"));
    let mut client = daze.client(Access::View);
    let day = json!({"first_date": "2027-01-06", "time_zone": "Pacific/Auckland"});
    let day = client.ok("list_events", day);
    assert_eq!(day["time_zone"], "Pacific/Auckland");
    assert_eq!(day["now"], "2027-01-02T01:00");
    let mut events = starts(day["events"].as_array().unwrap());
    events.sort();
    assert_eq!(events, ["2027-01-06 Sixth", "2027-01-06T00:00 After"]);

    let wrong = json!({"first_date": "2027-01-06", "time_zone": "Auckland"});
    let refusal = client.call("list_events", wrong).unwrap_err();
    assert!(refusal.contains("IANA"), "{refusal}");
}

#[test]
fn pages_continue_where_the_last_one_ended() {
    let daze = Daze::new();
    let mut daily = daze.draft("Daily", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    daily.repeat = match super::engine_support::weekly() {
        Repeat::Rule(rule) => Repeat::Rule(daze_core::model::RepeatRule {
            frequency: daze_core::model::Frequency::Daily,
            ..rule
        }),
        other => other,
    };
    daze.engine
        .save_event(&daily, EditScope::AllEvents)
        .unwrap();
    // The same start and end on every one, so only their IDs tell them apart.
    for number in 0..5 {
        let title = format!("Same {number}");
        daze.add(&title, timed("2027-01-06T09:00", "2027-01-06T10:00"));
    }
    daze.add("Trip", all_day("2027-01-06", "2027-01-08"));
    let mut client = daze.client(Access::View);
    let whole = client.list("2027-01-05", "2027-01-08");
    assert_eq!(whole.len(), 10);

    let mut paged = Vec::new();
    let mut page = json!({"first_date": "2027-01-05", "last_date": "2027-01-08", "limit": 3});
    loop {
        let answer = client.ok("list_events", page.clone());
        paged.extend(answer["events"].as_array().unwrap().clone());
        match answer.get("next_cursor") {
            Some(cursor) => page["cursor"] = cursor.clone(),
            None => {
                assert_eq!(answer["more"], false);
                break;
            }
        }
    }
    assert_eq!(paged, whole);
    page["cursor"] = json!("elsewhere");
    assert!(
        client
            .call("list_events", page)
            .unwrap_err()
            .contains("cursor")
    );
}

#[test]
fn ranges_that_make_no_sense_are_explained() {
    let daze = Daze::new();
    let mut client = daze.client(Access::View);
    for (range, hint) in [
        (json!({"first_date": "tomorrow"}), "2027-03-14"),
        (json!({"first_date": "2027-01-05T09:00"}), "without a time"),
        (json!({"first_date": "2027-02-30"}), "isn't a date"),
        (
            json!({"first_date": "2027-01-05", "last_date": "2027-01-04"}),
            "before",
        ),
        (
            json!({"first_date": "2027-01-05", "last_date": "2028-01-06"}),
            "366",
        ),
        (json!({"first_date": "9999-12-31"}), "out of range"),
        (json!({"first_date": "2027-01-05", "days": 3}), "days"),
        (json!({}), "first_date"),
    ] {
        let refusal = client.call("list_events", range.clone()).unwrap_err();
        assert!(refusal.contains(hint), "{range}: {refusal}");
    }
    let year = json!({"first_date": "2027-01-05", "last_date": "2028-01-05"});
    client.ok("list_events", year);
}

/// The clocks in New York go forward on March 14, 2027.
#[test]
fn a_weekly_event_keeps_its_time_when_the_clocks_change() {
    let daze = Daze::new();
    daze.add_weekly("Standup", timed("2027-03-08T09:00", "2027-03-08T09:30"));
    let mut client = daze.client(Access::View);
    let range = json!({"first_date": "2027-03-08", "last_date": "2027-03-22"});
    let here = client.ok("list_events", range.clone());
    assert_eq!(
        starts(here["events"].as_array().unwrap()),
        [
            "2027-03-08T09:00 Standup",
            "2027-03-15T09:00 Standup",
            "2027-03-22T09:00 Standup"
        ]
    );
    let mut there = range;
    there["time_zone"] = json!("UTC");
    let there = client.ok("list_events", there);
    assert_eq!(
        starts(there["events"].as_array().unwrap()),
        [
            "2027-03-08T14:00 Standup",
            "2027-03-15T13:00 Standup",
            "2027-03-22T13:00 Standup"
        ]
    );
    // Each one is a different event to an assistant, and can be asked about by itself.
    let second = text(&here["events"][1]["id"]);
    let second = client.ok("get_event", json!({"id": second}));
    assert_eq!(second["event"]["start"], "2027-03-15T09:00");
    assert_eq!(second["event"]["repeats"], "Every week on Monday");
    assert_eq!(second["event"]["repeats_since"], "2027-03-08");
}

#[test]
fn search_says_when_there_is_more_than_it_shows() {
    let daze = Daze::new();
    for day in 1..=4 {
        let start = format!("2027-01-1{day}T09:00");
        let end = format!("2027-01-1{day}T10:00");
        daze.add(&format!("Vet {day}"), timed(&start, &end));
    }
    let mut client = daze.client(Access::View);
    let found = client.ok("search_events", json!({"query": "VET", "limit": 3}));
    assert_eq!(found["events"].as_array().unwrap().len(), 3);
    assert_eq!(found["more"], true);
    let found = client.ok("search_events", json!({"query": "vet", "limit": 4}));
    assert_eq!(found["events"].as_array().unwrap().len(), 4);
    assert_eq!(found["more"], false);
    assert!(client.call("search_events", json!({"query": " "})).is_err());
}

#[test]
fn long_text_is_cut_and_marked() {
    let daze = Daze::new();
    let mut draft = daze.draft(
        &"é".repeat(2000),
        timed("2027-01-05T09:00", "2027-01-05T10:00"),
    );
    draft.notes = Some("ü".repeat(30_000));
    let extras = EventExtras::default();
    daze.engine
        .save_event_with(&draft, &extras, EditScope::AllEvents)
        .unwrap();
    let mut client = daze.client(Access::View);
    let listed = client.list("2027-01-05", "2027-01-05");
    let short = |text: &str| text.chars().count();
    assert_eq!(short(&text(&listed[0]["title"])), 301);
    let event = client.ok("get_event", json!({"id": listed[0]["id"]}));
    assert_eq!(short(&text(&event["event"]["notes"])), 10_001);
    assert_eq!(event["event"]["notes_are_cut"], true);
}

/// The schemas are what a client checks results against.
#[test]
fn results_hold_what_their_schemas_ask_for() {
    let daze = Daze::new();
    daze.add("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    let mut client = daze.client(Access::Edit);
    let id = client.id_on("2027-01-05", "Call");
    let tools = client.tools();
    let day = json!({"first_date": "2027-01-05"});
    for (tool, arguments) in [
        ("list_calendars", json!({})),
        ("list_events", day.clone()),
        ("search_events", json!({"query": "call"})),
        ("get_event", json!({"id": id})),
        ("find_free_time", day),
        ("update_event", json!({"id": id, "title": "Chat"})),
        ("delete_event", json!({"id": id})),
    ] {
        let schema = &tools.iter().find(|one| one["name"] == tool).unwrap()["outputSchema"];
        let result = client.ok(tool, arguments);
        for field in schema["required"].as_array().unwrap() {
            assert!(
                result.get(field.as_str().unwrap()).is_some(),
                "{tool} {field}"
            );
        }
        for field in result.as_object().unwrap().keys() {
            assert!(schema["properties"].get(field).is_some(), "{tool} {field}");
        }
    }
}
