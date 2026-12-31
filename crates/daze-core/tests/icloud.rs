//! iCloud calendars through the engine, over a system store that lives in memory.

mod engine_support;

use std::sync::Arc;

use daze_core::engine::{CalendarPatch, MirroringDraft, OccurrenceItem, Repeat, SeriesStart};
use daze_core::model::*;
use daze_core::platform::*;
use daze_core::recur::EditScope;
use daze_core::{DraftField, Error};
use engine_support::system::*;
use engine_support::*;
use jiff::{SignedDuration, Timestamp};

fn calendar_named(bench: &Bench, name: &str) -> Calendar {
    let mut calendars = bench.engine.calendars().unwrap();
    calendars.retain(|calendar| calendar.name == name);
    assert_eq!(calendars.len(), 1, "calendars named {name}");
    calendars.remove(0)
}

fn names(bench: &Bench) -> Vec<String> {
    let calendars = bench.engine.calendars().unwrap();
    calendars.into_iter().map(|c| c.name).collect()
}

/// Standup, every Monday at 9:00 from January 4, 2027.
fn standup(system: &FakeSystem) {
    system.add(repeating(
        system_event(
            "work",
            "standup",
            "Standup",
            "2027-01-04T09:00",
            "2027-01-04T09:30",
        ),
        weekly_rule(),
    ));
}

fn edit(
    bench: &Bench,
    at: &OccurrenceItem,
    scope: EditScope,
    change: impl FnOnce(&mut daze_core::engine::EventDraft),
) -> daze_core::Result<EventId> {
    let mut draft = bench.engine.draft_for_editing(&at.event_id, &at.key)?;
    change(&mut draft);
    bench.engine.save_event(&draft, scope)
}

fn refused_field(result: daze_core::Result<EventId>) -> DraftField {
    match result {
        Err(Error::InvalidDraft { field, .. }) => field,
        other => panic!("{other:?}"),
    }
}

fn moved(start: &str, end: &str) -> SystemChange {
    SystemChange::Time {
        start: ny(start),
        end: ny(end),
        all_day: false,
        time_zone: Some(NEW_YORK.to_string()),
    }
}

// ----- Reading -----

#[test]
fn icloud_and_local_events_are_shown_together_in_order() {
    let (bench, system) = icloud_bench();
    bench.add("Local lunch", timed("2027-01-04T12:00", "2027-01-04T13:00"));
    bench.add("Local dawn", timed("2027-01-04T06:00", "2027-01-04T07:00"));
    standup(&system);
    // It runs past midnight, into the day that is asked for.
    system.add(system_event(
        "home",
        "party",
        "Party",
        "2027-01-03T22:00",
        "2027-01-04T02:00",
    ));
    let shown = bench
        .engine
        .occurrences(Window::new(ny("2027-01-04T00:00"), ny("2027-01-05T00:00")))
        .unwrap();
    let titles: Vec<&str> = shown.iter().map(|o| o.title.as_str()).collect();
    assert_eq!(titles, ["Party", "Local dawn", "Standup", "Local lunch"]);
}

#[test]
fn a_repeating_icloud_event_keeps_its_clock_time_when_the_clocks_change() {
    let (bench, system) = icloud_bench();
    standup(&system);
    assert_eq!(
        bench.list("2027-03-08", "2027-03-16"),
        ["2027-03-08T09:00 Standup", "2027-03-15T09:00 Standup"]
    );
    let after = bench.find("2027-03-15T09:00");
    let detail = bench
        .engine
        .event_detail(&after.event_id, &after.key)
        .unwrap();
    assert_eq!(detail.time, timed("2027-03-15T09:00", "2027-03-15T09:30"));
    let first = SeriesStart::Timed(civil("2027-01-04T09:00"), Zone::named(NEW_YORK));
    assert_eq!(detail.series_start, Some(first));
}

#[test]
fn an_event_in_the_repeated_hour_stays_in_the_half_the_system_put_it_in() {
    let (bench, system) = icloud_bench();
    let mut late = system_event(
        "home",
        "late",
        "Late",
        "2027-11-07T00:00",
        "2027-11-07T00:00",
    );
    // The second 1:30 of that night. The first is an hour earlier.
    late.reference.start = at("2027-11-07T06:30:00Z");
    late.reference.end = at("2027-11-07T07:00:00Z");
    system.add(late);
    let shown = bench.show("2027-11-07", "2027-11-08");
    assert_eq!(shown[0].start, at("2027-11-07T06:30:00Z"));
    assert_eq!(shown[0].end, at("2027-11-07T07:00:00Z"));
}

#[test]
fn an_all_day_event_covers_whole_days_up_to_and_including_its_last() {
    let (bench, system) = icloud_bench();
    let mut trip = system_event(
        "home",
        "trip",
        "Trip",
        "2027-01-05T00:00",
        "2027-01-07T23:59:59",
    );
    trip.all_day = true;
    trip.time_zone = None;
    system.add(trip);
    let shown = bench.show("2027-01-05", "2027-01-09").remove(0);
    let span = shown.all_day.unwrap();
    assert_eq!(
        (span.start.to_string(), span.end.to_string()),
        ("2027-01-05".to_string(), "2027-01-08".to_string())
    );
    assert_eq!(shown.end, ny("2027-01-08T00:00"));
}

#[test]
fn a_floating_event_has_no_zone_and_a_zoned_one_keeps_its_own() {
    let (bench, system) = icloud_bench();
    let mut floating = system_event(
        "home",
        "f",
        "Floating",
        "2027-01-05T08:00",
        "2027-01-05T09:00",
    );
    floating.time_zone = None;
    system.add(floating);
    let mut abroad = system_event(
        "home",
        "z",
        "Abroad",
        "2027-01-05T10:00",
        "2027-01-05T11:00",
    );
    abroad.time_zone = Some("Europe/Berlin".to_string());
    system.add(abroad);
    let time = |start: &str| {
        let shown = bench.find(start);
        let detail = bench.engine.event_detail(&shown.event_id, &shown.key);
        detail.unwrap().time
    };
    assert_eq!(
        time("2027-01-05T08:00"),
        EventTime::Timed {
            start: civil("2027-01-05T08:00"),
            start_zone: Zone::Floating,
            end: civil("2027-01-05T09:00"),
            end_zone: Zone::Floating,
        }
    );
    assert_eq!(
        time("2027-01-05T10:00"),
        timed_in("2027-01-05T16:00", "2027-01-05T17:00", "Europe/Berlin")
    );
}

#[test]
fn guests_and_the_persons_own_reply_are_shown() {
    let (bench, system) = icloud_bench();
    let guest = |name: &str, url: &str, reply, is_current_user| SystemAttendee {
        person: SystemPerson {
            name: Some(name.to_string()),
            url: url.to_string(),
        },
        reply,
        is_current_user,
        is_optional: false,
        is_resource: false,
    };
    let mut event = system_event(
        "home",
        "x",
        "Dinner",
        "2027-01-05T18:00",
        "2027-01-05T19:00",
    );
    event.attendees = vec![
        guest(
            "Ada",
            "mailto:ada@example.com",
            SystemReply::Accepted,
            false,
        ),
        guest("Me", "MAILTO:me@example.com", SystemReply::Declined, true),
    ];
    event.organizer = Some(event.attendees[0].person.clone());
    system.add(event);
    let shown = bench.find("2027-01-05T18:00");
    assert_eq!(shown.rsvp, Some(RsvpStatus::Declined));
    let detail = bench
        .engine
        .event_detail(&shown.event_id, &shown.key)
        .unwrap();
    let emails: Vec<_> = detail
        .event
        .attendees
        .iter()
        .map(|guest| (guest.person.email.as_deref().unwrap(), guest.is_organizer))
        .collect();
    assert_eq!(
        emails,
        [("ada@example.com", true), ("me@example.com", false)]
    );
}

