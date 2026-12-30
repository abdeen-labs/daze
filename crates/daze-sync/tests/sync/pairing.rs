//! Adding devices, and everybody who shouldn't be added.

use daze_crypto::pairing::JoiningIphone;
use daze_crypto::{DeviceKeys, os_random};

use crate::common::*;
use daze_sync::*;

#[tokio::test]
async fn both_ways_of_pairing_lead_to_the_same_account() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.add_mac(&phone, "Second Mac").await;
    second.save(&crate::records::rule("r1", "Meetings"));
    second.sync().await;
    // Its name comes with its first sync.
    phone.sync().await;
    // The phone and the second Mac have confirmed nobody yet, whoever let them in.
    assert_eq!(phone.sync().await.new_devices, ["First Mac", "Second Mac"]);
    assert_eq!(second.sync().await.new_devices, ["First Mac", "Phone"]);
    let list = phone.client.devices().await.unwrap();
    phone.client.mark_reviewed(&list).await.unwrap();
    let third = server.add_mac(&phone, "Third Mac").await;
    third.sync().await;
    for device in [&mac, &phone] {
        let report = device.sync().await;
        let rule: kinds::RuleRecord = device.shown("r1").unwrap();
        assert_eq!(rule.name, "Meetings");
        // Whoever has confirmed the list and then approves a device needn't be told about it.
        let is_told = device.kind == ThisDevice::Mac;
        assert_eq!(report.new_devices.len(), if is_told { 2 } else { 0 });
        let list = device.client.devices().await.unwrap();
        let names: Vec<_> = list.devices.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, ["First Mac", "Phone", "Second Mac", "Third Mac"]);
    }
}

#[tokio::test]
async fn a_lost_answer_at_any_step_doesnt_stop_a_pairing() {
    let server = Server::start().await;
    let mac = server.mac().await;
    for (on_mac, method, end) in [
        (true, "POST", "/v1/pairing"),
        (true, "POST", "/approve"),
        (false, "POST", "/claim"),
    ] {
        let phone = server.device(ThisDevice::Iphone);
        let wire = if on_mac { &mac.wire } else { &phone.wire };
        wire.fault(method, end, Fault::AnswerLost);
        let mut invite = mac.client.show_invite().await.unwrap();
        let code = invite.code().unwrap();
        let mut joining = phone.client.scan_invite(&code, "Phone").unwrap();
        phone.client.check_joining(&mut joining).await.unwrap();
        mac.client.check_invite(&mut invite).await.unwrap();
        let progress = phone.client.check_joining(&mut joining).await.unwrap();
        assert_eq!(progress, JoinProgress::Joined);
        phone.sync().await;
    }
}

/// The approval arrives, but the phone never hears of it and asks again later.
#[tokio::test]
async fn an_approval_can_be_repeated_after_the_connection_broke() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let new = server.device(ThisDevice::Mac);
    let mut joining = new.client.show_joining_code("Second Mac").await.unwrap();
    let code = joining.code().unwrap();
    let mut scanned = phone.client.scan_mac_code(&code).unwrap();
    // The account, then the approval.
    phone.wire.cut_after(2, Fault::AnswerLost);
    let error = phone.client.approve_mac(&mut scanned).await.unwrap_err();
    assert_eq!(error, Error::Offline);
    new.client.check_joining(&mut joining).await.unwrap();
    new.client.rename_this_device("New Mac").await.unwrap();
    phone.wire.repair();
    let id = phone.client.approve_mac(&mut scanned).await.unwrap();
    assert_eq!(id, new.client.device_id().unwrap());
    for device in [&mac, &phone] {
        device.sync().await;
        assert_eq!(device.client.devices().await.unwrap().devices.len(), 3);
    }
}

#[tokio::test]
async fn an_approval_starts_over_when_the_device_list_changed() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.wire.before("POST", "/approve", async move {
        phone.client.rename_this_device("My phone").await.unwrap();
    });
    let second = server.add_phone(&mac).await;
    let list = second.client.devices().await.unwrap();
    assert!(list.devices.iter().any(|it| it.name == "My phone"));
}

