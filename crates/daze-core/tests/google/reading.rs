//! What Google has, as Daze shows it.

use daze_core::engine::Repeat;
use daze_core::model::*;
use serde_json::{Value, json};

use super::engine_support::{all_day, before, civil, on_day, wait};
use super::fake::Trouble;
use super::{ME, SUB, event, exception, later, signed_in, weekly, with};

#[test]
fn every_field_of_an_event_is_read() {
    let signed = signed_in();
    let resource = with(
        event("full", "Review", "2027-01-05T09:00"),
        json!({
            "end": { "dateTime": "2027-01-05T16:00:00Z", "timeZone": "Europe/London" },
            "description": "First line<br>Second &amp; last",
            "location": "Room 5",
            "source": { "title": "Tracker", "url": "https://tracker.example.com/7" },
            "colorId": "11",
            "transparency": "transparent",
            "visibility": "private",
            "status": "tentative",
            "organizer": { "email": "boss@example.com", "displayName": "Boss" },
            "attendees": [
                { "email": "boss@example.com", "displayName": "Boss", "organizer": true,
                  "responseStatus": "accepted" },
                { "email": ME, "self": true, "responseStatus": "tentative",
                  "comment": "Maybe late" },
                { "email": "room@example.com", "resource": true, "optional": true,
                  "responseStatus": "needsAction" },
            ],
            "hangoutLink": "https://meet.google.com/abc",
            "conferenceData": {
                "conferenceId": "abc",
                "conferenceSolution": { "name": "Google Meet" },
                "entryPoints": [{ "entryPointType": "video",
                                  "uri": "https://meet.google.com/abc" }],
            },
            "attachments": [{ "fileUrl": "https://drive.example.com/a", "title": "Plan" }],
            "reminders": { "useDefault": false,
                           "overrides": [{ "method": "popup", "minutes": 45 }] },
        }),
    );
    signed.fake.put(ME, resource);
    signed.sync();

    let read = signed.event_at("2027-01-05T09:00");
    assert_eq!(read.title, "Review");
    assert_eq!(read.notes.as_deref(), Some("First line\nSecond & last"));
    assert_eq!(read.location.as_deref(), Some("Room 5"));
    assert_eq!(read.url.as_deref(), Some("https://tracker.example.com/7"));
    assert_eq!(read.color.as_deref(), Some("#DC2127"));
    assert_eq!(read.availability, Availability::Free);
    assert_eq!(read.visibility, Visibility::Private);
    assert_eq!(read.status, EventStatus::Tentative);
    assert_eq!(
        read.time,
        EventTime::Timed {
            start: civil("2027-01-05T09:00"),
            start_zone: Zone::named("America/New_York"),
            end: civil("2027-01-05T16:00"),
            end_zone: Zone::named("Europe/London"),
        }
    );
    assert_eq!(read.organizer.unwrap().name.as_deref(), Some("Boss"));
    assert_eq!(read.attendees.len(), 3);
    assert!(read.attendees[0].is_organizer);
    let me = &read.attendees[1];
    assert_eq!((me.is_self, me.rsvp), (true, RsvpStatus::Tentative));
    assert_eq!(me.comment.as_deref(), Some("Maybe late"));
    assert!(read.attendees[2].is_resource && read.attendees[2].is_optional);
    let meeting = read.conference.unwrap();
    assert_eq!(meeting.url, "https://meet.google.com/abc");
    assert_eq!(meeting.label.as_deref(), Some("Google Meet"));
    assert_eq!(read.attachments[0].title.as_deref(), Some("Plan"));
    assert_eq!(read.alerts, EventAlerts::Custom(vec![before(45)]));
}