#[test]
fn a_rule_the_editor_offers_is_shown_in_its_terms_and_any_other_as_custom() {
    let (bench, system) = icloud_bench();
    let weekday = |weekday| SystemWeekday {
        weekday,
        week_number: 0,
    };
    let shown_as = |id: &str, start: &str, rule: SystemRule| {
        let end = start.replace("T09", "T10");
        system.add(repeating(system_event("work", id, id, start, &end), rule));
        bench.engine.system_calendars_changed().unwrap();
        let shown = bench.show(&start[..10], "2027-02-01");
        let shown = shown.iter().find(|o| o.title == id).unwrap();
        let detail = bench.engine.event_detail(&shown.event_id, &shown.key);
        detail.unwrap().repeat
    };
    let ends = shown_as(
        "ends",
        "2027-01-05T09:00",
        SystemRule {
            interval: 2,
            // Tuesday and Thursday.
            days_of_week: vec![weekday(3), weekday(5)],
            end: SystemRuleEnd::Until(ny("2027-02-04T09:00")),
            ..weekly_rule()
        },
    );
    assert_eq!(
        ends,
        Repeat::Rule(RepeatRule {
            frequency: Frequency::Weekly,
            interval: 2,
            weekdays: vec![Weekday::Tuesday, Weekday::Thursday],
            monthly: MonthlyMode::DayOfMonth,
            end: RepeatEnd::Until("2027-02-04".parse().unwrap()),
        })
    );
    let last_weekday = shown_as(
        "last",
        "2027-01-29T09:00",
        SystemRule {
            frequency: SystemFrequency::Monthly,
            days_of_week: (2..=6).map(weekday).collect(),
            set_positions: vec![-1],
            ..weekly_rule()
        },
    );
    assert!(
        matches!(&last_weekday, Repeat::Custom { rule_text, .. } if rule_text.contains("BYSETPOS=-1")),
        "{last_weekday:?}"
    );
}

// ----- Access and calendars -----

#[test]
fn without_access_there_are_no_icloud_calendars_and_the_rest_still_works() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let home = calendar_named(&bench, "Home").id;
    let hidden = CalendarPatch {
        visible: Some(false),
        ..CalendarPatch::default()
    };
    bench.engine.update_calendar(&home, &hidden).unwrap();
    bench.add("Local", timed("2027-01-04T12:00", "2027-01-04T13:00"));

    for access in [
        SystemAccess::Denied,
        SystemAccess::Restricted,
        SystemAccess::NotDetermined,
        SystemAccess::WriteOnly,
    ] {
        *system.access.lock().unwrap() = access;
        // Losing access isn't always followed by a notice at once.
        assert!(bench.show("2028-01-03", "2028-01-04").is_empty());
        bench.engine.system_calendars_changed().unwrap();
        assert_eq!(names(&bench), ["Personal"], "{access:?}");
        assert_eq!(
            bench.list("2027-01-04", "2027-01-05"),
            ["2027-01-04T12:00 Local"]
        );
        assert_eq!(
            bench
                .alarms("2027-01-04T10:00:00Z", "2027-01-05T00:00:00Z")
                .len(),
            1
        );
    }

    *system.access.lock().unwrap() = SystemAccess::Full;
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(names(&bench), ["Personal", "Home", "Work"]);
    let back = calendar_named(&bench, "Home");
    assert_eq!((back.id, back.visible), (home, false));
}

#[test]
fn a_calendar_that_got_a_new_identifier_keeps_its_settings() {
    let (bench, system) = icloud_bench();
    let work = calendar_named(&bench, "Work").id;
    let defaults = AlertDefaults {
        timed: vec![before(45)],
        all_day: vec![],
    };
    bench
        .engine
        .set_calendar_default_alerts(&work, Some(defaults.clone()))
        .unwrap();
    system.contents().calendars = Some(vec![
        system_calendar("home-2", "Home"),
        system_calendar("work-2", "Work"),
    ]);
    bench.engine.system_calendars_changed().unwrap();
    let after = calendar_named(&bench, "Work");
    assert_eq!((after.id, after.default_alerts), (work, Some(defaults)));
}

/// It was recognized by its name and color, which anyone who shares a calendar can copy.
#[test]
fn new_events_dont_go_to_a_calendar_that_only_looks_like_the_chosen_one() {
    let (bench, system) = icloud_bench();
    let engine = &bench.engine;
    let work = calendar_named(&bench, "Work").id;
    engine.set_default_calendar(Some(&work)).unwrap();
    let home = system_calendar("home", "Home");
    system.contents().calendars = Some(vec![home, system_calendar("theirs", "Work")]);
    engine.system_calendars_changed().unwrap();
    let settings = engine.app_settings().unwrap();
    assert_eq!(settings.default_calendar, Some(bench.personal()));
    assert!(!settings.default_calendar_is_chosen);
}

#[test]
fn a_choice_for_this_device_comes_first_while_its_calendar_is_there() {
    let (bench, system) = icloud_bench();
    let engine = &bench.engine;
    let work = calendar_named(&bench, "Work").id;
    let family = engine.create_local_calendar("Family", "#ff0000").unwrap();
    let default = || engine.app_settings().unwrap().default_calendar.unwrap();
    engine.set_default_calendar(Some(&family.id)).unwrap();
    engine.set_default_calendar(Some(&work)).unwrap();
    assert_eq!(default(), work);
    let both = system.contents().calendars.clone();
    system.contents().calendars = Some(vec![system_calendar("home", "Home")]);
    engine.system_calendars_changed().unwrap();
    assert_eq!(default(), family.id);
    engine.delete_calendar(&family.id).unwrap();
    assert_eq!(default(), bench.personal());
    system.contents().calendars = both;
    engine.system_calendars_changed().unwrap();
    assert_eq!(default(), work);
    // A choice for all devices replaces it.
    engine
        .set_default_calendar(Some(&bench.personal()))
        .unwrap();
    assert_eq!(default(), bench.personal());
}

/// The system doesn't say whose an iCloud calendar is.
#[test]
fn new_events_go_to_an_icloud_calendar_only_if_it_was_chosen() {
    let (bench, _system) = icloud_bench();
    let engine = &bench.engine;
    let (work, personal) = (calendar_named(&bench, "Work").id, bench.personal());
    engine
        .reorder_calendars(&[work.clone(), personal.clone()])
        .unwrap();
    let default = || engine.app_settings().unwrap().default_calendar;
    assert_eq!(default(), Some(personal.clone()));
    engine.delete_calendar(&personal).unwrap();
    assert_eq!(default(), None);
    engine.set_default_calendar(Some(&work)).unwrap();
    assert_eq!(default(), Some(work));
}

#[test]
fn two_calendars_of_one_name_are_not_mistaken_for_each_other() {
    let bench = Bench::new();
    let colored = |id: &str, color: &str| SystemCalendar {
        color: color.to_string(),
        ..system_calendar(id, "Home")
    };
    let system = FakeSystem::new(vec![colored("a", "#111111"), colored("b", "#222222")]);
    bench.engine.set_system_calendars(system.clone()).unwrap();
    let id_of = |color: &str| {
        let calendars = bench.engine.calendars().unwrap();
        let calendar = calendars.into_iter().find(|c| c.color == color);
        calendar.unwrap().id
    };
    let (first, second) = (id_of("#111111"), id_of("#222222"));
    // New identifiers, in the other order: the colors tell them apart.
    system.contents().calendars = Some(vec![colored("c", "#222222"), colored("d", "#111111")]);
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(
        (id_of("#111111"), id_of("#222222")),
        (first.clone(), second.clone())
    );
    // New identifiers and new colors: neither can be known, so neither is guessed.
    system.contents().calendars = Some(vec![colored("e", "#444444"), colored("f", "#555555")]);
    bench.engine.system_calendars_changed().unwrap();
    for color in ["#444444", "#555555"] {
        assert!(![&first, &second].contains(&&id_of(color)));
    }
}

