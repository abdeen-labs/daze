//! Alert settings and pending alerts through the engine.

mod engine_support;

use std::sync::Arc;

use daze_core::engine::{EngineParts, EventDraft};
use daze_core::model::*;
use daze_core::platform::{MemorySecretStore, SecretError, SecretStore};
use daze_core::recur::EditScope::*;
use daze_core::store::Store;
use daze_core::{DraftField, Engine, Error};
use engine_support::*;

fn rule(
    name: &str,
    action: RuleAction,
    conditions: Vec<Condition>,
    alerts: Vec<AlertSpec>,
) -> AlertRule {
    AlertRule {
        id: "".into(),
        name: name.to_string(),
        enabled: true,
        priority: 0,
        calendars: None,
        conditions,
        action,
        alerts,
    }
}

const FROM: &str = "2027-01-03T00:00:00Z";
const TO: &str = "2027-01-07T00:00:00Z";

#[test]
fn the_example_in_the_spec_works() {
    let bench = Bench::new();
    let engine = &bench.engine;
    let personal = bench.personal();
    let meetings = engine
        .create_local_calendar("Meetings", "#ff0000")
        .unwrap()
        .id;
    let all_day_before = vec![on_day(1, 9 * 60)];
    for (id, timed) in [
        (&meetings, vec![before(10), before(5)]),
        (&personal, vec![before(60)]),
    ] {
        let defaults = AlertDefaults {
            timed,
            all_day: all_day_before.clone(),
        };
        engine
            .set_calendar_default_alerts(id, Some(defaults))
            .unwrap();
    }
    let has_location = vec![Condition::HasLocation(true)];
    engine
        .save_alert_rule(rule(
            "Travel",
            RuleAction::Add,
            has_location,
            vec![before(120)],
        ))
        .unwrap();

    let save = |calendar: &CalendarId, title: &str, time, location: Option<&str>| {
        let mut draft = bench.draft(title, time);
        draft.calendar_id = calendar.clone();
        draft.location = location.map(str::to_string);
        engine.save_event(&draft, AllEvents).unwrap()
    };
    save(
        &meetings,
        "Review",
        timed("2027-01-05T09:00", "2027-01-05T10:00"),
        None,
    );
    save(
        &meetings,
        "Visit",
        timed("2027-01-05T15:00", "2027-01-05T16:00"),
        Some("Kiln Lane"),
    );
    save(
        &personal,
        "Dinner",
        timed("2027-01-05T19:00", "2027-01-05T21:00"),
        None,
    );
    save(
        &personal,
        "Birthday",
        all_day("2027-01-06", "2027-01-07"),
        None,
    );

    assert_eq!(
        bench.alarms(FROM, TO),
        [
            "2027-01-05T08:50 Review",
            "2027-01-05T08:55 Review",
            "2027-01-05T09:00 Birthday",
            "2027-01-05T13:00 Visit",
            "2027-01-05T14:50 Visit",
            "2027-01-05T14:55 Visit",
            "2027-01-05T18:00 Dinner",
        ]
    );
}

