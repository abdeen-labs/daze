//! Multi-device sync tests for calendar mirroring rules and copies.

use std::sync::Arc;

use daze_core::engine::{MirroringDraft, MirroringRuleItem, MirroringWait};
use daze_core::model::*;
use daze_sync::ThisDevice;

use crate::common::*;
use crate::engine_support::system::*;
use crate::engine_support::*;

const TUESDAY: &str = "2027-01-05T10:00";

fn add_rule(device: &Device, source: &CalendarId, destination: &CalendarId) -> MirroringRuleId {
    let rule = MirroringDraft {
        id: None,
        name: None,
        enabled: true,
        source: source.clone(),
        destination: destination.clone(),
        options: MirroringOptions::default(),
        synced: true,
    };
    device.engine.set_shows_mirrored_copies(true).unwrap();
    device.engine.save_mirroring_rule(&rule).unwrap()
}

fn rules(device: &Device) -> Vec<MirroringRuleItem> {
    device.engine.mirroring_rules().unwrap()
}

fn shown_in(device: &Device, calendar: &CalendarId) -> Vec<String> {
    let mut shown = device.show("2027-01-01", "2027-02-01");
    shown.retain(|one| one.calendar_id == *calendar);
    shown
        .iter()
        .map(|one| format!("{} {}", local(one.start, NEW_YORK), one.title))
        .collect()
}

async fn mirror(device: &Device) {
    device.sync().await;
    device.engine.run_mirroring().await.unwrap();
    device.sync().await;
}

