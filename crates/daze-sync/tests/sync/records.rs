//! Record synchronization, conflict merging, and tamper-resistance tests.

use std::sync::atomic::Ordering;

use daze_core::model::{
    AlertDefaults, AlertSpec, CalendarId, Event, EventTime, RuleAction, RuleId,
};
use daze_crypto::{RecordContent, RecordId, os_random};
use daze_sync::kinds::{
    AlertSettings, CalendarPreferences, LocalCalendar, LocalEvent, RuleRecord, SyncRecord,
};
use daze_sync::*;
use serde::{Deserialize, Serialize};

use crate::common::*;

pub fn rule(id: &str, name: &str) -> RuleRecord {
    RuleRecord {
        id: RuleId(id.into()),
        name: name.into(),
        enabled: true,
        priority: 0,
        calendars: Some(vec![WORK.into()]),
        conditions: vec![],
        action: RuleAction::Add,
        alerts: vec![AlertSpec::Before { minutes: 10 }],
    }
}

fn name(device: &Device, id: &str) -> Option<String> {
    let shown: Option<RuleRecord> = device.shown(id);
    // Confirm host-visible state matches sync record storage.
    let stored: Option<RuleRecord> = device.state(|state| records::get(state, id)).unwrap();
    assert_eq!(shown, stored);
    shown.map(|rule| rule.name)
}

async fn sync_all(devices: &[&Device]) {
    for _ in 0..2 {
        for device in devices {
            device.sync().await;
        }
    }
}

fn posts(device: &Device) -> usize {
    let log = device.wire.log.lock().unwrap();
    log.iter()
        .filter(|line| *line == "POST /v1/records")
        .count()
}

#[tokio::test]
async fn every_kind_of_record_reaches_the_other_device() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let calendar = LocalCalendar {
        id: CalendarId("local-1".into()),
        name: "Garden".into(),
    };
    let time = EventTime::AllDay {
        start: "2027-03-14".parse().unwrap(),
        end: "2027-03-15".parse().unwrap(),
    };
    let mut event = Event::new(calendar.id.clone(), "Sow tomatoes", time);
    event.raw = Some("{\"kept\":1}".into());
    let event = LocalEvent(event);
    let settings = AlertSettings {
        defaults: AlertDefaults {
            timed: vec![AlertSpec::Before { minutes: 5 }],
            all_day: vec![],
        },
    };
    let preferences = CalendarPreferences {
        calendar: WORK.into(),
        name: None,
        color: Some("#336699".into()),
        visible: false,
        sort_order: 3,
        default_alerts: None,
        muted: false,
    };
    let alerts = kinds::EventAlertsRecord {
        calendar: WORK.into(),
        uid: "standup".into(),
        occurrence: None,
        alerts: vec![],
    };
    mac.save(&calendar);
    mac.save(&event);
    mac.save(&settings);
    mac.save(&preferences);
    mac.save(&alerts);
    mac.sync().await;
    phone.sync().await;
    assert_eq!(phone.shown(&calendar.key()), Some(calendar));
    assert_eq!(phone.shown(&event.key()), Some(event));
    assert_eq!(phone.shown(&settings.key()), Some(settings));
    assert_eq!(phone.shown(&preferences.key()), Some(preferences));
    assert_eq!(phone.shown(&alerts.key()), Some(alerts));
}

#[tokio::test]
async fn edits_made_offline_on_both_devices_are_both_kept() {
    let server = Server::start().await;
    let (mut mac, phone) = server.mac_and_phone().await;
    mac.save(&rule("r1", "Meetings"));
    sync_all(&[&mac, &phone]).await;

    mac.wire.offline.store(true, Ordering::SeqCst);
    mac.save(&rule("r1", "Work meetings"));
    let error = mac.client.sync(&*mac.data).await.unwrap_err();
    assert_eq!(error, Error::Offline);
    // Restart the app while still offline.
    mac.restart();
    phone.save(&RuleRecord {
        enabled: false,
        ..rule("r1", "Meetings")
    });
    phone.sync().await;
    mac.wire.repair();
    sync_all(&[&mac, &phone]).await;
    for device in [&mac, &phone] {
        let merged: RuleRecord = device.shown("r1").unwrap();
        assert_eq!((&*merged.name, merged.enabled), ("Work meetings", false));
    }
}

