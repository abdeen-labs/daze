//! The device database through its public API. Some tests open the file a second time with
//! plain SQLite to damage a row or make a write fail.

use std::path::PathBuf;
use std::sync::Mutex;

use daze_core::Error;
use daze_core::model::*;
use daze_core::store::{
    DEFAULT_EVENT_MINUTES, EventsInRange, Mark, MarkKind, OneOffAlert, Store, StoredSeries,
};
use jiff::civil::{Date, date};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use rusqlite::Connection;
use serde_json::json;

struct TempDb(PathBuf);

impl TempDb {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("daze-test-{}", CalendarId::generate()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> PathBuf {
        self.0.join("daze.db")
    }

    fn store(&self) -> Store {
        Store::open(self.path()).unwrap()
    }

    fn sql(&self, sql: &str) {
        Connection::open(self.path())
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

/// From midnight UTC on one date to midnight UTC on another.
fn window(start: &str, end: &str) -> Window {
    let midnight = |day: &str| at(&format!("{day}T00:00:00Z"));
    Window::new(midnight(start), midnight(end))
}

fn calendar(id: &str, sort_order: i64) -> Calendar {
    Calendar {
        id: id.into(),
        source: SourceKind::Local,
        account_id: None,
        remote_id: None,
        name: format!("Calendar {id}"),
        color: "#336699".to_string(),
        visible: true,
        sort_order,
        default_alerts: None,
        link: None,
        google: None,
        capabilities: Capabilities::for_source(SourceKind::Local),
    }
}

fn add_calendars(store: &Store, calendars: &[&str]) {
    for (order, id) in (0..).zip(calendars) {
        store.upsert_calendar(&calendar(id, order)).unwrap();
    }
}

fn store_with(calendars: &[&str]) -> Store {
    let store = Store::open_in_memory().unwrap();
    add_calendars(&store, calendars);
    store
}

/// 9:00 to 10:00 UTC on `day`, titled after its ID.
fn single(calendar: &str, id: &str, day: Date) -> Event {
    let time = EventTime::Timed {
        start: day.at(9, 0, 0, 0),
        start_zone: Zone::utc(),
        end: day.at(10, 0, 0, 0),
        end_zone: Zone::utc(),
    };
    let mut event = Event::new(calendar.into(), id, time);
    event.id = id.into();
    event.uid = format!("{id}@test");
    event
}

fn series(calendar: &str, id: &str, day: Date, rule: &str) -> Event {
    let mut event = single(calendar, id, day);
    event.recurrence = Some(Recurrence {
        rules: vec![rule.to_string()],
        ..Recurrence::default()
    });
    event
}

/// An override of the occurrence on `original`, moved to `day`.
fn moved(of: &Event, id: &str, original: Date, day: Date) -> Event {
    let mut event = single(of.calendar_id.as_str(), id, day);
    event.uid = of.uid.clone();
    event.override_of = Some(OverrideOf {
        series_id: of.id.clone(),
        key: OccurrenceKey::Instant(at(&format!("{original}T09:00:00Z"))),
    });
    event
}

fn snooze(id: &str, event_id: &str) -> OneOffAlert {
    OneOffAlert {
        id: id.to_string(),
        event_id: event_id.into(),
        key: "20270108T090000Z".parse().unwrap(),
        fire_at: at("2027-01-08T09:05:00.5Z"),
    }
}

fn snoozes(store: &Store) -> Vec<OneOffAlert> {
    let year = window("2027-01-01", "2028-01-01");
    store.one_off_alerts(year).unwrap()
}

fn ids(events: &[Event]) -> Vec<&str> {
    let mut ids: Vec<_> = events.iter().map(|event| event.id.as_str()).collect();
    ids.sort();
    ids
}

fn series_ids(found: &EventsInRange) -> Vec<&str> {
    let mut ids: Vec<_> = found.series.iter().map(|s| s.event.id.as_str()).collect();
    ids.sort();
    ids
}

fn everything(store: &Store) -> EventsInRange {
    let all = Window::new(Timestamp::MIN, Timestamp::MAX);
    store.events_in_range(all, None).unwrap()
}

// Opening and sharing

#[test]
fn a_reader_never_sees_part_of_a_replacement() {
    let db = TempDb::new();
    let store = db.store();
    add_calendars(&store, &["a"]);
    let feed = |version: i64| -> Vec<Event> {
        let events = (0..50).map(|n| {
            let mut event = single("a", &format!("{version}-{n}"), date(2027, 1, 1));
            event.sequence = version;
            event
        });
        events.collect()
    };
    let replace = |version| {
        store
            .replace_calendar_events(&"a".into(), &feed(version))
            .unwrap();
    };
    replace(0);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| (1..20).for_each(replace));
        while !writer.is_finished() {
            let events = everything(&store).singles;
            assert_eq!(events.len(), 50);
            assert!(events.iter().all(|e| e.sequence == events[0].sequence));
        }
    });
}

#[test]
fn reopening_a_file_keeps_everything() {
    let db = TempDb::new();
    let event = single("a", "one", date(2027, 1, 1));
    let store = db.store();
    add_calendars(&store, &["a"]);
    store.upsert_event(&event).unwrap();
    store.set_setting("theme", "dark").unwrap();
    store.upsert_one_off_alert(&snooze("s", "one")).unwrap();
    store.enqueue_outbox(&"a".into(), &json!({"n": 1})).unwrap();
    let count = store.change_count().unwrap();
    drop(store);

    let store = db.store();
    assert_eq!(store.calendars().unwrap(), [calendar("a", 0)]);
    assert_eq!(store.event(&event.id).unwrap(), Some(event));
    let theme: Option<String> = store.setting("theme").unwrap();
    assert_eq!(theme.as_deref(), Some("dark"));
    assert_eq!(snoozes(&store), [snooze("s", "one")]);
    assert_eq!(store.outbox_count(None).unwrap(), 1);
    assert_eq!(store.change_count().unwrap(), count);
}

#[cfg(unix)]
mod permissions {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// The mode of each database file that exists.
    fn modes(db: &TempDb) -> Vec<(String, u32)> {
        let files = fs::read_dir(&db.0).unwrap().map(|entry| {
            let entry = entry.unwrap();
            let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
            (entry.file_name().into_string().unwrap(), mode)
        });
        let mut files: Vec<_> = files.collect();
        files.sort();
        files
    }

    fn owner_only() -> [(String, u32); 3] {
        ["daze.db", "daze.db-shm", "daze.db-wal"].map(|name| (name.to_string(), 0o600))
    }

