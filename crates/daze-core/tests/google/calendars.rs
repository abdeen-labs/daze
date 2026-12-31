//! The list of calendars, managing and sharing them, and change notices.

use std::sync::Mutex;

use daze_core::engine::CalendarPatch;
use daze_core::google::GoogleProvider;
use daze_core::google::calendars::Grantee;
use daze_core::google::channels::{NewChannel, NoticeServer};
use daze_core::model::*;
use daze_core::provider::BoxFuture;
use daze_core::store::Store;
use serde_json::json;

use super::engine_support::{at, before, on_day, wait};
use super::fake::Trouble;
use super::{ME, SUB, event, later, lines, signed_in};

const TEAM: &str = "team@group.calendar.google.com";

fn patch() -> CalendarPatch {
    CalendarPatch {
        name: None,
        color: None,
        visible: None,
        muted: None,
    }
}

#[test]
fn the_role_on_a_calendar_decides_what_can_be_done_with_it() {
    let signed = signed_in();
    let roles = [
        "freeBusyReader",
        "reader",
        "writerWithoutPrivateAccess",
        "writer",
        "owner",
    ];
    for role in roles {
        let id = format!("{role}@example.com").to_lowercase();
        signed.fake.add_calendar(SUB, &id, role, role, json!({}));
    }
    signed.sync();
    let can = |id: &str| signed.calendar(&signed.id(&id.to_lowercase())).capabilities;
    for (role, writes, shares) in [
        ("freeBusyReader", false, false),
        ("reader", false, false),
        ("writerWithoutPrivateAccess", true, false),
        ("writer", true, false),
        ("owner", true, true),
    ] {
        let can = can(&format!("{role}@example.com"));
        assert_eq!((can.edit_events, can.guests), (writes, writes), "{role}");
        assert_eq!(can.sharing, shares, "{role}");
        assert!(can.delete_calendar && !can.event_types, "{role}");
    }
    let primary = can(ME);
    assert!(primary.event_types && !primary.delete_calendar);
}

#[test]
fn a_calendars_look_on_google_is_read_and_followed() {
    let signed = signed_in();
    let more = json!({ "summaryOverride": "My team", "selected": false });
    signed.fake.add_calendar(SUB, TEAM, "Team", "reader", more);
    signed.sync();
    let id = signed.id(TEAM);
    let calendar = signed.calendar(&id);
    assert_eq!(
        (&*calendar.name, &*calendar.color, calendar.visible),
        ("My team", "#9FE1E7", false)
    );
    assert_eq!(calendar.default_alerts.unwrap().timed, [before(30)]);

    let change = json!({ "summaryOverride": null, "backgroundColor": "#123456", "selected": true });
    signed.fake.change_entry(SUB, TEAM, change);
    signed.sync();
    let calendar = signed.calendar(&id);
    assert_eq!(
        (&*calendar.name, &*calendar.color, calendar.visible),
        ("Team", "#123456", true)
    );

    signed
        .fake
        .change_entry(SUB, TEAM, json!({ "deleted": true }));
    signed.send();
    let calendars = signed.engine.calendars().unwrap();
    assert!(calendars.iter().all(|one| one.id != id));
}

#[test]
fn a_calendar_list_token_that_is_too_old_leads_to_a_full_list() {
    let signed = signed_in();
    signed
        .fake
        .add_calendar(SUB, TEAM, "Team", "reader", json!({}));
    signed.sync();
    signed
        .fake
        .change_entry(SUB, TEAM, json!({ "deleted": true }));
    signed
        .fake
        .add_calendar(SUB, "new@example.com", "New", "reader", json!({}));
    signed.fake.expire_sync_tokens();
    signed.sync();
    let calendars = signed.engine.calendars().unwrap();
    let google = calendars
        .iter()
        .filter(|one| one.source == SourceKind::Google);
    let names: Vec<&str> = google.map(|one| one.name.as_str()).collect();
    assert_eq!(names, [ME, "New"]);
}

