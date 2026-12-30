use daze_core::model::Availability;
use daze_core::recur::EditScope;
use daze_mcp::Access;
use serde_json::{Value, json};

use super::engine_support::{all_day, timed};
use super::{Client, Daze, text};

/// Free spans as `start-end`, without the day if there is only one.
fn free(client: &mut Client, arguments: Value) -> Vec<String> {
    let answer = client.ok("find_free_time", arguments);
    let slots = answer["free"].as_array().unwrap();
    slots
        .iter()
        .map(|slot| format!("{} {}", text(&slot["start"]), &text(&slot["end"])[11..]))
        .collect()
}

#[test]
fn gaps_lie_between_events_within_working_hours() {
    let daze = Daze::new();
    // Overlapping, touching, and one that ends inside another.
    for (start, end) in [
        ("08:00", "09:30"),
        ("11:00", "12:00"),
        ("11:15", "11:30"),
        ("12:00", "13:00"),
        ("13:20", "14:00"),
        ("16:50", "18:00"),
    ] {
        let (start, end) = (format!("2027-01-05T{start}"), format!("2027-01-05T{end}"));
        daze.add("Busy", timed(&start, &end));
    }
    let mut client = daze.client(Access::View);
    assert_eq!(
        free(&mut client, json!({"first_date": "2027-01-05"})),
        ["2027-01-05T09:30 11:00", "2027-01-05T14:00 16:50"]
    );
    let short = json!({"first_date": "2027-01-05", "min_minutes": 20,
        "day_start": "13:00", "day_end": "15:00"});
    assert_eq!(
        free(&mut client, short),
        ["2027-01-05T13:00 13:20", "2027-01-05T14:00 15:00"]
    );
    let backwards = json!({"first_date": "2027-01-05", "day_start": "18:00"});
    assert!(client.call("find_free_time", backwards).is_err());
}

#[test]
fn free_events_do_not_block_and_busy_days_do() {
    let daze = Daze::new();
    let mut holiday = daze.draft("Holiday", all_day("2027-01-05", "2027-01-06"));
    holiday.availability = Availability::Free;
    daze.engine
        .save_event(&holiday, EditScope::AllEvents)
        .unwrap();
    let mut away = daze.draft("Away", all_day("2027-01-06", "2027-01-08"));
    away.availability = Availability::Busy;
    daze.engine.save_event(&away, EditScope::AllEvents).unwrap();
    let mut client = daze.client(Access::View);
    let week = json!({"first_date": "2027-01-04", "last_date": "2027-01-10"});
    let answer = client.ok("find_free_time", week.clone());
    assert_eq!(answer["blocked_dates"], json!(["2027-01-06", "2027-01-07"]));
    // The 9th and 10th are a weekend.
    assert_eq!(
        free(&mut client, week),
        [
            "2027-01-04T09:00 17:00",
            "2027-01-05T09:00 17:00",
            "2027-01-08T09:00 17:00"
        ]
    );
    let weekend = json!({"first_date": "2027-01-08", "last_date": "2027-01-10",
        "weekdays": ["sunday"]});
    assert_eq!(free(&mut client, weekend), ["2027-01-10T09:00 17:00"]);
}

#[test]
fn free_time_begins_now() {
    let daze = Daze::new();
    daze.set_now("2027-01-05T17:20:30Z");
    let mut client = daze.client(Access::View);
    let days = json!({"first_date": "2027-01-04", "last_date": "2027-01-06"});
    assert_eq!(
        free(&mut client, days),
        ["2027-01-05T12:21 17:00", "2027-01-06T09:00 17:00"]
    );
    let past = json!({"first_date": "2027-01-04"});
    assert!(free(&mut client, past).is_empty());
}

/// March 14, 2027 has 23 hours in New York.
#[test]
fn a_day_on_which_the_clocks_change_has_its_real_length() {
    let daze = Daze::new();
    let mut client = daze.client(Access::View);
    let day = json!({"first_date": "2027-03-14", "day_start": "00:00", "day_end": "24:00",
        "weekdays": ["sunday"]});
    let answer = client.ok("find_free_time", day);
    let slot = &answer["free"][0];
    assert_eq!(slot["start"], "2027-03-14T00:00");
    assert_eq!(slot["end"], "2027-03-15T00:00");
    assert_eq!(slot["minutes"], 23 * 60);
}

#[test]
fn hours_in_another_zone_are_that_zones_hours() {
    let daze = Daze::new();
    // 15:00 to 16:00 in Berlin.
    daze.add("Busy", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    let mut client = daze.client(Access::View);
    let day = json!({"first_date": "2027-01-05", "time_zone": "Europe/Berlin"});
    assert_eq!(
        free(&mut client, day),
        ["2027-01-05T09:00 15:00", "2027-01-05T16:00 17:00"]
    );
}

#[test]
fn a_long_answer_says_where_to_go_on() {
    let daze = Daze::new();
    let mut hourly = daze.draft("Busy", timed("2027-01-04T00:00", "2027-01-04T00:30"));
    hourly.repeat = daze_core::engine::Repeat::Rule(daze_core::model::RepeatRule {
        frequency: daze_core::model::Frequency::Daily,
        interval: 1,
        weekdays: vec![],
        monthly: daze_core::model::MonthlyMode::DayOfMonth,
        end: daze_core::model::RepeatEnd::Never,
    });
    for hour in 0..24 {
        hourly.time = timed(
            &format!("2027-01-04T{hour:02}:00"),
            &format!("2027-01-04T{hour:02}:30"),
        );
        daze.engine
            .save_event(&hourly, EditScope::AllEvents)
            .unwrap();
    }
    let mut client = daze.client(Access::View);
    let mut days = json!({"first_date": "2027-01-04", "last_date": "2027-01-15",
        "day_start": "00:00", "day_end": "24:00"});
    let first = client.ok("find_free_time", days.clone());
    // Whole days only, so that nothing is lost between two answers.
    assert_eq!(first["free"].as_array().unwrap().len(), 5 * 24);
    days["first_date"] = first["continue_from"].clone();
    let second = client.ok("find_free_time", days);
    assert_eq!(second["free"].as_array().unwrap().len(), 5 * 24);
    assert!(second.get("continue_from").is_none());
}
