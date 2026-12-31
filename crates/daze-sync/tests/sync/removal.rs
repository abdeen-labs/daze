//! Device removal, account key rotation, recovery key exposure, and crash-recovery tests.

use daze_crypto::{RecordContent, Rotation, VerifiedRoster, os_random};
use daze_sync::kinds::RuleRecord;
use daze_sync::*;

use crate::common::*;
use crate::pairing::{intruder, roster, set_roster};
use crate::records::rule;

pub async fn three(server: &Server) -> (Device, Device, Device) {
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.add_mac(&phone, "Second Mac").await;
    (mac, phone, second)
}

pub fn id(device: &Device) -> DeviceId {
    device.client.device_id().unwrap()
}

pub async fn remove(device: &Device, gone: &Device) {
    device.client.remove_device(id(gone), None).await.unwrap();
}

/// Returns true if a pending removal secret is still stored in Keychain.
fn is_unfinished(device: &Device) -> bool {
    device
        .secrets
        .keys()
        .contains(&custody::REMOVAL_SECRET.to_owned())
}

pub fn rule_name(device: &Device, id: &str) -> Option<String> {
    device.shown::<RuleRecord>(id).map(|rule| rule.name)
}

#[tokio::test]
async fn a_removed_device_is_out_and_the_rest_go_on_with_everything() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let plan = TestPlan::of(&[
        alert("now", "Standup", NOW),
        alert("later", "Review", NOW + 900),
    ]);
    second.save(&rule("r1", "Meetings"));
    second.sync().await;
    second.publish(&plan).await;
    phone.publish(&plan).await;
    let content = opened(&phone, &server.send_due().await[0]).content;
    phone
        .state(|state| {
            phone
                .client
                .snooze(state, None, &content, NOW + 1200, NOW + 2400)
        })
        .unwrap();
    phone.sync().await;
    // Queue a local edit before key rotation begins.
    phone.save(&rule("r2", "Lunch"));

    let needs_key = mac.client.removal_needs_recovery_key(id(&second)).await;
    assert!(!needs_key.unwrap());
    remove(&mac, &second).await;

    let error = second.client.sync(&*second.data).await.unwrap_err();
    assert_eq!(error, Error::SignedOut);
    let old_id = phone.ids().id(&event(&alert("later", "", 0))).unwrap();
    assert!(phone.sync().await.key_changed);
    assert!(!phone.sync().await.key_changed);
    let new_id = phone.ids().id(&event(&alert("later", "", 0))).unwrap();
    assert_ne!(old_id, new_id);
    assert!(mac.sync().await.key_changed);
    for device in [&mac, &phone] {
        assert_eq!(rule_name(device, "r1").unwrap(), "Meetings");
        assert_eq!(rule_name(device, "r2").unwrap(), "Lunch");
        assert_eq!(device.client.devices().await.unwrap().len(), 2);
        // Alerts migrated cleanly under the new key, so re-planning publishes nothing.
        assert_eq!(device.publish(&plan).await, Published::default());
    }
    server.clock.set(NOW + 1200);
    let pushes = visible(server.send_due().await);
    let mut titles: Vec<String> = pushes
        .iter()
        .map(|push| opened(&phone, push).content.title)
        .collect();
    titles.sort();
    assert_eq!(titles, ["Review", "Standup"]);
    // The removed device's old key cannot decrypt any rotated alerts.
    for push in &pushes {
        open_alert(&*second.secrets, &push.payload, server.now()).unwrap_err();
    }
}

#[tokio::test]
async fn a_device_that_missed_two_removals_catches_up() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    mac.sync().await;
    remove(&mac, &second).await;
    let third = server.add_phone(&mac).await;
    remove(&mac, &third).await;
    mac.save(&rule("r1", "Meetings"));
    mac.sync().await;
    phone.save(&rule("r2", "Lunch"));
    phone.sync().await;
    mac.sync().await;
    assert_eq!(rule_name(&phone, "r1").unwrap(), "Meetings");
    assert_eq!(rule_name(&mac, "r2").unwrap(), "Lunch");
}

/// Verifies that a rotated account key sealed by an unknown sender is rejected.
#[tokio::test]
async fn a_key_from_an_unknown_device_isnt_taken() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    mac.sync().await;
    phone.save(&rule("r1", "Meetings"));
    phone.sync().await;
    let new = server.add_phone(&mac).await;
    remove(&new, &second).await;
    let error = phone.client.sync(&*phone.data).await.unwrap_err();
    assert_eq!(error, Error::SignedOut);

    // Signing out and re-pairing restores access along with existing records.
    phone.client.sign_out().await.unwrap();
    let mut invite = mac.client.show_invite().await.unwrap();
    let code = invite.code().unwrap();
    let mut joining = phone.client.scan_invite(&code, "Phone again").unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();
    mac.client.check_invite(&mut invite).await.unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();
    phone.sync().await;
    assert_eq!(rule_name(&phone, "r1").unwrap(), "Meetings");
}

