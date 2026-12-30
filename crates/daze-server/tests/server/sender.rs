use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use daze_proto::*;
use daze_server::push::{OutgoingPush, PushError, PushFuture, PushKind, Pusher, Reason};
use daze_server::testing::RecordingPusher;
use daze_server::{App, Config, Sender};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::common::*;

fn temporary(retry_after: Option<u32>) -> Result<(), PushError> {
    Err(PushError::Temporary {
        reason: Reason::new("Busy"),
        retry_after,
    })
}

/// Accepts pushes only when allowed to, so that a test can act while one is under way.
struct SlowPusher {
    started: Semaphore,
    /// What it was asked to push, answered or not.
    asked: Mutex<Vec<OutgoingPush>>,
    may_finish: Semaphore,
    pushes: RecordingPusher,
}

impl SlowPusher {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            started: Semaphore::new(0),
            asked: Mutex::default(),
            may_finish: Semaphore::new(0),
            pushes: RecordingPusher::default(),
        })
    }

    async fn has_started(&self) {
        self.started.acquire().await.unwrap().forget();
    }

    /// Every push that was started, once no more are: after a whole round without a new one.
    async fn all_started(&self) -> Vec<OutgoingPush> {
        let mut before = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            let asked = self.asked.lock().unwrap();
            if asked.len() == before && before > 0 {
                return asked.clone();
            }
            before = asked.len();
        }
    }

    /// How many of them went to `device`.
    async fn asked_for(&self, device: &Client) -> usize {
        let token = token(device);
        let started = self.all_started().await;
        started.iter().filter(|push| push.token.0 == token).count()
    }
}

impl Pusher for SlowPusher {
    fn push(&self, push: OutgoingPush) -> PushFuture<'_> {
        Box::pin(async move {
            self.asked.lock().unwrap().push(push.clone());
            self.started.add_permits(1);
            self.may_finish.acquire().await.unwrap().forget();
            self.pushes.push(push).await
        })
    }
}

/// Another instance of the server on the same database.
async fn instance(server: &Server, pusher: Arc<dyn Pusher>) -> Sender {
    let pool = server.db.second_pool().await;
    let app = App::new(Config::new(HOST), pool, pusher, server.clock.clone());
    Sender::new(app)
}

#[tokio::test]
async fn a_due_alert_goes_to_every_iphone_once_and_opens_there() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let second = account.add_phone(&server).await;
    second.register_push(&token(&second)).await;
    account.mac.register_push(&token(&account.mac)).await;
    let alert = account.publish_one("standup", NOW + 60, NOW + 900).await;
    server.clock.advance(59);
    assert_eq!(server.send_due().await, []);
    server.clock.advance(1);
    let pushes = server.send_due().await;

    let mut tokens: Vec<_> = pushes.iter().map(|push| push.token.0.clone()).collect();
    let mut phones = vec![token(&phone), token(&second)];
    tokens.sort();
    phones.sort();
    assert_eq!(tokens, phones, "a Mac sends its own");
    assert_ne!(pushes[0].apns_id, pushes[1].apns_id);
    for push in &pushes {
        assert_eq!((push.kind, push.priority), (PushKind::Alert, 10));
        assert_eq!(push.expiration, NOW + 900);
        assert_eq!(push.collapse_id, Some(alert.to_string()));
        assert!(push.payload.len() <= MAX_PUSH_BYTES);
        let body = alert_of(push);
        assert_eq!(push.parsed(), Push::alert(body.clone()));
        assert_eq!(account.open_push(&body), "standup");
    }
    server.clock.advance(100);
    assert_eq!(server.send_due().await, []);
}

#[tokio::test]
async fn the_largest_alert_fits_in_a_push() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    let alert = AlertUpload {
        id: AlertId([255; 16]),
        send_at: NOW,
        expires_at: NOW + 1,
        sealed: Blob(vec![255; SEALED_ALERT_LENS[2]]),
    };
    let change = AlertSetChange::Replace {
        alerts: vec![alert],
    };
    let _: PublishAlertsResponse = account
        .mac
        .publish(CalendarId([255; 16]), 1, 0, change)
        .await
        .ok();
    assert_eq!(server.send_due().await.len(), 1);
}

