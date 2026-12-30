//! A device list that a member has spoiled or filled, and keys that an unlisted device has.

use std::collections::HashSet;

use daze_crypto::{Rotation, VerifiedRoster, os_random};
use daze_sync::*;

use crate::common::*;
use crate::pairing::{intruder, roster, set_roster};
use crate::records::rule;
use crate::removal::{id, remaining, remove, rule_name, three};

/// What a member can do to the list: write garbage over it.
async fn spoil(server: &Server) {
    let (_, version) = roster(server).await;
    set_roster(server, &(vec![1; 300], version + 3)).await;
}

async fn review(device: &Device) {
    let list = device.client.devices().await.unwrap();
    device.client.mark_reviewed(&list).await.unwrap();
}

#[tokio::test]
async fn a_member_that_spoils_the_list_is_removed_all_the_same() {
    let server = Server::start().await;
    let (mac, phone, thief) = three(&server).await;
    let other = server.add_mac(&phone, "Other Mac").await;
    for device in [&mac, &phone, &other] {
        device.sync().await;
        review(device).await;
    }
    mac.save(&rule("r1", "Meetings"));
    mac.sync().await;
    // The phone knows of one more device than the Mac does.
    let late = server.add_mac(&phone, "Late Mac").await;
    late.sync().await;
    phone.sync().await;
    spoil(&server).await;

    let removal = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert!(removal.is_repair);
    let unlisted: Vec<_> = removal.unlisted.iter().map(|device| device.id).collect();
    assert_eq!(unlisted, [id(&late)]);
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    let keep = remaining(&removal);
    let without = mac.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(without.unwrap_err(), Error::NewRecoveryKeyNeeded);
    let (key, text) = recovery_key(&mac);
    let done = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);

    for out in [&thief, &late] {
        out.client.sync(&*out.data).await.unwrap_err();
    }
    // One that knew no more than the Mac just goes on.
    let report = other.sync().await;
    assert!(!report.roster_alarm && report.dropped_devices.is_empty());
    assert_eq!(rule_name(&other, "r1").unwrap(), "Meetings");
    // The phone says what is gone, until the user has seen it.
    for _ in 0..2 {
        let report = phone.sync().await;
        assert!(!report.roster_alarm);
        assert_eq!(report.dropped_devices, ["Late Mac"]);
    }
    review(&phone).await;
    assert!(phone.sync().await.dropped_devices.is_empty());

    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&text, "Recovered").await.unwrap();
    assert!(!mac.sync().await.roster_alarm);
}

/// The user agreed to a removal. That it has to be a repair by now is another matter.
#[tokio::test]
async fn a_removal_doesnt_turn_into_a_repair_unasked() {
    let server = Server::start().await;
    let (mac, phone, thief) = three(&server).await;
    mac.sync().await;
    let removal = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
    let keep = remaining(&removal);
    spoil(&server).await;
    let outcome = mac.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);

    // Nor does a repair cost a device that the user wasn't told about.
    let repair = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert!(repair.is_repair && repair.unlisted.is_empty());
    let good = {
        phone.sync().await;
        mac.roster_pin()
    };
    assert_eq!(good, phone.roster_pin());
    plant_device(&server).await;
    let (key, _) = recovery_key(&mac);
    let outcome = mac.client.remove_devices(&repair, &keep, Some(&key)).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);
    let devices = server.count("SELECT count(*) FROM devices").await;
    assert_eq!(devices, 4);
}

/// Nor if the new recovery key that a repair needs is there already, for another reason.
#[tokio::test]
async fn a_new_recovery_key_isnt_consent_to_a_repair() {
    let server = Server::start().await;
    let (mac, _phone, thief) = three(&server).await;
    mac.sync().await;
    plant_device(&server).await;
    let removal = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert!(removal.recovery.needs_new_key() && !removal.is_repair);
    spoil(&server).await;
    let (key, _) = recovery_key(&mac);
    let keep = remaining(&removal);
    let outcome = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);
}

/// A device that the server lists and the signed list doesn't.
async fn plant_device(server: &Server) {
    let keys = daze_crypto::DeviceKeys::generate(&mut os_random());
    sqlx::query(
        "INSERT INTO devices (account_id, device_id, signing_key, sealing_key, platform, added_at)
         SELECT account_id, $1, $2, $3, platform, added_at FROM devices LIMIT 1",
    )
    .bind(keys.id().as_bytes().as_slice())
    .bind(keys.public().signing().as_slice())
    .bind(keys.public().sealing().as_slice())
    .execute(&server.db.pool)
    .await
    .unwrap();
}