#[test]
fn a_calendar_the_user_owns_is_renamed_for_everyone_and_another_only_for_them() {
    let signed = signed_in();
    signed
        .fake
        .add_calendar(SUB, TEAM, "Team", "owner", json!({}));
    signed
        .fake
        .add_calendar(SUB, "boss@example.com", "Boss", "reader", json!({}));
    signed.sync();
    signed.fake.take_seen();
    for id in [TEAM, "boss@example.com"] {
        let patch = CalendarPatch {
            name: Some("Renamed".to_string()),
            color: Some("#FFEE00".to_string()),
            visible: Some(false),
            muted: None,
        };
        signed
            .engine
            .update_calendar(&signed.id(id), &patch)
            .unwrap();
    }
    signed.send();
    assert_eq!(signed.fake.calendar(TEAM)["summary"], "Renamed");
    assert_eq!(signed.fake.calendar("boss@example.com")["summary"], "Boss");
    let entry = signed.fake.list_entry(SUB, "boss@example.com");
    assert_eq!(entry["summaryOverride"], "Renamed");
    for id in [TEAM, "boss@example.com"] {
        let entry = signed.fake.list_entry(SUB, id);
        assert_eq!(entry["backgroundColor"], "#FFEE00");
        assert_eq!(entry["foregroundColor"], "#000000", "readable on yellow");
        assert_eq!(entry["selected"], false);
        signed.sync();
        assert_eq!(signed.calendar(&signed.id(id)).name, "Renamed");
    }
}

#[test]
fn a_change_made_offline_is_not_undone_by_the_list_from_google() {
    let signed = signed_in();
    signed.fake.trouble(
        "PATCH",
        "calendarList",
        Trouble::Refuse(503, "backendError"),
    );
    let patch = CalendarPatch {
        color: Some("#123456".to_string()),
        ..patch()
    };
    let id = signed.id(ME);
    signed.engine.update_calendar(&id, &patch).unwrap();
    super::outbox::until(|| !signed.writes().is_empty());
    signed
        .fake
        .change_entry(SUB, ME, json!({ "summary": "Renamed" }));
    // The list is due, and the edit isn't yet.
    signed.fake.trouble(
        "PATCH",
        "calendarList",
        Trouble::Refuse(503, "backendError"),
    );
    signed.send();
    let calendar = signed.calendar(&id);
    assert_eq!((&*calendar.name, &*calendar.color), ("Renamed", "#123456"));
    signed.sync();
    assert_eq!(
        signed.fake.list_entry(SUB, ME)["backgroundColor"],
        "#123456"
    );
}

#[test]
fn a_calendars_default_alerts_follow_google_both_ways() {
    let signed = signed_in();
    let id = signed.id(ME);
    let defaults = |timed: Vec<AlertSpec>| {
        Some(AlertDefaults {
            timed,
            all_day: vec![on_day(0, 540)],
        })
    };
    let wanted = defaults(vec![before(5), on_day(0, 420)]);
    signed
        .engine
        .set_calendar_default_alerts(&id, wanted.clone())
        .unwrap();
    signed.send();
    assert_eq!(
        signed.fake.list_entry(SUB, ME)["defaultReminders"],
        json!([{ "method": "popup", "minutes": 5 }])
    );
    signed.sync();
    assert_eq!(signed.calendar(&id).default_alerts, wanted);

    let theirs = json!({ "defaultReminders": [{ "method": "popup", "minutes": 20 }] });
    signed.fake.change_entry(SUB, ME, theirs);
    signed.sync();
    let now = signed.calendar(&id).default_alerts.unwrap();
    assert!(now.timed.contains(&before(20)) && !now.timed.contains(&before(5)));
    assert!(
        now.timed.contains(&on_day(0, 420)),
        "Google doesn't know this one"
    );
    assert_eq!(now.all_day, [on_day(0, 540)]);
}