#[test]
fn a_calendar_that_is_gone_is_hidden_at_once_and_forgotten_after_a_week() {
    let (bench, system) = icloud_bench();
    let work = calendar_named(&bench, "Work").id;
    let only_home = Some(vec![system_calendar("home", "Home")]);
    let both = system.contents().calendars.clone();

    system.contents().calendars = only_home.clone();
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(names(&bench), ["Personal", "Home"]);
    bench.pass(SignedDuration::from_hours(6 * 24));
    system.contents().calendars = both.clone();
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(calendar_named(&bench, "Work").id, work);

    system.contents().calendars = only_home;
    bench.engine.system_calendars_changed().unwrap();
    bench.pass(SignedDuration::from_hours(8 * 24));
    bench.engine.system_calendars_changed().unwrap();
    system.contents().calendars = both;
    bench.engine.system_calendars_changed().unwrap();
    assert_ne!(calendar_named(&bench, "Work").id, work);
}

#[test]
fn what_a_calendar_allows_comes_from_the_system() {
    let bench = Bench::new();
    let holidays = SystemCalendar {
        allows_changes: false,
        is_subscribed: true,
        ..system_calendar("holidays", "Holidays")
    };
    let system = FakeSystem::new(vec![
        SystemCalendar {
            is_immutable: true,
            ..system_calendar("fixed", "Fixed")
        },
        holidays,
    ]);
    system.add(system_event(
        "holidays",
        "h",
        "Holiday",
        "2027-01-05T09:00",
        "2027-01-05T10:00",
    ));
    bench.engine.set_system_calendars(system.clone()).unwrap();

    let fixed = calendar_named(&bench, "Fixed").id;
    let rename = CalendarPatch {
        name: Some("Other".to_string()),
        ..CalendarPatch::default()
    };
    let read_only = |result: daze_core::Result<()>| {
        assert!(matches!(result, Err(Error::ReadOnly(_))), "{result:?}");
    };
    read_only(bench.engine.update_calendar(&fixed, &rename).map(|_| ()));
    read_only(bench.engine.delete_calendar(&fixed));
    let holiday = bench.find("2027-01-05T09:00");
    assert!(!holiday.can_edit);
    read_only(
        bench
            .engine
            .delete_event(&holiday.event_id, &holiday.key, EditScope::AllEvents),
    );
    read_only(bench.engine.delete_calendar(&holiday.calendar_id));
    assert!(system.take_removals().is_empty());
}

#[test]
fn calendars_are_created_renamed_recolored_and_deleted_in_icloud() {
    let (bench, system) = icloud_bench();
    let created = bench
        .engine
        .create_icloud_calendar(" Travel ", "#123456")
        .unwrap();
    assert_eq!(names(&bench), ["Personal", "Home", "Work", "Travel"]);
    let patch = CalendarPatch {
        name: Some("Trips".to_string()),
        color: Some("#654321".to_string()),
        visible: None,
    };
    bench.engine.update_calendar(&created.id, &patch).unwrap();
    let in_system = || system.contents().calendars.clone().unwrap();
    let trips = in_system().pop().unwrap();
    assert_eq!(
        (trips.title.as_str(), trips.color.as_str()),
        ("Trips", "#654321")
    );
    bench.engine.delete_calendar(&created.id).unwrap();
    assert_eq!(in_system().len(), 2);
    assert_eq!(names(&bench), ["Personal", "Home", "Work"]);
}

// ----- Identity -----

/// The pending alerts of an engine whose alert key is `key`, as two paired devices share it.
fn alert_ids(key: [u8; 32], prepare: impl FnOnce(&FakeSystem)) -> Vec<String> {
    let secrets = Arc::new(MemorySecretStore::default());
    secrets.set(ALERT_ID_KEY, &key).unwrap();
    let store = daze_core::store::Store::open_in_memory().unwrap();
    let bench = Bench::with_secrets(store, secrets);
    let system = FakeSystem::new(vec![system_calendar("work", "Work")]);
    prepare(&system);
    bench.engine.set_system_calendars(system).unwrap();
    let pending = bench.pending("2027-01-04T00:00:00Z", "2027-01-20T00:00:00Z");
    pending.into_iter().map(|alert| alert.id).collect()
}

#[test]
fn two_devices_with_different_local_identifiers_compute_the_same_alert_ids() {
    let mac = alert_ids([7; 32], |system| {
        standup(system);
        system.detach("standup", "2027-01-11T09:00", |event| {
            event.reference.start = ny("2027-01-11T11:00");
            event.reference.end = ny("2027-01-11T11:30");
        });
    });
    let phone = alert_ids([7; 32], |system| {
        system.contents().calendars = Some(vec![system_calendar("another-id", "Work")]);
        standup(system);
        system.change("standup", |event| {
            event.reference.calendar_id = "another-id".to_string();
            event.reference.local_id = "another-local-id".to_string();
        });
        system.detach("standup", "2027-01-11T09:00", |event| {
            event.reference.start = ny("2027-01-11T11:00");
            event.reference.end = ny("2027-01-11T11:30");
            // As a changed occurrence can look, with a local identifier of its own.
            event.external_id = Some("standup/RID=821347200".to_string());
            event.reference.local_id = "of-the-occurrence".to_string();
        });
    });
    assert_eq!(mac.len(), 3);
    assert_eq!(mac, phone);
}

#[test]
fn copies_of_an_event_in_two_calendars_are_both_shown_and_alert_once() {
    let (bench, system) = icloud_bench();
    for calendar in ["home", "work"] {
        let mut copy = system_event(
            calendar,
            "same",
            "Copy",
            "2027-01-05T09:00",
            "2027-01-05T10:00",
        );
        copy.reference.local_id = format!("in-{calendar}");
        system.add(copy);
    }
    let shown = bench.show("2027-01-05", "2027-01-06");
    assert_eq!(shown.len(), 2);
    assert_ne!(shown[0].id, shown[1].id);
    assert_eq!(
        bench
            .pending("2027-01-05T00:00:00Z", "2027-01-06T00:00:00Z")
            .len(),
        1
    );

    // An edit reaches the one it was made on.
    let work = calendar_named(&bench, "Work").id;
    let copy = shown.iter().find(|o| o.calendar_id == work).unwrap();
    edit(&bench, copy, EditScope::AllEvents, |draft| {
        draft.title = "Mine".to_string()
    })
    .unwrap();
    let edits = system.take_edits();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].target.as_ref().unwrap().local_id, "in-work");
}

#[test]
fn events_of_one_calendar_that_share_an_identifier_can_be_told_apart() {
    let (bench, system) = icloud_bench();
    for (local, title) in [("a", "First"), ("b", "Second")] {
        let mut event = system_event(
            "home",
            "same",
            title,
            "2027-01-05T09:00",
            "2027-01-05T10:00",
        );
        event.reference.local_id = local.to_string();
        system.add(event);
    }
    let shown = bench.show("2027-01-05", "2027-01-06");
    assert_ne!(shown[0].id, shown[1].id);
    for item in shown {
        let detail = bench
            .engine
            .event_detail(&item.event_id, &item.key)
            .unwrap();
        assert_eq!(detail.event.title, item.title);
    }
}

