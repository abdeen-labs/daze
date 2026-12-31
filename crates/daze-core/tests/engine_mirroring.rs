//! Integration tests for local mirroring rules.

mod engine_support;

use daze_core::engine::{CalendarPatch, MirroringDraft, MirroringRuleItem, MirroringWait};
use daze_core::model::*;
use daze_core::platform::{SystemAccess, SystemCalendar};
use daze_core::recur::EditScope;
use daze_core::store::Store;
use daze_core::{Error, Result};
use jiff::SignedDuration;

use engine_support::system::{
    FakeSystem, icloud_bench, ny, repeating, system_calendar, system_event, weekly_rule,
};
use engine_support::{Bench, all_day, at, before, timed, timed_in, wait};

const TUESDAY: &str = "2027-01-05T09:00";
const THIS: EditScope = EditScope::ThisEvent;
const FOLLOWING: EditScope = EditScope::ThisAndFollowing;
const ALL: EditScope = EditScope::AllEvents;

/// Test fixture with local "Work" (source) and "Shared" (destination) calendars.
struct Two {
    bench: Bench,
    work: CalendarId,
    shared: CalendarId,
}

impl std::ops::Deref for Two {
    type Target = Bench;

    fn deref(&self) -> &Bench {
        &self.bench
    }
}

fn draft(source: &CalendarId, destination: &CalendarId) -> MirroringDraft {
    MirroringDraft {
        id: None,
        name: None,
        enabled: true,
        source: source.clone(),
        destination: destination.clone(),
        options: MirroringOptions::default(),
    }
}

impl Two {
    fn new() -> Self {
        let bench = Bench::new();
        let work = bench.personal();
        let shared = bench
            .engine
            .create_local_calendar("Shared", "#336699")
            .unwrap()
            .id;
        Self {
            bench,
            work,
            shared,
        }
    }

    /// Creates a fixture with an active rule and mirrored copies visible.
    fn mirroring(options: MirroringOptions) -> Self {
        let two = Self::new();
        two.engine.set_shows_mirrored_copies(true).unwrap();
        two.save(MirroringDraft {
            options,
            ..draft(&two.work, &two.shared)
        })
        .unwrap();
        two
    }

    fn save(&self, draft: MirroringDraft) -> Result<MirroringRuleId> {
        self.engine.save_mirroring_rule(&draft)
    }

    fn rule(&self) -> MirroringRuleItem {
        self.engine.mirroring_rules().unwrap().remove(0)
    }

    fn change(&self, change: impl FnOnce(&mut MirroringOptions)) {
        let mut options = self.rule().rule.options;
        change(&mut options);
        self.save(MirroringDraft {
            id: Some(self.rule().rule.id),
            options,
            ..draft(&self.work, &self.shared)
        })
        .unwrap();
        self.mirror();
    }

    fn show_work(&self, visible: bool) {
        let patch = CalendarPatch {
            visible: Some(visible),
            ..CalendarPatch::default()
        };
        self.engine.update_calendar(&self.work, &patch).unwrap();
    }

    /// Runs mirroring twice and asserts the second run is a no-op.
    fn mirror(&self) {
        mirror(&self.bench);
    }

    fn copies(&self, from: &str, to: &str) -> Vec<String> {
        in_calendar(&self.bench, &self.shared, from, to)
    }

    fn january(&self) -> Vec<String> {
        self.copies("2027-01-01", "2027-02-01")
    }

    fn add_to(&self, calendar: &CalendarId, title: &str, start: &str, end: &str) -> EventId {
        let mut draft = self.draft(title, timed(start, end));
        draft.calendar_id = calendar.clone();
        self.engine.save_event(&draft, ALL).unwrap()
    }

    /// Finds the single occurrence in `calendar` starting at `start` (America/New_York).
    fn at(&self, calendar: &CalendarId, start: &str) -> (EventId, OccurrenceKey) {
        let mut found = self.show("2027-01-01", "2027-06-01");
        found.retain(|one| {
            one.calendar_id == *calendar
                && engine_support::local(one.start, engine_support::NEW_YORK) == start
        });
        assert_eq!(found.len(), 1, "occurrences at {start}");
        let found = found.remove(0);
        (found.event_id, found.key)
    }

    fn edit(
        &self,
        start: &str,
        scope: EditScope,
        change: impl FnOnce(&mut daze_core::engine::EventDraft),
    ) {
        let (event, key) = self.at(&self.work, start);
        let mut draft = self.engine.draft_for_editing(&event, &key).unwrap();
        change(&mut draft);
        self.engine.save_event(&draft, scope).unwrap();
    }

    fn delete(&self, start: &str, scope: EditScope) {
        let (event, key) = self.at(&self.work, start);
        self.engine.delete_event(&event, &key, scope).unwrap();
    }

    fn copy_at(&self, start: &str) -> Event {
        let (event, key) = self.at(&self.shared, start);
        self.engine.event_detail(&event, &key).unwrap().event
    }
}

