//! Device pairing flows and pairing security tests.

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
    // The new Mac publishes its name on its first sync.
    phone.sync().await;
    // A newly joined device treats existing devices as known.
    assert!(second.sync().await.new_devices.is_empty());
    // The approving device treats the new device as known; other devices flag it as new.
    assert!(phone.sync().await.new_devices.is_empty());
    assert_eq!(mac.sync().await.new_devices, ["Second Mac"]);
    for device in [&mac, &phone, &second] {
        let rule: kinds::RuleRecord = device.shown("r1").unwrap();
        assert_eq!(rule.name, "Meetings");
        let list = device.client.devices().await.unwrap();
        let names: Vec<_> = list.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, ["First Mac", "Phone", "Second Mac"]);
    }
}

#[tokio::test]
async fn a_device_that_just_joined_isnt_asked_about_the_one_that_let_it_in() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    assert!(phone.sync().await.new_devices.is_empty());
    let list = phone.client.devices().await.unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|device| !device.is_new));
    // Subsequent roster updates by existing devices still do not flag them as new.
    mac.client.rename_this_device("My Mac").await.unwrap();
    assert!(phone.sync().await.new_devices.is_empty());
}

#[tokio::test]
async fn acknowledging_covers_only_the_devices_that_were_shown() {
    let server = Server::start().await;
    let (mut mac, phone) = server.mac_and_phone().await;
    mac.sync().await;
    server.add_mac(&phone, "Second Mac").await.sync().await;
    let shown = mac.client.devices().await.unwrap();
    let shown: Vec<DeviceId> = shown
        .iter()
        .filter(|it| it.is_new)
        .map(|it| it.id)
        .collect();
    assert_eq!(shown.len(), 1);
    // Another device joins after the list was displayed to the user.
    server.add_mac(&phone, "Third Mac").await.sync().await;
    assert_eq!(mac.sync().await.new_devices, ["Second Mac", "Third Mac"]);
    mac.client.acknowledge_devices(&shown).await.unwrap();
    mac.restart();
    assert_eq!(mac.sync().await.new_devices, ["Third Mac"]);
    // Acknowledgment state is per device.
    let fourth = server.add_phone(&mac).await;
    fourth.sync().await;
    assert_eq!(phone.sync().await.new_devices, ["Phone"]);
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

/// Verifies that approving a Mac is idempotent when the initial approval response is lost.
#[tokio::test]
async fn an_approval_can_be_repeated_after_the_connection_broke() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let new = server.device(ThisDevice::Mac);
    let mut joining = new.client.show_joining_code("Second Mac").await.unwrap();
    let code = joining.code().unwrap();
    let mut scanned = phone.client.scan_mac_code(&code).unwrap();
    // Fault the second request: account refresh, then pairing approval.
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
        assert_eq!(device.client.devices().await.unwrap().len(), 3);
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
    assert!(list.iter().any(|it| it.name == "My phone"));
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

/// Verifies that the joining device rejects an approval after the pairing code expires on its
/// own clock.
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

/// Verifies that a pairing code claimed by a second device reports `PairingCodeUsed` and
/// terminates the session.
#[tokio::test]
async fn the_second_iphone_to_use_a_code_is_told() {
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
    // The session is terminated and cannot be retried.
    let after = phone.client.check_joining(&mut joining).await;
    assert_eq!(after.unwrap_err(), Error::PairingOver);

    // The invite code is invalidated once claimed, and the claiming device appears in the roster.
    mac.client.check_invite(&mut invite).await.unwrap();
    assert!(invite.code().is_none());
    assert_eq!(mac.client.devices().await.unwrap().len(), 2);
}

/// Verifies that the server cannot substitute another device's keys into a pairing claim.
#[tokio::test]
async fn an_iphone_that_never_saw_the_code_is_not_let_in() {
    let server = Server::start().await;
    let mac = server.mac().await;
    let mut invite = mac.client.show_invite().await.unwrap();
    let code = invite.code().unwrap();
    let phone = server.device(ThisDevice::Iphone);
    let mut joining = phone.client.scan_invite(&code, "Phone").unwrap();
    phone.client.check_joining(&mut joining).await.unwrap();

    // Server replaces the claimed device keys with an attacker's keys.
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
    assert!(invite.code().is_none());
    assert_eq!(mac.client.devices().await.unwrap().len(), 1);
    let after = mac.client.check_invite(&mut invite).await;
    assert_eq!(after.unwrap_err(), Error::PairingOver);
}

/// Verifies that a joining Mac rejects a forged sealed key or a mismatched roster from the
/// server.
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
            // Corrupt the last byte of the sealed key signature.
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

/// Registers an unlisted device via recovery login without appending it to the roster.
pub async fn intruder(server: &Server, key: &str) -> DeviceId {
    let known: Vec<Vec<u8>> = device_ids(server).await;
    let thief = server.device(ThisDevice::Mac);
    thief.wire.cut_after(1, Fault::AnswerLost);
    thief.client.recover(key, "Thief").await.unwrap_err();
    let all = device_ids(server).await;
    let new = all.iter().find(|id| !known.contains(id)).unwrap();
    DeviceId::from_bytes(new.as_slice().try_into().unwrap())
}

async fn device_ids(server: &Server) -> Vec<Vec<u8>> {
    let ids = sqlx::query_scalar("SELECT device_id FROM devices");
    ids.fetch_all(&server.db.pool).await.unwrap()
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

/// Verifies that a corrupted, rolled-back, or forged roster is never accepted and halts syncing
/// until the server returns a valid roster.
#[tokio::test]
async fn a_spoiled_device_list_isnt_used_for_anything() {
    let server = Server::start().await;
    let (mut mac, key) = server.mac_with_key().await;
    let old = roster(&server).await;
    let phone = server.add_phone(&mac).await;
    // The phone publishes its name on first sync, advancing the roster.
    phone.sync().await;
    mac.sync().await;
    let good = roster(&server).await;

    let mut unreadable = good.clone();
    unreadable.0[60] ^= 1;
    // A freshly forged roster encrypted under this account's key at the current version.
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
        phone.save(&crate::records::rule("r1", name));
        phone.sync().await;
        set_roster(&server, &spoiled).await;
        mac.save(&crate::records::rule("r2", name));
        let records = server
            .count("SELECT sum(version)::bigint FROM records")
            .await;
        // Sync remains blocked across restarts.
        for _ in 0..2 {
            let refused = mac.client.sync(&*mac.data).await;
            assert_eq!(refused.unwrap_err(), Error::SignedOut, "{name}");
            let refused = mac.client.devices().await;
            assert_eq!(refused.unwrap_err(), Error::SignedOut, "{name}");
            mac.restart();
        }
        let after = server
            .count("SELECT sum(version)::bigint FROM records")
            .await;
        assert_eq!(records, after, "{name}");
        // Previously verified local device list remains intact.
        assert_eq!(mac.client.known_devices().unwrap().len(), 2, "{name}");

        set_roster(&server, &good).await;
        mac.sync().await;
        let from_phone: kinds::RuleRecord = mac.shown("r1").unwrap();
        assert_eq!(from_phone.name, name);
        phone.sync().await;
        let from_mac: kinds::RuleRecord = phone.shown("r2").unwrap();
        assert_eq!(from_mac.name, name);
    }
}
