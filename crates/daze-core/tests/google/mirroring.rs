//! Integration tests for Google Calendar mirroring (single- and multi-device).

use daze_core::engine::{MirroringDraft, MirroringStatus, MirroringWait, ProblemItem};
use daze_core::mirroring::mark_in;
use daze_core::model::*;
use daze_core::recur::EditScope;
use serde_json::{Value, json};

use super::engine_support::{Bench, all_day, timed, wait};
use super::fake::{Fake, Trouble};
use super::{
    Folder, ME, SUB, Signed, event, exception, later, lines, open, sign_in, signed_in, weekly, with,
};

const TUESDAY: &str = "2027-01-05T09:00";
const WORK: &str = "work@group.calendar.google.com";
const THIS: EditScope = EditScope::ThisEvent;
const ALL: EditScope = EditScope::AllEvents;

/// Sets up Google "Work" as source and the primary calendar as destination.
fn mirroring() -> Signed {
    let signed = signed_in();
    signed
        .fake
        .add_calendar(SUB, WORK, "Work", "owner", json!({}));
    signed.sync();
    signed.engine.set_shows_mirrored_copies(true).unwrap();
    add_rule(&signed, &signed.id(WORK), &signed.id(ME));
    signed.fake.take_seen();
    signed
}

fn add_rule(bench: &Bench, source: &CalendarId, destination: &CalendarId) -> MirroringRuleId {
    let rule = MirroringDraft {
        id: None,
        name: None,
        enabled: true,
        source: source.clone(),
        destination: destination.clone(),
        options: MirroringOptions::default(),
        synced: true,
    };
    bench.engine.save_mirroring_rule(&rule).unwrap()
}

fn mirror(bench: &Bench) {
    wait(bench.engine.run_mirroring()).unwrap();
}

fn status(bench: &Bench) -> MirroringStatus {
    bench.engine.mirroring_rules().unwrap().remove(0).status
}

/// Returns active mirrored copies stored on the fake Google server.
fn copies(fake: &Fake, calendar: &str) -> Vec<Value> {
    let mut events = fake.events(calendar);
    events.retain(|event| {
        event["status"] != "cancelled"
            && event["extendedProperties"]["private"]["dazeMirror"].is_string()
    });
    events
}

fn only_copy(fake: &Fake) -> Value {
    let mut copies = copies(fake, ME);
    assert_eq!(copies.len(), 1, "{copies:?}");
    copies.remove(0)
}

fn id_of(resource: &Value) -> String {
    resource["id"].as_str().unwrap().to_string()
}

/// Runs mirroring and sync in a loop until no more writes are sent.
fn settle(signed: &Signed) {
    for _ in 0..6 {
        mirror(signed);
        signed.sync();
        mirror(signed);
        if signed.writes().is_empty() {
            return;
        }
    }
    panic!("mirroring did not converge");
}

#[test]
fn a_copy_on_google_is_blank_silent_and_marked() {
    let signed = mirroring();
    let secret = with(
        event("source1", "Dentist", TUESDAY),
        json!({
            "description": "Tooth 14",
            "location": "5 Main Street",
            "colorId": "11",
            "attendees": [
                { "email": ME, "self": true, "responseStatus": "accepted" },
                { "email": "ann@example.com", "responseStatus": "accepted" },
            ],
            "hangoutLink": "https://meet.google.com/abc",
            "conferenceData": { "conferenceId": "abc", "entryPoints": [
                { "entryPointType": "video", "uri": "https://meet.google.com/abc" }] },
        }),
    );
    signed.fake.put(WORK, secret);
    signed.sync();
    signed.fake.take_seen();
    mirror(&signed);

    let insert = signed.write();
    assert_eq!(insert.method, "POST");
    assert_ne!(insert.query["sendUpdates"], "all");
    let copy = only_copy(&signed.fake);
    assert_eq!(copy["summary"], "Busy");
    assert_eq!(
        copy["reminders"],
        json!({ "useDefault": false, "overrides": [] })
    );
    assert_eq!(copy["start"]["timeZone"], "America/New_York");
    for name in [
        "description",
        "location",
        "colorId",
        "attendees",
        "conferenceData",
    ] {
        assert_eq!(copy[name], Value::Null, "{name}");
    }
    let text = copy.to_string();
    for word in ["Dentist", "source1", "Tooth", "Main", "ann@", "Work"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
    settle(&signed);
    assert_eq!(only_copy(&signed.fake), copy);
}

#[test]
fn copies_on_google_follow_their_events() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    let id = id_of(&only_copy(&signed.fake));

    signed
        .fake
        .put(WORK, event("source1", "Dentist", "2027-01-06T11:00"));
    signed.sync();
    signed.fake.take_seen();
    mirror(&signed);
    let patch = signed.write();
    assert_eq!(patch.method, "PATCH");
    let mut names: Vec<&String> = patch.body.as_object().unwrap().keys().collect();
    names.sort();
    assert_eq!(names, ["end", "start"]);
    assert_eq!(id_of(&only_copy(&signed.fake)), id);
    settle(&signed);

    signed.fake.remove(WORK, "source1");
    settle(&signed);
    assert!(copies(&signed.fake, ME).is_empty());
}

