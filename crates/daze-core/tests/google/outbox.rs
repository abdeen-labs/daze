//! Edits on their way to Google.

use std::time::{Duration, Instant};

use daze_core::engine::EventExtras;
use daze_core::model::Attachment;
use daze_core::recur::EditScope;
use serde_json::json;

use super::engine_support::{timed, wait};
use super::fake::Trouble;
use super::{ME, SUB, event, later, lines, signed_in, weekly};

const TUESDAY: &str = "2027-01-05T09:00";
const THIS: EditScope = EditScope::ThisEvent;
const ALL: EditScope = EditScope::AllEvents;

/// Waits for something that happens in the background.
pub fn until(mut happened: impl FnMut() -> bool) {
    let start = Instant::now();
    while !happened() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "it never happened"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn an_edit_is_sent_right_away_without_waiting_for_a_refresh() {
    let signed = signed_in();
    let draft = signed.new_draft(ME, "Now", TUESDAY, "2027-01-05T10:00");
    signed.engine.save_event(&draft, ALL).unwrap();
    until(|| signed.fake.events(ME).len() == 1);
    until(|| signed.unsent() == 0);
}

#[test]
fn edits_made_offline_show_at_once_survive_a_restart_and_go_out_in_order() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed.sync();
    signed.fake.set_offline(true);
    let draft = signed.new_draft(ME, "New", "2027-01-06T09:00", "2027-01-06T10:00");
    signed.engine.save_event(&draft, ALL).unwrap();
    signed.edit("2027-01-06T09:00", THIS, |draft| {
        draft.title = "Newer".to_string()
    });
    signed.delete(TUESDAY, THIS);
    signed.edit("2027-01-11T09:00", THIS, |draft| {
        draft.title = "Special".to_string()
    });
    let shown = signed.list("2027-01-01", "2027-01-20");
    assert_eq!(
        shown,
        [
            "2027-01-04T09:00 Standup",
            "2027-01-06T09:00 Newer",
            "2027-01-11T09:00 Special",
            "2027-01-18T09:00 Standup",
        ]
    );
    let signed = signed.restart();
    assert_eq!(signed.list("2027-01-01", "2027-01-20"), shown);
    signed.fake.set_offline(false);
    signed.fake.take_seen();
    signed.send();
    let sent = lines(&signed.writes());
    let at = |what: &str| sent.iter().position(|line| line.starts_with(what)).unwrap();
    let new = at("POST");
    let gone = at(&format!("DELETE /calendars/{ME}/events/lunch"));
    let special = at(&format!("PATCH /calendars/{ME}/events/standup_"));
    assert!(new < gone && gone < special, "{sent:?}");
    signed.sync();
    assert_eq!(signed.list("2027-01-01", "2027-01-20"), shown);
    assert_eq!(signed.unsent(), 0);
}

#[test]
fn a_new_event_deleted_before_it_was_sent_never_reaches_google() {
    let signed = signed_in();
    // Signed out as far as sending goes, so that nothing is even tried.
    signed.fake.revoke_all();
    let _ = wait(signed.engine.refresh_account(&signed.account));
    let draft = signed.new_draft(ME, "Oops", TUESDAY, "2027-01-05T10:00");
    signed.engine.save_event(&draft, ALL).unwrap();
    assert_eq!(signed.unsent(), 1);
    signed.delete(TUESDAY, THIS);
    assert_eq!(signed.unsent(), 0);
}

#[test]
fn an_insert_whose_answer_was_lost_does_not_make_a_second_event() {
    let signed = signed_in();
    signed.fake.trouble("POST", "/events", Trouble::LostAnswer);
    let draft = signed.new_draft(ME, "Once", TUESDAY, "2027-01-05T10:00");
    signed.engine.save_event(&draft, ALL).unwrap();
    until(|| signed.fake.events(ME).len() == 1);
    signed.sync();
    signed.sync();
    assert_eq!(
        (signed.fake.events(ME).len(), signed.january().len()),
        (1, 1)
    );
    assert_eq!(signed.unsent(), 0);
}

