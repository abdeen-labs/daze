//! What an edit in Daze asks Google for.

use daze_core::engine::{EventExtras, Guest, Repeat};
use daze_core::error::{DraftField, Error};
use daze_core::model::*;
use daze_core::recur::EditScope;
use serde_json::{Value, json};

use super::engine_support::{all_day, before, on_day, timed, weekly as every_week};
use super::{ME, SUB, Signed, event, exception, lines, signed_in, weekly, with};

const TUESDAY: &str = "2027-01-05T09:00";
const THIS: EditScope = EditScope::ThisEvent;
const FOLLOWING: EditScope = EditScope::ThisAndFollowing;
const ALL: EditScope = EditScope::AllEvents;

/// An event with everything Daze shows, and several things it doesn't.
fn full() -> Value {
    with(
        event("full", "Review", TUESDAY),
        json!({
            "description": "<b>Bring</b> the plan",
            "location": "Room 5",
            "source": { "title": "Tracker", "url": "https://tracker.example.com/7" },
            "colorId": "11",
            "transparency": "transparent",
            "visibility": "confidential",
            "organizer": { "email": ME, "self": true },
            "creator": { "email": ME, "self": true },
            "attendees": [
                { "email": ME, "self": true, "organizer": true, "responseStatus": "accepted" },
                { "email": "ann@example.com", "displayName": "Ann", "additionalGuests": 2,
                  "responseStatus": "declined", "comment": "Sorry" },
            ],
            "hangoutLink": "https://meet.google.com/abc",
            "conferenceData": {
                "conferenceId": "abc",
                "signature": "signed",
                "entryPoints": [{ "entryPointType": "video", "pin": "77",
                                  "uri": "https://meet.google.com/abc" }],
            },
            "attachments": [{ "fileUrl": "https://drive.example.com/a", "title": "Plan",
                              "fileId": "a", "iconLink": "https://icons.example.com/a" }],
            "reminders": { "useDefault": false, "overrides": [
                { "method": "email", "minutes": 1440 }, { "method": "popup", "minutes": 45 },
            ] },
            "extendedProperties": { "private": { "other-app": "kept" } },
            "guestsCanModify": true,
            "guestsCanInviteOthers": false,
            "aFieldFromTheFuture": { "deep": [1, 2, 3] },
        }),
    )
}

fn attaching(files: &[(&str, Option<&str>)]) -> EventExtras {
    let attachment = |(url, title): &(&str, Option<&str>)| Attachment {
        url: url.to_string(),
        title: title.map(str::to_string),
        mime_type: None,
    };
    EventExtras {
        attachments: Some(files.iter().map(attachment).collect()),
        ..EventExtras::default()
    }
}

/// Builds a Google attachment payload including fields Daze does not expose.
fn file(id: &str, url: &str, title: &str) -> Value {
    json!({ "fileUrl": url, "title": title, "fileId": id, "mimeType": "text/plain",
            "iconLink": format!("https://icons.example.com/{id}") })
}

fn guest(email: &str) -> Guest {
    Guest {
        email: email.to_string(),
        name: None,
        is_optional: false,
    }
}

#[test]
fn editing_one_field_sends_that_field_and_leaves_everything_else_alone() {
    let signed = signed_in();
    let before = signed.fake.put(ME, full());
    signed.sync();
    signed.fake.take_seen();
    signed.edit(TUESDAY, THIS, |draft| draft.title = "Renamed".to_string());
    signed.send();

    let write = signed.write();
    assert_eq!(write.body, json!({ "summary": "Renamed" }));
    assert_eq!(write.if_match.as_deref(), before["etag"].as_str());
    let after = signed.fake.event(ME, "full");
    let expected = with(
        before,
        json!({ "summary": "Renamed", "etag": after["etag"] }),
    );
    assert_eq!(after, expected);
}

#[test]
fn a_draft_that_says_nothing_about_visibility_keeps_it() {
    let signed = signed_in();
    signed.fake.put(ME, full());
    signed.sync();
    signed.fake.take_seen();
    signed.edit(TUESDAY, THIS, |draft| {
        draft.visibility = None;
        draft.title = "Renamed".to_string();
    });
    signed.send();
    assert_eq!(signed.write().body, json!({ "summary": "Renamed" }));
}