#[test]
fn a_series_and_its_exceptions_are_copied_without_any_exceptions() {
    let signed = mirroring();
    signed.fake.put(WORK, weekly("standup", "Standup"));
    settle(&signed);
    assert_eq!(copies(&signed.fake, ME).len(), 1);

    signed.fake.put(
        WORK,
        exception("standup", "2027-01-11", json!({ "status": "cancelled" })),
    );
    let moved = json!({
        "start": { "dateTime": "2027-01-19T15:00:00-05:00", "timeZone": "America/New_York" },
        "end": { "dateTime": "2027-01-19T16:00:00-05:00", "timeZone": "America/New_York" },
    });
    signed
        .fake
        .put(WORK, exception("standup", "2027-01-18", moved));
    settle(&signed);
    let mine: Vec<String> = signed
        .show("2027-01-01", "2027-02-01")
        .iter()
        .filter(|one| one.calendar_id == signed.id(ME))
        .map(|one| super::engine_support::local(one.start, "America/New_York"))
        .collect();
    assert_eq!(
        mine,
        ["2027-01-04T09:00", "2027-01-19T15:00", "2027-01-25T09:00"]
    );
    let all = copies(&signed.fake, ME);
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|one| one["recurringEventId"].is_null()));

    // Restoring the exception merges it back into the series copy.
    signed
        .fake
        .put(WORK, exception("standup", "2027-01-18", json!({})));
    settle(&signed);
    assert_eq!(copies(&signed.fake, ME).len(), 1);
}

#[test]
fn a_time_without_a_zone_gets_one_and_keeps_it() {
    let signed = signed_in();
    signed.engine.set_shows_mirrored_copies(true).unwrap();
    let mut draft = signed.draft("Lunch", timed(TUESDAY, "2027-01-05T10:00"));
    let EventTime::Timed {
        start_zone,
        end_zone,
        ..
    } = &mut draft.time
    else {
        unreachable!()
    };
    (*start_zone, *end_zone) = (Zone::Floating, Zone::Floating);
    draft.repeat = super::engine_support::weekly();
    signed.engine.save_event(&draft, ALL).unwrap();
    signed.add("Holiday", all_day("2027-01-08", "2027-01-09"));
    add_rule(&signed, &signed.personal(), &signed.id(ME));
    settle(&signed);
    let repeating = |all: Vec<Value>| all.into_iter().find(|one| one["recurrence"].is_array());
    let copy = repeating(copies(&signed.fake, ME)).unwrap();
    assert_eq!(copy["start"]["timeZone"], "America/New_York");

    signed.engine.set_device_zone("Europe/Paris").unwrap();
    settle(&signed);
    assert_eq!(repeating(copies(&signed.fake, ME)).unwrap(), copy);
}

#[test]
fn a_copy_deleted_on_google_comes_back_under_another_id() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    let first = id_of(&only_copy(&signed.fake));
    signed.fake.remove(ME, &first);
    settle(&signed);
    // Wait through the patience window in case another device deleted it.
    assert!(copies(&signed.fake, ME).is_empty());
    later(&signed, 11);
    settle(&signed);
    let second = id_of(&only_copy(&signed.fake));
    assert_ne!(first, second);
    assert_eq!(mark_in(&first), mark_in(&second));
}