#[tokio::test]
async fn others_wait_while_a_removal_is_under_way() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    phone.save(&rule("r1", "Meetings"));
    let other = phone.clone();
    mac.wire.before("POST", "/commit", async move {
        let error = other.client.sync(&*other.data).await.unwrap_err();
        assert!(matches!(error, Error::Frozen { .. }), "{error:?}");
        assert!(error.is_temporary());
    });
    remove(&mac, &second).await;
    phone.sync().await;
    mac.sync().await;
    assert_eq!(rule_name(&mac, "r1").unwrap(), "Meetings");
}

#[tokio::test]
async fn what_was_delivered_or_dismissed_stays_so_under_the_new_key() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let planned = [
        alert("shown", "Standup", NOW),
        alert("dismissed", "Review", NOW),
        alert("due", "Lunch", NOW + 10),
    ];
    mac.publish(&TestPlan::of(&planned)).await;
    let [shown, dismissed, due] = planned
        .each_ref()
        .map(|alert| (event(alert), mac.ids().id(&event(alert)).unwrap()));
    phone.publish(&TestPlan::of(&planned)).await;
    for push in server.send_due().await {
        let notice = read_push(&push.payload).unwrap();
        phone.client.handle_push(&notice).await.unwrap();
    }
    phone
        .state(|state| alerts::dismiss(state, dismissed.1, NOW, None, NOW))
        .unwrap();
    phone.sync().await;
    mac.sync().await;

    // The third alert becomes due during rotation and is delivered under the previous alert key.
    server.clock.advance(10);
    remove(&mac, &second).await;
    let late = &visible(server.send_due().await)[0];
    assert_eq!(opened(&phone, late).id, due.1);
    phone.sync().await;
    let received = opened(&phone, late);
    assert_eq!(received.content.title, "Lunch");
    let notice = read_push(&late.payload).unwrap();
    phone.client.handle_push(&notice).await.unwrap();

    let ids = phone.ids();
    for (of, old) in [&shown, &dismissed, &due] {
        let send_at = if old == &due.1 { NOW + 10 } else { NOW };
        let new = ids.id(of).unwrap();
        assert_ne!(new, *old);
        let handled = phone.handled(new, send_at).unwrap();
        assert!(handled.delivered_at.is_some());
        assert_eq!(handled.dismissed_at.is_some(), old == &dismissed.1);
        assert_eq!(phone.handled(*old, send_at), Some(handled));
    }
    let new = mac.ids().id(&dismissed.0).unwrap();
    assert!(mac.handled(new, NOW).unwrap().dismissed_at.is_some());

    // The phone's notification uses the pre-rotation ID while the Mac dismisses the rotated ID.
    mac.state(|state| alerts::dismiss(state, mac.ids().id(&shown.0).unwrap(), NOW, None, NOW))
        .unwrap();
    mac.sync().await;
    let report = phone.sync().await;
    assert!(
        report
            .dismissed
            .iter()
            .any(|alert| alert.notification_ids.contains(&shown.1))
    );
}

/// Verifies that Google push channels are re-registered under the rotated calendar IDs after
/// removal.
#[tokio::test]
async fn google_channels_are_made_again_after_a_removal() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let calendars = [WORK.to_owned(), "google:me@example.test:home".to_owned()];
    let ends = NOW + 7 * 24 * 60 * 60;
    let ids = [
        "00112233445566778899aabbccddeeff",
        "ff112233445566778899aabbccddeeff",
        "00000000000000000000000000000001",
    ];
    for (device, id, calendar) in [
        (&second, ids[0], &calendars[0]),
        (&phone, ids[1], &calendars[1]),
    ] {
        device
            .client
            .register_channel(id, calendar, "0123456789abcdef0123456789abcdef", Some(ends))
            .await
            .unwrap();
    }
    assert!(
        mac.client
            .needs_channel(&calendars)
            .await
            .unwrap()
            .is_empty()
    );
    remove(&mac, &second).await;
    assert_eq!(
        mac.client.needs_channel(&calendars).await.unwrap(),
        calendars
    );
    mac.client
        .register_channel(ids[2], WORK, "0123456789abcdef0123456789abcdef", Some(ends))
        .await
        .unwrap();
    server.send_due().await;
    // Advance past the server's phone nudge throttle interval.
    server
        .clock
        .advance(daze_proto::PHONE_NUDGE_INTERVAL_SECONDS);
    server
        .google_notice(ids[2], "0123456789abcdef0123456789abcdef")
        .await;
    let pushes = server.send_due().await;
    phone.sync().await;
    let notice = read_push(&pushes[0].payload).unwrap();
    assert_eq!(
        phone.client.calendars_in(&notice, &calendars).unwrap(),
        [WORK]
    );
}