#[test]
fn quitting_between_googles_answer_and_recording_it_repeats_nothing() {
    let signed = signed_in();
    signed
        .fake
        .put(ME, event("lunch", "Lunch", "2027-01-06T09:00"));
    signed.sync();
    signed.fake.trouble("POST", "/events", Trouble::Stuck);
    let draft = signed.new_draft(ME, "Once", TUESDAY, "2027-01-05T10:00");
    signed.engine.save_event(&draft, ALL).unwrap();
    until(|| signed.fake.events(ME).len() == 2);
    let signed = signed.restart();
    assert_eq!(signed.unsent(), 1, "it doesn't know yet");
    signed.sync();
    assert_eq!(
        (signed.fake.events(ME).len(), signed.january().len()),
        (2, 2)
    );

    signed.fake.trouble("PATCH", "lunch", Trouble::Stuck);
    signed.edit("2027-01-06T09:00", THIS, |draft| {
        draft.title = "Dinner".to_string()
    });
    until(|| signed.fake.event(ME, "lunch")["summary"] == "Dinner");
    let signed = signed.restart();
    signed.sync();
    assert!(
        signed.problems().is_empty(),
        "its own edit isn't a conflict"
    );
    assert_eq!(signed.unsent(), 0);
}

#[test]
fn a_move_whose_answer_was_lost_is_recognized() {
    let signed = signed_in();
    let team = "team@group.calendar.google.com";
    signed
        .fake
        .add_calendar(SUB, team, "Team", "owner", json!({}));
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed.sync();
    signed.fake.trouble("POST", "/move", Trouble::LostAnswer);
    signed.edit(TUESDAY, ALL, |draft| draft.calendar_id = signed.id(team));
    until(|| signed.fake.events(team).len() == 1);
    signed.sync();
    signed.sync();
    assert!(signed.problems().is_empty() && signed.unsent() == 0);
    assert_eq!(signed.january().len(), 1);
    assert_eq!(signed.find(TUESDAY).calendar_id, signed.id(team));
}

#[test]
fn a_refused_edit_is_explained_and_does_not_hold_up_other_events() {
    let signed = signed_in();
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed
        .fake
        .put(ME, event("other", "Other", "2027-01-06T09:00"));
    signed.sync();
    signed.fake.trouble(
        "PATCH",
        "lunch",
        Trouble::Refuse(403, "forbiddenForNonOrganizer"),
    );
    signed.edit(TUESDAY, THIS, |draft| draft.title = "Mine".to_string());
    signed.edit("2027-01-06T09:00", THIS, |draft| {
        draft.title = "Goes through".to_string()
    });
    signed.send();
    assert_eq!(signed.fake.event(ME, "other")["summary"], "Goes through");
    let problem = signed.problems().remove(0);
    assert_eq!(problem.title, "Mine");
    let reason = problem.refused.unwrap();
    assert!(
        reason.ends_with('.') && !reason.contains("NonOrganizer"),
        "{reason}"
    );
    // It isn't tried again until the user says so, and a sync leaves their version alone.
    later(&signed, 60 * 24);
    signed.fake.take_seen();
    signed.sync();
    assert!(signed.writes().is_empty());
    assert_eq!(signed.find(TUESDAY).title, "Mine");

    signed.engine.retry_change(problem.id).unwrap();
    signed.send();
    assert_eq!(signed.fake.event(ME, "lunch")["summary"], "Mine");
    assert!(signed.problems().is_empty());
}

#[test]
fn giving_up_a_refused_edit_brings_back_what_google_has() {
    let signed = signed_in();
    let team = "team@group.calendar.google.com";
    signed
        .fake
        .add_calendar(SUB, team, "Team", "owner", json!({}));
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.sync();
    let before = signed.list("2027-01-01", "2027-02-01");
    signed
        .fake
        .trouble("PATCH", "standup", Trouble::Refuse(400, "invalid"));
    signed.edit("2027-01-11T09:00", THIS, |draft| {
        draft.title = "Mine".to_string()
    });
    signed.edit("2027-01-04T09:00", ALL, |draft| {
        draft.calendar_id = signed.id(team)
    });
    signed.send();
    assert_ne!(signed.list("2027-01-01", "2027-02-01"), before);
    signed
        .engine
        .discard_change(signed.problems()[0].id)
        .unwrap();
    assert_eq!(signed.list("2027-01-01", "2027-02-01"), before);
    assert_eq!(signed.find("2027-01-04T09:00").calendar_id, signed.id(ME));
    signed.sync();
    assert_eq!(signed.list("2027-01-01", "2027-02-01"), before);
    assert_eq!(signed.unsent(), 0);
}

/// Tries on its own as time passes. Returns the minutes between tries.
fn tries(status: u16, reason: &'static str, seconds: i64) -> Vec<i64> {
    let signed = signed_in();
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed.sync();
    for _ in 0..200 {
        signed
            .fake
            .trouble("PATCH", "lunch", Trouble::Refuse(status, reason));
    }
    signed.fake.take_seen();
    signed.edit(TUESDAY, THIS, |draft| draft.title = "Mine".to_string());
    let mut at = vec![];
    until(|| {
        signed
            .fake
            .take_seen()
            .iter()
            .any(|one| one.method == "PATCH")
    });
    for second in 1..=seconds {
        signed.pass(jiff::SignedDuration::from_secs(1));
        let _ = wait(signed.engine.refresh_due_calendars());
        if signed
            .fake
            .take_seen()
            .iter()
            .any(|one| one.method == "PATCH")
        {
            at.push(second);
        }
    }
    assert!(signed.problems().is_empty(), "it isn't given up");
    at
}

