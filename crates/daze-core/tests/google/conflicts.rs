//! The same event changed here and elsewhere.

use std::collections::BTreeMap;

use daze_core::engine::{EventDraft, EventExtras, Guest, ProblemItem};
use daze_core::google::edit::Field;
use daze_core::model::*;
use daze_core::recur::EditScope;
use serde_json::{Value, json};

use super::engine_support::{before, timed, wait};
use super::{ME, Signed, event, exception, lines, signed_in, weekly, with};

const TUESDAY: &str = "2027-01-05T09:00";
const THIS: EditScope = EditScope::ThisEvent;

fn guest(email: &str) -> Guest {
    Guest {
        email: email.to_string(),
        name: None,
        is_optional: false,
    }
}

fn base() -> Value {
    with(
        event("both", "Review", TUESDAY),
        json!({
            "description": "Notes",
            "location": "Room 5",
            "organizer": { "email": ME, "self": true },
            "attendees": [
                { "email": ME, "self": true, "organizer": true, "responseStatus": "accepted" },
                { "email": "ann@example.com", "responseStatus": "needsAction" },
            ],
            "hangoutLink": "https://meet.google.com/abc",
            "conferenceData": { "conferenceId": "abc", "entryPoints": [
                { "entryPointType": "video", "uri": "https://meet.google.com/abc" }] },
        }),
    )
}

/// Both sides change the event without knowing of each other.
fn clash(mine: impl FnOnce(&Signed), theirs: Value) -> Signed {
    let signed = signed_in();
    signed.fake.put(ME, base());
    signed.sync();
    signed.fake.set_offline(true);
    mine(&signed);
    signed.fake.edit(ME, "both", theirs);
    signed.fake.set_offline(false);
    signed.send();
    signed
}

fn conflicting(problem: &ProblemItem) -> Vec<Field> {
    let conflict = problem.conflict.as_ref().unwrap();
    assert!(!conflict.deleted);
    conflict.fields.iter().map(|one| one.field).collect()
}

struct Case {
    field: Field,
    draft: fn(&mut EventDraft),
    extras: fn(&mut EventExtras),
    theirs: Value,
    /// Finds the field in the event.
    look: fn(&Value) -> Value,
    mine: Value,
}

fn cases() -> Vec<Case> {
    let none: fn(&mut EventExtras) = |_| {};
    let as_is: fn(&mut EventDraft) = |_| {};
    let case = |field, draft, extras, theirs, look, mine| Case {
        field,
        draft,
        extras,
        theirs,
        look,
        mine,
    };
    vec![
        case(
            Field::Title,
            |d| d.title = "Mine".into(),
            none,
            json!({ "summary": "Theirs" }),
            |e| e["summary"].clone(),
            json!("Mine"),
        ),
        case(
            Field::Notes,
            |d| d.notes = Some("Mine".into()),
            none,
            json!({ "description": "Theirs" }),
            |e| e["description"].clone(),
            json!("Mine"),
        ),
        case(
            Field::Location,
            |d| d.location = None,
            none,
            json!({ "location": "Theirs" }),
            |e| e["location"].clone(),
            Value::Null,
        ),
        case(
            Field::Link,
            |d| d.url = Some("https://mine.example.com".into()),
            none,
            json!({ "source": { "url": "https://theirs.example.com" } }),
            |e| e["source"]["url"].clone(),
            json!("https://mine.example.com"),
        ),
        // The rule and the time are one: here one side changes each.
        case(
            Field::Time,
            |d| d.time = timed("2027-01-05T10:00", "2027-01-05T11:00"),
            none,
            json!({ "recurrence": ["RRULE:FREQ=WEEKLY"] }),
            |e| e["start"]["dateTime"].clone(),
            json!("2027-01-05T10:00:00"),
        ),
        case(
            Field::Alerts,
            |d| d.alerts = Some(vec![before(5)]),
            none,
            json!({ "reminders": { "useDefault": false, "overrides": [] } }),
            |e| e["reminders"]["overrides"][0]["minutes"].clone(),
            json!(5),
        ),
        case(
            Field::Visibility,
            |d| d.visibility = Some(Visibility::Private),
            none,
            json!({ "visibility": "public" }),
            |e| e["visibility"].clone(),
            json!("private"),
        ),
        case(
            Field::Color,
            |d| d.color = Some("#DC2127".into()),
            none,
            json!({ "colorId": "1" }),
            |e| e["colorId"].clone(),
            json!("11"),
        ),
        case(
            Field::Guests,
            as_is,
            |x| x.guests = Some(vec![]),
            json!({ "attendees": [
                { "email": ME, "self": true, "organizer": true, "responseStatus": "accepted" },
                { "email": "ann@example.com", "optional": true },
            ] }),
            |e| e["attendees"][1]["email"].clone(),
            Value::Null,
        ),
        case(
            Field::Meeting,
            as_is,
            |x| x.meeting = Some(false),
            json!({ "conferenceData": { "conferenceId": "other" } }),
            |e| e["conferenceData"]["conferenceId"].clone(),
            Value::Null,
        ),
        case(
            Field::Attachments,
            as_is,
            |x| {
                x.attachments = Some(vec![Attachment {
                    url: "https://mine.example.com/a".into(),
                    title: None,
                    mime_type: None,
                }]);
            },
            json!({ "attachments": [{ "fileUrl": "https://theirs.example.com/a" }] }),
            |e| e["attachments"][0]["fileUrl"].clone(),
            json!("https://mine.example.com/a"),
        ),
    ]
}