/// Verifies that forged, misplaced, or corrupted alerts planted by a removed device cannot
/// block rotation or overwrite legitimate alerts.
#[tokio::test]
async fn alerts_planted_by_the_removed_device_dont_stop_its_removal() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let planned = [
        alert("a", "Standup", NOW + 300),
        alert("b", "Review", NOW + 900),
    ];
    let plan = TestPlan::of(&planned);
    mac.publish(&plan).await;
    let key = second.account_key();
    let ids = key.id_key();
    let genuine = daze_crypto::AlertId::from_bytes(mac.ids().id(&event(&planned[0])).unwrap().0);
    let (work, other) = (ids.calendar_id(WORK), ids.calendar_id("elsewhere"));
    let unknown = daze_crypto::CalendarId::from_bytes([7; 16]);
    let first = daze_crypto::AlertId::from_bytes([0; 16]);
    let last = daze_crypto::AlertId::from_bytes([0xFF; 16]);
    for (set, revision, id, calendar, uid) in [
        // Duplicate alert set for the same calendar with a different revision.
        (unknown, 7, genuine, WORK, "a"),
        // Alert whose embedded calendar key mismatches its alert set.
        (work, 1, first, "elsewhere", "a"),
        // Alert planted under a different ID for the same event.
        (work, 1, last, WORK, "a"),
        (other, 1, last, WORK, "b"),
    ] {
        let payload = daze_crypto::AlertPayload {
            title: "Planted".into(),
            location: None,
            time: daze_crypto::EventTime::Timed {
                start: NOW + 900,
                end: NOW + 2700,
            },
            event: Some(daze_crypto::EventRef {
                calendar_key: calendar.into(),
                uid: uid.into(),
                occurrence: planned[0].occurrence.clone(),
                timing: daze_crypto::AlertTiming::Before { minutes: 10 },
            }),
            call: None,
        };
        let sealed = key.alert_key().seal(set, id, 1, &payload, &mut os_random());
        plant_alert(&server, set, revision, id, sealed).await;
    }
    let garbage = daze_crypto::AlertId::from_bytes([9; 16]);
    plant_alert(&server, work, 1, garbage, vec![1; 300]).await;

    remove(&mac, &second).await;
    phone.sync().await;
    assert_eq!(phone.publish(&plan).await, Published::default());
    server.clock.set(NOW + 900);
    let pushes = visible(server.send_due().await);
    let mut titles: Vec<String> = pushes
        .iter()
        .map(|push| opened(&phone, push).content.title)
        .collect();
    titles.sort();
    assert_eq!(titles, ["Review", "Standup"]);
}

async fn plant_alert(
    server: &Server,
    set: daze_crypto::CalendarId,
    revision: i64,
    alert: daze_crypto::AlertId,
    sealed: Vec<u8>,
) {
    sqlx::query(
        "INSERT INTO alert_sets (account_id, calendar_id, revision, change_seq)
         SELECT account_id, $1, $2, 1 FROM accounts ON CONFLICT DO NOTHING",
    )
    .bind(set.as_bytes().as_slice())
    .bind(revision)
    .execute(&server.db.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO alerts
             (account_id, calendar_id, alert_id, version, send_at, expires_at, sealed)
         SELECT account_id, $1, $2, 1, $3, $4, $5 FROM accounts",
    )
    .bind(set.as_bytes().as_slice())
    .bind(alert.as_bytes().as_slice())
    .bind(NOW + 800)
    .bind(NOW + 2700)
    .bind(sealed)
    .execute(&server.db.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_record_under_anothers_id_doesnt_replace_the_real_one() {
    let server = Server::start().await;
    let (mac, _, second) = three(&server).await;
    mac.save(&rule("r1", "Meetings"));
    mac.sync().await;
    let key = second.account_key();
    let body = serde_json::json!({
        "w": {},
        "d": kinds::SyncRecord::encode(&rule("r1", "Planted")).unwrap(),
    });
    let content = RecordContent {
        kind: RecordKind::RULE,
        key: "r1".into(),
        body: Some(body.to_string().into_bytes()),
    };
    for place in ["r0", "r2", "r3", "r4"] {
        let id = key.id_key().record_id(RecordKind::RULE, place);
        let sealed = key
            .record_key()
            .seal(id, 5, &content, &mut os_random())
            .unwrap();
        // Insert with an earlier `change_seq` than the legitimate record.
        sqlx::query(
            "INSERT INTO records (account_id, record_id, version, sealed, change_seq)
             SELECT account_id, $1, 5, $2, 1 FROM accounts",
        )
        .bind(id.as_bytes().as_slice())
        .bind(sealed)
        .execute(&server.db.pool)
        .await
        .unwrap();
    }
    remove(&mac, &second).await;
    // Verify from a newly paired device syncing exclusively from the server.
    let new = server.add_phone(&mac).await;
    new.sync().await;
    assert_eq!(rule_name(&new, "r1").unwrap(), "Meetings");
}

/// Verifies that if a commit response is lost and another device adds a new member before
/// catch-up, the newly added device is still flagged as new.
#[tokio::test]
async fn a_device_added_after_the_removal_is_still_pointed_out() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let wire = mac.wire.clone();
    mac.wire.before("POST", "/commit", async move {
        wire.cut_after(1, Fault::AnswerLost);
    });
    remove(&mac, &second).await;
    assert!(is_unfinished(&mac));
    phone.sync().await;
    let third = server.add_mac(&phone, "Third Mac").await;
    third.sync().await;
    mac.wire.repair();
    let report = mac.sync().await;
    assert!(!is_unfinished(&mac));
    assert_eq!(report.new_devices, ["Third Mac"]);
}

/// Verifies that the previous alert key rejects post-rotation due times and expires after the
/// grace window.
#[tokio::test]
async fn the_former_alert_key_soon_opens_nothing() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let planned = [
        alert("due", "Standup", NOW),
        alert("later", "Review", NOW + 3600),
    ];
    mac.publish(&TestPlan::of(&planned)).await;
    let due = visible(server.send_due().await).remove(0);
    let old_key = second.account_key().alert_key().expose_bytes().to_vec();
    remove(&mac, &second).await;
    phone.sync().await;
    let open = |payload: &[u8], now| open_alert(&*phone.secrets, payload, now);
    assert_eq!(
        open(&due.payload, NOW + 60).unwrap().content.title,
        "Standup"
    );

    // Reject the same alert if claimed to be due after rotation.
    let forged = String::from_utf8(due.payload.clone()).unwrap();
    let forged = forged.replace(&NOW.to_string(), &(NOW + 3600).to_string());
    assert_ne!(forged.as_bytes(), due.payload);
    open(forged.as_bytes(), NOW + 3600).unwrap_err();

    // Reject after the 24-hour grace period even before the key is purged from Keychain.
    let later = NOW + 25 * 60 * 60;
    open(&due.payload, later).unwrap_err();
    let has_old_key = || {
        use daze_core::platform::SecretStore;
        let item = phone.secrets.get(custody::ALERT_KEYS_SECRET).unwrap();
        item.unwrap().windows(32).any(|bytes| bytes == old_key)
    };
    assert!(has_old_key());
    server.clock.set(later);
    phone.sync().await;
    assert!(!has_old_key());
}

