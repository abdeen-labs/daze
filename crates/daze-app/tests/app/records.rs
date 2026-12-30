use daze_app::{Attention, Phase};
use daze_core::engine::{CalendarPatch, ChangeSet};
use daze_core::model::*;
use daze_core::recur::EditScope;
use daze_core::store::StoreTransaction;
use daze_crypto::RecordKind;
use daze_sync::kinds::{LocalEvent, SyncRecord};
use daze_sync::{Result, State, records};
use serde::{Deserialize, Serialize};

use crate::common::*;
use crate::engine_support::*;

/// Sync's state in the engine's database, for writing what the app never would.
pub struct Raw<'a>(pub &'a StoreTransaction<'a>);

impl State for Raw<'_> {
    fn get(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.0.state(space, key)?)
    }

    fn list(&self, space: &str) -> Result<Vec<(String, Vec<u8>)>> {
        Ok(self.0.states(space)?)
    }

    fn put(&self, space: &str, key: &str, value: &[u8]) -> Result<()> {
        Ok(self.0.put_state(space, key, value)?)
    }

    fn delete(&self, space: &str, key: &str) -> Result<()> {
        Ok(self.0.delete_state(space, key)?)
    }

    fn clear(&self) -> Result<()> {
        Ok(self.0.clear_state()?)
    }
}

/// Under the ID of an event, but none.
#[derive(Serialize, Deserialize)]
struct NoEvent {
    id: String,
    title: u8,
}

impl SyncRecord for NoEvent {
    const KIND: RecordKind = LocalEvent::KIND;

    fn key(&self) -> String {
        self.id.clone()
    }
}

fn damage(device: &Device, id: &EventId) {
    let bad = NoEvent {
        id: id.to_string(),
        title: 1,
    };
    let done: Result<()> = device.engine.transaction(|tx| {
        records::put(&Raw(tx), &bad)?;
        Ok(((), ChangeSet::default()))
    });
    done.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_record_stops_neither_the_others_nor_the_alarm() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let time = timed("2027-01-05T10:00", "2027-01-05T11:00");
    let old = phone.add("Before", time);
    phone.sync().await;
    mac.sync().await;
    damage(&phone, &old);
    phone.add("After", timed("2027-01-06T10:00", "2027-01-06T11:00"));
    phone.sync().await;
    server.replace_list(vec![1; 300], 99).await;
    mac.wire.requests.lock().unwrap().clear();
    mac.sync().await;
    assert_eq!(mac.attention(), [Attention::DeviceListAlarm]);
    // What it had stays as it was, and isn't uploaded over the damage by itself.
    let both = ["2027-01-05T10:00 Before", "2027-01-06T10:00 After"];
    assert_eq!(mac.list("2027-01-05", "2027-01-07"), both);
    let uploads = |device: &Device| {
        let requests = device.wire.requests.lock().unwrap();
        requests
            .iter()
            .filter(|one| *one == "POST /v1/records")
            .count()
    };
    assert_eq!(uploads(&mac), 0);

    // An edit repairs it for everyone.
    let there = mac.find("2027-01-05T10:00");
    let mut draft = mac
        .engine
        .draft_for_editing(&there.event_id, &there.key)
        .unwrap();
    draft.title = "Repaired".into();
    mac.engine.save_event(&draft, EditScope::AllEvents).unwrap();
    mac.sync().await;
    phone.sync().await;
    for device in [&mac, &phone] {
        let shown = device.list("2027-01-05", "2027-01-06");
        assert_eq!(shown, ["2027-01-05T10:00 Repaired"]);
    }
}

fn rule(name: &str, calendars: Option<Vec<CalendarId>>, minutes: u32) -> AlertRule {
    AlertRule {
        id: RuleId(String::new()),
        name: name.into(),
        enabled: true,
        priority: 0,
        calendars,
        conditions: vec![],
        action: RuleAction::Replace,
        alerts: vec![before(minutes)],
    }
}