#[test]
fn rules_keep_the_order_they_are_given() {
    let bench = Bench::new();
    let engine = &bench.engine;
    let recorder = bench.listen();
    let save = |name: &str, minutes| {
        engine
            .save_alert_rule(rule(
                name,
                RuleAction::Replace,
                vec![],
                vec![before(minutes)],
            ))
            .unwrap()
    };
    let names = || -> Vec<String> {
        let rules = engine.alert_settings().unwrap().rules;
        rules.into_iter().map(|rule| rule.name).collect()
    };
    let (a, b, c) = (save("a", 1), save("b", 2), save("c", 3));
    assert_eq!(names(), ["c", "b", "a"]);
    assert!(
        recorder
            .take()
            .iter()
            .all(|changes| changes.alerts && !changes.events)
    );

    engine.reorder_alert_rules(&[b.clone(), a.clone()]).unwrap();
    assert_eq!(names(), ["b", "a", "c"]);
    bench.add("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    assert_eq!(bench.alarms(FROM, TO), ["2027-01-05T08:58 Call"]);

    // Replacing a rule leaves it in its place.
    let mut changed = rule("b2", RuleAction::Replace, vec![], vec![before(20)]);
    changed.id = b.clone();
    engine.save_alert_rule(changed).unwrap();
    assert_eq!(names(), ["b2", "a", "c"]);
    assert_eq!(bench.alarms(FROM, TO), ["2027-01-05T08:40 Call"]);

    engine.delete_alert_rule(&b).unwrap();
    assert_eq!(names(), ["a", "c"]);
    assert!(matches!(
        engine.delete_alert_rule(&b),
        Err(Error::NotFound(_))
    ));
    let twice = engine.reorder_alert_rules(&[c.clone(), c]);
    assert!(matches!(twice, Err(Error::InvalidData(_))));
    let mut gone = rule("b", RuleAction::Add, vec![], vec![]);
    gone.id = b;
    assert!(matches!(
        engine.save_alert_rule(gone),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn alerts_too_far_ahead_are_refused_everywhere() {
    let bench = Bench::new();
    let engine = &bench.engine;
    let too_far = AlertDefaults {
        timed: vec![before(28 * 24 * 60 + 1)],
        all_day: vec![],
    };
    let invalid = |result: Result<(), Error>| assert!(matches!(result, Err(Error::InvalidData(_))));
    invalid(engine.set_app_alert_defaults(&too_far));
    invalid(engine.set_calendar_default_alerts(&bench.personal(), Some(too_far.clone())));
    let bad = rule("far", RuleAction::Add, vec![], too_far.timed);
    invalid(engine.save_alert_rule(bad).map(|_| ()));
}

#[test]
fn the_farthest_alert_allowed_is_found() {
    let bench = Bench::new();
    for (title, spec) in [("minutes", before(28 * 24 * 60)), ("days", on_day(28, 0))] {
        let mut draft = bench.draft(title, timed("2027-03-31T23:59", "2027-04-01T01:00"));
        draft.alerts = Some(vec![spec]);
        bench.engine.save_event(&draft, AllEvents).unwrap();
    }
    // March 3 is 28 days before, on the other side of the change to daylight saving time.
    assert_eq!(
        bench.alarms("2027-03-03T00:00:00Z", "2027-03-04T04:59:30Z"),
        ["2027-03-03T00:00 days", "2027-03-03T22:59 minutes"]
    );
}

#[test]
fn an_overdue_alert_is_returned_until_its_event_ends() {
    let bench = Bench::new();
    bench.add("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    bench.add("Bell", timed("2027-01-05T12:00", "2027-01-05T12:00"));
    let overdue = |from: &str| bench.alarms(from, "2027-01-05T16:00:00Z");
    assert_eq!(overdue("2027-01-05T14:59:59Z"), ["2027-01-05T08:50 Call"]);
    assert_eq!(overdue("2027-01-05T15:00:00Z"), Vec::<String>::new());
    // An event without a length is over a little after it starts.
    let bell = |from: &str| bench.alarms(from, "2027-01-05T18:00:00Z");
    assert_eq!(bell("2027-01-05T17:00:01Z"), ["2027-01-05T11:50 Bell"]);
    assert_eq!(bell("2027-01-05T17:05:00Z"), Vec::<String>::new());
}

#[test]
fn delivered_and_dismissed_alerts_do_not_come_back() {
    let bench = Bench::new();
    for hour in ["09", "11", "13"] {
        let start = format!("2027-01-05T{hour}:00");
        bench.add("Call", timed(&start, &format!("2027-01-05T{hour}:30")));
    }
    let pending = bench.pending(FROM, TO);
    assert_eq!(pending.len(), 3);
    assert_eq!(
        bench.engine.pending_alerts(at(FROM), at(TO), 2).unwrap(),
        pending[..2]
    );
    assert!(bench.engine.mark_alert_delivered(&pending[0].id).unwrap());
    assert!(!bench.engine.mark_alert_delivered(&pending[0].id).unwrap());
    bench.engine.dismiss_alert(&pending[1].id).unwrap();
    assert_eq!(bench.pending(FROM, TO), pending[2..]);
    assert!(matches!(
        bench.engine.dismiss_alert(""),
        Err(Error::InvalidData(_))
    ));
}

#[test]
fn only_one_of_two_racing_threads_delivers_an_alert() {
    let bench = Bench::new();
    let delivered: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let engine = &bench.engine;
                scope.spawn(move || {
                    (0..100)
                        .filter(|n| engine.mark_alert_delivered(&format!("alert-{n}")).unwrap())
                        .count()
                })
            })
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).sum()
    });
    assert_eq!(delivered, 100);
}

