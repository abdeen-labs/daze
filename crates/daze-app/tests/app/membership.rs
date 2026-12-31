use std::sync::Arc;

use daze_app::{App, Attention, Error, Phase};

use crate::common::*;
use crate::engine_support::*;

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_device_leaves_the_others_working() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.mac();
    second.join(&phone).await;
    mac.add("Before", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.sync().await;
    second.sync().await;
    phone.sync().await;
    mac.wait_until("2027-01-05T14:51:00Z");
    second.wait_until("2027-01-05T14:51:00Z");
    phone.wait_until("2027-01-05T14:51:00Z");
    let shown = second.due("2027-01-05T15:00:00Z").remove(0);
    second.app.dismiss_alert(&shown.id).unwrap();

    let list = mac.app.devices().await.unwrap();
    assert_eq!(list.len(), 3);
    let iphone = list.iter().find(|one| one.is_iphone == Some(true));
    let iphone = iphone.unwrap().id;
    assert!(!mac.app.removal_needs_recovery_key(iphone).await.unwrap());
    mac.app.remove_device(iphone, None).await.unwrap();

    mac.sync().await;
    second.sync().await;
    mac.sync().await;
    // The dismissal was recorded under the previous account key's alert ID.
    assert!(mac.due("2027-01-05T15:30:00Z").is_empty());
    second.add("After", timed("2027-01-06T10:00", "2027-01-06T11:00"));
    second.sync().await;
    mac.sync().await;
    assert_eq!(mac.show("2027-01-06", "2027-01-07").len(), 1);
    assert_eq!(
        server.schedule().await.last(),
        Some(&at("2027-01-06T14:50:00Z"))
    );
    assert_eq!(
        mac.due("2027-01-07T00:00:00Z"),
        second.due("2027-01-07T00:00:00Z")
    );
    let news = Attention::NewDevices(vec!["Second Mac".into()]);
    assert_eq!(mac.attention(), [news]);

    assert!(phone.app.sync_now().await.is_err());
    assert_eq!(phone.attention(), [Attention::SignedOut]);
    // Local data is preserved and the device can pair again.
    assert_eq!(phone.show("2027-01-05", "2027-01-06").len(), 1);
    phone.app.sign_out().await.unwrap();
    assert_eq!(phone.app.sync_status().phase, Phase::NoAccount);
    assert_eq!(phone.attention(), []);
    phone.add("Alone", timed("2027-01-08T10:00", "2027-01-08T11:00"));
    phone.join(&mac).await;
    mac.sync().await;
    for device in [&mac, &phone] {
        assert_eq!(
            device.list("2027-01-05", "2027-01-09"),
            [
                "2027-01-05T10:00 Before",
                "2027-01-06T10:00 After",
                "2027-01-08T10:00 Alone"
            ]
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_hears_of_a_new_device_until_they_have_acknowledged_it() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.mac();
    second.join(&phone).await;
    mac.sync().await;
    let news = [Attention::NewDevices(vec!["Second Mac".into()])];
    assert_eq!(mac.attention(), news);
    // Persists across app restarts before contacting the server.
    let again = mac.reopened(&server);
    assert_eq!(again.app.sync_status().phase, Phase::Member);
    assert_eq!(again.attention(), news);
    // Listing and acknowledging devices both work offline.
    again.go_offline(true);
    let list = again.app.devices().await.unwrap();
    let new: Vec<_> = list.iter().filter(|one| one.is_new).collect();
    assert_eq!(new.len(), 1);
    again
        .app
        .acknowledge_devices(vec![new[0].id])
        .await
        .unwrap();
    assert_eq!(again.attention(), []);
    again.go_offline(false);
    again.sync().await;
    assert_eq!(again.attention(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_whose_creation_was_interrupted_is_finished_by_itself() {
    let server = Server::start().await;
    let mac = server.mac();
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    let invite = server.invite().await;
    let key = mac.recovery_key();
    mac.go_offline(true);
    let created = mac.app.create_account(Some(invite), "Mac".into(), key);
    assert!(created.await.is_err());
    assert_eq!(mac.app.sync_status().phase, Phase::SettingUp);
    mac.go_offline(false);
    mac.sync().await;
    assert_eq!(mac.app.sync_status().phase, Phase::Member);
    let phone = server.phone();
    phone.join(&mac).await;
    assert_eq!(phone.show("2027-01-05", "2027-01-06").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_recovery_everything_is_back() {
    let server = Server::start().await;
    let mac = server.mac();
    let key = Arc::new(mac.app.draft_recovery_key().unwrap());
    let text = key.text().to_string();
    let invite = server.invite().await;
    mac.app
        .create_account(Some(invite), "Mac".into(), key)
        .await
        .unwrap();
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.sync().await;

    let phone = server.phone();
    phone.app.recover(text, "Phone".into()).await.unwrap();
    phone.sync().await;
    assert_eq!(phone.show("2027-01-05", "2027-01-06").len(), 1);
    assert_eq!(phone.due("2027-01-06T00:00:00Z").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_the_account_leaves_each_device_with_its_data() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.sync().await;
    phone.sync().await;
    mac.app.delete_account().await.unwrap();
    assert!(server.schedule().await.is_empty());
    assert_eq!(mac.app.sync_status().phase, Phase::NoAccount);
    mac.sync().await;
    assert!(phone.app.sync_now().await.is_err());
    assert_eq!(phone.attention(), [Attention::SignedOut]);
    phone.app.sign_out().await.unwrap();
    for device in [&mac, &phone] {
        assert_eq!(device.show("2027-01-05", "2027-01-06").len(), 1);
        assert_eq!(device.due("2027-01-06T00:00:00Z").len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_server_there_is_only_the_engine() {
    let bench = Bench::new();
    let app = App::with_parts(bench.engine.clone(), None).unwrap();
    bench.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    assert_eq!(app.sync_status().phase, Phase::Off);
    assert!(matches!(app.sync_now().await, Err(Error::NoServer)));
    let (from, to) = (at("2027-01-05T14:50:00Z"), at("2027-01-06T00:00:00Z"));
    let alert = app.pending_alerts(from, to, 10).unwrap().remove(0);
    app.dismiss_alert(&alert.id).unwrap();
    assert!(app.pending_alerts(from, to, 10).unwrap().is_empty());
    assert!(
        bench
            .engine
            .pending_alerts(from, to, 10)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spoiled_device_list_is_reported_until_there_is_a_good_one() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.mac();
    second.join(&phone).await;
    mac.sync().await;
    let news = Attention::NewDevices(vec!["Second Mac".into()]);
    let (sealed, version) = server.replace_list(vec![1; 300], 99).await;
    mac.app.sync_now().await.unwrap_err();
    assert_eq!(mac.attention(), [Attention::SignedOut, news.clone()]);
    let mac = mac.reopened(&server);
    assert_eq!(mac.attention(), [Attention::SignedOut, news.clone()]);
    mac.app.sync_now().await.unwrap_err();

    server.replace_list(sealed, version).await;
    mac.sync().await;
    assert_eq!(mac.attention(), [news]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_signs_out_without_a_connection_only_if_it_is_out_already() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    phone.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    phone.sync().await;
    phone.go_offline(true);
    let refused = phone.app.sign_out().await;
    assert!(matches!(
        refused,
        Err(Error::Sync(daze_sync::Error::Offline))
    ));
    assert_eq!(phone.app.sync_status().phase, Phase::Member);
    assert_eq!(phone.due("2027-01-06T00:00:00Z").len(), 1);
    phone.go_offline(false);
    phone.sync().await;

    let list = mac.app.devices().await.unwrap();
    let iphone = list.iter().find(|one| !one.is_this_device).unwrap().id;
    mac.app.remove_device(iphone, None).await.unwrap();
    phone.app.sync_now().await.unwrap_err();
    phone.go_offline(true);
    phone.app.sign_out().await.unwrap();
    assert_eq!(phone.app.sync_status().phase, Phase::NoAccount);
    assert_eq!(phone.attention(), []);
    assert_eq!(phone.show("2027-01-05", "2027-01-06").len(), 1);
    assert_eq!(phone.due("2027-01-06T00:00:00Z").len(), 1);
}

/// Simulates a connection drop after the server locks out the removed device.
#[tokio::test(flavor = "multi_thread")]
async fn a_removal_that_was_cut_short_is_finished_by_the_next_sync() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.mac();
    second.join(&phone).await;
    let list = mac.app.devices().await.unwrap();
    let new = list.iter().find(|one| one.is_new).unwrap().id;
    *mac.wire.last_path.lock().unwrap() = Some("/v1/rotations");
    mac.app.remove_device(new, None).await.unwrap();
    assert!(mac.app.sync_now().await.is_err());
    assert!(second.app.sync_now().await.is_err());

    *mac.wire.last_path.lock().unwrap() = None;
    mac.go_offline(false);
    mac.sync().await;
    assert_eq!(mac.attention(), []);
    phone.sync().await;
    phone.add("After", timed("2027-01-06T10:00", "2027-01-06T11:00"));
    phone.sync().await;
    mac.sync().await;
    assert_eq!(mac.show("2027-01-06", "2027-01-07").len(), 1);
    // The signed device list itself was updated, not just the server's view.
    mac.go_offline(true);
    assert_eq!(mac.app.devices().await.unwrap().len(), 2);
}