#[test]
fn focus_time_time_away_and_working_locations_are_read_with_their_settings() {
    let signed = signed_in();
    let kinds = [
        (
            "2027-01-05T09:00",
            json!({ "eventType": "focusTime", "focusTimeProperties": {
                "autoDeclineMode": "declineOnlyNewConflictingInvitations",
                "declineMessage": "Busy", "chatStatus": "doNotDisturb" } }),
            EventType::FocusTime,
            TypeDetails::FocusTime {
                decline: AutoDecline::NewConflicts,
                decline_message: Some("Busy".to_string()),
                do_not_disturb: true,
            },
        ),
        (
            "2027-01-06T09:00",
            json!({ "eventType": "outOfOffice", "outOfOfficeProperties": {
                "autoDeclineMode": "declineAllConflictingInvitations" } }),
            EventType::OutOfOffice,
            TypeDetails::OutOfOffice {
                decline: AutoDecline::AllConflicts,
                decline_message: None,
            },
        ),
        (
            "2027-01-07T09:00",
            json!({ "eventType": "workingLocation", "workingLocationProperties": {
                "type": "officeLocation", "officeLocation": { "label": "HQ" } } }),
            EventType::WorkingLocation,
            TypeDetails::WorkingLocation(WorkPlace::Office {
                label: Some("HQ".to_string()),
            }),
        ),
    ];
    for (n, (start, more, ..)) in kinds.iter().enumerate() {
        let resource = event(&format!("kind{n}"), "Special", start);
        signed.fake.put(ME, with(resource, more.clone()));
    }
    signed.sync();
    for (start, _, kind, details) in kinds {
        let read = signed.event_at(start);
        assert_eq!((read.event_type, read.type_details), (kind, Some(details)));
    }
}

#[test]
fn only_birthdays_are_shown_as_birthdays_although_anniversaries_share_their_type() {
    let signed = signed_in();
    let put = |id: &str, day: &str, next: &str, fields: Value| {
        let date = json!({ "start": { "date": day }, "end": { "date": next } });
        let resource = with(event(id, id, "2027-01-05T09:00"), date);
        signed.fake.put(ME, with(resource, fields));
    };
    let kind =
        |kind: &str| json!({ "eventType": "birthday", "birthdayProperties": { "type": kind } });
    put("Mia", "2027-01-05", "2027-01-06", kind("birthday"));
    put("My own", "2027-01-06", "2027-01-07", kind("self"));
    put(
        "Unsaid",
        "2027-01-07",
        "2027-01-08",
        json!({ "eventType": "birthday" }),
    );
    put("Wedding", "2027-01-08", "2027-01-09", kind("anniversary"));
    put("Adoption", "2027-01-09", "2027-01-10", kind("custom"));
    put("Holiday", "2027-01-10", "2027-01-11", json!({}));
    signed.sync();

    let mut shown = signed.january();
    shown.retain(|item| item.is_birthday);
    let titles: Vec<_> = shown.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["Mia", "My own", "Unsaid"]);
}

#[test]
fn all_day_events_keep_their_dates_and_their_alerts_become_times_of_day() {
    let signed = signed_in();
    let resource = json!({
        "id": "holiday",
        "summary": "Holiday",
        "start": { "date": "2027-01-05" },
        "end": { "date": "2027-01-07" },
        // 15 hours before midnight is 9 in the morning of the day before.
        "reminders": { "useDefault": false,
                       "overrides": [{ "method": "popup", "minutes": 900 }] },
    });
    signed.fake.put(ME, resource);
    signed.sync();
    let read = signed.event_at("2027-01-05T00:00");
    assert_eq!(read.time, all_day("2027-01-05", "2027-01-07"));
    assert_eq!(read.alerts, EventAlerts::Custom(vec![on_day(1, 9 * 60)]));
}

#[test]
fn a_sync_after_the_first_asks_only_for_changes_and_applies_them() {
    let signed = signed_in();
    signed
        .fake
        .put(ME, event("keep", "Keep", "2027-01-05T09:00"));
    signed
        .fake
        .put(ME, event("change", "Before", "2027-01-06T09:00"));
    signed
        .fake
        .put(ME, event("remove", "Remove", "2027-01-07T09:00"));
    signed.sync();
    assert_eq!(signed.january().len(), 3);

    signed
        .fake
        .edit(ME, "change", json!({ "summary": "After" }));
    signed.fake.remove(ME, "remove");
    signed.fake.take_seen();
    signed.sync();
    assert_eq!(
        signed.list("2027-01-01", "2027-02-01"),
        ["2027-01-05T09:00 Keep", "2027-01-06T09:00 After"]
    );
    let seen = signed.fake.take_seen();
    let events = seen.iter().find(|one| one.path.ends_with("/events"));
    assert!(events.unwrap().query.contains_key("syncToken"));
}