#[tokio::test]
async fn both_devices_end_up_with_the_same_name() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&rule("r1", "Meetings"));
    sync_all(&[&mac, &phone]).await;
    mac.save(&rule("r1", "From the Mac"));
    phone.save(&rule("r1", "From the phone"));
    // Simulate a concurrent upload from the phone between the Mac's pull and push.
    let other = phone.clone();
    mac.wire.before("POST", "/v1/records", async move {
        other.sync().await;
    });
    assert_eq!(mac.sync().await.waiting, 0);
    phone.sync().await;
    // The Mac's write wins as the later write.
    assert_eq!(name(&mac, "r1").unwrap(), "From the Mac");
    assert_eq!(name(&phone, "r1").unwrap(), "From the Mac");
}

#[tokio::test]
async fn deleting_reaches_the_others_but_loses_to_an_edit() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&rule("gone", "Old"));
    mac.save(&rule("edited", "Old"));
    sync_all(&[&mac, &phone]).await;
    mac.delete::<RuleRecord>("gone");
    mac.delete::<RuleRecord>("edited");
    phone.save(&rule("edited", "New"));
    sync_all(&[&mac, &phone]).await;
    for device in [&mac, &phone] {
        assert_eq!(name(device, "gone"), None);
        assert_eq!(name(device, "edited").unwrap(), "New");
    }
    // A record created and deleted locally before ever uploading sends no request.
    let before = posts(&mac);
    mac.save(&rule("brief", "Oops"));
    mac.delete::<RuleRecord>("brief");
    assert_eq!(mac.sync().await.waiting, 0);
    assert_eq!(posts(&mac), before);
}

/// Verifies that a record upload whose response was lost is not re-applied after another device
/// subsequently reverts it.
#[tokio::test]
async fn a_change_whose_answer_was_lost_isnt_made_twice() {
    let server = Server::start().await;
    let (mut mac, phone) = server.mac_and_phone().await;
    mac.save(&rule("r1", "Meetings"));
    sync_all(&[&mac, &phone]).await;

    mac.save(&rule("r1", "Renamed"));
    // Account refresh, device list, and change pull precede the record upload.
    mac.wire.cut_after(4, Fault::AnswerLost);
    mac.client.sync(&*mac.data).await.unwrap_err();
    phone.sync().await;
    assert_eq!(name(&phone, "r1").unwrap(), "Renamed");
    phone.save(&rule("r1", "Meetings"));
    phone.sync().await;

    mac.restart();
    mac.wire.repair();
    sync_all(&[&mac, &phone]).await;
    assert_eq!(name(&mac, "r1").unwrap(), "Meetings");
    assert_eq!(name(&phone, "r1").unwrap(), "Meetings");
}

#[tokio::test]
async fn an_edit_during_the_upload_of_an_earlier_one_goes_out_too() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&rule("r1", "First"));
    let same = mac.clone();
    mac.wire.before("POST", "/v1/records", async move {
        same.save(&rule("r1", "Second"));
    });
    assert_eq!(mac.sync().await.waiting, 0);
    phone.sync().await;
    assert_eq!(name(&phone, "r1").unwrap(), "Second");
}

/// Verifies that a record batch returning `TooLarge` due to conflict payloads is split and
/// retried.
#[tokio::test]
async fn a_batch_with_too_many_conflicts_is_sent_in_parts() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let long = "n".repeat(200_000);
    let ids: Vec<String> = (0..30).map(|number| format!("r{number}")).collect();
    for id in &ids {
        phone.save(&rule(id, &format!("phone {long}")));
        mac.save(&rule(id, "mac"));
    }
    let other = phone.clone();
    mac.wire.before("POST", "/v1/records", async move {
        other.sync().await;
    });
    assert_eq!(mac.sync().await.waiting, 0);
    // Initial rejected batch, split retries, and merged uploads.
    assert!(posts(&mac) >= 4, "{} uploads", posts(&mac));
    phone.sync().await;
    for id in &ids {
        assert_eq!(name(&mac, id), name(&phone, id));
        assert_eq!(name(&mac, id).unwrap(), "mac");
    }
}

