use daze_proto::*;

use crate::common::*;

/// Alerts that nobody decrypts, with IDs in order.
fn some(numbers: impl IntoIterator<Item = u16>) -> Vec<AlertUpload> {
    numbers
        .into_iter()
        .map(|n| AlertUpload {
            id: id(n),
            send_at: NOW + 100,
            expires_at: NOW + 1000,
            sealed: Blob(vec![n as u8; SEALED_ALERT_LENS[0]]),
        })
        .collect()
}

fn id(n: u16) -> AlertId {
    let mut id = [0; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    AlertId(id)
}

fn replace(alerts: Vec<AlertUpload>) -> AlertSetChange {
    AlertSetChange::Replace { alerts }
}

fn delta(upsert: Vec<AlertUpload>, remove: impl IntoIterator<Item = u16>) -> AlertSetChange {
    AlertSetChange::Delta {
        upsert,
        remove: remove.into_iter().map(id).collect(),
    }
}

const CALENDAR: CalendarId = CalendarId([1; 16]);

struct Set(Client);

impl Set {
    async fn publish(&self, base: u64, change: AlertSetChange) {
        let response: PublishAlertsResponse = self.0.publish(CALENDAR, 1, base, change).await.ok();
        assert_eq!(response.revision, base + 1);
    }

    async fn since(&self, since: u64) -> AlertSetResponse {
        self.page(since, None).await
    }

    async fn page(&self, since: u64, after: Option<AlertId>) -> AlertSetResponse {
        let after = after.map_or(String::new(), |after| format!("&after={after}"));
        let path = format!("/v1/alert-sets/{CALENDAR}?since={since}&generation=1{after}");
        self.0.get(&path).await.ok()
    }
}

fn ids(set: &AlertSetResponse) -> Vec<AlertId> {
    set.alerts.iter().map(|alert| alert.id).collect()
}

#[tokio::test]
async fn a_set_is_published_whole_and_then_in_differences() {
    let server = Server::start().await;
    let set = Set(server.account().await.mac);
    let nothing = set.since(0).await;
    assert_eq!((nothing.revision, nothing.alerts.len()), (0, 0));

    set.publish(0, replace(some([1, 2, 3]))).await;
    set.publish(1, delta(some([3, 4]), [1, 99])).await;
    let all = set.since(0).await;
    assert!(all.full);
    assert_eq!(all.revision, 2);
    assert_eq!(ids(&all), [id(2), id(3), id(4)]);
    let versions: Vec<u64> = all.alerts.iter().map(|alert| alert.version).collect();
    assert_eq!(versions, [1, 2, 2]);

    let newer = set.since(1).await;
    assert!(!newer.full);
    assert_eq!(ids(&newer), [id(3), id(4)]);
    assert_eq!(newer.removed, [id(1)]);

    set.publish(2, replace(some([4]))).await;
    let newer = set.since(2).await;
    assert_eq!(ids(&newer), [id(4)]);
    assert_eq!(newer.removed, [id(2), id(3)]);
    // Back again, it is no longer among the removed.
    set.publish(3, delta(some([2]), [])).await;
    let newer = set.since(2).await;
    assert_eq!(ids(&newer), [id(2), id(4)]);
    assert_eq!(newer.removed, [id(3)]);

    // A calendar that is gone.
    set.publish(4, replace(vec![])).await;
    assert_eq!(ids(&set.since(0).await), []);
    let sets: AlertSetsResponse = set.0.get("/v1/alert-sets").await.ok();
    assert_eq!(sets.generation, 1);
    assert_eq!(
        sets.sets,
        [AlertSetRevision {
            calendar_id: CALENDAR,
            revision: 5,
        }]
    );
}

#[tokio::test]
async fn publishing_on_an_old_revision_changes_nothing() {
    let server = Server::start().await;
    let set = Set(server.account().await.mac);
    set.publish(0, replace(some([1]))).await;
    for base in [0, 2] {
        let error = set
            .0
            .publish(CALENDAR, 1, base, replace(some([2])))
            .await
            .error(ErrorCode::StaleRevision);
        assert_eq!(error.current, Some(1));
    }
    set.0
        .publish(CALENDAR, 2, 1, replace(some([2])))
        .await
        .error(ErrorCode::StaleGeneration);
    assert_eq!(ids(&set.since(0).await), [id(1)]);
}

#[tokio::test]
async fn of_two_devices_publishing_at_once_one_starts_over() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    for base in 0..10 {
        let (one, two) = tokio::join!(
            account.mac.publish(CALENDAR, 1, base, replace(some([1]))),
            phone.publish(CALENDAR, 1, base, replace(some([2]))),
        );
        let (stored, stale) = if one.status.is_success() {
            (one, two)
        } else {
            (two, one)
        };
        let _: PublishAlertsResponse = stored.ok();
        stale.error(ErrorCode::StaleRevision);
    }
}

