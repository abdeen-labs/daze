//! Removing a device: who stays, what moves, and what an interruption leaves.

use daze_crypto::{RecordContent, os_random};
use daze_sync::kinds::RuleRecord;
use daze_sync::*;

use crate::common::*;
use crate::pairing::{roster, set_roster};
use crate::records::rule;

pub async fn three(server: &Server) -> (Device, Device, Device) {
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.add_mac(&phone, "Second Mac").await;
    (mac, phone, second)
}

pub fn id(device: &Device) -> DeviceId {
    device.client.device_id().unwrap()
}

fn sorted(mut ids: Vec<DeviceId>) -> Vec<DeviceId> {
    ids.sort_by_key(|id| *id.as_bytes());
    ids
}

pub fn remaining(removal: &Removal) -> Vec<DeviceId> {
    let ids = removal.remaining.iter().map(|it| it.keys.id()).collect();
    sorted(ids)
}

/// What the app does, with a user who agrees.
pub async fn remove(device: &Device, gone: &[DeviceId]) -> Result<RemovalOutcome> {
    let removal = device.client.plan_removal(gone).await?;
    let keep = remaining(&removal);
    device.client.remove_devices(&removal, &keep, None).await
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
    // What isn't uploaded yet when the key changes.
    phone.save(&rule("r2", "Lunch"));

    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    assert_eq!(remaining(&removal), sorted(vec![id(&mac), id(&phone)]));
    assert_eq!(removal.recovery, RecoveryAdvice::Keep);
    let keep = remaining(&removal);
    let done = mac.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);

    let error = second.client.sync(&*second.data).await.unwrap_err();
    assert_eq!(error, Error::DeviceRemoved);
    let old_id = phone.ids().id(&event(&alert("later", "", 0))).unwrap();
    assert!(phone.sync().await.key_changed);
    assert!(!phone.sync().await.key_changed);
    let new_id = phone.ids().id(&event(&alert("later", "", 0))).unwrap();
    assert_ne!(old_id, new_id);
    assert!(mac.sync().await.key_changed);
    for device in [&mac, &phone] {
        assert_eq!(rule_name(device, "r1").unwrap(), "Meetings");
        assert_eq!(rule_name(device, "r2").unwrap(), "Lunch");
        assert_eq!(device.client.devices().await.unwrap().devices.len(), 2);
        // The alerts moved, and planning finds nothing to add.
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
    // The stolen device's key opens none of them.
    for push in &pushes {
        open_alert(&*second.secrets, &push.payload, server.now()).unwrap_err();
    }
}

/// The removal is broken off at every request in turn, with the request or its answer lost,
/// and the app is started again.
#[tokio::test]
async fn a_removal_interrupted_anywhere_is_finished() {
    for fault in [Fault::Dropped, Fault::AnswerLost] {
        let mut step = 0;
        loop {
            step += 1;
            let server = Server::start().await;
            let (mut mac, phone, second) = three(&server).await;
            let plan = TestPlan::of(&[alert("a", "Standup", NOW + 900)]);
            mac.save(&rule("r1", "Meetings"));
            mac.sync().await;
            mac.publish(&plan).await;
            let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
            let keep = remaining(&removal);
            mac.wire.cut_after(step, fault);
            let result = mac.client.remove_devices(&removal, &keep, None).await;
            let was_cut = mac.wire.offline.load(std::sync::atomic::Ordering::SeqCst);
            mac.wire.repair();
            if was_cut {
                assert_eq!(result.unwrap_err(), Error::Offline, "{fault:?} at {step}");
                mac.restart();
                // Unless the commit had gone through, which this sync finds out by itself.
                if mac.sync().await.removal_unfinished {
                    let resumed = mac.client.resume_removal().await.unwrap();
                    assert_eq!(resumed, Some(RemovalOutcome::Done));
                }
            }
            assert_eq!(mac.client.resume_removal().await.unwrap(), None);
            second.client.sync(&*second.data).await.unwrap_err();
            phone.sync().await;
            let report = mac.sync().await;
            // The user has just agreed to this list.
            assert!(report.new_devices.is_empty(), "{fault:?} at {step}");
            for device in [&mac, &phone] {
                assert_eq!(rule_name(device, "r1").unwrap(), "Meetings");
                assert_eq!(device.client.devices().await.unwrap().devices.len(), 2);
                assert_eq!(device.publish(&plan).await, Published::default());
            }
            assert_eq!(alerts_on_server(&server).await.len(), 1);
            mac.save(&rule("r1", "Renamed"));
            mac.sync().await;
            phone.sync().await;
            assert_eq!(rule_name(&phone, "r1").unwrap(), "Renamed");
            if !was_cut {
                // Fewer requests than this can't make up a removal.
                assert!(step > 8, "only {step} steps");
                break;
            }
        }
    }
}