#[test]
fn a_calendar_is_created_and_deleted_on_google() {
    let signed = signed_in();
    let made = wait(
        signed
            .engine
            .create_google_calendar(&signed.account, "Trips", "#112233"),
    );
    let made = made.unwrap();
    assert_eq!((&*made.name, &*made.color), ("Trips", "#112233"));
    assert!(made.capabilities.edit_events && made.capabilities.sharing);
    let remote = made.remote_id.clone().unwrap();
    assert_eq!(
        signed.fake.calendar(&remote)["timeZone"],
        "America/New_York"
    );
    signed.sync();
    signed
        .fake
        .put(&remote, event("trip", "Trip", "2027-01-05T09:00"));
    signed.sync();

    signed.fake.set_offline(true);
    signed.engine.delete_calendar(&made.id).unwrap();
    assert!(signed.january().is_empty(), "it is gone here at once");
    assert!(!signed.fake.calendar(&remote).is_null());
    signed.fake.set_offline(false);
    signed.sync();
    assert!(signed.fake.calendar(&remote).is_null());
}

#[test]
fn deleting_a_calendar_of_someone_else_only_unsubscribes() {
    let signed = signed_in();
    signed
        .fake
        .add_calendar(SUB, TEAM, "Team", "writer", json!({}));
    signed.sync();
    signed.fake.take_seen();
    signed.engine.delete_calendar(&signed.id(TEAM)).unwrap();
    signed.send();
    assert_eq!(
        lines(&signed.writes()),
        [format!("DELETE /users/me/calendarList/{TEAM}")]
    );
    assert!(!signed.fake.calendar(TEAM).is_null());
}

#[test]
fn a_calendar_google_will_not_delete_comes_back_with_its_events() {
    let signed = signed_in();
    signed
        .fake
        .add_calendar(SUB, TEAM, "Team", "owner", json!({}));
    signed
        .fake
        .put(TEAM, event("trip", "Trip", "2027-01-05T09:00"));
    signed.sync();
    signed
        .fake
        .trouble("DELETE", TEAM, Trouble::Refuse(403, "forbidden"));
    signed.engine.delete_calendar(&signed.id(TEAM)).unwrap();
    signed.send();
    let status = signed.engine.sync_status().unwrap();
    let team = status.iter().find(|one| one.calendar == signed.id(TEAM));
    assert!(team.unwrap().last_error.is_some());
    signed.sync();
    assert_eq!(signed.january().len(), 1);
}

#[test]
fn a_calendar_hidden_on_google_is_listed_but_not_polled_until_it_is_shown() {
    let signed = signed_in();
    signed
        .fake
        .add_calendar(SUB, TEAM, "Team", "owner", json!({ "hidden": true }));
    signed
        .fake
        .put(TEAM, event("trip", "Trip", "2027-01-05T09:00"));
    later(&signed, 60);
    wait(signed.engine.refresh_due_calendars()).unwrap();
    assert!(!signed.calendar(&signed.id(TEAM)).visible);
    assert!(
        signed
            .fake
            .take_seen()
            .iter()
            .all(|one| !one.path.contains("team@"))
    );
    let show = CalendarPatch {
        visible: Some(true),
        ..patch()
    };
    signed
        .engine
        .update_calendar(&signed.id(TEAM), &show)
        .unwrap();
    signed.send();
    wait(signed.engine.refresh_due_calendars()).unwrap();
    assert!(signed.fake.list_entry(SUB, TEAM)["hidden"].is_null());
    assert_eq!(signed.january().len(), 1);
}