#[tokio::test]
async fn more_records_than_fit_a_request_or_a_page_all_arrive() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    for number in 0..620 {
        mac.save(&rule(&format!("r{number}"), "Small"));
    }
    let long = "n".repeat(200_000);
    for number in 0..30 {
        mac.save(&rule(&format!("big{number}"), &long));
    }
    assert_eq!(mac.sync().await.waiting, 0);
    phone.sync().await;
    let rules: Vec<RuleRecord> = phone.state(|state| records::list(state)).unwrap();
    assert_eq!(rules.len(), 650);
    let one_too_long = rule("r", &"n".repeat(270_000));
    let refused = mac.state(|state| records::put(state, &one_too_long));
    assert_eq!(refused.unwrap_err(), Error::TooLarge);
}

/// Simulates a rule schema written by a newer version of Daze.
#[derive(Serialize, Deserialize)]
struct RuleWithMore<const VERSION: u64> {
    #[serde(flatten)]
    rule: RuleRecord,
    sound: Option<String>,
}

impl<const N: u64> SyncRecord for RuleWithMore<N> {
    const KIND: RecordKind = RecordKind::RULE;
    const VERSION: u64 = N;

    fn key(&self) -> String {
        self.rule.key()
    }
}

#[tokio::test]
async fn an_older_version_of_daze_doesnt_damage_what_it_cant_read() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&RuleWithMore::<1> {
        rule: rule("more", "Meetings"),
        sound: Some("Chime".into()),
    });
    mac.save(&RuleWithMore::<2> {
        rule: rule("different", "Meetings"),
        sound: None,
    });
    mac.sync().await;
    phone.sync().await;

    // Unknown fields are preserved across edits by older clients.
    phone.save(&rule("more", "Renamed"));
    sync_all(&[&phone, &mac]).await;
    let more: RuleWithMore<1> = mac.shown("more").unwrap();
    assert_eq!(more.rule.name, "Renamed");
    assert_eq!(more.sound.unwrap(), "Chime");

    // Records requiring a newer schema version cannot be edited by older clients.
    let edit = phone.state(|state| records::put(state, &rule("different", "Renamed")));
    assert_eq!(edit.unwrap_err(), Error::NeedsUpdate);
    let readable: Vec<RuleRecord> = phone.state(|state| records::list(state)).unwrap();
    assert_eq!(readable.len(), 1);
}

/// Verifies that a single corrupted record does not prevent other records from syncing.
#[tokio::test]
async fn a_damaged_record_doesnt_stop_the_rest() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&rule("r1", "First"));
    mac.sync().await;
    sqlx::query(
        "UPDATE records SET sealed = set_byte(sealed, 40, (get_byte(sealed, 40) + 1) % 256)
         WHERE change_seq = (SELECT max(change_seq) FROM records)",
    )
    .execute(&server.db.pool)
    .await
    .unwrap();
    mac.save(&rule("r2", "Second"));
    mac.sync().await;
    phone.sync().await;
    assert_eq!(name(&phone, "r2").unwrap(), "Second");
    assert_eq!(phone.shown::<RuleRecord>("r1"), None);
}

/// Verifies convergence across three devices making concurrent edits under frequent network
/// faults.
#[tokio::test]
async fn devices_agree_after_any_mixture_of_edits_and_accidents() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.add_mac(&phone, "Second Mac").await;
    let devices = [&mac, &phone, &second];
    let mut seed = 7u64;
    let mut random = |below: u64| {
        // Deterministic LCG for reproducible fault injection.
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % below
    };
    for step in 0..150 {
        let device = devices[random(3) as usize];
        let id = format!("r{}", random(4));
        match random(6) {
            0 => device.delete::<RuleRecord>(&id),
            1..=3 => device.save(&rule(&id, &format!("Name {step}"))),
            _ => {
                let fault = [Fault::Dropped, Fault::AnswerLost][random(2) as usize];
                device.wire.cut_after(1 + random(6) as usize, fault);
                let _ = device.client.sync(&*device.data).await;
                device.wire.repair();
            }
        }
    }
    // Verify convergence and that a final write propagates to all devices.
    sync_all(&devices).await;
    mac.save(&rule("r0", "The end"));
    sync_all(&devices).await;
    for number in 0..4 {
        let id = format!("r{number}");
        assert_eq!(name(&mac, &id), name(&phone, &id));
        assert_eq!(name(&mac, &id), name(&second, &id));
    }
    assert_eq!(name(&second, "r0").unwrap(), "The end");
}