#[tokio::test]
async fn a_device_that_missed_two_removals_catches_up() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    mac.sync().await;
    remove(&mac, &[id(&second)]).await.unwrap();
    let third = server.add_phone(&mac).await;
    remove(&mac, &[id(&third)]).await.unwrap();
    mac.save(&rule("r1", "Meetings"));
    mac.sync().await;
    phone.save(&rule("r2", "Lunch"));
    phone.sync().await;
    mac.sync().await;
    assert_eq!(rule_name(&phone, "r1").unwrap(), "Meetings");
    assert_eq!(rule_name(&mac, "r2").unwrap(), "Lunch");
}

/// The new key comes from a device that this one never heard of. The server could have made it
/// up.
#[tokio::test]
async fn a_key_from_an_unknown_device_isnt_taken() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    mac.sync().await;
    phone.save(&rule("r1", "Meetings"));
    phone.sync().await;
    let new = server.add_phone(&mac).await;
    remove(&new, &[id(&second)]).await.unwrap();
    let error = phone.client.sync(&*phone.data).await.unwrap_err();
    assert_eq!(error, Error::PairAgain);

    // Pairing again is all it takes. The new device has the rule from before.
    phone.client.forget().await.unwrap();
    let mut invite = new.client.show_invite().await;
    assert_eq!(invite.as_mut().err(), Some(&mut Error::WrongCode));
    let mut invite = mac.client.show_invite().await.unwrap();
    let code = invite.code().unwrap();
    let mut joining = phone.client.scan_invite(&code, "Phone again").unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();
    mac.client.check_invite(&mut invite).await.unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();
    phone.sync().await;
    assert_eq!(rule_name(&phone, "r1").unwrap(), "Meetings");
}

/// The thief replaced the recovery key before the device was missed.
#[tokio::test]
async fn a_recovery_key_from_the_removed_device_is_replaced() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let list = mac.client.devices().await.unwrap();
    mac.client.mark_reviewed(&list).await.unwrap();
    let (thiefs_key, thiefs) = recovery_key(&second);
    second
        .client
        .replace_recovery_key(&thiefs_key)
        .await
        .unwrap();

    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let RecoveryAdvice::MustReplace { by: Some(by), .. } = &removal.recovery else {
        panic!("{:?}", removal.recovery);
    };
    assert_eq!(by.keys.id(), id(&second));
    let keep = remaining(&removal);
    let without = mac.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(without.unwrap_err(), Error::NewRecoveryKeyNeeded);
    second.sync().await;

    // Interrupted after the user wrote the new one down: that very key has to work.
    let (new_key, new) = recovery_key(&mac);
    mac.wire.cut_after(4, Fault::Dropped);
    let cut = mac
        .client
        .remove_devices(&removal, &keep, Some(&new_key))
        .await;
    assert_eq!(cut.unwrap_err(), Error::Offline);
    mac.wire.repair();
    let done = mac.client.resume_removal().await.unwrap();
    assert_eq!(done, Some(RemovalOutcome::Done));

    let recovered = server.device(ThisDevice::Mac);
    let error = recovered.client.recover(&thiefs, "Thief").await;
    assert_eq!(error.unwrap_err(), Error::RecoveryKeyUnknown);
    recovered.client.recover(&new, "Recovered").await.unwrap();
    phone.sync().await;
}

#[tokio::test]
async fn a_recovery_key_nobody_will_use_isnt_accepted() {
    let server = Server::start().await;
    let (mac, _, second) = three(&server).await;
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let (key, _) = recovery_key(&mac);
    let keep = remaining(&removal);
    let refused = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(refused.unwrap_err(), Error::RecoveryKeyNotNeeded);
    second.sync().await;
}

/// Who changed the recovery key, whether they are still there, by the list as shown.
fn key_changes(list: &DeviceList) -> Vec<(DeviceId, bool)> {
    let changes = list.key_changes.iter();
    changes
        .map(|it| (it.by.as_ref().unwrap().keys.id(), it.by_is_member))
        .collect()
}

