//! From a planned alert to the phone's lock screen, and what becomes of it there.

use daze_core::platform::{MemorySecretStore, SecretStore};
use daze_sync::custody::ALERT_KEYS_SECRET;
use daze_sync::*;

use crate::common::*;

#[tokio::test]
async fn an_alert_arrives_with_its_title_given_only_the_alert_key() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let planned = alert("standup", "Standup", NOW + 300);
    mac.publish(&TestPlan::of(std::slice::from_ref(&planned)))
        .await;
    assert!(server.send_due().await.is_empty());
    server.clock.advance(300);
    let pushes = visible(server.send_due().await);
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].expiration, planned.ends_at);

    // All that the extension can reach.
    let shared = MemorySecretStore::default();
    let key = phone.secrets.get(ALERT_KEYS_SECRET).unwrap().unwrap();
    shared.set(ALERT_KEYS_SECRET, &key).unwrap();
    let received = open_alert(&shared, &pushes[0].payload, server.now()).unwrap();
    assert_eq!(received.content.title, "Standup");
    assert_eq!(received.content.location.as_deref(), Some("Room 4"));
    assert_eq!(received.content.time, planned.time);
    assert_eq!(received.send_at, NOW + 300);
    assert_eq!(received.content.event, Some(event(&planned)));
    assert_eq!(phone.ids().id(&event(&planned)), Some(received.id));

    // Whatever is wrong, there is an error, and the extension shows "Upcoming event".
    let nothing = MemorySecretStore::default();
    assert_eq!(
        open_alert(&nothing, &pushes[0].payload, server.now()).unwrap_err(),
        Error::NotSetUp
    );
    let stranger = server.mac().await;
    open_alert(&*stranger.secrets, &pushes[0].payload, server.now()).unwrap_err();
    open_alert(&shared, b"{\"aps\":{}}", server.now()).unwrap_err();
    open_alert(&shared, b"\xFF", server.now()).unwrap_err();
}

#[tokio::test]
async fn devices_with_the_same_events_publish_each_alert_once() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let plan = TestPlan::of(&[
        alert("a", "Standup", NOW + 300),
        alert("b", "Review", NOW + 900),
        // Too long for a push, and cut the same way everywhere.
        alert("c", &"Very long title ".repeat(400), NOW + 1800),
    ]);
    let first = mac.publish(&plan).await;
    assert_eq!((first.added, first.removed), (3, 0));
    assert_eq!(phone.publish(&plan).await, Published::default());
    assert_eq!(mac.publish(&plan).await, Published::default());

    // An event moves, one is canceled, and one is new. Whoever hears first says so.
    plan.remove("a");
    plan.remove("b");
    plan.add(alert("a", "Standup", NOW + 600));
    plan.add(alert("d", "Lunch", NOW + 1200));
    let changed = phone.publish(&plan).await;
    assert_eq!((changed.added, changed.removed), (2, 1));
    assert_eq!(mac.publish(&plan).await, Published::default());
    let times: Vec<i64> = alerts_on_server(&server)
        .await
        .iter()
        .map(|(_, at)| *at)
        .collect();
    assert_eq!(times, [NOW + 600, NOW + 1200, NOW + 1800]);
}

/// The phone hears of a new event and publishes it while the Mac, which hasn't heard, is
/// uploading. The Mac may not take it away again.
#[tokio::test]
async fn a_device_that_is_overtaken_plans_again() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let plan = TestPlan::of(&[alert("a", "Standup", NOW + 300)]);
    mac.publish(&plan).await;
    plan.add(alert("b", "Review", NOW + 900));
    let (other, shared) = (phone.clone(), plan.clone());
    mac.wire.before("POST", "", async move {
        shared.remove("a");
        shared.add(alert("c", "Lunch", NOW + 1200));
        other.publish(&shared).await;
    });
    mac.publish(&plan).await;
    let on_server = alerts_on_server(&server).await;
    let times: Vec<i64> = on_server.iter().map(|(_, at)| *at).collect();
    assert_eq!(times, [NOW + 900, NOW + 1200]);
    assert_eq!(phone.publish(&plan).await, Published::default());
}

