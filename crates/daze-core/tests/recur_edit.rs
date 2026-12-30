//! Editing and deleting one occurrence, the following ones, or a whole series.

mod recur_support;

use daze_core::Error;
use daze_core::model::{Changes, Event, EventStatus, EventTime};
use daze_core::recur::{EditScope, delete_occurrence, edit_occurrence, expand, occurrence_time};
use jiff::SignedDuration;
use recur_support::*;

use EditScope::{AllEvents, ThisAndFollowing, ThisEvent};

/// Mondays at 09:00 from June 7, 2027.
fn mondays(rule: &str) -> Event {
    series(
        timed("2027-06-07T09:00", "2027-06-07T10:00", NEW_YORK),
        &[rule],
    )
}

fn nine_to_ten(date: &str) -> EventTime {
    timed(&format!("{date}T09:00"), &format!("{date}T10:00"), NEW_YORK)
}

/// What an editor opened on an occurrence starts with: the content of the row it shows, the
/// time of the occurrence, and the rule of the series.
fn open(rows: &Rows, series: &Event, original: &str) -> Event {
    let overrides = rows.overrides(series);
    let shown = overrides
        .iter()
        .find(|row| row.override_of.as_ref().unwrap().key == key(original))
        .unwrap_or(series);
    let mut edited = shown.clone();
    edited.time = occurrence_time(series, &overrides, &key(original), &tz(NEW_YORK)).unwrap();
    edited.recurrence = series.recurrence.clone();
    edited
}

fn edit(
    rows: &mut Rows,
    original: &str,
    scope: EditScope,
    change: impl FnOnce(&mut Event),
) -> Changes {
    let changes = try_edit(rows, original, scope, change).unwrap();
    rows.apply(&changes);
    changes
}

fn try_edit(
    rows: &Rows,
    original: &str,
    scope: EditScope,
    change: impl FnOnce(&mut Event),
) -> daze_core::Result<Changes> {
    let series = rows.0[0].clone();
    let mut edited = open(rows, &series, original);
    change(&mut edited);
    let overrides = rows.overrides(&series);
    edit_occurrence(
        &series,
        &overrides,
        &key(original),
        scope,
        &edited,
        &tz(NEW_YORK),
    )
}

fn delete(rows: &mut Rows, original: &str, scope: EditScope) -> Changes {
    let series = rows.0[0].clone();
    let overrides = rows.overrides(&series);
    let changes =
        delete_occurrence(&series, &overrides, &key(original), scope, &tz(NEW_YORK)).unwrap();
    rows.apply(&changes);
    changes
}

fn agenda(rows: &Rows) -> Vec<String> {
    rows.agenda("2027-06-01", "2027-08-01", NEW_YORK)
}

fn set_rule(edited: &mut Event, rule: &str) {
    edited.recurrence.as_mut().unwrap().rules = vec![rule.to_string()];
}

fn rules(event: &Event) -> &[String] {
    &event.recurrence.as_ref().unwrap().rules
}

// ---- This event ----

#[test]
fn editing_this_event_adds_an_override_and_leaves_the_series_alone() {
    let mut event = mondays("FREQ=WEEKLY;COUNT=3");
    event.remote_id = Some("remote".into());
    event.etag = Some("tag".into());
    event.raw = Some("{}".into());
    let mut rows = Rows::new(&event, &[]);
    let changes = edit(&mut rows, "20270614T130000Z", ThisEvent, |edited| {
        edited.title = "Moved".into();
        edited.time = timed("2027-06-15T11:00", "2027-06-15T12:00", NEW_YORK);
    });
    assert!(changes.delete.is_empty());
    let [row] = changes.upsert.as_slice() else {
        panic!("one row changes: {changes:?}")
    };
    assert_ne!(row.id, event.id);
    // The provider's handle and payload belong to the series row, not to this new one.
    assert_eq!((&row.remote_id, &row.etag, &row.raw), (&None, &None, &None));
    assert_eq!(rows.0[0], event);
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-15 11:00 Moved",
            "2027-06-21 09:00 Standup",
        ]
    );
}

#[test]
fn editing_this_event_again_reuses_the_override() {
    let mut rows = Rows::new(&mondays("FREQ=WEEKLY;COUNT=2"), &[]);
    let first = edit(&mut rows, "20270614T130000Z", ThisEvent, |edited| {
        edited.title = "Once".into();
    });
    rows.0[1].remote_id = Some("instance".into());
    let second = edit(&mut rows, "20270614T130000Z", ThisEvent, |edited| {
        edited.title = "Twice".into();
    });
    assert_eq!(first.upsert[0].id, second.upsert[0].id);
    assert_eq!(second.upsert[0].remote_id.as_deref(), Some("instance"));
    assert_eq!(rows.0.len(), 2);
    assert_eq!(
        agenda(&rows),
        ["2027-06-07 09:00 Standup", "2027-06-14 09:00 Twice"]
    );
}

#[test]
fn deleting_this_event_excludes_it_and_drops_its_override() {
    let event = mondays("FREQ=WEEKLY;COUNT=3");
    let moved = override_of(
        &event,
        "20270614T130000Z",
        nine_to_ten("2027-06-16"),
        "Moved",
    );
    let mut rows = Rows::new(&event, std::slice::from_ref(&moved));
    let changes = delete(&mut rows, "20270614T130000Z", ThisEvent);
    assert_eq!(changes.delete, [moved.id]);
    assert_eq!(
        rows.0[0].recurrence.as_ref().unwrap().excluded_dates,
        [key("20270614T130000Z")]
    );
    assert_eq!(
        agenda(&rows),
        ["2027-06-07 09:00 Standup", "2027-06-21 09:00 Standup"]
    );
}

