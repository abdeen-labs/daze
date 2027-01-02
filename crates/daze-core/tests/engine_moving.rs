//! Tests for moving events between local and iCloud calendars and merging calendars.
//! Google moves and merges are tested in `tests/google/moving.rs`.

mod engine_support;

use std::sync::Arc;

use daze_core::engine::{Audience, EventDraft, EventExtras, MirroringDraft, Notice};
use daze_core::model::*;
use daze_core::moving::MoveEffect;
use daze_core::platform::*;
use daze_core::recur::EditScope;
use daze_core::store::StuckEvents;
use daze_core::{DraftField, Error};
use engine_support::system::*;
use engine_support::*;

const THIS: EditScope = EditScope::ThisEvent;
const REST: EditScope = EditScope::ThisAndFollowing;
const ALL: EditScope = EditScope::AllEvents;

fn named(bench: &Bench, name: &str) -> CalendarId {
    let calendars = bench.engine.calendars().unwrap();
    calendars.into_iter().find(|c| c.name == name).unwrap().id
}

fn edit(
    bench: &Bench,
    start: &str,
    scope: EditScope,
    change: impl FnOnce(&mut EventDraft),
) -> daze_core::Result<EventId> {
    let shown = bench.find(start);
    let mut draft = bench
        .engine
        .draft_for_editing(&shown.event_id, &shown.key)?;
    change(&mut draft);
    bench.engine.save_event(&draft, scope)
}

fn move_to(bench: &Bench, start: &str, scope: EditScope, to: &CalendarId) {
    edit(bench, start, scope, |draft| draft.calendar_id = to.clone()).unwrap();
}

/// Returns `(local_start, title, calendar_id)` for each occurrence in the window.
fn table(bench: &Bench, from: &str, to: &str) -> Vec<(String, String, CalendarId)> {
    let shown = bench.show(from, to).into_iter();
    shown
        .map(|o| (local(o.start, NEW_YORK), o.title, o.calendar_id))
        .collect()
}

fn system_titles(system: &FakeSystem, calendar: &str) -> Vec<String> {
    let found = system.occurrences(
        &[calendar.to_string()],
        at("2020-01-01T00:00:00Z"),
        at("2027-03-01T00:00:00Z"),
    );
    let mut titles: Vec<String> = found.unwrap().into_iter().map(|e| e.title).collect();
    titles.sort();
    titles
}

/// Creates a weekly Monday 9:00 standup starting 2027-01-04, rescheduled on Jan 11 and deleted on Jan 18.
fn system_standup(bench: &Bench, system: &FakeSystem) {
    let first = system_event(
        "work",
        "standup",
        "Standup",
        "2027-01-04T09:00",
        "2027-01-04T09:30",
    );
    system.add(repeating(first, weekly_rule()));
    system.detach("standup", "2027-01-11T09:00", |event| {
        event.title = "Late standup".to_string();
        event.reference.start = ny("2027-01-11T10:00");
        event.reference.end = ny("2027-01-11T10:30");
    });
    let mut gone = system
        .occurrences(
            &["work".to_string()],
            ny("2027-01-18T00:00"),
            ny("2027-01-19T00:00"),
        )
        .unwrap();
    system
        .remove(&[SystemRemoval {
            target: gone.remove(0).reference,
            span: SystemSpan::ThisEvent,
        }])
        .unwrap();
    bench.engine.system_calendars_changed().unwrap();
}

fn person(address: &str, is_current_user: bool) -> SystemAttendee {
    SystemAttendee {
        person: SystemPerson {
            name: None,
            url: format!("mailto:{address}"),
        },
        reply: SystemReply::Accepted,
        is_current_user,
        is_optional: false,
        is_resource: false,
    }
}

/// Creates a two-person meeting organized either by the current user or by another attendee.
fn meeting(calendar: &str, id: &str, start: &str, end: &str, is_mine: bool) -> SystemEvent {
    let mut event = system_event(calendar, id, id, start, end);
    event.attendees = vec![
        person("me@example.com", true),
        person("ada@example.com", false),
    ];
    event.organizer = Some(event.attendees[usize::from(!is_mine)].person.clone());
    event
}

// ----- Moving -----