async fn replace_key(device: &Device) {
    let (key, _) = recovery_key(device);
    device.client.replace_recovery_key(&key).await.unwrap();
}

#[tokio::test]
async fn a_review_covers_the_changes_of_the_recovery_key_that_were_shown() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    second.sync().await;
    let list = mac.client.devices().await.unwrap();
    assert_eq!(key_changes(&list), []);
    mac.client.mark_reviewed(&list).await.unwrap();
    replace_key(&second).await;
    replace_key(&phone).await;
    let shown = mac.client.devices().await.unwrap();
    let both = [(id(&second), true), (id(&phone), true)];
    assert_eq!(key_changes(&shown), both);
    // Between showing the list and the answer.
    replace_key(&phone).await;
    mac.sync().await;
    mac.client.mark_reviewed(&shown).await.unwrap();
    let list = mac.client.devices().await.unwrap();
    assert_eq!(key_changes(&list), both[1..]);

    // While the list on the server is spoiled, it is what the last good one says.
    let (_, version) = roster(&server).await;
    set_roster(&server, &(vec![1; 300], version + 3)).await;
    let list = mac.client.devices().await.unwrap();
    assert!(list.is_alarming);
    assert_eq!(key_changes(&list), both[1..]);
    assert_eq!(mac.client.resume_removal().await.unwrap(), None);
}

#[tokio::test]
async fn a_change_of_the_recovery_key_by_a_device_that_is_gone_is_shown() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    second.sync().await;
    let list = mac.client.devices().await.unwrap();
    mac.client.mark_reviewed(&list).await.unwrap();
    replace_key(&second).await;
    phone.sync().await;
    let list = phone.client.devices().await.unwrap();
    phone.client.mark_reviewed(&list).await.unwrap();
    remove(&phone, &[id(&second)]).await.unwrap();
    let list = mac.client.devices().await.unwrap();
    assert_eq!(key_changes(&list), [(id(&second), false)]);
}

/// The Mac that pairs it may never have shown them to anybody.
#[tokio::test]
async fn a_new_device_shows_every_change_of_the_recovery_key_until_its_user_confirms() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    second.sync().await;
    replace_key(&second).await;
    mac.sync().await;
    replace_key(&mac).await;
    phone.sync().await;
    let new = server.pair_phone(&mac, "New Phone").await;
    let list = new.client.devices().await.unwrap();
    assert_eq!(key_changes(&list), [(id(&second), true), (id(&mac), true)]);
    new.client.mark_reviewed(&list).await.unwrap();
    let list = new.client.devices().await.unwrap();
    assert_eq!(key_changes(&list), []);
}

#[tokio::test]
async fn a_changed_recovery_key_is_asked_about() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let list = mac.client.devices().await.unwrap();
    mac.client.mark_reviewed(&list).await.unwrap();
    let (key, text) = recovery_key(&phone);
    phone.client.replace_recovery_key(&key).await.unwrap();
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let RecoveryAdvice::AskAboutChange { by: Some(by), .. } = &removal.recovery else {
        panic!("{:?}", removal.recovery);
    };
    assert_eq!(by.keys.id(), id(&phone));
    // It was the user, and the key goes on working.
    let keep = remaining(&removal);
    mac.client
        .remove_devices(&removal, &keep, None)
        .await
        .unwrap();
    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&text, "Recovered").await.unwrap();
}

#[tokio::test]
async fn what_the_removed_device_brought_in_goes_with_it() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.sync().await;
    let list = mac.client.devices().await.unwrap();
    mac.client.mark_reviewed(&list).await.unwrap();
    let accomplice = server.add_mac(&phone, "Accomplice").await;
    let removal = mac.client.plan_removal(&[id(&phone)]).await.unwrap();
    assert_eq!(remaining(&removal), [id(&mac)]);
    let leaving = removal.leaving.iter().map(|it| it.keys.id()).collect();
    assert_eq!(sorted(leaving), sorted(vec![id(&phone), id(&accomplice)]));
    remove(&mac, &[id(&phone)]).await.unwrap();
    for out in [&phone, &accomplice] {
        out.client.sync(&*out.data).await.unwrap_err();
    }
}

#[tokio::test]
async fn devices_thrown_out_by_the_removed_one_are_named() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let list = mac.client.devices().await.unwrap();
    mac.client.mark_reviewed(&list).await.unwrap();
    remove(&second, &[id(&phone)]).await.unwrap();
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    assert_eq!(remaining(&removal), [id(&mac)]);
    let wrongly: Vec<_> = removal
        .wrongly_removed
        .iter()
        .map(|it| it.keys.id())
        .collect();
    assert_eq!(wrongly, [id(&phone)]);
}