/// Several instances race for the same alerts, over and over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn instances_that_run_at_the_same_time_never_send_twice() {
    let server = Server::start().await;
    let (mut account, _) = server.account_with_phone().await;
    let second = account.add_phone(&server).await;
    second.register_push(&token(&second)).await;
    let calendar = account.calendar("busy");
    let mut senders = Vec::new();
    for _ in 0..4 {
        senders.push(instance(&server, server.pusher.clone()).await);
    }
    for round in 0..40u8 {
        let alerts = (0..50)
            .map(|n| {
                let mut id = [round; 16];
                id[0] = n;
                AlertUpload {
                    id: AlertId(id),
                    send_at: NOW,
                    expires_at: NOW + 900,
                    sealed: Blob(vec![n; SEALED_ALERT_LENS[0]]),
                }
            })
            .collect();
        let change = AlertSetChange::Replace { alerts };
        let _: PublishAlertsResponse = account
            .mac
            .publish(calendar, 1, u64::from(round), change)
            .await
            .ok();
        let all = senders.iter().map(|sender| sender.send_due());
        for result in futures_util::future::join_all(all).await {
            result.unwrap();
        }
        // One may have seen nothing to do while another still held it.
        senders[0].send_due().await.unwrap();
        let mut sent: HashMap<(String, AlertId), u32> = HashMap::new();
        for push in server.pusher.take() {
            let alert = alert_of(&push).alert_id;
            *sent.entry((push.token.0, alert)).or_default() += 1;
        }
        assert_eq!(sent.len(), 100, "round {round}");
        assert!(sent.values().all(|times| *times == 1), "round {round}");
    }
}

/// The process dies after it handed the alert to Apple. Nobody can know whether it arrived, so
/// it is sent again, in a form that replaces the first.
#[tokio::test]
async fn an_alert_in_the_hands_of_a_crashed_instance_is_sent_when_its_lease_ends() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    account.publish_one("event", NOW, NOW + 900).await;
    let pusher = SlowPusher::new();
    // A runtime of its own can be ended with everything in it, as a process is.
    let (doomed, runtime) = {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let app = App::new(
            Config::new(HOST),
            server.db.second_pool().await,
            pusher.clone(),
            server.clock.clone(),
        );
        (Sender::new(app), runtime)
    };
    runtime.spawn(async move { doomed.send_due().await });
    pusher.has_started().await;
    runtime.shutdown_background();

    server.clock.advance(59);
    assert_eq!(server.send_due().await, [], "the lease still runs");
    server.clock.advance(1);
    let again = server.send_due().await;
    assert_eq!(again.len(), 1);
    assert_eq!(account.open_push(&alert_of(&again[0])), "event");
    assert_eq!(
        again[0].collapse_id,
        Some(alert_of(&again[0]).alert_id.to_string())
    );
    server.clock.advance(100);
    assert_eq!(server.send_due().await, []);
}

#[tokio::test]
async fn an_alert_claimed_but_never_begun_is_sent_when_its_lease_ends() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    account.publish_one("event", NOW, NOW + 900).await;
    server.pusher.answer_next(temporary(Some(1)));
    server.send_due().await;
    sqlx::query("UPDATE deliveries SET lease_id = '\\x01', lease_until = $1")
        .bind(NOW + 60)
        .execute(&server.db.pool)
        .await
        .unwrap();
    server.clock.advance(59);
    assert_eq!(server.send_due().await, []);
    server.clock.advance(1);
    assert_eq!(server.send_due().await.len(), 1);
}

#[tokio::test]
async fn an_instance_that_lost_its_lease_changes_nothing_when_it_wakes_up() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    account.publish_one("event", NOW, NOW + 900).await;
    let pusher = SlowPusher::new();
    pusher.pushes.answer_next(temporary(None));
    let slow = instance(&server, pusher.clone()).await;
    let sleeping = tokio::spawn(async move { slow.send_due().await });
    pusher.has_started().await;
    server.clock.advance(60);
    assert_eq!(server.send_due().await.len(), 1);
    // It was refused, which would mean another try if the alert were still its own.
    pusher.may_finish.add_permits(1);
    sleeping.await.unwrap().unwrap();
    server.clock.advance(60);
    assert_eq!(server.send_due().await, []);
    assert_eq!(
        server
            .count("SELECT count(*) FROM deliveries WHERE state = 'sent'")
            .await,
        1
    );
}