fn edit(signed: &Signed, case: &Case) {
    let mut draft = signed.draft_at(TUESDAY);
    let mut extras = EventExtras::default();
    (case.draft)(&mut draft);
    (case.extras)(&mut extras);
    signed
        .engine
        .save_event_with(&draft, &extras, THIS)
        .unwrap();
}

#[test]
fn a_field_changed_on_both_sides_waits_for_the_user_and_either_side_can_win() {
    for case in cases() {
        for keep_mine in [true, false] {
            let signed = clash(|signed| edit(signed, &case), case.theirs.clone());
            let problems = signed.problems();
            assert_eq!(problems.len(), 1, "{:?}", case.field);
            assert_eq!(conflicting(&problems[0]), [case.field]);
            let theirs = signed.fake.event(ME, "both");
            assert_ne!((case.look)(&theirs), case.mine, "nothing was overwritten");

            let choice = BTreeMap::from([(case.field, keep_mine)]);
            signed
                .engine
                .resolve_conflict(problems[0].id, &choice)
                .unwrap();
            signed.sync();
            let after = signed.fake.event(ME, "both");
            if keep_mine {
                assert_eq!((case.look)(&after), case.mine, "{:?}", case.field);
            } else {
                assert_eq!(after, theirs, "{:?}", case.field);
            }
            assert!(signed.problems().is_empty() && signed.unsent() == 0);
        }
    }
}

#[test]
fn changes_to_different_fields_are_both_kept_without_asking() {
    for case in cases() {
        // Something that no case touches.
        let signed = clash(
            |signed| edit(signed, &case),
            json!({ "transparency": "transparent" }),
        );
        assert!(signed.problems().is_empty(), "{:?}", case.field);
        let after = signed.fake.event(ME, "both");
        assert_eq!((case.look)(&after), case.mine, "{:?}", case.field);
        assert_eq!(after["transparency"], "transparent");
        let shown = signed.show("2027-01-05", "2027-01-06");
        assert!(shown[0].is_free, "the other side's change shows here");
    }
}

#[test]
fn a_conflict_about_attachments_names_each_file_and_its_link() {
    let cases = cases();
    let case = cases.iter().find(|one| one.field == Field::Attachments);
    let theirs = json!({ "attachments": [
        { "fileUrl": "https://theirs.example.com/a", "title": "Plan, final" },
        { "fileUrl": "https://theirs.example.com/b" },
    ] });
    let signed = clash(|signed| edit(signed, case.unwrap()), theirs);
    let problems = signed.problems();
    let conflict = &problems[0].conflict.as_ref().unwrap().fields[0];
    assert_eq!(conflict.mine.text, "https://mine.example.com/a");
    assert_eq!(
        conflict.theirs.text,
        "Plan, final (https://theirs.example.com/a)\nhttps://theirs.example.com/b"
    );
}

#[test]
fn the_same_change_on_both_sides_is_no_conflict() {
    let signed = clash(
        |signed| signed.edit(TUESDAY, THIS, |draft| draft.title = "Same".to_string()),
        json!({ "summary": "Same" }),
    );
    assert!(signed.problems().is_empty() && signed.unsent() == 0);
}