/// Verifies that Google channel calls serialize behind an in-progress key rotation.
#[tokio::test]
async fn channel_calls_wait_for_a_removal_to_finish() {
    let server = Server::start().await;
    let (mac, _, second) = three(&server).await;
    let (client, wire) = (mac.client.clone(), mac.wire.clone());
    let (sender, receiver) = tokio::sync::oneshot::channel();
    mac.wire.before("POST", "/commit", async move {
        let before = wire.requests();
        let needed = tokio::spawn(async move { client.needs_channel(&[WORK.into()]).await });
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let _ = sender.send((needed, wire.requests() - before));
    });
    remove(&mac, &second).await;
    let (needed, requests_meanwhile) = receiver.await.unwrap();
    assert_eq!(requests_meanwhile, 0);
    assert_eq!(needed.await.unwrap().unwrap(), [WORK]);
}

/// Verifies that records deleted before rotation remain deleted on devices that were offline
/// during rotation (tombstones are garbage-collected on rotation).
#[tokio::test]
async fn what_was_deleted_before_a_removal_stays_deleted() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    mac.save(&rule("r1", "Meetings"));
    mac.save(&rule("r2", "Lunch"));
    mac.sync().await;
    phone.sync().await;
    mac.delete::<RuleRecord>("r1");
    mac.sync().await;
    remove(&mac, &second).await;
    phone.sync().await;
    mac.sync().await;
    for device in [&mac, &phone] {
        assert_eq!(rule_name(device, "r1"), None);
        assert_eq!(rule_name(device, "r2").unwrap(), "Lunch");
    }
}

/// Verifies that rotation stages records and alerts across multiple batches for large accounts.
#[tokio::test]
async fn a_large_account_moves_whole() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let long = "n".repeat(200_000);
    for number in 0..620 {
        mac.save(&rule(&format!("r{number}"), "Small"));
    }
    for number in 0..40 {
        mac.save(&rule(&format!("big{number}"), &long));
    }
    mac.sync().await;
    let many: Vec<AlertToSend> = (0..2500)
        .map(|number| alert(&format!("e{number}"), "Event", NOW + 60 + number))
        .collect();
    let plan = TestPlan::of(&many);
    mac.publish(&plan).await;
    remove(&mac, &second).await;
    phone.sync().await;
    let rules: Vec<RuleRecord> = phone.state(|state| records::list(state)).unwrap();
    assert_eq!(rules.len(), 660);
    assert_eq!(phone.publish(&plan).await, Published::default());
}

async fn replace_key(device: &Device) -> String {
    let (key, text) = recovery_key(device);
    device.client.replace_recovery_key(&key).await.unwrap();
    text
}

async fn recover(server: &Server, key: &str) -> Result<Device> {
    let device = server.device(ThisDevice::Mac);
    device.client.recover(key, "Recovered").await?;
    Ok(device)
}

fn is_out(result: Result<SyncReport>) -> bool {
    result.is_err_and(|error| error == Error::SignedOut)
}

