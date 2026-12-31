//! Link calendars through the engine, with feeds that never touch the network.

mod engine_support;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use daze_core::Error;
use daze_core::engine::CalendarPatch;
use daze_core::link::{FetchOutcome, failure};
use daze_core::model::*;
use daze_core::platform::{MemorySecretStore, SecretStore};
use daze_core::provider::LinkSubscription;
use daze_core::recur::EditScope::*;
use daze_core::store::Store;
use engine_support::*;
use jiff::SignedDuration;

fn event(uid: &str, start: &str, title: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART;TZID=America/New_York:{start}\r\n\
         DURATION:PT1H\r\nSUMMARY:{title}\r\nEND:VEVENT\r\n"
    )
}

fn feed(events: &[String]) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Studio\r\n{}END:VCALENDAR\r\n",
        events.concat()
    )
}

fn two_events() -> String {
    feed(&[
        event("a", "20270105T090000", "Glaze"),
        event("b", "20270106T090000", "Kiln"),
    ])
}

fn link(calendar: &Calendar) -> &LinkState {
    calendar.link.as_ref().unwrap()
}

const HOUR: SignedDuration = SignedDuration::from_hours(1);

#[test]
fn subscribing_stores_the_events_and_names_the_calendar_after_the_feed() {
    let bench = Bench::new();
    let recorder = bench.listen();
    bench
        .fetcher
        .feed_tagged(&two_events(), Some("\"v1\""), None);
    let calendar = bench.subscribe(None).unwrap();
    assert_eq!(calendar.name, "Studio");
    assert_eq!(calendar.source, SourceKind::Link);
    assert!(!calendar.capabilities.edit_events);
    assert_eq!(link(&calendar).display_url, "https://feeds.example.com");
    assert!(link(&calendar).last_fetched_at.is_some());
    assert_eq!(
        bench.list("2027-01-04", "2027-01-08"),
        ["2027-01-05T09:00 Glaze", "2027-01-06T09:00 Kiln"]
    );
    assert!(!bench.find("2027-01-05T09:00").can_edit);
    let changes = recorder.take();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].calendars && changes[0].events && changes[0].alerts);
    assert_eq!(bench.fetcher.last_request(), (None, None));

    bench.fetcher.feed("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n");
    assert_eq!(bench.subscribe(None).unwrap().name, "feeds.example.com");
    bench.fetcher.feed(&two_events());
    assert_eq!(bench.subscribe(Some(" Mine ")).unwrap().name, "Mine");
}

#[test]
fn a_subscription_that_fails_leaves_nothing_behind() {
    let bench = Bench::new();
    let secrets = bench.secrets.keys();
    let calendars = bench.engine.calendars().unwrap();
    assert!(matches!(
        LinkSubscription::new("not a link", None, "#123456"),
        Err(Error::InvalidData(_))
    ));
    assert!(matches!(
        LinkSubscription::new(FEED_URL, None, "blue"),
        Err(Error::InvalidData(_))
    ));
    bench.fetcher.feed("<html>Sign in</html>");
    assert!(matches!(bench.subscribe(None), Err(Error::InvalidData(_))));
    bench
        .fetcher
        .answer(Err(Error::Network(format!("no route to {FEED_URL}"))));
    let error = bench.subscribe(None).unwrap_err();
    assert!(matches!(error, Error::Network(_)));
    assert!(!error.to_string().contains("example.com"), "{error}");
    assert_eq!(bench.secrets.keys(), secrets);
    assert_eq!(bench.engine.calendars().unwrap(), calendars);
}