#[test]
fn an_id_that_was_used_and_deleted_before_is_skipped() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    let first = id_of(&only_copy(&signed.fake));
    signed.fake.remove(ME, &first);

    // A fresh device discovers the spent ID from Google's conflict response.
    let folder = Folder::new();
    let phone = second_device(&signed, &folder);
    wait(phone.engine.run_mirroring()).unwrap();
    assert!(copies(&signed.fake, ME).is_empty());
    wait(phone.engine.run_mirroring()).unwrap();
    let second = id_of(&only_copy(&signed.fake));
    assert_ne!(first, second);
    assert!(phone.engine.sync_problems().unwrap().is_empty());
}

/// Creates a second device sharing the same account and mirroring rule.
fn second_device(signed: &Signed, folder: &Folder) -> Bench {
    let rule = signed.engine.mirroring_rules().unwrap().remove(0).rule;
    device_with(signed, folder, rule)
}

/// Creates a second device on the same Google account with an independent mirroring rule for the
/// same calendars.
fn separate_device(signed: &Signed, folder: &Folder, id: &str) -> Bench {
    let mut rule = signed.engine.mirroring_rules().unwrap().remove(0).rule;
    rule.id = id.into();
    device_with(signed, folder, rule)
}

fn device_with(signed: &Signed, folder: &Folder, rule: MirroringRule) -> Bench {
    let store = daze_core::store::Store::open(folder.database()).unwrap();
    store.upsert_mirroring_rule(&rule).unwrap();
    drop(store);
    let bench = open(&folder.database(), Default::default(), &signed.fake);
    *bench.now.lock().unwrap() = *signed.now.lock().unwrap();
    sign_in(&bench, &signed.fake, SUB);
    sync(&bench);
    bench
}

fn sync(bench: &Bench) {
    for account in bench.engine.accounts().unwrap() {
        wait(bench.engine.refresh_account(&account.id)).unwrap();
    }
    for calendar in bench.engine.calendars().unwrap() {
        if calendar.source == SourceKind::Google {
            wait(bench.engine.refresh_calendar(&calendar.id)).unwrap();
        }
    }
}

#[test]
fn two_devices_make_one_copy() {
    let signed = mirroring();
    let folder = Folder::new();
    let phone = second_device(&signed, &folder);
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    signed.fake.put(WORK, weekly("standup", "Standup"));
    signed.sync();
    sync(&phone);
    // Both devices mirror before seeing each other's writes.
    mirror(&signed);
    mirror(&phone);
    assert_eq!(copies(&signed.fake, ME).len(), 2);
    for _ in 0..3 {
        signed.sync();
        sync(&phone);
        mirror(&signed);
        mirror(&phone);
    }
    signed.fake.take_seen();
    later(&signed, 61);
    later(&phone, 61);
    signed.sync();
    sync(&phone);
    mirror(&signed);
    mirror(&phone);
    assert_eq!(lines(&signed.writes()), [""; 0]);
    assert_eq!(copies(&signed.fake, ME).len(), 2);
}

/// Alternates sync and mirroring passes across both devices past the backoff window.
fn take_turns(signed: &Signed, phone: &Bench) {
    for _ in 0..8 {
        signed.sync();
        mirror(signed);
        sync(phone);
        mirror(phone);
        later(signed, 11);
        later(phone, 11);
    }
}

fn starts(fake: &Fake) -> Vec<String> {
    let copies = copies(fake, ME);
    let start = |copy: &Value| copy["start"]["dateTime"].as_str().unwrap().to_string();
    copies.iter().map(start).collect()
}

