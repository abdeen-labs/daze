//! Account creation, recovery, sign-out, deletion, and recovery key lifecycle tests.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use daze_core::platform::{SecretError, SecretStore};

use crate::common::*;
use daze_sync::*;

async fn recovered(server: &Server, key: &str) -> Result<Device> {
    let device = server.device(ThisDevice::Mac);
    device.client.recover(key, "Recovered").await?;
    Ok(device)
}

fn names(list: &[DeviceInfo]) -> Vec<&str> {
    list.iter().map(|it| it.name.as_str()).collect()
}

#[tokio::test]
async fn an_account_whose_answer_was_lost_is_finished_after_a_restart() {
    let server = Server::start().await;
    let mut mac = server.device(ThisDevice::Mac);
    let (key, _) = recovery_key(&mac);
    let invite = server.invite().await;
    mac.wire.cut_after(1, Fault::AnswerLost);
    let error = mac
        .client
        .create_account(Some(&invite), "Mac", &key)
        .await
        .unwrap_err();
    assert_eq!(error, Error::Offline);

    mac.restart();
    assert_eq!(mac.client.membership().unwrap(), Membership::Unfinished);
    // Starting a second account would strand the first after consuming the invite code.
    let again = mac.client.create_account(Some(&invite), "Mac", &key).await;
    assert_eq!(again.unwrap_err(), Error::AlreadySetUp);
    mac.wire.repair();
    mac.client.finish_setup().await.unwrap();
    assert_eq!(mac.client.membership().unwrap(), Membership::Member);
    assert_eq!(names(&mac.client.devices().await.unwrap()), ["Mac"]);
    assert_eq!(server.count("SELECT count(*) FROM accounts").await, 1);
}

#[tokio::test]
async fn a_refused_invite_code_leaves_nothing_behind() {
    let server = Server::start().await;
    let mac = server.device(ThisDevice::Mac);
    let (key, _) = recovery_key(&mac);
    let refused = mac
        .client
        .create_account(Some("WRONG-CODE"), "Mac", &key)
        .await;
    assert_eq!(refused.unwrap_err(), Error::InvalidInvite);
    assert_eq!(mac.client.membership().unwrap(), Membership::None);
    assert!(mac.secrets.keys().is_empty());
    let invite = server.invite().await;
    mac.client
        .create_account(Some(&invite), "Mac", &key)
        .await
        .unwrap();
}

/// Launching after a reboot before first unlock must report `SecretsUnavailable` rather than
/// `Membership::None` so the app does not prompt to create a duplicate account.
#[tokio::test]
async fn a_locked_keychain_is_not_an_absent_account() {
    struct Locked;
    impl SecretStore for Locked {
        fn get(&self, _: &str) -> Result<Option<Vec<u8>>, SecretError> {
            Err(SecretError::Unavailable("locked".into()))
        }
        fn set(&self, _: &str, _: &[u8]) -> Result<(), SecretError> {
            Err(SecretError::Unavailable("locked".into()))
        }
        fn delete(&self, _: &str) -> Result<(), SecretError> {
            Err(SecretError::Unavailable("locked".into()))
        }
    }
    let address = ServerAddress::new(HOST).unwrap();
    let state = Arc::new(MemoryStateStore::default());
    let client =
        SyncClient::connect(&address, ThisDevice::Iphone, Arc::new(Locked), state).unwrap();
    assert_eq!(client.membership().unwrap_err(), Error::SecretsUnavailable);
    let recovery = client.recover("whatever", "Phone").await.unwrap_err();
    assert_eq!(recovery, Error::SecretsUnavailable);
}

#[tokio::test]
async fn the_recovery_key_alone_brings_everything_back() {
    let server = Server::start().await;
    let (mac, key) = server.mac_with_key().await;
    mac.save(&crate::records::rule("r1", "Meetings"));
    mac.sync().await;

    // Manually entered with lowercase letters and spaces on a fresh device.
    let typed = key.to_lowercase().replace('-', " ");
    let new = recovered(&server, &typed).await.unwrap();
    new.sync().await;
    let rule: kinds::RuleRecord = new.shown("r1").unwrap();
    assert_eq!(rule.name, "Meetings");

    // The recovering device treats existing devices as known; existing devices flag the new one.
    assert!(new.sync().await.new_devices.is_empty());
    assert_eq!(mac.sync().await.new_devices, ["Recovered"]);
    let list = mac.client.devices().await.unwrap();
    assert!(list.iter().any(|it| it.is_new
        && it.added_by == AddedBy::RecoveryKey
        && it.id == new.client.device_id().unwrap()));
}