#[test]
fn an_identifier_someone_else_chose_does_not_reach_another_event() {
    let (bench, system) = icloud_bench();
    let mut own = system_event("home", "own", "Own", "2027-01-05T09:00", "2027-01-05T10:00");
    own.external_id = None;
    system.add(own);
    // An invitation whose identifier reads like Daze's name for the event above.
    system.add(system_event(
        "home",
        "local:local-own",
        "Planted",
        "2027-01-05T09:00",
        "2027-01-05T10:00",
    ));
    let titled = |title: &str| {
        let shown = bench.show("2027-01-05", "2027-01-06");
        shown.into_iter().find(|item| item.title == title).unwrap()
    };
    edit(&bench, &titled("Own"), EditScope::AllEvents, |draft| {
        draft.alerts = Some(vec![before(120)]);
    })
    .unwrap();
    let planted = titled("Planted");
    let detail = bench
        .engine
        .event_detail(&planted.event_id, &planted.key)
        .unwrap();
    assert_eq!(detail.event.title, "Planted");
    assert_eq!(detail.custom_alerts, None);
    bench
        .engine
        .delete_event(&planted.event_id, &planted.key, EditScope::AllEvents)
        .unwrap();
    assert_eq!(
        bench.list("2027-01-05", "2027-01-06"),
        ["2027-01-05T09:00 Own"]
    );
}

#[test]
fn an_event_is_told_from_its_namesake_that_was_not_on_screen() {
    for (seen, start) in [("a", "2027-01-05T09:00"), ("b", "2027-06-08T09:00")] {
        let (bench, system) = icloud_bench();
        for (local, start) in [("a", "2027-01-05T09:00"), ("b", "2027-06-08T09:00")] {
            let end = start.replace("T09", "T10");
            let mut event = system_event("home", "same", local, start, &end);
            event.reference.local_id = local.to_string();
            system.add(event);
        }
        let shown = bench.find(start);
        // As after a relaunch.
        bench.engine.system_calendars_changed().unwrap();
        edit(&bench, &shown, EditScope::AllEvents, |draft| {
            draft.title = "Changed".to_string();
        })
        .unwrap();
        bench
            .engine
            .delete_event(&shown.event_id, &shown.key, EditScope::AllEvents)
            .unwrap();
        assert_eq!(
            system.take_edits()[0].target.as_ref().unwrap().local_id,
            seen
        );
        assert_eq!(system.take_removals()[0].target.local_id, seen);
    }
}

#[test]
fn a_series_is_not_deleted_while_another_one_could_be_meant() {
    let (bench, system) = icloud_bench();
    for (local, start) in [("a", "2027-01-04T09:00"), ("b", "2027-06-07T09:00")] {
        let mut event = system_event("home", "same", local, start, &start.replace("T09", "T10"));
        event.reference.local_id = local.to_string();
        let rule = SystemRule {
            end: SystemRuleEnd::Count(3),
            ..weekly_rule()
        };
        system.add(repeating(event, rule));
    }
    let delete = |item: &OccurrenceItem| {
        bench
            .engine
            .delete_event(&item.event_id, &item.key, EditScope::AllEvents)
    };
    // Seen without the other one, so its ID can't say which it is.
    let shown = bench.find("2027-06-14T09:00");
    let refused = delete(&shown);
    assert!(matches!(refused, Err(Error::NotFound(_))), "{refused:?}");
    assert!(system.take_removals().is_empty());
    // Shown again, it can.
    delete(&bench.find("2027-06-14T09:00")).unwrap();
    assert_eq!(system.take_removals()[0].target.local_id, "b");
    assert_eq!(bench.show("2027-01-04", "2027-07-01").len(), 3);
}

#[test]
fn an_event_that_was_moved_elsewhere_is_shown_but_not_changed_from_what_was_on_screen() {
    let (bench, system) = icloud_bench();
    system.add(system_event(
        "home",
        "x",
        "Lunch",
        "2027-01-05T12:00",
        "2027-01-05T13:00",
    ));
    let shown = bench.find("2027-01-05T12:00");
    let until = at("2027-01-05T17:30:00Z");
    bench
        .engine
        .snooze_alert("some-alert", &shown.event_id, &shown.key, until)
        .unwrap();
    let mut draft = bench
        .engine
        .draft_for_editing(&shown.event_id, &shown.key)
        .unwrap();
    system.change("x", |event| {
        event.reference.start = ny("2027-01-05T14:00");
        event.reference.end = ny("2027-01-05T15:00");
        event.reference.occurrence_date = ny("2027-01-05T14:00");
    });
    bench.engine.system_calendars_changed().unwrap();

    draft.title = "Late lunch".to_string();
    let edited = bench.engine.save_event(&draft, EditScope::AllEvents);
    assert!(matches!(edited, Err(Error::NotFound(_))), "{edited:?}");
    let deleted = bench
        .engine
        .delete_event(&shown.event_id, &shown.key, EditScope::AllEvents);
    assert!(matches!(deleted, Err(Error::NotFound(_))), "{deleted:?}");
    assert!(system.take_edits().is_empty() && system.take_removals().is_empty());

    let detail = bench
        .engine
        .event_detail(&shown.event_id, &shown.key)
        .unwrap();
    assert_eq!(detail.start, ny("2027-01-05T14:00"));
    let pending = bench.pending("2027-01-05T17:00:00Z", "2027-01-05T18:00:00Z");
    assert!(pending.iter().any(|alert| alert.is_snooze));
}

#[test]
fn deleting_an_event_keeps_the_snoozed_alerts_of_one_with_a_longer_identifier() {
    let (bench, system) = icloud_bench();
    for id in ["x", "x-and-more"] {
        system.add(system_event(
            "home",
            id,
            id,
            "2027-01-05T12:00",
            "2027-01-05T13:00",
        ));
    }
    let shown = bench.show("2027-01-05", "2027-01-06");
    for item in &shown {
        bench
            .engine
            .snooze_alert(
                &item.title,
                &item.event_id,
                &item.key,
                at("2027-01-05T17:30:00Z"),
            )
            .unwrap();
    }
    let short = shown.iter().find(|item| item.title == "x").unwrap();
    bench
        .engine
        .delete_event(&short.event_id, &short.key, EditScope::AllEvents)
        .unwrap();
    let pending = bench.pending("2027-01-05T17:00:00Z", "2027-01-05T18:00:00Z");
    let snoozed: Vec<&str> = pending
        .iter()
        .filter(|alert| alert.is_snooze)
        .map(|alert| alert.title.as_str())
        .collect();
    assert_eq!(snoozed, ["x-and-more"]);
}

#[test]
fn an_event_without_an_identifier_keeps_its_alerts_when_it_gets_one() {
    let (bench, system) = icloud_bench();
    let mut event = system_event("home", "x", "New", "2027-01-05T09:00", "2027-01-05T10:00");
    event.external_id = None;
    system.add(event);
    let shown = bench.find("2027-01-05T09:00");
    edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.alerts = Some(vec![before(120)])
    })
    .unwrap();
    let alarms = || bench.alarms("2027-01-05T00:00:00Z", "2027-01-06T00:00:00Z");
    assert_eq!(alarms(), ["2027-01-05T07:00 New"]);

    system.identify("local-x", "given-by-the-server");
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(alarms(), ["2027-01-05T07:00 New"]);
}

#[test]
fn an_occurrence_that_was_moved_is_found_by_its_id_after_a_relaunch() {
    let (bench, system) = icloud_bench();
    standup(&system);
    system.detach("standup", "2027-01-11T09:00", |event| {
        event.title = "Moved".to_string();
        event.reference.start = ny("2027-02-03T15:00");
        event.reference.end = ny("2027-02-03T16:00");
    });
    let shown = bench.find("2027-02-03T15:00");
    // Nothing that was read before is known any more.
    bench.engine.system_calendars_changed().unwrap();
    let detail = bench
        .engine
        .event_detail(&shown.event_id, &shown.key)
        .unwrap();
    assert_eq!(detail.event.title, "Moved");
    assert_eq!(detail.start, ny("2027-02-03T15:00"));
}