fn mirror(bench: &Bench) {
    let recorder = bench.listen();
    wait(bench.engine.run_mirroring()).unwrap();
    recorder.take();
    wait(bench.engine.run_mirroring()).unwrap();
    assert_eq!(recorder.take(), [], "second mirroring run was not a no-op");
}

fn in_calendar(bench: &Bench, calendar: &CalendarId, from: &str, to: &str) -> Vec<String> {
    let mut shown = bench.show(from, to);
    shown.retain(|one| one.calendar_id == *calendar);
    shown
        .iter()
        .map(|one| {
            let start = engine_support::local(one.start, engine_support::NEW_YORK);
            format!("{start} {}", one.title)
        })
        .collect()
}

#[test]
fn a_copy_shows_the_time_and_nothing_else() {
    let two = Two::mirroring(MirroringOptions::default());
    let mut draft = two.draft("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    draft.location = Some("5 Main Street".into());
    draft.notes = Some("Tooth 14".into());
    draft.url = Some("https://dentist.example.com".into());
    draft.color = Some("#ff0000".into());
    two.engine.save_event(&draft, ALL).unwrap();
    two.mirror();

    let copy = two.copy_at(TUESDAY);
    assert_eq!(copy.title, "Busy");
    assert_eq!(copy.time, timed(TUESDAY, "2027-01-05T10:00"));
    assert_eq!((copy.location, copy.notes), (None, None));
    assert_eq!((copy.url, copy.color), (None, None));
    assert!(!format!("{:?}{:?}{}", copy.id, copy.mirror, copy.uid).contains(two.work.as_str()));
}

#[test]
fn changed_options_reach_the_copies_that_are_there() {
    let two = Two::mirroring(MirroringOptions::default());
    let mut draft = two.draft("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    draft.location = Some("5 Main Street".into());
    draft.notes = Some("Tooth 14".into());
    two.engine.save_event(&draft, ALL).unwrap();
    two.mirror();
    let first = two.copy_at(TUESDAY);

    two.change(|options| {
        options.title = MirrorTitle::Original;
        options.location = true;
        options.notes = true;
    });
    let copy = two.copy_at(TUESDAY);
    assert_eq!(copy.id, first.id);
    assert_eq!(copy.title, "Dentist");
    assert_eq!(copy.location.as_deref(), Some("5 Main Street"));
    assert_eq!(copy.notes.as_deref(), Some("Tooth 14"));

    two.change(|options| {
        options.title = MirrorTitle::Text(" Away ".into());
        options.location = false;
        options.notes = false;
    });
    let copy = two.copy_at(TUESDAY);
    assert_eq!(copy.title, "Away");
    assert_eq!((copy.location, copy.notes), (None, None));
}

#[test]
fn copies_follow_their_events() {
    let two = Two::mirroring(MirroringOptions::default());
    two.add("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    two.mirror();
    two.edit(TUESDAY, THIS, |draft| {
        draft.time = timed("2027-01-06T11:00", "2027-01-06T12:00");
    });
    two.mirror();
    assert_eq!(two.january(), ["2027-01-06T11:00 Busy"]);
    two.delete("2027-01-06T11:00", THIS);
    two.mirror();
    assert_eq!(two.january(), [""; 0]);
}

#[test]
fn an_event_that_stops_qualifying_loses_its_copy() {
    let two = Two::mirroring(MirroringOptions {
        all_day: false,
        ..MirroringOptions::default()
    });
    two.add("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    two.add("Holiday", all_day("2027-01-08", "2027-01-09"));
    two.mirror();
    assert_eq!(two.january(), ["2027-01-05T09:00 Busy"]);

    two.edit(TUESDAY, THIS, |draft| {
        draft.availability = Availability::Free
    });
    two.mirror();
    assert_eq!(two.january(), [""; 0]);
    two.change(|options| (options.free, options.all_day) = (true, true));
    assert_eq!(
        two.january(),
        ["2027-01-05T09:00 Busy", "2027-01-08T00:00 Busy"]
    );
    assert_eq!(two.copy_at(TUESDAY).availability, Availability::Free);
}

#[test]
fn a_series_is_copied_as_a_series_with_its_changed_occurrences() {
    let two = Two::mirroring(MirroringOptions {
        title: MirrorTitle::Original,
        ..MirroringOptions::default()
    });
    two.add_weekly("Standup", timed(TUESDAY, "2027-01-05T10:00"));
    two.mirror();
    assert!(two.copy_at("2027-01-19T09:00").is_series());

    two.delete("2027-01-12T09:00", THIS);
    two.edit("2027-01-19T09:00", THIS, |draft| {
        draft.time = timed("2027-01-20T15:00", "2027-01-20T16:00");
    });
    two.edit("2027-01-26T09:00", THIS, |draft| {
        draft.title = "Retro".into()
    });
    two.mirror();
    let expected = [
        "2027-01-05T09:00 Standup",
        "2027-01-20T15:00 Standup",
        "2027-01-26T09:00 Retro",
        "2027-02-02T09:00 Standup",
    ];
    assert_eq!(two.copies("2027-01-01", "2027-02-08"), expected);

    two.edit("2027-02-02T09:00", FOLLOWING, |draft| {
        draft.time = timed("2027-02-02T08:00", "2027-02-02T09:00");
    });
    two.mirror();
    let moved = two.copies("2027-02-01", "2027-02-15");
    assert_eq!(
        moved,
        ["2027-02-02T08:00 Standup", "2027-02-09T08:00 Standup"]
    );
}

#[test]
fn a_change_that_is_not_copied_leaves_the_series_whole() {
    let two = Two::mirroring(MirroringOptions::default());
    two.add_weekly("Standup", timed(TUESDAY, "2027-01-05T10:00"));
    two.mirror();
    two.edit("2027-01-12T09:00", THIS, |draft| {
        draft.title = "Retro".into()
    });
    two.mirror();
    let copy = two.copy_at("2027-01-12T09:00");
    assert!(copy.is_series());
    assert!(copy.recurrence.unwrap().excluded_dates.is_empty());
}

#[test]
fn copies_keep_the_clock_time_of_their_zone_across_daylight_saving() {
    let two = Two::mirroring(MirroringOptions {
        weeks_ahead: 20,
        ..MirroringOptions::default()
    });
    let paris = timed_in("2027-03-02T18:00", "2027-03-02T19:00", "Europe/Paris");
    two.add_weekly("Call", paris.clone());
    two.mirror();
    // New York changes on March 14, Paris on March 28.
    assert_eq!(
        two.copies("2027-03-01", "2027-04-01"),
        [
            "2027-03-02T12:00 Busy",
            "2027-03-09T12:00 Busy",
            "2027-03-16T13:00 Busy",
            "2027-03-23T13:00 Busy",
            "2027-03-30T12:00 Busy",
        ]
    );
    assert_eq!(two.copy_at("2027-03-02T12:00").time, paris);
}

#[test]
fn only_the_window_is_copied_and_older_copies_stay_as_history() {
    let two = Two::mirroring(MirroringOptions {
        weeks_ahead: 2,
        ..MirroringOptions::default()
    });
    two.add("Long ago", timed("2026-12-01T09:00", "2026-12-01T10:00"));
    two.add("Recent", timed("2026-12-22T09:00", "2026-12-22T10:00"));
    two.add("Far", timed("2027-01-26T09:00", "2027-01-26T10:00"));
    two.mirror();
    let all = || two.copies("2026-11-01", "2027-06-01");
    assert_eq!(all(), ["2026-12-22T09:00 Busy"]);

    two.set_now("2027-01-20T12:00:00Z");
    two.mirror();
    assert_eq!(all(), ["2026-12-22T09:00 Busy", "2027-01-26T09:00 Busy"]);
    two.change(|options| options.title = MirrorTitle::Original);
    assert_eq!(all(), ["2026-12-22T09:00 Busy", "2027-01-26T09:00 Far"]);
}

#[test]
fn a_series_that_ended_keeps_the_copies_of_its_past() {
    let two = Two::mirroring(MirroringOptions::default());
    two.add_weekly("Standup", timed(TUESDAY, "2027-01-05T10:00"));
    two.mirror();
    two.set_now("2027-03-01T12:00:00Z");
    two.mirror();
    two.delete("2027-01-19T09:00", FOLLOWING);
    two.mirror();
    assert_eq!(
        two.copies("2027-01-01", "2027-06-01"),
        ["2027-01-05T09:00 Busy", "2027-01-12T09:00 Busy"]
    );
}

#[test]
fn two_rules_in_opposite_directions_come_to_rest() {
    let two = Two::mirroring(MirroringOptions::default());
    two.save(draft(&two.shared, &two.work)).unwrap();
    two.add("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    two.add_to(&two.shared, "Party", "2027-01-09T20:00", "2027-01-09T21:00");
    two.mirror();
    two.mirror();
    let shown = |calendar| in_calendar(&two, calendar, "2027-01-01", "2027-02-01");
    assert_eq!(
        shown(&two.work),
        ["2027-01-05T09:00 Dentist", "2027-01-09T20:00 Busy"]
    );
    assert_eq!(
        shown(&two.shared),
        ["2027-01-05T09:00 Busy", "2027-01-09T20:00 Party"]
    );
}

#[test]
fn a_copy_is_not_copied_onward() {
    let two = Two::mirroring(MirroringOptions::default());
    let third = two
        .engine
        .create_local_calendar("Third", "#112233")
        .unwrap()
        .id;
    two.save(draft(&two.shared, &third)).unwrap();
    two.add_weekly("Standup", timed(TUESDAY, "2027-01-05T10:00"));
    two.mirror();
    two.mirror();
    assert_eq!(two.january().len(), 4);
    assert_eq!(
        in_calendar(&two, &third, "2027-01-01", "2027-02-01"),
        [""; 0]
    );
}

#[test]
fn copies_never_alert() {
    let two = Two::new();
    two.engine
        .set_app_alert_defaults(&AlertDefaults {
            timed: vec![before(10)],
            all_day: vec![before(60)],
        })
        .unwrap();
    let everything = AlertRule {
        id: RuleId::from(""),
        name: "Everything".into(),
        priority: 0,
        enabled: true,
        calendars: None,
        conditions: Vec::new(),
        action: RuleAction::Add,
        alerts: vec![before(5)],
    };
    two.engine.save_alert_rule(everything).unwrap();
    two.save(draft(&two.work, &two.shared)).unwrap();
    two.add_weekly("Standup", timed(TUESDAY, "2027-01-05T10:00"));
    two.add("Holiday", all_day("2027-01-08", "2027-01-09"));
    two.mirror();
    let pending = two.pending("2027-01-01T12:00:00Z", "2027-01-20T00:00:00Z");
    assert!(!pending.is_empty());
    assert!(pending.iter().all(|alert| alert.calendar_id == two.work));
}

/// Builds a sealed mirrored copy for `source` under `rule`.
fn copy_of(rule: &MirroringRuleId, destination: &CalendarId, source: &str) -> Event {
    let mut copy = Event::new(
        destination.clone(),
        "Busy",
        timed(TUESDAY, "2027-01-05T10:00"),
    );
    let mark = daze_core::mirroring::mark(rule, source, None);
    copy.uid = daze_core::mirroring::uid(rule, &mark, 0);
    copy.id = EventId::for_provider(destination, &copy.uid);
    copy.alerts = EventAlerts::Custom(Vec::new());
    copy.mirror = Some(mark);
    copy
}

#[test]
fn an_event_that_claims_to_be_a_copy_is_shown_and_alerts() {
    let two = Two::new();
    let rule = two.save(draft(&two.work, &two.shared)).unwrap();
    two.engine
        .set_app_alert_defaults(&AlertDefaults {
            timed: vec![before(10)],
            all_day: Vec::new(),
        })
        .unwrap();
    // External sender reusing a copy UID or forging a copy-shaped UID.
    let seen = copy_of(&rule, &two.shared, "dentist").uid;
    let made_up = format!("mirrored{}", "0".repeat(70));
    let feed: String = [&seen, &made_up]
        .iter()
        .map(|uid| {
            format!(
                "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20270101T000000Z\r\n\
                 DTSTART:20270105T140000Z\r\nDTEND:20270105T150000Z\r\nSUMMARY:Hearing\r\n\
                 END:VEVENT\r\n"
            )
        })
        .collect();
    two.fetcher.feed(&format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\n{feed}END:VCALENDAR\r\n"
    ));
    let link = two.subscribe(Some("Court")).unwrap().id;
    two.mirror();
    assert_eq!(
        in_calendar(&two, &link, "2027-01-05", "2027-01-06"),
        ["2027-01-05T09:00 Hearing"; 2]
    );
    let pending = two.pending("2027-01-05T13:00:00Z", "2027-01-05T14:00:00Z");
    assert_eq!(pending.len(), 2);
    let found = two
        .engine
        .search_events("Hearing", at("2027-01-01T12:00:00Z"), 10);
    assert_eq!(found.unwrap().len(), 2);
}

#[test]
fn copies_count_as_copies_once_their_rule_is_here_and_only_in_its_calendar() {
    let path = std::env::temp_dir().join(format!("daze-marks-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let bench = Bench::with_store(Store::open(&path).unwrap());
    let work = bench.personal();
    let create = |name| bench.engine.create_local_calendar(name, "#336699").unwrap();
    let (shared, other) = (create("Shared").id, create("Other").id);
    let end = |id: &CalendarId| MirroredCalendar {
        id: Some(id.clone()),
        name: "x".into(),
    };
    let rule = MirroringRule {
        id: "from-another-device".into(),
        name: None,
        enabled: true,
        source: end(&work),
        destination: end(&shared),
        options: MirroringOptions::default(),
    };
    let store = Store::open(&path).unwrap();
    // Copy marker paired with a seal signed by a different rule.
    let mut forged = copy_of(&rule.id, &shared, "dentist");
    let seal = copy_of(&"another-rule".into(), &shared, "dentist").uid;
    let own = forged.uid.len() - 26;
    forged.uid = format!("{}{}", &forged.uid[..own], &seal[seal.len() - 26..]);
    forged.id = EventId::for_provider(&shared, &forged.uid);
    for event in [
        copy_of(&rule.id, &shared, "dentist"),
        copy_of(&rule.id, &other, "dentist"),
        forged,
    ] {
        store.upsert_event(&event).unwrap();
    }
    let shown = |calendar: &CalendarId| {
        let found = bench.show("2027-01-05", "2027-01-06");
        let found = found.iter().filter(|one| one.calendar_id == *calendar);
        found.map(|one| one.can_edit).collect::<Vec<_>>()
    };
    assert_eq!((shown(&shared), shown(&other)), (vec![true; 2], vec![true]));
    store.upsert_mirroring_rule(&rule).unwrap();
    assert_eq!((shown(&shared), shown(&other)), (vec![true], vec![true]));
    bench.engine.set_shows_mirrored_copies(true).unwrap();
    let mut both = shown(&shared);
    both.sort_unstable();
    assert_eq!(both, [false, true]);
    // With no source events, the rule only deletes its own verified copy.
    wait(bench.engine.run_mirroring()).unwrap();
    bench.pass(SignedDuration::from_mins(11));
    wait(bench.engine.run_mirroring()).unwrap();
    assert_eq!((shown(&shared), shown(&other)), (vec![true], vec![true]));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn copies_show_only_without_their_source() {
    let two = Two::new();
    let rule = two.save(draft(&two.work, &two.shared)).unwrap();
    two.add_weekly("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    two.mirror();
    let found = |text: &str| {
        let found = two
            .engine
            .search_events(text, at("2027-01-01T12:00:00Z"), 10);
        found.unwrap().len()
    };
    assert_eq!(two.january(), [""; 0]);
    assert_eq!(found("Busy"), 0);

    two.show_work(false);
    assert_eq!(two.january().len(), 4);
    assert!(found("Busy") > 0);
    two.show_work(true);
    two.engine.set_shows_mirrored_copies(true).unwrap();
    assert_eq!(two.january().len(), 4);
    two.engine.set_shows_mirrored_copies(false).unwrap();
    assert_eq!(two.january(), [""; 0]);
    // After deleting the rule, kept copies are treated as regular events.
    two.engine.delete_mirroring_rule(&rule, true).unwrap();
    assert_eq!(two.january().len(), 4);
}

#[test]
fn a_copy_cannot_be_edited_and_says_where_it_came_from() {
    let two = Two::mirroring(MirroringOptions::default());
    two.add_weekly("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    two.mirror();
    let (event, key) = two.at(&two.shared, "2027-01-12T09:00");
    let detail = two.engine.event_detail(&event, &key).unwrap();
    assert!(!detail.can_edit);
    assert_eq!(
        detail.mirrored_from,
        Some(two.calendar(&two.work).name.clone())
    );
    let shown = two.show("2027-01-12", "2027-01-13");
    let copy = shown.iter().find(|one| one.calendar_id == two.shared);
    assert!(!copy.unwrap().can_edit);

    let refused = |result: Result<()>| assert!(matches!(result, Err(Error::ReadOnly(_))));
    refused(two.engine.draft_for_editing(&event, &key).map(|_| ()));
    refused(two.engine.delete_event(&event, &key, ALL));
    refused(
        two.engine
            .shift_occurrence(&event, &key, 60, 60, THIS)
            .map(|_| ()),
    );
    let (source, source_key) = two.at(&two.work, "2027-01-12T09:00");
    let mut draft = two.engine.draft_for_editing(&source, &source_key).unwrap();
    (draft.event_id, draft.key) = (Some(event), Some(key));
    refused(two.engine.save_event(&draft, ALL).map(|_| ()));
}

#[test]
fn turning_a_rule_off_leaves_its_copies_alone() {
    let two = Two::mirroring(MirroringOptions::default());
    two.add("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    two.mirror();
    let rule = two.rule().rule.id;
    two.engine.set_mirroring_rule_enabled(&rule, false).unwrap();
    two.delete(TUESDAY, THIS);
    two.mirror();
    assert_eq!(two.january(), ["2027-01-05T09:00 Busy"]);
    two.engine.set_mirroring_rule_enabled(&rule, true).unwrap();
    two.mirror();
    assert_eq!(two.january(), [""; 0]);
}

#[test]
fn deleting_a_rule_deletes_its_copies_or_makes_them_ordinary_events() {
    for keep in [false, true] {
        let two = Two::mirroring(MirroringOptions::default());
        two.add_weekly("Standup", timed(TUESDAY, "2027-01-05T10:00"));
        two.add_to(&two.shared, "Party", "2027-01-09T20:00", "2027-01-09T21:00");
        two.mirror();
        let rule = two.rule().rule.id;
        two.engine.delete_mirroring_rule(&rule, keep).unwrap();
        two.mirror();
        assert!(two.engine.mirroring_rules().unwrap().is_empty());
        if keep {
            assert_eq!(two.january().len(), 5);
            let (event, key) = two.at(&two.shared, "2027-01-12T09:00");
            let detail = two.engine.event_detail(&event, &key).unwrap();
            assert!(detail.mirrored_from.is_none() && detail.can_edit);
            two.engine.delete_event(&event, &key, THIS).unwrap();
            assert_eq!(two.january().len(), 4);
        } else {
            assert_eq!(two.january(), ["2027-01-09T20:00 Party"]);
        }
    }
}

#[test]
fn a_rule_that_makes_no_sense_is_refused() {
    let two = Two::mirroring(MirroringOptions::default());
    let feed = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nEND:VCALENDAR\r\n";
    two.fetcher.feed(feed);
    let link = two.subscribe(None).unwrap().id;
    let good = draft(&two.shared, &two.work);
    let with = |change: fn(&mut MirroringOptions)| {
        let mut draft = good.clone();
        change(&mut draft.options);
        draft
    };
    for bad in [
        draft(&two.work, &two.work),
        draft(&two.work, &link),
        draft(&two.work, &two.shared),
        draft(&two.work, &CalendarId::from("missing")),
        with(|options| options.weeks_ahead = 0),
        with(|options| options.weeks_ahead = 53),
        with(|options| options.title = MirrorTitle::Text("x".repeat(201))),
    ] {
        assert!(two.save(bad.clone()).is_err(), "{bad:?}");
    }
    assert_eq!(two.engine.mirroring_rules().unwrap().len(), 1);
    two.save(good).unwrap();
}

#[test]
fn a_rule_waits_while_its_link_fails_and_leaves_the_copies() {
    let bench = Bench::new();
    let feed = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:a@x\r\n\
        DTSTAMP:20270101T000000Z\r\nDTSTART:20270105T140000Z\r\nDTEND:20270105T150000Z\r\n\
        SUMMARY:Flight\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    bench.fetcher.feed(feed);
    let link = bench.subscribe(Some("Trips")).unwrap().id;
    let home = bench.personal();
    bench.engine.set_shows_mirrored_copies(true).unwrap();
    bench
        .engine
        .save_mirroring_rule(&draft(&link, &home))
        .unwrap();
    let status = || bench.engine.mirroring_rules().unwrap().remove(0).status;
    let shown = || in_calendar(&bench, &home, "2027-01-01", "2027-02-01");
    mirror(&bench);
    assert_eq!(shown(), ["2027-01-05T09:00 Busy"]);
    assert_eq!(status().waiting, None);

    bench.fetcher.answer(Err(Error::Network("offline".into())));
    let _ = wait(bench.engine.refresh_calendar(&link));
    mirror(&bench);
    let calendar = "Trips".to_string();
    assert_eq!(status().waiting, Some(MirroringWait::Failed { calendar }));
    assert_eq!(shown(), ["2027-01-05T09:00 Busy"]);

    let empty = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nEND:VCALENDAR\r\n";
    bench.fetcher.feed(empty);
    wait(bench.engine.refresh_calendar(&link)).unwrap();
    mirror(&bench);
    assert_eq!(status().waiting, None);
    assert_eq!(shown(), [""; 0]);
}

/// Configures iCloud "Work" as source and the local calendar as destination.
fn from_icloud(system: &FakeSystem, bench: &Bench) -> CalendarId {
    system.add(repeating(
        system_event("work", "standup", "Standup", TUESDAY, "2027-01-05T10:00"),
        weekly_rule(),
    ));
    system.add(system_event(
        "work",
        "dentist",
        "Dentist",
        "2027-01-07T15:00",
        "2027-01-07T16:00",
    ));
    let calendars = bench.engine.calendars().unwrap();
    let id = |is: &dyn Fn(&Calendar) -> bool| calendars.iter().find(|c| is(c)).unwrap().id.clone();
    let work = id(&|c| c.source == SourceKind::ICloud && c.name == "Work");
    let home = id(&|c| c.source == SourceKind::Local);
    bench.engine.set_shows_mirrored_copies(true).unwrap();
    bench
        .engine
        .save_mirroring_rule(&draft(&work, &home))
        .unwrap();
    home
}

#[test]
fn icloud_events_are_copied_as_a_whole() {
    let (bench, system) = icloud_bench();
    let home = from_icloud(&system, &bench);
    mirror(&bench);
    let shown = || in_calendar(&bench, &home, "2027-01-01", "2027-02-01");
    assert_eq!(
        shown(),
        [
            "2027-01-05T09:00 Busy",
            "2027-01-07T15:00 Busy",
            "2027-01-12T09:00 Busy",
            "2027-01-19T09:00 Busy",
            "2027-01-26T09:00 Busy",
        ]
    );
    assert!(shown_event(&bench, &home, "2027-01-19T09:00").is_series());

    system.detach("standup", "2027-01-12T09:00", |event| {
        event.reference.start = ny("2027-01-13T11:00");
        event.reference.end = ny("2027-01-13T12:00");
    });
    system.delete("dentist");
    bench.engine.system_calendars_changed().unwrap();
    mirror(&bench);
    assert_eq!(
        shown(),
        [
            "2027-01-05T09:00 Busy",
            "2027-01-13T11:00 Busy",
            "2027-01-19T09:00 Busy",
            "2027-01-26T09:00 Busy",
        ]
    );
    assert!(system.take_edits().is_empty() && system.take_removals().is_empty());
}

fn shown_event(bench: &Bench, calendar: &CalendarId, start: &str) -> Event {
    let mut shown = bench.show("2027-01-01", "2027-02-01");
    shown.retain(|one| {
        one.calendar_id == *calendar
            && engine_support::local(one.start, engine_support::NEW_YORK) == start
    });
    let detail = bench.engine.event_detail(&shown[0].event_id, &shown[0].key);
    detail.unwrap().event
}

#[test]
fn revoked_access_to_icloud_deletes_nothing() {
    let (bench, system) = icloud_bench();
    let home = from_icloud(&system, &bench);
    mirror(&bench);
    *system.access.lock().unwrap() = SystemAccess::Denied;
    bench.engine.system_calendars_changed().unwrap();
    mirror(&bench);
    let status = bench.engine.mirroring_rules().unwrap().remove(0).status;
    let calendar = "Work".to_string();
    assert_eq!(status.waiting, Some(MirroringWait::NoAccess { calendar }));
    assert_eq!(
        in_calendar(&bench, &home, "2027-01-01", "2027-02-01").len(),
        5
    );
}

#[test]
fn an_icloud_calendar_that_turns_up_empty_is_given_time() {
    let (bench, system) = icloud_bench();
    let home = from_icloud(&system, &bench);
    mirror(&bench);
    system.delete("standup");
    system.delete("dentist");
    bench.engine.system_calendars_changed().unwrap();
    mirror(&bench);
    let shown = || in_calendar(&bench, &home, "2027-01-01", "2027-02-01").len();
    assert_eq!(shown(), 5);
    bench.pass(SignedDuration::from_mins(61));
    mirror(&bench);
    assert_eq!(shown(), 0);
}

#[test]
fn a_rule_from_another_device_does_not_trust_the_name_of_an_icloud_calendar() {
    let path = std::env::temp_dir().join(format!("daze-mirroring-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let bench = Bench::with_store(Store::open(&path).unwrap());
    let system = FakeSystem::new(vec![system_calendar("work", "Work")]);
    system.connect(&bench);
    let home = from_icloud(&system, &bench);
    let mut rule = bench.engine.mirroring_rules().unwrap().remove(0).rule;
    bench.engine.delete_mirroring_rule(&rule.id, false).unwrap();
    let work = rule.source.id.clone().unwrap();
    // Simulate a rule synced from another device.
    rule.id = "from-another-device".into();
    rule.source.name = "Work on the Mac".into();
    let store = Store::open(&path).unwrap();
    store.upsert_mirroring_rule(&rule).unwrap();

    mirror(&bench);
    let waiting = || {
        bench
            .engine
            .mirroring_rules()
            .unwrap()
            .remove(0)
            .status
            .waiting
    };
    let calendar = "Work".to_string();
    let unconfirmed = MirroringWait::Unconfirmed {
        calendar,
        id: work.clone(),
    };
    assert_eq!(waiting(), Some(unconfirmed));
    let shown = || in_calendar(&bench, &home, "2027-01-01", "2027-02-01").len();
    assert_eq!(shown(), 0);

    // Pre-existing copy should stay untouched while source is unconfirmed.
    let copy = copy_of(&rule.id, &home, "dentist");
    store.upsert_event(&copy).unwrap();
    // Editing rule options does not implicitly confirm the source calendar.
    let changed = MirroringDraft {
        id: Some(rule.id.clone()),
        ..draft(&CalendarId::from("ignored"), &home)
    };
    bench.engine.save_mirroring_rule(&changed).unwrap();
    mirror(&bench);
    assert!(waiting().is_some());
    assert_eq!(shown(), 1);

    // Until confirmed, existing copies remain visible.
    bench.engine.set_shows_mirrored_copies(false).unwrap();
    assert_eq!(shown(), 1);
    let mut found = bench.show("2027-01-05", "2027-01-06");
    found.retain(|one| one.calendar_id == home);
    let one = found.remove(0);
    let detail = bench.engine.event_detail(&one.event_id, &one.key).unwrap();
    assert_eq!(detail.mirrored_from.as_deref(), Some("Work on the Mac"));
    let listed = bench.engine.mirroring_rules().unwrap().remove(0).rule;
    assert_eq!(
        (listed.source.id, listed.source.name.as_str()),
        (None, "Work on the Mac")
    );

    // Confirming a different calendar ID must fail.
    let confirm = |id| bench.engine.confirm_mirroring_source(&rule.id, id);
    assert!(confirm(&home).is_err());
    let recorder = bench.listen();
    recorder.take();
    confirm(&work).unwrap();
    let news = recorder.take().into_iter().reduce(|all, one| all | one);
    assert!(news.is_some_and(|news| news.events && news.settings));
    assert_eq!(shown(), 0);
    bench.engine.set_shows_mirrored_copies(true).unwrap();
    mirror(&bench);
    assert_eq!(waiting(), None);
    assert_eq!(shown(), 5);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_rule_with_an_unconfirmed_source_does_not_stand_in_the_way_of_another() {
    let path = std::env::temp_dir().join(format!("daze-pairs-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let bench = Bench::with_store(Store::open(&path).unwrap());
    let system = FakeSystem::new(vec![system_calendar("work", "Work")]);
    system.connect(&bench);
    let home = from_icloud(&system, &bench);
    let mut rule = bench.engine.mirroring_rules().unwrap().remove(0).rule;
    bench.engine.delete_mirroring_rule(&rule.id, false).unwrap();
    let work = rule.source.id.clone().unwrap();
    // Sorts earlier by ID, but its source is still unconfirmed.
    rule.id = "0".into();
    let store = Store::open(&path).unwrap();
    store.upsert_mirroring_rule(&rule).unwrap();
    let own = bench.engine.save_mirroring_rule(&draft(&work, &home));
    let own = own.unwrap();
    mirror(&bench);
    let waiting = |id: &MirroringRuleId| {
        let rules = bench.engine.mirroring_rules().unwrap();
        let rule = rules.into_iter().find(|item| item.rule.id == *id);
        rule.unwrap().status.waiting
    };
    assert_eq!(waiting(&own), None);
    assert!(matches!(
        waiting(&rule.id),
        Some(MirroringWait::Unconfirmed { .. })
    ));

    bench
        .engine
        .confirm_mirroring_source(&rule.id, &work)
        .unwrap();
    mirror(&bench);
    assert_eq!(waiting(&own), Some(MirroringWait::Duplicate));
    assert_eq!(waiting(&rule.id), None);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn icloud_cannot_receive_copies() {
    let (bench, _system) = icloud_bench();
    let calendars = bench.engine.calendars().unwrap();
    let live = calendars.iter().find(|c| c.source == SourceKind::ICloud);
    let rule = draft(&bench.personal(), &live.unwrap().id);
    assert!(matches!(
        bench.engine.save_mirroring_rule(&rule),
        Err(Error::ReadOnly(_))
    ));
}

#[test]
fn a_full_calendar_is_copied_a_part_at_a_time() {
    let two = Two::mirroring(MirroringOptions::default());
    for day in 4..=8 {
        for hour in 0..12 {
            let time = |minute| format!("2027-01-{day:02}T{hour:02}:{minute:02}");
            two.add("Slot", timed(&time(0), &time(30)));
        }
    }
    wait(two.engine.run_mirroring()).unwrap();
    assert_eq!(two.january().len(), 50);
    assert!(two.rule().status.is_working);
    two.mirror();
    assert_eq!(two.january().len(), 60);
    assert!(!two.rule().status.is_working);
}

#[test]
fn rules_run_by_themselves_after_a_change() {
    let two = Two::mirroring(MirroringOptions::default());
    two.engine.start_mirroring().unwrap();
    two.add("Dentist", timed(TUESDAY, "2027-01-05T10:00"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while two.january().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for mirrored copy"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let recorder = two.listen();
    recorder.take();
    std::thread::sleep(std::time::Duration::from_secs(4));
    assert_eq!(recorder.take(), [], "mirroring loop re-triggered itself");
}

#[test]
fn the_question_about_a_calendar_tells_what_its_name_does_not() {
    let path = std::env::temp_dir().join(format!("daze-candidate-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let bench = Bench::with_store(Store::open(&path).unwrap());
    let system = FakeSystem::new(vec![
        SystemCalendar {
            account: "Family iCloud".into(),
            allows_changes: false,
            is_subscribed: true,
            ..system_calendar("theirs", "Work ")
        },
        SystemCalendar {
            color: "#112233".into(),
            ..system_calendar("own", "Job")
        },
    ]);
    system.connect(&bench);
    let calendars = bench.engine.calendars().unwrap();
    let id_of = |name: &str| {
        let mut found = calendars.iter().filter(|one| one.name == name);
        found.next().unwrap().id.clone()
    };
    let (theirs, own) = (id_of("Work "), id_of("Job"));
    let local = calendars.iter().find(|one| one.source == SourceKind::Local);
    let home = local.unwrap().id.clone();
    bench
        .engine
        .save_mirroring_rule(&draft(&own, &home))
        .unwrap();
    let mut rule = bench.engine.mirroring_rules().unwrap().remove(0).rule;
    bench.engine.delete_mirroring_rule(&rule.id, false).unwrap();
    let store = Store::open(&path).unwrap();
    let mut ask = |id: &str, source: &CalendarId, name: &str| {
        rule.id = id.into();
        rule.source = MirroredCalendar {
            id: Some(source.clone()),
            name: name.into(),
        };
        rule.destination.id = Some(home.clone());
        store.upsert_mirroring_rule(&rule).unwrap();
        mirror(&bench);
        let items = bench.engine.mirroring_rules().unwrap();
        let item = items.into_iter().find(|item| item.rule.id == rule.id);
        item.unwrap().candidate
    };

    let candidate = ask("first", &theirs, "Work").unwrap();
    assert_eq!(candidate.calendar.id, theirs);
    assert_eq!(candidate.account.as_deref(), Some("Family iCloud"));
    assert!(candidate.is_subscribed && !candidate.calendar.capabilities.edit_events);
    assert_eq!(candidate.namesake, None);

    // Another iCloud calendar matches the rule's stored source name.
    let candidate = ask("second", &own, "Work").unwrap();
    assert_eq!(candidate.calendar.name, "Job");
    assert!(!candidate.is_subscribed && candidate.calendar.capabilities.edit_events);
    assert_eq!(candidate.namesake.as_deref(), Some("Work "));

    // Confirmed sources no longer report a candidate.
    let second = "second".into();
    bench
        .engine
        .confirm_mirroring_source(&second, &own)
        .unwrap();
    mirror(&bench);
    let items = bench.engine.mirroring_rules().unwrap();
    let item = items.into_iter().find(|item| item.rule.id == second);
    assert_eq!(item.unwrap().candidate, None);
    let _ = std::fs::remove_file(&path);
}