/// Sets up a Mac and iPhone sharing a mirroring rule from "Personal" to "Shared".
async fn pair(server: &Server) -> (Device, Device, CalendarId, CalendarId) {
    let (mac, phone) = server.mac_and_phone().await;
    let shared = mac.engine.create_local_calendar("Shared", "#336699");
    let (personal, shared) = (mac.personal(), shared.unwrap().id);
    add_rule(&mac, &personal, &shared);
    mac.sync().await;
    phone.sync().await;
    phone.engine.set_shows_mirrored_copies(true).unwrap();
    (mac, phone, personal, shared)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_made_on_one_device_runs_on_both_without_doubling() {
    let server = Server::start().await;
    let (mac, phone, personal, shared) = pair(&server).await;
    let rule = rules(&phone).remove(0).rule;
    assert_eq!(rule, rules(&mac).remove(0).rule);
    assert_eq!(rule.source.id, Some(personal));

    mac.add_weekly("Standup", timed(TUESDAY, "2027-01-05T11:00"));
    mac.sync().await;
    phone.sync().await;
    let alerts = server.schedule().await;
    // Run mirroring on both devices concurrently before syncing so both create copies.
    mac.engine.run_mirroring().await.unwrap();
    phone.engine.run_mirroring().await.unwrap();
    for _ in 0..3 {
        mirror(&mac).await;
        mirror(&phone).await;
    }
    let copies = shown_in(&mac, &shared);
    assert_eq!(copies.len(), 4);
    assert_eq!(copies[0], "2027-01-05T10:00 Busy");
    assert_eq!(shown_in(&phone, &shared), copies);
    // Steady-state mirroring should produce no record uploads.
    for device in [&mac, &phone] {
        device.wire.requests.lock().unwrap().clear();
        mirror(device).await;
        let requests = device.wire.requests.lock().unwrap();
        assert!(!requests.iter().any(|one| one == "POST /v1/records"));
    }
    assert!(
        phone
            .due("2027-01-06T00:00:00Z")
            .iter()
            .all(|a| a.title != "Busy")
    );
    assert_eq!(server.schedule().await, alerts);

    phone
        .engine
        .set_mirroring_rule_enabled(&rule.id, false)
        .unwrap();
    phone.sync().await;
    mac.sync().await;
    assert!(!rules(&mac)[0].rule.enabled);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_deleted_on_one_device_takes_or_leaves_its_copies_on_both() {
    for keep in [false, true] {
        let server = Server::start().await;
        let (mac, phone, _, shared) = pair(&server).await;
        mac.add_weekly("Standup", timed(TUESDAY, "2027-01-05T11:00"));
        mirror(&mac).await;
        mirror(&phone).await;
        let id = rules(&mac).remove(0).rule.id;
        phone.engine.delete_mirroring_rule(&id, keep).unwrap();
        for _ in 0..2 {
            mirror(&phone).await;
            mirror(&mac).await;
        }
        for device in [&mac, &phone] {
            assert!(rules(device).is_empty());
            let left = shown_in(device, &shared);
            assert_eq!(left.len(), if keep { 4 } else { 0 });
            if keep {
                let mut all = device.show("2027-01-12", "2027-01-13");
                all.retain(|one| one.calendar_id == shared);
                assert!(all[0].can_edit, "still marked as a copy");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_waits_on_a_device_without_its_calendar_and_keeps_it() {
    const FEED: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:a@x\r\n\
        DTSTAMP:20270101T000000Z\r\nDTSTART:20270105T150000Z\r\nDTEND:20270105T160000Z\r\n\
        SUMMARY:Flight\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let follow = |device: &Device| {
        // Queue enough responses for repeated syncs and alert planning fetches.
        for _ in 0..50 {
            device.fetcher.feed(FEED);
        }
        tokio::task::block_in_place(|| device.subscribe(Some("Trips"))).unwrap()
    };
    let feed = follow(&mac).id;
    let personal = mac.personal();
    let id = add_rule(&mac, &feed, &personal);
    mirror(&mac).await;
    mirror(&phone).await;

    let there = rules(&phone).remove(0);
    assert_eq!(
        (there.rule.source.id, there.rule.destination.id),
        (None, Some(personal.clone()))
    );
    let calendar = "Trips".to_string();
    assert_eq!(
        there.status.waiting,
        Some(MirroringWait::Missing { calendar })
    );
    phone.engine.set_shows_mirrored_copies(true).unwrap();
    assert_eq!(shown_in(&phone, &personal), ["2027-01-05T10:00 Busy"]);

    // Updating the rule on a device missing the source calendar preserves the Mac's source key.
    let mut options = there.rule.options;
    options.title = MirrorTitle::Text("Away".into());
    let change = MirroringDraft {
        id: Some(id),
        name: Some("Travel".into()),
        enabled: true,
        source: "".into(),
        destination: personal.clone(),
        options,
        synced: true,
    };
    phone.engine.save_mirroring_rule(&change).unwrap();
    phone.sync().await;
    mac.sync().await;
    mirror(&mac).await;
    let here = rules(&mac).remove(0);
    assert_eq!(
        (here.rule.source.id, here.status.waiting),
        (Some(feed), None)
    );
    assert_eq!(shown_in(&mac, &personal), ["2027-01-05T10:00 Away"]);

    let feed = follow(&phone).id;
    mirror(&phone).await;
    let there = rules(&phone).remove(0);
    assert_eq!(
        (there.rule.source.id, there.status.waiting),
        (Some(feed), None)
    );
}

fn device_with_icloud(server: &Server, kind: ThisDevice, id: &str) -> (Device, Arc<FakeSystem>) {
    let bench = Bench::new();
    let system = FakeSystem::new(vec![system_calendar(id, "Work")]);
    system.connect(&bench);
    (server.device(kind, bench), system)
}

fn live(device: &Device) -> CalendarId {
    let calendars = device.engine.calendars().unwrap();
    let found = calendars
        .iter()
        .find(|one| one.source == SourceKind::ICloud);
    found.unwrap().id.clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_devices_that_share_a_rule_make_one_copy_of_an_icloud_event() {
    let server = Server::start().await;
    // Each device assigns a distinct local identifier to the same iCloud calendar.
    let (mac, on_mac) = device_with_icloud(&server, ThisDevice::Mac, "a-work");
    mac.create_account(&server).await;
    let (phone, on_phone) = device_with_icloud(&server, ThisDevice::Iphone, "b-work");
    phone.join(&mac).await;
    let personal = mac.personal();
    add_rule(&mac, &live(&mac), &personal);
    mac.sync().await;
    phone.sync().await;
    for (system, calendar) in [(&on_mac, "a-work"), (&on_phone, "b-work")] {
        let end = "2027-01-05T11:00";
        system.add(system_event(calendar, "real", "Meeting", TUESDAY, end));
    }
    // Both devices mirror the event before syncing with each other.
    mac.engine.run_mirroring().await.unwrap();
    phone.engine.run_mirroring().await.unwrap();
    for device in [&mac, &phone, &mac] {
        mirror(device).await;
    }
    phone.engine.set_shows_mirrored_copies(true).unwrap();
    for device in [&mac, &phone] {
        assert_eq!(shown_in(device, &personal), ["2027-01-05T10:00 Busy"]);
    }
}

/// Updates the `synced` flag on the device's single mirroring rule.
fn set_synced(device: &Device, synced: bool) {
    let rule = rules(device).remove(0).rule;
    let change = MirroringDraft {
        id: Some(rule.id),
        name: rule.name,
        enabled: rule.enabled,
        source: "".into(),
        destination: "".into(),
        options: rule.options,
        synced,
    };
    device.engine.save_mirroring_rule(&change).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_can_be_kept_to_one_device_and_shared_again() {
    let server = Server::start().await;
    let (mac, phone, _, shared) = pair(&server).await;
    mac.add_weekly("Standup", timed(TUESDAY, "2027-01-05T11:00"));
    mirror(&mac).await;
    mirror(&phone).await;

    set_synced(&mac, false);
    mirror(&mac).await;
    mirror(&phone).await;
    assert!(rules(&phone).is_empty());
    assert_eq!(rules(&mac).len(), 1);
    // The local rule remains active on the Mac, and new copies still sync via the shared calendar.
    mac.add("Lunch", timed("2027-01-06T12:00", "2027-01-06T13:00"));
    mirror(&mac).await;
    phone.sync().await;
    assert_eq!(shown_in(&phone, &shared).len(), 5);

    // A newly joined device does not receive the local-only rule.
    let second = server.mac();
    second.join(&phone).await;
    assert!(rules(&second).is_empty());

    set_synced(&mac, true);
    mirror(&mac).await;
    mirror(&phone).await;
    assert_eq!(rules(&phone).remove(0).rule, rules(&mac).remove(0).rule);
    assert_eq!(shown_in(&phone, &shared).len(), 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_kept_to_one_device_survives_changes_made_elsewhere_at_the_same_time() {
    for delete in [false, true] {
        let server = Server::start().await;
        let (mac, phone, ..) = pair(&server).await;
        let id = rules(&phone).remove(0).rule.id;
        if delete {
            phone.engine.delete_mirroring_rule(&id, true).unwrap();
        } else {
            let turned_off = phone.engine.set_mirroring_rule_enabled(&id, false);
            turned_off.unwrap();
        }
        set_synced(&mac, false);
        phone.sync().await;
        mac.sync().await;
        let here = rules(&mac).remove(0).rule;
        assert!(here.enabled && !here.synced);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn separate_rules_on_two_devices_make_one_copy() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let shared = mac.engine.create_local_calendar("Shared", "#336699");
    let (personal, shared) = (mac.personal(), shared.unwrap().id);
    mac.sync().await;
    phone.sync().await;
    for device in [&mac, &phone] {
        add_rule(device, &personal, &shared);
        set_synced(device, false);
    }
    mac.add_weekly("Standup", timed(TUESDAY, "2027-01-05T11:00"));
    mac.sync().await;
    phone.sync().await;
    // Both devices mirror the series before syncing with each other.
    mac.engine.run_mirroring().await.unwrap();
    phone.engine.run_mirroring().await.unwrap();
    for _ in 0..3 {
        mirror(&mac).await;
        mirror(&phone).await;
    }
    for device in [&mac, &phone] {
        assert_eq!(rules(device).len(), 1);
        assert_eq!(shown_in(device, &shared).len(), 4);
        device.engine.set_shows_mirrored_copies(false).unwrap();
        assert!(shown_in(device, &shared).is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_follows_its_icloud_calendar_to_a_new_name() {
    let server = Server::start().await;
    let (mac, on_mac) = device_with_icloud(&server, ThisDevice::Mac, "a-work");
    mac.create_account(&server).await;
    let (phone, on_phone) = device_with_icloud(&server, ThisDevice::Iphone, "b-work");
    phone.join(&mac).await;
    for (system, calendar) in [(&on_mac, "a-work"), (&on_phone, "b-work")] {
        system.add(system_event(
            calendar,
            "real",
            "Meeting",
            TUESDAY,
            "2027-01-05T11:00",
        ));
    }
    add_rule(&mac, &live(&mac), &mac.personal());
    mirror(&mac).await;
    mirror(&phone).await;
    for (device, system) in [(&mac, &on_mac), (&phone, &on_phone)] {
        for calendar in system.contents().calendars.iter_mut().flatten() {
            calendar.title = "Job".into();
        }
        device.engine.system_calendars_changed().unwrap();
        mirror(&mac).await;
        mirror(&phone).await;
    }
    mirror(&mac).await;
    for device in [&mac, &phone] {
        let rule = rules(device).remove(0);
        assert_eq!(rule.rule.source.id, Some(live(device)));
        assert_eq!(rule.status.waiting, None);
    }
}
