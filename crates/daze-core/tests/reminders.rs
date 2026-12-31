//! Engine integration tests for reminders using an in-memory system store.

mod engine_support;

use std::sync::atomic::Ordering;

use daze_core::engine::Repeat;
use daze_core::platform::*;
use daze_core::reminders::*;
use daze_core::{DraftField, Error};
use engine_support::reminders::*;
use engine_support::system::weekly_rule;
use engine_support::*;
use jiff::civil::Date;

fn day(text: &str) -> Date {
    text.parse().unwrap()
}

fn on(date: &str) -> ReminderDue {
    ReminderDue::Date(day(date))
}

fn at_time(time: &str) -> ReminderDue {
    ReminderDue::At(civil(time))
}

fn ids(items: &[ReminderItem]) -> Vec<&str> {
    items.iter().map(|item| item.id.as_str()).collect()
}

fn item(bench: &Bench, id: &str) -> ReminderItem {
    bench.engine.reminder_detail(id).unwrap().item
}

/// Applies an editor-style draft mutation to reminder `id`.
fn edit(
    bench: &Bench,
    id: &str,
    change: impl FnOnce(&mut ReminderDraft),
) -> daze_core::Result<String> {
    let original = bench.engine.draft_for_reminder(id)?;
    let mut draft = original.clone();
    change(&mut draft);
    bench.engine.save_reminder(&draft, Some(&original))
}

fn refused_field<T: std::fmt::Debug>(result: daze_core::Result<T>) -> DraftField {
    match result {
        Err(Error::InvalidDraft { field, .. }) => field,
        other => panic!("{other:?}"),
    }
}

// ----- Due dates -----

#[test]
fn a_date_stays_the_same_date_in_every_zone_and_a_time_moves_with_the_zone() {
    let (bench, system) = reminder_bench();
    system.add(reminder("date", Some(due_on("2027-01-06")), None));
    let zoned = due_at("2027-01-06", 23, 30, Some(NEW_YORK));
    system.add(reminder("zoned", Some(zoned), None));
    system.add(reminder(
        "floating",
        Some(due_at("2027-01-06", 23, 30, None)),
        None,
    ));
    for (zone, zoned_day) in [
        (NEW_YORK, "2027-01-06"),
        ("Asia/Tokyo", "2027-01-07"),
        ("Pacific/Honolulu", "2027-01-06"),
    ] {
        bench.engine.set_device_zone(zone).unwrap();
        assert_eq!(item(&bench, "date").due, Some(on("2027-01-06")), "{zone}");
        let floating = at_time("2027-01-06T23:30");
        assert_eq!(item(&bench, "floating").due, Some(floating), "{zone}");
        let shown = item(&bench, "zoned").due.unwrap();
        assert_eq!(shown.date(), day(zoned_day), "{zone}");
    }
}

#[test]
fn a_date_is_overdue_when_it_is_over_and_a_time_once_it_has_passed() {
    let (bench, system) = reminder_bench();
    system.add(reminder("date", Some(due_on("2027-01-05")), None));
    let nine = due_at("2027-01-05", 9, 0, Some(NEW_YORK));
    system.add(reminder("time", Some(nine), None));
    assert_eq!(
        item(&bench, "date").overdue_from,
        Some(at("2027-01-06T05:00:00Z"))
    );
    assert_eq!(
        item(&bench, "time").overdue_from,
        Some(at("2027-01-05T14:00:00Z"))
    );
}

#[test]
fn a_range_has_what_is_due_on_its_days_with_dates_first_and_the_important_ones_up() {
    let (bench, system) = reminder_bench();
    system.add(reminder("before", Some(due_on("2027-01-05")), None));
    let late = due_at("2027-01-07", 4, 30, Some("UTC"));
    // 04:30 UTC on Jan 7 is still Jan 6 in America/New_York.
    system.add(reminder("late", Some(late), None));
    system.add(reminder(
        "noon",
        Some(due_at("2027-01-06", 12, 0, None)),
        None,
    ));
    system.add(reminder("plain", Some(due_on("2027-01-06")), None));
    let mut important = reminder("urgent", Some(due_on("2027-01-06")), None);
    important.priority = 3;
    system.add(important);
    system.add(reminder("after", Some(due_on("2027-01-07")), None));
    system.add(reminder("undated", None, None));
    let shown = bench
        .engine
        .reminders(day("2027-01-06"), day("2027-01-07"))
        .unwrap();
    assert_eq!(ids(&shown), ["urgent", "plain", "noon", "late"]);
}