#[test]
fn guests_added_on_each_side_all_stay() {
    let mut theirs = base()["attendees"].clone();
    let bob = json!({ "email": "bob@example.com", "responseStatus": "accepted" });
    theirs.as_array_mut().unwrap().push(bob);
    let signed = clash(
        |signed| {
            signed.edit_with(
                TUESDAY,
                EventExtras {
                    guests: Some(vec![guest("ann@example.com"), guest("cleo@example.com")]),
                    ..EventExtras::default()
                },
            );
        },
        json!({ "attendees": theirs }),
    );
    assert!(signed.problems().is_empty());
    let attendees = signed.fake.event(ME, "both")["attendees"].clone();
    let emails: Vec<&Value> = attendees
        .as_array()
        .unwrap()
        .iter()
        .map(|one| &one["email"])
        .collect();
    assert_eq!(
        emails,
        [ME, "ann@example.com", "bob@example.com", "cleo@example.com"]
    );
    assert_eq!(attendees[2]["responseStatus"], "accepted");
}

#[test]
fn a_conflict_shows_both_versions_and_keeps_the_users_until_it_is_settled() {
    let signed = clash(
        |signed| {
            signed.edit(TUESDAY, THIS, |draft| {
                draft.title = "Mine".to_string();
                draft.time = timed("2027-01-05T10:00", "2027-01-05T11:00");
                draft.location = Some("Room 6".to_string());
            });
        },
        json!({ "summary": "Theirs", "end": {
            "dateTime": "2027-01-05T12:00:00-05:00", "timeZone": "America/New_York" } }),
    );
    let problem = &signed.problems()[0];
    assert_eq!(conflicting(problem), [Field::Title, Field::Time]);
    let fields = &problem.conflict.as_ref().unwrap().fields;
    assert_eq!(
        (&*fields[0].mine.text, &*fields[0].theirs.text),
        ("Mine", "Theirs")
    );
    assert_eq!(
        fields[1].mine.time,
        Some(timed("2027-01-05T10:00", "2027-01-05T11:00"))
    );
    assert_eq!(
        fields[1].theirs.time,
        Some(timed(TUESDAY, "2027-01-05T12:00"))
    );
    let shown = signed.find("2027-01-05T10:00");
    assert_eq!(
        (&shown.title, &shown.event_id),
        (&"Mine".to_string(), problem.event.as_ref().unwrap())
    );

    let choice = BTreeMap::from([(Field::Title, true)]);
    let refused = signed.engine.resolve_conflict(problem.id, &choice);
    assert!(refused.is_err(), "every field needs a choice");
    // It waits through syncs and restarts.
    let signed = signed.restart();
    signed.sync();
    let id = signed.problems()[0].id;
    let choice = BTreeMap::from([(Field::Title, true), (Field::Time, false)]);
    signed.engine.resolve_conflict(id, &choice).unwrap();
    signed.sync();
    let after = signed.fake.event(ME, "both");
    assert_eq!(
        (&after["summary"], &after["location"]),
        (&json!("Mine"), &json!("Room 6"))
    );
    assert_eq!(after["end"]["dateTime"], "2027-01-05T12:00:00-05:00");
    assert_eq!(signed.find(TUESDAY).title, "Mine");
}

#[test]
fn a_change_that_arrives_with_a_sync_is_compared_with_edits_that_wait() {
    let signed = signed_in();
    signed.fake.put(ME, base());
    signed.sync();
    // The edit stays here because Google has trouble, and the sync goes on.
    let trouble = super::fake::Trouble::Refuse(503, "backendError");
    signed.fake.trouble("PATCH", "both", trouble);
    signed.edit(TUESDAY, THIS, |draft| draft.title = "Mine".to_string());
    super::outbox::until(|| {
        signed
            .fake
            .take_seen()
            .iter()
            .any(|one| one.method == "PATCH")
    });
    signed.fake.edit(
        ME,
        "both",
        json!({ "summary": "Theirs", "location": "Roof" }),
    );
    wait(signed.engine.refresh_calendar(&signed.id(ME))).unwrap();
    assert_eq!(conflicting(&signed.problems()[0]), [Field::Title]);
    let shown = signed.event_at(TUESDAY);
    assert_eq!(
        (shown.title.as_str(), shown.location.as_deref()),
        ("Mine", Some("Roof"))
    );
}