#[test]
fn a_feed_that_has_not_changed_only_updates_the_time_of_the_last_refresh() {
    let bench = Bench::new();
    let (etag, modified) = ("\"v1\"", "Fri, 01 Jan 2027 00:00:00 GMT");
    bench
        .fetcher
        .feed_tagged(&two_events(), Some(etag), Some(modified));
    let calendar = bench.subscribe(None).unwrap();
    let recorder = bench.listen();
    bench.pass(HOUR);
    bench.fetcher.answer(Ok(FetchOutcome::NotModified));
    wait(bench.engine.refresh_calendar(&calendar.id)).unwrap();
    assert_eq!(
        bench.fetcher.last_request(),
        (Some(etag.to_string()), Some(modified.to_string()))
    );
    let after = bench.calendar(&calendar.id);
    assert_eq!(
        link(&after).last_fetched_at,
        Some(
            link(&calendar)
                .last_fetched_at
                .unwrap()
                .checked_add(HOUR)
                .unwrap()
        )
    );
    assert_eq!(link(&after).etag.as_deref(), Some(etag));
    assert_eq!(bench.show("2027-01-04", "2027-01-08").len(), 2);
    let changes = recorder.take();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].calendars && !changes[0].events && !changes[0].alerts);
}

#[test]
fn a_changed_feed_replaces_the_events_in_one_notification() {
    let bench = Bench::new();
    bench.fetcher.feed(&two_events());
    let calendar = bench.subscribe(None).unwrap();
    let kept = bench.find("2027-01-05T09:00").event_id;
    let recorder = bench.listen();

    let mut events = vec![event("a", "20270105T100000", "Glaze")];
    for n in 0..5_000 {
        events.push(event(&format!("n{n}"), "20270301T090000", "Filler"));
    }
    bench
        .fetcher
        .feed_tagged(&feed(&events), Some("\"v2\""), None);
    wait(bench.engine.refresh_calendar(&calendar.id)).unwrap();
    assert_eq!(
        bench.list("2027-01-04", "2027-01-08"),
        ["2027-01-05T10:00 Glaze"]
    );
    assert_eq!(bench.find("2027-01-05T10:00").event_id, kept);
    let changes = recorder.take();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].calendars && changes[0].events && changes[0].alerts);
}

#[test]
fn a_feed_that_was_cut_short_removes_nothing_and_is_fetched_in_full_next_time() {
    let bench = Bench::new();
    bench
        .fetcher
        .feed_tagged(&two_events(), Some("\"v1\""), Some("yesterday"));
    let calendar = bench.subscribe(None).unwrap();
    let whole = feed(&[
        event("a", "20270105T100000", "Glaze moved"),
        event("b", "20270106T090000", "Kiln"),
    ]);
    let cut = &whole[..whole.find("BEGIN:VEVENT\r\nUID:b").unwrap() + 20];
    bench
        .fetcher
        .feed_tagged(cut, Some("\"v2\""), Some("today"));
    wait(bench.engine.refresh_calendar(&calendar.id)).unwrap();
    assert_eq!(
        bench.list("2027-01-04", "2027-01-08"),
        ["2027-01-05T10:00 Glaze moved", "2027-01-06T09:00 Kiln"]
    );
    bench.fetcher.feed(&whole);
    wait(bench.engine.refresh_calendar(&calendar.id)).unwrap();
    assert_eq!(bench.fetcher.last_request(), (None, None));
}

