use daze_core::engine::{CalendarPatch, MirroringDraft};
use daze_core::model::MirroringOptions;
use daze_core::recur::EditScope;
use daze_mcp::Access;
use serde_json::json;

use super::engine_support::timed;
use super::{Daze, runtime, starts, text};

/// A copy that Daze hides isn't counted beside its original, and stands in for it where the
/// original can't be seen.
#[test]
fn a_mirrored_copy_is_left_out_beside_its_original() {
    let daze = Daze::new();
    let work = daze.personal();
    let shared = daze.calendar_named("Shared");
    let rule = MirroringDraft {
        id: None,
        name: None,
        enabled: true,
        source: work.clone(),
        destination: shared.clone(),
        options: MirroringOptions::default(),
    };
    daze.engine.save_mirroring_rule(&rule).unwrap();
    daze.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    runtime().block_on(daze.engine.run_mirroring()).unwrap();
    // Until the rule runs again, the copy is still where the original was.
    let mut moved = daze.draft("Dentist", timed("2027-01-05T14:00", "2027-01-05T15:00"));
    let found = daze.find("2027-01-05T10:00");
    moved.event_id = Some(found.event_id);
    moved.key = Some(found.key);
    daze.engine
        .save_event(&moved, EditScope::AllEvents)
        .unwrap();

    let mut client = daze.client(Access::Edit);
    let mut seen = |calendars: Option<&[&str]>| {
        let mut day = json!({"first_date": "2027-01-05"});
        let mut query = json!({"query": "busy"});
        if let Some(ids) = calendars {
            day["calendar_ids"] = json!(ids);
            query["calendar_ids"] = json!(ids);
        }
        let listed = client.ok("list_events", day.clone());
        let found = client.ok("search_events", query);
        let free = client.ok("find_free_time", day);
        let free = free["free"].as_array().unwrap();
        (
            starts(listed["events"].as_array().unwrap()),
            found["events"].as_array().unwrap().len(),
            free.iter()
                .map(|slot| text(&slot["end"])[11..].to_string())
                .collect::<Vec<_>>(),
        )
    };
    let original = (
        vec!["2027-01-05T14:00 Dentist".to_string()],
        0,
        vec!["14:00".to_string(), "17:00".to_string()],
    );
    let copy = (
        vec!["2027-01-05T10:00 Busy".to_string()],
        1,
        vec!["10:00".to_string(), "17:00".to_string()],
    );
    assert_eq!(seen(None), original);
    assert_eq!(seen(Some(&[work.as_str(), shared.as_str()])), original);
    assert_eq!(seen(Some(&[shared.as_str()])), copy);
    daze.assistants.set_calendar_hidden(&work, true).unwrap();
    assert_eq!(seen(None), copy);
    daze.assistants.set_calendar_hidden(&work, false).unwrap();
    let hidden = CalendarPatch {
        visible: Some(false),
        ..CalendarPatch::default()
    };
    daze.engine.update_calendar(&work, &hidden).unwrap();
    assert_eq!(seen(None), copy);
    assert_eq!(seen(Some(&[work.as_str(), shared.as_str()])), original);
}