#[test]
fn a_snooze_replaces_the_alert_with_one_at_the_new_time() {
    let bench = Bench::new();
    bench.add_weekly("Standup", timed("2027-01-05T09:00", "2027-01-05T09:30"));
    let first = bench.pending(FROM, TO).remove(0);
    let recorder = bench.listen();
    let snooze = |id: &str, until: &str| {
        bench
            .engine
            .snooze_alert(id, &first.event_id, &first.key, at(until))
    };
    snooze(&first.id, "2027-01-05T14:05:00Z").unwrap();
    let changes = recorder.take();
    assert!(changes.len() == 1 && changes[0].alerts && !changes[0].events);

    let pending = bench.pending(FROM, TO);
    assert_eq!(pending.len(), 1);
    assert!(pending[0].is_snooze);
    assert_eq!(pending[0].fire_at, at("2027-01-05T14:05:00Z"));
    assert_eq!(
        (&pending[0].event_id, &pending[0].key),
        (&first.event_id, &first.key)
    );

    // Snoozing the snoozed alert until after the event is over still brings it back.
    snooze(&pending[0].id, "2027-01-05T15:00:00Z").unwrap();
    assert_eq!(
        bench.alarms("2027-01-05T15:00:00Z", TO),
        ["2027-01-05T10:00 Standup"]
    );
    let last = bench.pending(FROM, TO).remove(0);
    bench.engine.mark_alert_delivered(&last.id).unwrap();
    assert_eq!(bench.pending(FROM, TO), []);
}

#[test]
fn a_snoozed_alert_goes_with_its_occurrence() {
    let bench = Bench::new();
    bench.add_weekly("Standup", timed("2027-01-05T09:00", "2027-01-05T09:30"));
    let first = bench.pending(FROM, TO).remove(0);
    let snooze = || {
        bench.engine.snooze_alert(
            &first.id,
            &first.event_id,
            &first.key,
            at("2027-01-05T14:05:00Z"),
        )
    };
    snooze().unwrap();
    bench
        .engine
        .delete_event(&first.event_id, &first.key, ThisEvent)
        .unwrap();
    assert_eq!(bench.pending(FROM, TO), []);
    assert!(matches!(snooze(), Err(Error::NotFound(_))));
}

#[test]
fn an_occurrence_moved_after_its_alert_fired_alerts_again() {
    let bench = Bench::new();
    bench.add_weekly("Standup", timed("2027-01-05T09:00", "2027-01-05T09:30"));
    let first = bench.pending(FROM, TO).remove(0);
    bench.set_now("2027-01-05T13:50:00Z");
    bench.engine.mark_alert_delivered(&first.id).unwrap();

    bench.set_now("2027-01-05T13:55:00Z");
    let shift = |minutes| {
        let o = &bench.show("2027-01-05", "2027-01-06")[0];
        bench
            .engine
            .shift_occurrence(&o.event_id, &o.key, minutes, minutes, ThisEvent)
            .unwrap();
    };
    shift(6 * 60);
    assert_eq!(
        bench.alarms("2027-01-05T13:55:00Z", TO),
        ["2027-01-05T14:50 Standup"]
    );
}