#[test]
fn a_calendar_is_shared_changed_and_unshared() {
    let signed = signed_in();
    signed.fake.set_page_size(2);
    let engine = &signed.engine;
    let id = signed.id(ME);
    let ann = Grantee::User("ann@example.com".to_string());
    let grantees = [
        (ann.clone(), AccessRole::Writer),
        (
            Grantee::Domain("example.com".to_string()),
            AccessRole::Reader,
        ),
        (
            Grantee::Group("all@example.com".to_string()),
            AccessRole::WriterWithoutPrivate,
        ),
        (Grantee::Everyone, AccessRole::FreeBusy),
    ];
    for (grantee, role) in &grantees {
        wait(engine.share_calendar(&id, grantee.clone(), *role, false)).unwrap();
    }
    assert!(
        signed
            .writes()
            .iter()
            .all(|one| one.query["sendNotifications"] == "false")
    );
    let rules = wait(engine.sharing_rules(&id)).unwrap();
    let read: Vec<_> = rules
        .iter()
        .map(|one| (one.grantee.clone(), one.role))
        .collect();
    assert_eq!(read, grantees);

    let changed = wait(engine.change_sharing_rule(&id, &rules[0].id, AccessRole::Owner, true));
    assert_eq!(changed.unwrap().role, AccessRole::Owner);
    assert_eq!(signed.write().query["sendNotifications"], "true");
    wait(engine.remove_sharing_rule(&id, &rules[0].id)).unwrap();
    let left = wait(engine.sharing_rules(&id)).unwrap();
    assert!(left.len() == 3 && left.iter().all(|one| one.grantee != ann));
}

#[test]
fn a_calendar_the_user_does_not_own_cannot_be_shared() {
    let signed = signed_in();
    signed
        .fake
        .add_calendar(SUB, TEAM, "Team", "writer", json!({}));
    signed.sync();
    signed.fake.take_seen();
    assert!(wait(signed.engine.sharing_rules(&signed.id(TEAM))).is_err());
    assert!(signed.fake.take_seen().is_empty());
}

/// Remembers what it was told, in order.
#[derive(Default)]
struct Server(Mutex<Vec<(String, String, bool)>>);

impl NoticeServer for Server {
    fn address(&self) -> String {
        "https://alerts.example.com/v1/google/notifications".to_string()
    }

    fn register<'a>(&'a self, channel: &'a NewChannel) -> BoxFuture<'a, daze_core::Result<()>> {
        let known = (
            channel.id.clone(),
            channel.token.clone(),
            channel.expires_at.is_some(),
        );
        self.0.lock().unwrap().push(known);
        Box::pin(async { Ok(()) })
    }
}

#[test]
fn a_channel_is_registered_first_renewed_before_it_ends_and_stopped() {
    let signed = signed_in();
    let id = signed.id(ME);
    // Nothing in the engine uses channels yet, so this goes to the provider itself.
    let now = signed.now.clone();
    let google = GoogleProvider::new(
        std::sync::Arc::new(Store::open(signed.folder.database()).unwrap()),
        signed.secrets.clone(),
        std::sync::Arc::new(move || *now.lock().unwrap()),
        signed.fake.endpoints(),
        Default::default(),
    );
    google.auth.set_client_id(super::CLIENT_ID).unwrap();
    let calendar = signed.calendar(&id);
    let server = Server::default();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let watch = || runtime.block_on(google.watch(&calendar, &server)).unwrap();

    assert_eq!(watch(), at("2027-01-08T12:00:00Z"));
    let first = signed.fake.channels().remove(0);
    {
        let known = server.0.lock().unwrap();
        assert_eq!(known.len(), 2);
        assert!(
            !known[0].2 && known[1].2,
            "before Google is asked, and after"
        );
        assert_eq!(
            (&json!(known[0].0), &json!(known[0].1)),
            (&first["id"], &first["token"])
        );
        // The alert server refuses any other form, and would then drop every notice.
        assert!(
            known[0].0.len() == 32
                && known[0]
                    .0
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{}",
            known[0].0
        );
    }
    later(&signed, 60 * 24 * 3);
    watch();
    let still = signed.fake.channels();
    assert_eq!(still, std::slice::from_ref(&first), "it is good for days");
    later(&signed, 60 * 24 * 3 + 60);
    watch();
    let channels = signed.fake.channels();
    assert_eq!(channels.len(), 1, "the old one is stopped");
    assert_ne!(channels[0]["id"], first["id"]);
    runtime.block_on(google.unwatch(&calendar)).unwrap();
    assert!(signed.fake.channels().is_empty());
}