#[tokio::test]
async fn a_code_is_good_for_five_minutes_on_both_sides() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let new_phone = server.device(ThisDevice::Iphone);
    let new_mac = server.device(ThisDevice::Mac);
    let mut invite = mac.client.show_invite().await.unwrap();
    let mut joining = new_mac.client.show_joining_code("Mac").await.unwrap();
    let mac_code = joining.code().unwrap();
    let mut scanned = phone.client.scan_mac_code(&mac_code).unwrap();

    server.clock.advance(301);
    let code = invite.code().unwrap();
    let late = new_phone.client.scan_invite(&code, "Phone").err();
    assert_eq!(late, Some(Error::PairingExpired));
    let late = phone.client.scan_mac_code(&mac_code).err();
    assert_eq!(late, Some(Error::PairingExpired));
    let late = phone.client.approve_mac(&mut scanned).await;
    assert_eq!(late.unwrap_err(), Error::PairingExpired);

    server.clock.advance(60);
    let late = new_mac.client.check_joining(&mut joining).await;
    assert_eq!(late.unwrap_err(), Error::PairingExpired);
    let late = mac.client.check_invite(&mut invite).await;
    assert_eq!(late.unwrap_err(), Error::PairingExpired);
    assert!(joining.code().is_none() && invite.code().is_none());
}

/// The server holds the approval back until the code is old, by the new device's own clock.
#[tokio::test]
async fn an_approval_that_comes_too_late_is_refused() {
    let server = Server::start().await;
    let (_, phone) = server.mac_and_phone().await;
    let new = server.device(ThisDevice::Mac);
    let mut joining = new.client.show_joining_code("Mac").await.unwrap();
    let code = joining.code().unwrap();
    let mut scanned = phone.client.scan_mac_code(&code).unwrap();
    phone.client.approve_mac(&mut scanned).await.unwrap();
    new.clock_error
        .store(400, std::sync::atomic::Ordering::SeqCst);
    let late = new.client.check_joining(&mut joining).await;
    assert_eq!(late.unwrap_err(), Error::PairingExpired);
    assert_eq!(new.client.membership().unwrap(), Membership::None);
}

#[tokio::test]
async fn a_code_for_the_other_kind_of_device_is_refused() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let new_phone = server.device(ThisDevice::Iphone);
    let new_mac = server.device(ThisDevice::Mac);
    let invite = mac.client.show_invite().await.unwrap().code().unwrap();
    let joining = new_mac.client.show_joining_code("Mac").await.unwrap();
    let mac_code = joining.code().unwrap();
    for refused in [
        phone.client.scan_mac_code(&invite).err(),
        new_phone.client.scan_invite(&mac_code, "Phone").err(),
        phone.client.scan_mac_code("https://example.test").err(),
    ] {
        assert_eq!(refused, Some(Error::WrongCode));
    }
    let already = phone.client.scan_invite(&invite, "Phone").err();
    assert_eq!(already, Some(Error::AlreadySetUp));
}

/// Somebody photographed the screen and was faster.
#[tokio::test]
async fn the_second_iphone_to_use_a_code_raises_the_alarm() {
    let server = Server::start().await;
    let mac = server.mac().await;
    let thief = server.device(ThisDevice::Iphone);
    let phone = server.device(ThisDevice::Iphone);
    let mut invite = mac.client.show_invite().await.unwrap();
    let code = invite.code().unwrap();
    let mut stolen = thief.client.scan_invite(&code, "Thief").unwrap();
    thief.client.check_joining(&mut stolen).await.unwrap();

    let mut joining = phone.client.scan_invite(&code, "Phone").unwrap();
    let error = phone.client.check_joining(&mut joining).await.unwrap_err();
    assert_eq!(error, Error::PairingCodeUsed);
    assert!(error.is_alarm());
    // It is over, and not something to keep trying.
    let after = phone.client.check_joining(&mut joining).await;
    assert_eq!(after.unwrap_err(), Error::PairingOver);

    // The code goes off the screen as soon as it is used, and the list says by whom.
    mac.client.check_invite(&mut invite).await.unwrap();
    assert!(invite.code().is_none());
    assert_eq!(mac.client.devices().await.unwrap().devices.len(), 2);
}

