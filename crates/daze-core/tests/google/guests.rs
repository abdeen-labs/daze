//! Tests for guest notification checks and guest-free event copies.

use daze_core::engine::{Audience, EventDraft, EventExtras, Guest, Notice};
use daze_core::model::*;
use daze_core::recur::EditScope;
use serde_json::{Value, json};

use super::engine_support::wait;
use super::fake::Trouble;
use super::outbox::until;
use super::{ME, Signed, event, exception, later, lines, signed_in, weekly, with};

const TUESDAY: &str = "2027-01-05T09:00";
const MONDAYS: [&str; 4] = [
    "2027-01-04T09:00",
    "2027-01-11T09:00",
    "2027-01-18T09:00",
    "2027-01-25T09:00",
];
const THIS: EditScope = EditScope::ThisEvent;
const REST: EditScope = EditScope::ThisAndFollowing;
const ALL: EditScope = EditScope::AllEvents;

const GUESTS: Option<Notice> = Some(Notice {
    audience: Audience::Guests,
    is_optional: true,
});
const ORGANIZER: Option<Notice> = Some(Notice {
    audience: Audience::Organizer,
    is_optional: true,
});

/// Adds a second attendee, setting them as the organizer unless `is_mine` is true.
fn meeting(event: Value, is_mine: bool) -> Value {
    let organizer = if is_mine { ME } else { "ada@example.com" };
    let more = json!({
        "organizer": { "email": organizer, "self": is_mine },
        "attendees": [
            { "email": ME, "self": true, "organizer": is_mine, "responseStatus": "accepted" },
            { "email": "ada@example.com", "organizer": !is_mine, "responseStatus": "accepted" },
        ],
    });
    with(event, more)
}

fn with_event(event: Value) -> Signed {
    let signed = signed_in();
    signed.fake.put(ME, event);
    signed.sync();
    signed.fake.take_seen();
    signed
}

impl Signed {
    fn save_notice(&self, start: &str, change: impl FnOnce(&mut EventDraft)) -> Option<Notice> {
        let mut draft = self.draft_at(start);
        change(&mut draft);
        let notice = self
            .engine
            .save_notice(&draft, &EventExtras::default(), THIS);
        notice.unwrap()
    }

    fn delete_notice(&self, start: &str) -> Option<Notice> {
        let shown = self.find(start);
        let notice = self.engine.delete_notice(&shown.event_id, &shown.key, THIS);
        notice.unwrap()
    }

    fn copy(&self, start: &str, scope: EditScope, replaces: bool) -> EventDraft {
        let shown = self.find(start);
        let (id, key) = self
            .engine
            .copy_without_guests(&shown.event_id, &shown.key, scope, replaces)
            .unwrap();
        self.engine.draft_for_editing(&id, &key).unwrap()
    }

    /// Returns `(title, id, has_guests)` for each non-canceled Google event.
    fn live(&self) -> Vec<(String, String, bool)> {
        let events = self.fake.events(ME).into_iter();
        let live = events.filter(|one| one["status"] != "cancelled");
        live.map(|one| {
            let text = |name: &str| one[name].as_str().unwrap_or_default().to_string();
            let guests = one["attendees"]
                .as_array()
                .is_some_and(|all| !all.is_empty());
            (text("summary"), text("id"), guests)
        })
        .collect()
    }
}

#[test]
fn moving_and_deleting_email_guests_only_when_asked_to() {
    for notify in [false, true] {
        let signed = with_event(meeting(event("sync", "Sync", TUESDAY), true));
        let shown = signed.find(TUESDAY);
        let shifted =
            signed
                .engine
                .shift_occurrence_with(&shown.event_id, &shown.key, (60, 60), ALL, notify);
        shifted.unwrap();
        signed.send();
        let updates = if notify { "all" } else { "none" };
        assert_eq!(signed.write().query["sendUpdates"], updates);
        let shown = signed.find("2027-01-05T10:00");
        signed
            .engine
            .delete_event_with(&shown.event_id, &shown.key, ALL, notify)
            .unwrap();
        signed.send();
        assert_eq!(signed.write().query["sendUpdates"], updates);
    }
}