#[tokio::test]
async fn a_lost_answer_neither_doubles_nor_loses_an_alert() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let plan = TestPlan::of(&[alert("a", "Standup", NOW + 300)]);
    // Account, set, account again, upload.
    for (step, fault) in [
        (4, Fault::AnswerLost),
        (4, Fault::Dropped),
        (2, Fault::Dropped),
    ] {
        plan.add(alert(&format!("{step}{fault:?}"), "Review", NOW + 900));
        mac.wire.cut_after(step, fault);
        let error = mac.client.publish_alerts(WORK, &plan).await.unwrap_err();
        assert_eq!(error, Error::Offline);
        let waiting = mac.state(|state| alerts::unpublished(state)).unwrap();
        assert_eq!(waiting, [WORK]);
        mac.wire.repair();
        mac.publish(&plan).await;
        let waiting = mac.state(|state| alerts::unpublished(state)).unwrap();
        assert!(waiting.is_empty());
        let expected = plan.0.lock().unwrap().len();
        assert_eq!(alerts_on_server(&server).await.len(), expected);
        assert_eq!(phone.publish(&plan).await, Published::default());
    }
}

/// A plan has only alerts to come. The one that is due isn't in it anymore, and may not have
/// been sent yet.
#[tokio::test]
async fn an_alert_whose_time_has_come_is_still_sent() {
    let server = Server::start().await;
    let (mac, _phone) = server.mac_and_phone().await;
    mac.publish(&TestPlan::of(&[alert("a", "Standup", NOW + 300)]))
        .await;
    server.clock.advance(301);
    mac.publish(&TestPlan::default()).await;
    assert_eq!(visible(server.send_due().await).len(), 1);
}

#[tokio::test]
async fn one_calendar_too_many_is_said_and_not_tried_again() {
    let server = Server::start().await;
    let mac = server.mac().await;
    sqlx::query(
        "INSERT INTO alert_sets (account_id, calendar_id, revision, change_seq)
         SELECT account_id, decode(lpad(to_hex(n), 32, '0'), 'hex'), 1, n
         FROM accounts, generate_series(1, 1000) n",
    )
    .execute(&server.db.pool)
    .await
    .unwrap();
    let plan = TestPlan::of(&[alert("a", "Standup", NOW + 300)]);
    let before = mac.wire.requests();
    let error = mac.client.publish_alerts(WORK, &plan).await.unwrap_err();
    assert_eq!(error, Error::TooManyCalendars);
    let log = mac.wire.log.lock().unwrap();
    let uploads = log[before..].iter().filter(|line| !line.starts_with("GET"));
    assert_eq!(uploads.count(), 1);
}

#[tokio::test]
async fn dismissing_on_one_device_clears_the_other() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let planned = alert("a", "Standup", NOW);
    mac.publish(&TestPlan::of(std::slice::from_ref(&planned)))
        .await;
    let received = opened(&phone, &server.send_due().await[0]);
    let id = received.id;

    // Dismissed on the Mac, first offline.
    let of = event(&planned);
    mac.wire
        .offline
        .store(true, std::sync::atomic::Ordering::SeqCst);
    mac.state(|state| alerts::dismiss(state, id, NOW, Some(&of), NOW))
        .unwrap();
    mac.client.sync(&*mac.data).await.unwrap_err();
    assert!(mac.handled(id, NOW).unwrap().dismissed_at.is_some());
    mac.wire.repair();
    // The answer is lost once, too.
    mac.wire.fault("POST", "/v1/dismissals", Fault::AnswerLost);
    mac.sync().await;

    let pushes = server.send_due().await;
    assert_eq!(pushes.len(), 1);
    let notice = read_push(&pushes[0].payload).unwrap();
    let expected = [DismissedAlert {
        id,
        send_at: NOW,
        notification_ids: vec![id],
    }];
    assert_eq!(
        phone.client.handle_push(&notice).await.unwrap(),
        PushOutcome::Dismissed(expected.to_vec())
    );
    assert!(phone.handled(id, NOW).unwrap().dismissed_at.is_some());
    // The same event at another time is another matter.
    assert_eq!(phone.handled(id, NOW + 600), None);
    // Silent pushes don't always arrive. The next sync says it as well.
    assert_eq!(phone.sync().await.dismissed, expected);
    assert!(phone.sync().await.dismissed.is_empty());
}