#[tokio::test]
async fn a_refused_alert_is_tried_again_at_growing_intervals_until_the_event_ends() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    account.publish_one("event", NOW, NOW + 1000).await;
    let mut tries = Vec::new();
    for second in 0..=1100 {
        server.clock.set(NOW + second);
        server.pusher.answer_next(temporary(None));
        let pushes = server.send_due().await;
        if pushes.is_empty() {
            // Take the answer back: nothing asked for it.
            continue_without_answer(&server).await;
        } else {
            tries.push(second);
            assert_eq!(pushes.len(), 1);
        }
    }
    assert_eq!(tries, [0, 2, 6, 14, 30, 62, 126, 254, 510, 810]);
}

async fn continue_without_answer(server: &Server) {
    let push = OutgoingPush {
        token: Sensitive(String::new()),
        environment: PushEnvironment::Production,
        kind: PushKind::Background,
        priority: 5,
        expiration: 0,
        collapse_id: None,
        apns_id: [0; 16],
        payload: Vec::new(),
    };
    let _ = server.pusher.push(push).await;
    server.pusher.take();
}

#[tokio::test]
async fn each_kind_of_refusal_is_handled_in_its_way() {
    let reason = || Reason::new("Something");
    // The refusal, and after how many seconds there is another try, if at all.
    for (error, next) in [
        (
            PushError::Temporary {
                reason: reason(),
                retry_after: Some(40),
            },
            Some(40),
        ),
        (PushError::Unknown { reason: reason() }, Some(30)),
        (PushError::Misconfigured { reason: reason() }, Some(30)),
        (PushError::Rejected { reason: reason() }, None),
    ] {
        let server = Server::start().await;
        let (account, _) = server.account_with_phone().await;
        account.publish_one("event", NOW, NOW + 900).await;
        server.pusher.answer_next(Err(error));
        let first = server.send_due().await;
        assert_eq!(first.len(), 1);
        if let Some(seconds) = next {
            server.clock.advance(seconds - 1);
            assert_eq!(server.send_due().await, []);
            server.clock.advance(1);
            // Under the same ID, which Apple's reports go by.
            assert_eq!(server.send_due().await, first);
        }
        server.clock.advance(500);
        assert_eq!(server.send_due().await, []);
    }
}

#[tokio::test]
async fn an_alert_is_never_sent_once_the_event_is_over() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    // The server was down from before the alert until after the event.
    account.publish_one("missed", NOW + 10, NOW + 100).await;
    server.clock.advance(100);
    assert_eq!(server.send_due().await, []);
    // Uploaded too late.
    account.publish_one("late", NOW + 10, NOW + 100).await;
    assert_eq!(server.send_due().await, []);
    // The event was only just created, and is still going on.
    account.publish_one("new", NOW + 10, NOW + 101).await;
    assert_eq!(server.send_due().await.len(), 1);
}

#[tokio::test]
async fn a_token_that_apple_no_longer_knows_is_dropped_and_a_new_one_gets_the_alert() {
    for error in [
        PushError::Unregistered { since: Some(NOW) },
        PushError::Unregistered { since: None },
        PushError::BadToken,
    ] {
        let server = Server::start().await;
        let (account, phone) = server.account_with_phone().await;
        account.publish_one("event", NOW, NOW + 900).await;
        server.pusher.answer_next(Err(error));
        assert_eq!(server.send_due().await.len(), 1);
        let list: DevicesResponse = phone.get("/v1/devices").await.ok();
        assert!(list.devices.iter().all(|device| !device.has_push_token));
        server.clock.advance(60);
        assert_eq!(server.send_due().await, []);
        phone.register_push(&"cd".repeat(32)).await;
        let pushes = server.send_due().await;
        assert_eq!(pushes.len(), 1);
        assert_eq!(pushes[0].token.0, "cd".repeat(32));
    }
}

#[tokio::test]
async fn a_token_registered_after_apple_lost_track_of_it_is_kept() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.publish_one("event", NOW, NOW + 900).await;
    server.pusher.answer_next(Err(PushError::Unregistered {
        since: Some(NOW - 1),
    }));
    server.send_due().await;
    let list: DevicesResponse = phone.get("/v1/devices").await.ok();
    assert!(list.devices.iter().any(|device| device.has_push_token));
}