#[tokio::test]
async fn an_interrupted_recovery_works_at_the_next_try() {
    // Fault both requests in the recovery flow: recovery login and roster upload.
    for step in 1..=2 {
        for fault in [Fault::Dropped, Fault::AnswerLost] {
            let server = Server::start().await;
            let (mac, key) = server.mac_with_key().await;
            let mut new = server.device(ThisDevice::Iphone);
            new.wire.cut_after(step, fault);
            let error = new.client.recover(&key, "New").await.unwrap_err();
            assert_eq!(error, Error::Offline);
            assert_eq!(new.client.membership().unwrap(), Membership::None);
            new.restart();
            new.wire.repair();
            new.client.recover(&key, "New").await.unwrap();
            new.sync().await;
            mac.sync().await;
        }
    }
}

#[tokio::test]
async fn a_mistyped_recovery_key_is_told_from_an_unknown_one() {
    let server = Server::start().await;
    let (mac, key) = server.mac_with_key().await;
    let last = if key.ends_with('7') { "8" } else { "7" };
    let typo = format!("{}{last}", &key[..key.len() - 1]);
    let (_, unknown) = recovery_key(&mac);
    for (text, expected) in [
        (typo.as_str(), Error::RecoveryKeyTypo),
        (&key[..20], Error::RecoveryKeyFormat),
        (&unknown, Error::RecoveryKeyUnknown),
    ] {
        assert_eq!(recovered(&server, text).await.err(), Some(expected));
    }
}

#[tokio::test]
async fn a_replaced_recovery_key_stops_working() {
    let server = Server::start().await;
    let (mac, old) = server.mac_with_key().await;
    let phone = server.add_phone(&mac).await;
    let (new_key, new) = recovery_key(&mac);

    // Another device updates the roster concurrently with the recovery key replacement.
    let other = phone.clone();
    mac.wire.before("PUT", "/v1/recovery", async move {
        other.client.rename_this_device("My phone").await.unwrap();
    });
    let replaced = mac.client.replace_recovery_key(&new_key).await;
    replaced.unwrap();
    assert_eq!(
        recovered(&server, &old).await.err(),
        Some(Error::RecoveryKeyUnknown)
    );
    let device = recovered(&server, &new).await.unwrap();
    let list = device.client.devices().await.unwrap();
    assert_eq!(names(&list), ["First Mac", "My phone", "Recovered"]);
}

#[tokio::test]
async fn replacing_the_recovery_key_survives_a_lost_answer() {
    for others_go_on in [false, true] {
        let server = Server::start().await;
        let (mac, _) = server.mac_with_key().await;
        let phone = server.add_phone(&mac).await;
        let (key, text) = recovery_key(&mac);
        mac.client.devices().await.unwrap();
        let requests = mac.wire.requests();
        // Fault the third request: account refresh, device list fetch, then PUT /v1/recovery.
        mac.wire.cut_after(3, Fault::AnswerLost);
        mac.client.replace_recovery_key(&key).await.unwrap_err();
        let log = mac.wire.log.lock().unwrap()[requests + 2].clone();
        assert_eq!(log, "PUT /v1/recovery");
        if others_go_on {
            phone.client.rename_this_device("My phone").await.unwrap();
        }
        mac.wire.repair();
        mac.client.replace_recovery_key(&key).await.unwrap();
        recovered(&server, &text).await.unwrap();
    }
}

#[tokio::test]
async fn deleting_the_account_leaves_nothing_even_if_the_answer_is_lost() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&crate::records::rule("r1", "Meetings"));
    mac.sync().await;
    mac.wire.fault("DELETE", "/v1/account", Fault::AnswerLost);
    mac.client.delete_account().await.unwrap();
    assert!(mac.secrets.keys().is_empty());
    assert_eq!(server.count("SELECT count(*) FROM accounts").await, 0);
    assert_eq!(server.count("SELECT count(*) FROM records").await, 0);
    // Local user data remains intact after account deletion.
    assert!(mac.shown::<kinds::RuleRecord>("r1").is_some());
    // Other devices observe `Error::SignedOut` and retain local membership state until sign-out.
    let error = phone.client.sync(&*phone.data).await.unwrap_err();
    assert_eq!(error, Error::SignedOut);
    assert_eq!(phone.client.membership().unwrap(), Membership::Member);
}