#[test]
fn nonsense_from_other_apps_shows_as_undated_and_survives_an_edit() {
    let (bench, system) = reminder_bench();
    let mut odd = reminder("odd", Some(due_on("2027-01-05")), None);
    odd.due.as_mut().unwrap().month = 13;
    odd.url = Some("file:///etc/passwd".to_string());
    odd.priority = 42;
    system.add(odd.clone());
    let overview = bench.engine.reminder_overview().unwrap();
    assert_eq!(ids(&overview.undated), ["odd"]);
    assert_eq!(bench.engine.reminder_detail("odd").unwrap().url, None);

    edit(&bench, "odd", |draft| draft.title = "Even".to_string()).unwrap();
    odd.title = "Even".to_string();
    assert_eq!(system.get("odd"), odd);
}

#[test]
fn an_unknown_zone_counts_as_none() {
    let (bench, system) = reminder_bench();
    let due = due_at("2027-01-06", 8, 0, Some("Mars/Olympus"));
    system.add(reminder("mars", Some(due), None));
    assert_eq!(item(&bench, "mars").due, Some(at_time("2027-01-06T08:00")));
}

// ----- Overview -----

#[test]
fn the_overview_groups_by_day_and_skips_what_is_hidden_or_done() {
    let (bench, system) = reminder_bench();
    system.add(reminder("old", Some(due_on("2026-12-20")), None));
    let earlier = due_at("2027-01-05", 8, 0, None);
    system.add(reminder("this-morning", Some(earlier), None));
    system.add(reminder(
        "yesterday",
        Some(due_at("2027-01-04", 23, 0, None)),
        None,
    ));
    system.add(reminder("tomorrow", Some(due_on("2027-01-06")), None));
    system.add(reminder("someday", None, None));
    let mut done = reminder("done", Some(due_on("2027-01-05")), None);
    done.is_completed = true;
    done.completed_at = Some(at("2027-01-05T13:00:00Z"));
    system.add(done);
    let mut hidden = reminder("hidden", Some(due_on("2027-01-05")), None);
    hidden.list_id = "work".to_string();
    system.add(hidden);
    let engine = &bench.engine;
    engine.set_reminder_list_visible("work", false).unwrap();

    let overview = engine.reminder_overview().unwrap();
    assert_eq!(ids(&overview.overdue), ["old", "yesterday"]);
    assert_eq!(ids(&overview.today), ["this-morning"]);
    assert_eq!(ids(&overview.undated), ["someday"]);

    engine.set_shows_completed_reminders(true).unwrap();
    engine.set_reminder_list_visible("work", true).unwrap();
    let today = engine.reminder_overview().unwrap().today;
    assert_eq!(ids(&today), ["done", "hidden", "this-morning"]);
    assert_eq!(today[0].overdue_from, None);
}

#[test]
fn reminders_are_read_once_until_the_system_says_they_changed() {
    let (bench, system) = reminder_bench();
    system.add(reminder("one", Some(due_on("2027-01-05")), None));
    let count = || bench.engine.reminder_overview().unwrap().today.len();
    assert_eq!((count(), count()), (1, 1));
    assert_eq!(system.reads.load(Ordering::SeqCst), 1);
    system.add(reminder("two", Some(due_on("2027-01-05")), None));
    let recorder = bench.listen();
    bench.engine.system_reminders_changed();
    let changes = recorder.take();
    assert!(
        changes.iter().all(|c| c.reminders && !c.events),
        "{changes:?}"
    );
    assert_eq!(count(), 2);
}

#[test]
fn without_permission_there_is_nothing_and_nothing_can_be_added() {
    let (bench, system) = reminder_bench();
    system.add(reminder("one", Some(due_on("2027-01-05")), None));
    let engine = &bench.engine;
    let draft = engine.draft_for_new_reminder(None).unwrap();
    assert_eq!(engine.reminder_overview().unwrap().today.len(), 1);
    *system.access.lock().unwrap() = SystemAccess::Denied;
    assert_eq!(
        engine.reminder_overview().unwrap(),
        ReminderOverview::default()
    );
    assert!(engine.reminder_settings().unwrap().lists.is_empty());
    let mut draft = draft;
    draft.title = "Milk".to_string();
    let saved = engine.save_reminder(&draft, None);
    assert!(matches!(saved, Err(Error::ReadOnly(_))), "{saved:?}");
    assert!(system.take_changes().is_empty());
}