/// Broken off at every request in turn, with the request or its answer lost.
#[tokio::test]
async fn a_repair_interrupted_anywhere_is_finished() {
    for fault in [Fault::Dropped, Fault::AnswerLost] {
        let mut step = 0;
        loop {
            step += 1;
            let server = Server::start().await;
            let (mut mac, phone, thief) = three(&server).await;
            mac.sync().await;
            mac.save(&rule("r1", "Meetings"));
            mac.sync().await;
            phone.sync().await;
            spoil(&server).await;
            let removal = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
            let keep = remaining(&removal);
            let (key, text) = recovery_key(&mac);
            mac.wire.cut_after(step, fault);
            let result = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
            let was_cut = mac.wire.offline.load(std::sync::atomic::Ordering::SeqCst);
            mac.wire.repair();
            if was_cut {
                assert_eq!(result.unwrap_err(), Error::Offline, "{fault:?} at {step}");
                mac.restart();
                if mac.sync().await.removal_unfinished {
                    let resumed = mac.client.resume_removal().await.unwrap();
                    assert_eq!(resumed, Some(RemovalOutcome::Done), "{fault:?} at {step}");
                }
            }
            assert_eq!(mac.client.resume_removal().await.unwrap(), None);
            thief.client.sync(&*thief.data).await.unwrap_err();
            for device in [&mac, &phone] {
                assert!(!device.sync().await.roster_alarm, "{fault:?} at {step}");
                assert_eq!(rule_name(device, "r1").unwrap(), "Meetings");
                assert_eq!(device.client.devices().await.unwrap().devices.len(), 2);
            }
            let recovered = server.device(ThisDevice::Mac);
            recovered.client.recover(&text, "Recovered").await.unwrap();
            if !was_cut {
                assert!(step > 8, "only {step} steps");
                break;
            }
        }
    }
}

/// The thief is out. It has a repair of its own ready, and even the server on its side.
#[tokio::test]
async fn a_removed_device_cant_repair_itself_back_in() {
    let server = Server::start().await;
    let (mac, phone, thief) = three(&server).await;
    for device in [&mac, &phone, &thief] {
        device.sync().await;
    }
    let (key, keys) = (thief.account_key(), thief.device_keys());
    let known = roster_of(&server, &thief).await;
    spoil(&server).await;
    let own = thief.client.plan_removal(&[id(&mac)]).await.unwrap();
    let (thiefs_key, _) = recovery_key(&thief);

    let removal = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
    let keep = remaining(&removal);
    let (new_key, _) = recovery_key(&mac);
    let done = mac.client.remove_devices(&removal, &keep, Some(&new_key));
    assert_eq!(done.await.unwrap(), RemovalOutcome::Done);
    phone.sync().await;

    let mine = remaining(&own);
    let refused = thief.client.remove_devices(&own, &mine, Some(&thiefs_key));
    assert_eq!(refused.await.unwrap_err(), Error::DeviceRemoved);

    // The server hands the phone a newer key with the thief's repair.
    let head = known.head();
    let plan = known.plan_repair(keys.id(), &[id(&mac)], &head).unwrap();
    let recovery = daze_crypto::RecoveryKey::generate(&mut os_random());
    let ids = [keys.id(), id(&phone)];
    let daze_crypto::Confirmed::NeedsRecoveryKey(plan) = plan.confirm(&ids, &keys, NOW).unwrap()
    else {
        panic!("a repair without a new recovery key");
    };
    let plan = plan.with_recovery_key(&recovery, &keys, NOW).unwrap();
    let later = daze_crypto::AccountKey::from_parts(key.account_id(), 2, key.expose_bytes());
    let rotation = Rotation::start(&later.unwrap(), plan, &mut os_random()).unwrap();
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
    let error = phone.client.sync(&*phone.data).await.unwrap_err();
    assert_eq!(error, Error::PairAgain);
    assert_eq!(phone.account_key(), before);
    let list = phone.client.known_devices().unwrap();
    assert!(list.devices.iter().all(|device| device.id != id(&thief)));
}

/// The list on the server, as this device would verify it.
async fn roster_of(server: &Server, device: &Device) -> VerifiedRoster {
    let (sealed, version) = roster(server).await;
    let key = device.account_key();
    let id = key.id_key().record_id(RecordKind::ROSTER, "");
    let content = key.record_key().open(id, version as u64, &sealed).unwrap();
    VerifiedRoster::verify(&content, key.account_id(), &[device.roster_pin()]).unwrap()
}

/// Someone logged in with the recovery key and never signed itself into the list. It has the
/// account key and the recovery key.
#[tokio::test]
async fn an_unlisted_device_is_locked_out_and_the_keys_are_replaced() {
    let server = Server::start().await;
    let (mac, old_text) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    intruder(&server, &old_text).await;
    let list = mac.client.devices().await.unwrap();
    mac.client
        .remove_unlisted(list.unlisted[0].id)
        .await
        .unwrap();
    assert!(mac.sync().await.removal_needed);

    let removal = mac.client.plan_removal(&[]).await.unwrap();
    assert!(removal.leaving.is_empty() && !removal.is_repair);
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    let before = mac.account_key();
    let (key, text) = recovery_key(&mac);
    // Interrupted, it isn't taken for done because nobody has to go.
    mac.wire.cut_after(3, Fault::Dropped);
    let keep = remaining(&removal);
    let cut = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(cut.unwrap_err(), Error::Offline);
    mac.wire.repair();
    let done = mac.client.resume_removal().await.unwrap();
    assert_eq!(done, Some(RemovalOutcome::Done));
    assert_ne!(mac.account_key(), before);
    assert!(!mac.sync().await.removal_needed);
    phone.sync().await;

    let again = server.device(ThisDevice::Mac);
    let error = again.client.recover(&old_text, "Thief").await.unwrap_err();
    assert_eq!(error, Error::RecoveryKeyUnknown);
    again.client.recover(&text, "Recovered").await.unwrap();
}