// ----- Editing -----

#[test]
fn a_new_event_is_created_in_icloud_with_what_was_entered() {
    let (bench, system) = icloud_bench();
    let mut draft = bench.draft("Yoga", timed("2027-01-05T18:00", "2027-01-05T19:00"));
    draft.calendar_id = calendar_named(&bench, "Home").id;
    draft.notes = Some("Bring a mat".to_string());
    draft.availability = Availability::Free;
    draft.repeat = weekly();
    let id = bench
        .engine
        .save_event(&draft, EditScope::AllEvents)
        .unwrap();
    let edits = system.take_edits();
    assert_eq!(edits[0].target, None);
    let expected = [
        SystemChange::Calendar("home".to_string()),
        SystemChange::Title("Yoga".to_string()),
        moved("2027-01-05T18:00", "2027-01-05T19:00"),
        SystemChange::Notes(Some("Bring a mat".to_string())),
        SystemChange::IsFree(true),
        SystemChange::Rule(Some(SystemRule {
            first_day_of_week: 2,
            ..weekly_rule()
        })),
    ];
    assert_eq!(edits[0].changes, expected);
    let shown = bench.find("2027-01-12T18:00");
    assert_eq!(shown.series_id, Some(id));
}

#[test]
fn an_all_day_event_is_written_with_its_last_day_included() {
    let (bench, system) = icloud_bench();
    let mut draft = bench.draft("Trip", all_day("2027-01-05", "2027-01-08"));
    draft.calendar_id = calendar_named(&bench, "Home").id;
    bench
        .engine
        .save_event(&draft, EditScope::AllEvents)
        .unwrap();
    assert!(
        system.take_edits()[0]
            .changes
            .contains(&SystemChange::Time {
                start: ny("2027-01-05T00:00"),
                end: ny("2027-01-07T23:59:59"),
                all_day: true,
                time_zone: None,
            })
    );
}

#[test]
fn only_the_fields_that_changed_are_written() {
    let (bench, system) = icloud_bench();
    let mut event = system_event("home", "x", "Lunch", "2027-01-05T12:00", "2027-01-05T13:00");
    event.location = Some("Harbor Café".to_string());
    // Shown as busy, but it isn't the same.
    event.availability = SystemAvailability::Tentative;
    event.url = Some("message://not-a-web-link".to_string());
    system.add(event);
    let shown = bench.find("2027-01-05T12:00");
    edit(&bench, &shown, EditScope::AllEvents, |_| {}).unwrap();
    assert!(system.take_edits().is_empty());
    edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.notes = Some("Window seat".to_string())
    })
    .unwrap();
    assert_eq!(
        system.take_edits()[0].changes,
        [SystemChange::Notes(Some("Window seat".to_string()))]
    );
}

#[test]
fn this_event_changes_one_occurrence() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let shown = bench.find("2027-01-18T09:00");
    edit(&bench, &shown, EditScope::ThisEvent, |draft| {
        draft.title = "Demo".to_string()
    })
    .unwrap();
    let edits = system.take_edits();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].span, SystemSpan::ThisEvent);
    assert_eq!(
        edits[0].target.as_ref().unwrap().occurrence_date,
        ny("2027-01-18T09:00")
    );
    assert_eq!(
        bench.list("2027-01-11", "2027-01-26"),
        [
            "2027-01-11T09:00 Standup",
            "2027-01-18T09:00 Demo",
            "2027-01-25T09:00 Standup"
        ]
    );
}

#[test]
fn this_and_following_changes_the_rest_of_the_series() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let shown = bench.find("2027-01-18T09:00");
    bench
        .engine
        .shift_occurrence(
            &shown.event_id,
            &shown.key,
            60,
            60,
            EditScope::ThisAndFollowing,
        )
        .unwrap();
    let edits = system.take_edits();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].span, SystemSpan::FutureEvents);
    assert_eq!(
        edits[0].changes,
        [moved("2027-01-18T10:00", "2027-01-18T10:30")]
    );
    assert_eq!(
        bench.list("2027-01-11", "2027-01-26"),
        [
            "2027-01-11T09:00 Standup",
            "2027-01-18T10:00 Standup",
            "2027-01-25T10:00 Standup"
        ]
    );
}

#[test]
fn all_events_moves_the_first_occurrence_on_its_own_day() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let shown = bench.find("2027-03-22T09:00");
    bench
        .engine
        .shift_occurrence(&shown.event_id, &shown.key, -30, 0, EditScope::AllEvents)
        .unwrap();
    let edits = system.take_edits();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].span, SystemSpan::FutureEvents);
    assert_eq!(
        edits[0].target.as_ref().unwrap().occurrence_date,
        ny("2027-01-04T09:00")
    );
    assert_eq!(
        edits[0].changes,
        [moved("2027-01-04T08:30", "2027-01-04T09:30")]
    );
}

#[test]
fn moving_a_series_to_another_weekday_takes_its_rule_along() {
    let (bench, system) = icloud_bench();
    let mondays = SystemRule {
        days_of_week: vec![SystemWeekday {
            weekday: 2,
            week_number: 0,
        }],
        end: SystemRuleEnd::Count(6),
        ..weekly_rule()
    };
    system.add(repeating(
        system_event(
            "work",
            "standup",
            "Standup",
            "2027-01-04T09:00",
            "2027-01-04T09:30",
        ),
        mondays,
    ));
    let shown = bench.find("2027-01-18T09:00");
    let day = 24 * 60;
    bench
        .engine
        .shift_occurrence(
            &shown.event_id,
            &shown.key,
            day,
            day,
            EditScope::ThisAndFollowing,
        )
        .unwrap();
    // Two of the six stay where they were.
    assert_eq!(
        bench.list("2027-01-04", "2027-03-01"),
        [
            "2027-01-04T09:00 Standup",
            "2027-01-11T09:00 Standup",
            "2027-01-19T09:00 Standup",
            "2027-01-26T09:00 Standup",
            "2027-02-02T09:00 Standup",
            "2027-02-09T09:00 Standup",
        ]
    );
}

#[test]
fn a_new_rule_applies_from_the_first_occurrence_or_from_this_one() {
    let daily = Repeat::Rule(RepeatRule {
        frequency: Frequency::Daily,
        interval: 1,
        weekdays: vec![],
        monthly: MonthlyMode::DayOfMonth,
        end: RepeatEnd::Never,
    });
    for (scope, expected) in [
        (EditScope::AllEvents, 14),
        (EditScope::ThisAndFollowing, 1 + 7),
    ] {
        let (bench, system) = icloud_bench();
        standup(&system);
        let shown = bench.find("2027-01-11T09:00");
        edit(&bench, &shown, scope, |draft| draft.repeat = daily.clone()).unwrap();
        assert_eq!(
            bench.show("2027-01-04", "2027-01-18").len(),
            expected,
            "{scope:?}"
        );
    }
}

/// Standup with January 18 renamed and moved to 15:00.
fn with_detached(system: &FakeSystem) {
    standup(system);
    system.detach("standup", "2027-01-18T09:00", |event| {
        event.title = "Special".to_string();
        event.reference.start = ny("2027-01-18T15:00");
        event.reference.end = ny("2027-01-18T15:30");
    });
}