#[test]
fn guests_hear_only_of_what_they_can_see() {
    let signed = with_event(meeting(event("sync", "Sync", TUESDAY), true));
    assert_eq!(signed.save_notice(TUESDAY, |_| {}), None);
    let own = |draft: &mut EventDraft| {
        draft.alerts = Some(Vec::new());
        draft.color = Some("#DC2127".to_string());
        draft.availability = Availability::Free;
    };
    assert_eq!(signed.save_notice(TUESDAY, own), None);
    let title = |draft: &mut EventDraft| draft.title = "Plans".to_string();
    assert_eq!(signed.save_notice(TUESDAY, title), GUESTS);
    assert_eq!(signed.delete_notice(TUESDAY), GUESTS);
}

#[test]
fn the_first_guest_of_an_event_is_someone_to_email() {
    let signed = with_event(event("alone", "Alone", TUESDAY));
    let title = |draft: &mut EventDraft| draft.title = "Plans".to_string();
    assert_eq!(signed.save_notice(TUESDAY, title), None);
    assert_eq!(signed.delete_notice(TUESDAY), None);
    let invites = EventExtras {
        guests: Some(vec![Guest {
            email: "ann@example.com".to_string(),
            name: None,
            is_optional: false,
        }]),
        ..EventExtras::default()
    };
    let new = signed.new_draft(ME, "New", TUESDAY, "2027-01-05T10:00");
    for draft in [signed.draft_at(TUESDAY), new] {
        let notice = signed.engine.save_notice(&draft, &invites, ALL);
        assert_eq!(notice.unwrap(), GUESTS);
    }
}

#[test]
fn edits_to_an_invitation_reach_others_only_if_its_guests_can_modify_it() {
    let title = |draft: &mut EventDraft| draft.title = "Plans".to_string();
    let invitation = meeting(event("sync", "Sync", TUESDAY), false);
    let signed = with_event(invitation.clone());
    assert_eq!(signed.save_notice(TUESDAY, title), None);
    assert_eq!(signed.delete_notice(TUESDAY), ORGANIZER);
    let signed = with_event(with(invitation, json!({ "guestsCanModify": true })));
    assert_eq!(signed.save_notice(TUESDAY, title), GUESTS);
}

#[test]
fn a_copy_of_an_invitation_has_everything_but_the_guests() {
    let more = json!({
        "description": "Agenda",
        "location": "Room 1",
        "hangoutLink": "https://meet.google.com/abc-defg-hij",
        "conferenceData": {
            "conferenceId": "abc-defg-hij",
            "conferenceSolution": { "key": { "type": "hangoutsMeet" }, "name": "Google Meet" },
            "entryPoints": [
                { "entryPointType": "video", "uri": "https://meet.google.com/abc-defg-hij" },
            ],
        },
    });
    let signed = with_event(with(meeting(event("sync", "Sync", TUESDAY), false), more));
    let mut draft = signed.copy(TUESDAY, ALL, false);
    draft.title = "Mine".to_string();
    signed.engine.save_event(&draft, ALL).unwrap();
    signed.sync();
    for write in signed.writes() {
        assert!(
            !write.path.contains("sync"),
            "original invitation should not be modified: {write:?}"
        );
        assert_eq!(write.query["sendUpdates"], "none");
    }
    let mut live = signed.live();
    live.sort();
    let names: Vec<_> = live
        .iter()
        .map(|(title, _, guests)| (title.as_str(), *guests))
        .collect();
    assert_eq!(names, [("Mine", false), ("Sync", true)]);
    let copy = signed.fake.event(ME, &live[0].1);
    assert_eq!(copy["description"], "Agenda");
    assert_eq!(copy["location"], "Room 1");
    let detail = signed.engine.event_detail(
        &EventId::for_provider(&signed.id(ME), &live[0].1),
        &draft.key.unwrap(),
    );
    let event = detail.unwrap().event;
    assert_eq!(
        event.conference.unwrap().url,
        "https://meet.google.com/abc-defg-hij"
    );
}

