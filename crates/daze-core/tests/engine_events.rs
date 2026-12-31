//! Calendars, occurrences and edits through the engine.

mod engine_support;

use daze_core::engine::{CalendarPatch, EventDraft, Repeat, SeriesStart};
use daze_core::model::*;
use daze_core::recur::EditScope::{self, *};
use daze_core::store::Store;
use daze_core::{DraftField, Error};
use engine_support::*;

fn edit(bench: &Bench, start: &str) -> EventDraft {
    let o = bench.find(start);
    bench.engine.draft_for_editing(&o.event_id, &o.key).unwrap()
}

fn save(bench: &Bench, draft: &EventDraft, scope: EditScope) -> EventId {
    bench.engine.save_event(draft, scope).unwrap()
}

/// A weekly "Standup" on Mondays at 9:00, from January 4, 2027.
fn standup(bench: &Bench) -> EventId {
    bench.add_weekly("Standup", timed("2027-01-04T09:00", "2027-01-04T09:30"))
}

#[test]
fn a_weekly_event_with_a_moved_occurrence_survives_daylight_saving_and_alerts_on_time() {
    let bench = Bench::new();
    let mut draft = bench.draft("Standup", timed("2027-03-01T09:00", "2027-03-01T09:30"));
    draft.repeat = weekly();
    draft.alerts = Some(vec![before(10)]);
    let series = save(&bench, &draft, AllEvents);

    // The clocks go forward on March 14. The first Monday after it moves to Tuesday.
    let mut moved = edit(&bench, "2027-03-15T09:00");
    moved.time = timed("2027-03-16T10:30", "2027-03-16T11:00");
    save(&bench, &moved, ThisEvent);

    let spring = bench.show("2027-03-01", "2027-03-30");
    let seen: Vec<_> = spring
        .iter()
        .map(|o| (local(o.start, NEW_YORK), o.start.to_string(), o.is_override))
        .collect();
    let expected = [
        ("2027-03-01T09:00", "2027-03-01T14:00:00Z", false),
        ("2027-03-08T09:00", "2027-03-08T14:00:00Z", false),
        ("2027-03-16T10:30", "2027-03-16T14:30:00Z", true),
        ("2027-03-22T09:00", "2027-03-22T13:00:00Z", false),
        ("2027-03-29T09:00", "2027-03-29T13:00:00Z", false),
    ]
    .map(|(wall, instant, is_override)| (wall.to_string(), instant.to_string(), is_override));
    assert_eq!(seen, expected);
    assert!(spring.iter().all(|o| o.series_id.as_ref() == Some(&series)));
    assert!(
        spring
            .iter()
            .all(|o| o.end.duration_since(o.start).as_mins() == 30)
    );

    // They go back on November 7.
    let autumn: Vec<_> = bench
        .show("2027-10-31", "2027-11-16")
        .iter()
        .map(|o| (local(o.start, NEW_YORK), o.start.to_string()))
        .collect();
    assert_eq!(
        autumn,
        [
            ("2027-11-01T09:00", "2027-11-01T13:00:00Z"),
            ("2027-11-08T09:00", "2027-11-08T14:00:00Z"),
            ("2027-11-15T09:00", "2027-11-15T14:00:00Z"),
        ]
        .map(|(wall, instant)| (wall.to_string(), instant.to_string()))
    );

    // Ten minutes before each local start, and nothing at 8:50 on March 15.
    assert_eq!(
        bench.alarms("2027-03-02T00:00:00Z", "2027-03-30T00:00:00Z"),
        [
            "2027-03-08T08:50 Standup",
            "2027-03-16T10:20 Standup",
            "2027-03-22T08:50 Standup",
            "2027-03-29T08:50 Standup",
        ]
    );
    let fires: Vec<_> = bench
        .pending("2027-11-01T00:00:00Z", "2027-11-09T00:00:00Z")
        .iter()
        .map(|a| a.fire_at.to_string())
        .collect();
    assert_eq!(fires, ["2027-11-01T12:50:00Z", "2027-11-08T13:50:00Z"]);
}