#[test]
fn a_rule_leaves_events_alone_that_another_devices_rule_has_copied() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    signed.fake.put(WORK, weekly("standup", "Standup"));
    settle(&signed);
    let folder = Folder::new();
    let phone = separate_device(&signed, &folder, "phone");
    signed.fake.take_seen();
    take_turns(&signed, &phone);
    assert_eq!(lines(&signed.writes()), [""; 0]);
    assert_eq!(copies(&signed.fake, ME).len(), 2);

    // The phone treats twins like its own copies: hidden when the source is visible, read-only when shown.
    let shown = |phone: &Bench| {
        let mut shown = phone.show("2027-01-05", "2027-01-06");
        shown.retain(|one| one.title == "Busy");
        shown
    };
    assert!(shown(&phone).is_empty());
    phone.engine.set_shows_mirrored_copies(true).unwrap();
    let copies = shown(&phone);
    assert!(!copies.is_empty() && copies.iter().all(|one| !one.can_edit));
}

#[test]
fn separate_rules_that_copy_an_event_at_once_end_up_with_one_copy() {
    for id in ["phone", "another", "third"] {
        let signed = mirroring();
        let folder = Folder::new();
        let phone = separate_device(&signed, &folder, id);
        signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
        signed.fake.put(WORK, weekly("standup", "Standup"));
        signed.sync();
        sync(&phone);
        mirror(&signed);
        mirror(&phone);
        assert_eq!(copies(&signed.fake, ME).len(), 4);
        take_turns(&signed, &phone);
        assert_eq!(copies(&signed.fake, ME).len(), 2);
        signed.fake.take_seen();
        take_turns(&signed, &phone);
        assert_eq!(lines(&signed.writes()), [""; 0]);
    }
}

#[test]
fn a_rule_takes_over_when_the_other_devices_rule_stops() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    let folder = Folder::new();
    let phone = separate_device(&signed, &folder, "phone");
    take_turns(&signed, &phone);

    // A disabled rule stops updating its copy, so the phone replaces the stale twin after backoff.
    let id = signed.engine.mirroring_rules().unwrap().remove(0).rule.id;
    signed
        .engine
        .set_mirroring_rule_enabled(&id, false)
        .unwrap();
    signed
        .fake
        .put(WORK, event("source1", "Dentist", "2027-01-06T11:00"));
    sync(&phone);
    mirror(&phone);
    assert_eq!(starts(&signed.fake), ["2027-01-05T09:00:00"]);
    take_turns(&signed, &phone);
    assert_eq!(starts(&signed.fake), ["2027-01-06T11:00:00"]);

    // Once re-enabled, the first rule defers to the phone's twin until that rule is deleted.
    signed.engine.set_mirroring_rule_enabled(&id, true).unwrap();
    signed.fake.take_seen();
    take_turns(&signed, &phone);
    assert_eq!(lines(&signed.writes()), [""; 0]);
    phone
        .engine
        .delete_mirroring_rule(&"phone".into(), false)
        .unwrap();
    take_turns(&signed, &phone);
    assert_eq!(starts(&signed.fake), ["2027-01-06T11:00:00"]);
}

#[test]
fn people_who_mirror_to_a_shared_calendar_keep_their_own_copies() {
    const TEAM: &str = "team@group.calendar.google.com";
    let signed = signed_in();
    let fake = &signed.fake;
    fake.add_user("2", "other@example.com");
    for sub in [SUB, "2"] {
        fake.add_calendar(sub, WORK, "Work", "owner", json!({}));
        fake.add_calendar(sub, TEAM, "Team", "owner", json!({}));
    }
    signed.sync();
    let rule = add_rule(&signed, &signed.id(WORK), &signed.id(TEAM));

    let folder = Folder::new();
    let colleague = open(&folder.database(), Default::default(), fake);
    *colleague.now.lock().unwrap() = *signed.now.lock().unwrap();
    let account = sign_in(&colleague, fake, "2");
    sync(&colleague);
    let theirs = |remote| CalendarId::for_provider(&account, remote);
    add_rule(&colleague, &theirs(WORK), &theirs(TEAM));

    fake.put(WORK, event("source1", "Dentist", TUESDAY));
    take_turns(&signed, &colleague);
    let starts = || {
        let mut starts: Vec<_> = copies(fake, TEAM)
            .iter()
            .map(|copy| copy["start"]["dateTime"].as_str().unwrap().to_string())
            .collect();
        starts.sort();
        starts
    };
    assert_eq!(starts(), ["2027-01-05T09:00:00"; 2]);

    // A stale copy created by another user must not be replaced by this user's rule.
    signed
        .engine
        .set_mirroring_rule_enabled(&rule, false)
        .unwrap();
    fake.put(WORK, event("source1", "Dentist", "2027-01-06T11:00"));
    take_turns(&signed, &colleague);
    assert_eq!(starts(), ["2027-01-05T09:00:00", "2027-01-06T11:00:00"]);
}