#[tokio::test]
async fn a_moved_alert_is_sent_again_and_an_unchanged_one_is_not() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    let calendar = account.calendar("work");
    let publish = async |revision: u64, send_at: i64| {
        let alert = account.alert("work", "event", revision + 1, send_at, send_at + 900);
        let id = alert.id;
        let change = AlertSetChange::Replace {
            alerts: vec![alert],
        };
        let _: PublishAlertsResponse = account
            .mac
            .publish(calendar, 1, revision, change)
            .await
            .ok();
        id
    };
    let id = publish(0, NOW).await;
    assert_eq!(server.send_due().await.len(), 1);
    publish(1, NOW).await;
    assert_eq!(server.send_due().await, []);
    assert_eq!(publish(2, NOW + 60).await, id);
    server.clock.advance(60);
    let pushes = server.send_due().await;
    assert_eq!(pushes.len(), 1);
    assert_eq!(alert_of(&pushes[0]).send_at, NOW + 60);
    assert_eq!(alert_of(&pushes[0]).version, 3);
}

#[tokio::test]
async fn a_dismissed_or_removed_alert_is_not_sent() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    let dismissed = account.publish_one("dismissed", NOW + 60, NOW + 900).await;
    phone.dismiss(dismissed, NOW + 60).await.done();
    account.publish_one("removed", NOW + 60, NOW + 900).await;
    let calendar = account.calendar("calendar of removed");
    let change = AlertSetChange::Replace { alerts: vec![] };
    let _: PublishAlertsResponse = account.mac.publish(calendar, 1, 1, change).await.ok();
    server.clock.advance(60);
    assert_eq!(server.send_due().await, []);
}

#[tokio::test]
async fn an_alert_dismissed_or_removed_between_two_tries_is_not_tried_again() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    let id = account.publish_one("dismissed", NOW, NOW + 900).await;
    account.publish_one("removed", NOW, NOW + 900).await;
    server.pusher.answer_next(temporary(None));
    server.pusher.answer_next(temporary(None));
    assert_eq!(server.send_due().await.len(), 2);
    phone.dismiss(id, NOW).await.done();
    let calendar = account.calendar("calendar of removed");
    let change = AlertSetChange::Replace { alerts: vec![] };
    let _: PublishAlertsResponse = account.mac.publish(calendar, 1, 1, change).await.ok();
    server.clock.advance(60);
    assert_eq!(server.send_due().await, []);

    // It was only on its way to another calendar's set.
    let alert = account.alert("other", "removed", 1, NOW, NOW + 900);
    let change = AlertSetChange::Replace {
        alerts: vec![alert],
    };
    let _: PublishAlertsResponse = account
        .mac
        .publish(account.calendar("other"), 1, 0, change)
        .await
        .ok();
    let pushes = server.send_due().await;
    assert_eq!(pushes.len(), 1);
    assert_eq!(account.open_push(&alert_of(&pushes[0])), "removed");
}

#[tokio::test]
async fn an_alert_dismissed_while_it_is_being_sent_is_not_tried_again() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    let id = account.publish_one("event", NOW, NOW + 900).await;
    let pusher = SlowPusher::new();
    pusher.pushes.answer_next(temporary(None));
    let sender = instance(&server, pusher.clone()).await;
    let sending = tokio::spawn(async move { sender.send_due().await });
    pusher.has_started().await;
    phone.dismiss(id, NOW).await.done();
    pusher.may_finish.add_permits(1);
    sending.await.unwrap().unwrap();
    server.clock.advance(100);
    assert_eq!(server.send_due().await, []);
}

#[tokio::test]
async fn an_alert_in_two_sets_is_sent_once() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    for calendar in ["one", "two"] {
        let alert = account.alert(calendar, "event", 1, NOW, NOW + 900);
        let change = AlertSetChange::Replace {
            alerts: vec![alert],
        };
        let _: PublishAlertsResponse = account
            .mac
            .publish(account.calendar(calendar), 1, 0, change)
            .await
            .ok();
    }
    assert_eq!(server.send_due().await.len(), 1);
}

#[tokio::test]
async fn a_removed_iphone_gets_nothing_more() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.publish_one("event", NOW, NOW + 900).await;
    server.pusher.answer_next(temporary(None));
    server.send_due().await;
    account.remove(&account.mac, &phone).await;
    account.publish_one("another", NOW, NOW + 900).await;
    server.clock.advance(60);
    assert_eq!(server.send_due().await, []);
}