#[tokio::test]
async fn impossible_alerts_are_refused() {
    let server = Server::start().await;
    let set = Set(server.account().await.mac);
    let changes: [fn(&mut AlertUpload); 4] = [
        |it| it.sealed.0.push(0),
        |it| it.expires_at = it.send_at,
        |it| it.send_at = -1,
        |it| {
            it.send_at = NOW + MAX_SEND_AHEAD_SECONDS + 1;
            it.expires_at = it.send_at + 1;
        },
    ];
    let mut invalid: Vec<AlertSetChange> = changes
        .iter()
        .map(|change| {
            let mut alerts = some([1]);
            change(&mut alerts[0]);
            replace(alerts)
        })
        .collect();
    invalid.push(delta(some([1]), [1]));
    invalid.push(replace(some([1, 1])));
    invalid.push(replace(some(0..=MAX_ALERTS_PER_REQUEST as u16)));
    for change in invalid {
        set.0
            .publish(CALENDAR, 1, 0, change)
            .await
            .error(ErrorCode::InvalidRequest);
    }
}

#[tokio::test]
async fn a_set_holds_ten_thousand_alerts_and_is_read_in_pages() {
    let server = Server::start().await;
    let set = Set(server.account().await.mac);
    for part in 0..5 {
        let numbers = part * 2000..(part + 1) * 2000;
        set.publish(u64::from(part), delta(some(numbers), [])).await;
    }
    set.0
        .publish(CALENDAR, 1, 5, delta(some([10_000]), []))
        .await
        .error(ErrorCode::TooLarge);
    // As many out as in.
    set.publish(5, delta(some([10_000]), [0])).await;

    let mut page = set.since(1).await;
    assert_eq!(page.removed, [id(0)]);
    let mut seen = ids(&page);
    let mut pages = 1;
    while let Some(next) = page.next {
        assert_eq!(page.alerts.len(), MAX_ALERTS_PER_PAGE as usize);
        page = set.page(1, Some(next)).await;
        assert_eq!((page.revision, page.removed.len()), (6, 0));
        seen.extend(ids(&page));
        pages += 1;
    }
    assert_eq!(pages, 9);
    assert_eq!(seen, (2000..=10_000).map(id).collect::<Vec<_>>());
}

#[tokio::test]
async fn an_expired_alert_leaves_its_set_without_a_new_revision() {
    let server = Server::start().await;
    let set = Set(server.account().await.mac);
    set.publish(0, replace(some([1]))).await;
    server.clock.advance(1000);
    for _ in 0..2 {
        let now = set.since(0).await;
        assert_eq!((now.revision, now.alerts.len()), (1, 0));
        daze_server::cleanup::run(&server.db.pool, server.now())
            .await
            .unwrap();
    }
    assert_eq!(server.count("SELECT count(*) FROM alerts").await, 0);
}

#[tokio::test]
async fn removals_are_remembered_for_a_month_and_then_the_whole_set_is_sent() {
    let server = Server::start().await;
    let set = Set(server.account().await.mac);
    set.publish(0, replace(some([1, 2]))).await;
    set.publish(1, delta(vec![], [1])).await;
    set.publish(2, delta(some([3]), [])).await;
    let clean_up = async |days: i64| {
        server.clock.set(NOW + days * 24 * 60 * 60);
        daze_server::cleanup::run(&server.db.pool, server.now())
            .await
            .unwrap();
        set.since(1).await
    };
    let after = clean_up(30).await;
    assert_eq!((after.full, after.removed.len()), (false, 1));
    let after = clean_up(32).await;
    assert_eq!((after.full, after.removed.len()), (true, 0));
    // A copy that already knew of the removal is still told only what is new.
    assert!(!set.since(2).await.full);
    // A copy from the future, as after the server was restored from a backup.
    assert!(set.since(9).await.full);
}