#[test]
fn a_changed_occurrence_uses_the_alerts_of_its_series() {
    let store = Store::open_in_memory().unwrap();
    let mut calendar = Bench::new().engine.calendars().unwrap().remove(0);
    calendar.id = "own".into();
    store.upsert_calendar(&calendar).unwrap();
    let mut series = Event::new(
        "own".into(),
        "Standup",
        timed("2027-01-05T09:00", "2027-01-05T09:30"),
    );
    series.recurrence = Some(Recurrence {
        rules: vec!["FREQ=DAILY;COUNT=2".to_string()],
        ..Recurrence::default()
    });
    series.alerts = EventAlerts::Custom(vec![before(3)]);
    let mut moved = Event::new(
        "own".into(),
        "Moved",
        timed("2027-01-06T12:00", "2027-01-06T12:30"),
    );
    moved.override_of = Some(OverrideOf {
        series_id: series.id.clone(),
        key: "20270106T140000Z".parse().unwrap(),
    });
    store.upsert_events(&[series, moved]).unwrap();
    let bench = Bench::with_store(store);
    assert_eq!(
        bench.alarms(FROM, TO),
        ["2027-01-05T08:57 Standup", "2027-01-06T11:57 Moved"]
    );

    // An edit to the whole series, made from that occurrence, doesn't lose them.
    let o = bench.find("2027-01-06T12:00");
    let draft = bench.engine.draft_for_editing(&o.event_id, &o.key).unwrap();
    assert_eq!(draft.alerts, Some(vec![before(3)]));
    let renamed = EventDraft {
        title: "Both".to_string(),
        ..draft.clone()
    };
    bench.engine.save_event(&renamed, AllEvents).unwrap();
    assert_eq!(
        bench.alarms(FROM, TO),
        ["2027-01-05T08:57 Both", "2027-01-06T11:57 Both"]
    );

    let follow = EventDraft {
        alerts: None,
        ..bench
            .engine
            .draft_for_editing(&o.series_id.unwrap(), &o.key)
            .unwrap()
    };
    assert!(matches!(
        bench.engine.save_event(&follow, ThisEvent),
        Err(Error::InvalidDraft {
            field: DraftField::Alerts,
            ..
        })
    ));
}

#[test]
fn a_hidden_calendar_still_alerts() {
    let bench = Bench::new();
    bench.add("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    let hide = daze_core::engine::CalendarPatch {
        visible: Some(false),
        ..Default::default()
    };
    bench
        .engine
        .update_calendar(&bench.personal(), &hide)
        .unwrap();
    assert_eq!(bench.alarms(FROM, TO), ["2027-01-05T08:50 Call"]);
}

#[test]
fn a_muted_calendar_is_silent_whatever_its_alerts_come_from() {
    let bench = Bench::new();
    let engine = &bench.engine;
    let other = engine.create_local_calendar("Other", "#ff0000").unwrap().id;
    let at_nine = || timed("2027-01-05T09:00", "2027-01-05T10:00");
    bench.add("Call", at_nine());
    let mut own = bench.draft("Own", at_nine());
    own.alerts = Some(vec![before(30)]);
    engine.save_event(&own, AllEvents).unwrap();
    let mut elsewhere = bench.draft("Elsewhere", at_nine());
    elsewhere.calendar_id = other;
    engine.save_event(&elsewhere, AllEvents).unwrap();
    let conditions = vec![Condition::TitleContains("Call".to_string())];
    let early = rule("Early", RuleAction::Add, conditions, vec![before(60)]);
    engine.save_alert_rule(early).unwrap();
    let alarms = || bench.alarms(FROM, TO);
    let snoozed = &bench.pending(FROM, TO)[0];
    let until = at("2027-01-05T13:15:00Z");
    engine
        .snooze_alert(&snoozed.id, &snoozed.event_id, &snoozed.key, until)
        .unwrap();
    let loud = [
        "2027-01-05T08:15 Call",
        "2027-01-05T08:30 Own",
        "2027-01-05T08:50 Call",
        "2027-01-05T08:50 Elsewhere",
    ];
    let sorted = |mut alarms: Vec<String>| {
        alarms.sort();
        alarms
    };
    assert_eq!(sorted(alarms()), loud);

    let mute = |muted| {
        let patch = daze_core::engine::CalendarPatch {
            muted: Some(muted),
            ..Default::default()
        };
        engine.update_calendar(&bench.personal(), &patch).unwrap();
    };
    mute(true);
    assert_eq!(alarms(), ["2027-01-05T08:50 Elsewhere"]);
    mute(false);
    assert_eq!(sorted(alarms()), loud);
}

#[test]
fn unmuting_a_calendar_does_not_bring_back_alerts_whose_time_has_passed() {
    let bench = Bench::new();
    bench.add("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    bench.add("Review", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    let mute = |muted| {
        let patch = daze_core::engine::CalendarPatch {
            muted: Some(muted),
            ..Default::default()
        };
        let id = bench.personal();
        bench.engine.update_calendar(&id, &patch).unwrap();
    };
    mute(true);
    let now = "2027-01-05T13:55:00Z";
    bench.set_now(now);
    mute(false);
    assert_eq!(
        bench.alarms(now, "2027-01-05T16:00:00Z"),
        ["2027-01-05T09:50 Review"]
    );
}