#[test]
fn an_icloud_event_moves_to_a_local_calendar_with_what_was_edited() {
    let (bench, system) = icloud_bench();
    let mut lunch = system_event(
        "home",
        "lunch",
        "Lunch",
        "2027-01-05T12:00",
        "2027-01-05T13:00",
    );
    lunch.notes = Some("Bring cake".to_string());
    lunch.location = Some("Cafe".to_string());
    system.add(lunch);
    let personal = named(&bench, "Personal");
    let id = edit(&bench, "2027-01-05T12:00", ALL, |draft| {
        draft.calendar_id = personal.clone();
        draft.title = "Long lunch".to_string();
    })
    .unwrap();
    let shown = table(&bench, "2027-01-01", "2027-02-01");
    let expected = (
        "2027-01-05T12:00".to_string(),
        "Long lunch".to_string(),
        personal,
    );
    assert_eq!(shown, [expected]);
    assert!(system_titles(&system, "home").is_empty());
    let shown = bench.find("2027-01-05T12:00");
    assert_eq!(shown.event_id, id);
    let event = bench.engine.event_detail(&id, &shown.key).unwrap().event;
    assert_eq!(event.notes.as_deref(), Some("Bring cake"));
    assert_eq!(event.location.as_deref(), Some("Cafe"));
}

#[test]
fn a_series_moves_between_icloud_and_local_calendars_with_its_changed_and_deleted_occurrences() {
    let (bench, system) = icloud_bench();
    system_standup(&bench, &system);
    let before = bench.list("2027-01-01", "2027-03-01");
    assert_eq!(before[0], "2027-01-04T09:00 Standup");
    assert_eq!(before[1], "2027-01-11T10:00 Late standup");
    assert_eq!(before[2], "2027-01-25T09:00 Standup");

    let personal = named(&bench, "Personal");
    move_to(&bench, "2027-01-25T09:00", ALL, &personal);
    assert_eq!(bench.list("2027-01-01", "2027-03-01"), before);
    let shown = bench.show("2027-01-01", "2027-03-01");
    assert!(shown.iter().all(|o| o.calendar_id == personal));
    assert!(system_titles(&system, "work").is_empty());

    let home = named(&bench, "Home");
    move_to(&bench, "2027-01-25T09:00", ALL, &home);
    assert_eq!(bench.list("2027-01-01", "2027-03-01"), before);
    let shown = bench.show("2027-01-01", "2027-03-01");
    assert!(shown.iter().all(|o| o.calendar_id == home));
    assert_eq!(system_titles(&system, "home").len(), before.len());
}

#[test]
fn only_the_following_occurrences_move_when_asked_to() {
    let (bench, system) = icloud_bench();
    system_standup(&bench, &system);
    let before = bench.list("2027-01-01", "2027-03-01");
    let (work, personal) = (named(&bench, "Work"), named(&bench, "Personal"));
    move_to(&bench, "2027-01-25T09:00", REST, &personal);
    assert_eq!(bench.list("2027-01-01", "2027-03-01"), before);
    for shown in bench.show("2027-01-01", "2027-03-01") {
        let moved = shown.start >= ny("2027-01-25T00:00");
        let expected = if moved { &personal } else { &work };
        assert_eq!(shown.calendar_id, *expected, "{}", shown.start);
    }
    let refused = edit(&bench, "2027-02-01T09:00", THIS, |draft| {
        draft.calendar_id = work
    });
    let field = match refused {
        Err(Error::InvalidDraft { field, .. }) => field,
        other => panic!("{other:?}"),
    };
    assert_eq!(field, DraftField::Calendar);
}

#[test]
fn alerts_of_a_series_and_of_one_occurrence_move_along() {
    let (bench, _system) = icloud_bench();
    bench.add_weekly("Class", timed("2027-01-05T09:00", "2027-01-05T10:00"));
    let custom = |minutes| Some(vec![before(minutes)]);
    edit(&bench, "2027-01-05T09:00", ALL, |draft| {
        draft.alerts = custom(20)
    })
    .unwrap();
    edit(&bench, "2027-01-12T09:00", THIS, |draft| {
        draft.alerts = custom(45)
    })
    .unwrap();
    let alarms = bench.alarms("2027-01-01T00:00:00Z", "2027-01-20T00:00:00Z");
    assert_eq!(
        alarms,
        [
            "2027-01-05T08:40 Class",
            "2027-01-12T08:15 Class",
            "2027-01-19T08:40 Class"
        ]
    );
    for calendar in ["Home", "Personal"] {
        move_to(&bench, "2027-01-19T09:00", ALL, &named(&bench, calendar));
        assert_eq!(
            bench.alarms("2027-01-01T00:00:00Z", "2027-01-20T00:00:00Z"),
            alarms,
            "in {calendar}"
        );
    }
}