#[tokio::test]
async fn a_background_push_is_tried_a_few_times_and_never_after_an_unclear_answer() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    for _ in 0..10 {
        server.pusher.answer_next(temporary(None));
    }
    account.mac.dismiss(AlertId([1; 16]), NOW).await.done();
    let mut tries = 0;
    for _ in 0..20 {
        tries += server.send_due().await.len();
        server.clock.advance(60);
    }
    assert_eq!(tries, 5);

    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    server.pusher.answer_next(Err(PushError::Unknown {
        reason: Reason::new("TimedOut"),
    }));
    account.mac.dismiss(AlertId([1; 16]), NOW).await.done();
    assert_eq!(server.send_due().await.len(), 1);
    server.clock.advance(600);
    assert_eq!(server.send_due().await, []);
}

/// Publishes `count` alerts that nobody opens, all due at once.
async fn publish_many(mac: &Client, count: u8) {
    let alerts = (1..=count)
        .map(|n| AlertUpload {
            id: AlertId([n; 16]),
            send_at: NOW,
            expires_at: NOW + 900,
            sealed: Blob(vec![n; SEALED_ALERT_LENS[0]]),
        })
        .collect();
    let change = AlertSetChange::Replace { alerts };
    let _: PublishAlertsResponse = mac.publish(CalendarId([1; 16]), 1, 0, change).await.ok();
}

#[tokio::test]
async fn accounts_take_turns_when_there_is_not_room_for_all() {
    let server = Server::start().await;
    for _ in 0..5 {
        let (busy, _) = server.account_with_phone().await;
        publish_many(&busy.mac, 30).await;
    }
    server.clock.advance(5);
    let (quiet, phone) = server.account_with_phone().await;
    quiet.publish_one("event", NOW + 5, NOW + 900).await;

    let pusher = SlowPusher::new();
    let sender = instance(&server, pusher.clone()).await;
    let running = tokio::spawn(sender.run(CancellationToken::new()));
    assert_eq!(pusher.asked_for(&phone).await, 1);
    running.abort();
}

#[tokio::test]
async fn one_account_never_takes_all_the_room() {
    let server = Server::start().await;
    let (busy, busy_phone) = server.account_with_phone().await;
    publish_many(&busy.mac, 100).await;
    let pusher = SlowPusher::new();
    let sender = instance(&server, pusher.clone()).await;
    let running = tokio::spawn(sender.run(CancellationToken::new()));
    let taken = pusher.asked_for(&busy_phone).await;
    assert!((1..64).contains(&taken), "{taken}");
    // There is room for someone new.
    let (quiet, phone) = server.account_with_phone().await;
    quiet.publish_one("event", NOW, NOW + 900).await;
    // Longer than a round, so that it has been looked for.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(pusher.asked_for(&phone).await, 1);
    running.abort();
}

/// A request takes up room until it is answered, whatever becomes of its alert meanwhile.
#[tokio::test]
async fn an_account_gets_no_more_room_by_ending_the_alerts_it_has_under_way() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let second = account.add_phone(&server).await;
    second.register_push(&token(&second)).await;
    publish_many(&account.mac, 100).await;
    let pusher = SlowPusher::new();
    let sender = instance(&server, pusher.clone()).await;
    let running = tokio::spawn(sender.run(CancellationToken::new()));
    // Without the news of the dismissals, which has room of its own.
    let alerts_started = async || {
        let mut started = pusher.all_started().await;
        started.retain(|push| push.kind == PushKind::Alert);
        started
    };
    let taken = alerts_started().await;
    let ids: HashSet<_> = taken.iter().map(|push| alert_of(push).alert_id).collect();
    let (dismissed, removed): (Vec<_>, Vec<_>) = ids.iter().partition(|id| id.0[0] % 2 == 0);
    assert!(!dismissed.is_empty() && !removed.is_empty());

    for id in dismissed {
        account.mac.dismiss(id, NOW).await.done();
    }
    assert_eq!(alerts_started().await.len(), taken.len());
    let change = AlertSetChange::Delta {
        upsert: vec![],
        remove: removed,
    };
    let _: PublishAlertsResponse = account
        .mac
        .publish(CalendarId([1; 16]), 1, 1, change)
        .await
        .ok();
    assert_eq!(alerts_started().await.len(), taken.len());
    // This deletes what is being sent to it.
    assert!(taken.iter().any(|push| push.token.0 == token(&phone)));
    account.remove(&account.mac, &phone).await;
    assert_eq!(alerts_started().await.len(), taken.len());

    // Once they are answered, the rest go out.
    pusher.may_finish.add_permits(1000);
    assert!(pusher.asked_for(&second).await > 80);
    running.abort();
}