#[test]
fn deleting_the_occurrences_one_by_one_finally_deletes_the_series() {
    let mut rows = Rows::new(&mondays("FREQ=WEEKLY;COUNT=3"), &[]);
    delete(&mut rows, "20270607T130000Z", ThisEvent);
    delete(&mut rows, "20270621T130000Z", ThisEvent);
    assert_eq!(agenda(&rows), ["2027-06-14 09:00 Standup"]);
    let id = rows.0[0].id.clone();
    let last = delete(&mut rows, "20270614T130000Z", ThisEvent);
    assert_eq!(last.delete, [id]);
    assert!(rows.0.is_empty());
}

#[test]
fn an_occurrence_that_does_not_exist_cannot_be_edited() {
    let mut event = mondays("FREQ=WEEKLY;COUNT=3");
    exclude(&mut event, &["20270614T130000Z"]);
    let mut cancelled = override_of(&event, "20270621T130000Z", nine_to_ten("2027-06-21"), "");
    cancelled.status = EventStatus::Cancelled;
    for original in [
        "20270614T130000Z",
        "20270621T130000Z",
        "20270628T130000Z",
        "20270615",
    ] {
        for scope in [ThisEvent, ThisAndFollowing, AllEvents] {
            let result = edit_occurrence(
                &event,
                std::slice::from_ref(&cancelled),
                &key(original),
                scope,
                &event,
                &tz(NEW_YORK),
            );
            assert!(
                matches!(result, Err(Error::NotFound(_))),
                "{original} {result:?}"
            );
        }
    }
}

#[test]
fn an_edit_that_ends_before_it_starts_is_refused() {
    let rows = Rows::new(&mondays("FREQ=WEEKLY"), &[]);
    for scope in [ThisEvent, ThisAndFollowing, AllEvents] {
        let result = try_edit(&rows, "20270614T130000Z", scope, |edited| {
            edited.time = timed("2027-06-14T09:00", "2027-06-14T08:00", NEW_YORK);
        });
        assert!(matches!(result, Err(Error::InvalidTime(_))));
    }
}

// ---- This and following ----

#[test]
fn splitting_an_endless_series_ends_the_first_half_the_day_before() {
    let mut rows = Rows::new(&mondays("FREQ=WEEKLY"), &[]);
    let old = rows.0[0].clone();
    let changes = edit(&mut rows, "20270621T130000Z", ThisAndFollowing, |edited| {
        edited.title = "Sync".into();
        edited.time = timed("2027-06-21T14:00", "2027-06-21T15:00", NEW_YORK);
    });
    let [head, tail] = changes.upsert.as_slice() else {
        panic!("two rows change")
    };
    assert_eq!(head.id, old.id);
    // The end of June 20 in New York, as Google writes it.
    assert_eq!(rules(head), ["FREQ=WEEKLY;UNTIL=20270621T035959Z"]);
    assert_ne!(tail.id, old.id);
    assert_ne!(tail.uid, old.uid);
    assert_eq!(rules(tail), ["FREQ=WEEKLY"]);
    assert_eq!(
        rows.agenda("2027-06-01", "2027-07-01", NEW_YORK),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-14 09:00 Standup",
            "2027-06-21 14:00 Sync",
            "2027-06-28 14:00 Sync",
        ]
    );
}

#[test]
fn splitting_a_counted_series_keeps_the_total() {
    let mut rows = Rows::new(&mondays("FREQ=WEEKLY;COUNT=5"), &[]);
    let changes = edit(&mut rows, "20270621T130000Z", ThisAndFollowing, |edited| {
        edited.title = "Sync".into();
    });
    assert_eq!(rules(&changes.upsert[1]), ["FREQ=WEEKLY;COUNT=3"]);
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-14 09:00 Standup",
            "2027-06-21 09:00 Sync",
            "2027-06-28 09:00 Sync",
            "2027-07-05 09:00 Sync",
        ]
    );
}

#[test]
fn a_new_count_in_a_split_counts_from_this_occurrence() {
    let mut rows = Rows::new(&mondays("FREQ=WEEKLY;COUNT=5"), &[]);
    edit(&mut rows, "20270621T130000Z", ThisAndFollowing, |edited| {
        set_rule(edited, "FREQ=WEEKLY;COUNT=2");
    });
    assert_eq!(agenda(&rows).len(), 4);
}

#[test]
fn splitting_at_the_first_occurrence_changes_the_whole_series() {
    let event = mondays("FREQ=WEEKLY;COUNT=3");
    let change = |edited: &mut Event| edited.title = "Sync".into();
    let rows = Rows::new(&event, &[]);
    let following = try_edit(&rows, "20270607T130000Z", ThisAndFollowing, change).unwrap();
    let all = try_edit(&rows, "20270607T130000Z", AllEvents, change).unwrap();
    assert_eq!(following, all);
    assert_eq!(all.upsert.len(), 1);
    assert_eq!(all.upsert[0].id, event.id);
}

#[test]
fn splitting_at_the_last_occurrence_leaves_one_in_the_new_series() {
    let mut rows = Rows::new(&mondays("FREQ=WEEKLY;COUNT=3"), &[]);
    edit(&mut rows, "20270621T130000Z", ThisAndFollowing, |edited| {
        edited.title = "Last".into();
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-14 09:00 Standup",
            "2027-06-21 09:00 Last",
        ]
    );
}