#[test]
fn a_device_that_is_behind_does_not_undo_the_work_of_another() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    let folder = Folder::new();
    let phone = second_device(&signed, &folder);
    mirror(&phone);

    signed
        .fake
        .put(WORK, event("source1", "Dentist", "2027-01-06T11:00"));
    signed
        .fake
        .put(WORK, event("source2", "Lunch", "2027-01-07T12:00"));
    settle(&signed);
    signed.fake.take_seen();
    // Phone synced the destination before syncing the source.
    let destination = CalendarId::for_provider(&phone.engine.accounts().unwrap()[0].id, ME);
    wait(phone.engine.refresh_calendar(&destination)).unwrap();
    mirror(&phone);
    assert_eq!(lines(&signed.writes()), [""; 0]);
    sync(&phone);
    mirror(&phone);
    later(&phone, 30);
    sync(&phone);
    mirror(&phone);
    assert_eq!(lines(&signed.writes()), [""; 0]);
}

#[test]
fn an_event_that_both_devices_make_at_once_ends_up_with_the_newer_content() {
    let signed = mirroring();
    let folder = Folder::new();
    let phone = second_device(&signed, &folder);
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    signed.sync();
    signed
        .fake
        .put(WORK, event("source1", "Dentist", "2027-01-06T11:00"));
    sync(&phone);
    // Desktop has stale source data and writes first.
    mirror(&signed);
    mirror(&phone);
    mirror(&phone);
    let copy = only_copy(&signed.fake);
    assert_eq!(copy["start"]["dateTime"], "2027-01-06T11:00:00");
}

#[test]
fn a_change_made_to_a_copy_on_google_is_undone() {
    let signed = mirroring();
    signed.fake.put(WORK, weekly("standup", "Standup"));
    settle(&signed);
    let id = id_of(&only_copy(&signed.fake));
    signed.fake.edit(
        ME,
        &id,
        json!({ "summary": "Mine now", "location": "Here" }),
    );
    settle(&signed);
    later(&signed, 11);
    settle(&signed);
    let copy = only_copy(&signed.fake);
    assert_eq!((id_of(&copy), &copy["summary"]), (id, &json!("Busy")));
    assert_eq!(copy["location"], Value::Null);

    // Modifying a single occurrence triggers series recreation.
    let id = id_of(&copy);
    let start = json!({ "start": { "dateTime": "2027-01-12T15:00:00-05:00" },
                        "end": { "dateTime": "2027-01-12T16:00:00-05:00" } });
    signed.fake.put(ME, exception(&id, "2027-01-11", start));
    settle(&signed);
    later(&signed, 21);
    settle(&signed);
    let copy = only_copy(&signed.fake);
    assert_ne!(id_of(&copy), id);
    assert!(signed.problems().is_empty());
}

#[test]
fn a_refused_copy_is_the_rules_problem_and_is_not_sent_again() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    signed
        .fake
        .put(WORK, event("source2", "Lunch", "2027-01-07T12:00"));
    signed.sync();
    signed
        .fake
        .trouble("POST", "/events", Trouble::Refuse(400, "invalid"));
    mirror(&signed);
    mirror(&signed);
    assert_eq!(copies(&signed.fake, ME).len(), 1);
    let now = status(&signed);
    assert_eq!(now.refused, 1);
    assert!(now.problem.is_some());
    let none: [ProblemItem; 0] = [];
    assert_eq!(signed.problems(), none);
    signed.fake.take_seen();
    for _ in 0..3 {
        later(&signed, 30);
        signed.sync();
        mirror(&signed);
    }
    assert_eq!(lines(&signed.writes()), [""; 0]);

    // Updating the source event clears the refusal and retries.
    signed
        .fake
        .put(WORK, event("source1", "Dentist", "2027-01-05T10:00"));
    settle(&signed);
    assert_eq!(copies(&signed.fake, ME).len(), 2);
    assert_eq!(status(&signed).problem, None);
}