#[test]
fn guests_need_an_address_and_a_calendar_that_can_invite_them() {
    let signed = signed_in();
    let local = signed.personal();
    let inviting = |email: &str| EventExtras {
        guests: Some(vec![guest(email)]),
        ..EventExtras::default()
    };
    let mut draft = signed.new_draft(ME, "Lunch", TUESDAY, "2027-01-05T10:00");
    let save = |draft: &_, email| signed.engine.save_event_with(draft, &inviting(email), ALL);
    for bad in ["ann", "@example.com", "ann@", "a b@example.com"] {
        assert!(save(&draft, bad).is_err(), "{bad}");
    }
    draft.calendar_id = local;
    assert!(save(&draft, "ann@example.com").is_err());
    assert!(signed.january().is_empty());
}

#[test]
fn saving_without_a_change_sends_nothing() {
    let signed = signed_in();
    signed.fake.put(ME, full());
    signed.sync();
    signed.fake.take_seen();
    signed.edit(TUESDAY, THIS, |_| {});
    signed.send();
    assert!(signed.writes().is_empty());
}

#[test]
fn each_field_is_sent_the_way_google_wants_it() {
    type Edit = fn(&mut daze_core::engine::EventDraft);
    let cases: [(Edit, Value); 12] = [
        (
            |d| d.notes = Some("Plain".into()),
            json!({ "description": "Plain" }),
        ),
        (|d| d.notes = None, json!({ "description": null })),
        (|d| d.location = None, json!({ "location": null })),
        (
            |d| d.url = Some("https://other.example.com".into()),
            json!({ "source": { "title": "https://other.example.com",
                                "url": "https://other.example.com" } }),
        ),
        (|d| d.url = None, json!({ "source": null })),
        // The nearest color Google has.
        (
            |d| d.color = Some("#A0BBFF".into()),
            json!({ "colorId": "1" }),
        ),
        (|d| d.color = None, json!({ "colorId": null })),
        (
            |d| d.availability = Availability::Busy,
            json!({ "transparency": "opaque" }),
        ),
        (
            |d| d.visibility = Some(Visibility::Public),
            json!({ "visibility": "public" }),
        ),
        (
            |d| d.alerts = None,
            json!({ "reminders": { "useDefault": true, "overrides": null } }),
        ),
        (
            |d| d.time = timed("2027-01-05T09:00", "2027-01-05T11:30"),
            json!({ "end": { "date": null, "dateTime": "2027-01-05T11:30:00",
                             "timeZone": "America/New_York" } }),
        ),
        (
            |d| d.time = all_day("2027-01-05", "2027-01-06"),
            json!({
                "start": { "date": "2027-01-05", "dateTime": null, "timeZone": null },
                "end": { "date": "2027-01-06", "dateTime": null, "timeZone": null },
            }),
        ),
    ];
    for (edit, body) in cases {
        let signed = signed_in();
        signed.fake.put(ME, full());
        signed.sync();
        signed.fake.take_seen();
        signed.edit(TUESDAY, THIS, edit);
        let mine = signed.january()[0].clone();
        signed.send();
        let mut sent = signed.write().body;
        // An all-day event counts its reminders from midnight, so those are sent as well.
        if body["start"]["date"].is_string() {
            sent.as_object_mut().unwrap().remove("reminders");
        }
        assert_eq!(sent, body);
        signed.sync();
        assert_eq!(signed.january(), [mine], "Google's answer changes nothing");
    }
}