#[test]
fn a_snoozed_alert_follows_an_event_to_another_source() {
    let (bench, _system) = icloud_bench();
    bench.add("Lunch", timed("2027-01-05T12:00", "2027-01-05T13:00"));
    for calendar in ["Home", "Personal"] {
        let shown = bench.find("2027-01-05T12:00");
        let fire = at("2027-01-05T16:55:00Z");
        bench
            .engine
            .snooze_alert(calendar, &shown.event_id, &shown.key, fire)
            .unwrap();
        let to = named(&bench, calendar);
        move_to(&bench, "2027-01-05T12:00", ALL, &to);
        let pending = bench.pending("2027-01-05T16:54:00Z", "2027-01-05T17:00:00Z");
        let mut snoozed = pending.iter().filter(|alert| alert.is_snooze);
        assert!(snoozed.any(|alert| alert.calendar_id == to), "{calendar}");
    }
}

#[test]
fn an_event_that_icloud_refuses_stays_where_it_was() {
    let (bench, system) = icloud_bench();
    bench.add("Lunch", timed("2027-01-05T12:00", "2027-01-05T13:00"));
    let home = named(&bench, "Home");
    *system.refusal.lock().unwrap() = Some(SystemCalendarError::NoAccess);
    let refused = edit(&bench, "2027-01-05T12:00", ALL, |draft| {
        draft.calendar_id = home
    });
    assert!(refused.is_err());
    let shown = bench.find("2027-01-05T12:00");
    assert_eq!(shown.calendar_id, named(&bench, "Personal"));
}

#[test]
fn a_color_that_icloud_cannot_hold_is_announced_and_dropped() {
    let (bench, _system) = icloud_bench();
    bench.add("Lunch", timed("2027-01-05T12:00", "2027-01-05T13:00"));
    let shown = bench.find("2027-01-05T12:00");
    let (home, personal) = (named(&bench, "Home"), named(&bench, "Personal"));
    let effects = |to: &CalendarId| {
        let effects = bench.engine.move_effects(&shown.event_id, &shown.key, to);
        effects.unwrap()
    };
    assert_eq!(effects(&home), []);
    edit(&bench, "2027-01-05T12:00", ALL, |draft| {
        draft.color = Some("#ff0000".to_string())
    })
    .unwrap();
    assert_eq!(effects(&home), [MoveEffect::LosesColor]);
    assert_eq!(effects(&personal), []);
    move_to(&bench, "2027-01-05T12:00", ALL, &home);
    let shown = bench.find("2027-01-05T12:00");
    let detail = bench.engine.event_detail(&shown.event_id, &shown.key);
    assert_eq!(detail.unwrap().event.color, None);
}

#[test]
fn someone_elses_meeting_becomes_a_copy_without_guests() {
    let (bench, system) = icloud_bench();
    let (start, end) = ("2027-01-05T12:00", "2027-01-05T13:00");
    system.add(meeting("home", "theirs", start, end, false));
    let personal = named(&bench, "Personal");
    let shown = bench.find(start);
    let effects = bench
        .engine
        .move_effects(&shown.event_id, &shown.key, &personal);
    assert_eq!(effects.unwrap(), [MoveEffect::LeavesInvitation]);
    move_to(&bench, start, ALL, &personal);
    let shown = bench.find(start);
    let detail = bench.engine.event_detail(&shown.event_id, &shown.key);
    let event = detail.unwrap().event;
    assert!(event.attendees.is_empty() && event.organizer.is_none());
}

#[test]
fn icloud_always_tells_others_and_a_copy_tells_nobody() {
    let (bench, system) = icloud_bench();
    let (start, end) = ("2027-01-05T12:00", "2027-01-05T13:00");
    system.add(meeting("home", "theirs", start, end, false));
    let shown = bench.find(start);
    let notice = bench
        .engine
        .delete_notice(&shown.event_id, &shown.key, ALL)
        .unwrap();
    let always = Notice {
        audience: Audience::Organizer,
        is_optional: false,
    };
    assert_eq!(notice, Some(always));
    // Alerts on iCloud events are local to Daze and do not trigger provider notifications.
    let mut draft = bench
        .engine
        .draft_for_editing(&shown.event_id, &shown.key)
        .unwrap();
    let extras = EventExtras::default();
    draft.alerts = Some(Vec::new());
    let notice = bench.engine.save_notice(&draft, &extras, ALL);
    assert_eq!(notice.unwrap(), None);

    let (id, key) = bench
        .engine
        .copy_without_guests(&shown.event_id, &shown.key, ALL, false)
        .unwrap();
    assert_eq!(system_titles(&system, "home"), ["theirs", "theirs"]);
    let copy = bench.engine.event_detail(&id, &key).unwrap().event;
    assert!(copy.attendees.is_empty() && copy.organizer.is_none());
    let notice = bench.engine.delete_notice(&id, &key, ALL);
    assert_eq!(notice.unwrap(), None);
}