#[test]
fn overrides_and_exclusions_go_to_their_side_of_a_split() {
    let mut event = mondays("FREQ=WEEKLY;COUNT=8");
    exclude(&mut event, &["20270614T130000Z", "20270712T130000Z"]);
    let before = override_of(
        &event,
        "20270621T130000Z",
        nine_to_ten("2027-06-22"),
        "Before",
    );
    let mut after = override_of(
        &event,
        "20270705T130000Z",
        nine_to_ten("2027-07-06"),
        "After",
    );
    after.remote_id = Some("old instance".into());
    let mut rows = Rows::new(&event, &[before.clone(), after.clone()]);
    edit(&mut rows, "20270628T130000Z", ThisAndFollowing, |edited| {
        edited.title = "Sync".into();
        edited.time = timed("2027-06-28T13:00", "2027-06-28T14:00", NEW_YORK);
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-22 09:00 Before",
            "2027-06-28 13:00 Sync",
            "2027-07-06 09:00 After",
            "2027-07-19 13:00 Sync",
            "2027-07-26 13:00 Sync",
        ]
    );
    let [head, tail] = rows.series()[..] else {
        panic!("two series")
    };
    assert_eq!(rows.overrides(head)[0].id, before.id);
    let moved = &rows.overrides(tail)[0];
    assert_eq!(moved.id, after.id);
    assert_eq!(
        moved.override_of.as_ref().unwrap().key,
        key("20270705T170000Z")
    );
    assert_eq!(moved.remote_id, None);
    let excluded = |event: &Event| event.recurrence.as_ref().unwrap().excluded_dates.clone();
    assert_eq!(excluded(head), [key("20270614T130000Z")]);
    assert_eq!(excluded(tail), [key("20270712T170000Z")]);
}

#[test]
fn a_split_with_another_rule_drops_what_no_longer_matches() {
    let mut event = mondays("FREQ=WEEKLY");
    exclude(&mut event, &["20270705T130000Z", "20270712T130000Z"]);
    let kept = override_of(
        &event,
        "20270719T130000Z",
        nine_to_ten("2027-07-20"),
        "Kept",
    );
    let dropped = override_of(
        &event,
        "20270726T130000Z",
        nine_to_ten("2027-07-27"),
        "Dropped",
    );
    let mut rows = Rows::new(&event, &[kept, dropped.clone()]);
    let changes = edit(&mut rows, "20270621T130000Z", ThisAndFollowing, |edited| {
        set_rule(edited, "FREQ=WEEKLY;INTERVAL=2");
    });
    assert_eq!(changes.delete, [dropped.id]);
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-14 09:00 Standup",
            "2027-06-21 09:00 Standup",
            "2027-07-20 09:00 Kept",
        ]
    );
}

#[test]
fn a_split_at_an_overridden_occurrence_keeps_its_own_time() {
    let event = mondays("FREQ=WEEKLY;COUNT=4");
    let moved = override_of(
        &event,
        "20270621T130000Z",
        timed("2027-06-22T16:00", "2027-06-22T17:00", NEW_YORK),
        "Standup",
    );
    let mut rows = Rows::new(&event, &[moved]);
    edit(&mut rows, "20270621T130000Z", ThisAndFollowing, |edited| {
        edited.title = "Sync".into();
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-14 09:00 Standup",
            "2027-06-22 16:00 Sync",
            "2027-06-28 09:00 Sync",
        ]
    );
}

#[test]
fn a_split_that_stops_repeating_leaves_a_single_event() {
    let event = mondays("FREQ=WEEKLY");
    let later = override_of(
        &event,
        "20270628T130000Z",
        nine_to_ten("2027-06-29"),
        "Later",
    );
    let mut rows = Rows::new(&event, &[later]);
    edit(&mut rows, "20270621T130000Z", ThisAndFollowing, |edited| {
        edited.title = "Final".into();
        edited.recurrence = None;
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-14 09:00 Standup",
            "2027-06-21 09:00 Final",
        ]
    );
}

#[test]
fn a_split_on_the_day_the_clocks_change_keeps_the_usual_time() {
    let event = series(
        timed("2027-03-07T02:30", "2027-03-07T03:00", NEW_YORK),
        &["FREQ=WEEKLY"],
    );
    let mut rows = Rows::new(&event, &[]);
    // The occurrence shows 03:30 because 02:30 doesn't exist that night.
    edit(&mut rows, "20270314T073000Z", ThisAndFollowing, |edited| {
        assert_eq!(
            edited.time,
            timed("2027-03-14T03:30", "2027-03-14T04:00", NEW_YORK)
        );
        edited.title = "Backup".into();
    });
    assert_eq!(
        rows.agenda("2027-03-01", "2027-03-25", NEW_YORK),
        [
            "2027-03-07 02:30 Standup",
            "2027-03-14 03:30 Backup",
            "2027-03-21 02:30 Backup",
        ]
    );
}

#[test]
fn deleting_this_and_following_ends_the_series() {
    let event = mondays("FREQ=WEEKLY;COUNT=5");
    let later = override_of(
        &event,
        "20270628T130000Z",
        nine_to_ten("2027-06-29"),
        "Later",
    );
    let mut rows = Rows::new(&event, std::slice::from_ref(&later));
    let changes = delete(&mut rows, "20270621T130000Z", ThisAndFollowing);
    assert_eq!(changes.delete, [later.id]);
    assert_eq!(
        agenda(&rows),
        ["2027-06-07 09:00 Standup", "2027-06-14 09:00 Standup"]
    );
}