#[test]
fn a_new_event_arrives_with_everything_it_was_given() {
    let signed = signed_in();
    let mut draft = signed.new_draft(ME, "Kickoff", TUESDAY, "2027-01-05T10:00");
    draft.notes = Some("Agenda".to_string());
    draft.location = Some("Room 1".to_string());
    draft.color = Some("#DC2127".to_string());
    draft.visibility = Some(Visibility::Private);
    draft.availability = Availability::Free;
    draft.alerts = Some(vec![before(10)]);
    draft.repeat = every_week();
    let extras = EventExtras {
        guests: Some(vec![guest("ann@example.com")]),
        meeting: Some(true),
        attachments: Some(vec![Attachment {
            url: "https://drive.example.com/a".to_string(),
            title: Some("Plan".to_string()),
            mime_type: None,
        }]),
        ..EventExtras::default()
    };
    signed.engine.save_event_with(&draft, &extras, ALL).unwrap();
    let shown = signed.find(TUESDAY);
    let more = signed.engine.event_more(&shown.event_id, &shown.key);
    assert!(more.unwrap().is_meeting_pending || signed.unsent() == 0);
    signed.send();

    let write = signed.write();
    assert_eq!(write.path, format!("/calendars/{ME}/events"));
    assert_eq!(write.query["sendUpdates"], "all");
    let made = &signed.fake.events(ME)[0];
    for (name, value) in [
        ("summary", json!("Kickoff")),
        ("description", json!("Agenda")),
        ("location", json!("Room 1")),
        ("colorId", json!("11")),
        ("visibility", json!("private")),
        ("transparency", json!("transparent")),
        ("recurrence", json!(["RRULE:FREQ=WEEKLY"])),
    ] {
        assert_eq!(made[name], value, "{name}");
    }
    assert_eq!(made["attendees"][0]["email"], "ann@example.com");
    assert_eq!(made["attachments"][0]["title"], "Plan");
    assert_eq!(
        made["reminders"],
        json!({ "useDefault": false, "overrides": [{ "method": "popup", "minutes": 10 }] })
    );
    let read = signed.event_at(TUESDAY);
    assert_eq!(
        read.id, shown.event_id,
        "it keeps the ID it had before it was sent"
    );
    assert_eq!(
        read.conference.unwrap().url,
        made["hangoutLink"].as_str().unwrap()
    );
}

#[test]
fn guests_are_added_and_removed_without_losing_what_google_knows_about_the_others() {
    let signed = signed_in();
    signed.fake.put(ME, full());
    signed.sync();
    signed.edit_with(
        TUESDAY,
        EventExtras {
            guests: Some(vec![guest("ANN@example.com"), guest("bob@example.com")]),
            notify_guests: false,
            ..EventExtras::default()
        },
    );
    signed.send();
    assert_eq!(signed.write().query["sendUpdates"], "none");
    let attendees = signed.fake.event(ME, "full")["attendees"].clone();
    let old = full()["attendees"].clone();
    assert_eq!((&attendees[0], &attendees[1]), (&old[0], &old[1]));
    assert_eq!(attendees[2]["email"], "bob@example.com");

    signed.edit_with(
        TUESDAY,
        EventExtras {
            guests: Some(vec![guest("bob@example.com")]),
            ..EventExtras::default()
        },
    );
    signed.send();
    let attendees = signed.fake.event(ME, "full")["attendees"].clone();
    let emails: Vec<&Value> = attendees
        .as_array()
        .unwrap()
        .iter()
        .map(|one| &one["email"])
        .collect();
    assert_eq!(emails, [ME, "bob@example.com"]);
}

#[test]
fn attachments_are_added_and_removed_without_losing_what_google_knows_about_the_others() {
    const PLAN: &str = "https://drive.example.com/plan";
    const COPY: &str = "https://drive.example.com/copy";
    let (plan, first, second) = (
        file("plan", PLAN, "Plan"),
        file("first", COPY, "First"),
        file("second", COPY, "Second"),
    );
    // Daze hides non-HTTP(S) attachments, so editing visible attachments must preserve this one.
    let hidden = file("hidden", "ftp://files.example.com/old", "Old");
    let signed = signed_in();
    let event = event("files", "Files", TUESDAY);
    let files = json!({ "attachments": [plan, first, second, hidden] });
    signed.fake.put(ME, with(event, files));
    signed.sync();
    signed.fake.take_seen();
    signed.edit_with(
        TUESDAY,
        attaching(&[
            (PLAN, Some("Renamed")),
            (COPY, Some("Second")),
            (" https://new.example.com ", Some(" ")),
        ]),
    );
    signed.send();
    let renamed = file("plan", PLAN, "Renamed");
    let new = json!({ "fileUrl": "https://new.example.com" });
    assert_eq!(
        signed.write().body,
        json!({ "attachments": [renamed, second, new, hidden] })
    );

    signed.edit_with(TUESDAY, attaching(&[]));
    signed.send();
    let after = signed.fake.event(ME, "files");
    assert_eq!(after["attachments"], json!([hidden]));
}