/// Whoever knows the session but not the secret in the code, such as the server.
#[tokio::test]
async fn an_iphone_that_never_saw_the_code_is_not_let_in() {
    let server = Server::start().await;
    let mac = server.mac().await;
    let mut invite = mac.client.show_invite().await.unwrap();
    let code = invite.code().unwrap();
    let phone = server.device(ThisDevice::Iphone);
    let mut joining = phone.client.scan_invite(&code, "Phone").unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();

    // The server puts another device's keys in the place of the phone's.
    let keys = DeviceKeys::generate(&mut os_random());
    let iphone = JoiningIphone::scan(&code, &keys, server.now()).unwrap();
    assert_eq!(iphone.claim(&keys).device, *keys.public());
    sqlx::query(
        "UPDATE pairing_sessions SET new_device_id = $1, new_signing_key = $2, new_sealing_key = $3
         WHERE proof IS NOT NULL",
    )
    .bind(keys.id().as_bytes().as_slice())
    .bind(keys.public().signing().as_slice())
    .bind(keys.public().sealing().as_slice())
    .execute(&server.db.pool)
    .await
    .unwrap();

    let error = mac.client.check_invite(&mut invite).await.unwrap_err();
    assert_eq!(error, Error::PairingNotGenuine);
    assert!(error.is_alarm() && invite.code().is_none());
    assert_eq!(mac.client.devices().await.unwrap().devices.len(), 1);
    let after = mac.client.check_invite(&mut invite).await;
    assert_eq!(after.unwrap_err(), Error::PairingOver);
}

/// The server answers the new Mac with something of its own making.
#[tokio::test]
async fn a_new_mac_accepts_neither_a_made_up_key_nor_another_device_list() {
    let server = Server::start().await;
    let (_, phone) = server.mac_and_phone().await;
    let old_roster: (Vec<u8>, i64) = sqlx::query_as("SELECT sealed, version FROM records")
        .fetch_one(&server.db.pool)
        .await
        .unwrap();
    for made_up in ["key", "roster"] {
        let new = server.device(ThisDevice::Mac);
        let mut joining = new.client.show_joining_code("Mac").await.unwrap();
        let code = joining.code().unwrap();
        let mut scanned = phone.client.scan_mac_code(&code).unwrap();
        phone.client.approve_mac(&mut scanned).await.unwrap();
        let mut other: Option<(Vec<u8>, i64)> = None;
        if made_up == "key" {
            // Its last byte is part of the signature.
            sqlx::query(
                "UPDATE pairing_sessions SET sealed_key =
                     set_byte(sealed_key, 204, (get_byte(sealed_key, 204) + 1) % 256)
                 WHERE sealed_key IS NOT NULL",
            )
            .execute(&server.db.pool)
            .await
            .unwrap();
        } else {
            let now = sqlx::query_as("SELECT sealed, version FROM records")
                .fetch_one(&server.db.pool)
                .await
                .unwrap();
            other = Some(now);
            set_roster(&server, &old_roster).await;
        }
        let error = new.client.check_joining(&mut joining).await.unwrap_err();
        assert_eq!(error, Error::PairingNotGenuine, "{made_up}");
        assert_eq!(new.client.membership().unwrap(), Membership::None);
        assert!(!new.secrets.keys().contains(&custody::ACCOUNT_SECRET.into()));
        if let Some(roster) = other {
            set_roster(&server, &roster).await;
        }
    }
}

pub async fn set_roster(server: &Server, (sealed, version): &(Vec<u8>, i64)) {
    sqlx::query(
        "UPDATE records SET sealed = $1, version = $2
         WHERE record_id IN (SELECT roster_id FROM accounts)",
    )
    .bind(sealed)
    .bind(version)
    .execute(&server.db.pool)
    .await
    .unwrap();
}

/// An old list could bring a removed device back.
#[tokio::test]
async fn an_old_device_list_raises_the_alarm_and_isnt_used() {
    let server = Server::start().await;
    let mac = server.mac().await;
    let old: (Vec<u8>, i64) = sqlx::query_as("SELECT sealed, version FROM records")
        .fetch_one(&server.db.pool)
        .await
        .unwrap();
    let _phone = server.add_phone(&mac).await;
    mac.sync().await;
    let present = sqlx::query_as("SELECT sealed, version FROM records")
        .fetch_one(&server.db.pool)
        .await
        .unwrap();

    set_roster(&server, &old).await;
    let list = mac.client.devices().await.unwrap();
    assert!(list.is_alarming);
    assert_eq!(list.devices.len(), 2);
    // Everything else goes on, and the alarm lasts until there is a good list again.
    assert!(mac.sync().await.roster_alarm);
    set_roster(&server, &present).await;
    mac.client.rename_this_device("My Mac").await.unwrap();
    assert!(!mac.client.devices().await.unwrap().is_alarming);
}

/// Logs in with the recovery key, but never signs itself into the list.
pub async fn intruder(server: &Server, key: &str) {
    let thief = server.device(ThisDevice::Mac);
    thief.wire.cut_after(1, Fault::AnswerLost);
    thief.client.recover(key, "Thief").await.unwrap_err();
}