// ----- Merging -----

fn merge(bench: &Bench, from: &CalendarId, to: &CalendarId) {
    wait(bench.engine.merge_calendar(from, to)).unwrap();
}

fn exists(bench: &Bench, id: &CalendarId) -> bool {
    let calendars = bench.engine.calendars().unwrap();
    calendars.iter().any(|calendar| calendar.id == *id)
}

/// Creates an iCloud bench with an additional local calendar named `"Old"`.
fn with_old() -> (Bench, Arc<FakeSystem>, CalendarId) {
    let (bench, system) = icloud_bench();
    let old = bench.engine.create_local_calendar("Old", "#336699");
    (bench, system, old.unwrap().id)
}

fn add_to(bench: &Bench, calendar: &CalendarId, title: &str, start: &str, end: &str) {
    let mut draft = bench.draft(title, timed(start, end));
    draft.calendar_id = calendar.clone();
    bench.engine.save_event(&draft, ALL).unwrap();
}

#[test]
fn merging_moves_every_event_however_old_and_deletes_the_calendar() {
    for destination in ["Personal", "Home"] {
        let (bench, _system, old) = with_old();
        // Exceeds a single merge round (`ROUND`).
        for day in 1..=28 {
            for hour in [10, 11, 12] {
                let start = format!("2027-02-{day:02}T{hour}:00");
                add_to(&bench, &old, "Event", &start, &start);
            }
        }
        let ancient = "1995-06-01T10:00";
        add_to(&bench, &old, "Ancient", ancient, "1995-06-01T11:00");
        let to = named(&bench, destination);
        bench.engine.set_default_calendar(Some(&old)).unwrap();
        merge(&bench, &old, &to);
        assert!(!exists(&bench, &old));
        let shown = bench.show("2027-01-20", "2027-03-10");
        assert_eq!(shown.len(), 84, "{destination}");
        assert!(shown.iter().all(|o| o.calendar_id == to));
        assert_eq!(bench.find(ancient).calendar_id, to);
        assert!(bench.engine.merges().unwrap().is_empty());
        let settings = bench.engine.app_settings().unwrap();
        assert_eq!(settings.default_calendar, Some(to));
    }
}

#[test]
fn an_icloud_calendar_is_only_deleted_after_a_look_at_all_of_it() {
    let (bench, system) = icloud_bench();
    system_standup(&bench, &system);
    let (start, end) = ("1995-06-01T10:00", "1995-06-01T11:00");
    system.add(system_event("work", "old", "Ancient", start, end));
    let before = bench.list("2027-01-01", "2027-03-01");
    let (work, personal) = (named(&bench, "Work"), named(&bench, "Personal"));
    merge(&bench, &work, &personal);
    assert!(!exists(&bench, &work));
    assert_eq!(bench.list("2027-01-01", "2027-03-01"), before);
    assert_eq!(bench.find(start).calendar_id, personal);
}

#[test]
fn icloud_calendars_merge_into_each_other_with_meetings() {
    let (bench, system) = icloud_bench();
    system_standup(&bench, &system);
    let (start, end) = ("2027-01-05T12:00", "2027-01-05T13:00");
    system.add(meeting("work", "mine", start, end, true));
    let before = bench.list("2027-01-01", "2027-03-01");
    let (work, home) = (named(&bench, "Work"), named(&bench, "Home"));
    merge(&bench, &work, &home);
    assert!(!exists(&bench, &work));
    assert_eq!(bench.list("2027-01-01", "2027-03-01"), before);
}