#[test]
fn attachments_google_would_refuse_are_refused_at_once() {
    let signed = signed_in();
    signed.fake.put(ME, full());
    signed.sync();
    let draft = signed.draft_at(TUESDAY);
    let links: Vec<String> = (0..26)
        .map(|n| format!("https://example.com/{n}"))
        .collect();
    let many: Vec<(&str, Option<&str>)> = links.iter().map(|link| (link.as_str(), None)).collect();
    let save = |files| {
        signed
            .engine
            .save_event_with(&draft, &attaching(files), THIS)
    };
    for bad in [
        &many[..],
        &[("example.com", None)],
        &[("file:///etc/passwd", None)],
    ] {
        let error = save(bad).unwrap_err();
        let field = match &error {
            Error::InvalidDraft { field, .. } => *field,
            _ => panic!("{error}"),
        };
        assert_eq!(field, DraftField::Attachments);
    }
    save(&many[..25]).unwrap();
}

#[test]
fn attachments_follow_the_scope_of_an_edit() {
    const PLAN: &str = "https://drive.example.com/plan";
    const OWN: &str = "https://drive.example.com/own";
    let (plan, own) = (file("plan", PLAN, "Plan"), file("own", OWN, "Own"));
    let added = json!({ "fileUrl": "https://new.example.com", "title": "New" });
    let new = ("https://new.example.com", Some("New"));
    let attached = |signed: &Signed, start: &str| -> Vec<String> {
        let event = signed.event_at(start);
        let titles = event.attachments.into_iter().filter_map(|one| one.title);
        titles.collect()
    };
    let begin = || {
        let signed = signed_in();
        let series = weekly("standup", "Standup");
        let series = with(series, json!({ "attachments": [plan] }));
        signed.fake.put(ME, series);
        let own = json!({ "attachments": [plan, own] });
        signed.fake.put(ME, exception("standup", "2027-01-18", own));
        signed.sync();
        signed.fake.take_seen();
        signed
    };
    let save = |signed: &Signed, start: &str, files: &[_], scope| {
        let draft = signed.draft_at(start);
        let extras = attaching(files);
        signed
            .engine
            .save_event_with(&draft, &extras, scope)
            .unwrap();
        signed.send();
        let writes = signed.writes();
        signed.sync();
        writes
    };

    let signed = begin();
    let writes = save(
        &signed,
        "2027-01-11T09:00",
        &[(PLAN, Some("Plan")), new],
        THIS,
    );
    assert_eq!(writes[0].body, json!({ "attachments": [plan, added] }));
    assert_eq!(attached(&signed, "2027-01-04T09:00"), ["Plan"]);
    assert_eq!(attached(&signed, "2027-01-11T09:00"), ["Plan", "New"]);

    let signed = begin();
    let writes = save(
        &signed,
        "2027-01-11T09:00",
        &[(PLAN, Some("Plan")), new],
        FOLLOWING,
    );
    assert_eq!(writes[0].method, "POST");
    assert_eq!(writes[0].body["attachments"], json!([plan, added]));
    assert_eq!(attached(&signed, "2027-01-04T09:00"), ["Plan"]);
    assert_eq!(attached(&signed, "2027-01-25T09:00"), ["Plan", "New"]);

    // Editing the series from an exception promotes that occurrence's attachment to the series.
    let signed = begin();
    let files = [(PLAN, Some("Plan")), (OWN, Some("Own"))];
    let writes = save(&signed, "2027-01-18T09:00", &files, ALL);
    assert_eq!(writes[0].body["attachments"], json!([plan, own]));
    assert_eq!(attached(&signed, "2027-01-04T09:00"), ["Plan", "Own"]);
}

#[test]
fn an_occurrence_keeps_its_own_attachments_when_its_series_is_split() {
    let own = file("own", "https://drive.example.com/own", "Own");
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    let more = json!({ "attachments": [own] });
    signed
        .fake
        .put(ME, exception("standup", "2027-01-18", more));
    signed.sync();
    signed.fake.take_seen();
    signed.edit("2027-01-11T09:00", FOLLOWING, |draft| {
        draft.location = Some("Roof".to_string())
    });
    signed.send();
    let sent = signed.writes();
    let sent: Vec<&Value> = sent.iter().map(|one| &one.body["attachments"]).collect();
    assert!(sent.contains(&&json!([own])), "{sent:?}");
}