#[test]
fn deleting_from_the_first_remaining_occurrence_deletes_the_series() {
    let mut event = mondays("FREQ=WEEKLY;COUNT=5");
    exclude(&mut event, &["20270607T130000Z"]);
    let mut rows = Rows::new(&event, &[]);
    let changes = delete(&mut rows, "20270614T130000Z", ThisAndFollowing);
    assert_eq!(changes.delete, [event.id]);
    assert!(changes.upsert.is_empty());
}

#[test]
fn a_split_within_a_day_ends_right_before_the_occurrence() {
    let event = mondays("FREQ=DAILY;BYHOUR=9,13,17;COUNT=6");
    let mut rows = Rows::new(&event, &[]);
    edit(&mut rows, "20270607T170000Z", ThisAndFollowing, |edited| {
        edited.title = "Sync".into();
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-07 13:00 Sync",
            "2027-06-07 17:00 Sync",
            "2027-06-08 09:00 Sync",
            "2027-06-08 13:00 Sync",
            "2027-06-08 17:00 Sync",
        ]
    );
}

#[test]
fn all_day_and_floating_series_split_with_their_own_until_type() {
    let day = series(all_day("2027-06-07", "2027-06-08"), &["FREQ=DAILY;COUNT=5"]);
    let mut rows = Rows::new(&day, &[]);
    let changes = edit(&mut rows, "20270609", ThisAndFollowing, |edited| {
        edited.title = "Sync".into();
    });
    assert_eq!(rules(&changes.upsert[0]), ["FREQ=DAILY;UNTIL=20270608"]);
    assert_eq!(rules(&changes.upsert[1]), ["FREQ=DAILY;COUNT=3"]);
    assert_eq!(agenda(&rows).len(), 5);

    let floats = series(
        floating("2027-06-07T08:00", "2027-06-07T09:00"),
        &["FREQ=DAILY;COUNT=5"],
    );
    let mut rows = Rows::new(&floats, &[]);
    let changes = delete(&mut rows, "20270609T080000", ThisAndFollowing);
    assert_eq!(
        rules(&changes.upsert[0]),
        ["FREQ=DAILY;UNTIL=20270608T235959"]
    );
    assert_eq!(agenda(&rows).len(), 2);
}

#[test]
fn a_split_at_an_extra_date_keeps_the_rule_on_its_own_days() {
    let mut event = mondays("FREQ=WEEKLY;COUNT=4");
    add_dates(&mut event, &["20270616T180000Z", "20270630T180000Z"]);
    let mut rows = Rows::new(&event, &[]);
    let before = agenda(&rows);
    edit(&mut rows, "20270616T180000Z", ThisAndFollowing, |_| {});
    assert_eq!(agenda(&rows), before);

    // Every other week counts from the start, which a split between weeks would lose.
    let mut event = mondays("FREQ=WEEKLY;INTERVAL=2;COUNT=4");
    add_dates(&mut event, &["20270616T180000Z"]);
    let rows = Rows::new(&event, &[]);
    let result = try_edit(&rows, "20270616T180000Z", ThisAndFollowing, |_| {});
    assert!(matches!(result, Err(Error::InvalidRecurrence(_))));
}

// ---- All events ----

#[test]
fn editing_the_content_of_all_events_touches_only_the_series() {
    let mut event = mondays("FREQ=WEEKLY;COUNT=4;X-CUSTOM=1");
    event.remote_id = Some("remote".into());
    event.raw = Some("{\"kept\":true}".into());
    exclude(&mut event, &["20270628"]);
    let moved = override_of(
        &event,
        "20270614T130000Z",
        nine_to_ten("2027-06-15"),
        "Moved",
    );
    let mut rows = Rows::new(&event, &[moved]);
    let changes = edit(&mut rows, "20270621T130000Z", AllEvents, |edited| {
        edited.title = "Sync".into();
    });
    assert!(changes.delete.is_empty());
    assert_eq!(changes.upsert.len(), 1);
    let expected = Event {
        title: "Sync".into(),
        sequence: event.sequence + 1,
        ..event
    };
    assert_eq!(changes.upsert[0], expected);
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Sync",
            "2027-06-15 09:00 Moved",
            "2027-06-21 09:00 Sync"
        ]
    );
}

#[test]
fn moving_all_events_takes_overrides_and_exclusions_along() {
    let mut event = mondays("FREQ=WEEKLY;BYDAY=MO;UNTIL=20270712T130000Z");
    exclude(&mut event, &["20270614T130000Z"]);
    let moved = override_of(
        &event,
        "20270621T130000Z",
        nine_to_ten("2027-06-25"),
        "Moved",
    );
    let retitled = override_of(
        &event,
        "20270628T130000Z",
        nine_to_ten("2027-06-28"),
        "Retitled",
    );
    let mut rows = Rows::new(&event, &[moved, retitled]);
    // From the July 5 occurrence: a day later and at 14:00, half an hour longer.
    edit(&mut rows, "20270705T130000Z", AllEvents, |edited| {
        edited.time = timed("2027-07-06T14:00", "2027-07-06T15:30", NEW_YORK);
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-08 14:00 Standup",
            "2027-06-25 09:00 Moved",
            "2027-06-29 14:00 Retitled",
            "2027-07-06 14:00 Standup",
            "2027-07-13 14:00 Standup",
        ]
    );
    let event = rows.0[0].clone();
    assert_eq!(
        event.time,
        timed("2027-06-08T14:00", "2027-06-08T15:30", NEW_YORK)
    );
    assert_eq!(
        rules(&event),
        ["FREQ=WEEKLY;BYDAY=TU;UNTIL=20270714T035959Z"]
    );
    assert_eq!(
        event.recurrence.as_ref().unwrap().excluded_dates,
        [key("20270615T180000Z")]
    );
    let retitled = rows
        .overrides(&event)
        .into_iter()
        .find(|row| row.title == "Retitled");
    assert_eq!(
        retitled.unwrap().time,
        timed("2027-06-29T14:00", "2027-06-29T15:30", NEW_YORK)
    );
}