fn names(device: &Device) -> Vec<String> {
    let calendars = device.engine.calendars().unwrap();
    calendars
        .into_iter()
        .map(|calendar| calendar.name)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_made_on_one_device_appears_on_the_other() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let calendar = mac
        .engine
        .create_local_calendar("Family", "#AA3355")
        .unwrap();
    let mut draft = mac.draft("Dinner", timed("2027-01-05T18:00", "2027-01-05T19:00"));
    draft.calendar_id = calendar.id.clone();
    draft.repeat = weekly();
    let series = mac.engine.save_event(&draft, EditScope::AllEvents).unwrap();
    let second = mac.find("2027-01-12T18:00");
    mac.engine
        .shift_occurrence(&series, &second.key, 60, 60, EditScope::ThisEvent)
        .unwrap();
    mac.engine
        .save_alert_rule(rule("Early", Some(vec![calendar.id.clone()]), 45))
        .unwrap();
    mac.sync().await;
    phone.sync().await;

    assert_eq!(phone.calendar(&calendar.id).color, "#AA3355");
    assert_eq!(
        phone.list("2027-01-01", "2027-01-20"),
        [
            "2027-01-05T18:00 Dinner",
            "2027-01-12T19:00 Dinner",
            "2027-01-19T18:00 Dinner"
        ]
    );
    assert_eq!(
        phone.due("2027-01-06T00:00:00Z")[0].fire_at,
        at("2027-01-05T22:15:00Z"),
        "the rule applies to the calendar there too"
    );

    // And back, including that something is gone.
    let first = phone.find("2027-01-05T18:00");
    phone
        .engine
        .delete_event(&first.event_id, &first.key, EditScope::ThisEvent)
        .unwrap();
    phone
        .engine
        .update_calendar(
            &calendar.id,
            &CalendarPatch {
                name: Some("Us".into()),
                visible: None,
                color: Some("#112233".into()),
            },
        )
        .unwrap();
    let rules = phone.engine.alert_settings().unwrap().rules;
    phone.engine.delete_alert_rule(&rules[0].id).unwrap();
    phone.sync().await;
    mac.sync().await;
    assert_eq!(
        mac.list("2027-01-01", "2027-01-20"),
        ["2027-01-12T19:00 Dinner", "2027-01-19T18:00 Dinner"]
    );
    assert_eq!(mac.calendar(&calendar.id).name, "Us");
    assert_eq!(mac.calendar(&calendar.id).color, "#112233");
    assert!(mac.engine.alert_settings().unwrap().rules.is_empty());

    mac.engine.delete_calendar(&calendar.id).unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(names(&phone), ["Personal"]);
    assert!(phone.show("2027-01-01", "2027-02-01").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_there_before_the_account_is_combined() {
    let server = Server::start().await;
    let mac = server.mac();
    mac.add("On the Mac", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.engine.save_alert_rule(rule("Mac's", None, 5)).unwrap();
    mac.create_account(&server).await;

    // This one has nothing in its first calendar, so there is no reason to keep it.
    let empty = server.phone();
    empty.join(&mac).await;
    assert_eq!(names(&empty), ["Personal"]);
    assert_eq!(empty.app.sync_status().phase, Phase::Member);

    let used = server.phone();
    used.add(
        "On the phone",
        timed("2027-01-05T12:00", "2027-01-05T13:00"),
    );
    used.join(&mac).await;
    empty.sync().await;
    for device in [&mac, &empty, &used] {
        assert_eq!(
            device.list("2027-01-05", "2027-01-06"),
            [
                "2027-01-05T10:00 On the Mac",
                "2027-01-05T12:00 On the phone"
            ]
        );
        assert_eq!(names(device), ["Personal", "Personal"]);
        assert_eq!(device.engine.alert_settings().unwrap().rules.len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_made_at_the_same_time_converge() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let id = mac.add_weekly("Lunch", timed("2027-01-05T12:00", "2027-01-05T13:00"));
    mac.sync().await;
    phone.sync().await;

    let edit = |device: &Device, day: &str, scope: EditScope, title: Option<&str>, place: &str| {
        let key = device.find(day).key;
        let mut draft = device.engine.draft_for_editing(&id, &key).unwrap();
        if let Some(title) = title {
            draft.title = title.into();
        }
        draft.location = Some(place.into()).filter(|place: &String| !place.is_empty());
        device.engine.save_event(&draft, scope).unwrap();
    };
    // Different fields of the series, and the same occurrence on both.
    edit(
        &mac,
        "2027-01-05T12:00",
        EditScope::AllEvents,
        Some("Long lunch"),
        "",
    );
    edit(
        &phone,
        "2027-01-05T12:00",
        EditScope::AllEvents,
        None,
        "Cafe",
    );
    mac.sync().await;
    phone.sync().await;
    mac.sync().await;
    edit(
        &mac,
        "2027-01-12T12:00",
        EditScope::ThisEvent,
        Some("Mac's"),
        "Cafe",
    );
    edit(
        &phone,
        "2027-01-12T12:00",
        EditScope::ThisEvent,
        Some("Phone's"),
        "Cafe",
    );
    phone.sync().await;
    mac.sync().await;
    phone.sync().await;

    let seen = |device: &Device| {
        let of = |day| {
            let one = device.find(day);
            let draft = device.engine.draft_for_editing(&one.event_id, &one.key);
            (one.title, draft.unwrap().location)
        };
        [of("2027-01-05T12:00"), of("2027-01-12T12:00")]
    };
    assert_eq!(seen(&mac)[0], ("Long lunch".into(), Some("Cafe".into())));
    assert_eq!(seen(&mac), seen(&phone));
    assert_eq!(mac.show("2027-01-12", "2027-01-13").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_keeps_calendars_that_only_another_device_has() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.fetcher
        .feed("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nEND:VCALENDAR\r\n");
    let feed = tokio::task::block_in_place(|| mac.subscribe(Some("Feed"))).unwrap();
    let own = mac.personal();
    let id = mac
        .engine
        .save_alert_rule(rule("Both", Some(vec![own.clone(), feed.id.clone()]), 5))
        .unwrap();
    mac.sync().await;
    phone.sync().await;

    let mut there = phone.engine.alert_settings().unwrap().rules.remove(0);
    assert_eq!(there.calendars, Some(vec![own.clone()]));
    there.name = "Renamed".into();
    phone.engine.save_alert_rule(there).unwrap();
    phone.sync().await;
    mac.sync().await;
    let rule = mac.engine.alert_settings().unwrap().rules.remove(0);
    assert_eq!((rule.id, rule.name.as_str()), (id, "Renamed"));
    let mut calendars = rule.calendars.unwrap();
    calendars.sort();
    let mut both = vec![own, feed.id];
    both.sort();
    assert_eq!(calendars, both);

    // Once the phone follows the feed too, the rule finds it under its own ID.
    phone
        .fetcher
        .feed("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nEND:VCALENDAR\r\n");
    let feed = tokio::task::block_in_place(|| phone.subscribe(Some("Feed"))).unwrap();
    phone.sync().await;
    let rule = phone.engine.alert_settings().unwrap().rules.remove(0);
    assert!(rule.calendars.unwrap().contains(&feed.id));
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_made_offline_arrive_later() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.go_offline(true);
    mac.add(
        "Written on a plane",
        timed("2027-01-05T10:00", "2027-01-05T11:00"),
    );
    assert!(mac.app.sync_now().await.is_err());
    assert_eq!(
        mac.app.sync_status().trouble,
        Some(daze_app::Trouble::Offline)
    );
    mac.go_offline(false);
    mac.sync().await;
    assert_eq!(mac.app.sync_status().trouble, None);
    phone.sync().await;
    assert_eq!(phone.show("2027-01-05", "2027-01-06").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_are_synced_without_being_asked() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = Device::new(&server, daze_sync::ThisDevice::Mac, Bench::new(), true);
    second.join(&phone).await;
    second.add("By itself", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        mac.sync().await;
        if !mac.show("2027-01-05", "2027-01-06").is_empty() {
            return;
        }
    }
    panic!("the change never arrived");
}

const EMPTY_FEED: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nEND:VCALENDAR\r\n";

#[tokio::test(flavor = "multi_thread")]
async fn the_default_length_and_calendar_are_shared() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let family = mac
        .engine
        .create_local_calendar("Family", "#AA3355")
        .unwrap();
    mac.engine.set_default_event_minutes(45).unwrap();
    mac.engine.set_default_calendar(Some(&family.id)).unwrap();
    mac.sync().await;
    phone.sync().await;
    let settings = phone.engine.app_settings().unwrap();
    assert_eq!(settings.default_event_minutes, 45);
    assert_eq!(settings.default_calendar, Some(family.id));
    assert!(settings.default_calendar_is_chosen);

    // Changed on both at once, each its own.
    phone.engine.set_default_calendar(None).unwrap();
    mac.engine.set_default_event_minutes(30).unwrap();
    for device in [&phone, &mac, &phone] {
        device.sync().await;
    }
    for device in [&mac, &phone] {
        let settings = device.engine.app_settings().unwrap();
        assert_eq!(settings.default_event_minutes, 30);
        assert!(!settings.default_calendar_is_chosen);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_from_before_the_account_are_shared_and_the_accounts_come_first() {
    let server = Server::start().await;
    let mac = server.mac();
    mac.engine.set_default_event_minutes(45).unwrap();
    mac.create_account(&server).await;
    let phone = server.phone();
    phone.engine.set_default_event_minutes(15).unwrap();
    phone.join(&mac).await;
    for device in [&mac, &phone] {
        let settings = device.engine.app_settings().unwrap();
        assert_eq!(settings.default_event_minutes, 45);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_name_of_a_subscribed_calendar_is_shared() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let mut ids = Vec::new();
    for device in [&mac, &phone] {
        device.fetcher.feed(EMPTY_FEED);
        let feed = tokio::task::block_in_place(|| device.subscribe(Some("Feed"))).unwrap();
        device.sync().await;
        ids.push(feed.id);
    }
    let renamed = CalendarPatch {
        name: Some("Matches".into()),
        ..CalendarPatch::default()
    };
    phone.engine.update_calendar(&ids[1], &renamed).unwrap();
    phone.sync().await;
    mac.sync().await;
    assert_eq!(mac.calendar(&ids[0]).name, "Matches");
}