#[test]
fn a_meeting_link_is_made_and_removed_on_request() {
    let signed = signed_in();
    signed.fake.put(ME, event("plain", "Plain", TUESDAY));
    signed.sync();
    let meeting = |wanted| EventExtras {
        meeting: Some(wanted),
        ..EventExtras::default()
    };
    signed.edit_with(TUESDAY, meeting(true));
    signed.send();
    let link = signed.fake.event(ME, "plain")["hangoutLink"].clone();
    assert_eq!(
        signed.event_at(TUESDAY).conference.unwrap().url,
        link.as_str().unwrap()
    );
    signed.edit_with(TUESDAY, meeting(false));
    signed.send();
    assert!(signed.fake.event(ME, "plain")["conferenceData"].is_null());
    assert!(signed.event_at(TUESDAY).conference.is_none());
}

#[test]
fn focus_time_is_created_and_changed_but_only_in_the_primary_calendar() {
    let signed = signed_in();
    let team = "team@group.calendar.google.com";
    signed
        .fake
        .add_calendar(SUB, team, "Team", "owner", json!({}));
    signed.sync();
    signed.fake.take_seen();
    let focus = |message: &str| EventExtras {
        details: Some(TypeDetails::FocusTime {
            decline: AutoDecline::AllConflicts,
            decline_message: Some(message.to_string()),
            do_not_disturb: true,
        }),
        ..EventExtras::default()
    };
    let draft = signed.new_draft(ME, "Focus", TUESDAY, "2027-01-05T10:00");
    signed
        .engine
        .save_event_with(&draft, &focus("Later"), ALL)
        .unwrap();
    signed.send();
    let body = signed.write().body;
    assert_eq!(body["eventType"], "focusTime");
    assert_eq!(
        body["focusTimeProperties"],
        json!({ "autoDeclineMode": "declineAllConflictingInvitations",
                "declineMessage": "Later", "chatStatus": "doNotDisturb" })
    );
    signed.edit_with(TUESDAY, focus("Tomorrow"));
    signed.send();
    let body = signed.write().body;
    assert!(body["eventType"].is_null(), "it can't be changed: {body}");
    assert_eq!(body["focusTimeProperties"]["declineMessage"], "Tomorrow");

    let draft = signed.new_draft(team, "Focus", TUESDAY, "2027-01-05T10:00");
    assert!(
        signed
            .engine
            .save_event_with(&draft, &focus("No"), ALL)
            .is_err()
    );
}

#[test]
fn a_calendar_that_only_shares_busy_times_or_reading_takes_no_edits() {
    let signed = signed_in();
    for (id, role) in [
        ("busy@example.com", "freeBusyReader"),
        ("read@example.com", "reader"),
    ] {
        signed.fake.add_calendar(SUB, id, id, role, json!({}));
        signed.fake.put(id, event("theirs", "Theirs", TUESDAY));
        signed.sync();
        let draft = signed.new_draft(id, "Mine", TUESDAY, "2027-01-05T10:00");
        assert!(signed.engine.save_event(&draft, ALL).is_err());
        let shown = signed.find(TUESDAY);
        let deleted = signed.engine.delete_event(&shown.event_id, &shown.key, ALL);
        assert!(deleted.is_err());
        signed.fake.remove(id, "theirs");
        signed.sync();
    }
}

// ----- Series ------------------------------------------------------------------------------

#[test]
fn an_edit_of_one_occurrence_goes_to_that_occurrence() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.sync();
    signed.fake.take_seen();
    signed.edit("2027-01-11T09:00", THIS, |draft| {
        draft.title = "Special".to_string()
    });
    signed.send();
    let write = signed.write();
    assert_eq!(
        write.path,
        format!("/calendars/{ME}/events/standup_20270111T140000Z")
    );
    assert_eq!(write.body, json!({ "summary": "Special" }));
    assert!(write.if_match.is_some());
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
fn an_occurrence_is_found_by_its_time_when_google_calls_it_something_else() {
    let signed = signed_in();
    signed.fake.use_odd_instance_ids();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.sync();
    signed.edit("2027-01-11T09:00", THIS, |draft| {
        draft.title = "Special".to_string()
    });
    signed.send();
    let own = signed.fake.event(ME, "standup_R20270111T140000Z");
    assert_eq!(own["summary"], "Special");
    signed.sync();
    assert_eq!(
        signed.list("2027-01-10", "2027-01-13"),
        ["2027-01-11T09:00 Special"]
    );
    assert_eq!(signed.unsent(), 0);
}