#[test]
fn a_failed_refresh_keeps_the_events_and_shows_why_without_the_address() {
    let bench = Bench::new();
    bench
        .fetcher
        .feed_tagged(&two_events(), Some("\"v1\""), None);
    let calendar = bench.subscribe(None).unwrap();
    let recorder = bench.listen();
    let refresh = || wait(bench.engine.refresh_calendar(&calendar.id));
    for (answer, reason) in [
        (
            Error::Network(failure::TIMED_OUT.to_string()),
            "The calendar server timed out.",
        ),
        (
            Error::Network(format!("404 for /ical/{TOKEN}/basic.ics")),
            "Couldn't load the calendar.",
        ),
    ] {
        bench.fetcher.answer(Err(answer));
        let error = refresh().unwrap_err();
        assert!(!error.to_string().contains(TOKEN));
        let after = bench.calendar(&calendar.id);
        assert_eq!(link(&after).last_error.as_deref(), Some(reason));
        assert_eq!(
            link(&after).last_fetched_at,
            link(&calendar).last_fetched_at
        );
        assert_eq!(bench.show("2027-01-04", "2027-01-08").len(), 2);
        let changes = recorder.take();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].calendars && !changes[0].events);
    }
    bench.fetcher.feed("<html></html>");
    assert!(matches!(refresh(), Err(Error::InvalidData(_))));
    assert_eq!(
        link(&bench.calendar(&calendar.id)).last_error.as_deref(),
        Some("This URL didn't return a calendar.")
    );
    bench.fetcher.feed(&two_events());
    refresh().unwrap();
    assert_eq!(link(&bench.calendar(&calendar.id)).last_error, None);
}

#[test]
fn due_calendars_are_refreshed_a_few_at_a_time_and_one_failure_stops_nothing() {
    let bench = Bench::new();
    for _ in 0..6 {
        bench.fetcher.feed(&two_events());
        bench.subscribe(None).unwrap();
    }
    let due = || wait(bench.engine.refresh_due_calendars()).unwrap();
    assert_eq!(due(), 0);
    bench.pass(HOUR);
    *bench.fetcher.delay.lock().unwrap() = Duration::from_millis(50);
    bench
        .fetcher
        .answer(Err(Error::Network("down".to_string())));
    for _ in 0..5 {
        bench.fetcher.feed(&two_events());
    }
    assert_eq!(due(), 5);
    let at_once = bench.fetcher.most_at_once.load(Ordering::SeqCst);
    assert!((2..=4).contains(&at_once), "{at_once} at once");
    // Only the one that failed is still due.
    bench.fetcher.feed(&two_events());
    assert_eq!(due(), 1);
}

#[test]
fn one_calendar_is_never_refreshed_twice_at_once() {
    let bench = Bench::new();
    bench.fetcher.feed(&two_events());
    let calendar = bench.subscribe(None).unwrap();
    bench.pass(HOUR);
    *bench.fetcher.delay.lock().unwrap() = Duration::from_millis(50);
    for _ in 0..4 {
        bench.fetcher.feed(&two_events());
    }
    bench.fetcher.most_at_once.store(0, Ordering::SeqCst);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| wait(bench.engine.refresh_calendar(&calendar.id)).unwrap());
        }
        scope.spawn(|| wait(bench.engine.refresh_due_calendars()).unwrap());
    });
    assert_eq!(bench.fetcher.most_at_once.load(Ordering::SeqCst), 1);
}

#[test]
fn refreshing_what_is_due_ends_after_a_refresh_that_was_under_way() {
    let bench = Bench::new();
    bench.fetcher.feed(&two_events());
    let calendar = bench.subscribe(None).unwrap();
    bench.pass(HOUR);
    *bench.fetcher.delay.lock().unwrap() = Duration::from_millis(300);
    bench
        .fetcher
        .feed(&feed(&[event("a", "20270105T090000", "Moved")]));
    std::thread::scope(|scope| {
        scope.spawn(|| wait(bench.engine.refresh_calendar(&calendar.id)).unwrap());
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(wait(bench.engine.refresh_due_calendars()).unwrap(), 0);
        assert_eq!(
            bench.list("2027-01-04", "2027-01-08"),
            ["2027-01-05T09:00 Moved"]
        );
    });
}