    #[test]
    fn a_new_database_is_readable_only_by_its_owner() {
        let db = TempDb::new();
        let store = db.store();
        add_calendars(&store, &["a"]);
        assert_eq!(modes(&db), owner_only());
    }

    #[test]
    fn opening_a_database_others_can_read_tightens_it_and_its_side_files() {
        let db = TempDb::new();
        let store = db.store();
        add_calendars(&store, &["a"]);
        for (name, _) in owner_only() {
            fs::set_permissions(db.0.join(name), Permissions::from_mode(0o644)).unwrap();
        }
        // The first store is still open, which is what keeps the side files around.
        let again = db.store();
        assert_eq!(modes(&db), owner_only());
        assert_eq!(again.calendars().unwrap(), store.calendars().unwrap());
    }
}

// Calendars

#[test]
fn calendars_are_listed_in_sort_order_and_can_be_reordered() {
    let store = store_with(&["a", "b", "c", "d"]);
    let order = || -> Vec<(String, i64)> {
        let calendars = store.calendars().unwrap().into_iter();
        calendars.map(|c| (c.id.0, c.sort_order)).collect()
    };
    store.reorder_calendars(&["d".into(), "b".into()]).unwrap();
    let expected = [("d", 0), ("b", 1), ("a", 2), ("c", 3)].map(|(id, n)| (id.to_string(), n));
    assert_eq!(order(), expected);
    assert_eq!(store.calendar(&"d".into()).unwrap().unwrap().sort_order, 0);

    let error = store.reorder_calendars(&["a".into(), "nope".into()]);
    assert!(matches!(error, Err(Error::NotFound(_))));
    let error = store.reorder_calendars(&["a".into(), "a".into()]);
    assert!(matches!(error, Err(Error::InvalidData(_))));
    assert_eq!(order(), expected);
}

#[test]
fn updating_a_calendar_keeps_its_events() {
    let store = store_with(&["a"]);
    let event = single("a", "one", date(2027, 1, 1));
    store.upsert_event(&event).unwrap();
    let mut renamed = calendar("a", 0);
    renamed.name = "Renamed".to_string();
    store.upsert_calendar(&renamed).unwrap();
    assert_eq!(store.calendar(&"a".into()).unwrap(), Some(renamed));
    assert_eq!(store.event(&event.id).unwrap(), Some(event));
}

#[test]
fn deleting_a_calendar_removes_everything_keyed_to_it_and_nothing_else() {
    let store = store_with(&["a", "b"]);
    for id in ["a", "b"] {
        let start = date(2027, 1, 1);
        let weekly = series(id, &format!("{id}-series"), start, "FREQ=WEEKLY");
        let change = moved(
            &weekly,
            &format!("{id}-moved"),
            date(2027, 1, 8),
            date(2027, 1, 9),
        );
        let alert = snooze(id, change.id.as_str());
        store.upsert_events(&[weekly, change]).unwrap();
        store.upsert_one_off_alert(&alert).unwrap();
        store
            .set_calendar_setting(&id.into(), "cursor", "abc")
            .unwrap();
        store.enqueue_outbox(&id.into(), &json!(null)).unwrap();
    }

    assert!(store.delete_calendar(&"a".into()).unwrap());
    assert!(!store.delete_calendar(&"a".into()).unwrap());

    let found = everything(&store);
    assert_eq!(series_ids(&found), ["b-series"]);
    assert_eq!(found.orphan_overrides, []);
    assert_eq!(snoozes(&store), [snooze("b", "b-moved")]);
    assert_eq!(store.outbox_count(None).unwrap(), 1);
    // Added back, the calendar starts over instead of resuming from the old cursor.
    store.upsert_calendar(&calendar("a", 0)).unwrap();
    let cursor =
        |id: &str| -> Option<String> { store.calendar_setting(&id.into(), "cursor").unwrap() };
    assert_eq!(cursor("a"), None);
    assert_eq!(cursor("b").as_deref(), Some("abc"));
}

// Events

#[test]
fn an_event_round_trips_with_its_raw_payload_untouched() {
    let store = store_with(&["a"]);
    let mut event = single("a", "one", date(2027, 1, 1));
    let raw = "{ \"b\" : 1.0,\n\t\"a\":\"\\u00e9 é 🗓 \\\"\", \"nul\":\"\0\" }\r\n";
    event.raw = Some(raw.to_string());
    event.notes = Some("line\nline".to_string());
    event.attendees = vec![Attendee {
        person: Person {
            name: None,
            email: Some("a@example.com".to_string()),
        },
        rsvp: RsvpStatus::Accepted,
        is_self: true,
        is_organizer: false,
        is_optional: false,
        is_resource: false,
        comment: None,
    }];
    event.updated_at = Some(at("2027-01-01T00:00:00.123456789Z"));
    store.upsert_event(&event).unwrap();
    assert_eq!(store.event(&event.id).unwrap(), Some(event));
}

#[test]
fn an_event_needs_a_calendar_that_exists() {
    let store = store_with(&["a"]);
    let error = store.upsert_event(&single("nope", "one", date(2027, 1, 1)));
    assert_eq!(error, Err(Error::NotFound("calendar nope".to_string())));
}