/// The unlisted one has the recovery key, and would open the next backup copy with it.
#[tokio::test]
async fn removing_a_device_while_an_unlisted_one_exists_replaces_the_recovery_key() {
    let server = Server::start().await;
    let (mac, old_text) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let calm = mac.client.plan_removal(&[id(&phone)]).await.unwrap();
    assert_eq!(calm.recovery, RecoveryAdvice::Keep);
    intruder(&server, &old_text).await;
    // Agreed to before it was there.
    let keep = remaining(&calm);
    let outcome = mac.client.remove_devices(&calm, &keep, None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);

    let removal = mac.client.plan_removal(&[id(&phone)]).await.unwrap();
    assert_eq!(removal.unlisted.len(), 1);
    assert!(removal.recovery.needs_new_key());
    let (key, _) = recovery_key(&mac);
    let done = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    let again = server.device(ThisDevice::Mac);
    again.client.recover(&old_text, "Thief").await.unwrap_err();
    assert!(!mac.sync().await.unlisted_devices);
}

/// The old recovery key opens nothing anymore, and the new one does.
async fn assert_recovery_key_replaced(server: &Server, old: &str, new: &str) {
    let again = server.device(ThisDevice::Mac);
    let error = again.client.recover(old, "Thief").await.unwrap_err();
    assert_eq!(error, Error::RecoveryKeyUnknown);
    again.client.recover(new, "Recovered").await.unwrap();
}

/// Once the intruder is off the server nothing there shows that it ever was, but it still has
/// the recovery key.
#[tokio::test]
async fn a_removal_after_an_unlisted_device_was_removed_replaces_the_recovery_key() {
    let server = Server::start().await;
    let (mut mac, old) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    intruder(&server, &old).await;
    let list = mac.client.devices().await.unwrap();
    mac.client
        .remove_unlisted(list.unlisted[0].id)
        .await
        .unwrap();
    // The server keeps quiet about it from now on. The Mac has seen it.
    sqlx::query("DELETE FROM removed_devices")
        .execute(&server.db.pool)
        .await
        .unwrap();
    mac.restart();
    assert!(mac.sync().await.recovery_key_exposed);

    let removal = mac.client.plan_removal(&[id(&phone)]).await.unwrap();
    assert!(removal.unlisted.is_empty());
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    let keep = remaining(&removal);
    let (key, new) = recovery_key(&mac);
    let done = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    assert_recovery_key_replaced(&server, &old, &new).await;
    // That is settled. The next removal needs no new key.
    assert!(!mac.sync().await.recovery_key_exposed);
}

/// The removal itself deleted the intruder and broke off, at every point it can. The user then
/// gives up on it and starts anew.
#[tokio::test]
async fn an_unlisted_device_isnt_forgotten_when_a_removal_breaks_off() {
    for step in 1.. {
        let server = Server::start().await;
        let (mut mac, old) = server.mac_with_key().await;
        let phone = server.add_phone(&mac).await;
        intruder(&server, &old).await;
        let removal = mac.client.plan_removal(&[id(&phone)]).await.unwrap();
        let keep = remaining(&removal);
        let (key, _) = recovery_key(&mac);
        mac.wire.cut_after(step, Fault::AnswerLost);
        let result = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
        mac.wire.repair();
        if result.is_ok() {
            assert!(step > 6, "only {step} steps");
            break;
        }
        mac.restart();
        mac.client.abandon_removal().await.unwrap();
        if mac.client.devices().await.unwrap().devices.len() == 1 {
            // The commit had gone through.
            continue;
        }
        let removal = mac.client.plan_removal(&[id(&phone)]).await.unwrap();
        assert!(removal.recovery.needs_new_key(), "at {step}");
        let (key, new) = recovery_key(&mac);
        let done = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
        assert_eq!(done.unwrap(), RemovalOutcome::Done);
        assert_recovery_key_replaced(&server, &old, &new).await;
    }
}

/// The phone never saw the intruder.
#[tokio::test]
async fn another_device_replaces_the_recovery_key_that_an_unlisted_device_had() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let second = server.add_mac(&phone, "Second Mac").await;
    for device in [&mac, &phone, &second] {
        device.sync().await;
    }
    let calm = phone.client.plan_removal(&[id(&second)]).await.unwrap();
    intruder(&server, &old).await;
    let list = mac.client.devices().await.unwrap();
    mac.client
        .remove_unlisted(list.unlisted[0].id)
        .await
        .unwrap();

    // Agreed to before.
    let keep = remaining(&calm);
    let outcome = phone.client.remove_devices(&calm, &keep, None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::ConfirmAgain);
    let removal = phone.client.plan_removal(&[id(&second)]).await.unwrap();
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    let (key, new) = recovery_key(&phone);
    let done = phone.client.remove_devices(&removal, &keep, Some(&key));
    assert_eq!(done.await.unwrap(), RemovalOutcome::Done);
    assert_recovery_key_replaced(&server, &old, &new).await;
}