#[test]
fn a_rename_during_a_refresh_is_kept_and_a_deleted_calendar_stays_deleted() {
    let bench = Bench::new();
    bench.fetcher.feed(&two_events());
    let calendar = bench.subscribe(None).unwrap();
    *bench.fetcher.delay.lock().unwrap() = Duration::from_millis(150);
    let during = |action: &(dyn Fn() + Sync)| {
        bench.fetcher.feed(&two_events());
        std::thread::scope(|scope| {
            let refresh = scope.spawn(|| wait(bench.engine.refresh_calendar(&calendar.id)));
            std::thread::sleep(Duration::from_millis(50));
            action();
            refresh.join().unwrap()
        })
    };
    let rename = CalendarPatch {
        name: Some("Mine".to_string()),
        ..CalendarPatch::default()
    };
    during(&|| {
        bench.engine.update_calendar(&calendar.id, &rename).unwrap();
    })
    .unwrap();
    assert_eq!(bench.calendar(&calendar.id).name, "Mine");

    let gone = during(&|| bench.engine.delete_calendar(&calendar.id).unwrap());
    assert!(matches!(gone, Err(Error::NotFound(_))));
    assert_eq!(bench.engine.calendars().unwrap().len(), 1);
}

#[test]
fn unsubscribing_removes_the_calendar_and_its_secret() {
    let bench = Bench::new();
    let before = bench.secrets.keys();
    bench.fetcher.feed(&two_events());
    let calendar = bench.subscribe(None).unwrap();
    let key = format!("link-url/{}", calendar.id);
    assert_eq!(
        bench.secrets.get(&key).unwrap().unwrap(),
        FEED_URL.as_bytes()
    );
    bench.engine.delete_calendar(&calendar.id).unwrap();
    assert_eq!(bench.secrets.keys(), before);
    assert_eq!(bench.show("2027-01-04", "2027-01-08"), []);
}

#[test]
fn a_link_calendar_refuses_every_change_to_its_events() {
    let bench = Bench::new();
    bench.fetcher.feed(&two_events());
    let calendar = bench.subscribe(None).unwrap();
    let engine = &bench.engine;
    let o = bench.find("2027-01-05T09:00");
    let refused = |result: Result<(), Error>| {
        assert!(matches!(result, Err(Error::ReadOnly(_))), "{result:?}");
    };

    refused(engine.set_default_calendar(Some(&calendar.id)));
    refused(engine.draft_for_editing(&o.event_id, &o.key).map(|_| ()));
    refused(engine.shift_occurrence(&o.event_id, &o.key, 60, 60, ThisEvent));
    refused(engine.delete_event(&o.event_id, &o.key, AllEvents));
    let mut draft = bench.draft("New", timed("2027-01-07T09:00", "2027-01-07T10:00"));
    draft.calendar_id = calendar.id.clone();
    refused(engine.save_event(&draft, AllEvents).map(|_| ()));
    draft.event_id = Some(o.event_id.clone());
    draft.key = Some(o.key.clone());
    refused(engine.save_event(&draft, AllEvents).map(|_| ()));
    // Nor can an event be moved out of it, or into it.
    draft.calendar_id = bench.personal();
    refused(engine.save_event(&draft, AllEvents).map(|_| ()));
    bench.add("Own", timed("2027-01-07T09:00", "2027-01-07T10:00"));
    let own = bench.find("2027-01-07T09:00");
    let mut draft = engine.draft_for_editing(&own.event_id, &own.key).unwrap();
    draft.calendar_id = calendar.id.clone();
    refused(engine.save_event(&draft, AllEvents).map(|_| ()));

    // What belongs to Daze can change: name, color, visibility and alerts.
    let patch = CalendarPatch {
        name: Some("Mine".to_string()),
        color: Some("#654321".to_string()),
        visible: Some(true),
        muted: None,
    };
    engine.update_calendar(&calendar.id, &patch).unwrap();
    let defaults = AlertDefaults {
        timed: vec![before(1)],
        all_day: vec![],
    };
    engine
        .set_calendar_default_alerts(&calendar.id, Some(defaults))
        .unwrap();
    let detail = engine.event_detail(&o.event_id, &o.key).unwrap();
    assert_eq!(detail.effective_alerts, [before(1)]);
    assert!(!detail.can_edit);
}

