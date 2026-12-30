//! How fast the calendar draws from a large database. Slow to set up and only meaningful in
//! release, so it runs on request:
//! `cargo test --release -p daze-core --test engine_speed -- --ignored --nocapture`

mod engine_support;

use std::time::{Duration, Instant};

use daze_core::model::*;
use daze_core::store::Store;
use engine_support::*;
use jiff::ToSpan;
use jiff::civil::date;

const EVENTS: usize = 20_000;

fn median(mut run: impl FnMut()) -> Duration {
    let mut times: Vec<_> = (0..31)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        })
        .collect();
    times.sort();
    times[times.len() / 2]
}

/// Five years of events. One in forty is a weekly series that never ends, and a third of
/// those have an occurrence that was moved.
fn events(calendar: &CalendarId) -> Vec<Event> {
    let mut events = Vec::with_capacity(EVENTS);
    let first = date(2023, 1, 2);
    for n in 0.. {
        if events.len() >= EVENTS {
            break;
        }
        let start =
            first
                .checked_add(((n * 7919) % 1826).days())
                .unwrap()
                .at((n % 10 + 8) as i8, 0, 0, 0);
        let end = start.checked_add(45.minutes()).unwrap();
        let time = |start, end| EventTime::Timed {
            start,
            start_zone: Zone::named(NEW_YORK),
            end,
            end_zone: Zone::named(NEW_YORK),
        };
        let mut event = Event::new(calendar.clone(), format!("Event {n}"), time(start, end));
        event.notes = Some("Bring the samples and the plan for next quarter. ".repeat(8));
        event.location = Some("12 Harbor Lane, Loft 3".to_string());
        if n % 40 == 0 {
            event.recurrence = Some(Recurrence {
                rules: vec!["FREQ=WEEKLY".to_string()],
                ..Recurrence::default()
            });
            if n % 120 == 0 {
                let week = |at: jiff::civil::DateTime| at.checked_add(7.days()).unwrap();
                let mut moved = event.clone();
                moved.id = EventId::generate();
                moved.recurrence = None;
                moved.time = time(
                    week(start).checked_add(1.hour()).unwrap(),
                    week(end).checked_add(1.hour()).unwrap(),
                );
                let zone = jiff::tz::TimeZone::get(NEW_YORK).unwrap();
                moved.override_of = Some(OverrideOf {
                    series_id: event.id.clone(),
                    key: OccurrenceKey::Instant(to_instant(week(start), &zone).unwrap()),
                });
                events.push(moved);
            }
        }
        events.push(event);
    }
    events
}

#[test]
#[ignore = "a measurement; see the file's documentation"]
fn six_weeks_of_twenty_thousand_events_draw_quickly() {
    let dir = std::env::temp_dir().join(format!("daze-speed-{}", CalendarId::generate()));
    std::fs::create_dir(&dir).unwrap();
    let store = Store::open(dir.join("daze.db")).unwrap();
    let mut calendar = Bench::new().engine.calendars().unwrap().remove(0);
    calendar.id = "own".into();
    store.upsert_calendar(&calendar).unwrap();
    store
        .replace_calendar_events(&calendar.id, &events(&calendar.id))
        .unwrap();
    let bench = Bench::with_store(store);

    let window = Window::new(at("2027-03-01T00:00:00Z"), at("2027-04-12T00:00:00Z"));
    let shown = bench.engine.occurrences(window).unwrap().len();
    let draw = median(|| {
        bench.engine.occurrences(window).unwrap();
    });
    let (from, to) = (at("2027-03-01T00:00:00Z"), at("2027-03-08T00:00:00Z"));
    let planned = bench.engine.pending_alerts(from, to, 10_000).unwrap().len();
    let plan = median(|| {
        bench.engine.pending_alerts(from, to, 64).unwrap();
    });
    let search = |query: &str| {
        let now = at("2027-03-01T00:00:00Z");
        let found = || bench.engine.search_events(query, now, 100_000).unwrap();
        (found().len(), median(|| drop(found())))
    };
    let (few, narrow) = search("event 123");
    let (all, broad) = search("e");
    println!("occurrences: {shown} in {draw:?}; alerts for a week: {planned} in {plan:?}");
    println!("search: {few} found in {narrow:?}, {all} in {broad:?}");
    let _ = std::fs::remove_dir_all(&dir);
    if !cfg!(debug_assertions) {
        assert!(draw < Duration::from_millis(20), "{draw:?}");
    }
}

#[test]
#[ignore = "a measurement; see the file's documentation"]
fn six_weeks_of_four_thousand_icloud_events_draw_quickly() {
    use daze_core::platform::SystemCalendarStore;
    use engine_support::system::*;

    // 3,400 events, one in fifteen of them a weekly series.
    let (bench, system) = icloud_bench();
    let first = date(2027, 3, 1).at(0, 0, 0, 0);
    for n in 0..3_400_i64 {
        let start = first
            .checked_add((n % 42).days().hours(n % 10 + 8))
            .unwrap();
        let end = start.checked_add(45.minutes()).unwrap();
        let title = format!("Event {n}");
        let mut event = system_event(
            "work",
            &format!("id-{n}"),
            &title,
            &start.to_string(),
            &end.to_string(),
        );
        event.notes = Some("Bring the samples and the plan for next quarter. ".repeat(8));
        if n % 15 == 0 {
            event = repeating(event, weekly_rule());
        }
        system.add(event);
    }
    let window = Window::new(at("2027-03-01T00:00:00Z"), at("2027-04-12T00:00:00Z"));
    let shown = bench.engine.occurrences(window).unwrap().len();
    let reads = system.reads();
    let cached = median(|| {
        bench.engine.occurrences(window).unwrap();
    });
    assert_eq!(
        system.reads(),
        reads,
        "a repeated query comes from the cache"
    );
    let (from, to) = (at("2027-03-01T00:00:00Z"), at("2027-03-08T00:00:00Z"));
    let plan = median(|| {
        bench.engine.pending_alerts(from, to, 64).unwrap();
    });
    let mut bridge = Duration::ZERO;
    let mut after_change = Duration::ZERO;
    for _ in 0..10 {
        let start = Instant::now();
        system
            .occurrences(
                &["home".to_string(), "work".to_string()],
                at("2027-02-22T00:00:00Z"),
                at("2027-04-19T00:00:00Z"),
            )
            .unwrap();
        bridge += start.elapsed();
        bench.engine.system_calendars_changed().unwrap();
        let start = Instant::now();
        bench.engine.occurrences(window).unwrap();
        after_change += start.elapsed();
    }
    println!(
        "iCloud occurrences: {shown} in {cached:?} cached, {:?} after a change (of which the \
         fake store takes about {:?}); alerts for a week in {plan:?}",
        after_change / 10,
        bridge / 10
    );
    if !cfg!(debug_assertions) {
        assert!(cached < Duration::from_millis(8), "{cached:?}");
    }
}