#[test]
fn a_copy_replaces_the_invitation_once_google_has_it_and_without_an_email() {
    let signed = with_event(meeting(event("sync", "Sync", TUESDAY), false));
    signed.fake.set_offline(true);
    signed.copy(TUESDAY, ALL, true);
    assert_eq!(
        signed.january().len(),
        1,
        "replaced event should not appear twice"
    );
    assert!(!signed.find(TUESDAY).has_guests);
    signed.fake.set_offline(false);
    later(&signed.bench, 60);
    wait(signed.engine.refresh_due_calendars()).unwrap();
    let writes = signed.writes();
    let methods: Vec<&str> = writes.iter().map(|one| one.method.as_str()).collect();
    assert_eq!(methods, ["POST", "DELETE"], "{:?}", lines(&writes));
    assert!(writes.iter().all(|one| one.query["sendUpdates"] == "none"));
    signed.sync();
    assert_eq!(signed.live().len(), 1);
    assert_eq!(signed.january().len(), 1);
}

#[test]
fn an_invitation_stays_when_google_refuses_the_copy() {
    let signed = with_event(meeting(event("sync", "Sync", TUESDAY), false));
    let refusal = Trouble::Refuse(403, "forbiddenForNonOrganizer");
    signed.fake.trouble("POST", "/events", refusal);
    signed.copy(TUESDAY, ALL, true);
    until(|| !signed.problems().is_empty());
    let problem = signed.problems().remove(0);
    signed.engine.discard_change(problem.id).unwrap();
    signed.sync();
    assert!(signed.find(TUESDAY).has_guests);
    assert_eq!(signed.january().len(), 1);
}

#[test]
fn one_occurrence_of_an_invitation_can_be_replaced() {
    for is_changed in [false, true] {
        let signed = with_event(meeting(weekly("weekly", "Weekly"), false));
        if is_changed {
            let own = exception("weekly", "2027-01-11", json!({}));
            signed.fake.put(ME, meeting(own, false));
            signed.sync();
            signed.fake.take_seen();
        }
        let title = if is_changed { "Changed" } else { "Weekly" };
        let draft = signed.copy(MONDAYS[1], THIS, true);
        assert_eq!(draft.title, title);
        assert_eq!(draft.repeat, daze_core::engine::Repeat::None);
        for _ in 0..2 {
            let shown = signed.january();
            let guests: Vec<bool> = shown.iter().map(|one| one.has_guests).collect();
            assert_eq!(guests, [true, false, true, true]);
            signed.sync();
        }
        assert!(
            signed
                .writes()
                .iter()
                .all(|one| one.query["sendUpdates"] == "none")
        );
        assert!(signed.fake.events(ME).iter().any(|one| {
            one["recurrence"].is_null()
                && one["recurringEventId"].is_null()
                && one["summary"] == title
        }));
    }
}

#[test]
fn a_whole_series_is_copied_with_its_changed_occurrences() {
    let signed = signed_in();
    signed
        .fake
        .put(ME, meeting(weekly("weekly", "Weekly"), false));
    let own = exception("weekly", "2027-01-11", json!({}));
    signed.fake.put(ME, meeting(own, false));
    signed.sync();
    signed.copy(MONDAYS[2], ALL, true);
    signed.sync();
    signed.sync();
    let shown = signed.january();
    let titles: Vec<&str> = shown.iter().map(|one| one.title.as_str()).collect();
    assert_eq!(titles, ["Weekly", "Changed", "Weekly", "Weekly"]);
    assert!(shown.iter().all(|one| !one.has_guests));
}

#[test]
fn changing_the_rest_of_an_invitation_invites_nobody_again() {
    let signed = with_event(meeting(weekly("weekly", "Weekly"), false));
    signed.edit(MONDAYS[2], REST, |draft| draft.title = "Mine".to_string());
    signed.sync();
    let made = signed
        .live()
        .into_iter()
        .find(|one| one.0 == "Mine")
        .unwrap();
    assert!(
        !made.2,
        "split series owned by the user should have no guests"
    );
    // Guests on events organized by the user remain invited.
    let signed = with_event(meeting(weekly("weekly", "Weekly"), true));
    signed.edit(MONDAYS[2], REST, |draft| draft.title = "Mine".to_string());
    signed.sync();
    assert!(
        signed
            .live()
            .into_iter()
            .any(|one| one.0 == "Mine" && one.2)
    );
}