/// Faults every request step during device removal (both dropped requests and lost responses)
/// across app restarts, verifying that each case either aborts cleanly or finishes
/// automatically with any supplied recovery key.
#[tokio::test]
async fn a_removal_interrupted_anywhere_is_either_off_or_finished() {
    for (fault, with_key) in [
        (Fault::Dropped, false),
        (Fault::AnswerLost, false),
        (Fault::Dropped, true),
        (Fault::AnswerLost, true),
    ] {
        let (mut step, mut called_off) = (0, 0);
        loop {
            step += 1;
            let case = format!("{fault:?} at {step}, with a new key: {with_key}");
            let server = Server::start().await;
            let (mut mac, phone, second) = three(&server).await;
            let plan = TestPlan::of(&[alert("a", "Standup", NOW + 900)]);
            mac.save(&rule("r1", "Meetings"));
            mac.sync().await;
            mac.publish(&plan).await;
            let (key, text) = recovery_key(&mac);
            let key = with_key.then_some(&key);
            mac.wire.cut_after(step, fault);
            let result = mac.client.remove_device(id(&second), key).await;
            let was_cut = mac.wire.offline.load(std::sync::atomic::Ordering::SeqCst);
            mac.wire.repair();
            mac.restart();
            if result.is_err() {
                assert_eq!(result, Err(Error::Offline), "{case}");
                called_off += 1;
                assert!(!is_unfinished(&mac), "{case}");
                mac.sync().await;
                second.sync().await;
                assert_eq!(mac.client.devices().await.unwrap().len(), 3, "{case}");
                mac.client.remove_device(id(&second), key).await.unwrap();
            }
            let report = mac.sync().await;
            assert!(!is_unfinished(&mac), "{case}");
            assert!(report.new_devices.is_empty(), "{case}");
            assert!(is_out(second.client.sync(&*second.data).await), "{case}");
            phone.sync().await;
            for device in [&mac, &phone] {
                assert_eq!(rule_name(device, "r1").unwrap(), "Meetings");
                assert_eq!(device.client.devices().await.unwrap().len(), 2, "{case}");
                assert_eq!(device.publish(&plan).await, Published::default());
                assert_ne!(
                    device.account_key().generation(),
                    second.account_key().generation()
                );
            }
            assert_eq!(alerts_on_server(&server).await.len(), 1);
            mac.save(&rule("r1", "Renamed"));
            mac.sync().await;
            phone.sync().await;
            assert_eq!(rule_name(&phone, "r1").unwrap(), "Renamed");
            if with_key {
                recover(&server, &text).await.unwrap();
            }
            if !was_cut {
                // A full removal requires more than 8 requests.
                assert!(step > 8, "only {step} steps");
                // Only initial read requests precede the first server-side revocation.
                assert!((2..=4).contains(&called_off), "{called_off} called off");
                break;
            }
        }
    }
}

#[tokio::test]
async fn a_device_that_knows_the_recovery_key_goes_only_with_a_new_one() {
    for has_set_it in [false, true] {
        let server = Server::start().await;
        let (mac, first) = server.mac_with_key().await;
        let phone = server.add_phone(&mac).await;
        let (thief, known) = if has_set_it {
            let second = server.add_mac(&phone, "Second Mac").await;
            let key = replace_key(&second).await;
            (second, key)
        } else {
            (recover(&server, &first).await.unwrap(), first)
        };
        let needs_key = |device| mac.client.removal_needs_recovery_key(id(device));
        assert!(needs_key(&thief).await.unwrap());
        assert!(!needs_key(&phone).await.unwrap());
        let refused = mac.client.remove_device(id(&thief), None).await;
        assert_eq!(refused, Err(Error::NewRecoveryKeyNeeded));
        // Removal was rejected without modifying server state.
        thief.sync().await;
        assert!(!mac.sync().await.recovery_key_used);

        let (key, new) = recovery_key(&mac);
        mac.client
            .remove_device(id(&thief), Some(&key))
            .await
            .unwrap();
        assert!(is_out(thief.client.sync(&*thief.data).await));
        phone.sync().await;
        assert_eq!(
            recover(&server, &known).await.err(),
            Some(Error::RecoveryKeyUnknown)
        );
        recover(&server, &new).await.unwrap();
    }
}

/// Verifies that devices that only knew a previously replaced recovery key do not require
/// another replacement on removal.
#[tokio::test]
async fn a_former_recovery_key_is_nothing_to_worry_about() {
    let server = Server::start().await;
    let (mac, first) = server.mac_with_key().await;
    let recovered = recover(&server, &first).await.unwrap();
    let present = replace_key(&mac).await;
    let needs_key = mac.client.removal_needs_recovery_key(id(&recovered)).await;
    assert!(!needs_key.unwrap());
    remove(&mac, &recovered).await;
    recover(&server, &present).await.unwrap();
}