#[tokio::test]
async fn background_pushes_of_one_account_never_take_all_the_room() {
    for sync in [false, true] {
        let server = Server::start().await;
        let cause_push = async |account: &Account, n: u8| {
            if !sync {
                account.mac.dismiss(AlertId([1; 16]), NOW).await.done();
                return;
            }
            let channel = ChannelId([n; 16]);
            let secret = "t".repeat(32);
            let request = PutChannelRequest {
                calendar_id: CalendarId([1; 16]),
                token: Sensitive(secret.clone()),
                expires_at: NOW + 900,
            };
            let path = format!("/v1/channels/{channel}");
            account.mac.put(&path, &request).await.done();
            server
                .google(&[
                    ("X-Goog-Channel-ID", &channel.to_string()),
                    ("X-Goog-Channel-Token", &secret),
                    ("X-Goog-Resource-State", "exists"),
                ])
                .await;
        };
        let mut busy = server.account().await;
        for _ in 0..20 {
            let phone = busy.add_phone(&server).await;
            phone.register_push(&token(&phone)).await;
        }
        cause_push(&busy, 1).await;
        let pusher = SlowPusher::new();
        let sender = instance(&server, pusher.clone()).await;
        let running = tokio::spawn(sender.run(CancellationToken::new()));
        pusher.all_started().await;

        let (quiet, phone) = server.account_with_phone().await;
        cause_push(&quiet, 2).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(pusher.asked_for(&phone).await, 1, "sync: {sync}");
        running.abort();
    }
}

#[tokio::test]
async fn the_next_alert_goes_out_as_soon_as_one_is_done() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    publish_many(&account.mac, 200).await;
    let pusher = SlowPusher::new();
    let sender = instance(&server, pusher.clone()).await;
    let running = tokio::spawn(sender.run(CancellationToken::new()));
    // With one batch in each round, it would take 12 seconds.
    pusher.may_finish.add_permits(200);
    let all = async {
        while pusher.asked.lock().unwrap().len() < 200 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(6), all)
        .await
        .expect("they wait for the next round");
    assert_eq!(pusher.asked_for(&phone).await, 200);
    running.abort();
}

#[tokio::test]
async fn a_pile_of_dismissals_holds_up_no_other_account_and_no_sync() {
    let server = Server::start().await;
    let (busy, _) = server.account_with_phone().await;
    for n in 1..=40 {
        busy.mac.dismiss(AlertId([n; 16]), NOW).await.done();
    }
    let (quiet, phone) = server.account_with_phone().await;
    quiet.mac.dismiss(AlertId([1; 16]), NOW).await.done();
    let channel = ChannelId([1; 16]);
    let secret = "t".repeat(32);
    let request = PutChannelRequest {
        calendar_id: CalendarId([1; 16]),
        token: Sensitive(secret.clone()),
        expires_at: NOW + 900,
    };
    let path = format!("/v1/channels/{channel}");
    quiet.mac.put(&path, &request).await.done();
    server
        .google(&[
            ("X-Goog-Channel-ID", &channel.to_string()),
            ("X-Goog-Channel-Token", &secret),
            ("X-Goog-Resource-State", "exists"),
        ])
        .await;

    let pusher = SlowPusher::new();
    let sender = instance(&server, pusher.clone()).await;
    let running = tokio::spawn(sender.run(CancellationToken::new()));
    assert_eq!(pusher.asked_for(&phone).await, 2);
    running.abort();
}

/// What a deploy does to the old instance.
#[tokio::test]
async fn a_sender_that_is_told_to_stop_finishes_what_it_began() {
    let server = Server::start().await;
    let (account, _) = server.account_with_phone().await;
    account.publish_one("event", NOW, NOW + 900).await;
    let pusher = SlowPusher::new();
    let stop = CancellationToken::new();
    let sender = instance(&server, pusher.clone()).await;
    let mut running = tokio::spawn(sender.run(stop.clone()));
    pusher.has_started().await;
    stop.cancel();
    let waiting = tokio::time::timeout(Duration::from_millis(50), &mut running).await;
    assert!(waiting.is_err(), "it must wait for the answer");
    pusher.may_finish.add_permits(1);
    running.await.unwrap();
    assert_eq!(pusher.pushes.take().len(), 1);
    assert_eq!(
        server
            .count("SELECT count(*) FROM deliveries WHERE state = 'sent'")
            .await,
        1
    );
    assert_eq!(server.send_due().await, []);
}