#[test]
fn dragging_a_changed_occurrence_with_the_rest_moves_all_and_keeps_every_title() {
    for (scope, others) in [
        (EditScope::ThisAndFollowing, ny("2027-01-25T09:00")),
        (EditScope::AllEvents, ny("2027-01-04T09:00")),
    ] {
        let (bench, system) = icloud_bench();
        with_detached(&system);
        let shown = bench.find("2027-01-18T15:00");
        bench
            .engine
            .shift_occurrence(&shown.event_id, &shown.key, 60, 60, scope)
            .unwrap();
        // The system would give the title of an occurrence saved for the future to the rest,
        // so the rest is saved on an occurrence of its own.
        let edits = system.take_edits();
        let summary: Vec<_> = edits
            .iter()
            .map(|edit| (edit.target.as_ref().unwrap().occurrence_date, edit.span))
            .collect();
        assert_eq!(
            summary,
            [
                (ny("2027-01-18T09:00"), SystemSpan::ThisEvent),
                (others, SystemSpan::FutureEvents),
            ]
        );
        assert_eq!(
            edits[0].changes,
            [moved("2027-01-18T16:00", "2027-01-18T16:30")]
        );
        let SystemChange::Time { start, end, .. } = edits[1].changes[0] else {
            panic!("{:?}", edits[1].changes);
        };
        let hour = SignedDuration::from_hours(1);
        assert_eq!(start, others + hour, "{scope:?}");
        assert_eq!(start.duration_until(end), SignedDuration::from_mins(30));
        assert_eq!(edits[1].changes.len(), 1);
    }
}

#[test]
fn notes_added_to_a_changed_occurrence_and_the_rest_do_not_spread_its_title() {
    let (bench, system) = icloud_bench();
    with_detached(&system);
    let shown = bench.find("2027-01-18T15:00");
    edit(&bench, &shown, EditScope::ThisAndFollowing, |draft| {
        draft.notes = Some("Agenda".to_string())
    })
    .unwrap();
    for edit in system.take_edits() {
        assert_eq!(
            edit.changes,
            [SystemChange::Notes(Some("Agenda".to_string()))]
        );
    }
    assert_eq!(
        bench.list("2027-01-18", "2027-01-26"),
        ["2027-01-18T15:00 Special", "2027-01-25T09:00 Standup"]
    );
}

#[test]
fn each_way_of_deleting_removes_what_it_says() {
    for (scope, left) in [
        (
            EditScope::ThisEvent,
            vec!["2027-01-04", "2027-01-11", "2027-01-25"],
        ),
        (
            EditScope::ThisAndFollowing,
            vec!["2027-01-04", "2027-01-11"],
        ),
        (EditScope::AllEvents, vec![]),
    ] {
        for detached in [false, true] {
            let (bench, system) = icloud_bench();
            let start = if detached {
                with_detached(&system);
                "2027-01-18T15:00"
            } else {
                standup(&system);
                "2027-01-18T09:00"
            };
            let shown = bench.find(start);
            bench
                .engine
                .delete_event(&shown.event_id, &shown.key, scope)
                .unwrap();
            let days: Vec<String> = bench
                .list("2027-01-04", "2027-01-27")
                .iter()
                .map(|line| line[..10].to_string())
                .collect();
            assert_eq!(days, left, "{scope:?}, detached: {detached}");
        }
    }
}

#[test]
fn an_event_moves_between_icloud_calendars_but_not_to_another_source() {
    let (bench, system) = icloud_bench();
    system.add(system_event(
        "home",
        "x",
        "Lunch",
        "2027-01-05T12:00",
        "2027-01-05T13:00",
    ));
    let work = calendar_named(&bench, "Work").id;
    let local = calendar_named(&bench, "Personal").id;
    let shown = bench.find("2027-01-05T12:00");
    let refused = edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.calendar_id = local
    });
    assert_eq!(refused_field(refused), DraftField::Calendar);
    assert!(system.take_edits().is_empty());

    bench
        .engine
        .snooze_alert(
            "some-alert",
            &shown.event_id,
            &shown.key,
            at("2027-01-05T16:55:00Z"),
        )
        .unwrap();
    edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.calendar_id = work.clone()
    })
    .unwrap();
    assert_eq!(bench.find("2027-01-05T12:00").calendar_id, work);
    let pending = bench.pending("2027-01-05T16:54:00Z", "2027-01-05T17:00:00Z");
    assert!(
        pending
            .iter()
            .any(|alert| alert.is_snooze && alert.calendar_id == work)
    );
}

#[test]
fn a_series_changes_calendars_as_a_whole_but_not_by_one_occurrence() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let home = calendar_named(&bench, "Home").id;
    let shown = bench.find("2027-01-18T09:00");
    let refused = edit(&bench, &shown, EditScope::ThisEvent, |draft| {
        draft.calendar_id = home.clone();
    });
    assert_eq!(refused_field(refused), DraftField::Calendar);
    edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.calendar_id = home.clone()
    })
    .unwrap();
    let shown = bench.show("2027-01-04", "2027-01-27");
    assert_eq!(shown.len(), 4);
    assert!(shown.iter().all(|item| item.calendar_id == home));
}

#[test]
fn a_change_the_system_refuses_is_reported_and_leaves_everything_as_it_was() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let shown = bench.find("2027-01-18T09:00");
    *system.refusal.lock().unwrap() = Some(SystemCalendarError::Refused("too far".to_string()));
    let refused = edit(&bench, &shown, EditScope::ThisEvent, |draft| {
        draft.title = "Demo".to_string();
        draft.alerts = Some(vec![before(5)]);
    });
    assert_eq!(refused_field(refused), DraftField::General);
    let detail = bench
        .engine
        .event_detail(&shown.event_id, &shown.key)
        .unwrap();
    assert_eq!(detail.event.title, "Standup");
    assert_eq!(detail.custom_alerts, None);
}

// ----- Changes made elsewhere -----

#[test]
fn events_are_read_again_only_after_a_change() {
    let (bench, system) = icloud_bench();
    standup(&system);
    assert_eq!(bench.show("2027-01-04", "2027-01-05").len(), 1);
    let reads = system.reads();
    system.change("standup", |event| event.title = "Renamed".to_string());
    // Another part of the same week, as when the alert scheduler asks from a later "now".
    bench.show("2027-01-04", "2027-01-05");
    bench.show("2027-01-05", "2027-01-06");
    assert_eq!(system.reads(), reads);

    let recorder = bench.listen();
    bench.engine.system_calendars_changed().unwrap();
    let reported = recorder.take();
    assert!(
        reported
            .iter()
            .any(|changes| changes.events && changes.alerts)
    );
    assert!(reported.iter().all(|changes| !changes.calendars));
    assert_eq!(
        bench.list("2027-01-04", "2027-01-05"),
        ["2027-01-04T09:00 Renamed"]
    );
}

#[test]
fn a_calendar_added_in_another_app_is_reported_and_appears_last() {
    let (bench, system) = icloud_bench();
    let recorder = bench.listen();
    if let Some(calendars) = &mut system.contents().calendars {
        calendars.insert(0, system_calendar("new", "New"));
    }
    bench.engine.system_calendars_changed().unwrap();
    assert!(recorder.take().iter().any(|changes| changes.calendars));
    assert_eq!(names(&bench), ["Personal", "Home", "Work", "New"]);
}

#[test]
fn an_all_day_event_keeps_its_date_when_the_device_changes_zones() {
    let (bench, system) = icloud_bench();
    let mut day = system_event(
        "home",
        "d",
        "Day",
        "2027-01-05T00:00",
        "2027-01-05T23:59:59",
    );
    day.all_day = true;
    day.time_zone = None;
    system.add(day);
    assert_eq!(bench.show("2027-01-05", "2027-01-07").len(), 1);
    // The system gives the same date in the new zone.
    let zone = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
    let berlin = |text: &str| to_instant(civil(text), &zone).unwrap();
    system.change("d", |event| {
        event.reference.start = berlin("2027-01-05T00:00");
        event.reference.end = berlin("2027-01-05T23:59:59");
    });
    bench.engine.set_device_zone("Europe/Berlin").unwrap();
    let shown = bench.show("2027-01-04", "2027-01-07").remove(0);
    assert_eq!(shown.all_day.unwrap().start.to_string(), "2027-01-05");
    assert_eq!(shown.start, berlin("2027-01-05T00:00"));
}