/// Verifies that if a device being removed concurrently replaces the recovery key, removal
/// aborts with `NewRecoveryKeyNeeded` and flags exposure.
#[tokio::test]
async fn a_recovery_key_that_leaks_during_a_removal_is_asked_for() {
    for by_replacing in [false, true] {
        let server = Server::start().await;
        let (mac, phone, second) = three(&server).await;
        let (thiefs_key, thiefs) = recovery_key(&second);
        let thief = second.clone();
        mac.wire.before("DELETE", "", async move {
            let client = &thief.client;
            client.replace_recovery_key(&thiefs_key).await.unwrap();
        });
        let asked = mac.client.remove_device(id(&second), None).await;
        assert_eq!(asked, Err(Error::NewRecoveryKeyNeeded));
        assert!(!is_unfinished(&mac));
        // The device is revoked but knows the current recovery key: report exposure immediately
        // without rotating until a new recovery key is supplied.
        assert!(is_out(second.client.sync(&*second.data).await));
        let report = mac.sync().await;
        assert!(report.recovery_key_used && !report.key_changed);
        assert!(mac.sync().await.recovery_key_used);

        let (key, new) = recovery_key(&mac);
        if by_replacing {
            mac.client.replace_recovery_key(&key).await.unwrap();
        } else {
            let again = mac.client.remove_device(id(&second), Some(&key)).await;
            again.unwrap();
        }
        let report = mac.sync().await;
        assert!(!report.recovery_key_used && report.key_changed);
        phone.sync().await;
        assert_eq!(mac.client.devices().await.unwrap().len(), 2);
        assert_eq!(
            recover(&server, &thiefs).await.err(),
            Some(Error::RecoveryKeyUnknown)
        );
        recover(&server, &new).await.unwrap();
    }
}

/// Verifies that an unlisted device authenticating with the recovery key is reported after the
/// grace period and revoked when the recovery key is replaced.
#[tokio::test]
async fn an_intruder_with_the_recovery_key_is_reported_and_shut_out() {
    for signs_out in [false, true] {
        let server = Server::start().await;
        let (mut mac, key) = server.mac_with_key().await;
        let phone = server.add_phone(&mac).await;
        let thief = intruder(&server, &key).await;

        // Within the grace period, the device may still be completing legitimate recovery.
        assert!(!mac.sync().await.recovery_key_used);
        if signs_out {
            // Even if the unlisted device disappears from the server, the persisted exposure
            // remains.
            sqlx::query("DELETE FROM devices WHERE device_id = $1")
                .bind(thief.as_bytes().as_slice())
                .execute(&server.db.pool)
                .await
                .unwrap();
        }
        server.clock.advance(301);
        mac.restart();
        let report = mac.sync().await;
        assert!(report.recovery_key_used);
        // Unlisted devices never appear in `new_devices` or `devices()`.
        assert!(report.new_devices.is_empty());
        assert_eq!(mac.client.devices().await.unwrap().len(), 2);
        let needs_key = mac.client.removal_needs_recovery_key(id(&phone)).await;
        assert!(needs_key.unwrap());

        let before = mac.account_key().generation();
        let new = replace_key(&mac).await;
        assert!(mac.account_key().generation() > before);
        assert!(!mac.sync().await.recovery_key_used);
        assert!(!phone.sync().await.recovery_key_used);
        assert_eq!(server.count("SELECT count(*) FROM devices").await, 2);
        assert_eq!(
            recover(&server, &key).await.err(),
            Some(Error::RecoveryKeyUnknown)
        );
        recover(&server, &new).await.unwrap();
        // A legitimate recovery join using the new key does not trigger an exposure warning.
        server.clock.advance(301);
        assert!(!mac.sync().await.recovery_key_used);
    }
}

#[tokio::test]
async fn an_ordinary_new_recovery_key_leaves_the_account_key_alone() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let before = mac.account_key().generation();
    replace_key(&mac).await;
    assert_eq!(mac.account_key().generation(), before);
    assert!(!phone.sync().await.key_changed);
}