#[test]
fn a_listing_in_pages_is_read_to_its_end() {
    let signed = signed_in();
    signed.fake.set_page_size(3);
    for n in 0..10 {
        let day = format!("2027-01-{:02}T09:00", n + 5);
        signed
            .fake
            .put(ME, event(&format!("event{n}"), "Page", &day));
        let id = format!("team{n}@group.calendar.google.com");
        signed.fake.add_calendar(SUB, &id, &id, "reader", json!({}));
    }
    signed.sync();
    assert_eq!(signed.january().len(), 10);
    assert_eq!(signed.engine.calendars().unwrap().len(), 12);
}

#[test]
fn a_failure_between_pages_loses_nothing() {
    let signed = signed_in();
    signed.fake.set_page_size(1);
    signed
        .fake
        .put(ME, event("first", "First", "2027-01-05T09:00"));
    signed
        .fake
        .put(ME, event("second", "Second", "2027-01-06T09:00"));
    // The first page gets through and the second doesn't.
    signed
        .fake
        .trouble("GET", "/events", Trouble::Refuse(503, "backendError"));
    let calendar = signed.id(ME);
    assert!(wait(signed.engine.refresh_calendar(&calendar)).is_err());
    signed.sync();
    assert_eq!(signed.january().len(), 2);
}

#[test]
fn a_sync_token_that_is_too_old_leads_to_a_full_sync_that_keeps_unsent_edits() {
    let signed = signed_in();
    signed
        .fake
        .put(ME, event("gone", "Gone", "2027-01-05T09:00"));
    signed
        .fake
        .put(ME, event("stays", "Stays", "2027-01-06T09:00"));
    signed.sync();
    signed.fake.remove(ME, "gone");
    signed.fake.edit(ME, "stays", json!({ "location": "Here" }));
    signed.fake.expire_sync_tokens();
    // Google takes neither edit for now, so both are still only here during the sync.
    signed
        .fake
        .trouble("PATCH", "stays", Trouble::Refuse(503, "backendError"));
    signed
        .fake
        .trouble("POST", "/events", Trouble::Refuse(503, "backendError"));
    signed.edit("2027-01-06T09:00", super::EditScope::ThisEvent, |draft| {
        draft.title = "Renamed".to_string();
    });
    let draft = signed.new_draft(ME, "Unsent", "2027-01-07T09:00", "2027-01-07T10:00");
    signed
        .engine
        .save_event(&draft, super::EditScope::AllEvents)
        .unwrap();
    wait(signed.engine.refresh_calendar(&signed.id(ME))).unwrap();

    assert_eq!(
        signed.list("2027-01-01", "2027-02-01"),
        ["2027-01-06T09:00 Renamed", "2027-01-07T09:00 Unsent"]
    );
    assert_eq!(
        signed.event_at("2027-01-06T09:00").location.as_deref(),
        Some("Here")
    );
}

#[test]
fn a_series_is_shown_with_its_changed_and_cancelled_occurrences() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    let moved = json!({
        "summary": "Standup, late",
        "start": { "dateTime": "2027-01-11T11:00:00-05:00", "timeZone": "America/New_York" },
        "end": { "dateTime": "2027-01-11T12:00:00-05:00", "timeZone": "America/New_York" },
    });
    signed
        .fake
        .put(ME, exception("standup", "2027-01-11", moved));
    // Only these three are certain to be there for a cancelled occurrence.
    let full = exception("standup", "2027-01-18", json!({}));
    let mut cancelled = json!({ "status": "cancelled" });
    for name in ["id", "recurringEventId", "originalStartTime"] {
        cancelled[name] = full[name].clone();
    }
    signed.fake.put(ME, cancelled);
    signed.sync();
    assert_eq!(
        signed.list("2027-01-01", "2027-02-01"),
        [
            "2027-01-04T09:00 Standup",
            "2027-01-11T11:00 Standup, late",
            "2027-01-25T09:00 Standup",
        ]
    );
}

#[test]
fn an_exception_that_arrives_before_its_series_finds_its_place_later() {
    let signed = signed_in();
    let own = exception("standup", "2027-01-11", json!({ "summary": "Special" }));
    signed.fake.put(ME, own);
    signed.sync();
    assert_eq!(
        signed.list("2027-01-01", "2027-02-01"),
        ["2027-01-11T09:00 Special"]
    );
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.sync();
    assert_eq!(
        signed.list("2027-01-01", "2027-01-20"),
        [
            "2027-01-04T09:00 Standup",
            "2027-01-11T09:00 Special",
            "2027-01-18T09:00 Standup",
        ]
    );
}