#[test]
fn an_event_deleted_elsewhere_can_be_restored_with_the_users_changes_or_let_go() {
    for restore in [true, false] {
        let signed = signed_in();
        signed.fake.put(ME, base());
        signed.sync();
        signed.fake.set_offline(true);
        signed.edit(TUESDAY, THIS, |draft| draft.title = "Mine".to_string());
        signed.fake.remove(ME, "both");
        signed.fake.set_offline(false);
        signed.sync();
        assert_eq!(
            signed.find(TUESDAY).title,
            "Mine",
            "it isn't lost meanwhile"
        );
        let problem = &signed.problems()[0];
        assert!(problem.conflict.as_ref().unwrap().deleted);
        signed
            .engine
            .resolve_deleted_event(problem.id, restore)
            .unwrap();
        signed.sync();
        let titles: Vec<Value> = signed
            .fake
            .events(ME)
            .iter()
            .map(|one| one["summary"].clone())
            .collect();
        let expected: &[&str] = if restore { &["Mine"] } else { &[] };
        assert_eq!(titles, expected);
        assert_eq!(signed.january().len(), expected.len());
        assert!(signed.problems().is_empty());
    }
}

#[test]
fn an_occurrence_and_its_series_changed_apart_do_not_clash() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed
        .fake
        .put(ME, exception("standup", "2027-01-11", json!({})));
    signed.sync();
    signed.fake.set_offline(true);
    signed.edit("2027-01-11T09:00", THIS, |draft| {
        draft.location = Some("Roof".to_string())
    });
    signed
        .fake
        .edit(ME, "standup", json!({ "summary": "Renamed" }));
    signed.fake.set_offline(false);
    signed.sync();
    assert!(signed.problems().is_empty());
    let own = signed.event_at("2027-01-11T09:00");
    assert_eq!(
        (own.title.as_str(), own.location.as_deref()),
        ("Changed", Some("Roof"))
    );
    assert_eq!(signed.find("2027-01-18T09:00").title, "Renamed");
}

#[test]
fn deleting_an_event_that_someone_else_deleted_or_changed_just_works() {
    for removed in [true, false] {
        let signed = signed_in();
        signed.fake.put(ME, base());
        signed.sync();
        signed.fake.set_offline(true);
        signed.delete(TUESDAY, THIS);
        if removed {
            signed.fake.remove(ME, "both");
        } else {
            signed.fake.edit(ME, "both", json!({ "summary": "Theirs" }));
        }
        signed.fake.set_offline(false);
        signed.sync();
        assert!(signed.fake.events(ME).is_empty() && signed.january().is_empty());
        assert!(signed.problems().is_empty() && signed.unsent() == 0);
    }
}

#[test]
fn two_replies_that_differ_are_a_conflict_about_the_reply() {
    let signed = clash(
        |signed| {
            let shown = signed.find(TUESDAY);
            let (id, key) = (&shown.event_id, &shown.key);
            let saved =
                signed
                    .engine
                    .reply_to_invitation(id, key, THIS, RsvpStatus::Declined, None);
            saved.unwrap();
        },
        json!({ "attendees": [
            { "email": ME, "self": true, "organizer": true, "responseStatus": "tentative" },
            { "email": "ann@example.com", "responseStatus": "accepted" },
        ] }),
    );
    let problem = &signed.problems()[0];
    assert_eq!(conflicting(problem), [Field::Reply]);
    let choice = BTreeMap::from([(Field::Reply, true)]);
    signed.engine.resolve_conflict(problem.id, &choice).unwrap();
    signed.send();
    let attendees = signed.fake.event(ME, "both")["attendees"].clone();
    assert_eq!(attendees[0]["responseStatus"], "declined");
    assert_eq!(attendees[1]["responseStatus"], "accepted");
}

#[test]
fn a_conflict_holds_back_later_edits_of_its_event_but_no_others() {
    let signed = clash(
        |signed| signed.edit(TUESDAY, THIS, |draft| draft.title = "Mine".to_string()),
        json!({ "summary": "Theirs" }),
    );
    signed
        .fake
        .put(ME, event("other", "Other", "2027-01-06T09:00"));
    signed.sync();
    signed.fake.take_seen();
    signed.edit(TUESDAY, THIS, |draft| {
        draft.location = Some("Roof".to_string())
    });
    signed.edit("2027-01-06T09:00", THIS, |draft| {
        draft.location = Some("Cellar".to_string())
    });
    signed.send();
    assert_eq!(
        lines(&signed.writes()),
        [format!("PATCH /calendars/{ME}/events/other")]
    );
    let id = signed.problems()[0].id;
    let choice = BTreeMap::from([(Field::Title, false)]);
    signed.engine.resolve_conflict(id, &choice).unwrap();
    signed.send();
    let after = signed.fake.event(ME, "both");
    assert_eq!(
        (&after["summary"], &after["location"]),
        (&json!("Theirs"), &json!("Roof"))
    );
}