#[test]
fn a_temporary_failure_is_tried_again_after_longer_and_longer_waits() {
    for (status, reason) in [
        (500, "backendError"),
        (403, "userRateLimitExceeded"),
        (429, "rateLimitExceeded"),
    ] {
        let at = tries(status, reason, 40);
        let waits: Vec<i64> = std::iter::once(at[0])
            .chain(at.windows(2).map(|pair| pair[1] - pair[0]))
            .collect();
        assert!(waits.len() >= 4, "{at:?}");
        for (n, wait) in waits.iter().enumerate() {
            let least = 1 << n;
            // A second of chance, and one because the test looks once a second.
            assert!((least..=least + 2).contains(wait), "{status}: {waits:?}");
        }
    }
}

#[test]
fn a_limit_stops_everything_else_from_being_sent_but_a_server_error_does_not() {
    for (status, reason, goes_through) in [
        (403, "rateLimitExceeded", false),
        (500, "backendError", true),
    ] {
        let signed = signed_in();
        signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
        signed
            .fake
            .put(ME, event("other", "Other", "2027-01-06T09:00"));
        signed.sync();
        // Signed out while editing, so that nothing is sent before the trouble starts.
        signed.fake.revoke_all();
        let _ = wait(signed.engine.refresh_account(&signed.account));
        signed.edit(TUESDAY, THIS, |draft| draft.title = "Mine".to_string());
        signed.edit("2027-01-06T09:00", THIS, |draft| {
            draft.title = "Mine".to_string()
        });
        signed
            .fake
            .trouble("PATCH", "lunch", Trouble::Refuse(status, reason));
        super::sign_in(&signed, &signed.fake, SUB);
        let sent = signed.fake.event(ME, "other")["summary"] == "Mine";
        assert_eq!(sent, goes_through, "{reason}");
    }
}

#[test]
fn what_google_adds_to_an_attachment_is_kept_by_an_edit_that_was_already_waiting() {
    let attaching = |links: &[&str]| EventExtras {
        attachments: Some(
            links
                .iter()
                .map(|link| Attachment {
                    url: link.to_string(),
                    title: None,
                    mime_type: None,
                })
                .collect(),
        ),
        ..EventExtras::default()
    };
    let (first, second) = ("https://example.com/1", "https://example.com/2");
    let signed = signed_in();
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed.sync();
    signed.fake.trouble("PATCH", "lunch", Trouble::LostAnswer);
    signed.edit_with(TUESDAY, attaching(&[first]));
    until(|| signed.fake.event(ME, "lunch")["attachments"].is_array());
    signed.fake.set_offline(true);
    signed.edit_with(TUESDAY, attaching(&[first, second]));
    let described = json!({ "fileUrl": first, "title": "Menu", "mimeType": "text/plain" });
    signed
        .fake
        .edit(ME, "lunch", json!({ "attachments": [described] }));
    signed.fake.set_offline(false);
    until(|| {
        let _ = wait(signed.engine.refresh_account(&signed.account));
        signed.unsent() == 0
    });
    assert!(signed.problems().is_empty());
    assert_eq!(
        signed.fake.event(ME, "lunch")["attachments"],
        json!([described, { "fileUrl": second }])
    );
}

#[test]
fn an_edit_made_while_the_one_before_is_on_its_way_is_sent_after_it() {
    let signed = signed_in();
    signed.fake.put(ME, event("lunch", "Lunch", TUESDAY));
    signed.sync();
    signed.fake.trouble("PATCH", "lunch", Trouble::LostAnswer);
    signed.edit(TUESDAY, THIS, |draft| draft.title = "First".to_string());
    signed.edit(TUESDAY, THIS, |draft| draft.title = "Second".to_string());
    signed.edit(TUESDAY, THIS, |draft| {
        draft.time = timed("2027-01-05T10:00", "2027-01-05T11:00");
    });
    until(|| {
        let _ = wait(signed.engine.refresh_account(&signed.account));
        signed.unsent() == 0
    });
    let after = signed.fake.event(ME, "lunch");
    assert_eq!(after["summary"], "Second");
    assert_eq!(after["start"]["dateTime"], "2027-01-05T10:00:00");
    assert!(signed.problems().is_empty());
}