// ----- Alerts -----

#[test]
fn the_alert_ladder_applies_to_icloud_events() {
    let (bench, system) = icloud_bench();
    system.add(system_event(
        "work",
        "x",
        "Review",
        "2027-01-20T12:00",
        "2027-01-20T13:00",
    ));
    let alarms = || bench.alarms("2027-01-01T00:00:00Z", "2027-01-21T00:00:00Z");
    assert_eq!(alarms(), ["2027-01-20T11:50 Review"]);

    let work = calendar_named(&bench, "Work").id;
    let defaults = AlertDefaults {
        timed: vec![before(30)],
        all_day: vec![],
    };
    bench
        .engine
        .set_calendar_default_alerts(&work, Some(defaults))
        .unwrap();
    assert_eq!(alarms(), ["2027-01-20T11:30 Review"]);

    let rule = AlertRule {
        id: "".into(),
        name: "Reviews".to_string(),
        enabled: true,
        priority: 0,
        calendars: None,
        conditions: vec![Condition::TitleContains("review".to_string())],
        action: RuleAction::Replace,
        alerts: vec![before(60)],
    };
    bench.engine.save_alert_rule(rule).unwrap();
    assert_eq!(alarms(), ["2027-01-20T11:00 Review"]);

    let shown = bench.find("2027-01-20T12:00");
    edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.alerts = Some(vec![before(90)]);
    })
    .unwrap();
    assert_eq!(alarms(), ["2027-01-20T10:30 Review"]);
    assert!(system.take_edits().is_empty(), "alerts are Daze's own");
}

#[test]
fn alerts_reach_twenty_eight_days_ahead() {
    let (bench, system) = icloud_bench();
    system.add(system_event(
        "work",
        "x",
        "Launch",
        "2027-02-10T12:00",
        "2027-02-10T13:00",
    ));
    let shown = bench.find("2027-02-10T12:00");
    edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.alerts = Some(vec![before(28 * 24 * 60)]);
    })
    .unwrap();
    assert_eq!(
        bench.alarms("2027-01-13T00:00:00Z", "2027-01-14T00:00:00Z"),
        ["2027-01-13T12:00 Launch"]
    );
}

#[test]
fn alerts_set_in_daze_survive_an_edit_made_in_another_app() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let shown = bench.find("2027-01-04T09:00");
    edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.alerts = Some(vec![before(5)])
    })
    .unwrap();
    system.change("standup", |event| {
        event.title = "Sync".to_string();
        event.reference.start = ny("2027-01-05T10:00");
        event.reference.end = ny("2027-01-05T10:30");
        event.reference.occurrence_date = ny("2027-01-05T10:00");
    });
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(
        bench.alarms("2027-01-04T00:00:00Z", "2027-01-13T00:00:00Z"),
        ["2027-01-05T09:55 Sync", "2027-01-12T09:55 Sync"]
    );
}

#[test]
fn alerts_can_be_set_for_one_occurrence_or_from_one_on() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let set = |start: &str, scope, minutes| {
        let shown = bench.find(start);
        edit(&bench, &shown, scope, |draft| {
            draft.alerts = Some(vec![before(minutes)])
        })
        .unwrap();
    };
    set("2027-01-18T09:00", EditScope::ThisAndFollowing, 30);
    set("2027-01-25T09:00", EditScope::ThisEvent, 60);
    assert!(
        system.take_edits().is_empty(),
        "the series doesn't have to be split"
    );
    let alarms = || bench.alarms("2027-01-10T00:00:00Z", "2027-02-02T00:00:00Z");
    assert_eq!(
        alarms(),
        [
            "2027-01-11T08:50 Standup",
            "2027-01-18T08:30 Standup",
            "2027-01-25T08:00 Standup",
            "2027-02-01T08:30 Standup",
        ]
    );
    // They move along when the series is split and moved.
    let shown = bench.find("2027-01-18T09:00");
    bench
        .engine
        .shift_occurrence(
            &shown.event_id,
            &shown.key,
            120,
            120,
            EditScope::ThisAndFollowing,
        )
        .unwrap();
    assert_eq!(
        alarms(),
        [
            "2027-01-11T08:50 Standup",
            "2027-01-18T10:30 Standup",
            "2027-01-25T10:00 Standup",
            "2027-02-01T10:30 Standup",
        ]
    );
}

#[test]
fn alerts_of_an_event_that_is_gone_are_forgotten_after_a_week() {
    for (days, survives) in [(3, true), (8, false)] {
        let (bench, system) = icloud_bench();
        let event = system_event(
            "work",
            "x",
            "Review",
            "2027-01-20T12:00",
            "2027-01-20T13:00",
        );
        system.add(event.clone());
        let shown = bench.find("2027-01-20T12:00");
        edit(&bench, &shown, EditScope::AllEvents, |draft| {
            draft.alerts = Some(vec![])
        })
        .unwrap();
        system.delete("x");
        bench.pass(SignedDuration::from_hours(2));
        bench.engine.system_calendars_changed().unwrap();
        bench.pass(SignedDuration::from_hours(days * 24));
        bench.engine.system_calendars_changed().unwrap();
        system.add(event);
        bench.engine.system_calendars_changed().unwrap();
        let detail = bench
            .engine
            .event_detail(&shown.event_id, &shown.key)
            .unwrap();
        assert_eq!(
            detail.custom_alerts.is_some(),
            survives,
            "after {days} days"
        );
    }
}

#[test]
fn an_occurrence_moved_to_later_in_another_app_alerts_again() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let alarms = |bench: &Bench| bench.pending("2027-01-04T13:50:00Z", "2027-01-05T00:00:00Z");
    bench.set_now("2027-01-04T13:51:00Z");
    let shown = alarms(&bench).remove(0);
    assert!(bench.engine.mark_alert_delivered(&shown.id).unwrap());
    assert!(alarms(&bench).is_empty());
    system.detach("standup", "2027-01-04T09:00", |event| {
        event.reference.start = ny("2027-01-04T14:00");
        event.reference.end = ny("2027-01-04T14:30");
    });
    bench.engine.system_calendars_changed().unwrap();
    let again = alarms(&bench);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].fire_at, ny("2027-01-04T13:50"));
}

#[test]
fn a_snoozed_alert_of_an_icloud_event_comes_back_until_the_event_is_deleted() {
    let (bench, system) = icloud_bench();
    standup(&system);
    let alert = bench
        .pending("2027-01-04T13:00:00Z", "2027-01-04T14:00:00Z")
        .remove(0);
    let until: Timestamp = at("2027-01-04T14:20:00Z");
    bench
        .engine
        .snooze_alert(&alert.id, &alert.event_id, &alert.key, until)
        .unwrap();
    let due = || bench.pending("2027-01-04T14:00:00Z", "2027-01-04T15:00:00Z");
    assert_eq!(due().iter().map(|a| a.fire_at).collect::<Vec<_>>(), [until]);
    bench
        .engine
        .delete_event(&alert.event_id, &alert.key, EditScope::AllEvents)
        .unwrap();
    assert!(due().is_empty());
}