/// The thief lets another device in after the user has seen the list, or a device of the
/// user's own happens to join.
#[tokio::test]
async fn devices_the_user_didnt_see_need_another_confirmation() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let keep = remaining(&removal);

    // What the user agreed to isn't the plan.
    let outcome = mac.client.remove_devices(&removal, &keep[..1], None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);
    second.sync().await;

    let new = server.add_mac(&phone, "Third Mac").await;
    let outcome = mac.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);
    new.sync().await;
    assert_eq!(
        remove(&mac, &[id(&second)]).await.unwrap(),
        RemovalOutcome::Done
    );
    new.sync().await;
    second.client.sync(&*second.data).await.unwrap_err();
}

/// A new device gets in with the recovery key while the removal is under way.
#[tokio::test]
async fn a_recovery_during_a_removal_isnt_left_behind_silently() {
    let server = Server::start().await;
    let (mac, key) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let removal = mac.client.plan_removal(&[id(&phone)]).await.unwrap();
    let keep = remaining(&removal);
    let recovered = server.device(ThisDevice::Mac);
    let new = recovered.clone();
    mac.wire.before("POST", "/v1/rotations", async move {
        new.client.recover(&key, "Recovered").await.unwrap();
    });
    let outcome = mac.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);
    assert_eq!(
        remove(&mac, &[id(&phone)]).await.unwrap(),
        RemovalOutcome::Done
    );
    recovered.sync().await;
}

#[tokio::test]
async fn others_wait_while_a_removal_is_under_way() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    phone.save(&rule("r1", "Meetings"));
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let keep = remaining(&removal);
    let other = phone.clone();
    mac.wire.before("POST", "/commit", async move {
        let error = other.client.sync(&*other.data).await.unwrap_err();
        assert!(matches!(error, Error::Frozen { .. }), "{error:?}");
        assert!(error.is_temporary());
    });
    mac.client
        .remove_devices(&removal, &keep, None)
        .await
        .unwrap();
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

    // The next one becomes due while the key is being replaced, and is sent under the old one.
    server.clock.advance(10);
    remove(&mac, &[id(&second)]).await.unwrap();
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

    // The phone's notification still has the old ID. The Mac dismisses the new one.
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

#[tokio::test]
async fn a_device_that_left_still_has_to_be_removed() {
    let server = Server::start().await;
    let (mac, _, second) = three(&server).await;
    let left = id(&second);
    second.client.leave().await.unwrap();
    assert_eq!(second.client.membership().unwrap(), Membership::None);
    assert!(second.secrets.keys().is_empty());

    assert!(mac.sync().await.removal_needed);
    let list = mac.client.devices().await.unwrap();
    let gone: Vec<_> = list.devices.iter().filter(|it| it.has_left).collect();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].id, left);
    remove(&mac, &[left]).await.unwrap();
    assert!(!mac.sync().await.removal_needed);
}

/// The server forgets a removed device's channels, and the others' are for calendar IDs that
/// nobody has anymore.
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
    remove(&mac, &[id(&second)]).await.unwrap();
    assert_eq!(
        mac.client.needs_channel(&calendars).await.unwrap(),
        calendars
    );
    mac.client
        .register_channel(ids[2], WORK, "0123456789abcdef0123456789abcdef", Some(ends))
        .await
        .unwrap();
    server.send_due().await;
    // The server doesn't wake a phone more often than this.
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

/// Everything the removed device could write before it went: an alert set that turns into
/// another one's, alerts in the place of others, and garbage. None of it may keep the removal
/// from going through or replace what is real.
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
        // Two sets for the same calendar, with different revisions.
        (unknown, 7, genuine, WORK, "a"),
        // A set that would become another calendar's.
        (work, 1, first, "elsewhere", "a"),
        // One that would take the place of the real alert for the same event.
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

    let done = remove(&mac, &[id(&second)]).await.unwrap();
    assert_eq!(done, RemovalOutcome::Done);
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
        "v": 1,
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
        // Before the real one in the list of changes.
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
    remove(&mac, &[id(&second)]).await.unwrap();
    // One that has only what the server has.
    let new = server.add_phone(&mac).await;
    new.sync().await;
    assert_eq!(rule_name(&new, "r1").unwrap(), "Meetings");
}