#[test]
fn moving_all_events_from_after_a_clock_change_keeps_the_wall_time() {
    let event = series(
        timed("2027-03-01T09:00", "2027-03-01T10:00", NEW_YORK),
        &["FREQ=WEEKLY"],
    );
    let mut rows = Rows::new(&event, &[]);
    edit(&mut rows, "20270315T130000Z", AllEvents, |edited| {
        edited.time = timed("2027-03-15T10:00", "2027-03-15T11:00", NEW_YORK);
    });
    assert_eq!(
        rows.agenda("2027-03-01", "2027-03-20", NEW_YORK),
        [
            "2027-03-01 10:00 Standup",
            "2027-03-08 10:00 Standup",
            "2027-03-15 10:00 Standup",
        ]
    );
}

#[test]
fn editing_all_events_from_a_moved_occurrence_moves_only_by_the_new_change() {
    let event = mondays("FREQ=WEEKLY;COUNT=3");
    let moved = override_of(
        &event,
        "20270614T130000Z",
        timed("2027-06-16T15:00", "2027-06-16T16:00", NEW_YORK),
        "Standup",
    );
    let mut rows = Rows::new(&event, &[moved]);
    edit(&mut rows, "20270614T130000Z", AllEvents, |edited| {
        edited.title = "Sync".into();
        edited.time = timed("2027-06-16T16:00", "2027-06-16T17:00", NEW_YORK);
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 10:00 Sync",
            "2027-06-16 16:00 Sync",
            "2027-06-21 10:00 Sync"
        ]
    );
}

#[test]
fn a_new_pattern_for_all_events_starts_on_its_first_match() {
    let mut event = mondays("FREQ=WEEKLY;COUNT=20");
    exclude(&mut event, &["20270614T130000Z", "20270621T130000Z"]);
    let mut rows = Rows::new(&event, &[]);
    edit(&mut rows, "20270628T130000Z", AllEvents, |edited| {
        set_rule(edited, "FREQ=WEEKLY;BYDAY=WE;COUNT=3");
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-09 09:00 Standup",
            "2027-06-16 09:00 Standup",
            "2027-06-23 09:00 Standup"
        ]
    );
    assert!(
        rows.0[0]
            .recurrence
            .as_ref()
            .unwrap()
            .excluded_dates
            .is_empty()
    );
}

#[test]
fn a_new_end_for_all_events_drops_overrides_past_it() {
    let event = mondays("FREQ=WEEKLY");
    let near = override_of(
        &event,
        "20270614T130000Z",
        nine_to_ten("2027-06-15"),
        "Near",
    );
    let far = override_of(&event, "20270712T130000Z", nine_to_ten("2027-07-13"), "Far");
    let mut rows = Rows::new(&event, &[near, far.clone()]);
    let changes = edit(&mut rows, "20270607T130000Z", AllEvents, |edited| {
        set_rule(edited, "FREQ=WEEKLY;COUNT=3");
    });
    assert_eq!(changes.delete, [far.id]);
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 09:00 Standup",
            "2027-06-15 09:00 Near",
            "2027-06-21 09:00 Standup"
        ]
    );
}

#[test]
fn turning_off_repeating_for_all_events_leaves_the_first_one() {
    let event = mondays("FREQ=WEEKLY");
    let moved = override_of(
        &event,
        "20270614T130000Z",
        nine_to_ten("2027-06-15"),
        "Moved",
    );
    let mut rows = Rows::new(&event, &[moved]);
    edit(&mut rows, "20270621T130000Z", AllEvents, |edited| {
        edited.recurrence = None;
    });
    assert_eq!(rows.0.len(), 1);
    assert_eq!(agenda(&rows), ["2027-06-07 09:00 Standup"]);
}

#[test]
fn a_series_can_become_all_day_and_timed_again() {
    let mut event = mondays("FREQ=WEEKLY;COUNT=4");
    exclude(&mut event, &["20270614T130000Z"]);
    let mut rows = Rows::new(&event, &[]);
    edit(&mut rows, "20270621T130000Z", AllEvents, |edited| {
        edited.time = all_day("2027-06-21", "2027-06-22");
    });
    assert_eq!(rows.0[0].time, all_day("2027-06-07", "2027-06-08"));
    assert_eq!(
        dates(&rows.0[0], "2027-06-01", "2027-08-01"),
        ["20270607", "20270621", "20270628"]
    );
    edit(&mut rows, "20270621", AllEvents, |edited| {
        edited.time = nine_to_ten("2027-06-21");
    });
    assert_eq!(rows.0[0].time, event.time);
    assert_eq!(
        rows.0[0].recurrence.as_ref().unwrap().excluded_dates,
        event.recurrence.as_ref().unwrap().excluded_dates
    );
}