#[test]
fn an_occurrence_the_feed_moves_after_its_alert_fired_alerts_again() {
    let bench = Bench::new();
    let series = "BEGIN:VEVENT\r\nUID:s\r\nDTSTART;TZID=America/New_York:20270105T090000\r\n\
                  DURATION:PT1H\r\nRRULE:FREQ=DAILY\r\nSUMMARY:Standup\r\nEND:VEVENT\r\n";
    let moved = |to: &str| {
        event("s", to, "Moved").replace(
            "UID:s\r\n",
            "UID:s\r\nRECURRENCE-ID;TZID=America/New_York:20270105T090000\r\n",
        )
    };
    bench
        .fetcher
        .feed(&feed(&[series.to_string(), moved("20270105T093000")]));
    let calendar = bench.subscribe(None).unwrap();
    let day = |from: &str| bench.alarms(from, "2027-01-06T00:00:00Z");
    let alert = bench
        .pending("2027-01-05T00:00:00Z", "2027-01-06T00:00:00Z")
        .remove(0);
    bench.set_now("2027-01-05T14:20:00Z");
    bench.engine.mark_alert_delivered(&alert.id).unwrap();
    assert_eq!(day("2027-01-05T14:21:00Z"), Vec::<String>::new());

    bench
        .fetcher
        .feed(&feed(&[series.to_string(), moved("20270105T160000")]));
    wait(bench.engine.refresh_calendar(&calendar.id)).unwrap();
    assert_eq!(day("2027-01-05T14:21:00Z"), ["2027-01-05T15:50 Moved"]);
}

#[test]
fn the_database_never_contains_the_feed_address() {
    let dir = std::env::temp_dir().join(format!("daze-link-{}", CalendarId::generate()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("daze.db");
    let secrets = Arc::new(MemorySecretStore::default());
    let bench = Bench::with_secrets(Store::open(&path).unwrap(), secrets.clone());
    bench.fetcher.feed(&two_events());
    let calendar = bench.subscribe(None).unwrap();
    bench
        .fetcher
        .answer(Err(Error::Network(format!("GET {FEED_URL} failed"))));
    wait(bench.engine.refresh_calendar(&calendar.id)).unwrap_err();

    let contains = |file: &Path, text: &str| {
        let bytes = std::fs::read(file).unwrap();
        bytes
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    let files = || -> Vec<_> {
        std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    };
    // Once with the write-ahead log still there, and once with everything in the main file.
    assert!(files().iter().any(|file| contains(file, "Glaze")));
    assert!(
        !files()
            .iter()
            .any(|file| contains(file, TOKEN) || contains(file, "basic.ics"))
    );
    drop(bench);
    assert!(contains(&path, "Glaze"));
    assert!(!files().iter().any(|file| contains(file, TOKEN)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn events_in_a_feed_alert_only_from_when_it_first_had_them() {
    let bench = Bench::new();
    let under_way = event("a", "20270105T090000", "Glaze");
    let later = event("b", "20270105T100000", "Kiln");
    let now = "2027-01-05T14:30:00Z";
    bench.set_now(now);
    bench
        .fetcher
        .feed(&feed(&[under_way.clone(), later.clone()]));
    let calendar = bench.subscribe(None).unwrap();
    let alarms = |from: &str| bench.alarms(from, "2027-01-06T00:00:00Z");
    assert_eq!(alarms(now), ["2027-01-05T09:50 Kiln"]);

    // A refresh that brings another one changes nothing about those that were there.
    let now = "2027-01-05T14:55:00Z";
    bench.set_now(now);
    let added = event("c", "20270105T094500", "Clean");
    bench.fetcher.feed(&feed(&[under_way, later, added]));
    wait(bench.engine.refresh_calendar(&calendar.id)).unwrap();
    assert_eq!(alarms(now), ["2027-01-05T09:50 Kiln"]);
}