#[tokio::test]
async fn only_so_many_removals_are_remembered_and_older_copies_get_the_whole_set() {
    let server = Server::start().await;
    let set = Set(server.account().await.mac);
    set.publish(0, replace(some([1, 2, 3]))).await;
    set.publish(1, delta(vec![], [1])).await;
    set.publish(2, delta(vec![], [2])).await;
    assert_eq!(set.since(1).await.removed, [id(1), id(2)]);

    // 9,999 come and go again, which with the two makes one too many.
    let mut revision = 3;
    for part in 0..5 {
        let numbers = 1000 + part * 2000..(1000 + (part + 1) * 2000).min(10_999);
        set.publish(revision, delta(some(numbers), [])).await;
        revision += 1;
    }
    set.publish(revision, delta(vec![], 1000..10_999)).await;
    let whole = set.since(1).await;
    assert_eq!((whole.full, ids(&whole)), (true, vec![id(3)]));
    assert_eq!(whole.removed, []);
    // A copy that knew of the first removal is still told the rest.
    let after = set.since(2).await;
    assert_eq!((after.full, after.removed.len()), (false, 10_000));
}

#[tokio::test]
async fn an_account_has_room_for_only_so_many_sets() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    sqlx::query(
        "INSERT INTO alert_sets (account_id, calendar_id, revision, change_seq)
         SELECT account_id, decode(lpad(to_hex(n), 32, '0'), 'hex'), 1, 1
         FROM accounts, generate_series(1, 999) n",
    )
    .execute(&server.db.pool)
    .await
    .unwrap();
    let last = CalendarId([1; 16]);
    let empty = || replace(vec![]);
    let _: PublishAlertsResponse = mac.publish(last, 1, 0, empty()).await.ok();
    mac.publish(CalendarId([2; 16]), 1, 0, empty())
        .await
        .error(ErrorCode::TooLarge);
    // Those it has can still change.
    let _: PublishAlertsResponse = mac.publish(last, 1, 1, empty()).await.ok();

    // Nor does a rotation make room for more.
    let started: StartRotationResponse = mac
        .post("/v1/rotations", &StartRotationRequest { generation: 1 })
        .await
        .ok();
    sqlx::query(
        "INSERT INTO staged_alert_sets (account_id, calendar_id, revision)
         SELECT account_id, calendar_id, 1 FROM alert_sets",
    )
    .execute(&server.db.pool)
    .await
    .unwrap();
    let alert = &some([1])[0];
    let request = StageAlertsRequest {
        sets: vec![StagedAlertSet {
            calendar_id: CalendarId([3; 16]),
            revision: 1,
            alerts: vec![EncryptedAlert {
                id: alert.id,
                version: 1,
                send_at: alert.send_at,
                expires_at: alert.expires_at,
                sealed: alert.sealed.clone(),
            }],
        }],
    };
    let path = format!("/v1/rotations/{}/alerts", started.rotation_id);
    mac.post(&path, &request).await.error(ErrorCode::TooLarge);
}

#[tokio::test]
async fn a_dismissal_is_passed_on_once_and_kept_until_the_event_ends() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.mac.register_push(&token(&account.mac)).await;
    let alert = account.publish_one("event", NOW + 10, NOW + 500).await;
    account.mac.dismiss(alert, NOW + 10).await.done();
    account.mac.dismiss(alert, NOW + 10).await.done();
    let pushes = server.send_due().await;
    assert_eq!(pushes.len(), 1, "to the phone only, and once");
    assert_eq!(pushes[0].token.0, token(&phone));
    assert_eq!((pushes[0].priority, &pushes[0].collapse_id), (5, &None));
    assert_eq!(pushes[0].expiration, NOW + 3600);
    let dismissal = Dismissal {
        alert_id: alert,
        send_at: NOW + 10,
    };
    assert_eq!(pushes[0].parsed(), Push::dismiss(vec![dismissal]));

    let kept = async |at: i64| {
        server.clock.set(at);
        daze_server::cleanup::run(&server.db.pool, at)
            .await
            .unwrap();
        phone.changes(0, 1).await.dismissals.len()
    };
    assert_eq!(kept(NOW + 499).await, 1);
    assert_eq!(kept(NOW + 500).await, 0);
}

#[tokio::test]
async fn many_dismissals_go_out_in_several_pushes() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    let dismissals: Vec<Dismissal> = (0..100)
        .map(|n| Dismissal {
            alert_id: id(n),
            send_at: NOW,
        })
        .collect();
    account
        .mac
        .post("/v1/dismissals", &DismissRequest { dismissals })
        .await
        .done();
    let mut seen = Vec::new();
    for push in server.send_due().await {
        assert_eq!(push.token.0, token(&phone));
        let PushBody::Dismiss { alerts } = push.parsed().daze else {
            panic!("not a dismissal");
        };
        assert!(alerts.len() <= MAX_DISMISSALS_PER_PUSH);
        seen.extend(alerts);
    }
    assert_eq!(seen.len(), 100);
    account
        .mac
        .post("/v1/dismissals", &DismissRequest { dismissals: vec![] })
        .await
        .error(ErrorCode::InvalidRequest);
}
