//! Tests for moving events into, out of, and between Google calendars and accounts, and calendar merges.

use daze_core::model::*;
use daze_core::moving::MoveEffect;
use daze_core::recur::EditScope;
use daze_core::store::StuckEvents;
use serde_json::{Value, json};

use super::engine_support::system::*;
use super::engine_support::{civil, timed, wait};
use super::fake::Trouble;
use super::outbox::until;
use super::{ME, SUB, Signed, event, exception, later, sign_in, signed_in, weekly, with};

const TUESDAY: &str = "2027-01-05T09:00";
const TEN: &str = "2027-01-05T10:00";
const ALL: EditScope = EditScope::AllEvents;
const REST: EditScope = EditScope::ThisAndFollowing;
/// Secondary calendar in the primary Google account.
const TEAM: &str = "team@group.calendar.google.com";
/// Secondary Google account.
const OTHER: &str = "other@example.com";
const OTHER_SUB: &str = "555";

impl Signed {
    fn local(&self) -> CalendarId {
        let calendars = self.engine.calendars().unwrap();
        let mut local = calendars.iter().filter(|c| c.source == SourceKind::Local);
        local.next().unwrap().id.clone()
    }

    fn move_to(&self, start: &str, scope: EditScope, to: &CalendarId) {
        self.edit(start, scope, |draft| draft.calendar_id = to.clone());
    }

    fn effects(&self, start: &str, to: &CalendarId) -> Vec<MoveEffect> {
        let shown = self.find(start);
        let effects = self.engine.move_effects(&shown.event_id, &shown.key, to);
        effects.unwrap()
    }

    /// Returns sorted titles of non-canceled events in a Google calendar.
    fn at_google(&self, calendar: &str) -> Vec<String> {
        let events = self.fake.events(calendar).into_iter();
        let live = events.filter(|event| event["status"] != "cancelled");
        let mut titles: Vec<String> = live
            .map(|event| event["summary"].as_str().unwrap_or_default().to_string())
            .collect();
        titles.sort();
        titles
    }

    /// Advances the clock past retry backoff and runs a refresh to settle pending moves and merges.
    fn settle(&self) {
        later(&self.bench, 60);
        wait(self.engine.refresh_due_calendars()).unwrap();
    }

    fn merge(&self, from: &CalendarId, to: &CalendarId) {
        wait(self.engine.merge_calendar(from, to)).unwrap();
    }

    fn exists(&self, id: &CalendarId) -> bool {
        let calendars = self.engine.calendars().unwrap();
        calendars.iter().any(|calendar| calendar.id == *id)
    }