/// An intruder that signs itself into the list is still one that knows the recovery key.
#[tokio::test]
async fn removing_a_device_that_came_in_with_the_recovery_key_replaces_it() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let thief = server.device(ThisDevice::Mac);
    let (seen, client) = (mac.clone(), thief.client.clone());
    // It was seen before it was in the list, too.
    thief.wire.before("POST", "/v1/records", async move {
        assert!(seen.sync().await.unlisted_devices);
    });
    client.recover(&old, "My Mac").await.unwrap();
    // As long as it is there, it may be the user's own.
    assert!(!mac.sync().await.recovery_key_exposed);
    let removal = mac.client.plan_removal(&[id(&phone)]).await.unwrap();
    assert_eq!(removal.recovery, RecoveryAdvice::Keep);

    let removal = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    let keep = remaining(&removal);
    let (key, new) = recovery_key(&mac);
    let done = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    assert_recovery_key_replaced(&server, &old, &new).await;
}

/// The user's Mac came back into the account with the recovery key, was looked at, and is retired
/// later. That is no break-in, whichever device does it and whoever hears of it.
#[tokio::test]
async fn a_mac_that_was_recovered_and_reviewed_is_retired_without_a_new_recovery_key() {
    let server = Server::start().await;
    let (mac, text) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let bystander = server.add_mac(&phone, "Other Mac").await;
    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&text, "My Mac").await.unwrap();
    for device in [&mac, &phone, &recovered, &bystander] {
        device.sync().await;
    }
    review(&phone).await;
    let done = remove(&phone, &[id(&recovered)]).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    // This one never looked, and hears only that the Mac came and went.
    assert!(!bystander.sync().await.recovery_key_exposed);
    let done = remove(&bystander, &[id(&mac)]).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    let again = server.device(ThisDevice::Mac);
    again.client.recover(&text, "Recovered").await.unwrap();
}

/// The intruder pairs an accomplice, which removes it. Only the accomplice is there to be found.
#[tokio::test]
async fn an_intruder_that_left_an_accomplice_behind_still_costs_the_recovery_key() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    mac.sync().await;
    review(&mac).await;
    let thief = server.device(ThisDevice::Mac);
    thief.client.recover(&old, "My Mac").await.unwrap();
    let accomplice = server.add_phone(&thief).await;
    // The Mac hears of both, and nobody looks.
    mac.sync().await;
    review(&accomplice).await;
    let done = remove(&accomplice, &[id(&thief)]).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);

    let removal = mac.client.plan_removal(&[id(&accomplice)]).await.unwrap();
    assert_eq!(remaining(&removal).len(), 2);
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    let keep = remaining(&removal);
    let (key, new) = recovery_key(&mac);
    let done = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    phone.sync().await;
    assert_recovery_key_replaced(&server, &old, &new).await;
}

/// The phone was paired after the intruder had come in, by a Mac that hadn't noticed it.
#[tokio::test]
async fn a_new_device_confirms_nobody_until_its_user_does() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let thief = server.device(ThisDevice::Mac);
    thief.client.recover(&old, "My Mac").await.unwrap();
    let phone = server.add_phone(&mac).await;
    let all = ["First Mac", "My Mac"];
    assert_eq!(phone.sync().await.new_devices, all);
    // What this device writes itself confirms nobody.
    phone.client.rename_this_device("Renamed").await.unwrap();
    assert_eq!(phone.sync().await.new_devices, all);
    let removal = phone.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    review(&phone).await;
    assert!(phone.sync().await.new_devices.is_empty());
    let removal = phone.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert_eq!(removal.recovery, RecoveryAdvice::Keep);
}

/// An intruder with the recovery key and the accomplice it paired, both known to the Mac, whose
/// user looks at neither.
async fn intruder_and_accomplice(server: &Server, mac: &Device, old: &str) -> (Device, Device) {
    let thief = server.device(ThisDevice::Mac);
    thief.client.recover(old, "My Mac").await.unwrap();
    let accomplice = server.add_phone(&thief).await;
    mac.sync().await;
    (thief, accomplice)
}

/// Removes a device with a new recovery key, which the plan has to ask for.
async fn remove_with_new_key(device: &Device, gone: &Device) -> (Removal, String) {
    let removal = device.client.plan_removal(&[id(gone)]).await.unwrap();
    assert!(removal.recovery.needs_new_key());
    let keep = remaining(&removal);
    let (key, new) = recovery_key(device);
    let done = device
        .client
        .remove_devices(&removal, &keep, Some(&key))
        .await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    (removal, new)
}