#[test]
fn a_merge_into_another_source_stops_at_events_with_other_people() {
    let (bench, system) = icloud_bench();
    let (start, end) = ("2027-01-05T12:00", "2027-01-05T13:00");
    system.add(meeting("work", "theirs", start, end, false));
    let (start, end) = ("2027-01-06T12:00", "2027-01-06T13:00");
    system.add(system_event("work", "own", "Own", start, end));
    let (work, personal) = (named(&bench, "Work"), named(&bench, "Personal"));
    merge(&bench, &work, &personal);
    assert_eq!(bench.find("2027-01-06T12:00").calendar_id, personal);
    assert_eq!(bench.find("2027-01-05T12:00").calendar_id, work);
    let stuck = StuckEvents {
        with_others: 1,
        unsupported: 0,
    };
    assert_eq!(bench.engine.merges().unwrap()[0].stuck, Some(stuck));

    // Removing the blocking meeting lets a retry finish the merge.
    system.delete("theirs");
    bench.engine.system_calendars_changed().unwrap();
    merge(&bench, &work, &personal);
    assert!(!exists(&bench, &work));
}

#[test]
fn guests_of_a_single_occurrence_keep_a_series_where_it_is() {
    let (bench, system) = icloud_bench();
    system_standup(&bench, &system);
    system.detach("standup", "2027-02-01T09:00", |event| {
        event.attendees = vec![
            person("me@example.com", true),
            person("ada@example.com", false),
        ];
        event.organizer = Some(event.attendees[0].person.clone());
    });
    system.take_removals();
    let (work, personal) = (named(&bench, "Work"), named(&bench, "Personal"));
    merge(&bench, &work, &personal);
    assert!(system.take_removals().is_empty());
    assert!(exists(&bench, &work));
    let shown = bench.show("2027-01-01", "2027-03-01");
    assert!(shown.iter().all(|o| o.calendar_id == work));
    assert!(bench.engine.merges().unwrap()[0].stuck.is_some());
}

#[test]
fn an_event_that_icloud_refuses_keeps_its_calendar_and_is_not_copied_twice() {
    let (bench, system, old) = with_old();
    let (start, end) = ("2027-01-05T12:00", "2027-01-05T13:00");
    add_to(&bench, &old, "One", start, end);
    add_to(&bench, &old, "Two", start, end);
    *system.refusal.lock().unwrap() = Some(SystemCalendarError::NoAccess);
    let home = named(&bench, "Home");
    merge(&bench, &old, &home);
    let shown = bench.show("2027-01-01", "2027-02-01");
    let in_home = shown.iter().filter(|o| o.calendar_id == home).count();
    assert_eq!((shown.len(), in_home), (2, 1));
    let stuck = bench.engine.merges().unwrap()[0].stuck.unwrap();
    assert_eq!((stuck.with_others, stuck.unsupported), (0, 1));

    bench.engine.stop_merging(&old).unwrap();
    assert!(bench.engine.merges().unwrap().is_empty());
    assert!(exists(&bench, &old));
}

#[test]
fn only_calendars_the_user_can_empty_and_fill_take_part() {
    let (bench, system, old) = with_old();
    let mut locked = system_calendar("locked", "Locked");
    locked.allows_changes = false;
    system.contents().calendars.as_mut().unwrap().push(locked);
    bench.engine.system_calendars_changed().unwrap();
    let destinations = |of: &CalendarId| -> Vec<String> {
        let found = bench.engine.merge_destinations(of).unwrap();
        found.into_iter().map(|calendar| calendar.name).collect()
    };
    let mut names = destinations(&old);
    names.sort();
    assert_eq!(names, ["Home", "Personal", "Work"]);
    let locked = named(&bench, "Locked");
    assert!(destinations(&locked).is_empty());
    assert!(wait(bench.engine.merge_calendar(&old, &locked)).is_err());
    assert!(wait(bench.engine.merge_calendar(&old, &old)).is_err());
}

#[test]
fn merging_into_the_calendar_that_mirrors_it_leaves_each_event_once() {
    let (bench, _system, old) = with_old();
    let (start, end) = ("2027-01-05T12:00", "2027-01-05T13:00");
    add_to(&bench, &old, "Lunch", start, end);
    let personal = named(&bench, "Personal");
    bench.engine.set_shows_mirrored_copies(true).unwrap();
    bench
        .engine
        .save_mirroring_rule(&MirroringDraft {
            id: None,
            name: None,
            enabled: true,
            source: old.clone(),
            destination: personal.clone(),
            options: MirroringOptions::default(),
            synced: true,
        })
        .unwrap();
    wait(bench.engine.refresh_due_calendars()).unwrap();
    assert_eq!(bench.show("2027-01-01", "2027-02-01").len(), 2);
    merge(&bench, &old, &personal);
    assert_eq!(
        table(&bench, "2027-01-01", "2027-02-01"),
        [(start.to_string(), "Lunch".to_string(), personal)]
    );
    assert!(bench.engine.mirroring_rules().unwrap().is_empty());
}