/// Verifies that automatic key rotation pauses while an unlisted device is within its recovery
/// grace period, then completes once the device joins the roster.
#[tokio::test]
async fn a_device_in_the_middle_of_its_recovery_is_left_alone() {
    let server = Server::start().await;
    let (mac, key) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    phone.client.sign_out().await.unwrap();
    let recovering = server.device(ThisDevice::Mac);
    let other = mac.clone();
    recovering.wire.before("PUT", "", async move {
        let report = other.sync().await;
        assert!(!report.recovery_key_used && !report.key_changed);
    });
    recovering.client.recover(&key, "Recovered").await.unwrap();
    // Confirm the sync hook executed during recovery.
    assert!(mac.wire.requests() > 0);
    server.clock.advance(301);
    let report = mac.sync().await;
    assert!(!report.recovery_key_used && report.key_changed);
    recovering.sync().await;
    assert_eq!(recovering.client.devices().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_recovery_during_a_removal_stays() {
    let server = Server::start().await;
    let (mac, key) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let recovered = server.device(ThisDevice::Mac);
    let new = recovered.clone();
    mac.wire.before("POST", "/v1/rotations", async move {
        new.client.recover(&key, "Recovered").await.unwrap();
    });
    remove(&mac, &phone).await;
    assert!(!is_unfinished(&mac));
    recovered.sync().await;
    assert_eq!(mac.sync().await.new_devices, ["Recovered"]);
    assert!(is_out(phone.client.sync(&*phone.data).await));
}

/// Verifies that a second removal incorporates an earlier unfinished removal and its recovery
/// key.
#[tokio::test]
async fn a_removal_takes_an_unfinished_one_along() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let third = server.add_mac(&phone, "Third Mac").await;
    mac.sync().await;
    // Cut connection after account refresh, device list fetch, and server revocation.
    mac.wire.cut_after(4, Fault::Dropped);
    let (key, text) = recovery_key(&mac);
    let begun = mac.client.remove_device(id(&second), Some(&key)).await;
    begun.unwrap();
    assert!(is_unfinished(&mac));
    mac.wire.repair();
    let shown = mac.client.devices().await.unwrap();
    assert!(shown.iter().all(|device| device.id != id(&second)));

    remove(&mac, &third).await;
    assert!(!is_unfinished(&mac));
    for out in [&second, &third] {
        assert!(is_out(out.client.sync(&*out.data).await));
    }
    phone.sync().await;
    assert_eq!(phone.client.devices().await.unwrap().len(), 2);
    recover(&server, &text).await.unwrap();
}

/// Verifies that a device cannot remove itself via `remove_device` (it must use `sign_out`).
#[tokio::test]
async fn a_device_doesnt_remove_itself() {
    let server = Server::start().await;
    let mac = server.mac().await;
    let refused = mac.client.remove_device(id(&mac), None).await;
    refused.unwrap_err();
    assert!(!is_unfinished(&mac));
    mac.sync().await;
}

#[tokio::test]
async fn the_account_key_changes_by_itself_after_a_device_signed_out() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    // Voluntary sign-out does not require replacing the recovery key even if the device knew it.
    replace_key(&second).await;
    mac.save(&rule("r1", "Meetings"));
    mac.sync().await;
    let left = id(&second);
    let old_key = second.account_key();
    second.client.sign_out().await.unwrap();
    let shown = mac.client.devices().await.unwrap();
    assert!(shown.iter().all(|device| device.id != left));

    let report = mac.sync().await;
    assert!(report.key_changed && !report.recovery_key_used);
    assert!(report.new_devices.is_empty());
    assert!(mac.account_key().generation() > old_key.generation());
    // Key rotates only once.
    let generation = mac.account_key().generation();
    phone.sync().await;
    mac.sync().await;
    assert_eq!(mac.account_key().generation(), generation);
    assert_eq!(phone.account_key().generation(), generation);
    assert_eq!(rule_name(&phone, "r1").unwrap(), "Meetings");
    // The signed roster itself was updated, not just the server's device table.
    phone
        .wire
        .offline
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(phone.client.devices().await.unwrap().len(), 2);
}

#[tokio::test]
async fn two_devices_that_notice_a_sign_out_at_once_settle() {
    for at in ["/v1/rotations", "/commit"] {
        let server = Server::start().await;
        let (mac, phone, second) = three(&server).await;
        let before = mac.account_key().generation();
        second.client.sign_out().await.unwrap();
        let other = phone.clone();
        mac.wire.before("POST", at, async move {
            match other.client.sync(&*other.data).await {
                Ok(report) => assert_eq!(report.incomplete, None),
                Err(error) => assert!(error.is_temporary(), "{error:?}"),
            }
        });
        if let Err(error) = mac.client.sync(&*mac.data).await {
            assert!(error.is_temporary(), "{error:?}");
        }
        for device in [&phone, &mac, &phone, &mac] {
            device.sync().await;
        }
        let generation = mac.account_key().generation();
        assert_eq!(phone.account_key().generation(), generation, "{at}");
        assert_eq!(generation, before + 1, "{at}");
        mac.save(&rule("r1", "Meetings"));
        mac.sync().await;
        phone.sync().await;
        assert_eq!(rule_name(&phone, "r1").unwrap(), "Meetings");
        assert_eq!(phone.client.devices().await.unwrap().len(), 2);
    }
}

#[tokio::test]
async fn an_automatic_change_whose_answer_is_lost_isnt_done_twice() {
    let server = Server::start().await;
    let (mut mac, phone, second) = three(&server).await;
    second.client.sign_out().await.unwrap();
    mac.wire.fault("POST", "/commit", Fault::AnswerLost);
    let before = mac.account_key().generation();
    // Catch-up may succeed within the same sync round or after restart.
    let _ = mac.client.sync(&*mac.data).await;
    mac.restart();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(mac.account_key().generation(), before + 1);
    assert_eq!(phone.account_key().generation(), before + 1);
}

/// Verifies that a user-recorded replacement recovery key still takes effect even if another
/// device completes the device removal first.
#[tokio::test]
async fn a_recovery_key_that_was_written_down_comes_into_force() {
    let server = Server::start().await;
    let (mac, phone, thief) = three(&server).await;
    phone.sync().await;
    replace_key(&thief).await;
    let (key, text) = recovery_key(&mac);
    // Cut connection after account refresh, device list fetch, and server revocation.
    mac.wire.cut_after(4, Fault::Dropped);
    let begun = mac.client.remove_device(id(&thief), Some(&key)).await;
    begun.unwrap();
    let (phones_key, _) = recovery_key(&phone);
    let done = phone.client.remove_device(id(&thief), Some(&phones_key));
    done.await.unwrap();
    mac.wire.repair();
    mac.sync().await;
    phone.sync().await;
    assert!(!is_unfinished(&mac));
    recover(&server, &text).await.unwrap();
}

