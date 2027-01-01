//! Unit tests for the mirroring planner.

use std::collections::{HashMap, HashSet};

use daze_core::mirroring::copies::{Copy, Reach, Source, copies_of};
use daze_core::mirroring::plan::{Action, Existing, Memory, Plan, Settings, plan};
use daze_core::mirroring::{mark, uid};
use daze_core::model::*;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

const NEW_YORK: &str = "America/New_York";

fn zone() -> TimeZone {
    TimeZone::get(NEW_YORK).unwrap()
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn rule() -> MirroringRule {
    let end = |id: &str| MirroredCalendar {
        id: Some(id.into()),
        name: id.into(),
    };
    MirroringRule {
        id: "rule".into(),
        name: None,
        enabled: true,
        source: end("work"),
        destination: end("shared"),
        options: MirroringOptions::default(),
        synced: true,
    }
}

/// One-hour event starting at 09:00 America/New_York.
fn event(uid: &str, day: &str) -> Event {
    let time = |hour: &str| format!("{day}T{hour}:00").parse().unwrap();
    let time = EventTime::Timed {
        start: time("09"),
        start_zone: Zone::named(NEW_YORK),
        end: time("10"),
        end_zone: Zone::named(NEW_YORK),
    };
    let mut event = Event::new("work".into(), uid, time);
    event.uid = uid.into();
    event
}

fn weekly(uid: &str, day: &str) -> Event {
    let mut event = event(uid, day);
    event.recurrence = Some(Recurrence {
        rules: vec!["FREQ=WEEKLY".into()],
        ..Recurrence::default()
    });
    event
}

/// In-memory destination calendar and local planner memory harness.
struct World {
    sources: Vec<Source>,
    unread: HashSet<String>,
    there: Vec<Existing>,
    memories: HashMap<String, Memory>,
    now: Timestamp,
    is_doubtful: bool,
    /// Simulates provider-side normalization on written events.
    normalize: fn(&mut Event),
}

impl World {
    fn new(sources: Vec<Event>) -> Self {
        Self {
            sources: sources.into_iter().map(whole).collect(),
            unread: HashSet::new(),
            there: Vec::new(),
            memories: HashMap::new(),
            now: at("2027-01-01T12:00:00Z"),
            is_doubtful: false,
            normalize: |_| {},
        }
    }

    fn copies(&self) -> Vec<Copy> {
        let day = |days: i64| {
            let time = SignedDuration::from_hours(days * 24);
            self.now.checked_add(time).unwrap()
        };
        let reach = Reach {
            due: Window::new(day(-14), day(56)),
            kept: Window::new(day(-16), day(58)),
        };
        let copies = self.sources.iter().flat_map(|source| {
            copies_of(&rule(), &"shared".into(), source, reach, &zone()).unwrap()
        });
        copies.collect()
    }

    fn plan(&self) -> Plan {
        let zone = zone();
        let day = |days: i64| {
            let time = SignedDuration::from_hours(days * 24);
            self.now.checked_add(time).unwrap()
        };
        let settings = Settings {
            now: self.now,
            due: Window::new(day(-14), day(56)),
            zone: &zone,
            anchor: None,
            patience: SignedDuration::from_mins(10),
            is_doubtful: self.is_doubtful,
        };
        let there = self.there.clone();
        plan(
            self.copies(),
            &self.unread,
            there,
            Vec::new(),
            &self.memories,
            &settings,
        )
    }

    /// Executes the current plan and returns the number of write steps.
    fn run(&mut self) -> usize {
        let plan = self.plan();
        for (source, memory) in plan.memories() {
            match memory {
                Some(memory) => self.memories.insert(source.clone(), memory.clone()),
                None => self.memories.remove(source),
            };
        }
        let written = plan.steps.len();
        for step in plan.steps {
            match step.action {
                Action::Create(mut event) => {
                    event.uid = uid(&rule().id, event.mirror.as_ref().unwrap(), 0);
                    event.id = event.uid.as_str().into();
                    (self.normalize)(&mut event);
                    self.there.push(existing(event));
                }
                Action::Update { before, mut after } => {
                    (self.normalize)(&mut after);
                    self.there.retain(|one| one.event.id != before.event.id);
                    self.there.push(existing(after));
                }
                Action::Delete(before) => {
                    self.there.retain(|one| one.event.id != before.event.id);
                }
            }
        }
        written
    }

    fn pass(&mut self, minutes: i64) {
        self.now = self
            .now
            .checked_add(SignedDuration::from_mins(minutes))
            .unwrap();
    }
}

fn whole(event: Event) -> Source {
    Source {
        event,
        overrides: Vec::new(),
        known: None,
    }
}

fn existing(event: Event) -> Existing {
    Existing {
        event,
        overrides: Vec::new(),
        is_unsent: false,
    }
}

#[test]
fn what_the_destination_makes_of_a_copy_is_accepted_once() {
    let mut world = World::new(vec![event("a", "2027-01-05")]);
    world.normalize = |event| event.title = event.title.to_uppercase();
    assert_eq!(world.run(), 1);
    for _ in 0..4 {
        assert_eq!(world.run(), 0);
        world.pass(60);
    }
    // Subsequent external edits are still detected and reverted.
    world.there[0].event.title = "Mine".into();
    assert_eq!(world.run(), 0);
    world.pass(11);
    assert_eq!(world.run(), 1);
    assert_eq!(world.there[0].event.title, "BUSY");
}

#[test]
fn undoing_the_same_thing_over_and_over_gets_slower() {
    let mut world = World::new(vec![event("a", "2027-01-20")]);
    world.run();
    world.run();
    let mut writes = 0;
    // Simulate an external actor deleting the copy on every tick.
    for _ in 0..12 * 60 {
        world.there.clear();
        writes += world.run();
        world.run();
        world.pass(1);
    }
    assert!((2..=7).contains(&writes), "{writes}");
}

#[test]
fn a_copy_that_this_device_knows_nothing_about_is_given_time() {
    let mut world = World::new(vec![]);
    let mut stray = event("a", "2027-01-05");
    let mark = mark(&rule().id, "a", None);
    stray.uid = uid(&rule().id, &mark, 0);
    stray.mirror = Some(mark);
    world.there.push(existing(stray));
    let plan = world.plan();
    assert!(plan.steps.is_empty());
    assert_eq!(plan.again_at, Some(at("2027-01-01T12:10:00Z")));
    world.run();
    world.pass(9);
    assert_eq!(world.run(), 0);
    world.pass(2);
    assert_eq!(world.run(), 1);
    assert!(world.there.is_empty());
}

#[test]
fn copies_of_events_that_could_not_be_read_are_left_alone() {
    let mut world = World::new(vec![event("a", "2027-01-05"), event("b", "2027-01-06")]);
    world.run();
    world.sources.clear();
    world.unread.insert(mark(&rule().id, "a", None).source);
    assert_eq!(world.run(), 1);
    let left = &world.there[0].event;
    assert_eq!(left.mirror, Some(mark(&rule().id, "a", None)));
}

#[test]
fn of_two_copies_of_one_event_every_device_keeps_the_same() {
    let mut world = World::new(vec![event("a", "2027-01-05")]);
    world.run();
    let mut second = world.there[0].clone();
    second.event.uid = uid(&rule().id, second.event.mirror.as_ref().unwrap(), 1);
    second.event.id = second.event.uid.as_str().into();
    let first = world.there[0].event.id.clone();
    for order in [[0, 1], [1, 0]] {
        let both = [world.there[0].clone(), second.clone()];
        let mut other = World::new(vec![event("a", "2027-01-05")]);
        other.there = order.iter().map(|&at: &usize| both[at].clone()).collect();
        other.run();
        assert_eq!(other.there.len(), 1);
        assert_eq!(other.there[0].event.id, first);
    }
}

#[test]
fn a_copy_that_lost_its_mark_gets_it_back() {
    let mut world = World::new(vec![event("a", "2027-01-05")]);
    world.run();
    world.run();
    world.there[0].event.mirror = None;
    world.run();
    world.pass(11);
    world.run();
    assert_eq!(world.there.len(), 1);
    assert!(world.there[0].event.mirror.is_some());
}

#[test]
fn the_soonest_copies_are_written_first() {
    let days = ["2027-01-20", "2027-01-05", "2027-01-12"];
    let sources = days.iter().map(|day| event(day, day)).collect();
    let mut plan = World::new(sources).plan();
    assert!(plan.limit(2));
    let titles: Vec<String> = plan
        .steps
        .iter()
        .map(|step| match &step.action {
            Action::Create(event) => format!("{:?}", event.time),
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(titles[0].contains("2027-01-05") && titles[1].contains("2027-01-12"));
    // Truncated step has no memory recorded so it will be planned again.
    assert_eq!(plan.memories().count(), 2);
}

#[test]
fn an_edit_on_its_way_is_not_queued_twice() {
    let mut world = World::new(vec![event("a", "2027-01-05")]);
    world.run();
    world.there[0].is_unsent = true;
    world.there[0].event.title = "Not there yet".into();
    assert_eq!(world.run(), 0);
    world.pass(60);
    assert_eq!(world.run(), 0);
}

#[test]
fn devices_in_different_zones_agree_on_the_edge_of_the_window() {
    // Event ended before the active window but inside the retention buffer.
    let mut world = World::new(vec![event("a", "2026-12-17")]);
    assert_eq!(
        world.run(),
        0,
        "event before active window should not be created"
    );
    world.now = at("2026-12-20T12:00:00Z");
    assert_eq!(world.run(), 1);
    world.now = at("2027-01-01T12:00:00Z");
    assert_eq!(world.run(), 0, "historical copy should not be deleted");
    assert_eq!(world.there.len(), 1);
}

#[test]
fn a_series_read_a_span_at_a_time_keeps_the_exclusions_it_had() {
    let monday = |day: &str| -> OccurrenceKey { format!("{day}T140000Z").parse().unwrap() };
    let read = |now: &str, excluded: &[&str]| {
        let mut series = weekly("a", "2027-01-04");
        let gone = excluded.iter().map(|day| monday(day)).collect();
        series.recurrence.as_mut().unwrap().excluded_dates = gone;
        Source {
            event: series,
            overrides: Vec::new(),
            known: Some(Window::new(
                at(now)
                    .checked_sub(SignedDuration::from_hours(16 * 24))
                    .unwrap(),
                at("2027-12-31T00:00:00Z"),
            )),
        }
    };
    let mut world = World::new(vec![]);
    let (first, later) = ("2027-01-05T12:00:00Z", "2027-02-05T12:00:00Z");
    world.now = at(first);
    world.sources = vec![read(first, &["20270111", "20270125"])];
    assert_eq!(world.run(), 1);
    // One month later, the first date is outside the read window and the second was restored.
    world.now = at(later);
    world.sources = vec![read(later, &[])];
    assert_eq!(world.run(), 1);
    let copy = world.there[0].event.recurrence.as_ref().unwrap();
    assert_eq!(copy.excluded_dates, [monday("20270111")]);
    assert_eq!(world.run(), 0);
}

#[test]
fn an_empty_source_that_may_still_be_loading_deletes_nothing_at_first() {
    let mut world = World::new(vec![event("a", "2027-01-05")]);
    world.run();
    world.run();
    let sources = std::mem::take(&mut world.sources);
    world.is_doubtful = true;
    assert_eq!(world.run(), 0);
    world.pass(5);
    // Source finished loading before patience elapsed.
    world.sources = sources;
    world.is_doubtful = false;
    assert_eq!(world.run(), 0);
    assert_eq!(world.there.len(), 1);
}

#[test]
fn an_occurrence_key_far_from_the_rule_does_not_stop_the_others() {
    let mut series = weekly("a", "2027-01-04");
    let mut odd = event("a", "2027-01-06");
    odd.override_of = Some(OverrideOf {
        series_id: "a".into(),
        key: "20270106T030000Z".parse().unwrap(),
    });
    series.uid = "a".into();
    let source = Source {
        event: series,
        overrides: vec![odd],
        known: None,
    };
    let mut world = World::new(vec![event("b", "2027-01-08")]);
    world.sources.push(source);
    assert_eq!(world.run(), 3);
    assert_eq!(world.run(), 0);
}