#[test]
fn changing_the_zone_of_all_events_keeps_the_clock_time() {
    let mut event = mondays("FREQ=WEEKLY;UNTIL=20270628T130000Z");
    exclude(&mut event, &["20270614T130000Z"]);
    let mut rows = Rows::new(&event, &[]);
    edit(&mut rows, "20270621T130000Z", AllEvents, |edited| {
        edited.time = timed(
            "2027-06-21T09:00",
            "2027-06-21T10:00",
            "America/Los_Angeles",
        );
    });
    assert_eq!(
        agenda(&rows),
        [
            "2027-06-07 12:00 Standup",
            "2027-06-21 12:00 Standup",
            "2027-06-28 12:00 Standup"
        ]
    );
}

#[test]
fn monthly_patterns_follow_a_move_to_another_day() {
    let check = |start: &str, rule: &str, original: &str, to: &str, expected: &[&str]| {
        let event = series(all_day(start, &next_day(start)), &[rule]);
        let mut rows = Rows::new(&event, &[]);
        edit(&mut rows, original, AllEvents, |edited| {
            edited.time = all_day(to, &next_day(to));
        });
        let found = dates(&rows.0[0], "2027-01-01", "2028-01-01");
        assert_eq!(found[..expected.len()], *expected, "{rule} to {to}");
    };
    // The 15th becomes the 17th.
    check(
        "2027-01-15",
        "FREQ=MONTHLY;BYMONTHDAY=15",
        "20270315",
        "2027-03-17",
        &["20270117", "20270217", "20270317"],
    );
    // The third Tuesday becomes the third Wednesday, also in September, where the day
    // after the third Tuesday is the fourth Wednesday.
    check(
        "2027-05-18",
        "FREQ=MONTHLY;BYDAY=3TU",
        "20270615",
        "2027-06-16",
        &["20270519", "20270616", "20270721", "20270818", "20270915"],
    );
    // The last Friday becomes the last Thursday.
    check(
        "2027-01-29",
        "FREQ=MONTHLY;BYDAY=-1FR",
        "20270226",
        "2027-02-25",
        &["20270128", "20270225", "20270325"],
    );
    // A plain monthly rule takes its day from the occurrence that was moved.
    check(
        "2027-01-30",
        "FREQ=MONTHLY",
        "20270430",
        "2027-05-01",
        &["20270201", "20270301", "20270401"],
    );
}

fn next_day(date: &str) -> String {
    let date: jiff::civil::Date = date.parse().unwrap();
    date.tomorrow().unwrap().to_string()
}

#[test]
fn an_exclusion_stays_with_its_month_when_a_weekday_pattern_moves() {
    // September's third Tuesday is the 21st, and the 22nd is its fourth Wednesday.
    let mut event = series(
        all_day("2027-05-18", "2027-05-19"),
        &["FREQ=MONTHLY;BYDAY=3TU"],
    );
    exclude(&mut event, &["20270921"]);
    let mut rows = Rows::new(&event, &[]);
    edit(&mut rows, "20270615", AllEvents, |edited| {
        edited.time = all_day("2027-06-16", "2027-06-17");
    });
    assert_eq!(
        dates(&rows.0[0], "2027-08-01", "2027-11-01"),
        ["20270818", "20271020"]
    );
}

#[test]
fn alternating_weeks_keep_their_grouping_when_moved_across_a_week_edge() {
    let event = series(
        timed("2027-06-08T09:00", "2027-06-08T10:00", NEW_YORK),
        &["FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SA"],
    );
    let mut rows = Rows::new(&event, &[]);
    let before = expand_in(&event, "2027-06-01", "2027-09-01", NEW_YORK);
    edit(&mut rows, "20270612T130000Z", AllEvents, |edited| {
        edited.time = nine_to_ten("2027-06-14");
    });
    let after = expand_in(&rows.0[0], "2027-06-03", "2027-09-03", NEW_YORK);
    let moved: Vec<_> = before
        .iter()
        .map(|o| o.start + SignedDuration::from_hours(48))
        .collect();
    let after: Vec<_> = after.iter().map(|o| o.start).collect();
    assert_eq!(after, moved);
}

#[test]
fn a_rule_that_cannot_follow_a_move_is_an_error_rather_than_a_guess() {
    for rule in [
        "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
        "FREQ=MONTHLY;BYMONTHDAY=7,30",
        "FREQ=YEARLY;BYWEEKNO=23",
    ] {
        let rows = Rows::new(&mondays(rule), &[]);
        let result = try_edit(&rows, "20270607T130000Z", AllEvents, |edited| {
            edited.time = nine_to_ten("2027-06-08");
        });
        assert!(
            matches!(result, Err(Error::InvalidRecurrence(_))),
            "{rule}: {result:?}"
        );
        // The time of day can still change.
        let later = try_edit(&rows, "20270607T130000Z", AllEvents, |edited| {
            edited.time = timed("2027-06-07T10:00", "2027-06-07T11:00", NEW_YORK);
        });
        assert!(later.is_ok(), "{rule}: {later:?}");
    }
}

#[test]
fn deleting_all_events_deletes_the_series_row() {
    let event = mondays("FREQ=WEEKLY");
    let moved = override_of(
        &event,
        "20270614T130000Z",
        nine_to_ten("2027-06-15"),
        "Moved",
    );
    let mut rows = Rows::new(&event, &[moved]);
    let changes = delete(&mut rows, "20270621T130000Z", AllEvents);
    assert_eq!(changes.delete, [event.id]);
    assert!(rows.0.is_empty());
}