/// The user agreed to keep the devices and the recovery key they saw. One of the devices that
/// stay replaces the key right after that.
#[tokio::test]
async fn a_recovery_key_replaced_after_the_user_agreed_is_asked_about() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let keep = remaining(&removal);
    let (key, _) = recovery_key(&phone);
    let other = phone.clone();
    mac.wire.before("GET", "/v1/devices", async move {
        other.client.replace_recovery_key(&key).await.unwrap();
    });
    let outcome = mac.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);
    assert_eq!(
        mac.client.resume_removal().await.unwrap(),
        Some(RemovalOutcome::ConfirmAgain)
    );
    let again = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let by_phone = matches!(
        &again.recovery,
        RecoveryAdvice::AskAboutChange { by: Some(by), .. } if by.keys.id() == id(&phone)
    );
    assert!(by_phone, "{:?}", again.recovery);
    let outcome = mac.client.remove_devices(&again, &keep, None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::Done);
}

/// The commit went through unheard, and before this device finds out, another one adds a
/// device. The user agreed to those that remained, not to that one.
#[tokio::test]
async fn a_device_added_after_the_removal_is_still_pointed_out() {
    let server = Server::start().await;
    let (mac, phone, second) = three(&server).await;
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let keep = remaining(&removal);
    let wire = mac.wire.clone();
    mac.wire.before("POST", "/commit", async move {
        wire.cut_after(1, Fault::AnswerLost);
    });
    mac.client
        .remove_devices(&removal, &keep, None)
        .await
        .unwrap_err();
    phone.sync().await;
    let third = server.add_mac(&phone, "Third Mac").await;
    third.sync().await;
    mac.wire.repair();
    let report = mac.sync().await;
    assert!(!report.removal_unfinished);
    assert_eq!(report.new_devices, ["Third Mac"]);
}

/// The removed device knows the former alert key. With it, it could go on ringing the phone.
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
    remove(&mac, &[id(&second)]).await.unwrap();
    phone.sync().await;
    let open = |payload: &[u8], now| open_alert(&*phone.secrets, payload, now);
    assert_eq!(
        open(&due.payload, NOW + 60).unwrap().content.title,
        "Standup"
    );

    // The same alert, said to be due after the key was replaced.
    let forged = String::from_utf8(due.payload.clone()).unwrap();
    let forged = forged.replace(&NOW.to_string(), &(NOW + 3600).to_string());
    assert_ne!(forged.as_bytes(), due.payload);
    open(forged.as_bytes(), NOW + 3600).unwrap_err();

    // A day later it is refused, even before the app has had a chance to delete it.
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

/// While a removal replaces the key, a call for a Google channel would use the old calendar ID.
#[tokio::test]
async fn channel_calls_wait_for_a_removal_to_finish() {
    let server = Server::start().await;
    let (mac, _, second) = three(&server).await;
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let keep = remaining(&removal);
    let (client, wire) = (mac.client.clone(), mac.wire.clone());
    let (sender, receiver) = tokio::sync::oneshot::channel();
    mac.wire.before("POST", "/commit", async move {
        let before = wire.requests();
        let needed = tokio::spawn(async move { client.needs_channel(&[WORK.into()]).await });
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let _ = sender.send((needed, wire.requests() - before));
    });
    mac.client
        .remove_devices(&removal, &keep, None)
        .await
        .unwrap();
    let (needed, requests_meanwhile) = receiver.await.unwrap();
    assert_eq!(requests_meanwhile, 0);
    assert_eq!(needed.await.unwrap().unwrap(), [WORK]);
}

/// A removal drops the traces of deleted records. A device that was away must still delete
/// them, and not bring them back.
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
    remove(&mac, &[id(&second)]).await.unwrap();
    phone.sync().await;
    mac.sync().await;
    for device in [&mac, &phone] {
        assert_eq!(rule_name(device, "r1"), None);
        assert_eq!(rule_name(device, "r2").unwrap(), "Lunch");
    }
}

/// More than fits into one request of each kind.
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
    let done = remove(&mac, &[id(&second)]).await.unwrap();
    assert_eq!(done, RemovalOutcome::Done);
    phone.sync().await;
    let rules: Vec<RuleRecord> = phone.state(|state| records::list(state)).unwrap();
    assert_eq!(rules.len(), 660);
    assert_eq!(phone.publish(&plan).await, Published::default());
}