#[test]
fn a_refused_change_leaves_what_google_has() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    signed
        .fake
        .put(WORK, event("source1", "Dentist", "2027-01-05T10:00"));
    signed.sync();
    signed
        .fake
        .trouble("PATCH", "/events", Trouble::Refuse(400, "invalid"));
    mirror(&signed);
    mirror(&signed);
    let shown = signed.show("2027-01-05", "2027-01-06");
    let copy = shown.iter().find(|one| one.calendar_id == signed.id(ME));
    assert_eq!(
        copy.unwrap().start,
        super::engine_support::at("2027-01-05T14:00:00Z")
    );
    assert_eq!(status(&signed).refused, 1);
    assert!(signed.problems().is_empty());

    // Re-saving the rule clears rejections and retries.
    let rule = signed.engine.mirroring_rules().unwrap().remove(0).rule;
    let same = MirroringDraft {
        id: Some(rule.id),
        name: Some("Work hours".into()),
        enabled: true,
        source: signed.id(WORK),
        destination: signed.id(ME),
        options: rule.options,
        synced: true,
    };
    signed.engine.save_mirroring_rule(&same).unwrap();
    settle(&signed);
    let copy = only_copy(&signed.fake);
    assert_eq!(copy["start"]["dateTime"], "2027-01-05T10:00:00");
}

#[test]
fn two_google_calendars_that_mirror_each_other_come_to_rest() {
    let signed = mirroring();
    add_rule(&signed, &signed.id(ME), &signed.id(WORK));
    signed.fake.put(WORK, weekly("standup", "Standup"));
    signed
        .fake
        .put(ME, event("party", "Party", "2027-01-09T20:00"));
    settle(&signed);
    later(&signed, 61);
    settle(&signed);
    assert_eq!(copies(&signed.fake, ME).len(), 1);
    assert_eq!(copies(&signed.fake, WORK).len(), 1);
}

#[test]
fn a_rule_waits_for_an_account_that_was_signed_out() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    signed.fake.revoke_all();
    signed.fake.expire_access_tokens();
    let _ = wait(signed.engine.refresh_account(&signed.account));
    let _ = wait(signed.engine.refresh_calendar(&signed.id(WORK)));
    mirror(&signed);
    let calendar = "Work".to_string();
    assert_eq!(
        status(&signed).waiting,
        Some(MirroringWait::SignIn { calendar })
    );
    assert_eq!(copies(&signed.fake, ME).len(), 1);
}

#[test]
fn a_rule_does_not_act_on_what_it_read_long_ago() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    signed.sync();
    later(&signed, 90);
    signed.fake.take_seen();
    mirror(&signed);
    let calendar = "Work".to_string();
    assert_eq!(
        status(&signed).waiting,
        Some(MirroringWait::Stale { calendar })
    );
    assert!(signed.writes().is_empty());
    settle(&signed);
    assert_eq!(copies(&signed.fake, ME).len(), 1);
}

#[test]
fn deleting_a_rule_offline_deletes_its_copies_later() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    signed.fake.put(WORK, weekly("standup", "Standup"));
    signed
        .fake
        .put(ME, event("party", "Party", "2027-01-09T20:00"));
    settle(&signed);
    signed.fake.set_offline(true);
    let rule = signed.engine.mirroring_rules().unwrap().remove(0).rule.id;
    signed.engine.delete_mirroring_rule(&rule, false).unwrap();
    let signed = signed.restart();
    signed.fake.set_offline(false);
    later(&signed, 5);
    signed.sync();
    assert!(copies(&signed.fake, ME).is_empty());
    assert_eq!(signed.fake.event(ME, "party")["summary"], "Party");
}