#[tokio::test]
async fn an_alert_that_comes_twice_is_recognized() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    mac.publish(&TestPlan::of(&[alert("a", "Standup", NOW)]))
        .await;
    let push = server.send_due().await.remove(0);
    let notice = read_push(&push.payload).unwrap();
    for expected in [false, true] {
        let outcome = phone.client.handle_push(&notice).await.unwrap();
        let PushOutcome::Alert {
            alert,
            already_handled,
        } = outcome
        else {
            panic!("{outcome:?}");
        };
        assert_eq!(alert.content.title, "Standup");
        assert_eq!(already_handled, expected);
    }
}

#[tokio::test]
async fn a_snoozed_alert_comes_back_on_every_device() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let planned = alert("a", "Standup", NOW);
    let plan = TestPlan::of(std::slice::from_ref(&planned));
    mac.publish(&plan).await;
    let shown = opened(&phone, &server.send_due().await[0]);

    let until = NOW + 300;
    let snoozed = phone
        .state(|state| {
            let from = Some((shown.id, shown.send_at));
            phone
                .client
                .snooze(state, from, &shown.content, until, planned.ends_at)
        })
        .unwrap();
    // The set is changed, but the answer is lost.
    phone.wire.cut_after(4, Fault::AnswerLost);
    phone.client.sync(&*phone.data).await.unwrap_err();
    phone.wire.repair();
    phone.sync().await;

    let report = mac.sync().await;
    assert!(report.one_offs_changed);
    assert_eq!(report.dismissed.len(), 1);
    let coming = mac.state(|state| alerts::one_offs(state, NOW)).unwrap();
    assert_eq!(coming.len(), 1);
    assert_eq!((coming[0].id, coming[0].send_at), (snoozed, until));
    assert_eq!(coming[0].content.title, "Standup");
    assert!(!mac.sync().await.one_offs_changed);
    // Planning the calendar again doesn't touch it.
    server.clock.advance(1);
    mac.publish(&TestPlan::default()).await;

    server.clock.set(until);
    let pushes = visible(server.send_due().await);
    assert_eq!(pushes.len(), 1);
    let again = opened(&phone, &pushes[0]);
    assert_eq!((again.id, &*again.content.title), (snoozed, "Standup"));
}

#[tokio::test]
async fn a_snooze_can_be_taken_back_elsewhere() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let planned = alert("a", "Standup", NOW);
    let content = AlertContent {
        title: planned.title.clone(),
        location: None,
        time: planned.time,
        event: Some(event(&planned)),
        call: None,
    };
    for until in [NOW + 300, NOW + 600] {
        phone
            .state(|state| {
                phone
                    .client
                    .snooze(state, None, &content, until, planned.ends_at)
            })
            .unwrap();
    }
    phone.sync().await;
    mac.sync().await;
    let coming = mac.state(|state| alerts::one_offs(state, NOW)).unwrap();
    assert_eq!(coming.len(), 2);
    let first = coming.iter().find(|alert| alert.send_at == NOW + 300);
    let first = first.unwrap().content.event.clone().unwrap();
    mac.state(|state| mac.client.cancel_snooze(state, &first))
        .unwrap();
    mac.sync().await;
    server.clock.set(NOW + 600);
    let pushes = visible(server.send_due().await);
    assert_eq!(pushes.len(), 1);
    assert_eq!(opened(&phone, &pushes[0]).send_at, NOW + 600);
}