#[test]
fn search_finds_words_in_titles_and_notes_without_accents() {
    let (bench, system) = reminder_bench();
    let mut cafe = reminder("Book the café", None, None);
    cafe.notes = Some("Ask Zoë".to_string());
    system.add(cafe);
    system.add(reminder("Book a flight", None, None));
    let found = |query| bench.engine.search_reminders(query, 10).unwrap();
    assert_eq!(ids(&found("cafe zoe")), ["Book the café"]);
    assert_eq!(found("book").len(), 2);
    assert!(found("  ").is_empty());
}

// ----- Lists -----

#[test]
fn new_reminders_go_to_the_chosen_list_then_the_systems_then_any_that_takes_them() {
    let (bench, system) = reminder_bench();
    let engine = &bench.engine;
    let target = || engine.draft_for_new_reminder(None).unwrap().list_id;
    assert_eq!(target(), "work");
    engine.set_reminder_list_visible("work", false).unwrap();
    assert_eq!(target(), "home");
    engine.set_reminder_list_visible("work", true).unwrap();
    engine.set_default_reminder_list(Some("home")).unwrap();
    assert_eq!(target(), "home");
    // Make "home" read-only and delete the system default list "work".
    let mut lists = system.lists.lock().unwrap();
    lists[1].allows_changes = false;
    lists.push(list("shared", "Shared"));
    lists.remove(0);
    drop(lists);
    engine.system_reminders_changed();
    assert_eq!(target(), "shared");
    let refused = engine.set_default_reminder_list(Some("home"));
    assert!(matches!(refused, Err(Error::ReadOnly(_))), "{refused:?}");
}

#[test]
fn a_reminder_moves_only_between_lists_of_its_account() {
    let (bench, system) = reminder_bench();
    let mut other = list("exchange", "Tasks");
    other.account_id = "exchange".to_string();
    system.lists.lock().unwrap().push(other);
    system.add(reminder("one", None, None));
    let refused = edit(&bench, "one", |draft| {
        draft.list_id = "exchange".to_string()
    });
    assert_eq!(refused_field(refused), DraftField::Calendar);
    edit(&bench, "one", |draft| draft.list_id = "work".to_string()).unwrap();
    let moved = SystemReminderChange::List("work".to_string());
    assert_eq!(system.take_changes(), [[moved]]);
}

#[test]
fn a_read_only_list_refuses_every_change() {
    let (bench, system) = reminder_bench();
    system.add(reminder("one", Some(due_on("2027-01-05")), None));
    system.lists.lock().unwrap()[1].allows_changes = false;
    let engine = &bench.engine;
    let key = item(&bench, "one").key;
    for result in [
        engine.set_reminder_completed("one", &key, true),
        engine.reschedule_reminder("one", &key, on("2027-01-09")),
        engine.delete_reminder("one"),
        edit(&bench, "one", |draft| draft.title = "Two".to_string()).map(|_| ()),
    ] {
        assert!(matches!(result, Err(Error::ReadOnly(_))), "{result:?}");
    }
    assert!(system.take_changes().is_empty());
    assert_eq!(system.all().len(), 1);
}

// ----- Alarms -----

#[test]
fn a_new_timed_reminder_gets_an_alarm_at_its_time_and_a_dated_one_none() {
    let (bench, system) = reminder_bench();
    let add = |due| {
        let mut draft = bench.engine.draft_for_new_reminder(Some(due)).unwrap();
        draft.title = " Call the bank ".to_string();
        let id = bench.engine.save_reminder(&draft, None).unwrap();
        system.get(&id)
    };
    let timed = add(at_time("2027-01-06T09:15"));
    assert_eq!(timed.title, "Call the bank");
    assert_eq!(timed.due, Some(due_at("2027-01-06", 9, 15, Some(NEW_YORK))));
    assert_eq!(timed.alarms, [at("2027-01-06T14:15:00Z")]);
    let dated = add(on("2027-01-06"));
    assert_eq!(dated.due, Some(due_on("2027-01-06")));
    assert!(dated.alarms.is_empty());
}

#[test]
fn moving_a_time_moves_its_alarm_and_no_other() {
    let (bench, system) = reminder_bench();
    let due = due_at("2027-01-06", 9, 0, Some(NEW_YORK));
    let mut one = reminder("one", Some(due), Some("2027-01-06T14:00:20Z"));
    // Additional user-configured alarm from another app.
    one.alarms.insert(0, at("2027-01-05T14:00:00Z"));
    system.add(one);
    let key = item(&bench, "one").key;
    let engine = &bench.engine;
    engine
        .reschedule_reminder("one", &key, at_time("2027-01-08T10:30"))
        .unwrap();
    let moved = system.get("one");
    assert_eq!(
        moved.due,
        Some(due_at("2027-01-08", 10, 30, Some(NEW_YORK)))
    );
    let early = at("2027-01-05T14:00:00Z");
    assert_eq!(moved.alarms, [early, at("2027-01-08T15:30:00Z")]);

    // Clearing the due time removes the due-time alarm while preserving others.
    let key = item(&bench, "one").key;
    engine
        .reschedule_reminder("one", &key, on("2027-01-09"))
        .unwrap();
    assert_eq!(system.get("one").alarms, [early]);
    assert_eq!(system.get("one").due, Some(due_on("2027-01-09")));
}