#[test]
fn alert_ids_stay_the_same_across_launches_and_their_key_is_only_in_the_secret_store() {
    let secrets = Arc::new(MemorySecretStore::default());
    let first = Bench::with_secrets(Store::open_in_memory().unwrap(), secrets.clone());
    let key = secrets.get("alert-id-key").unwrap().unwrap();
    assert_eq!(key.len(), 32);
    drop(first);
    Bench::with_secrets(Store::open_in_memory().unwrap(), secrets.clone());
    assert_eq!(secrets.get("alert-id-key").unwrap().unwrap(), key);
}

/// A Keychain that can't be read must not look like one that has no key.
#[test]
fn locked_secret_storage_delays_alerts_and_never_replaces_the_key() {
    struct Locked;
    impl SecretStore for Locked {
        fn get(&self, _: &str) -> Result<Option<Vec<u8>>, SecretError> {
            Err(SecretError::Unavailable("locked".to_string()))
        }
        fn set(&self, _: &str, _: &[u8]) -> Result<(), SecretError> {
            panic!("the key was replaced");
        }
        fn delete(&self, _: &str) -> Result<(), SecretError> {
            Ok(())
        }
    }
    let engine = Engine::open(":memory:", NEW_YORK, Arc::new(Locked)).unwrap();
    assert_eq!(engine.calendars().unwrap().len(), 1);
    assert!(engine.pending_alerts(at(FROM), at(TO), 10).is_err());
}

// ----- Alerts whose time had passed already -----