// ---- Every kind of rule, every occurrence ----

/// Series of many shapes, each with an exclusion, a moved and a cancelled occurrence.
fn zoo() -> Vec<Rows> {
    let clock = |start: &str| {
        timed(
            &format!("{start}T09:00"),
            &format!("{start}T10:00"),
            NEW_YORK,
        )
    };
    let mut zoo = Vec::new();
    for (time, rule) in [
        (clock("2027-02-26"), "FREQ=DAILY;COUNT=20"),
        (
            clock("2027-02-26"),
            "FREQ=DAILY;INTERVAL=3;UNTIL=20270420T130000Z",
        ),
        (
            clock("2027-03-01"),
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TH,SU;COUNT=12",
        ),
        (
            clock("2027-03-02"),
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=SU;COUNT=9",
        ),
        (clock("2027-03-03"), "FREQ=WEEKLY;BYDAY=MO;COUNT=9"),
        (clock("2027-01-31"), "FREQ=MONTHLY;COUNT=6"),
        (clock("2027-01-19"), "FREQ=MONTHLY;BYDAY=3TU;UNTIL=20271231"),
        (
            clock("2027-01-29"),
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=7",
        ),
        (clock("2027-01-05"), "FREQ=YEARLY;COUNT=7"),
        (clock("2027-03-12"), "FREQ=DAILY;BYHOUR=9,17;COUNT=11"),
        (clock("2027-03-13"), "FREQ=HOURLY;INTERVAL=7;COUNT=12"),
        (
            timed("2027-03-11T02:30", "2027-03-11T03:00", NEW_YORK),
            "FREQ=DAILY;COUNT=8",
        ),
        (
            timed("2027-11-04T01:30", "2027-11-04T01:45", NEW_YORK),
            "FREQ=DAILY;COUNT=8",
        ),
        (
            all_day("2027-03-10", "2027-03-12"),
            "FREQ=WEEKLY;BYDAY=WE,FR;COUNT=9",
        ),
        (
            floating("2027-03-12T08:00", "2027-03-12T08:30"),
            "FREQ=DAILY;UNTIL=20270322T080000",
        ),
    ] {
        let mut event = series(time, &[rule]);
        let found = expand_in(&event, "2027-01-01", "2035-01-01", NEW_YORK);
        assert!(found.len() >= 6, "{rule}");
        event.recurrence.as_mut().unwrap().excluded_dates = vec![found[1].key.clone()];
        let time = occurrence_time(&event, &[], &found[4].key, &tz(NEW_YORK)).unwrap();
        let shifted = match time {
            EventTime::AllDay { start, end } => EventTime::AllDay {
                start: start.tomorrow().unwrap(),
                end: end.tomorrow().unwrap(),
            },
            EventTime::Timed {
                start,
                start_zone,
                end,
                end_zone,
            } => EventTime::Timed {
                start: start.checked_add(SignedDuration::from_mins(50)).unwrap(),
                start_zone,
                end: end.checked_add(SignedDuration::from_mins(50)).unwrap(),
                end_zone,
            },
        };
        let moved = override_of(&event, &found[4].key.to_string(), shifted, "Moved");
        let mut cancelled = override_of(
            &event,
            &found[5].key.to_string(),
            event.time.clone(),
            "Cancelled",
        );
        cancelled.status = EventStatus::Cancelled;
        zoo.push(Rows::new(&event, &[moved, cancelled]));
    }
    zoo
}

fn occurrences(rows: &Rows) -> Vec<daze_core::model::Occurrence> {
    let event = &rows.0[0];
    let wide = window("2027-01-01", "2035-01-01");
    expand(event, &rows.overrides(event), wide, &tz(NEW_YORK)).unwrap()
}

fn whole_agenda(rows: &Rows) -> Vec<String> {
    rows.agenda("2027-01-01", "2035-01-01", NEW_YORK)
}

#[test]
fn splitting_anywhere_without_changing_anything_changes_nothing_on_the_calendar() {
    for rows in zoo() {
        let before = whole_agenda(&rows);
        for occurrence in occurrences(&rows) {
            let original = occurrence.key.to_string();
            let mut split = rows.clone();
            // The title of an override would become the title of the new series.
            let title = rows.0[0].title.clone();
            edit(&mut split, &original, ThisAndFollowing, |edited| {
                edited.title = title
            });
            let after: Vec<_> = whole_agenda(&split);
            let same_times = |agenda: &[String]| -> Vec<String> {
                agenda.iter().map(|line| line[..16].to_string()).collect()
            };
            let rule = &rules(&rows.0[0])[0];
            assert_eq!(
                same_times(&after),
                same_times(&before),
                "{rule} at {original}"
            );
        }
    }
}

#[test]
fn deleting_in_every_scope_removes_exactly_what_it_names() {
    for rows in zoo() {
        let all = occurrences(&rows);
        let rule = &rules(&rows.0[0])[0];
        for target in &all {
            let left = |scope: EditScope| {
                let mut rows = rows.clone();
                delete(&mut rows, &target.key.to_string(), scope);
                match rows.0.is_empty() {
                    true => Vec::new(),
                    false => occurrences(&rows).into_iter().map(|o| o.key).collect(),
                }
            };
            let keep = |keep: &dyn Fn(&daze_core::model::OccurrenceKey) -> bool| -> Vec<_> {
                all.iter()
                    .map(|o| o.key.clone())
                    .filter(|k| keep(k))
                    .collect()
            };
            assert_eq!(left(ThisEvent), keep(&|k| *k != target.key), "{rule}");
            assert_eq!(left(ThisAndFollowing), keep(&|k| *k < target.key), "{rule}");
            assert!(left(AllEvents).is_empty());
        }
    }
}