/// Verifies that a removed device colluding with the server cannot force remaining devices onto
/// a forged account key and roster.
#[tokio::test]
async fn a_removed_device_cant_get_back_in_with_the_servers_help() {
    let server = Server::start().await;
    let (mac, phone, thief) = three(&server).await;
    for device in [&mac, &phone, &thief] {
        device.sync().await;
    }
    let (key, keys) = (thief.account_key(), thief.device_keys());
    let own = roster_of(&server, &thief).await;
    let own = own.without(&keys, &[id(&mac)], NOW).unwrap();
    remove(&mac, &thief).await;
    phone.sync().await;

    let later = daze_crypto::AccountKey::from_parts(key.account_id(), 2, key.expose_bytes());
    let rotation = Rotation::start(&later.unwrap(), own, &mut os_random()).unwrap();
    let forged = rotation.roster(50, &mut os_random()).unwrap();
    for (device, sealed) in rotation.seal_to_devices(&keys, &mut os_random()).unwrap() {
        sqlx::query("UPDATE device_keys SET sealed_key = $1 WHERE device_id = $2")
            .bind(sealed.to_bytes())
            .bind(device.as_bytes().as_slice())
            .execute(&server.db.pool)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE records SET record_id = $1, version = $2, sealed = $3")
        .bind(forged.id.as_bytes().as_slice())
        .bind(forged.version as i64)
        .bind(forged.sealed)
        .execute(&server.db.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE accounts SET generation = 3, roster_id = $1")
        .bind(forged.id.as_bytes().as_slice())
        .execute(&server.db.pool)
        .await
        .unwrap();
    let before = phone.account_key();
    assert!(is_out(phone.client.sync(&*phone.data).await));
    assert_eq!(phone.account_key(), before);
    let known = phone.client.known_devices().unwrap();
    assert!(known.iter().all(|device| device.id != id(&thief)));
}

/// Fetches and verifies the server's current roster from `device`'s perspective.
async fn roster_of(server: &Server, device: &Device) -> VerifiedRoster {
    let (sealed, version) = roster(server).await;
    let key = device.account_key();
    let id = key.id_key().record_id(RecordKind::ROSTER, "");
    let content = key.record_key().open(id, version as u64, &sealed).unwrap();
    VerifiedRoster::verify(&content, key.account_id(), &device.roster_pin()).unwrap()
}

/// Verifies that a member exhausting the roster's regular size budget cannot block sync,
/// recovery, or its own removal.
#[tokio::test]
async fn a_full_list_stops_neither_recovery_nor_sync() {
    let server = Server::start().await;
    let (mac, text) = server.mac_with_key().await;
    let thief = server.add_phone(&mac).await;
    thief.sync().await;
    let mut full = roster_of(&server, &thief).await;
    let (key, keys) = (thief.account_key(), thief.device_keys());
    for number in 0.. {
        let name = format!("{number:0256}");
        match full.with_name(&keys, &name, NOW) {
            Ok(more) => full = more,
            Err(error) => {
                assert_eq!(error, daze_crypto::Error::RosterFull);
                break;
            }
        }
    }
    let (_, version) = roster(&server).await;
    let id = key.id_key().record_id(RecordKind::ROSTER, "");
    let sealed = key.record_key().seal(
        id,
        version as u64 + 1,
        &full.to_record().unwrap(),
        &mut os_random(),
    );
    set_roster(&server, &(sealed.unwrap(), version + 1)).await;

    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&text, "Recovered").await.unwrap();
    recovered.save(&rule("r1", "Meetings"));
    recovered.sync().await;
    // Renaming fails with `DeviceListFull`, while record sync continues normally.
    let error = mac.client.rename_this_device("My Mac").await.unwrap_err();
    assert_eq!(error, Error::DeviceListFull);
    mac.sync().await;
    assert_eq!(rule_name(&mac, "r1").unwrap(), "Meetings");

    let phone = server.device(ThisDevice::Iphone);
    let mut invite = mac.client.show_invite().await.unwrap();
    let code = invite.code().unwrap();
    let mut joining = phone.client.scan_invite(&code, "Phone").unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();
    let error = mac.client.check_invite(&mut invite).await.unwrap_err();
    assert_eq!(error, Error::DeviceListFull);

    // The malicious member can still be removed.
    remove(&mac, &thief).await;
}

/// Test sink that fails when applying incoming records.
struct Broken;

impl RecordSink for Broken {
    fn receive(&self) -> Result<()> {
        Err(Error::Damaged)
    }
}

#[tokio::test]
async fn a_failure_to_take_over_records_hides_no_warning() {
    let server = Server::start().await;
    let (mac, text) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    phone.save(&rule("r1", "Meetings"));
    phone.sync().await;
    server.add_mac(&phone, "Second Mac").await.sync().await;
    intruder(&server, &text).await;
    // First sync records the unlisted device; second sync after the grace period reports exposure.
    mac.client.sync(&Broken).await.unwrap();
    server.clock.advance(301);
    let report = mac.client.sync(&Broken).await.unwrap();
    assert_eq!(report.incomplete, Some(Error::Damaged));
    assert!(report.recovery_key_used);
    assert_eq!(report.new_devices, ["Second Mac"]);
}