#[test]
fn copies_kept_from_a_deleted_rule_are_ordinary_events_on_every_device() {
    let signed = mirroring();
    signed.fake.put(WORK, weekly("standup", "Standup"));
    settle(&signed);
    let folder = Folder::new();
    let phone = second_device(&signed, &folder);
    let id = id_of(&only_copy(&signed.fake));
    let rule = signed.engine.mirroring_rules().unwrap().remove(0).rule.id;
    signed.engine.delete_mirroring_rule(&rule, true).unwrap();
    signed.sync();
    assert!(copies(&signed.fake, ME).is_empty());
    let kept = signed.fake.event(ME, &id);
    assert_eq!(
        (&kept["summary"], &kept["status"]),
        (&json!("Busy"), &json!("confirmed"))
    );

    phone.engine.delete_mirroring_rule(&rule, true).unwrap();
    sync(&phone);
    let shown = phone.show("2027-01-11", "2027-01-12");
    let account = phone.engine.accounts().unwrap()[0].id.clone();
    let mine = CalendarId::for_provider(&account, ME);
    let kept = shown.iter().find(|one| one.calendar_id == mine).unwrap();
    assert!(kept.can_edit);
    signed.fake.take_seen();
    settle(&signed);
}

#[test]
fn a_kept_series_keeps_the_occurrence_that_was_changed_in_it() {
    let signed = mirroring();
    signed.fake.put(WORK, weekly("standup", "Standup"));
    settle(&signed);
    let id = id_of(&only_copy(&signed.fake));
    let mut changed = only_copy(&signed.fake);
    let of = exception(&id, "2027-01-11", json!({ "summary": "Moved room" }));
    for (name, value) in of.as_object().unwrap() {
        changed[name] = value.clone();
    }
    changed.as_object_mut().unwrap().remove("recurrence");
    signed.fake.put(ME, changed);
    signed.sync();
    let rule = signed.engine.mirroring_rules().unwrap().remove(0).rule.id;
    signed.engine.delete_mirroring_rule(&rule, true).unwrap();
    signed.sync();
    settle(&signed);
    let titles = |day: &str, next: &str| -> Vec<(String, bool)> {
        let mut shown = signed.show(day, next);
        shown.retain(|one| one.calendar_id == signed.id(ME));
        shown
            .into_iter()
            .map(|one| (one.title, one.can_edit))
            .collect()
    };
    assert_eq!(signed.fake.event(ME, &id)["status"], "confirmed");
    assert_eq!(titles("2027-01-04", "2027-01-05"), [("Busy".into(), true)]);
    assert_eq!(
        titles("2027-01-11", "2027-01-12"),
        [("Moved room".into(), true)]
    );
}

#[test]
fn an_event_under_a_forged_mark_is_neither_hidden_nor_touched() {
    let signed = mirroring();
    signed.engine.set_shows_mirrored_copies(false).unwrap();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    // Forged event reusing a copy marker under a different ID.
    let mut forged = only_copy(&signed.fake);
    let id = format!("{}1", id_of(&forged));
    forged["id"] = json!(id);
    forged["summary"] = json!("Fire drill");
    signed.fake.put(ME, forged);
    // External invitation reusing the next copy UID generation.
    let rule = signed.engine.mirroring_rules().unwrap().remove(0).rule.id;
    let mark = mark_in(&id).unwrap();
    let next = daze_core::mirroring::uid(&rule, &mark, 1);
    let mut invitation = event(&next, "Hearing", TUESDAY);
    invitation["organizer"] = json!({ "email": "clerk@example.com" });
    invitation["attendees"] = json!([
        { "email": "clerk@example.com", "organizer": true, "responseStatus": "accepted" },
        { "email": ME, "self": true, "responseStatus": "needsAction" },
    ]);
    signed.fake.put(ME, invitation);
    settle(&signed);
    later(&signed, 61);
    settle(&signed);
    let mut shown = signed.show("2027-01-05", "2027-01-06");
    shown.retain(|one| one.calendar_id == signed.id(ME));
    let mut titles: Vec<&str> = shown.iter().map(|one| one.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(titles, ["Fire drill", "Hearing"]);
    assert!(shown.iter().all(|one| one.can_edit));
    assert_eq!(signed.fake.event(ME, &id)["summary"], "Fire drill");
    assert_eq!(signed.fake.event(ME, &next)["summary"], "Hearing");
}

#[test]
fn copies_that_turn_up_after_the_rule_was_deleted_go_too() {
    let signed = mirroring();
    let folder = Folder::new();
    let phone = second_device(&signed, &folder);
    let rule = signed.engine.mirroring_rules().unwrap().remove(0).rule.id;
    signed.engine.delete_mirroring_rule(&rule, false).unwrap();
    // Phone has not received the rule deletion yet.
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    sync(&phone);
    mirror(&phone);
    assert_eq!(copies(&signed.fake, ME).len(), 1);
    signed.sync();
    mirror(&signed);
    assert!(copies(&signed.fake, ME).is_empty());
}

#[test]
fn an_event_duplicated_from_a_copy_is_the_users_own() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    let mut own = only_copy(&signed.fake);
    own["id"] = json!("duplicate1");
    own["iCalUID"] = json!("duplicate1@google.com");
    own["summary"] = json!("My own");
    signed.fake.put(ME, own);
    settle(&signed);
    later(&signed, 61);
    settle(&signed);
    assert_eq!(signed.fake.event(ME, "duplicate1")["summary"], "My own");
    let shown = signed.show("2027-01-05", "2027-01-06");
    assert!(
        shown
            .iter()
            .any(|one| one.title == "My own" && one.can_edit)
    );
}