/// Whether the alerts are the same is decided by what was sealed, so a link that has no room
/// must not look like a difference each time.
#[tokio::test]
async fn an_alert_whose_call_does_not_fit_is_uploaded_once() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let mut planned = alert("a", "Standup", NOW);
    planned.title = "t".repeat(400);
    planned.call = Some(format!("https://calls.example.com/{}", "c".repeat(200)));
    let plan = TestPlan::of(&[planned]);
    assert_eq!(mac.publish(&plan).await.added, 1);
    assert_eq!(mac.publish(&plan).await, Published::default());
    assert_eq!(phone.publish(&plan).await, Published::default());
    let shown = opened(&phone, &server.send_due().await[0]);
    assert_eq!(shown.content.call, None);
}

/// Before sync the engine made the IDs with a key of its own.
#[tokio::test]
async fn what_was_delivered_before_sync_was_set_up_doesnt_come_again() {
    let server = Server::start().await;
    let mac = server.mac().await;
    let planned = alert("a", "Standup", NOW);
    let own_key = [5; 32];
    let occurrence = planned.occurrence.parse().unwrap();
    let former_id = daze_core::alerts::alert_id(&own_key, "a", &occurrence, planned.spec);
    let former = |id: &str| FormerAlert {
        id: id.into(),
        send_at: NOW,
        delivered_at: Some(NOW + 1),
        dismissed_at: None,
    };
    let table = [former(&former_id), former(&"0".repeat(former_id.len()))];
    let candidates = [event(&planned), event(&alert("b", "Review", NOW + 60))];
    let count = mac
        .state(|state| {
            mac.client
                .import_handled(state, &own_key, &table, candidates.clone())
        })
        .unwrap();
    assert_eq!(count, 1);
    let id = mac.ids().id(&event(&planned)).unwrap();
    assert_eq!(mac.handled(id, NOW).unwrap().delivered_at, Some(NOW + 1));
    // The notification on screen has the former ID.
    let former_id: AlertId = former_id.parse().unwrap();
    assert!(mac.handled(former_id, NOW).is_some());
    let other = mac.ids().id(&candidates[1]).unwrap();
    assert_eq!(mac.handled(other, NOW + 60), None);
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const CHANNEL: &str = "00112233445566778899aabbccddeeff";

#[tokio::test]
async fn a_google_notice_names_the_calendar_to_look_at() {
    let server = Server::start().await;
    let (mac, phone) = server.mac_and_phone().await;
    let calendars = [WORK.to_owned(), "google:me@example.test:home".to_owned()];
    let needed = mac.client.needs_channel(&calendars).await.unwrap();
    assert_eq!(needed, calendars);
    let ends = NOW + 7 * 24 * 60 * 60;
    for expires_at in [None, Some(ends)] {
        mac.client
            .register_channel(CHANNEL, WORK, TOKEN, expires_at)
            .await
            .unwrap();
    }
    // One is enough for all devices, and nobody else can take it over.
    let needed = phone.client.needs_channel(&calendars).await.unwrap();
    assert_eq!(needed, calendars[1..]);
    let taken = phone
        .client
        .register_channel(CHANNEL, WORK, TOKEN, None)
        .await;
    assert_eq!(taken.unwrap_err(), Error::Refused(ErrorCode::AlreadyExists));

    assert_eq!(server.google_notice(CHANNEL, TOKEN).await, 204);
    let pushes = server.send_due().await;
    let notice = read_push(&pushes[0].payload).unwrap();
    assert_eq!(
        phone.client.handle_push(&notice).await.unwrap(),
        PushOutcome::Sync
    );
    let named = phone.client.calendars_in(&notice, &calendars).unwrap();
    assert_eq!(named, [WORK]);
    // One this device doesn't know yet: better to look at everything.
    let named = phone.client.calendars_in(&notice, &calendars[1..]).unwrap();
    assert_eq!(named, calendars[1..]);

    // A day before its end it needs a successor.
    server.clock.set(ends - 23 * 60 * 60);
    let needed = mac.client.needs_channel(&calendars[..1]).await.unwrap();
    assert_eq!(needed, [WORK]);
    phone.client.remove_channels(WORK).await.unwrap();
    server.send_due().await;
    server.google_notice(CHANNEL, TOKEN).await;
    assert!(server.send_due().await.is_empty());
}