#[test]
fn an_icloud_event_alerts_only_from_when_it_first_appeared() {
    let (bench, system) = icloud_bench();
    standup(&system);
    // Between its alert and its start, nothing having been shown.
    let now = "2027-01-04T13:55:00Z";
    bench.set_now(now);
    let call = |id| system_event("home", id, "Call", "2027-01-04T09:00", "2027-01-04T10:00");
    system.add(call("call"));
    let alarms = || bench.alarms(now, "2027-01-05T00:00:00Z");
    assert_eq!(alarms(), ["2027-01-04T08:50 Standup"]);

    // Without access there is nothing to show, and nothing is forgotten either.
    *system.access.lock().unwrap() = SystemAccess::Denied;
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(alarms(), Vec::<String>::new());
    *system.access.lock().unwrap() = SystemAccess::Full;
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(alarms(), ["2027-01-04T08:50 Standup"]);
}

#[test]
fn birthdays_are_shown_without_an_icloud_account_and_cannot_be_changed() {
    let bench = Bench::new();
    let system = FakeSystem::new(vec![birthdays_calendar("birthdays")]);
    system.connect(&bench);
    system.add(birthday(
        "birthdays",
        "kate",
        "Kate Bell’s 49th Birthday",
        "2027-01-20",
    ));
    let calendar = calendar_named(&bench, "Birthdays");
    assert_eq!(calendar.source, SourceKind::Birthdays);
    let shown = bench.find("2027-01-20T00:00");
    assert_eq!(shown.title, "Kate Bell’s 49th Birthday");
    assert!(shown.all_day.is_some() && !shown.can_edit);
    let detail = bench
        .engine
        .event_detail(&shown.event_id, &shown.key)
        .unwrap();
    assert_eq!(detail.event.event_type, EventType::Birthday);

    let read_only = |result: daze_core::Result<()>| {
        assert!(matches!(result, Err(Error::ReadOnly(_))), "{result:?}");
    };
    let rename = CalendarPatch {
        name: Some("Other".to_string()),
        ..CalendarPatch::default()
    };
    read_only(
        bench
            .engine
            .update_calendar(&calendar.id, &rename)
            .map(|_| ()),
    );
    read_only(bench.engine.delete_calendar(&calendar.id));
    let mirrored = MirroringDraft {
        id: None,
        name: None,
        enabled: true,
        source: calendar.id.clone(),
        destination: bench.personal(),
        options: MirroringOptions::default(),
    };
    let result = bench.engine.save_mirroring_rule(&mirrored);
    assert!(matches!(result, Err(Error::InvalidData(_))), "{result:?}");
    read_only(
        bench
            .engine
            .delete_event(&shown.event_id, &shown.key, EditScope::AllEvents),
    );
    assert!(system.take_removals().is_empty());
}

#[test]
fn signing_out_of_icloud_keeps_its_settings_although_birthdays_are_left() {
    let (bench, system) = icloud_bench();
    system.add(system_event(
        "work",
        "x",
        "Review",
        "2027-01-20T12:00",
        "2027-01-20T13:00",
    ));
    let work = calendar_named(&bench, "Work").id;
    let shown = bench.find("2027-01-20T12:00");
    edit(&bench, &shown, EditScope::AllEvents, |draft| {
        draft.alerts = Some(vec![]);
    })
    .unwrap();
    let signed_in = system.contents().calendars.clone();
    system.contents().calendars = Some(vec![birthdays_calendar("birthdays")]);
    for _ in 0..3 {
        bench.pass(SignedDuration::from_hours(5 * 24));
        bench.engine.system_calendars_changed().unwrap();
    }
    assert_eq!(names(&bench), ["Personal", "Birthdays"]);

    system.contents().calendars = signed_in;
    bench.engine.system_calendars_changed().unwrap();
    assert_eq!(calendar_named(&bench, "Work").id, work);
    let detail = bench
        .engine
        .event_detail(&shown.event_id, &shown.key)
        .unwrap();
    assert_eq!(detail.custom_alerts, Some(vec![]));
}

/// The system localizes the birthdays calendar title to the device language.
#[test]
fn birthdays_keep_their_settings_under_another_name_and_never_mix_with_icloud() {
    let bench = Bench::new();
    let system = FakeSystem::new(vec![birthdays_calendar("birthdays")]);
    system.connect(&bench);
    let birthdays = calendar_named(&bench, "Birthdays").id;
    let hide = CalendarPatch {
        visible: Some(false),
        ..CalendarPatch::default()
    };
    bench.engine.update_calendar(&birthdays, &hide).unwrap();
    system.contents().calendars = Some(vec![
        system_calendar("own", "Birthdays"),
        SystemCalendar {
            title: "Geburtstage".to_string(),
            ..birthdays_calendar("another-id")
        },
    ]);
    bench.engine.system_calendars_changed().unwrap();
    let own = calendar_named(&bench, "Birthdays");
    assert!(own.id != birthdays && own.visible);
    let renamed = calendar_named(&bench, "Geburtstage");
    assert_eq!((renamed.id, renamed.visible), (birthdays, false));
}

#[test]
fn a_birthday_is_one_event_every_year_and_found_after_a_relaunch() {
    let (bench, system) = icloud_bench();
    let mut calendars = system.contents().calendars.clone().unwrap();
    calendars.push(birthdays_calendar("birthdays"));
    system.contents().calendars = Some(calendars);
    let years = [
        ("49th", "2027-01-20"),
        ("50th", "2028-01-20"),
        ("51st", "2029-01-20"),
    ];
    for (age, date) in years {
        let title = format!("Kate Bell’s {age} Birthday");
        system.add(birthday("birthdays", "kate", &title, date));
    }
    // Occurs only in leap years.
    system.add(birthday(
        "birthdays",
        "leap",
        "Leap Day’s Birthday",
        "2028-02-29",
    ));
    let first = bench.find("2027-01-20T00:00");
    let second = bench.find("2028-01-20T00:00");
    let leap = bench.find("2028-02-29T00:00");
    assert_eq!(first.series_id, second.series_id);

    // Clears cached state to simulate an app relaunch.
    bench.engine.system_calendars_changed().unwrap();
    for shown in [&second, &leap] {
        let detail = bench
            .engine
            .event_detail(&shown.event_id, &shown.key)
            .unwrap();
        assert_eq!(detail.event.title, shown.title);
    }
}

#[test]
fn a_birthday_alerts_once_on_devices_that_name_it_differently() {
    let on = |id: &'static str| {
        alert_ids([7; 32], move |system| {
            system.contents().calendars = Some(vec![birthdays_calendar(id)]);
            system.add(birthday(id, id, "Kate Bell’s 49th Birthday", "2027-01-10"));
            system.add(birthday(
                id,
                "other",
                "John Appleseed’s Birthday",
                "2027-01-12",
            ));
        })
    };
    let mac = on("mac");
    assert_eq!(mac.len(), 2);
    assert_ne!(mac[0], mac[1]);
    assert_eq!(mac, on("phone"));
}

/// External calendar sharers control event IDs in shared calendars.
#[test]
fn an_icloud_event_cannot_pass_for_a_birthday() {
    let (bench, system) = icloud_bench();
    let mut calendars = system.contents().calendars.clone().unwrap();
    calendars.push(birthdays_calendar("birthdays"));
    system.contents().calendars = Some(calendars);
    system.add(birthday(
        "birthdays",
        "kate",
        "Kate’s Birthday",
        "2027-01-20",
    ));
    let own = bench.find("2027-01-20T00:00");
    let uid = own.event_id.as_str().rsplit_once("birthday:").unwrap().1;
    let id = format!("birthday:{uid}");
    system.add(system_event(
        "work",
        &id,
        "Party",
        "2027-01-20T12:00",
        "2027-01-20T13:00",
    ));
    let party = bench.find("2027-01-20T12:00");
    assert!(!party.event_id.as_str().ends_with(&format!("0:{id}")));
    let detail = bench
        .engine
        .event_detail(&party.event_id, &party.key)
        .unwrap();
    assert_eq!(
        (detail.event.title.as_str(), detail.event.event_type),
        ("Party", EventType::Default)
    );
}