#[test]
fn a_silent_timed_reminder_stays_silent_and_a_date_that_gets_a_time_gets_an_alarm() {
    let (bench, system) = reminder_bench();
    let nine = due_at("2027-01-06", 9, 0, Some(NEW_YORK));
    system.add(reminder("silent", Some(nine), None));
    system.add(reminder("dated", Some(due_on("2027-01-06")), None));
    for id in ["silent", "dated"] {
        edit(&bench, id, |draft| {
            draft.due = Some(at_time("2027-01-06T11:00"));
        })
        .unwrap();
    }
    assert!(system.get("silent").alarms.is_empty());
    assert_eq!(system.get("dated").alarms, [at("2027-01-06T16:00:00Z")]);
}

#[test]
fn a_time_keeps_the_kind_of_zone_it_had() {
    let (bench, system) = reminder_bench();
    let tokyo = due_at("2027-01-06", 9, 0, Some("Asia/Tokyo"));
    system.add(reminder("tokyo", Some(tokyo), None));
    let floating = due_at("2027-01-06", 9, 0, None);
    system.add(reminder("floating", Some(floating), None));
    for id in ["tokyo", "floating"] {
        let key = item(&bench, id).key;
        let due = at_time("2027-01-07T18:00");
        bench.engine.reschedule_reminder(id, &key, due).unwrap();
        assert_eq!(item(&bench, id).due, Some(due));
    }
    let tokyo = due_at("2027-01-08", 8, 0, Some("Asia/Tokyo"));
    assert_eq!(system.get("tokyo").due, Some(tokyo));
    let floating = due_at("2027-01-07", 18, 0, None);
    assert_eq!(system.get("floating").due, Some(floating));
}

// ----- Editing -----

#[test]
fn only_changed_fields_are_written_and_an_edit_elsewhere_survives() {
    let (bench, system) = reminder_bench();
    let nine = due_at("2027-01-06", 9, 0, Some(NEW_YORK));
    let mut one = reminder("one", Some(nine), Some("2027-01-06T14:00:00Z"));
    one.priority = 3;
    system.add(one);
    let original = bench.engine.draft_for_reminder("one").unwrap();
    system.all()[0].notes = Some("From the phone".to_string());

    let mut draft = original.clone();
    draft.title = "Renamed".to_string();
    let save = |draft: &ReminderDraft| bench.engine.save_reminder(draft, Some(&original));
    save(&draft).unwrap();
    let renamed = SystemReminderChange::Title("Renamed".to_string());
    assert_eq!(system.take_changes(), [[renamed]]);
    assert_eq!(system.get("one").notes.as_deref(), Some("From the phone"));

    save(&original).unwrap();
    assert!(system.take_changes().is_empty());
}

#[test]
fn the_editor_refuses_what_a_reminder_cant_have() {
    let (bench, system) = reminder_bench();
    system.add(reminder("one", None, None));
    let field = |change: fn(&mut ReminderDraft)| refused_field(edit(&bench, "one", change));
    assert_eq!(
        field(|draft| draft.title = "  ".into()),
        DraftField::General
    );
    let script = |draft: &mut ReminderDraft| draft.url = Some("javascript:alert(1)".into());
    assert_eq!(field(script), DraftField::Url);
    assert_eq!(field(|draft| draft.repeat = weekly()), DraftField::Repeat);
    assert!(system.take_changes().is_empty());
}

#[test]
fn a_repeat_rule_is_written_after_the_date_and_removed_before_it() {
    let (bench, system) = reminder_bench();
    system.add(reminder("one", None, None));
    edit(&bench, "one", |draft| {
        draft.due = Some(on("2027-01-07"));
        draft.repeat = weekly();
    })
    .unwrap();
    assert_eq!(system.get("one").rules.len(), 1);
    assert_eq!(
        bench.engine.reminder_detail("one").unwrap().repeat,
        weekly()
    );

    edit(&bench, "one", |draft| {
        draft.due = None;
        draft.repeat = Repeat::None;
    })
    .unwrap();
    let last = system.take_changes().pop().unwrap();
    assert_eq!(
        last,
        [
            SystemReminderChange::Rule(None),
            SystemReminderChange::Due(None)
        ]
    );
}