#[test]
fn moving_all_events_later_in_the_day_moves_each_one_from_wherever_it_is_done() {
    for rows in zoo() {
        let event = rows.0[0].clone();
        let rule = &rules(&event)[0];
        // Hours named in the rule can't follow, and hourly rules have no fixed clock time.
        if event.time.is_all_day() || rule.contains("BYHOUR") || rule.contains("HOURLY") {
            continue;
        }
        // Nights with a clock change are left out: an hour on the clock isn't one there.
        let quiet = event.time != timed("2027-03-11T02:30", "2027-03-11T03:00", NEW_YORK)
            && event.time != timed("2027-11-04T01:30", "2027-11-04T01:45", NEW_YORK);
        if !quiet {
            continue;
        }
        let before = occurrences(&rows);
        for target in before.iter().filter(|o| !o.is_override) {
            let mut moved = rows.clone();
            edit(&mut moved, &target.key.to_string(), AllEvents, |edited| {
                if let EventTime::Timed { start, end, .. } = &mut edited.time {
                    *start = start.checked_add(SignedDuration::from_hours(3)).unwrap();
                    *end = end.checked_add(SignedDuration::from_hours(3)).unwrap();
                }
            });
            let after = occurrences(&moved);
            assert_eq!(after.len(), before.len(), "{rule}");
            let hours = |is_override: bool| if is_override { 0 } else { 3 };
            let expected: Vec<_> = before
                .iter()
                .map(|o| o.start + SignedDuration::from_hours(hours(o.is_override)))
                .collect();
            let found: Vec<_> = after.iter().map(|o| o.start).collect();
            assert_eq!(found, expected, "{rule} from {}", target.key);
        }
    }
}

#[test]
fn an_editor_that_already_moved_the_weekday_gets_the_same_result() {
    let mut event = mondays("FREQ=WEEKLY;BYDAY=MO;COUNT=4");
    exclude(&mut event, &["20270621T130000Z"]);
    for scope in [AllEvents, ThisAndFollowing] {
        let to_tuesday = |rule: Option<&str>| {
            let mut rows = Rows::new(&event, &[]);
            edit(&mut rows, "20270614T130000Z", scope, |edited| {
                edited.time = nine_to_ten("2027-06-15");
                if let Some(rule) = rule {
                    set_rule(edited, rule);
                }
            });
            agenda(&rows)
        };
        let expected = to_tuesday(None);
        assert_eq!(expected.len(), 3);
        assert_eq!(expected[1], "2027-06-15 09:00 Standup");
        assert_eq!(to_tuesday(Some("FREQ=WEEKLY;BYDAY=TU;COUNT=4")), expected);
    }
}

#[test]
fn editing_a_series_with_an_absurd_rule_never_panics() {
    for rule in [
        "FREQ=SECONDLY",
        "FREQ=MINUTELY;BYDAY=MO;COUNT=4000000000",
        "FREQ=DAILY;COUNT=4294967295",
        "FREQ=MONTHLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=YEARLY;INTERVAL=65535",
        "garbage",
    ] {
        let event = mondays(rule);
        for original in [
            "20270607T130000Z",
            "20270614T130000Z",
            "99990601T130000Z",
            "00010101",
        ] {
            for scope in [ThisEvent, ThisAndFollowing, AllEvents] {
                let mut edited = event.clone();
                edited.time = nine_to_ten("9999-12-28");
                let device = tz(NEW_YORK);
                let _ = edit_occurrence(&event, &[], &key(original), scope, &edited, &device);
                let _ = delete_occurrence(&event, &[], &key(original), scope, &device);
            }
        }
    }
}

#[test]
fn editing_a_series_with_thousands_of_overrides_checks_them_in_one_pass() {
    let first: jiff::civil::Date = "2015-01-01".parse().unwrap();
    let event = series(
        timed("2015-01-01T09:00", "2015-01-01T10:00", NEW_YORK),
        &["FREQ=DAILY;COUNT=5000"],
    );
    let overrides: Vec<_> = (0..2_000)
        .map(|n| {
            let day = first.saturating_add(jiff::Span::new().days(n * 2));
            let name = day.strftime("%Y%m%d").to_string();
            let time = timed(&format!("{day}T15:00"), &format!("{day}T16:00"), NEW_YORK);
            override_of(&event, &name, time, "Changed")
        })
        .collect();
    let rows = Rows::new(&event, &overrides);
    // A new end means every override has to be checked against the new rule. Walking the
    // counted rule once for each would be 2,000 times up to 4,000 days, far past the
    // budget of 250,000 for one series.
    let began = std::time::Instant::now();
    let changes = try_edit(&rows, "20150102T140000Z", AllEvents, |edited| {
        set_rule(edited, "FREQ=DAILY;COUNT=2000");
    });
    let took = began.elapsed();
    assert!(took < std::time::Duration::from_secs(5), "took {took:?}");
    assert_eq!(changes.unwrap().delete.len(), 1_000);
}