pub async fn roster(server: &Server) -> (Vec<u8>, i64) {
    sqlx::query_as(
        "SELECT sealed, version FROM records
         WHERE record_id IN (SELECT roster_id FROM accounts)",
    )
    .fetch_one(&server.db.pool)
    .await
    .unwrap()
}

/// Spoiling the list must not also hide the device that it doesn't have.
#[tokio::test]
async fn a_spoiled_device_list_hides_neither_itself_nor_an_intruder() {
    let server = Server::start().await;
    let (mut mac, key) = server.mac_with_key().await;
    let old = roster(&server).await;
    let _phone = server.add_phone(&mac).await;
    mac.sync().await;
    let good = roster(&server).await;
    intruder(&server, &key).await;

    let mut unreadable = good.clone();
    unreadable.0[60] ^= 1;
    // Another account's list, encrypted with this one's key under the version that is known.
    let account = mac.account_key();
    let made_up = daze_crypto::VerifiedRoster::create(
        account.account_id(),
        &DeviceKeys::generate(&mut os_random()),
        daze_crypto::RecoveryKey::from_text(&key)
            .unwrap()
            .recipient(),
        server.now(),
    );
    let id = account.id_key().record_id(RecordKind::ROSTER, "");
    let content = made_up.to_record().unwrap();
    let sealed = account
        .record_key()
        .seal(id, good.1 as u64, &content, &mut os_random())
        .unwrap();
    for (name, spoiled) in [
        ("unreadable", unreadable),
        ("old", old),
        ("made up", (sealed, good.1)),
    ] {
        set_roster(&server, &spoiled).await;
        let report = mac.sync().await;
        assert!(report.roster_alarm, "{name}");
        assert!(report.unlisted_devices, "{name}");
        // It is there after a restart, and what was trusted before still is.
        mac.restart();
        let known = mac.client.known_devices().unwrap();
        assert!(known.is_alarming, "{name}");
        assert_eq!(known.devices.len(), 2, "{name}");
        let list = mac.client.devices().await.unwrap();
        assert!(list.is_alarming, "{name}");
        assert_eq!(list.unlisted.len(), 1, "{name}");

        set_roster(&server, &good).await;
        let report = mac.sync().await;
        assert!(!report.roster_alarm, "{name}");
        assert!(report.unlisted_devices, "{name}");
    }
    // The intruder can be locked out while the list is spoiled.
    let spoiled = (vec![1; 300], good.1);
    set_roster(&server, &spoiled).await;
    let list = mac.client.devices().await.unwrap();
    let intruder = list.unlisted[0].id;
    mac.client.remove_unlisted(intruder).await.unwrap();
    let report = mac.sync().await;
    assert!(report.roster_alarm && !report.unlisted_devices);
}

/// The server sends a spoiled list among the changes and a good one when asked directly.
#[tokio::test]
async fn an_alarm_is_reported_even_if_the_list_is_good_again_by_the_end() {
    let server = Server::start().await;
    let mac = server.mac().await;
    mac.sync().await;
    let good = roster(&server).await;
    set_roster(&server, &(vec![1; 300], good.1)).await;
    for table in [
        "UPDATE records SET change_seq = change_seq + 1000",
        "UPDATE accounts SET change_seq = change_seq + 1000",
    ] {
        sqlx::query(table).execute(&server.db.pool).await.unwrap();
    }
    let pool = server.db.pool.clone();
    mac.wire.before("GET", "/v1/devices", async move {
        sqlx::query("UPDATE records SET sealed = $1")
            .bind(good.0)
            .execute(&pool)
            .await
            .unwrap();
    });
    assert!(mac.sync().await.roster_alarm);
    assert!(!mac.sync().await.roster_alarm);
}

/// A waiting rename has to read the list first. That it can't mustn't end the sync before the
/// report.
#[tokio::test]
async fn a_waiting_rename_doesnt_keep_the_alarm_from_being_reported() {
    let server = Server::start().await;
    let (mac, key) = server.mac_with_key().await;
    intruder(&server, &key).await;
    mac.wire
        .offline
        .store(true, std::sync::atomic::Ordering::SeqCst);
    mac.client.rename_this_device("My Mac").await.unwrap();
    mac.wire.repair();
    let good = roster(&server).await;
    set_roster(&server, &(vec![1; 300], good.1 + 1)).await;
    let report = mac.sync().await;
    assert!(report.roster_alarm && report.unlisted_devices);
}