#[test]
fn birthdays_and_working_locations_are_not_copied() {
    let signed = mirroring();
    for (id, kind) in [("birthday1", "birthday"), ("office1", "workingLocation")] {
        let odd = with(
            event(id, "Odd", TUESDAY),
            json!({ "eventType": kind, "transparency": "opaque" }),
        );
        signed.fake.put(WORK, odd);
    }
    let focus = with(
        event("focus1", "Focus", TUESDAY),
        json!({ "eventType": "focusTime" }),
    );
    signed.fake.put(WORK, focus);
    settle(&signed);
    let copy = only_copy(&signed.fake);
    assert!(copy["eventType"].is_null() || copy["eventType"] == "default");
}

#[test]
fn answers_to_invitations_decide_what_is_copied() {
    let signed = mirroring();
    let invited = |id: &str, answer: &str| {
        let guests = json!({ "attendees": [
            { "email": ME, "self": true, "responseStatus": answer },
            { "email": "ann@example.com", "organizer": true, "responseStatus": "accepted" },
        ] });
        signed.fake.put(WORK, with(event(id, id, TUESDAY), guests));
    };
    invited("declined1", "declined");
    invited("pending1", "needsAction");
    invited("accepted1", "accepted");
    settle(&signed);
    assert_eq!(copies(&signed.fake, ME).len(), 2);
    let rule = signed.engine.mirroring_rules().unwrap().remove(0).rule;
    let draft = MirroringDraft {
        id: Some(rule.id),
        name: None,
        enabled: true,
        source: signed.id(WORK),
        destination: signed.id(ME),
        options: MirroringOptions {
            unanswered: false,
            ..rule.options
        },
        synced: true,
    };
    signed.engine.save_mirroring_rule(&draft).unwrap();
    settle(&signed);
    assert_eq!(copies(&signed.fake, ME).len(), 1);
}

#[test]
fn an_unused_source_edit_is_not_a_reason_to_write() {
    let signed = mirroring();
    signed.fake.put(WORK, event("source1", "Dentist", TUESDAY));
    settle(&signed);
    signed.edit_in(WORK, TUESDAY, |draft| draft.title = "Orthodontist".into());
    signed.sync();
    signed.fake.take_seen();
    mirror(&signed);
    assert_eq!(lines(&signed.writes()), [""; 0]);
}

impl Signed {
    fn edit_in(
        &self,
        remote: &str,
        start: &str,
        change: impl FnOnce(&mut daze_core::engine::EventDraft),
    ) {
        let calendar = self.id(remote);
        let shown = self.show("2027-01-01", "2027-02-01");
        let shown = shown.iter().find(|one| {
            one.calendar_id == calendar
                && super::engine_support::local(one.start, "America/New_York") == start
        });
        let shown = shown.unwrap();
        let draft = self.engine.draft_for_editing(&shown.event_id, &shown.key);
        let mut draft = draft.unwrap();
        change(&mut draft);
        self.engine.save_event(&draft, THIS).unwrap();
    }
}