/// All of it happened before the phone was paired.
#[tokio::test]
async fn a_new_device_finds_an_intruder_that_was_thrown_out_before_it_came() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let (thief, accomplice) = intruder_and_accomplice(&server, &mac, &old).await;
    review(&accomplice).await;
    let done = remove(&accomplice, &[id(&thief)]).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    mac.sync().await;
    let phone = server.pair_phone(&mac, "New Phone").await;
    let (_, new) = remove_with_new_key(&phone, &accomplice).await;
    assert_recovery_key_replaced(&server, &old, &new).await;
}

/// Here a device of the user's own is stolen and throws out the intruder that had the key.
#[tokio::test]
async fn an_intruder_counts_that_was_thrown_out_by_the_one_that_goes() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let stolen = server.add_phone(&mac).await;
    let thief = server.device(ThisDevice::Mac);
    thief.client.recover(&old, "My Mac").await.unwrap();
    review(&stolen).await;
    let done = remove(&stolen, &[id(&thief)]).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    mac.sync().await;
    let phone = server.pair_phone(&mac, "New Phone").await;
    let (_, new) = remove_with_new_key(&phone, &stolen).await;
    assert_recovery_key_replaced(&server, &old, &new).await;
}

#[tokio::test]
async fn an_accomplice_goes_with_the_intruder_that_let_it_in() {
    for goes in ["thief", "accomplice"] {
        let server = Server::start().await;
        let (mac, old) = server.mac_with_key().await;
        let (thief, accomplice) = intruder_and_accomplice(&server, &mac, &old).await;
        let phone = server.pair_phone(&mac, "New Phone").await;
        let gone = if goes == "thief" { &thief } else { &accomplice };
        let (removal, new) = remove_with_new_key(&phone, gone).await;
        let left = remaining(&removal);
        assert!(!left.contains(&id(&accomplice)) && left.contains(&id(&mac)));
        assert_eq!(left.contains(&id(&thief)), goes == "accomplice");
        assert_recovery_key_replaced(&server, &old, &new).await;
    }
}

/// Either of the two has a recovery key of its own put in force, so that none of them came in with
/// the present one.
#[tokio::test]
async fn a_replaced_recovery_key_clears_nobody() {
    for by in ["thief", "accomplice"] {
        let server = Server::start().await;
        let (mac, old) = server.mac_with_key().await;
        let (thief, accomplice) = intruder_and_accomplice(&server, &mac, &old).await;
        let setter = if by == "thief" { &thief } else { &accomplice };
        let (key, theirs) = recovery_key(setter);
        setter.client.replace_recovery_key(&key).await.unwrap();
        mac.sync().await;
        let phone = server.pair_phone(&mac, "New Phone").await;
        let (_, new) = remove_with_new_key(&phone, &accomplice).await;
        assert_recovery_key_replaced(&server, &theirs, &new).await;
    }
}

/// It never had the recovery key, and doesn't need it to set another.
#[tokio::test]
async fn a_recovery_key_that_a_stolen_device_set_goes_with_it_on_a_new_device() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let (key, theirs) = recovery_key(&phone);
    phone.client.replace_recovery_key(&key).await.unwrap();
    mac.sync().await;
    let new_phone = server.pair_phone(&mac, "New Phone").await;
    let (_, new) = remove_with_new_key(&new_phone, &phone).await;
    assert_recovery_key_replaced(&server, &theirs, &new).await;
}

/// It never had the first recovery key, but the accomplice came in with the one it set.
#[tokio::test]
async fn whoever_came_in_with_the_recovery_key_of_a_stolen_device_goes_with_it() {
    let server = Server::start().await;
    let (mac, stolen) = server.mac_and_phone().await;
    let (key, theirs) = recovery_key(&stolen);
    stolen.client.replace_recovery_key(&key).await.unwrap();
    let accomplice = server.device(ThisDevice::Mac);
    accomplice.client.recover(&theirs, "My Mac").await.unwrap();
    mac.sync().await;
    let phone = server.pair_phone(&mac, "New Phone").await;
    let (removal, new) = remove_with_new_key(&phone, &stolen).await;
    let left: HashSet<_> = remaining(&removal).into_iter().collect();
    assert_eq!(left, HashSet::from([id(&mac), id(&phone)]));
    assert_recovery_key_replaced(&server, &theirs, &new).await;
}

/// The first key was the user's, so whoever set up the account has nothing to do with who came in
/// with it.
#[tokio::test]
async fn a_recovered_device_stays_when_the_one_that_made_the_account_is_retired() {
    let server = Server::start().await;
    let (first, text) = server.mac_with_key().await;
    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&text, "My Mac").await.unwrap();
    first.sync().await;
    let phone = server.pair_phone(&first, "New Phone").await;
    let third = server.add_mac(&phone, "Third Mac").await;
    let removal = third.client.plan_removal(&[id(&first)]).await.unwrap();
    assert!(remaining(&removal).contains(&id(&recovered)));
}

