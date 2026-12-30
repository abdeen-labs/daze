use std::sync::Arc;

use daze_app::{App, Attention, Error, Phase};
use daze_sync::RemovalOutcome;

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
    phone.confirm_devices().await;
    phone.sync().await;
    mac.wait_until("2027-01-05T14:51:00Z");
    second.wait_until("2027-01-05T14:51:00Z");
    phone.wait_until("2027-01-05T14:51:00Z");
    let shown = second.due("2027-01-05T15:00:00Z").remove(0);
    second.app.dismiss_alert(&shown.id).unwrap();

    let list = mac.app.devices().await.unwrap();
    assert_eq!(list.devices.len(), 3);
    mac.app.mark_reviewed(list.clone()).await.unwrap();
    let iphone = list.devices.iter().find(|one| one.is_iphone == Some(true));
    let removal = mac
        .app
        .plan_removal(vec![iphone.unwrap().id])
        .await
        .unwrap();
    assert!(!removal.recovery.needs_new_key());
    let kept = removal.remaining.iter().map(|one| one.keys.id()).collect();
    let outcome = mac.app.remove_devices(Arc::new(removal), kept, None).await;
    assert_eq!(outcome.unwrap(), RemovalOutcome::Done);

    mac.sync().await;
    second.sync().await;
    mac.sync().await;
    // The dismissal was made under the ID from before.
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
    assert_eq!(mac.attention(), []);

    assert!(phone.app.sync_now().await.is_err());
    assert_eq!(phone.attention(), [Attention::ServerSaysRemoved]);
    // It keeps what it had, and can be paired again.
    assert_eq!(phone.show("2027-01-05", "2027-01-06").len(), 1);
    phone.app.forget_account().await.unwrap();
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
async fn the_user_hears_of_a_new_device_until_they_have_looked() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.mac();
    second.join(&phone).await;
    mac.sync().await;
    let news = [Attention::NewDevices(vec!["Second Mac".into()])];
    assert_eq!(mac.attention(), news);
    // Also after the app was opened again, before it has reached the server.
    let again = mac.reopened(&server);
    assert_eq!(again.app.sync_status().phase, Phase::Member);
    assert_eq!(again.attention(), news);
    let list = again.app.devices().await.unwrap();
    again.app.mark_reviewed(list).await.unwrap();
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
    let draft = mac.app.draft_recovery_key().unwrap();
    let text = draft.text().to_string();
    let groups: Vec<&str> = text.split('-').collect();
    let asked = draft.groups_to_confirm().map(|group| groups[group]);
    let key = Arc::new(draft.confirm(asked).unwrap());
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
    phone.confirm_devices().await;
    phone.sync().await;
    mac.app.delete_account().await.unwrap();
    assert!(server.schedule().await.is_empty());
    assert_eq!(mac.app.sync_status().phase, Phase::NoAccount);
    mac.sync().await;
    assert!(phone.app.sync_now().await.is_err());
    assert_eq!(phone.attention(), [Attention::NotRecognized]);
    phone.app.forget_account().await.unwrap();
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
async fn an_alarm_about_the_device_list_stays_until_the_user_has_seen_it() {
    let server = Server::start().await;
    let (mac, _phone) = server.mac_and_phone().await;
    let (sealed, version) = server.replace_list(vec![1; 300], 99).await;
    mac.sync().await;
    assert_eq!(mac.attention(), [Attention::DeviceListAlarm]);
    // Looking at it settles nothing as long as the list is spoiled.
    let list = mac.app.devices().await.unwrap();
    mac.app.mark_reviewed(list).await.unwrap();
    mac.sync().await;
    assert_eq!(mac.attention(), [Attention::DeviceListAlarm]);

    server.replace_list(sealed, version).await;
    let mac = mac.reopened(&server);
    for _ in 0..2 {
        mac.sync().await;
        assert_eq!(mac.attention(), [Attention::DeviceListAlarm]);
    }
    let list = mac.app.devices().await.unwrap();
    assert!(list.is_alarming);
    mac.app.mark_reviewed(list).await.unwrap();
    assert_eq!(mac.attention(), []);
    mac.sync().await;
    assert_eq!(mac.attention(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repair_of_the_device_list_ends_the_alarm() {
    let server = Server::start().await;
    let (mac, _phone) = server.mac_and_phone().await;
    server.replace_list(vec![1; 300], 99).await;
    mac.sync().await;
    assert_eq!(mac.attention(), [Attention::DeviceListAlarm]);
    let removal = mac.app.plan_removal(vec![]).await.unwrap();
    assert!(removal.is_repair);
    let kept: Vec<_> = removal.remaining.iter().map(|one| one.keys.id()).collect();
    let removal = Arc::new(removal);
    let key = mac.recovery_key();
    // Broken off, it is finished by the next sync.
    *mac.wire.last_path.lock().unwrap() = Some("/v1/rotations");
    let cut = mac.app.remove_devices(removal, kept, Some(key)).await;
    cut.unwrap_err();
    assert_eq!(mac.attention(), [Attention::DeviceListAlarm]);
    *mac.wire.last_path.lock().unwrap() = None;
    mac.go_offline(false);
    mac.sync().await;
    assert_eq!(mac.attention(), []);
}

/// The sync before it found something out, and then the line goes dead.
#[tokio::test(flavor = "multi_thread")]
async fn a_removal_that_cannot_go_on_hides_no_findings() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let second = server.mac();
    second.join(&phone).await;
    let list = mac.app.devices().await.unwrap();
    mac.app.mark_reviewed(list).await.unwrap();
    let gone = second.app.devices().await.unwrap().devices;
    let gone = gone.iter().find(|one| one.is_this_device).unwrap().id;
    let removal = mac.app.plan_removal(vec![gone]).await.unwrap();
    let kept = removal.remaining.iter().map(|one| one.keys.id()).collect();
    *mac.wire.last_path.lock().unwrap() = Some("/v1/devices");
    let cut = mac.app.remove_devices(Arc::new(removal), kept, None).await;
    cut.unwrap_err();

    let third = server.mac();
    third.join(&phone).await;
    mac.go_offline(false);
    assert!(mac.app.sync_now().await.is_err());
    let news = Attention::NewDevices(vec!["Second Mac".into()]);
    assert_eq!(mac.attention(), [news]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_review_shows_who_replaced_the_recovery_key() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.confirm_devices().await;
    let key = phone.recovery_key();
    phone.app.replace_recovery_key(key).await.unwrap();
    mac.sync().await;
    server.replace_list(vec![1; 300], 99).await;
    let list = mac.app.devices().await.unwrap();
    assert!(list.is_alarming);
    let names: Vec<_> = list.key_changes.iter().flat_map(|it| &it.by).collect();
    assert_eq!(names[0].name, "Phone");
    assert_eq!(names.len(), 1);
    // Looking at it started no removal.
    mac.app.mark_reviewed(list).await.unwrap();
    let list = mac.app.devices().await.unwrap();
    assert_eq!(list.key_changes, []);
    assert!(!mac.attention().contains(&Attention::RemovalUnfinished));
}