#[test]
fn deleting_one_occurrence_cancels_it_and_keeps_the_series() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.sync();
    signed.fake.take_seen();
    signed.delete("2027-01-11T09:00", THIS);
    signed.send();
    let write = signed.write();
    assert_eq!(write.body, json!({ "status": "cancelled" }));
    assert_eq!(signed.fake.event(ME, "standup")["status"], "confirmed");
    signed.sync();
    assert_eq!(
        signed.list("2027-01-01", "2027-01-20"),
        ["2027-01-04T09:00 Standup", "2027-01-18T09:00 Standup"]
    );
}

#[test]
fn an_edit_of_all_events_is_one_patch_of_the_series() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.fake.put(
        ME,
        exception("standup", "2027-01-18", json!({ "location": "Roof" })),
    );
    signed.sync();
    signed.fake.take_seen();
    signed.edit("2027-01-11T09:00", ALL, |draft| {
        draft.color = Some("#DC2127".to_string())
    });
    signed.send();
    let write = signed.write();
    assert_eq!(write.path, format!("/calendars/{ME}/events/standup"));
    assert_eq!(write.body, json!({ "colorId": "11" }));
    let own = signed.fake.event(ME, "standup_20270118T140000Z");
    assert_eq!(own["location"], "Roof");
}

#[test]
fn an_edit_of_this_and_following_makes_a_second_series_before_ending_the_first() {
    let signed = signed_in();
    let series = with(
        weekly("standup", "Standup"),
        json!({ "extendedProperties": { "private": { "other-app": "kept" } } }),
    );
    signed.fake.put(ME, series);
    signed.sync();
    signed.fake.take_seen();
    signed.edit("2027-01-18T09:00", FOLLOWING, |draft| {
        draft.title = "Sync".to_string();
        draft.time = timed("2027-01-18T10:00", "2027-01-18T11:00");
    });
    signed.send();
    let writes = signed.writes();
    assert_eq!(
        lines(&writes),
        [
            format!("POST /calendars/{ME}/events"),
            format!("PATCH /calendars/{ME}/events/standup"),
        ]
    );
    assert_eq!(
        writes[0].body["extendedProperties"]["private"]["other-app"],
        "kept"
    );
    let changed: Vec<&String> = writes[1].body.as_object().unwrap().keys().collect();
    assert_eq!(changed, ["recurrence"]);
    signed.sync();
    assert_eq!(
        signed.list("2027-01-01", "2027-02-01"),
        [
            "2027-01-04T09:00 Standup",
            "2027-01-11T09:00 Standup",
            "2027-01-18T10:00 Sync",
            "2027-01-25T10:00 Sync",
        ]
    );
}

#[test]
fn deleting_this_and_following_only_ends_the_series() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.sync();
    signed.fake.take_seen();
    signed.delete("2027-01-18T09:00", FOLLOWING);
    signed.send();
    assert_eq!(
        lines(&signed.writes()),
        [format!("PATCH /calendars/{ME}/events/standup")]
    );
    assert_eq!(signed.fake.events(ME).len(), 1);
    signed.sync();
    assert_eq!(signed.january().len(), 2);
}

#[test]
fn moving_a_whole_series_keeps_the_occurrences_that_were_changed() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.fake.put(
        ME,
        exception("standup", "2027-01-18", json!({ "summary": "Special" })),
    );
    signed.sync();
    signed.edit("2027-01-11T09:00", ALL, |draft| {
        draft.time = timed("2027-01-11T10:00", "2027-01-11T11:00");
    });
    let expected = signed.list("2027-01-01", "2027-02-01");
    assert_eq!(expected[1], "2027-01-11T10:00 Standup");
    assert!(expected[2].ends_with("Special"));
    signed.sync();
    signed.sync();
    assert_eq!(signed.list("2027-01-01", "2027-02-01"), expected);
    assert_eq!(signed.unsent(), 0);
}

#[test]
fn deleting_a_series_is_one_request() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed
        .fake
        .put(ME, exception("standup", "2027-01-18", json!({})));
    signed.sync();
    signed.fake.take_seen();
    signed.delete("2027-01-11T09:00", ALL);
    signed.send();
    assert_eq!(
        lines(&signed.writes()),
        [format!("DELETE /calendars/{ME}/events/standup")]
    );
    signed.sync();
    assert!(signed.january().is_empty() && signed.fake.events(ME).is_empty());
}