/// The database is written before the Keychain. If Daze is stopped in between, the Keychain says
/// that the list is still the one that the user confirmed.
#[tokio::test]
async fn what_a_device_does_itself_confirms_nobody_it_has_not_shown() {
    use daze_core::platform::SecretStore;
    let server = Server::start().await;
    let (mut mac, old) = server.mac_with_key().await;
    review(&mac).await;
    let before = mac.secrets.get(custody::ACCOUNT_SECRET).unwrap().unwrap();
    let thief = server.device(ThisDevice::Mac);
    thief.client.recover(&old, "My Mac").await.unwrap();
    assert_eq!(mac.sync().await.new_devices, ["My Mac"]);
    mac.secrets.set(custody::ACCOUNT_SECRET, &before).unwrap();
    mac.restart();
    mac.client.rename_this_device("Renamed").await.unwrap();
    let phone = server.add_phone(&mac).await;
    phone.sync().await;
    assert_eq!(mac.sync().await.new_devices, ["My Mac", "Phone"]);
    let removal = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    assert!(remaining(&removal).contains(&id(&phone)));
}

/// The old Mac pairs a phone, is stolen and lets in an accomplice. The phone pairs the next Mac,
/// and there the old one is removed.
#[tokio::test]
async fn what_a_device_let_in_after_it_was_stolen_goes_with_it_on_a_device_paired_later() {
    let server = Server::start().await;
    let (old_mac, phone) = server.mac_and_phone().await;
    let accomplice = server.pair_phone(&old_mac, "Accomplice").await;
    phone.sync().await;
    let next = server.add_mac(&phone, "Next Mac").await;
    let removal = next.client.plan_removal(&[id(&old_mac)]).await.unwrap();
    let left = remaining(&removal);
    // The phone is in the user's hands: it has just paired this Mac.
    assert!(left.contains(&id(&phone)) && left.contains(&id(&next)));
    assert!(!left.contains(&id(&accomplice)));
    assert_eq!(removal.recovery, RecoveryAdvice::Keep);
}

/// One was recovered, and each is retired by another on which the user has confirmed the list.
#[tokio::test]
async fn confirmed_devices_are_retired_without_a_new_recovery_key() {
    let server = Server::start().await;
    let (first, text) = server.mac_with_key().await;
    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&text, "My Mac").await.unwrap();
    let phone = server.add_phone(&recovered).await;
    let next = server.add_mac(&phone, "Next Mac").await;
    review(&phone).await;
    for gone in [&first, &recovered] {
        let done = remove(&phone, &[id(gone)]).await;
        assert_eq!(done.unwrap(), RemovalOutcome::Done);
    }
    next.sync().await;
    review(&next).await;
    let done = remove(&next, &[id(&phone)]).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    let again = server.device(ThisDevice::Mac);
    again.client.recover(&text, "Recovered").await.unwrap();
}

/// There is a recovered Mac, and there was an intruder that the Mac's user has dealt with. Neither
/// has to do with a phone that was only paired.
#[tokio::test]
async fn a_paired_device_is_removed_without_a_new_recovery_key_by_one_that_confirmed_nobody() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let plain = server.add_phone(&mac).await;
    let (thief, accomplice) = intruder_and_accomplice(&server, &mac, &old).await;
    review(&accomplice).await;
    remove(&accomplice, &[id(&thief)]).await.unwrap();
    let (_, new) = remove_with_new_key(&mac, &accomplice).await;
    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&new, "Recovered").await.unwrap();
    mac.sync().await;
    let phone = server.pair_phone(&mac, "New Phone").await;
    let list = phone.client.devices().await.unwrap();
    let new_ones = list.devices.iter().filter(|device| device.is_new);
    assert_eq!(new_ones.count(), 3);
    // The key was replaced in the course of that, which the user is asked about.
    let removal = phone.client.plan_removal(&[id(&plain)]).await.unwrap();
    let RecoveryAdvice::AskAboutChange { by: Some(by), .. } = &removal.recovery else {
        panic!("{:?}", removal.recovery);
    };
    assert_eq!(by.keys.id(), id(&mac));
    let keep = remaining(&removal);
    assert_eq!(keep.len(), 3);
    let done = phone.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    // Agreeing to that has confirmed all that stay, and the change.
    let removal = phone.client.plan_removal(&[id(&recovered)]).await.unwrap();
    assert_eq!(removal.recovery, RecoveryAdvice::Keep);
}

/// The Mac removes the intruder along with an old device and breaks off, at every point it can.
/// The phone never saw the intruder, and finishes the removal.
#[tokio::test]
async fn a_removal_finished_by_another_device_replaces_the_recovery_key_too() {
    for step in 1.. {
        let server = Server::start().await;
        let (mac, old) = server.mac_with_key().await;
        let phone = server.add_phone(&mac).await;
        let second = server.add_mac(&phone, "Second Mac").await;
        for device in [&mac, &phone] {
            device.sync().await;
        }
        intruder(&server, &old).await;
        let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
        let keep = remaining(&removal);
        let (key, _) = recovery_key(&mac);
        mac.wire.cut_after(step, Fault::AnswerLost);
        let result = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
        if result.is_ok() {
            assert!(step > 6, "only {step} steps");
            break;
        }
        server.clock.advance(11 * 60);
        phone.sync().await;
        if phone.client.devices().await.unwrap().devices.len() == 2 {
            // The commit had gone through.
            continue;
        }
        let removal = phone.client.plan_removal(&[id(&second)]).await.unwrap();
        assert!(removal.recovery.needs_new_key(), "at {step}");
        let (key, new) = recovery_key(&phone);
        let done = phone.client.remove_devices(&removal, &keep, Some(&key));
        assert_eq!(done.await.unwrap(), RemovalOutcome::Done);
        assert_recovery_key_replaced(&server, &old, &new).await;
    }
}