#[test]
fn a_weekly_rule_follows_the_weekday_of_a_date_that_moves() {
    let on_tuesday = |others: &[u8]| SystemRule {
        days_of_week: [3]
            .iter()
            .chain(others)
            .map(|weekday| SystemWeekday {
                weekday: *weekday,
                week_number: 0,
            })
            .collect(),
        ..weekly_rule()
    };
    // Single matching weekday follows the new date; multi-weekday rules stay fixed.
    for (rule, expected) in [
        (on_tuesday(&[]), weekly_rule()),
        (on_tuesday(&[5]), on_tuesday(&[5])),
    ] {
        let (bench, system) = reminder_bench();
        let mut one = reminder("one", Some(due_on("2027-01-05")), None);
        one.rules = vec![rule];
        system.add(one);
        edit(&bench, "one", |draft| draft.due = Some(on("2027-01-06"))).unwrap();
        assert_eq!(system.get("one").rules, [expected]);
    }
}

#[test]
fn a_rule_the_editor_cant_show_is_kept_when_the_date_moves() {
    let (bench, system) = reminder_bench();
    let mut one = reminder("one", Some(due_on("2027-01-29")), None);
    let last_weekday = SystemRule {
        frequency: SystemFrequency::Monthly,
        days_of_week: (2..=6)
            .map(|weekday| SystemWeekday {
                weekday,
                week_number: 0,
            })
            .collect(),
        set_positions: vec![-1],
        ..weekly_rule()
    };
    one.rules = vec![last_weekday.clone()];
    system.add(one);
    let repeat = bench.engine.reminder_detail("one").unwrap().repeat;
    assert!(matches!(repeat, Repeat::Custom { .. }), "{repeat:?}");
    edit(&bench, "one", |draft| draft.due = Some(on("2027-01-28"))).unwrap();
    assert_eq!(system.get("one").rules, [last_weekday]);
}

// ----- Completing -----

#[test]
fn completing_a_repeating_reminder_moves_it_on_and_can_not_hit_the_next_one() {
    let (bench, system) = reminder_bench();
    let mut plants = reminder("plants", Some(due_on("2027-01-05")), None);
    plants.rules = vec![weekly_rule()];
    system.add(plants);
    let engine = &bench.engine;
    let shown = item(&bench, "plants");
    engine
        .set_reminder_completed("plants", &shown.key, true)
        .unwrap();
    let next = item(&bench, "plants");
    assert_eq!(next.due, Some(on("2027-01-12")));
    assert!(!next.is_completed);

    // Replaying completion for the old instance key is a no-op.
    engine
        .set_reminder_completed("plants", &shown.key, true)
        .unwrap();
    assert_eq!(item(&bench, "plants").due, next.due);
    assert_eq!(system.take_changes().len(), 1);
    let late = engine.reschedule_reminder("plants", &shown.key, on("2027-01-06"));
    assert!(matches!(late, Err(Error::NotFound(_))), "{late:?}");

    // Enabling completed reminders reveals the completed copy.
    engine.set_shows_completed_reminders(true).unwrap();
    let today = engine.reminder_overview().unwrap().today;
    assert_eq!(today.len(), 1);
    assert!(today[0].is_completed && !today[0].repeats);
}

#[test]
fn a_completed_reminder_can_be_opened_again() {
    let (bench, system) = reminder_bench();
    system.add(reminder("one", None, None));
    let engine = &bench.engine;
    engine.set_reminder_completed("one", "", true).unwrap();
    assert!(system.get("one").is_completed);
    assert!(engine.reminder_overview().unwrap().undated.is_empty());
    engine.set_reminder_completed("one", "", false).unwrap();
    assert_eq!(engine.reminder_overview().unwrap().undated.len(), 1);
}

#[test]
fn a_change_the_system_refuses_is_an_error_and_what_is_shown_is_read_again() {
    let (bench, system) = reminder_bench();
    system.add(reminder("one", Some(due_on("2027-01-05")), None));
    let engine = &bench.engine;
    let key = engine.reminder_overview().unwrap().today[0].key.clone();
    *system.refusal.lock().unwrap() = Some(SystemCalendarError::Refused("no".to_string()));
    let recorder = bench.listen();
    let result = engine.set_reminder_completed("one", &key, true);
    assert!(matches!(result, Err(Error::InvalidData(_))), "{result:?}");
    assert!(recorder.take().iter().any(|changes| changes.reminders));
    assert_eq!(engine.reminder_overview().unwrap().today.len(), 1);
}