#[tokio::test]
async fn a_new_name_waits_for_the_connection() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    phone.wire.offline.store(true, Ordering::SeqCst);
    phone.client.rename_this_device("My phone").await.unwrap();
    phone.wire.repair();
    phone.sync().await;
    assert_eq!(
        names(&mac.client.devices().await.unwrap()),
        ["First Mac", "My phone"]
    );
}

/// Verifies that devices with skewed local clocks compensate and continue syncing.
#[tokio::test]
async fn a_wrong_clock_doesnt_keep_a_device_out() {
    let server = Server::start().await;
    let mac = server.mac().await;
    mac.clock_error.store(-7200, Ordering::SeqCst);
    mac.save(&crate::records::rule("r1", "Meetings"));
    assert_eq!(mac.sync().await.waiting, 0);
}

/// Asserts that all local sync secrets and metadata are erased while user data remains.
fn assert_erased(device: &Device) {
    assert_eq!(device.client.membership().unwrap(), Membership::None);
    assert!(device.secrets.keys().is_empty());
    // Local user data remains intact.
    assert!(device.shown::<kinds::RuleRecord>("r1").is_some());
    assert_eq!(
        device.state(|state| state.list("sync.meta")).unwrap().len(),
        0,
        "something of the account is left"
    );
}

async fn with_a_rule(server: &Server) -> (Device, Device) {
    let (mac, phone) = server.mac_and_phone().await;
    mac.save(&crate::records::rule("r1", "Meetings"));
    mac.sync().await;
    phone.sync().await;
    (mac, phone)
}

#[tokio::test]
async fn a_member_signs_out_only_with_a_connection() {
    let server = Server::start().await;
    let (mac, phone) = with_a_rule(&server).await;
    phone.wire.offline.store(true, Ordering::SeqCst);
    assert_eq!(phone.client.sign_out().await, Err(Error::Offline));
    phone.wire.repair();
    assert_eq!(phone.client.membership().unwrap(), Membership::Member);
    phone.sync().await;
    assert_eq!(mac.client.devices().await.unwrap().len(), 2);

    // Server processed the sign-out, but the response was lost; retrying completes local erasure.
    phone.wire.cut_after(1, Fault::AnswerLost);
    assert_eq!(phone.client.sign_out().await, Err(Error::Offline));
    phone.wire.repair();
    phone.client.sign_out().await.unwrap();
    assert_erased(&phone);
    assert_eq!(names(&mac.client.devices().await.unwrap()), ["First Mac"]);
}

/// Verifies that a device can sign out (online or offline) and rejoin after removal, account
/// deletion, or a corrupted roster.
#[tokio::test]
async fn a_device_that_is_out_of_the_account_can_sign_out_and_join_again() {
    for cause in ["removed", "account deleted", "spoiled list"] {
        for offline in [false, true] {
            let case = format!("{cause}, offline: {offline}");
            let server = Server::start().await;
            let (mac, mut phone) = with_a_rule(&server).await;
            match cause {
                "removed" => {
                    let id = phone.client.device_id().unwrap();
                    mac.client.remove_device(id, None).await.unwrap();
                }
                "account deleted" => mac.client.delete_account().await.unwrap(),
                _ => {
                    let version = crate::pairing::roster(&server).await.1;
                    crate::pairing::set_roster(&server, &(vec![1; 300], version)).await;
                }
            }
            if offline {
                // Device must have already observed the signed-out state before signing out offline.
                let error = phone.client.sync(&*phone.data).await.unwrap_err();
                assert_eq!(error, Error::SignedOut, "{case}");
                phone.restart();
                phone.wire.offline.store(true, Ordering::SeqCst);
            }
            phone.client.sign_out().await.unwrap();
            assert_erased(&phone);
            phone.wire.repair();
            let new = server.mac().await;
            let mut invite = new.client.show_invite().await.unwrap();
            let code = invite.code().unwrap();
            let mut joining = phone.client.scan_invite(&code, "Phone").unwrap();
            phone.client.check_joining(&mut joining).await.unwrap();
            new.client.check_invite(&mut invite).await.unwrap();
            phone.client.check_joining(&mut joining).await.unwrap();
            phone.sync().await;
        }
    }
}