/// Two devices are gone from the server, and only one of them was in the list.
#[tokio::test]
async fn an_intruder_isnt_hidden_by_a_device_that_signed_out() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let second = server.add_mac(&phone, "Second Mac").await;
    for device in [&mac, &phone, &second] {
        device.sync().await;
    }
    intruder(&server, &old).await;
    let list = mac.client.devices().await.unwrap();
    mac.client
        .remove_unlisted(list.unlisted[0].id)
        .await
        .unwrap();
    let left = id(&second);
    second.client.leave().await.unwrap();
    let removal = phone.client.plan_removal(&[left]).await.unwrap();
    assert_eq!(removal.recovery, RecoveryAdvice::MustReplaceAnyway);
    let keep = remaining(&removal);
    let (key, new) = recovery_key(&phone);
    let done = phone.client.remove_devices(&removal, &keep, Some(&key));
    assert_eq!(done.await.unwrap(), RemovalOutcome::Done);
    assert_recovery_key_replaced(&server, &old, &new).await;
}

/// Devices that never touched the recovery key are retired, one by each of two others. The second
/// removal breaks off at every point it can, and the first device finishes it. The user is never
/// asked for a new recovery key.
#[tokio::test]
async fn ordinary_removals_never_cost_the_recovery_key() {
    for step in 1.. {
        let server = Server::start().await;
        let (mac, text) = server.mac_with_key().await;
        let phone = server.add_phone(&mac).await;
        let old_mac = server.add_mac(&phone, "Old Mac").await;
        let older_mac = server.add_mac(&phone, "Older Mac").await;
        for device in [&mac, &phone] {
            device.sync().await;
        }
        let done = remove(&mac, &[id(&old_mac)]).await;
        assert_eq!(done.unwrap(), RemovalOutcome::Done);
        phone.sync().await;
        let gone = id(&older_mac);
        let removal = phone.client.plan_removal(&[gone]).await.unwrap();
        assert_eq!(removal.recovery, RecoveryAdvice::Keep);
        let keep = remaining(&removal);
        phone.wire.cut_after(step, Fault::AnswerLost);
        let result = phone.client.remove_devices(&removal, &keep, None).await;
        phone.wire.repair();
        // What an open rotation holds up for ten minutes.
        server.clock.advance(11 * 60);

        assert!(!mac.sync().await.recovery_key_exposed);
        let list = mac.client.devices().await.unwrap();
        if list.devices.iter().any(|device| device.id == gone) {
            let done = remove(&mac, &[gone]).await;
            assert_eq!(done.unwrap(), RemovalOutcome::Done, "at {step}");
        }
        let resumed = phone.client.resume_removal().await.unwrap();
        assert_ne!(resumed, Some(RemovalOutcome::ConfirmAgain), "at {step}");
        for device in [&mac, &phone] {
            let report = device.sync().await;
            assert!(!report.recovery_key_exposed && !report.removal_needed);
        }
        let again = server.device(ThisDevice::Mac);
        again.client.recover(&text, "Recovered").await.unwrap();
        if result.is_ok() {
            assert!(step > 6, "only {step} steps");
            break;
        }
    }
}

/// The recovery key was replaced on its own after the intruder was removed. The account key is
/// still to be replaced, which an ordinary removal does without yet another recovery key.
#[tokio::test]
async fn a_replaced_recovery_key_settles_the_matter_of_an_intruder() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let second = server.add_mac(&phone, "Second Mac").await;
    intruder(&server, &old).await;
    let list = mac.client.devices().await.unwrap();
    mac.client
        .remove_unlisted(list.unlisted[0].id)
        .await
        .unwrap();
    let (key, new) = recovery_key(&mac);
    mac.client.replace_recovery_key(&key).await.unwrap();
    for device in [&mac, &phone] {
        let report = device.sync().await;
        assert!(report.removal_needed && !report.recovery_key_exposed);
    }
    let done = remove(&phone, &[id(&second)]).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    assert!(!phone.sync().await.removal_needed);
    assert_recovery_key_replaced(&server, &old, &new).await;
}