#[test]
fn deleting_a_series_deletes_its_overrides_and_their_snoozes() {
    let store = store_with(&["a"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let change = moved(&weekly, "moved", date(2027, 1, 8), date(2027, 1, 9));
    let other = single("a", "other", date(2027, 1, 1));
    store
        .upsert_events(&[weekly.clone(), change.clone(), other])
        .unwrap();
    store.upsert_one_off_alert(&snooze("s", "moved")).unwrap();

    assert!(store.delete_event(&"a".into(), &weekly.id).unwrap());
    assert!(!store.delete_event(&"a".into(), &weekly.id).unwrap());
    assert_eq!(store.event(&change.id).unwrap(), None);
    assert!(store.event(&"other".into()).unwrap().is_some());
    assert_eq!(snoozes(&store), []);
}

#[test]
fn a_uid_finds_the_series_then_its_overrides_within_one_calendar() {
    let store = store_with(&["a", "b"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let late = moved(&weekly, "1", date(2027, 1, 15), date(2027, 1, 16));
    let early = moved(&weekly, "2", date(2027, 1, 8), date(2027, 1, 9));
    let mut copy = single("b", "copy", date(2027, 1, 1));
    copy.uid = weekly.uid.clone();
    store
        .upsert_events(&[late.clone(), early.clone(), weekly.clone(), copy.clone()])
        .unwrap();

    let found = store.events_by_uid(&"a".into(), &weekly.uid).unwrap();
    assert_eq!(found, [weekly.clone(), early.clone(), late.clone()]);
    let found = store.events_by_uid(&"b".into(), &weekly.uid).unwrap();
    assert_eq!(found, [copy]);
    let a = "a".into();
    assert_eq!(store.overrides(&a, &weekly.id).unwrap(), [early, late]);
}

#[test]
fn a_change_that_moves_an_override_to_a_new_series_keeps_it_when_the_old_series_goes() {
    let store = store_with(&["a"]);
    let old = series("a", "old", date(2027, 1, 1), "FREQ=WEEKLY");
    let kept = moved(&old, "kept", date(2027, 1, 8), date(2027, 1, 9));
    let dropped = moved(&old, "dropped", date(2027, 1, 15), date(2027, 1, 16));
    store.upsert_events(&[old.clone(), kept, dropped]).unwrap();

    let new = series("a", "new", date(2027, 1, 8), "FREQ=WEEKLY");
    let kept = moved(&new, "kept", date(2027, 1, 8), date(2027, 1, 9));
    store
        .apply_changes(
            &Changes {
                upsert: vec![kept.clone(), new.clone()],
                delete: vec![old.id, "already gone".into()],
            },
            &"a".into(),
        )
        .unwrap();
    let expected = EventsInRange {
        series: vec![StoredSeries {
            event: new,
            overrides: vec![kept],
        }],
        ..EventsInRange::default()
    };
    assert_eq!(everything(&store), expected);
}

#[test]
fn a_change_that_stores_and_deletes_the_same_event_is_rejected() {
    let store = store_with(&["a"]);
    let event = single("a", "one", date(2027, 1, 1));
    let changes = Changes {
        delete: vec![event.id.clone()],
        upsert: vec![event.clone()],
    };
    let result = store.apply_changes(&changes, &"a".into());
    assert!(matches!(result, Err(Error::InvalidData(_))));
    assert_eq!(store.event(&event.id).unwrap(), None);
}

#[test]
fn a_write_that_fails_midway_leaves_nothing_half_applied() {
    let db = TempDb::new();
    let store = db.store();
    let a: CalendarId = "a".into();
    add_calendars(&store, &["a"]);
    let old = [
        single("a", "old-1", date(2027, 1, 1)),
        single("a", "old-2", date(2027, 1, 2)),
    ];
    store.upsert_events(&old).unwrap();
    db.sql(
        "CREATE TRIGGER reject BEFORE INSERT ON events WHEN new.id = 'bad'
         BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
    );
    let before = (everything(&store), store.change_count().unwrap());

    let mut edited = old[0].clone();
    edited.title = "edited".to_string();
    let incoming = [
        edited,
        single("a", "new", date(2027, 1, 1)),
        single("a", "bad", date(2027, 1, 1)),
    ];
    let changes = Changes {
        upsert: incoming.to_vec(),
        delete: vec!["old-2".into()],
    };
    let results = [
        store.upsert_events(&incoming),
        store.apply_changes(&changes, &a),
        store.replace_calendar_events(&a, &incoming),
        store
            .apply_changes_and_enqueue(&changes, &a, &json!({}))
            .map(drop),
    ];
    for result in results {
        let error = result.unwrap_err().to_string();
        assert!(error.contains("simulated failure"), "{error}");
    }

    // The other half of an offline edit: when queueing fails, the edit isn't stored either.
    let changes = Changes {
        upsert: vec![single("a", "new", date(2027, 1, 1))],
        delete: vec!["old-2".into()],
    };
    db.sql(
        "CREATE TRIGGER reject_edit BEFORE INSERT ON outbox
         BEGIN SELECT RAISE(ABORT, 'queue failure'); END;",
    );
    let result = store.apply_changes_and_enqueue(&changes, &a, &json!({}));
    let error = result.unwrap_err().to_string();
    assert!(error.contains("queue failure"), "{error}");

    assert_eq!((everything(&store), store.change_count().unwrap()), before);
    assert_eq!(store.outbox_count(None).unwrap(), 0);
}

#[test]
fn replacing_a_calendar_swaps_its_events_and_keeps_snoozes_of_those_that_remain() {
    let store = store_with(&["a", "b"]);
    let stays = single("a", "stays", date(2027, 1, 1));
    let goes = single("a", "goes", date(2027, 1, 1));
    let other = single("b", "other", date(2027, 1, 1));
    store.upsert_events(&[stays.clone(), goes, other]).unwrap();
    for id in ["stays", "goes"] {
        store.upsert_one_off_alert(&snooze(id, id)).unwrap();
    }
    let new = single("a", "new", date(2027, 1, 1));
    store
        .replace_calendar_events(&"a".into(), &[stays, new])
        .unwrap();
    assert_eq!(ids(&everything(&store).singles), ["new", "other", "stays"]);
    assert_eq!(snoozes(&store), [snooze("stays", "stays")]);

    store.replace_calendar_events(&"a".into(), &[]).unwrap();
    assert_eq!(ids(&everything(&store).singles), ["other"]);
}

#[test]
fn replacing_a_calendar_rejects_events_that_are_not_its_own() {
    let store = store_with(&["a", "b"]);
    let ours = single("a", "one", date(2027, 1, 1));
    let theirs = single("b", "theirs", date(2027, 1, 1));
    store
        .upsert_events(&[ours.clone(), theirs.clone()])
        .unwrap();
    let before = everything(&store);

    let mut same_id = theirs.clone();
    same_id.calendar_id = "a".into();
    for events in [vec![theirs], vec![same_id], vec![ours.clone(), ours]] {
        let result = store.replace_calendar_events(&"a".into(), &events);
        assert!(matches!(result, Err(Error::InvalidData(_))), "{result:?}");
    }
    let result = store.replace_calendar_events(&"nope".into(), &[]);
    assert!(matches!(result, Err(Error::NotFound(_))));
    assert_eq!(everything(&store), before);
}

// Keeping calendars apart

/// Everything a refused write could have disturbed.
fn snapshot(store: &Store) -> (EventsInRange, u64, usize) {
    (
        everything(store),
        store.change_count().unwrap(),
        store.outbox_count(None).unwrap(),
    )
}

/// Tries to store `events` with every method that upserts, expecting each to refuse and to
/// leave the database as it was.
fn assert_refused(store: &Store, events: &[Event]) {
    let before = snapshot(store);
    let changes = Changes {
        upsert: events.to_vec(),
        delete: vec![],
    };
    let calendar = &events[0].calendar_id;
    let results = [
        events
            .iter()
            .try_for_each(|event| store.upsert_event(event)),
        store.upsert_events(events),
        store.apply_changes(&changes, calendar),
        store
            .apply_changes_and_enqueue(&changes, calendar, &json!({}))
            .map(drop),
        store.replace_calendar_events(calendar, events),
    ];
    for (n, result) in results.into_iter().enumerate() {
        assert!(
            matches!(result, Err(Error::InvalidData(_))),
            "{n}: {result:?}"
        );
    }
    assert_eq!(snapshot(store), before);
}

#[test]
fn an_override_of_another_calendars_series_is_refused_and_changes_nothing() {
    let store = store_with(&["a", "b"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let ours = moved(&weekly, "ours", date(2027, 1, 8), date(2027, 1, 9));
    store.upsert_events(&[weekly.clone(), ours]).unwrap();

    let mut planted = moved(&weekly, "planted", date(2027, 1, 15), date(2027, 1, 16));
    planted.calendar_id = "b".into();
    assert_refused(&store, &[planted]);
}

#[test]
fn an_override_and_its_series_in_different_calendars_are_refused_in_either_order() {
    let store = store_with(&["a", "b"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let mut planted = moved(&weekly, "planted", date(2027, 1, 8), date(2027, 1, 9));
    planted.calendar_id = "b".into();
    for events in [
        [weekly.clone(), planted.clone()],
        [planted.clone(), weekly.clone()],
    ] {
        let result = store.upsert_events(&events);
        assert!(matches!(result, Err(Error::InvalidData(_))), "{result:?}");
        assert_eq!(everything(&store), EventsInRange::default());
    }
}

#[test]
fn storing_an_event_never_takes_it_from_another_calendar() {
    let store = store_with(&["a", "b"]);
    let original = single("a", "one", date(2027, 1, 1));
    store.upsert_event(&original).unwrap();

    let mut taken = original.clone();
    taken.calendar_id = "b".into();
    taken.title = "taken".to_string();
    assert_refused(&store, &[taken]);
    assert_eq!(store.event(&original.id).unwrap(), Some(original));
}

#[test]
fn deleting_an_event_through_the_wrong_calendar_is_refused_and_changes_nothing() {
    let store = store_with(&["a", "b"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let change = moved(&weekly, "moved", date(2027, 1, 8), date(2027, 1, 9));
    let single_a = single("a", "single", date(2027, 1, 1));
    let own = single("b", "own", date(2027, 1, 1));
    store
        .upsert_events(&[weekly, change, single_a, own])
        .unwrap();
    let before = snapshot(&store);
    let b: CalendarId = "b".into();

    for id in ["weekly", "moved", "single"] {
        // The parts that would be allowed by themselves must not go through either.
        let changes = Changes {
            upsert: vec![single("b", "new", date(2027, 1, 1))],
            delete: vec!["own".into(), id.into()],
        };
        let results = [
            store.delete_event(&b, &id.into()).map(drop),
            store.apply_changes(&changes, &b),
            store
                .apply_changes_and_enqueue(&changes, &b, &json!({}))
                .map(drop),
        ];
        for result in results {
            assert!(matches!(result, Err(Error::InvalidData(_))), "{result:?}");
        }
        assert_eq!(snapshot(&store), before);
    }
}

#[test]
fn a_change_set_may_only_store_events_of_its_own_calendar() {
    let store = store_with(&["a", "b"]);
    let before = snapshot(&store);
    let changes = Changes {
        upsert: vec![
            single("b", "ours", date(2027, 1, 1)),
            single("a", "theirs", date(2027, 1, 1)),
        ],
        delete: vec![],
    };
    let b: CalendarId = "b".into();
    let results = [
        store.apply_changes(&changes, &b),
        store
            .apply_changes_and_enqueue(&changes, &b, &json!({}))
            .map(drop),
    ];
    for result in results {
        assert!(matches!(result, Err(Error::InvalidData(_))), "{result:?}");
    }
    assert_eq!(snapshot(&store), before);
}

#[test]
fn moving_a_series_never_adopts_overrides_already_in_the_target_calendar() {
    let store = store_with(&["a", "b"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let change = moved(&weekly, "moved", date(2027, 1, 8), date(2027, 1, 9));
    let mut planted = moved(&weekly, "planted", date(2027, 1, 15), date(2027, 1, 16));
    planted.calendar_id = "b".into();
    store.upsert_event(&planted).unwrap();
    store.upsert_events(&[weekly.clone(), change]).unwrap();
    let before = snapshot(&store);

    let b: CalendarId = "b".into();
    let result = store.move_event(&weekly.id, &b);
    assert!(matches!(result, Err(Error::InvalidData(_))), "{result:?}");
    assert_eq!(snapshot(&store), before);

    // Only the planted row was in the way.
    store.delete_event(&b, &planted.id).unwrap();
    store.move_event(&weekly.id, &b).unwrap();
    assert_eq!(ids(&store.overrides(&b, &weekly.id).unwrap()), ["moved"]);
}

/// An override can arrive before the series it names exists anywhere, so it can't be refused.
/// When another calendar then stores a series with that ID, the two stay unrelated.
#[test]
fn an_override_that_guessed_another_calendars_series_id_stays_an_orphan() {
    let store = store_with(&["a", "b"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let mut planted = moved(&weekly, "planted", date(2027, 1, 8), date(2027, 1, 9));
    planted.calendar_id = "b".into();
    store.upsert_event(&planted).unwrap();
    store.upsert_event(&weekly).unwrap();

    let expected = EventsInRange {
        series: vec![StoredSeries {
            event: weekly.clone(),
            overrides: vec![],
        }],
        orphan_overrides: vec![planted.clone()],
        ..EventsInRange::default()
    };
    assert_eq!(everything(&store), expected);
    // With the series itself out of range, the override must not bring it in.
    let old = "FREQ=WEEKLY;UNTIL=20270102T090000Z";
    store
        .upsert_event(&series("a", "weekly", date(2020, 1, 1), old))
        .unwrap();
    let later = window("2027-01-09", "2027-01-10");
    let b_only = store.events_in_range(later, Some(&["b".into()])).unwrap();
    assert_eq!(b_only.series, []);
    assert_eq!(b_only.orphan_overrides, [planted.clone()]);

    assert_eq!(store.overrides(&"a".into(), &weekly.id).unwrap(), []);
    store.delete_event(&"a".into(), &weekly.id).unwrap();
    assert_eq!(store.event(&planted.id).unwrap(), Some(planted));
}

#[test]
fn moving_a_series_takes_its_overrides_and_keeps_their_snoozes() {
    let store = store_with(&["a", "b"]);
    let mut weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let mut change = moved(&weekly, "moved", date(2027, 1, 8), date(2027, 1, 9));
    let other = single("a", "other", date(2027, 1, 1));
    store
        .upsert_events(&[weekly.clone(), change.clone(), other.clone()])
        .unwrap();
    store.upsert_one_off_alert(&snooze("s", "moved")).unwrap();

    let b: CalendarId = "b".into();
    store.move_event(&weekly.id, &b).unwrap();
    weekly.calendar_id = b.clone();
    change.calendar_id = b.clone();
    let expected = EventsInRange {
        series: vec![StoredSeries {
            event: weekly.clone(),
            overrides: vec![change],
        }],
        ..EventsInRange::default()
    };
    let all = Window::new(Timestamp::MIN, Timestamp::MAX);
    let in_b = store
        .events_in_range(all, Some(std::slice::from_ref(&b)))
        .unwrap();
    assert_eq!(in_b, expected);
    assert_eq!(snoozes(&store), [snooze("s", "moved")]);

    store.move_event(&other.id, &b).unwrap();
    assert!(store.delete_calendar(&"a".into()).unwrap());
    assert_eq!(ids(&everything(&store).singles), ["other"]);
    // Moved rows are ordinary rows of their new calendar.
    store.upsert_event(&weekly).unwrap();

    let count = store.change_count().unwrap();
    store.move_event(&weekly.id, &b).unwrap();
    assert_eq!(store.change_count().unwrap(), count);
}

#[test]
fn a_move_that_cannot_be_completed_changes_nothing() {
    let db = TempDb::new();
    let store = db.store();
    add_calendars(&store, &["a", "b"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let change = moved(&weekly, "moved", date(2027, 1, 8), date(2027, 1, 9));
    let broken = moved(&weekly, "broken", date(2027, 1, 15), date(2027, 1, 16));
    store
        .upsert_events(&[weekly.clone(), change.clone(), broken])
        .unwrap();
    let before = snapshot(&store);
    let b: CalendarId = "b".into();

    let result = store.move_event(&weekly.id, &"nope".into());
    assert_eq!(result, Err(Error::NotFound("calendar nope".to_string())));
    let result = store.move_event(&"nope".into(), &b);
    assert_eq!(result, Err(Error::NotFound("event nope".to_string())));
    let result = store.move_event(&change.id, &b);
    assert!(matches!(result, Err(Error::InvalidData(_))), "{result:?}");
    assert_eq!(snapshot(&store), before);

    db.sql(
        "CREATE TRIGGER reject BEFORE UPDATE ON events WHEN old.id = 'moved'
         BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
    );
    let error = store.move_event(&weekly.id, &b).unwrap_err().to_string();
    assert!(error.contains("simulated failure"), "{error}");
    assert_eq!(snapshot(&store), before);

    db.sql("DROP TRIGGER reject; UPDATE events SET json = '{' WHERE id = 'broken';");
    let error = store.move_event(&weekly.id, &b).unwrap_err().to_string();
    assert!(error.contains("event broken is damaged"), "{error}");
    assert_eq!(store.event(&weekly.id).unwrap(), Some(weekly));
}

// Range queries

#[test]
fn a_range_returns_what_could_overlap_it_and_leaves_out_the_rest() {
    let store = store_with(&["a", "b"]);
    let ended = "FREQ=DAILY;UNTIL=20270110T090000Z";
    let mut long = single("a", "long", date(2027, 1, 1));
    long.time = EventTime::AllDay {
        start: date(2027, 1, 1),
        end: date(2027, 12, 31),
    };
    store
        .upsert_events(&[
            single("a", "before", date(2027, 5, 1)),
            single("a", "inside", date(2027, 6, 15)),
            single("b", "inside-b", date(2027, 6, 15)),
            single("a", "after", date(2027, 8, 1)),
            long,
            series("a", "endless", date(2020, 1, 1), "FREQ=WEEKLY"),
            series("a", "ended", date(2027, 1, 1), ended),
            series("a", "later", date(2027, 8, 1), "FREQ=WEEKLY"),
        ])
        .unwrap();

    let june = window("2027-06-01", "2027-07-01");
    let found = store.events_in_range(june, None).unwrap();
    assert_eq!(ids(&found.singles), ["inside", "inside-b", "long"]);
    assert_eq!(series_ids(&found), ["endless"]);

    let found = store.events_in_range(june, Some(&["b".into()])).unwrap();
    assert_eq!(ids(&found.singles), ["inside-b"]);
    assert_eq!(found.series, []);
    let found = store.events_in_range(june, Some(&[])).unwrap();
    assert_eq!(found, EventsInRange::default());
}

#[test]
fn an_override_moved_far_away_is_found_there_with_its_series() {
    let store = store_with(&["a"]);
    let ended = "FREQ=WEEKLY;UNTIL=20270201T090000Z";
    let weekly = series("a", "weekly", date(2027, 1, 1), ended);
    let far = moved(&weekly, "far", date(2027, 1, 8), date(2029, 1, 1));
    let near = moved(&weekly, "near", date(2027, 1, 15), date(2027, 1, 16));
    store
        .upsert_events(&[weekly.clone(), far.clone(), near.clone()])
        .unwrap();
    let expected = EventsInRange {
        series: vec![StoredSeries {
            event: weekly,
            overrides: vec![far, near],
        }],
        ..EventsInRange::default()
    };
    // Where it went, and where it came from.
    for day in [
        window("2029-01-01", "2029-01-02"),
        window("2027-01-08", "2027-01-09"),
    ] {
        assert_eq!(store.events_in_range(day, None).unwrap(), expected);
    }
}

#[test]
fn an_override_without_a_stored_series_is_reported_separately() {
    let store = store_with(&["a"]);
    let missing = series("a", "missing", date(2027, 1, 1), "FREQ=WEEKLY");
    let orphan = moved(&missing, "orphan", date(2027, 1, 8), date(2027, 1, 9));
    store.upsert_event(&orphan).unwrap();
    let found = everything(&store);
    assert_eq!(found.orphan_overrides, [orphan]);
    assert_eq!(found.series, []);
}

#[test]
fn extra_dates_widen_a_series_in_both_directions() {
    let store = store_with(&["a"]);
    let mut event = series("a", "dates", date(2027, 6, 1), "FREQ=DAILY;UNTIL=20270603");
    event.recurrence.as_mut().unwrap().extra_dates = vec![
        "20270101T090000Z".parse().unwrap(),
        "20271224T090000".parse().unwrap(),
    ];
    store.upsert_event(&event).unwrap();
    for (day, expected) in [
        (window("2027-01-01", "2027-01-02"), 1),
        (window("2027-12-24", "2027-12-25"), 1),
        (window("2026-12-20", "2026-12-21"), 0),
        (window("2028-01-01", "2028-01-02"), 0),
    ] {
        let found = store.events_in_range(day, None).unwrap();
        assert_eq!(found.series.len(), expected, "{day:?}");
    }
}

/// The promise the padding makes, checked for every zone jiff knows plus its most extreme
/// fixed offsets: a query for just the first or last second of the event finds it.
#[test]
fn all_day_and_floating_events_are_found_from_every_time_zone() {
    let store = store_with(&["a"]);
    let mut events = Vec::new();
    // The day Samoa skipped, a daylight saving gap in New York, and before standard time.
    for day in [date(2011, 12, 30), date(2027, 3, 14), date(1850, 1, 1)] {
        let mut all_day = single("a", &format!("all-day {day}"), day);
        all_day.time = EventTime::AllDay {
            start: day,
            end: day.tomorrow().unwrap(),
        };
        let mut floating = single("a", &format!("floating {day}"), day);
        floating.time = EventTime::Timed {
            start: day.at(2, 30, 0, 0),
            start_zone: Zone::Floating,
            end: day.at(3, 30, 0, 0),
            end_zone: Zone::Floating,
        };
        events.extend([all_day, floating]);
    }
    store.upsert_events(&events).unwrap();

    let mut zones: Vec<TimeZone> = jiff::tz::db()
        .available()
        .map(|name| TimeZone::get(name.as_str()).unwrap())
        .collect();
    assert!(zones.len() > 400);
    zones.push(TimeZone::fixed(jiff::tz::Offset::MIN));
    zones.push(TimeZone::fixed(jiff::tz::Offset::MAX));

    let second = SignedDuration::from_secs(1);
    for zone in &zones {
        for event in &events {
            let start = event.time.start_instant(zone).unwrap();
            let end = event.time.end_instant(zone).unwrap();
            for window in [
                Window::new(start, start + second),
                Window::new(end - second, end),
            ] {
                let found = store.events_in_range(window, None).unwrap();
                assert!(found.singles.contains(event), "{} in {zone:?}", event.id);
            }
        }
    }
}

// Damaged rows

#[test]
fn a_damaged_row_is_skipped_in_lists_and_named_when_asked_for() {
    let db = TempDb::new();
    let store = db.store();
    add_calendars(&store, &["a", "b"]);
    let weekly = series("a", "weekly", date(2027, 1, 1), "FREQ=WEEKLY");
    let change = moved(&weekly, "moved", date(2027, 1, 8), date(2027, 1, 9));
    let good = single("a", "good", date(2027, 1, 1));
    let bad = single("a", "bad", date(2027, 1, 1));
    store
        .upsert_events(&[weekly, change, good.clone(), bad])
        .unwrap();
    store.set_alert_defaults(&AlertDefaults::default()).unwrap();
    let sent = store.enqueue_outbox(&"a".into(), &json!(1)).unwrap();
    db.sql(
        "UPDATE events SET json = '{\"id\":' WHERE id = 'bad';
         UPDATE events SET json = CAST(x'ff' AS TEXT) WHERE id = 'weekly';
         UPDATE calendars SET json = '[]' WHERE id = 'b';
         UPDATE settings SET json = '7';
         UPDATE outbox SET payload = '{';",
    );

    // The damaged series' override isn't mistaken for an orphan.
    let expected = EventsInRange {
        singles: vec![good],
        ..EventsInRange::default()
    };
    assert_eq!(everything(&store), expected);
    // Reaching the series only through its override gives the same answer.
    db.sql("UPDATE events SET upper_bound = lower_bound WHERE id = 'weekly';");
    let day = window("2027-01-09", "2027-01-10");
    let found = store.events_in_range(day, None).unwrap();
    assert_eq!(found, EventsInRange::default());

    let error = store.event(&"bad".into()).unwrap_err().to_string();
    assert!(error.contains("event bad is damaged"), "{error}");
    assert_eq!(store.calendars().unwrap(), [calendar("a", 0)]);
    assert!(store.calendar(&"b".into()).is_err());
    let defaults = store.alert_defaults().unwrap();
    assert_eq!(defaults.timed, [AlertSpec::Before { minutes: 10 }]);

    // A damaged edit holds up the queue until it is discarded.
    let error = store.next_outbox_entry(None).unwrap_err().to_string();
    assert!(
        error.contains(&format!("outbox entry {}", sent.0)),
        "{error}"
    );
    assert!(store.complete_outbox(sent).unwrap());
    assert_eq!(store.next_outbox_entry(None).unwrap(), None);
}

/// Collects what the store logs. Tests in this file share it, since a process has one logger.
struct Captured(Mutex<Vec<String>>);

static LOG: Captured = Captured(Mutex::new(Vec::new()));

impl log::Log for Captured {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        self.0.lock().unwrap().push(record.args().to_string());
    }

    fn flush(&self) {}
}

#[test]
fn damage_reports_name_the_row_but_never_quote_what_it_holds() {
    log::set_logger(&LOG).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    let db = TempDb::new();
    let store = db.store();
    add_calendars(&store, &["leaky-calendar"]);
    let event = single("leaky-calendar", "leaky-event", date(2027, 1, 1));
    store.upsert_event(&event).unwrap();
    store
        .upsert_one_off_alert(&snooze("leaky-key", "x"))
        .unwrap();
    store
        .upsert_one_off_alert(&snooze("leaky-time", "x"))
        .unwrap();
    store.set_setting("leaky-setting", "SECRET").unwrap();
    // Serde's own messages quote each of these values.
    db.sql(
        "UPDATE events SET json = json_set(json, '$.status', 'SECRET');
         UPDATE calendars SET json = json_set(json, '$.visible', 'SECRET');
         UPDATE one_off_alerts SET occurrence_key = 'SECRET' WHERE id = 'leaky-key';
         UPDATE one_off_alerts SET fire_at = 9223372036854775807 WHERE id = 'leaky-time';",
    );

    let errors = [
        store.event(&event.id).unwrap_err(),
        store.calendar(&"leaky-calendar".into()).unwrap_err(),
        store.setting::<u32>("leaky-setting").unwrap_err(),
    ]
    .map(|error| error.to_string());
    for (error, row) in errors.iter().zip([
        "event leaky-event",
        "calendar leaky-calendar",
        "setting leaky-setting",
    ]) {
        assert!(error.contains(&format!("{row} is damaged")), "{error}");
        assert!(error.contains("Data error"), "{error}");
        assert!(error.contains("line 1, column "), "{error}");
        assert!(!error.contains("SECRET"), "{error}");
    }

    assert_eq!(everything(&store), EventsInRange::default());
    assert_eq!(store.calendars().unwrap(), []);
    let all = Window::new(Timestamp::MIN, Timestamp::MAX);
    assert_eq!(store.one_off_alerts(all).unwrap(), []);
    let log = LOG.0.lock().unwrap().join("\n");
    for row in [
        "event leaky-event",
        "calendar leaky-calendar",
        "one-off alert leaky-key",
    ] {
        assert!(log.contains(&format!("{row} is damaged")), "{log}");
    }
    assert!(!log.contains("SECRET"), "{log}");
}

// Alerts

#[test]
fn alert_rules_are_listed_by_priority() {
    let store = store_with(&[]);
    let rule = |id: &str, priority| AlertRule {
        id: id.into(),
        name: id.to_string(),
        enabled: true,
        priority,
        calendars: None,
        conditions: vec![Condition::HasLocation(true)],
        action: RuleAction::Add,
        alerts: vec![AlertSpec::Before { minutes: 120 }],
    };
    for (id, priority) in [("low", 1), ("b", 5), ("a", 5), ("raised", 0)] {
        store.upsert_alert_rule(&rule(id, priority)).unwrap();
    }
    store.upsert_alert_rule(&rule("raised", 9)).unwrap();
    assert!(store.delete_alert_rule(&"low".into()).unwrap());
    assert!(!store.delete_alert_rule(&"low".into()).unwrap());
    let expected = [rule("raised", 9), rule("a", 5), rule("b", 5)];
    assert_eq!(store.alert_rules().unwrap(), expected);
}

#[test]
fn alert_defaults_are_sensible_until_set() {
    let store = store_with(&[]);
    let built_in = AlertDefaults {
        timed: vec![AlertSpec::Before { minutes: 10 }],
        all_day: vec![AlertSpec::OnDay {
            days_before: 1,
            minute_of_day: 540,
        }],
    };
    assert_eq!(store.alert_defaults().unwrap(), built_in);
    // No alerts at all is a choice, not the same as unset.
    let none = AlertDefaults::default();
    store.set_alert_defaults(&none).unwrap();
    assert_eq!(store.alert_defaults().unwrap(), none);
}

#[test]
fn an_alert_fires_once_even_after_a_relaunch() {
    let db = TempDb::new();
    let (first, second) = (at("2027-01-01T08:50:00Z"), at("2027-01-01T09:00:00Z"));
    assert!(db.store().record_alert_fired("x", first).unwrap());
    let store = db.store();
    assert!(!store.record_alert_fired("x", second).unwrap());
    assert!(store.record_alert_dismissed("x", second).unwrap());
    assert!(!store.record_alert_dismissed("x", second).unwrap());
    assert!(store.record_alert_dismissed("elsewhere", first).unwrap());

    let states = store.alert_states(&["x", "elsewhere", "unknown"]).unwrap();
    assert_eq!(states.len(), 2);
    assert_eq!(states["x"].fired_at, Some(first));
    assert_eq!(states["x"].dismissed_at, Some(second));
    assert_eq!(states["elsewhere"].fired_at, None);
}

#[test]
fn pruning_forgets_only_alerts_untouched_since_the_cutoff() {
    let store = store_with(&[]);
    let (old, cutoff) = (at("2027-01-01T00:00:00Z"), at("2027-02-01T00:00:00Z"));
    for id in ["old", "dismissed later"] {
        store.record_alert_fired(id, old).unwrap();
    }
    store
        .record_alert_dismissed("dismissed later", cutoff)
        .unwrap();
    assert_eq!(store.prune_alert_states(cutoff).unwrap(), 1);
    let states = store.alert_states(&["old", "dismissed later"]).unwrap();
    assert!(states.contains_key("dismissed later") && states.len() == 1);
}

#[test]
fn one_off_alerts_are_listed_by_time_and_need_no_stored_event() {
    let store = store_with(&[]);
    let alert = |id: &str, time: &str| OneOffAlert {
        fire_at: at(time),
        ..snooze(id, "an iCloud event")
    };
    let late = alert("late", "2027-01-01T10:00:00Z");
    let early = alert("early", "2027-01-01T00:00:00Z");
    let at_end = alert("at end", "2027-01-02T00:00:00Z");
    for alert in [&late, &early, &at_end] {
        store.upsert_one_off_alert(alert).unwrap();
    }
    let day = window("2027-01-01", "2027-01-02");
    assert_eq!(store.one_off_alerts(day).unwrap(), [early, late.clone()]);
    assert!(store.delete_one_off_alert("early").unwrap());
    assert!(!store.delete_one_off_alert("early").unwrap());
    assert_eq!(store.one_off_alerts(day).unwrap(), [late]);
}

// Settings and the outbox

#[test]
fn settings_keep_their_type() {
    let store = store_with(&["a"]);
    assert_eq!(store.setting::<u32>("n").unwrap(), None);
    store.set_setting("n", &7).unwrap();
    assert_eq!(store.setting::<u32>("n").unwrap(), Some(7));
    assert!(store.setting::<Vec<String>>("n").is_err());
    assert!(store.delete_setting("n").unwrap());
    assert_eq!(store.setting::<u32>("n").unwrap(), None);

    let a = "a".into();
    store.set_calendar_setting(&a, "n", &8).unwrap();
    assert_eq!(store.calendar_setting::<u32>(&a, "n").unwrap(), Some(8));
    assert!(store.delete_calendar_setting(&a, "n").unwrap());
    let missing = store.set_calendar_setting(&"nope".into(), "n", &8);
    assert_eq!(missing, Err(Error::NotFound("calendar nope".to_string())));
}

#[test]
fn the_outbox_returns_edits_in_the_order_they_were_made() {
    let store = store_with(&["a", "b"]);
    let (a, b): (CalendarId, CalendarId) = ("a".into(), "b".into());
    let first = store.enqueue_outbox(&a, &json!({"n": 1})).unwrap();
    let second = store.enqueue_outbox(&b, &json!({"n": 2})).unwrap();
    let third = store.enqueue_outbox(&a, &json!({"n": 3})).unwrap();
    let next = |calendar| store.next_outbox_entry(calendar).unwrap();

    // A failure doesn't lose its place in line.
    store.record_outbox_failure(first, "offline").unwrap();
    store.record_outbox_failure(first, "timed out").unwrap();
    let entry = next(None).unwrap();
    assert_eq!((entry.id, entry.attempts), (first, 2));
    assert_eq!(entry.last_error.as_deref(), Some("timed out"));
    assert_eq!(entry.payload, json!({"n": 1}));
    assert_eq!(next(Some(&b)).unwrap().id, second);
    assert_eq!(store.outbox_count(None).unwrap(), 3);
    assert_eq!(store.outbox_count(Some(&a)).unwrap(), 2);

    assert!(store.complete_outbox(first).unwrap());
    assert!(!store.complete_outbox(first).unwrap());
    assert!(store.record_outbox_failure(first, "late").is_err());
    assert_eq!(next(Some(&a)).unwrap().id, third);
    // Numbers aren't reused even when the newest entry is gone.
    store.complete_outbox(third).unwrap();
    assert!(store.enqueue_outbox(&a, &json!(null)).unwrap() > third);
}

#[test]
fn an_offline_edit_is_stored_and_queued_together() {
    let store = store_with(&["a"]);
    let event = single("a", "one", date(2027, 1, 1));
    let changes = Changes {
        upsert: vec![event.clone()],
        delete: vec![],
    };
    let id = store
        .apply_changes_and_enqueue(&changes, &"a".into(), &json!("create"))
        .unwrap();
    assert_eq!(store.next_outbox_entry(None).unwrap().unwrap().id, id);
    assert_eq!(store.event(&event.id).unwrap(), Some(event));
}

// Noticing changes

#[test]
fn the_change_count_rises_only_when_something_changed() {
    let db = TempDb::new();
    let store = db.store();
    add_calendars(&store, &["a"]);
    let feed = [single("a", "one", date(2027, 1, 1))];
    let a = "a".into();
    let count = || store.change_count().unwrap();

    let before = count();
    store.replace_calendar_events(&a, &feed).unwrap();
    let after = count();
    assert!(after > before);

    store.replace_calendar_events(&a, &feed).unwrap();
    store.delete_event(&a, &"nope".into()).unwrap();
    store.prune_alert_states(Timestamp::now()).unwrap();
    assert_eq!(count(), after);

    // Another connection to the same file, such as a second process.
    db.store().delete_event(&a, &"one".into()).unwrap();
    assert!(count() > after);
}

#[test]
fn updating_a_calendar_keeps_its_place_and_never_brings_back_a_deleted_one() {
    let store = store_with(&["a", "b"]);
    let update = |id: &str| {
        store.update_calendar(&id.into(), |calendar| {
            calendar.name = "Renamed".to_string();
            calendar.id = "other".into();
            calendar.sort_order = 9;
        })
    };
    let updated = update("a").unwrap();
    assert_eq!((updated.id.as_str(), updated.sort_order), ("a", 0));
    assert_eq!(updated.name, "Renamed");
    assert_eq!(store.calendars().unwrap()[0], updated);

    let count = store.change_count().unwrap();
    update("a").unwrap();
    assert_eq!(store.change_count().unwrap(), count);

    store.delete_calendar(&"b".into()).unwrap();
    assert!(matches!(update("b"), Err(Error::NotFound(_))));
    assert_eq!(store.calendars().unwrap().len(), 1);
}

#[test]
fn an_edit_with_a_move_that_fails_changes_nothing() {
    let store = store_with(&["a", "b"]);
    let event = single("a", "e", date(2027, 1, 8));
    store.upsert_event(&event).unwrap();
    let mut edited = event.clone();
    edited.title = "Edited".to_string();
    let changes = Changes {
        upsert: vec![edited],
        delete: vec![],
    };
    let save =
        |to: &str| store.apply_changes_and_move(&changes, &"a".into(), &event.id, &to.into());
    assert!(matches!(save("missing"), Err(Error::NotFound(_))));
    assert_eq!(store.event(&event.id).unwrap(), Some(event.clone()));
    save("b").unwrap();
    let stored = store.event(&event.id).unwrap().unwrap();
    assert_eq!(
        (stored.title.as_str(), stored.calendar_id.as_str()),
        ("Edited", "b")
    );
}

#[test]
fn a_forgotten_alert_can_fire_again() {
    let store = store_with(&[]);
    let now = at("2027-01-08T09:00:00Z");
    for id in ["x", "y"] {
        assert!(store.record_alert_fired(id, now).unwrap());
    }
    assert_eq!(store.forget_alert_states(&["x", "unknown"]).unwrap(), 1);
    assert!(store.record_alert_fired("x", now).unwrap());
    assert!(!store.record_alert_fired("y", now).unwrap());
}

#[test]
fn a_database_from_before_accounts_opens_with_its_calendars_and_events() {
    let path = std::env::temp_dir().join(format!("daze-before-accounts-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../src/store/migrations/001_initial.sql"))
        .unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    // As the version before wrote them, without the fields that came with accounts.
    let mut row = serde_json::to_value(calendar("home", 0)).unwrap();
    row.as_object_mut().unwrap().remove("google").unwrap();
    old.execute(
        "INSERT INTO calendars (id, sort_order, json) VALUES ('home', 0, ?1)",
        [row.to_string()],
    )
    .unwrap();
    let event = single("home", "dentist", date(2027, 1, 5));
    let mut row = serde_json::to_value(&event).unwrap();
    row.as_object_mut().unwrap().remove("type_details").unwrap();
    old.execute(
        "INSERT INTO events (id, calendar_id, uid, kind, lower_bound, upper_bound, json)
         VALUES (?1, 'home', ?2, 'single', 0, 0, ?3)",
        [event.id.as_str(), event.uid.as_str(), &row.to_string()],
    )
    .unwrap();
    drop(old);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.calendars().unwrap(), [calendar("home", 0)]);
    assert_eq!(store.event(&event.id).unwrap(), Some(event));
    assert!(store.accounts().unwrap().is_empty());
    drop(store);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn settings_made_before_they_synced_are_noted_on_a_device_that_syncs() {
    let database = TempDb::new();
    let store = database.store();
    let on: Result<(), Error> = store.transaction(|tx| tx.put_state("app", "on", b""));
    on.unwrap();
    store.set_setting(DEFAULT_EVENT_MINUTES, &45).unwrap();
    drop(store);
    database.sql(
        "DROP TRIGGER sync_setting_set; DROP TRIGGER sync_setting_changed;
         DROP TRIGGER sync_setting_deleted;
         DROP TABLE mirroring_rules; DROP TABLE mirroring_copies; DROP TABLE mirroring_spent;
         DROP TABLE mirroring_ended; DROP TABLE mirroring_confirmed;
         DELETE FROM sync_marks; INSERT INTO sync_marks VALUES ('rule', 'r1', 1);
         PRAGMA user_version = 5;",
    );

    let marks: Result<Vec<Mark>, Error> = database.store().transaction(|tx| tx.marks());
    let mark = |kind, key: &str, fresh| Mark {
        kind,
        key: key.into(),
        fresh,
    };
    let expected = [
        mark(MarkKind::Rule, "r1", true),
        mark(MarkKind::Setting, DEFAULT_EVENT_MINUTES, false),
    ];
    assert_eq!(marks.unwrap(), expected);
}