async fn record(server: &Server, id: RecordId) -> (Vec<u8>, i64) {
    sqlx::query_as("SELECT sealed, version FROM records WHERE record_id = $1")
        .bind(id.as_bytes().as_slice())
        .fetch_one(&server.db.pool)
        .await
        .unwrap()
}

async fn set_record(server: &Server, id: RecordId, sealed: &[u8], version: i64) {
    sqlx::query("UPDATE records SET sealed = $2, version = $3 WHERE record_id = $1")
        .bind(id.as_bytes().as_slice())
        .bind(sealed)
        .bind(version)
        .execute(&server.db.pool)
        .await
        .unwrap();
}

/// Verifies that an unauthenticated server payload never causes a device to overwrite a
/// concurrent peer edit.
#[tokio::test]
async fn a_record_that_isnt_from_the_account_never_makes_a_device_overwrite_an_edit() {
    for ahead in [0, 7] {
        let server = Server::start().await;
        let (mac, phone) = server.mac_and_phone().await;
        mac.save(&rule("r1", "First"));
        sync_all(&[&mac, &phone]).await;
        phone.save(&rule("r1", "Renamed"));
        phone.sync().await;
        let id = mac.account_key().id_key().record_id(RecordKind::RULE, "r1");
        let (genuine, version) = record(&server, id).await;
        // Test both truncated bytes (shorter than a header) and full-length invalid bytes.
        for garbage in [vec![1; 3], vec![1; 300]] {
            set_record(&server, id, &garbage, version + ahead).await;
            mac.save(&RuleRecord {
                enabled: false,
                ..rule("r1", "First")
            });
            let other = format!("r{}", garbage.len());
            mac.save(&rule(&other, "Another"));
            let report = mac.sync().await;
            assert_eq!((report.unreadable, report.waiting), (1, 1));
            // Other records continue syncing, and the server slot is not blindly overwritten.
            phone.sync().await;
            assert_eq!(name(&phone, &other).unwrap(), "Another");
            assert_eq!(record(&server, id).await, (garbage, version + ahead));
        }

        set_record(&server, id, &genuine, version).await;
        let report = mac.sync().await;
        assert_eq!((report.unreadable, report.waiting), (0, 0));
        phone.sync().await;
        for device in [&mac, &phone] {
            let shown: RuleRecord = device.shown("r1").unwrap();
            assert_eq!((shown.name.as_str(), shown.enabled), ("Renamed", false));
        }
    }
}

/// Verifies that an authenticated but misplaced record can be overwritten by a subsequent edit.
#[tokio::test]
async fn a_record_that_makes_no_sense_is_replaced_by_the_next_change() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&rule("r1", "First"));
    sync_all(&[&mac, &phone]).await;
    let key = mac.account_key();
    let id = key.id_key().record_id(RecordKind::RULE, "r1");
    let misplaced = RecordContent {
        kind: RecordKind::RULE,
        key: "r2".into(),
        body: None,
    };
    let record_key = key.record_key();
    let sealed = record_key.seal(id, 2, &misplaced, &mut os_random());
    set_record(&server, id, &sealed.unwrap(), 2).await;
    mac.save(&rule("r1", "Replaced"));
    let report = mac.sync().await;
    assert_eq!((report.unreadable, report.waiting), (0, 0));
    phone.sync().await;
    assert_eq!(name(&phone, "r1").unwrap(), "Replaced");
}

/// Verifies that an authenticated record with a malformed envelope does not permanently block
/// updates.
#[tokio::test]
async fn an_edit_replaces_a_record_with_a_damaged_envelope() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&rule("r1", "First"));
    sync_all(&[&mac, &phone]).await;
    let key = mac.account_key();
    let id = key.id_key().record_id(RecordKind::RULE, "r1");
    let damaged = RecordContent {
        kind: RecordKind::RULE,
        key: "r1".into(),
        body: Some(b"{}".to_vec()),
    };
    let sealed = key.record_key().seal(id, 2, &damaged, &mut os_random());
    set_record(&server, id, &sealed.unwrap(), 2).await;
    mac.sync().await;
    assert_eq!(name(&mac, "r1").unwrap(), "First");
    mac.save(&rule("r1", "Replaced"));
    assert_eq!(mac.sync().await.waiting, 0);
    phone.sync().await;
    assert_eq!(name(&phone, "r1").unwrap(), "Replaced");
}