#[test]
fn an_event_becomes_a_series_and_a_single_event_again() {
    let signed = signed_in();
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed.sync();
    signed.edit(TUESDAY, ALL, |draft| draft.repeat = every_week());
    signed.sync();
    assert_eq!(
        signed.fake.event(ME, "lunch")["recurrence"],
        json!(["RRULE:FREQ=WEEKLY"])
    );
    assert_eq!(signed.january().len(), 4);
    signed.edit(TUESDAY, ALL, |draft| draft.repeat = Repeat::None);
    signed.sync();
    assert!(signed.fake.event(ME, "lunch")["recurrence"].is_null());
    assert_eq!(signed.january().len(), 1);
}

// ----- Moving to another calendar ----------------------------------------------------------

#[test]
fn an_event_moves_between_calendars_of_one_account_with_googles_own_move() {
    let signed = signed_in();
    let team = "team@group.calendar.google.com";
    signed
        .fake
        .add_calendar(SUB, team, "Team", "owner", json!({}));
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.fake.put(
        ME,
        exception("standup", "2027-01-11", json!({ "summary": "Special" })),
    );
    signed.sync();
    signed.fake.take_seen();
    let to = signed.id(team);
    signed.edit("2027-01-04T09:00", ALL, |draft| {
        draft.calendar_id = to.clone()
    });
    let expected = signed.list("2027-01-01", "2027-01-20");
    signed.send();
    let write = signed.write();
    assert_eq!(write.path, format!("/calendars/{ME}/events/standup/move"));
    assert_eq!(write.query["destination"], team);
    signed.sync();
    assert_eq!(signed.list("2027-01-01", "2027-01-20"), expected);
    assert!(signed.january().iter().all(|one| one.calendar_id == to));
}

#[test]
fn an_event_moves_to_another_account_as_a_copy() {
    let signed = signed_in();
    signed.fake.add_user("2", "other@example.com");
    let other = super::sign_in(&signed, &signed.fake, "2");
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed.sync();
    signed.edit(TUESDAY, ALL, |draft| {
        draft.calendar_id = CalendarId::for_provider(&other, "other@example.com");
        draft.location = Some("Diner".to_string());
    });
    signed.sync();
    super::wait(signed.engine.refresh_account(&other)).unwrap();
    assert!(signed.fake.events(ME).is_empty());
    let there = signed.fake.events("other@example.com");
    assert_eq!(there.len(), 1);
    assert_eq!(
        (&there[0]["summary"], &there[0]["location"]),
        (&json!("Lunch"), &json!("Diner"))
    );
    assert_eq!(signed.january().len(), 1);
}

// ----- Replying to invitations -------------------------------------------------------------

fn invitation(resource: Value) -> Value {
    with(
        resource,
        json!({
            "organizer": { "email": "boss@example.com" },
            "attendees": [
                { "email": "boss@example.com", "organizer": true, "responseStatus": "accepted" },
                { "email": ME, "self": true, "responseStatus": "needsAction" },
            ],
        }),
    )
}

#[test]
fn a_reply_changes_only_the_users_own_answer() {
    let signed = signed_in();
    signed
        .fake
        .put(ME, invitation(event("review", "Review", TUESDAY)));
    signed.sync();
    signed.fake.take_seen();
    let shown = signed.find(TUESDAY);
    let more = signed
        .engine
        .event_more(&shown.event_id, &shown.key)
        .unwrap();
    assert!(more.can_reply);
    let reply = |rsvp, comment| {
        let saved =
            signed
                .engine
                .reply_to_invitation(&shown.event_id, &shown.key, THIS, rsvp, comment);
        saved.unwrap();
        signed.send();
        signed.write()
    };
    let write = reply(RsvpStatus::Accepted, Some("Gladly"));
    assert_eq!(write.body["attendeesOmitted"], true);
    assert_eq!(write.body["attendees"].as_array().unwrap().len(), 1);
    assert_eq!(write.query["sendUpdates"], "all");
    reply(RsvpStatus::Declined, None);

    let attendees = signed.fake.event(ME, "review")["attendees"].clone();
    assert_eq!(attendees[0]["responseStatus"], "accepted");
    assert_eq!(attendees[1]["responseStatus"], "declined");
    assert_eq!(
        attendees[1]["comment"], "Gladly",
        "a reply without a comment leaves it"
    );
    assert_eq!(signed.find(TUESDAY).rsvp, Some(RsvpStatus::Declined));
}