#[test]
fn a_series_that_stops_repeating_on_google_leaves_no_occurrences_behind() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    let own = exception("standup", "2027-01-11", json!({}));
    signed.fake.put(ME, own);
    signed.sync();
    signed
        .fake
        .edit(ME, "standup", json!({ "recurrence": null }));
    signed.sync();
    assert_eq!(
        signed.list("2027-01-01", "2027-02-01"),
        ["2027-01-04T09:00 Standup"]
    );
}

#[test]
fn rules_and_dates_of_a_series_are_read() {
    let signed = signed_in();
    let series = with(
        weekly("standup", "Standup"),
        json!({ "recurrence": [
            "RRULE:FREQ=WEEKLY;COUNT=3",
            "EXDATE;TZID=America/New_York:20270111T090000",
            "RDATE;TZID=America/New_York:20270114T090000",
        ] }),
    );
    signed.fake.put(ME, series);
    signed.sync();
    let starts: Vec<String> = signed.list("2027-01-01", "2027-02-01");
    assert_eq!(
        starts,
        [
            "2027-01-04T09:00 Standup",
            "2027-01-14T09:00 Standup",
            "2027-01-18T09:00 Standup",
        ]
    );
    let repeat = signed.draft_at("2027-01-18T09:00").repeat;
    let Repeat::Rule(rule) = repeat else {
        panic!("{repeat:?}")
    };
    assert_eq!(rule.end, RepeatEnd::Count(3));
}

#[test]
fn an_event_on_a_calendar_that_shows_only_busy_times_is_shown_as_busy() {
    let signed = signed_in();
    let id = "colleague@example.com";
    signed
        .fake
        .add_calendar(SUB, id, "Colleague", "freeBusyReader", json!({}));
    let mut hidden: Value = event("secret", "", "2027-01-05T09:00");
    hidden.as_object_mut().unwrap().remove("summary");
    signed
        .fake
        .put(id, with(hidden, json!({ "visibility": "private" })));
    signed.sync();
    let shown = signed.find("2027-01-05T09:00");
    assert_eq!((shown.title.as_str(), shown.can_edit), ("Busy", false));
}

#[test]
fn calendars_are_polled_when_it_is_time_and_right_away_after_a_notice() {
    let signed = signed_in();
    assert_eq!(wait(signed.engine.refresh_due_calendars()).unwrap(), 0);
    signed.fake.put(ME, event("new", "New", "2027-01-05T09:00"));
    later(&signed, 2);
    assert_eq!(wait(signed.engine.refresh_due_calendars()).unwrap(), 0);
    later(&signed, 6);
    assert_eq!(wait(signed.engine.refresh_due_calendars()).unwrap(), 1);
    assert_eq!(signed.january().len(), 1);

    signed.fake.remove(ME, "new");
    wait(signed.engine.refresh_calendar(&signed.id(ME))).unwrap();
    assert!(signed.january().is_empty());
}

#[test]
fn a_failed_sync_is_explained_on_its_calendar_until_one_works() {
    let signed = signed_in();
    let calendar = signed.id(ME);
    let problem = || signed.engine.sync_status().unwrap()[0].last_error.clone();
    signed
        .fake
        .trouble("GET", "/events", Trouble::Refuse(403, "rateLimitExceeded"));
    assert!(wait(signed.engine.refresh_calendar(&calendar)).is_err());
    let sentence = problem().unwrap();
    assert!(
        sentence.ends_with('.') && !sentence.contains("rateLimit"),
        "{sentence}"
    );
    signed.sync();
    assert_eq!(problem(), None);
}

#[test]
fn a_google_event_alerts_only_from_when_it_first_arrived() {
    let signed = signed_in();
    signed
        .fake
        .put(ME, event("known", "Known", "2027-01-05T09:00"));
    signed.sync();
    let now = "2027-01-05T13:55:00Z";
    signed.set_now(now);
    signed.fake.put(ME, event("new", "New", "2027-01-05T09:00"));
    signed
        .fake
        .edit(ME, "known", json!({ "summary": "Renamed" }));
    signed.sync();
    assert_eq!(
        signed.list("2027-01-05", "2027-01-06"),
        ["2027-01-05T09:00 New", "2027-01-05T09:00 Renamed"]
    );
    let alarms = signed.alarms(now, "2027-01-06T00:00:00Z");
    assert_eq!(alarms, ["2027-01-05T08:30 Renamed"]);
}