#[test]
fn the_first_run_creates_one_calendar_and_deleting_it_is_final() {
    let dir = TempDir::new();
    let bench = Bench::with_store(dir.store());
    let calendars = bench.engine.calendars().unwrap();
    assert_eq!(calendars.len(), 1);
    assert_eq!(calendars[0].name, "Personal");
    assert!(calendars[0].capabilities.edit_events);
    bench.engine.delete_calendar(&calendars[0].id).unwrap();
    drop(bench);

    let bench = Bench::with_store(dir.store());
    assert_eq!(bench.engine.calendars().unwrap(), []);
    assert_eq!(bench.engine.app_settings().unwrap().default_calendar, None);
    let start = at("2027-01-01T15:00:00Z");
    assert!(matches!(
        bench.engine.draft_for_new_event(start, start, false),
        Err(Error::NotFound(_))
    ));
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("daze-engine-{}", CalendarId::generate()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn store(&self) -> Store {
        Store::open(self.0.join("daze.db")).unwrap()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn calendars_can_be_changed_hidden_and_reordered() {
    let bench = Bench::new();
    let personal = bench.personal();
    let work = bench
        .engine
        .create_local_calendar(" Work ", "#ff0000")
        .unwrap();
    assert_eq!(work.name, "Work");

    let patch = CalendarPatch {
        name: Some("Office".to_string()),
        color: Some("#00FF00".to_string()),
        visible: None,
        muted: None,
    };
    let office = bench.engine.update_calendar(&work.id, &patch).unwrap();
    assert_eq!(
        (office.name.as_str(), office.color.as_str()),
        ("Office", "#00FF00")
    );

    bench
        .engine
        .reorder_calendars(&[work.id.clone(), personal.clone()])
        .unwrap();
    let order: Vec<_> = bench
        .engine
        .calendars()
        .unwrap()
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(order, [work.id, personal.clone()]);

    bench.add("Dentist", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    let id = bench.find("2027-01-05T09:00").calendar_id;
    let hide = CalendarPatch {
        visible: Some(false),
        ..CalendarPatch::default()
    };
    bench.engine.update_calendar(&id, &hide).unwrap();
    assert_eq!(bench.list("2027-01-05", "2027-01-06"), Vec::<String>::new());
}

#[test]
fn bad_calendar_input_is_refused() {
    let bench = Bench::new();
    let engine = &bench.engine;
    for color in ["red", "#12345", "#12345G", "123456", "#1234567", ""] {
        assert!(matches!(
            engine.create_local_calendar("Work", color),
            Err(Error::InvalidData(_))
        ));
    }
    assert!(matches!(
        engine.create_local_calendar("  ", "#123456"),
        Err(Error::InvalidData(_))
    ));
    let missing = engine.update_calendar(&"gone".into(), &CalendarPatch::default());
    assert!(matches!(missing, Err(Error::NotFound(_))));
    assert_eq!(engine.calendars().unwrap().len(), 1);
}

#[test]
fn new_events_go_to_the_default_calendar_with_the_default_length_in_the_device_zone() {
    let bench = Bench::new();
    let work = bench
        .engine
        .create_local_calendar("Work", "#ff0000")
        .unwrap();
    bench.engine.set_default_calendar(Some(&work.id)).unwrap();
    bench.engine.set_default_event_minutes(25).unwrap();
    let start = at("2027-01-05T14:00:20Z");
    let draft = bench
        .engine
        .draft_for_new_event(start, start, false)
        .unwrap();
    assert_eq!(draft.calendar_id, work.id);
    assert_eq!(draft.time, timed("2027-01-05T09:00", "2027-01-05T09:25"));

    // Without the chosen calendar, it is the first that accepts events again.
    bench.engine.delete_calendar(&work.id).unwrap();
    let settings = bench.engine.app_settings().unwrap();
    assert_eq!(settings.default_calendar, Some(bench.personal()));
    assert_eq!(settings.default_event_minutes, 25);
    assert!(bench.engine.set_default_event_minutes(0).is_err());
}

#[test]
fn a_chosen_default_calendar_is_told_apart_from_the_first_one() {
    let bench = Bench::new();
    let engine = &bench.engine;
    let personal = bench.personal();
    let work = engine.create_local_calendar("Work", "#ff0000").unwrap().id;
    let default = || {
        let settings = engine.app_settings().unwrap();
        let id = settings.default_calendar.unwrap();
        (id, settings.default_calendar_is_chosen)
    };
    assert_eq!(default(), (personal.clone(), false));
    // The choice counts although it changes nothing yet, because it holds when the order
    // changes.
    let recorder = bench.listen();
    engine.set_default_calendar(Some(&personal)).unwrap();
    assert!(recorder.take().iter().any(|changes| changes.settings));
    engine
        .reorder_calendars(&[work.clone(), personal.clone()])
        .unwrap();
    assert_eq!(default(), (personal.clone(), true));

    engine.set_default_calendar(None).unwrap();
    assert_eq!(default(), (work.clone(), false));

    engine.set_default_calendar(Some(&personal)).unwrap();
    engine.delete_calendar(&personal).unwrap();
    assert_eq!(default(), (work, false));
}

#[test]
fn an_all_day_draft_covers_every_local_date_it_touches() {
    let bench = Bench::new();
    for (start, end, expected) in [
        // One local midnight to the next, which are 05:00 UTC.
        (
            "2027-01-05T05:00:00Z",
            "2027-01-06T05:00:00Z",
            ("2027-01-05", "2027-01-06"),
        ),
        (
            "2027-01-05T14:00:00Z",
            "2027-01-05T15:00:00Z",
            ("2027-01-05", "2027-01-06"),
        ),
        (
            "2027-01-05T14:00:00Z",
            "2027-01-07T15:00:00Z",
            ("2027-01-05", "2027-01-08"),
        ),
        (
            "2027-01-05T05:00:00Z",
            "2027-01-05T05:00:00Z",
            ("2027-01-05", "2027-01-06"),
        ),
    ] {
        let draft = bench
            .engine
            .draft_for_new_event(at(start), at(end), true)
            .unwrap();
        assert_eq!(draft.time, all_day(expected.0, expected.1), "{start}");
    }
}

#[test]
fn an_all_day_draft_from_midnight_to_midnight_has_those_dates_even_when_the_clocks_change() {
    let bench = Bench::new();
    // The clocks change on March 14 and November 7 in New York. In Cairo they go forward at
    // midnight on April 30, so that day begins at 1:00, and in Havana they go back to
    // midnight on November 7, so that day has two.
    for (zone, start, end) in [
        (NEW_YORK, "2027-01-05", "2027-01-06"),
        (NEW_YORK, "2027-01-05", "2027-01-08"),
        (NEW_YORK, "2027-03-14", "2027-03-15"),
        (NEW_YORK, "2027-03-13", "2027-03-16"),
        (NEW_YORK, "2027-11-07", "2027-11-08"),
        (NEW_YORK, "2027-11-06", "2027-11-09"),
        ("Africa/Cairo", "2027-04-29", "2027-04-30"),
        ("Africa/Cairo", "2027-04-30", "2027-05-01"),
        ("Africa/Cairo", "2027-04-29", "2027-05-02"),
        ("America/Havana", "2027-11-06", "2027-11-07"),
        ("America/Havana", "2027-11-07", "2027-11-08"),
        ("America/Havana", "2027-11-06", "2027-11-09"),
    ] {
        bench.engine.set_device_zone(zone).unwrap();
        let midnight = |day: &str| {
            let zone = jiff::tz::TimeZone::get(zone).unwrap();
            let day: jiff::civil::Date = day.parse().unwrap();
            day.to_zoned_datetime(zone).unwrap().timestamp()
        };
        let draft = bench
            .engine
            .draft_for_new_event(midnight(start), midnight(end), true)
            .unwrap();
        assert_eq!(draft.time, all_day(start, end), "{zone}");
    }
}

#[test]
fn the_listener_hears_when_the_settings_change_and_why_does_not_matter() {
    let bench = Bench::new();
    let engine = &bench.engine;
    let personal = bench.personal();
    let work = engine.create_local_calendar("Work", "#ff0000").unwrap().id;
    let recorder = bench.listen();
    let heard = || -> Vec<bool> { recorder.take().iter().map(|c| c.settings).collect() };

    engine.set_default_event_minutes(30).unwrap();
    let changes = recorder.take();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].settings);
    assert!(!changes[0].calendars && !changes[0].events && !changes[0].alerts);
    engine.set_default_event_minutes(30).unwrap();
    assert!(heard().is_empty());

    engine.set_default_calendar(Some(&work)).unwrap();
    assert_eq!(heard(), [true]);
    engine.delete_calendar(&work).unwrap();
    assert_eq!(
        engine.app_settings().unwrap().default_calendar,
        Some(personal.clone())
    );
    assert_eq!(heard(), [true]);

    // One that isn't the default can go without the settings changing.
    let spare = engine.create_local_calendar("Spare", "#ff0000").unwrap().id;
    engine.delete_calendar(&spare).unwrap();
    assert!(heard().iter().all(|settings| !settings));
    engine.delete_calendar(&personal).unwrap();
    assert_eq!(heard(), [true]);
}

#[test]
fn a_saved_draft_comes_back_in_the_detail() {
    let bench = Bench::new();
    let mut draft = bench.draft("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    draft.notes = Some("Bring the plan".to_string());
    draft.location = Some("https://zoom.us/j/123".to_string());
    draft.url = Some("https://example.com/plan".to_string());
    draft.availability = Availability::Free;
    draft.color = Some("#ABCDEF".to_string());
    draft.alerts = Some(vec![before(5)]);
    let id = save(&bench, &draft, AllEvents);

    let shown = bench.find("2027-01-05T09:00");
    assert_eq!(shown.color, "#ABCDEF");
    assert!(shown.is_free && shown.has_notes && shown.has_conference && shown.can_edit);
    let detail = bench.engine.event_detail(&id, &shown.key).unwrap();
    assert_eq!(detail.event.title, "Call");
    assert_eq!(detail.event.url, draft.url);
    assert_eq!(detail.time, draft.time);
    assert_eq!(detail.repeat, Repeat::None);
    assert_eq!(detail.custom_alerts, Some(vec![before(5)]));
    assert_eq!(detail.effective_alerts, [before(5)]);
    assert_eq!(
        detail.event.conference.unwrap().label.as_deref(),
        Some("Zoom")
    );

    let again = bench.engine.draft_for_editing(&id, &shown.key).unwrap();
    assert_eq!(
        EventDraft {
            event_id: None,
            key: None,
            ..again
        },
        draft
    );
}

#[test]
fn this_event_changes_one_occurrence() {
    let bench = Bench::new();
    let series = standup(&bench);
    let mut draft = edit(&bench, "2027-01-11T09:00");
    draft.title = "Planning".to_string();
    let saved = save(&bench, &draft, ThisEvent);
    assert_ne!(saved, series);
    assert_eq!(
        bench.list("2027-01-04", "2027-01-19"),
        [
            "2027-01-04T09:00 Standup",
            "2027-01-11T09:00 Planning",
            "2027-01-18T09:00 Standup"
        ]
    );
}

#[test]
fn this_and_following_splits_the_series() {
    let bench = Bench::new();
    let series = standup(&bench);
    let mut draft = edit(&bench, "2027-01-18T09:00");
    draft.title = "Sync".to_string();
    draft.time = timed("2027-01-18T10:00", "2027-01-18T10:30");
    let saved = save(&bench, &draft, ThisAndFollowing);
    assert_ne!(saved, series);
    assert_eq!(
        bench.list("2027-01-04", "2027-01-26"),
        [
            "2027-01-04T09:00 Standup",
            "2027-01-11T09:00 Standup",
            "2027-01-18T10:00 Sync",
            "2027-01-25T10:00 Sync",
        ]
    );
    assert_eq!(bench.find("2027-01-25T10:00").event_id, saved);
}

#[test]
fn all_events_changes_the_series_and_keeps_its_id() {
    let bench = Bench::new();
    let series = standup(&bench);
    let mut draft = edit(&bench, "2027-01-18T09:00");
    draft.time = timed("2027-01-19T09:00", "2027-01-19T09:30");
    assert_eq!(save(&bench, &draft, AllEvents), series);
    assert_eq!(
        bench.list("2027-01-04", "2027-01-20"),
        [
            "2027-01-05T09:00 Standup",
            "2027-01-12T09:00 Standup",
            "2027-01-19T09:00 Standup"
        ]
    );
}

#[test]
fn each_delete_scope_removes_the_right_occurrences() {
    for (scope, left) in [
        (
            ThisEvent,
            vec!["2027-01-04T09:00 Standup", "2027-01-18T09:00 Standup"],
        ),
        (ThisAndFollowing, vec!["2027-01-04T09:00 Standup"]),
        (AllEvents, vec![]),
    ] {
        let bench = Bench::new();
        standup(&bench);
        let o = bench.find("2027-01-11T09:00");
        bench
            .engine
            .delete_event(&o.event_id, &o.key, scope)
            .unwrap();
        assert_eq!(bench.list("2027-01-04", "2027-01-19"), left, "{scope:?}");
        let again = bench.engine.delete_event(&o.event_id, &o.key, scope);
        assert!(matches!(again, Err(Error::NotFound(_))), "{scope:?}");
    }
}

#[test]
fn a_single_event_can_start_repeating_and_stop_again() {
    let bench = Bench::new();
    let id = bench.add("Swim", timed("2027-01-04T18:00", "2027-01-04T19:00"));
    let mut draft = edit(&bench, "2027-01-04T18:00");
    draft.repeat = weekly();
    assert_eq!(save(&bench, &draft, AllEvents), id);
    assert_eq!(bench.show("2027-01-04", "2027-01-19").len(), 3);

    let mut draft = edit(&bench, "2027-01-11T18:00");
    assert_eq!(draft.repeat, weekly());
    draft.repeat = Repeat::None;
    assert_eq!(save(&bench, &draft, AllEvents), id);
    assert_eq!(
        bench.list("2027-01-04", "2027-02-19"),
        ["2027-01-04T18:00 Swim"]
    );
}

#[test]
fn a_new_series_starts_on_the_first_day_its_rule_names() {
    let bench = Bench::new();
    // January 4 is a Monday.
    let mut draft = bench.draft("Class", timed("2027-01-04T18:00", "2027-01-04T19:00"));
    draft.repeat = Repeat::Rule(RepeatRule {
        frequency: Frequency::Weekly,
        interval: 1,
        weekdays: vec![Weekday::Tuesday, Weekday::Thursday],
        monthly: MonthlyMode::DayOfMonth,
        end: RepeatEnd::Count(3),
    });
    save(&bench, &draft, AllEvents);
    assert_eq!(
        bench.list("2027-01-01", "2027-02-01"),
        [
            "2027-01-05T18:00 Class",
            "2027-01-07T18:00 Class",
            "2027-01-12T18:00 Class"
        ]
    );
}

#[test]
fn a_series_can_be_ended_before_the_occurrence_it_is_edited_from() {
    let bench = Bench::new();
    standup(&bench);
    let mut draft = edit(&bench, "2027-02-08T09:00");
    let Repeat::Rule(rule) = &mut draft.repeat else {
        panic!("a weekly rule");
    };
    rule.end = RepeatEnd::Until("2027-01-15".parse().unwrap());
    save(&bench, &draft, AllEvents);
    assert_eq!(
        bench.list("2027-01-01", "2027-03-01"),
        ["2027-01-04T09:00 Standup", "2027-01-11T09:00 Standup"]
    );
}

#[test]
fn the_rule_cannot_change_for_one_occurrence() {
    let bench = Bench::new();
    standup(&bench);
    let mut draft = edit(&bench, "2027-01-11T09:00");
    draft.repeat = Repeat::None;
    assert!(matches!(
        bench.engine.save_event(&draft, ThisEvent),
        Err(Error::InvalidDraft {
            field: DraftField::Repeat,
            ..
        })
    ));
}

#[test]
fn a_custom_rule_is_left_as_it_is() {
    let bench = Bench::with_store({
        let store = Store::open_in_memory().unwrap();
        let mut calendar = Bench::new().engine.calendars().unwrap().remove(0);
        calendar.id = "own".into();
        store.upsert_calendar(&calendar).unwrap();
        let mut event = Event::new(
            "own".into(),
            "Payday",
            timed("2027-01-29T09:00", "2027-01-29T09:30"),
        );
        event.recurrence = Some(Recurrence {
            rules: vec!["FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1".to_string()],
            ..Recurrence::default()
        });
        store.upsert_event(&event).unwrap();
        store
    });
    let mut draft = edit(&bench, "2027-02-26T09:00");
    let custom = |rule_text: &str, summary: &str| Repeat::Custom {
        rule_text: rule_text.to_string(),
        summary: summary.to_string(),
    };
    let rule = "RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1";
    assert_eq!(
        draft.repeat,
        custom(rule, "Every month on the last weekday")
    );
    // The words are only for show, so without them the draft still changes nothing.
    draft.repeat = custom(rule, "");
    let changes = bench.listen();
    save(&bench, &draft, ThisEvent);
    assert!(changes.take().is_empty());

    draft.title = "Salary".to_string();
    draft.repeat = custom("anything", "");
    save(&bench, &draft, AllEvents);
    assert_eq!(
        bench.list("2027-01-01", "2027-04-02"),
        [
            "2027-01-29T09:00 Salary",
            "2027-02-26T09:00 Salary",
            "2027-03-31T09:00 Salary"
        ]
    );
}

#[test]
fn every_occurrence_knows_when_its_series_begins() {
    let bench = Bench::new();
    standup(&bench);
    bench.add("Once", timed("2027-01-05T12:00", "2027-01-05T13:00"));
    let shown = |start: &str| {
        let o = bench.find(start);
        let draft = edit(&bench, start);
        let detail = bench.engine.event_detail(&o.event_id, &o.key).unwrap();
        assert_eq!(draft.series_start, detail.series_start);
        draft
    };
    let first = SeriesStart::Timed("2027-01-04T09:00".parse().unwrap(), Zone::named(NEW_YORK));
    let mut draft = shown("2027-01-18T09:00");
    assert_eq!(draft.series_start, Some(first.clone()));
    assert_eq!(shown("2027-01-05T12:00").series_start, None);

    // Leaving it out changes nothing, and neither does moving one occurrence.
    draft.series_start = None;
    let changes = bench.listen();
    save(&bench, &draft, AllEvents);
    assert!(changes.take().is_empty());
    draft.time = timed("2027-01-19T15:00", "2027-01-19T15:30");
    save(&bench, &draft, ThisEvent);
    assert_eq!(shown("2027-01-19T15:00").series_start, Some(first));
}

#[test]
fn events_move_between_calendars_with_their_changes() {
    let bench = Bench::new();
    standup(&bench);
    let work = bench
        .engine
        .create_local_calendar("Work", "#ff0000")
        .unwrap();

    let mut one = edit(&bench, "2027-01-11T09:00");
    one.title = "Planning".to_string();
    save(&bench, &one, ThisEvent);

    let mut draft = edit(&bench, "2027-01-04T09:00");
    draft.calendar_id = work.id.clone();
    assert!(matches!(
        bench.engine.save_event(&draft, ThisEvent),
        Err(Error::InvalidDraft {
            field: DraftField::Calendar,
            ..
        })
    ));
    draft.title = "Daily".to_string();
    save(&bench, &draft, AllEvents);
    let shown = bench.show("2027-01-04", "2027-01-19");
    assert!(
        shown
            .iter()
            .all(|o| o.calendar_id == work.id && o.color == "#ff0000")
    );
    let titles: Vec<_> = shown.iter().map(|o| o.title.as_str()).collect();
    assert_eq!(titles, ["Daily", "Planning", "Daily"]);

    // Only the part from here on goes back.
    let mut draft = edit(&bench, "2027-01-18T09:00");
    draft.calendar_id = bench.personal();
    save(&bench, &draft, ThisAndFollowing);
    let calendars: Vec<_> = bench
        .show("2027-01-04", "2027-01-26")
        .into_iter()
        .map(|o| o.calendar_id)
        .collect();
    let (work, personal) = (work.id, bench.personal());
    assert_eq!(calendars, [work.clone(), work, personal.clone(), personal]);
}

#[test]
fn a_drag_moves_or_resizes_by_the_clock() {
    let bench = Bench::new();
    // Across the spring change, 24 hours on the clock is 23 in real time.
    bench.add("Run", timed("2027-03-13T09:00", "2027-03-13T10:00"));
    let o = bench.find("2027-03-13T09:00");
    let shift = |o: &daze_core::engine::OccurrenceItem, start, end, scope| {
        bench
            .engine
            .shift_occurrence(&o.event_id, &o.key, start, end, scope)
    };
    shift(&o, 1440, 1440 + 30, AllEvents).unwrap();
    let o = bench.find("2027-03-14T09:00");
    assert_eq!(local(o.end, NEW_YORK), "2027-03-14T10:30");
    assert!(matches!(
        shift(&o, 0, -120, AllEvents),
        Err(Error::InvalidTime(_))
    ));
    assert!(shift(&o, i64::MAX, i64::MIN, AllEvents).is_err());

    bench.add("Trip", all_day("2027-03-20", "2027-03-22"));
    let trip = bench.find("2027-03-20T00:00");
    assert!(matches!(
        shift(&trip, 60, 60, AllEvents),
        Err(Error::InvalidTime(_))
    ));
    shift(&trip, 1440, 1440, AllEvents).unwrap();
    let trip = bench.find("2027-03-21T00:00");
    assert_eq!(trip.all_day.unwrap().end.to_string(), "2027-03-23");
}

#[test]
fn dragging_a_whole_series_keeps_the_content_of_a_changed_occurrence() {
    for change_time in [false, true] {
        let bench = Bench::new();
        standup(&bench);
        let mut draft = edit(&bench, "2027-01-11T09:00");
        draft.title = "Planning".to_string();
        if change_time {
            draft.time = timed("2027-01-11T11:00", "2027-01-11T11:30");
        }
        save(&bench, &draft, ThisEvent);
        let start = if change_time {
            "2027-01-11T11:00"
        } else {
            "2027-01-11T09:00"
        };
        let o = bench.find(start);
        bench
            .engine
            .shift_occurrence(&o.event_id, &o.key, 60, 60, AllEvents)
            .unwrap();
        let moved = if change_time {
            "2027-01-11T12:00"
        } else {
            "2027-01-11T10:00"
        };
        assert_eq!(
            bench.list("2027-01-04", "2027-01-19"),
            [
                "2027-01-04T10:00 Standup".to_string(),
                format!("{moved} Planning"),
                "2027-01-18T10:00 Standup".to_string(),
            ]
        );
    }
}

#[test]
fn input_that_makes_no_sense_is_refused_by_field_and_changes_nothing() {
    let bench = Bench::new();
    let good = bench.draft("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    let try_with = |change: &dyn Fn(&mut EventDraft)| {
        let mut draft = good.clone();
        change(&mut draft);
        bench.engine.save_event(&draft, AllEvents).unwrap_err()
    };
    let refused = |change: &dyn Fn(&mut EventDraft)| match try_with(change) {
        Error::InvalidDraft { field, .. } => field,
        other => panic!("{other:?}"),
    };
    for time in [
        timed("2027-01-05T09:00", "2027-01-05T08:00"),
        all_day("2027-01-05", "2027-01-05"),
        timed_in("2027-01-05T09:00", "2027-01-05T10:00", "Mars/Base"),
    ] {
        assert_eq!(refused(&|d| d.time = time.clone()), DraftField::Time);
    }
    assert_eq!(
        refused(&|d| d.calendar_id = "".into()),
        DraftField::Calendar
    );
    assert!(matches!(
        try_with(&|d| d.calendar_id = "gone".into()),
        Error::NotFound(_)
    ));
    assert_eq!(
        refused(&|d| d.color = Some("red".into())),
        DraftField::Color
    );
    assert_eq!(
        refused(&|d| d.url = Some("javascript:alert(1)".into())),
        DraftField::Url
    );
    for spec in [before(28 * 1440 + 1), on_day(29, 0), on_day(1, 1440)] {
        assert_eq!(
            refused(&|d| d.alerts = Some(vec![spec])),
            DraftField::Alerts
        );
    }
    assert_eq!(
        refused(&|d| d.repeat = Repeat::Custom {
            rule_text: "FREQ=DAILY".into(),
            summary: String::new(),
        }),
        DraftField::Repeat
    );
    assert_eq!(bench.show("2026-12-01", "2027-02-01"), []);
}

#[test]
fn an_event_that_cannot_be_expanded_does_not_hide_the_others() {
    let store = Store::open_in_memory().unwrap();
    let mut calendar = Bench::new().engine.calendars().unwrap().remove(0);
    calendar.id = "own".into();
    store.upsert_calendar(&calendar).unwrap();
    let time = timed("2027-01-05T09:00", "2027-01-05T10:00");
    let mut broken = Event::new("own".into(), "Broken", time.clone());
    broken.recurrence = Some(Recurrence {
        rules: vec!["FREQ=NEVER".to_string()],
        ..Recurrence::default()
    });
    let lost = timed_in("2027-01-05T09:00", "2027-01-05T10:00", "Mars/Base");
    let lost = Event::new("own".into(), "Lost", lost);
    let good = Event::new("own".into(), "Good", time);
    store.upsert_events(&[broken, lost, good]).unwrap();

    let bench = Bench::with_store(store);
    assert_eq!(
        bench.list("2027-01-01", "2027-01-10"),
        ["2027-01-05T09:00 Good"]
    );
    let alarms = bench.alarms("2027-01-05T00:00:00Z", "2027-01-06T00:00:00Z");
    assert_eq!(alarms, ["2027-01-05T08:50 Good"]);
}

#[test]
fn unsafe_links_from_a_provider_never_reach_a_view_and_survive_an_edit() {
    let store = Store::open_in_memory().unwrap();
    let mut calendar = Bench::new().engine.calendars().unwrap().remove(0);
    calendar.id = "own".into();
    store.upsert_calendar(&calendar).unwrap();
    let time = timed("2027-01-05T09:00", "2027-01-05T10:00");
    let mut event = Event::new("own".into(), "Trap", time);
    event.url = Some("file:///etc/passwd".to_string());
    event.conference = Some(Conference {
        url: "javascript:alert(1)".to_string(),
        label: None,
    });
    event.attachments = ["ftp://a.example/x", "https://a.example/x"]
        .map(|url| Attachment {
            url: url.to_string(),
            title: None,
            mime_type: None,
        })
        .to_vec();
    store.upsert_event(&event).unwrap();

    let bench = Bench::with_store(store);
    let o = bench.find("2027-01-05T09:00");
    assert!(!o.has_conference);
    let detail = bench.engine.event_detail(&o.event_id, &o.key).unwrap();
    assert_eq!(detail.event.url, None);
    assert_eq!(detail.event.conference, None);
    assert_eq!(detail.event.attachments.len(), 1);
    assert_eq!(
        bench.pending("2027-01-05T00:00:00Z", "2027-01-06T00:00:00Z")[0].conference_url,
        None
    );
    let draft = bench.engine.draft_for_editing(&o.event_id, &o.key).unwrap();
    assert_eq!(draft.url, None);
}

#[test]
fn a_device_zone_change_moves_all_day_events_and_their_alerts() {
    let bench = Bench::new();
    bench.add("Holiday", all_day("2027-01-05", "2027-01-06"));
    bench.add("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    let starts = || {
        let mut shown = bench.show("2027-01-04", "2027-01-07");
        shown.sort_by(|a, b| a.title.cmp(&b.title));
        [shown[0].start.to_string(), shown[1].start.to_string()]
    };
    let alarm = || {
        let pending = bench.pending("2027-01-03T00:00:00Z", "2027-01-06T00:00:00Z");
        let holiday = pending.iter().find(|a| a.title == "Holiday").unwrap();
        holiday.fire_at.to_string()
    };
    assert_eq!(starts(), ["2027-01-05T14:00:00Z", "2027-01-05T05:00:00Z"]);
    assert_eq!(alarm(), "2027-01-04T14:00:00Z");

    let recorder = bench.listen();
    bench.engine.set_device_zone("Asia/Tokyo").unwrap();
    assert_eq!(starts(), ["2027-01-05T14:00:00Z", "2027-01-04T15:00:00Z"]);
    assert_eq!(alarm(), "2027-01-04T00:00:00Z");
    let changes = recorder.take();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].events && changes[0].alerts && !changes[0].calendars);

    bench.engine.set_device_zone("Asia/Tokyo").unwrap();
    assert_eq!(recorder.take(), []);
    assert!(matches!(
        bench.engine.set_device_zone("Mars/Base"),
        Err(Error::UnknownTimeZone(_))
    ));
}

#[test]
fn the_listener_hears_what_changed_once_per_burst_and_nothing_for_a_no_op() {
    let bench = Bench::new();
    let recorder = bench.listen();
    let personal = bench.personal();

    for day in 5..15 {
        let start = format!("2027-01-{day:02}T09:00");
        bench.add("Call", timed(&start, &start));
    }
    let changes = recorder.take();
    // Ten saves in a row take a few milliseconds, but a busy machine may stretch them.
    assert!((1..10).contains(&changes.len()), "{} calls", changes.len());
    assert!(changes.iter().all(|c| c.events && c.alerts && !c.calendars));

    let rename = CalendarPatch {
        name: Some("Home".to_string()),
        ..CalendarPatch::default()
    };
    bench.engine.update_calendar(&personal, &rename).unwrap();
    let changes = recorder.take();
    assert!(changes[0].calendars && !changes[0].events && changes[0].alerts);

    // None of these change anything.
    bench.engine.update_calendar(&personal, &rename).unwrap();
    bench
        .engine
        .reorder_calendars(std::slice::from_ref(&personal))
        .unwrap();
    bench
        .engine
        .set_calendar_default_alerts(&personal, None)
        .unwrap();
    let draft = edit(&bench, "2027-01-05T09:00");
    save(&bench, &draft, AllEvents);
    let o = bench.find("2027-01-05T09:00");
    bench
        .engine
        .shift_occurrence(&o.event_id, &o.key, 0, 0, AllEvents)
        .unwrap();
    let defaults = bench.engine.alert_settings().unwrap().app_defaults;
    bench.engine.set_app_alert_defaults(&defaults).unwrap();
    bench.engine.reorder_alert_rules(&[]).unwrap();
    wait(bench.engine.refresh_calendar(&personal)).unwrap();
    assert_eq!(recorder.take(), []);

    bench.engine.clear_listener();
    bench.add("Call", timed("2027-01-20T09:00", "2027-01-20T09:30"));
    assert_eq!(recorder.take(), []);
}

/// The listener holds the engine and calls into it, which would deadlock if the engine held a
/// lock while telling it. Letting the last reference go from there must work as well.
#[test]
fn a_listener_may_call_the_engine_back() {
    struct Caller {
        engine: std::sync::Mutex<Option<std::sync::Arc<daze_core::Engine>>>,
        seen: std::sync::mpsc::Sender<usize>,
    }
    impl daze_core::engine::ChangeListener for Caller {
        fn engine_changed(&self, _: daze_core::engine::ChangeSet) {
            if let Some(engine) = self.engine.lock().unwrap().take() {
                let _ = self.seen.send(engine.calendars().unwrap().len());
            }
        }
    }
    let bench = Bench::new();
    let (seen, results) = std::sync::mpsc::channel();
    let caller = Caller {
        engine: std::sync::Mutex::new(Some(bench.engine.clone())),
        seen,
    };
    bench.engine.set_listener(std::sync::Arc::new(caller));
    bench
        .engine
        .create_local_calendar("Work", "#ff0000")
        .unwrap();
    drop(bench);
    let count = results.recv_timeout(std::time::Duration::from_secs(5));
    assert_eq!(count, Ok(2));
}