    fn calendars_of(&self, from: &str, to: &str) -> Vec<CalendarId> {
        let mut ids: Vec<CalendarId> = self
            .show(from, to)
            .into_iter()
            .map(|shown| shown.calendar_id)
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    fn with_team(self) -> Self {
        self.fake
            .add_calendar(SUB, TEAM, "Team", "owner", json!({}));
        self.sync();
        self
    }

    fn with_other_account(self) -> (Self, AccountId) {
        self.fake.add_user(OTHER_SUB, OTHER);
        let other = sign_in(&self.bench, &self.fake, OTHER_SUB);
        wait(self.engine.refresh_account(&other)).unwrap();
        self.sync();
        (self, other)
    }
}

fn guests(organizer: &str) -> Value {
    json!({
        "organizer": { "email": organizer, "self": organizer == ME },
        "attendees": [
            { "email": ME, "self": true, "organizer": organizer == ME,
              "responseStatus": "accepted" },
            { "email": "ada@example.com", "organizer": organizer != ME,
              "responseStatus": "accepted" },
        ],
    })
}

// ----- Into Google -----

#[test]
fn an_event_leaves_its_calendar_only_once_google_has_it() {
    let signed = signed_in();
    let local = signed.local();
    signed.add("Lunch", timed(TUESDAY, TEN));
    signed.fake.set_offline(true);
    signed.move_to(TUESDAY, ALL, &signed.id(ME));
    // Event already appears in the destination calendar while offline.
    assert_eq!(signed.find(TUESDAY).calendar_id, signed.id(ME));

    let signed = signed.restart();
    assert_eq!(signed.find(TUESDAY).calendar_id, signed.id(ME));
    signed.fake.set_offline(false);
    signed.settle();
    assert_eq!(signed.at_google(ME), ["Lunch"]);
    assert_eq!(signed.january().len(), 1);
    wait(signed.engine.sign_out(&signed.account, false)).unwrap();
    assert!(
        signed.january().is_empty(),
        "original event should be deleted"
    );
    assert!(signed.exists(&local));
}

#[test]
fn an_event_that_google_refuses_shows_again_where_it_was_when_given_up() {
    let signed = signed_in();
    signed.add("Lunch", timed(TUESDAY, TEN));
    let refusal = Trouble::Refuse(403, "forbiddenForNonOrganizer");
    signed.fake.trouble("POST", "/events", refusal);
    signed.move_to(TUESDAY, ALL, &signed.id(ME));
    until(|| !signed.problems().is_empty());
    assert_eq!(signed.find(TUESDAY).calendar_id, signed.id(ME));
    let problem = signed.problems().remove(0);
    signed.engine.discard_change(problem.id).unwrap();
    assert_eq!(signed.find(TUESDAY).calendar_id, signed.local());
    assert!(signed.fake.events(ME).is_empty());
}

#[test]
fn deleting_an_event_that_is_still_on_its_way_deletes_the_original_too() {
    let signed = signed_in();
    signed.add("Lunch", timed(TUESDAY, TEN));
    signed.fake.set_offline(true);
    signed.move_to(TUESDAY, ALL, &signed.id(ME));
    signed.delete(TUESDAY, ALL);
    assert!(signed.january().is_empty());
    signed.fake.set_offline(false);
    signed.settle();
    signed.sync();
    assert!(signed.january().is_empty() && signed.at_google(ME).is_empty());
}

#[test]
fn an_event_can_move_on_before_google_has_it() {
    let signed = signed_in();
    signed.add("Lunch", timed(TUESDAY, TEN));
    signed.fake.set_offline(true);
    signed.move_to(TUESDAY, ALL, &signed.id(ME));
    let local = signed.local();
    signed.move_to(TUESDAY, ALL, &local);
    assert_eq!(signed.find(TUESDAY).calendar_id, local);
    signed.fake.set_offline(false);
    signed.settle();
    signed.sync();
    assert_eq!(signed.january().len(), 1);
    assert_eq!(signed.find(TUESDAY).calendar_id, local);
    assert!(signed.at_google(ME).is_empty());
}

#[test]
fn an_icloud_series_arrives_at_google_with_its_changed_occurrences() {
    let signed = signed_in();
    let system = FakeSystem::new(vec![system_calendar("home", "Home")]);
    system.connect(&signed.bench);
    let first = system_event(
        "home",
        "s",
        "Standup",
        "2027-01-04T09:00",
        "2027-01-04T09:30",
    );
    system.add(repeating(first, weekly_rule()));
    system.detach("s", "2027-01-11T09:00", |event| {
        event.title = "Late".to_string();
        event.reference.start = ny("2027-01-11T10:00");
        event.reference.end = ny("2027-01-11T10:30");
    });
    let before = signed.list("2027-01-01", "2027-02-20");
    let removals = system.take_removals().len();
    signed.move_to("2027-01-18T09:00", ALL, &signed.id(ME));
    signed.settle();
    signed.sync();
    assert_eq!(signed.list("2027-01-01", "2027-02-20"), before);
    assert_eq!(
        signed.calendars_of("2027-01-01", "2027-02-20"),
        [signed.id(ME)]
    );
    assert!(system.take_removals().len() > removals);
    assert_eq!(signed.at_google(ME), ["Late", "Standup"]);
}

// ----- Out of Google -----

#[test]
fn a_google_series_moves_out_with_its_changed_and_canceled_occurrences() {
    let signed = signed_in();
    signed.fake.put(ME, weekly("standup", "Standup"));
    let changed = exception("standup", "2027-01-11", json!({ "colorId": "3" }));
    signed.fake.put(ME, changed);
    let canceled = json!({ "status": "cancelled" });
    signed
        .fake
        .put(ME, exception("standup", "2027-01-18", canceled));
    signed.sync();
    let before = signed.list("2027-01-01", "2027-02-20");
    assert_eq!(before.len(), 6);
    let local = signed.local();
    signed.move_to("2027-01-25T09:00", ALL, &local);
    assert_eq!(signed.list("2027-01-01", "2027-02-20"), before);
    assert_eq!(signed.calendars_of("2027-01-01", "2027-02-20"), [local]);
    signed.settle();
    signed.sync();
    assert_eq!(signed.list("2027-01-01", "2027-02-20"), before);
    assert!(signed.at_google(ME).is_empty());
}

#[test]
fn what_a_local_calendar_cannot_hold_is_announced_and_kept_as_text_where_possible() {
    let signed = signed_in();
    let more = with(
        guests(ME),
        json!({
            "visibility": "private",
            "conferenceData": {
                "conferenceId": "abc-defg-hij",
                "conferenceSolution": { "key": { "type": "hangoutsMeet" }, "name": "Meet" },
                "entryPoints": [
                    { "entryPointType": "video", "uri": "https://meet.google.com/abc-defg-hij" }
                ],
            },
            "hangoutLink": "https://meet.google.com/abc-defg-hij",
            "attachments": [{ "fileUrl": "https://example.com/plan", "title": "Plan" }],
        }),
    );
    signed
        .fake
        .put(ME, with(event("sync", "Sync", TUESDAY), more));
    signed.sync();
    let local = signed.local();
    assert_eq!(
        signed.effects(TUESDAY, &local),
        [
            MoveEffect::CancelsForGuests,
            MoveEffect::LosesVisibility,
            MoveEffect::AttachmentsInNotes,
        ]
    );
    signed.move_to(TUESDAY, ALL, &local);
    let event = signed.event_at(TUESDAY);
    assert!(event.attendees.is_empty() && event.attachments.is_empty());
    assert_eq!(event.raw, None);
    let meeting = event.conference.unwrap().url;
    assert_eq!(meeting, "https://meet.google.com/abc-defg-hij");
    assert_eq!(
        event.notes.as_deref(),
        Some("Plan: https://example.com/plan")
    );
}

// ----- Between accounts -----

#[test]
fn the_users_own_guests_are_invited_again_from_another_account() {
    let (signed, other) = signed_in().with_other_account();
    signed
        .fake
        .put(ME, with(event("sync", "Sync", TUESDAY), guests(ME)));
    signed.sync();
    let to = CalendarId::for_provider(&other, OTHER);
    assert_eq!(signed.effects(TUESDAY, &to), [MoveEffect::InvitesAgain]);
    signed.move_to(TUESDAY, ALL, &to);
    signed.settle();
    assert!(signed.at_google(ME).is_empty());
    let there = signed.fake.events(OTHER).remove(0);
    let attendees = there["attendees"].as_array().unwrap();
    let emails: Vec<&str> = attendees
        .iter()
        .map(|one| one["email"].as_str().unwrap())
        .collect();
    assert_eq!(emails, ["ada@example.com"]);
}

#[test]
fn someone_elses_guests_are_not_invited_from_another_account() {
    let (signed, other) = signed_in().with_other_account();
    let theirs = with(event("sync", "Sync", TUESDAY), guests("ada@example.com"));
    signed.fake.put(ME, theirs);
    signed.sync();
    let to = CalendarId::for_provider(&other, OTHER);
    assert_eq!(signed.effects(TUESDAY, &to), [MoveEffect::LeavesInvitation]);
    signed.move_to(TUESDAY, ALL, &to);
    signed.settle();
    let there = signed.fake.events(OTHER).remove(0);
    assert!(there["attendees"].as_array().is_none_or(Vec::is_empty));
}

#[test]
fn the_rest_of_a_series_moves_to_another_account() {
    let (signed, other) = signed_in().with_other_account();
    signed.fake.put(ME, weekly("standup", "Standup"));
    signed.sync();
    let before = signed.list("2027-01-01", "2027-02-20");
    let to = CalendarId::for_provider(&other, OTHER);
    signed.move_to("2027-01-18T09:00", REST, &to);
    assert_eq!(signed.list("2027-01-01", "2027-02-20"), before);
    signed.settle();
    signed.sync();
    assert_eq!(signed.list("2027-01-01", "2027-02-20"), before);
    assert_eq!(signed.find("2027-01-11T09:00").calendar_id, signed.id(ME));
    assert_eq!(signed.find("2027-01-18T09:00").calendar_id, to);
}

// ----- Merging -----

#[test]
fn a_local_calendar_merges_into_google_once_there_is_a_connection() {
    let signed = signed_in();
    let local = signed.local();
    for day in 1..=9 {
        let start = format!("2027-01-0{day}T09:00");
        let end = civil(&start).checked_add(jiff::Span::new().hours(1));
        let end = end.unwrap().strftime("%Y-%m-%dT%H:%M").to_string();
        signed.add("Event", timed(&start, &end));
    }
    signed.fake.set_offline(true);
    signed.merge(&local, &signed.id(ME));
    assert!(
        signed.exists(&local),
        "source calendar must remain until events arrive"
    );
    assert_eq!(
        signed.calendars_of("2027-01-01", "2027-02-01"),
        [signed.id(ME)]
    );
    let signed = signed.restart();
    signed.fake.set_offline(false);
    signed.settle();
    assert!(!signed.exists(&local));
    assert_eq!(signed.at_google(ME).len(), 9);
    assert_eq!(signed.january().len(), 9);
}

#[test]
fn events_that_google_refuses_stay_in_their_calendar_after_a_merge() {
    let signed = signed_in();
    let local = signed.local();
    signed.add("One", timed(TUESDAY, TEN));
    let refusal = Trouble::Refuse(400, "invalid");
    signed.fake.trouble("POST", "/events", refusal);
    signed.merge(&local, &signed.id(ME));
    signed.settle();
    assert_eq!(signed.find(TUESDAY).calendar_id, local);
    let merges = signed.engine.merges().unwrap();
    let stuck = StuckEvents {
        with_others: 0,
        unsupported: 1,
    };
    assert_eq!(merges[0].stuck, Some(stuck));
    assert!(signed.problems().is_empty());
}

#[test]
fn a_stopped_merge_leaves_the_calendar_alone_when_the_connection_returns() {
    let signed = signed_in();
    let local = signed.local();
    signed.add("One", timed(TUESDAY, TEN));
    signed.fake.set_offline(true);
    signed.merge(&local, &signed.id(ME));
    signed.engine.stop_merging(&local).unwrap();
    signed.fake.set_offline(false);
    signed.settle();
    assert_eq!(signed.at_google(ME), ["One"]);
    assert!(signed.exists(&local));
    assert_eq!(signed.january().len(), 1);
}

#[test]
fn a_google_calendar_merges_into_another_one_of_its_account() {
    let signed = signed_in().with_team();
    signed.fake.put(TEAM, weekly("standup", "Standup"));
    signed
        .fake
        .put(TEAM, with(event("sync", "Sync", TUESDAY), guests(ME)));
    signed.sync();
    // Event added remotely after initial sync.
    signed
        .fake
        .put(TEAM, event("late", "Late", "2027-01-07T09:00"));
    signed.merge(&signed.id(TEAM), &signed.id(ME));
    signed.settle();
    assert!(!signed.exists(&signed.id(TEAM)));
    assert_eq!(signed.at_google(ME), ["Late", "Standup", "Sync"]);
    let sync = signed.fake.event(ME, "sync");
    assert_eq!(sync["attendees"].as_array().unwrap().len(), 2);
}

#[test]
fn a_google_calendar_merges_into_a_local_one_but_leaves_meetings_alone() {
    let signed = signed_in().with_team();
    signed
        .fake
        .put(TEAM, event("own", "Own", "2027-01-07T09:00"));
    signed
        .fake
        .put(TEAM, with(event("sync", "Sync", TUESDAY), guests(ME)));
    signed.sync();
    let local = signed.local();
    signed.merge(&signed.id(TEAM), &local);
    signed.settle();
    assert_eq!(signed.at_google(TEAM), ["Sync"]);
    assert_eq!(signed.find("2027-01-07T09:00").calendar_id, local);
    assert_eq!(
        signed.engine.merges().unwrap()[0]
            .stuck
            .unwrap()
            .with_others,
        1
    );
}

#[test]
fn a_calendar_that_belongs_to_someone_else_cannot_be_merged() {
    let signed = signed_in();
    signed
        .fake
        .add_calendar(SUB, TEAM, "Team", "writer", json!({}));
    signed.sync();
    for id in [TEAM, ME] {
        let destinations = signed.engine.merge_destinations(&signed.id(id));
        assert!(destinations.unwrap().is_empty(), "{id}");
    }
}