/// The user asks for new keys, and nothing else gives a reason for it: nobody is out, and the
/// server sees no need. It breaks off at every point it can.
#[tokio::test]
async fn keys_are_replaced_because_the_user_asks_for_it() {
    for step in 1.. {
        let server = Server::start().await;
        let (mut mac, old) = server.mac_with_key().await;
        let phone = server.add_phone(&mac).await;
        assert!(!mac.sync().await.removal_needed);
        let removal = mac.client.plan_removal(&[]).await.unwrap();
        let keep = remaining(&removal);
        let without = mac.client.remove_devices(&removal, &keep, None).await;
        assert_eq!(without.unwrap_err(), Error::NewRecoveryKeyNeeded);
        let before = mac.account_key().generation();
        let (key, new) = recovery_key(&mac);
        mac.wire.cut_after(step, Fault::AnswerLost);
        let result = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
        mac.wire.repair();
        if result.is_err() {
            mac.restart();
            mac.client.resume_removal().await.unwrap();
        }
        assert_eq!(mac.client.resume_removal().await.unwrap(), None);
        assert!(mac.account_key().generation() > before, "at {step}");
        phone.sync().await;
        assert_recovery_key_replaced(&server, &old, &new).await;
        if result.is_ok() {
            assert!(step > 6, "only {step} steps");
            break;
        }
    }
}

/// The device to remove is gone already, thanks to the phone. That doesn't settle the matter of
/// the intruder.
#[tokio::test]
async fn a_removal_that_another_device_did_isnt_done_while_the_recovery_key_is_exposed() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let second = server.add_mac(&phone, "Second Mac").await;
    for device in [&mac, &phone, &second] {
        device.sync().await;
    }
    let removal = mac.client.plan_removal(&[id(&second)]).await.unwrap();
    let keep = remaining(&removal);
    mac.wire.cut_after(1, Fault::Dropped);
    let cut = mac.client.remove_devices(&removal, &keep, None).await;
    assert_eq!(cut.unwrap_err(), Error::Offline);
    mac.wire.repair();
    let done = remove(&phone, &[id(&second)]).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    intruder(&server, &old).await;

    let resumed = mac.client.resume_removal().await.unwrap();
    assert_eq!(resumed, Some(RemovalOutcome::ConfirmAgain));
    let removal = mac.client.plan_removal(&[]).await.unwrap();
    let (key, new) = recovery_key(&mac);
    let done = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(done.unwrap(), RemovalOutcome::Done);
    assert_recovery_key_replaced(&server, &old, &new).await;
    assert_eq!(mac.client.resume_removal().await.unwrap(), None);
}

/// The user wrote a new recovery key down. Another device has removed the thief before this one
/// got to it, but that paper is still what they will reach for.
#[tokio::test]
async fn a_recovery_key_that_was_written_down_comes_into_force() {
    let server = Server::start().await;
    let (mac, phone, thief) = three(&server).await;
    for device in [&mac, &phone] {
        device.sync().await;
        review(device).await;
    }
    let (thiefs_key, _) = recovery_key(&thief);
    thief
        .client
        .replace_recovery_key(&thiefs_key)
        .await
        .unwrap();
    let removal = mac.client.plan_removal(&[id(&thief)]).await.unwrap();
    let keep = remaining(&removal);
    let (key, text) = recovery_key(&mac);
    mac.wire.cut_after(2, Fault::Dropped);
    let cut = mac.client.remove_devices(&removal, &keep, Some(&key)).await;
    assert_eq!(cut.unwrap_err(), Error::Offline);
    let others = phone.client.plan_removal(&[id(&thief)]).await.unwrap();
    let (phones_key, _) = recovery_key(&phone);
    phone
        .client
        .remove_devices(&others, &keep, Some(&phones_key))
        .await
        .unwrap();
    mac.wire.repair();
    let done = mac.client.resume_removal().await.unwrap();
    assert_eq!(done, Some(RemovalOutcome::Done));
    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&text, "Recovered").await.unwrap();
}

/// A member has used up the list's room with new names for itself.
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
    // Renaming is what doesn't work, and it says so. The rest of the sync does.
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

    // The culprit can still go.
    remove(&mac, &[crate::removal::id(&thief)]).await.unwrap();
}

/// Who came in with the recovery key hasn't seen anything that happened before.
#[tokio::test]
async fn after_a_recovery_the_user_is_asked_about_devices_thrown_out_long_ago() {
    let server = Server::start().await;
    let (mac, text) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    phone.sync().await;
    let thief = server.add_mac(&phone, "Second Mac").await;
    thief.sync().await;
    remove(&thief, &[id(&phone)]).await.unwrap();
    let recovered = server.device(ThisDevice::Mac);
    recovered.client.recover(&text, "Recovered").await.unwrap();
    let names = |devices: &[daze_crypto::RosterDevice]| -> Vec<String> {
        devices.iter().map(|device| device.name.clone()).collect()
    };
    let removal = recovered.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert_eq!(names(&removal.perhaps_wrongly_removed), ["Phone"]);
    // Once the user has looked, there is nothing left to ask.
    review(&recovered).await;
    let removal = recovered.client.plan_removal(&[id(&thief)]).await.unwrap();
    assert!(removal.perhaps_wrongly_removed.is_empty());
}

/// An app that can't store what comes in.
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
    intruder(&server, &text).await;
    spoil(&server).await;
    let report = mac.client.sync(&Broken).await.unwrap();
    assert_eq!(report.incomplete, Some(Error::Damaged));
    assert!(report.roster_alarm && report.unlisted_devices && report.recovery_key_exposed);
}