#[test]
fn an_event_added_after_its_alert_time_alerts_only_from_then_on() {
    let bench = Bench::new();
    bench.set_now("2027-01-05T13:55:00Z");
    let now = "2027-01-05T13:55:00Z";
    let mut draft = bench.draft("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    draft.alerts = Some(vec![before(10), before(2)]);
    bench.engine.save_event(&draft, AllEvents).unwrap();
    // A series that has gone on for long is as new as anything else.
    bench.add_weekly("Class", timed("2026-12-01T08:30", "2026-12-01T09:30"));
    assert_eq!(
        bench.alarms(now, "2027-01-06T00:00:00Z"),
        ["2027-01-05T08:58 Call"]
    );
    // Once it was expected, it stays due for as long as the event lasts.
    bench.set_now("2027-01-05T14:30:00Z");
    assert_eq!(
        bench.alarms("2027-01-05T14:30:00Z", "2027-01-06T00:00:00Z"),
        ["2027-01-05T08:58 Call"]
    );
}

#[test]
fn an_edit_makes_no_alert_due_that_was_over_before_it() {
    let bench = Bench::new();
    let work = bench
        .engine
        .create_local_calendar("Work", "#ff0000")
        .unwrap()
        .id;
    bench
        .engine
        .set_calendar_default_alerts(
            &work,
            Some(AlertDefaults {
                timed: vec![before(10), before(30)],
                all_day: vec![],
            }),
        )
        .unwrap();
    bench.add("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    bench.add("Lunch", timed("2027-01-05T12:00", "2027-01-05T13:00"));
    // Nothing was shown at 8:50, because the device was asleep.
    let now = "2027-01-05T13:55:00Z";
    bench.set_now(now);
    let alarms = || bench.alarms(now, "2027-01-05T16:00:00Z");
    let edit = |start: &str, change: &dyn Fn(&mut EventDraft)| {
        let shown = bench.find(start);
        let mut draft = bench
            .engine
            .draft_for_editing(&shown.event_id, &shown.key)
            .unwrap();
        change(&mut draft);
        bench.engine.save_event(&draft, AllEvents).unwrap();
    };

    // What leaves the alert where it was leaves it due, whatever else it adds.
    edit("2027-01-05T09:00", &|draft| {
        draft.title = "Phone".to_string()
    });
    assert_eq!(alarms(), ["2027-01-05T08:50 Phone"]);
    edit("2027-01-05T09:00", &|draft| {
        draft.calendar_id = work.clone()
    });
    assert_eq!(alarms(), ["2027-01-05T08:50 Phone"]);
    edit("2027-01-05T09:00", &|draft| {
        draft.alerts = Some(vec![before(10), before(20)]);
    });
    assert_eq!(alarms(), ["2027-01-05T08:50 Phone"]);

    // Moved to a time whose alert is over.
    edit("2027-01-05T12:00", &|draft| {
        draft.time = timed("2027-01-05T09:02", "2027-01-05T10:02");
    });
    assert_eq!(alarms(), ["2027-01-05T08:50 Phone"]);
    // There and back again: 8:50 is no longer what was expected.
    edit("2027-01-05T09:00", &|draft| {
        draft.time = timed("2027-01-05T11:00", "2027-01-05T12:00");
    });
    edit("2027-01-05T11:00", &|draft| {
        draft.time = timed("2027-01-05T09:00", "2027-01-05T10:00");
    });
    assert_eq!(alarms(), Vec::<String>::new());
}

#[test]
fn a_new_rule_or_default_alerts_only_from_then_on() {
    let bench = Bench::new();
    bench.add("Call", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    bench.add("Review", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    let now = "2027-01-05T13:55:00Z";
    bench.set_now(now);
    let alarms = || bench.alarms(now, "2027-01-05T16:00:00Z");
    assert_eq!(
        alarms(),
        ["2027-01-05T08:50 Call", "2027-01-05T09:50 Review"]
    );
    // An hour ahead is over for both, and half an hour ahead for one.
    bench
        .engine
        .set_app_alert_defaults(&AlertDefaults {
            timed: vec![before(10), before(30), before(70)],
            all_day: vec![],
        })
        .unwrap();
    assert_eq!(
        alarms(),
        [
            "2027-01-05T08:50 Call",
            "2027-01-05T09:30 Review",
            "2027-01-05T09:50 Review"
        ]
    );
}

#[test]
fn an_all_day_alert_that_a_new_time_zone_puts_in_the_past_is_still_due() {
    let bench = Bench::new();
    let mut draft = bench.draft("Holiday", all_day("2027-01-05", "2027-01-06"));
    draft.alerts = Some(vec![on_day(0, 9 * 60)]);
    bench.engine.save_event(&draft, AllEvents).unwrap();
    // 8:30 in New York is 13:30 in London, so 9:00 went by without having been.
    let now = "2027-01-05T13:30:00Z";
    bench.set_now(now);
    bench.engine.set_device_zone("Europe/London").unwrap();
    let pending = bench.pending(now, "2027-01-06T00:00:00Z");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].fire_at, at("2027-01-05T09:00:00Z"));
}

/// A database that is still there when the engine that used it is gone.
struct Database(std::path::PathBuf);

impl Database {
    fn new(name: &str) -> Self {
        let name = format!("daze-alerts-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir(&folder).unwrap();
        Self(folder)
    }

    fn path(&self) -> std::path::PathBuf {
        self.0.join("daze.db")
    }

    fn store(&self) -> Store {
        Store::open(self.path()).unwrap()
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An engine that is started at this time.
fn started_at(store: Store, now: &str) -> Engine {
    let now = at(now);
    Engine::with_parts(EngineParts {
        store,
        device_zone: NEW_YORK.to_string(),
        secrets: Arc::new(MemorySecretStore::default()),
        fetcher: Arc::new(FakeFetcher::default()),
        google: Default::default(),
        clock: Arc::new(move || now),
    })
    .unwrap()
}

fn titles(engine: &Engine, from: &str) -> Vec<String> {
    let to = at(from).checked_add(jiff::SignedDuration::from_hours(1));
    let pending = engine.pending_alerts(at(from), to.unwrap(), 100).unwrap();
    pending.into_iter().map(|alert| alert.title).collect()
}

#[test]
fn an_alert_that_came_due_while_daze_was_not_running_is_shown_at_the_next_start() {
    let database = Database::new("restart");
    let bench = Bench::with_store(database.store());
    bench.add("Soon", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    // Farther ahead than alerts are noted.
    bench.add("Far", timed("2027-04-05T09:00", "2027-04-05T10:00"));
    drop(bench);
    for (now, title) in [
        ("2027-01-05T14:30:00Z", "Soon"),
        ("2027-04-05T13:30:00Z", "Far"),
    ] {
        assert_eq!(titles(&started_at(database.store(), now), now), [title]);
    }
}