#[test]
fn a_reply_covers_one_occurrence_or_all_of_them() {
    let signed = signed_in();
    signed.fake.put(ME, invitation(weekly("review", "Review")));
    signed.sync();
    let answer = |start: &str, scope, rsvp| {
        let shown = signed.find(start);
        let id = &shown.event_id;
        let saved = signed
            .engine
            .reply_to_invitation(id, &shown.key, scope, rsvp, None);
        saved.map(|_| signed.sync())
    };
    let replies = || -> Vec<RsvpStatus> {
        let shown = signed.january();
        shown.iter().filter_map(|one| one.rsvp).collect()
    };
    use RsvpStatus::{Accepted, Declined, NeedsAction};
    answer("2027-01-11T09:00", THIS, Declined).unwrap();
    assert_eq!(replies(), [NeedsAction, Declined, NeedsAction, NeedsAction]);
    answer("2027-01-04T09:00", ALL, Accepted).unwrap();
    assert_eq!(replies(), [Accepted; 4]);
    assert!(answer("2027-01-04T09:00", FOLLOWING, Declined).is_err());
}

// ----- Alerts ------------------------------------------------------------------------------

#[test]
fn alerts_google_cannot_hold_stay_in_daze_and_survive_a_sync() {
    let signed = signed_in();
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed.sync();
    let alerts = vec![
        on_day(0, 18 * 60),
        before(0),
        on_day(0, 7 * 60),
        before(40_320),
    ];
    signed.edit(TUESDAY, THIS, |draft| draft.alerts = Some(alerts.clone()));
    signed.send();
    let reminders = signed.fake.event(ME, "lunch")["reminders"].clone();
    assert_eq!(
        reminders["overrides"],
        json!([{ "method": "popup", "minutes": 0 }, { "method": "popup", "minutes": 40_320 }])
    );
    // Someone changes something else, and a full sync reads it all again.
    signed
        .fake
        .edit(ME, "lunch", json!({ "location": "Diner" }));
    signed.fake.expire_sync_tokens();
    signed.sync();
    let EventAlerts::Custom(kept) = signed.event_at(TUESDAY).alerts else {
        panic!("the alerts are gone")
    };
    assert_eq!(kept.len(), 4);
    assert!(alerts.iter().all(|alert| kept.contains(alert)));

    // A reminder taken off on Google's site goes, and what Google never knew of stays.
    let left = json!([{ "method": "popup", "minutes": 0 }]);
    let left = json!({ "reminders": { "useDefault": false, "overrides": left } });
    signed.fake.edit(ME, "lunch", left);
    signed.sync();
    let EventAlerts::Custom(kept) = signed.event_at(TUESDAY).alerts else {
        panic!("the alerts are gone")
    };
    assert!(!kept.contains(&before(40_320)));
    assert!(kept.contains(&on_day(0, 18 * 60)) && kept.contains(&on_day(0, 7 * 60)));
}

#[test]
fn google_gets_the_five_alerts_nearest_the_start_after_its_emails() {
    let signed = signed_in();
    signed.fake.put(ME, full());
    signed.sync();
    let alerts: Vec<AlertSpec> = [70, 10, 60, 20, 50, 30, 40].map(before).to_vec();
    signed.edit(TUESDAY, THIS, |draft| draft.alerts = Some(alerts.clone()));
    signed.send();
    let overrides = signed.fake.event(ME, "full")["reminders"]["overrides"].clone();
    let minutes: Vec<u64> = overrides
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one["minutes"].as_u64().unwrap())
        .collect();
    assert_eq!(minutes, [1440, 10, 20, 30, 40]);
    assert_eq!(overrides[0]["method"], "email");
    signed.fake.expire_sync_tokens();
    signed.sync();
    let EventAlerts::Custom(kept) = signed.event_at(TUESDAY).alerts else {
        panic!("the alerts are gone")
    };
    assert_eq!(kept.len(), 7);
}

#[test]
fn an_alert_the_day_before_an_all_day_event_becomes_minutes_before_midnight() {
    let signed = signed_in();
    let mut draft = signed.new_draft(ME, "Holiday", TUESDAY, "2027-01-05T10:00");
    draft.time = all_day("2027-01-05", "2027-01-06");
    draft.alerts = Some(vec![on_day(1, 17 * 60), on_day(0, 9 * 60)]);
    signed.engine.save_event(&draft, ALL).unwrap();
    signed.send();
    assert_eq!(
        signed.fake.events(ME)[0]["reminders"]["overrides"],
        json!([{ "method": "popup", "minutes": 420 }])
    );
}
