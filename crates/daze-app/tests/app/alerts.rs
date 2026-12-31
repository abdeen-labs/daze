use daze_app::PushResult;
use daze_core::engine::CalendarPatch;
use daze_core::model::*;
use daze_core::recur::EditScope;

use crate::common::*;
use crate::engine_support::*;

#[tokio::test(flavor = "multi_thread")]
async fn every_device_publishes_the_same_alerts_and_the_extension_reads_them() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.add("Holiday", all_day("2027-01-07", "2027-01-08"));
    mac.sync().await;
    let published = server.schedule().await;
    assert_eq!(
        published,
        [at("2027-01-05T14:50:00Z"), at("2027-01-06T14:00:00Z")]
    );

    phone.sync().await;
    mac.sync().await;
    assert_eq!(server.schedule().await, published);
    assert_eq!(
        phone.due("2027-02-01T00:00:00Z"),
        mac.due("2027-02-01T00:00:00Z")
    );

    mac.wait_until("2027-01-05T14:50:00Z");
    phone.wait_until("2027-01-05T14:50:00Z");
    let pushes = server.alerts_due().await;
    // One for each device that has a token.
    assert_eq!(pushes.len(), 1);
    assert_eq!(phone.title_of(&pushes[0]), "Dentist");

    // The app then knows that it was shown, and doesn't show it itself.
    let due = phone.due("2027-01-05T15:30:00Z");
    assert_eq!(due.len(), 1);
    let result = phone.app.handle_push(pushes[0].payload.clone()).await;
    let PushResult::Alert {
        alert,
        already_handled,
    } = result.unwrap()
    else {
        panic!("not an alert");
    };
    assert_eq!(alert.id.to_string(), due[0].id);
    assert!(!already_handled);
    let event = phone.app.alerted_event(&due[0].id).unwrap();
    let there = (due[0].event_id.clone(), due[0].key.clone());
    assert_eq!(event, Some(there));
    assert!(phone.due("2027-01-05T15:30:00Z").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_event_replaces_its_alert_and_a_deleted_one_takes_it_away() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let id = mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.sync().await;
    phone.sync().await;
    let key = phone.find("2027-01-05T10:00").key;
    phone
        .engine
        .shift_occurrence(&id, &key, 60, 60, EditScope::AllEvents)
        .unwrap();
    phone.sync().await;
    assert_eq!(server.schedule().await, [at("2027-01-05T15:50:00Z")]);
    mac.sync().await;
    let key = mac.find("2027-01-05T11:00").key;
    mac.engine
        .delete_event(&id, &key, EditScope::AllEvents)
        .unwrap();
    mac.sync().await;
    assert!(server.schedule().await.is_empty());
    phone.sync().await;
    assert!(server.schedule().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_alert_carries_the_call_its_event_has_now_and_so_does_its_snooze() {
    const MEET: Option<&str> = Some("https://meet.google.com/abc-defg-hij");
    const ZOOM: Option<&str> = Some("https://us02web.zoom.us/j/93123456789");
    for (before, now) in [(None, MEET), (MEET, ZOOM), (ZOOM, None)] {
        let server = Server::start().await;
        let (mac, phone) = server.mac_and_phone().await;
        let mut draft = mac.draft("Standup", timed("2027-01-05T10:00", "2027-01-05T11:00"));
        draft.notes = before.map(str::to_string);
        let id = mac.engine.save_event(&draft, EditScope::AllEvents).unwrap();
        mac.sync().await;
        assert_eq!(server.schedule().await, [at("2027-01-05T14:50:00Z")]);
        let key = mac.find("2027-01-05T10:00").key;
        let mut draft = mac.engine.draft_for_editing(&id, &key).unwrap();
        draft.notes = now.map(str::to_string);
        mac.engine.save_event(&draft, EditScope::AllEvents).unwrap();
        mac.sync().await;

        mac.wait_until("2027-01-05T14:50:00Z");
        phone.wait_until("2027-01-05T14:50:00Z");
        let pushes = server.alerts_due().await;
        assert_eq!(pushes.len(), 1);
        assert_eq!(phone.call_of(&pushes[0]).as_deref(), now);

        let shown = mac.due("2027-01-05T14:55:00Z").remove(0);
        let until = at("2027-01-05T15:05:00Z");
        mac.app
            .snooze_alert(&shown.id, &shown.event_id, &shown.key, until)
            .unwrap();
        mac.sync().await;
        mac.wait_until("2027-01-05T15:05:00Z");
        phone.wait_until("2027-01-05T15:05:00Z");
        let pushes = server.alerts_due().await;
        assert_eq!(pushes.len(), 1);
        assert_eq!(phone.call_of(&pushes[0]).as_deref(), now);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dismissal_on_one_device_silences_the_other() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.sync().await;
    phone.sync().await;
    mac.wait_until("2027-01-05T14:51:00Z");
    phone.wait_until("2027-01-05T14:51:00Z");
    let shown = phone.due("2027-01-05T15:30:00Z").remove(0);
    assert!(phone.app.mark_alert_delivered(&shown.id).unwrap());
    assert!(!phone.app.mark_alert_delivered(&shown.id).unwrap());
    assert_eq!(
        mac.due("2027-01-05T15:30:00Z").len(),
        1,
        "shown on one device isn't seen by the user on the other"
    );

    phone.app.dismiss_alert(&shown.id).unwrap();
    phone.sync().await;
    mac.sync().await;
    assert!(mac.due("2027-01-05T15:30:00Z").is_empty());
    assert_eq!(
        mac.heard.dismissed.lock().unwrap().as_slice(),
        std::slice::from_ref(&shown.id)
    );
    assert!(server.alerts_due().await.is_empty());
    assert!(!mac.app.mark_alert_delivered(&shown.id).unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_alert_can_be_dismissed_where_its_event_has_not_arrived() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.sync().await;
    mac.wait_until("2027-01-05T14:50:00Z");
    phone.wait_until("2027-01-05T14:50:00Z");
    let push = server.alerts_due().await.remove(0);
    let shown = mac.due("2027-01-05T15:30:00Z").remove(0);

    // What the app does when the user acts on the notification.
    phone.app.handle_push(push.payload).await.unwrap();
    assert_eq!(phone.app.alerted_event(&shown.id).unwrap(), None);
    phone.app.dismiss_alert(&shown.id).unwrap();
    phone.sync().await;
    mac.sync().await;
    assert!(mac.due("2027-01-05T15:30:00Z").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snoozed_alert_comes_back_on_every_device_and_is_dismissed_on_all() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.sync().await;
    phone.sync().await;
    mac.wait_until("2027-01-05T14:50:00Z");
    phone.wait_until("2027-01-05T14:50:00Z");
    let shown = mac.due("2027-01-05T14:55:00Z").remove(0);
    // Not a whole second, which the server couldn't keep.
    let until = at("2027-01-05T15:05:00.4Z");
    mac.app
        .snooze_alert(&shown.id, &shown.event_id, &shown.key, until)
        .unwrap();
    let later = mac.due("2027-01-05T16:00:00Z");
    mac.sync().await;
    assert_eq!(mac.due("2027-01-05T16:00:00Z"), later);
    phone.sync().await;
    assert_eq!(phone.due("2027-01-05T16:00:00Z"), later);
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].fire_at, at("2027-01-05T15:05:00Z"));
    assert!(later[0].is_snooze);

    phone.wait_until("2027-01-05T15:05:00Z");
    mac.wait_until("2027-01-05T15:05:00Z");
    let pushes = server.alerts_due().await;
    assert_eq!(pushes.len(), 1, "not the first one, which was dismissed");
    assert_eq!(phone.title_of(&pushes[0]), "Dentist");
    phone.app.dismiss_alert(&later[0].id).unwrap();
    phone.sync().await;
    mac.sync().await;
    assert!(mac.due("2027-01-05T16:00:00Z").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_alert_that_was_over_when_its_event_was_made_is_never_sent() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    // It is 7:00 in New York, and the alert would have been at 6:55.
    mac.add("Already on", timed("2027-01-01T07:05", "2027-01-01T09:00"));
    mac.sync().await;
    phone.sync().await;
    assert!(server.alerts_due().await.is_empty());
    assert!(mac.due("2027-01-01T14:00:00Z").is_empty());
    assert!(phone.due("2027-01-01T14:00:00Z").is_empty());

    // One that came due while nobody could publish it is still sent.
    mac.go_offline(true);
    mac.add("Soon", timed("2027-01-01T07:12", "2027-01-01T09:00"));
    mac.wait_until("2027-01-01T12:03:00Z");
    phone.wait_until("2027-01-01T12:03:00Z");
    mac.go_offline(false);
    mac.sync().await;
    let pushes = server.alerts_due().await;
    assert_eq!(pushes.len(), 1);
    assert_eq!(phone.title_of(&pushes[0]), "Soon");
}

#[tokio::test(flavor = "multi_thread")]
async fn alerts_shown_before_joining_and_after_leaving_are_not_repeated() {
    let server = Server::start().await;
    let mac = server.mac();
    for title in ["Shown", "Snoozed"] {
        mac.add(title, timed("2027-01-05T10:00", "2027-01-05T16:00"));
    }
    mac.wait_until("2027-01-05T14:55:00Z");
    let mut due = mac.due("2027-01-05T15:00:00Z");
    due.sort_by(|a, b| a.title.cmp(&b.title));
    assert!(mac.app.mark_alert_delivered(&due[0].id).unwrap());
    let until = at("2027-01-05T18:00:00Z");
    mac.app
        .snooze_alert(&due[1].id, &due[1].event_id, &due[1].key, until)
        .unwrap();
    let titles = |device: &Device| -> Vec<String> {
        let due = device.due("2027-01-05T20:00:00Z").into_iter();
        due.map(|alert| format!("{} {}", local(alert.fire_at, NEW_YORK), alert.title))
            .collect()
    };
    let snoozed = ["2027-01-05T13:00 Snoozed"];
    assert_eq!(titles(&mac), snoozed);

    mac.create_account(&server).await;
    assert_eq!(titles(&mac), snoozed);
    assert!(server.alerts_due().await.is_empty());
    // The notification from before is still on the screen.
    mac.app.dismiss_alert(&due[0].id).unwrap();

    mac.app.sign_out().await.unwrap();
    assert_eq!(titles(&mac), snoozed);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_that_leaves_one_device_keeps_its_alerts_while_another_has_it() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let feed = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:match\r\n\
        DTSTAMP:20270101T000000Z\r\nDTSTART:20270105T150000Z\r\nDTEND:20270105T160000Z\r\n\
        SUMMARY:Match\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let follow = |device: &Device| {
        // Once to subscribe, and again whenever its alerts are published.
        for _ in 0..12 {
            device.fetcher.feed(feed);
        }
        tokio::task::block_in_place(|| device.subscribe(Some("Matches")))
            .unwrap()
            .id
    };
    let on_mac = follow(&mac);
    mac.sync().await;
    follow(&phone);
    phone.sync().await;
    assert_eq!(server.schedule().await, [at("2027-01-05T14:50:00Z")]);

    mac.engine.delete_calendar(&on_mac).unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(server.schedule().await, [at("2027-01-05T14:50:00Z")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn alert_times_of_the_calendar_and_the_app_are_shared() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    let alerts = |minutes| AlertDefaults {
        timed: vec![before(minutes)],
        all_day: vec![],
    };
    phone.engine.set_app_alert_defaults(&alerts(30)).unwrap();
    phone.sync().await;
    mac.sync().await;
    assert_eq!(server.schedule().await, [at("2027-01-05T14:30:00Z")]);
    let personal = mac.personal();
    mac.engine
        .set_calendar_default_alerts(&personal, Some(alerts(20)))
        .unwrap();
    mac.sync().await;
    phone.sync().await;
    assert_eq!(server.schedule().await, [at("2027-01-05T14:40:00Z")]);
    assert_eq!(
        phone.due("2027-01-06T00:00:00Z")[0].fire_at,
        at("2027-01-05T14:40:00Z")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn muting_a_calendar_on_one_device_silences_it_on_all() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.add("Dentist", timed("2027-01-05T10:00", "2027-01-05T11:00"));
    mac.sync().await;
    phone.sync().await;
    assert_eq!(server.schedule().await, [at("2027-01-05T14:50:00Z")]);

    let personal = mac.personal();
    let mute = CalendarPatch {
        muted: Some(true),
        ..CalendarPatch::default()
    };
    phone.engine.update_calendar(&personal, &mute).unwrap();
    phone.sync().await;
    assert!(server.schedule().await.is_empty());
    mac.sync().await;
    assert!(server.schedule().await.is_empty());
    assert!(mac.calendar(&personal).muted);
    assert!(mac.due("2027-01-06T00:00:00Z").is_empty());
}
