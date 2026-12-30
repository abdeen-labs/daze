use daze_crypto::pairing::NewMac;
use daze_crypto::{RecoveryKey, SealedAccountKey, os_random};
use daze_proto::*;

use crate::common::*;

/// The new account key as `device` gets and checks it.
async fn adopt(account: &Account, device: &Client) -> daze_crypto::AccountKey {
    let response: RotatedKeyResponse = device.get("/v1/devices/me/key").await.ok();
    let sealed = SealedAccountKey::from_bytes(&response.sealed_key.0).unwrap();
    // Against a roster it already trusted: `account` holds the one from before.
    let received = sealed
        .open_rotated(&account.key, &account.roster, &device.keys)
        .unwrap();
    let roster = received
        .record_key()
        .open(
            received.roster_id(),
            response.roster.version,
            &response.roster.sealed.0,
        )
        .unwrap();
    let (key, _) = received.finish(&roster).unwrap();
    assert_eq!(key.generation(), response.generation);
    key
}

#[tokio::test]
async fn removing_a_device_replaces_the_key_and_everything_under_it() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let lost = account.add_phone(&server).await;
    let mac = account.mac.clone();
    mac.register_push(&token(&mac)).await;
    account.write(&rule("lunch", "at noon"), 0).await;
    account.write(&rule("lunch", "at one"), 1).await;
    account.publish_one("event", NOW + 500, NOW + 900).await;
    account.mac.dismiss(AlertId([1; 16]), NOW).await.done();
    server.send_due().await;
    mac.get("/v1/devices/me/key")
        .await
        .error(ErrorCode::NotFound);

    account.remove(&mac, &lost).await;
    let pin = account.roster.head();
    let rotating = account
        .prepare_rotation(&server, &mac, &[&lost], &pin)
        .await;
    let old_key = account.key.clone();
    let reply = mac
        .post(&rotating.path("/commit"), &rotating.commit)
        .await
        .ok::<CommitRotationResponse>();
    assert_eq!(reply.generation, 2);

    // Each device gets the key, from a server it needn't trust.
    let new_key = rotating.rotation.new_key().clone();
    assert!(adopt(&account, &phone).await == new_key);
    assert!(adopt(&account, &mac).await == new_key);

    let seen: AccountResponse = phone.get("/v1/account").await.ok();
    assert_eq!((seen.generation, seen.rotation_needed), (2, false));
    phone
        .get("/v1/changes?since=0&generation=1")
        .await
        .error(ErrorCode::StaleGeneration);
    let changes = phone.changes(0, 2).await;
    let mut contents: Vec<_> = changes
        .records
        .iter()
        .map(|record| (record.version, open_record(&new_key, record)))
        .collect();
    contents.sort_by_key(|(version, _)| *version);
    assert_eq!(contents[0], (2, rule("lunch", "at one")));
    assert_eq!(contents.len(), 2, "and the roster");
    assert_eq!(changes.alert_sets.len(), 1);
    assert_eq!(changes.dismissals.len(), 1);

    let set = &changes.alert_sets[0];
    let path = format!("/v1/alert-sets/{}?since=0&generation=2", set.calendar_id);
    let alerts: AlertSetResponse = phone.get(&path).await.ok();
    assert_eq!((alerts.revision, alerts.alerts[0].version), (1, 1));
    account.key = new_key;
    let push = AlertPush {
        account_id: account.id(),
        calendar_id: set.calendar_id,
        alert_id: alerts.alerts[0].id,
        version: 1,
        send_at: NOW + 500,
        sealed: alerts.alerts[0].sealed.clone(),
    };
    assert_eq!(account.open_push(&push), "event");
    assert!(old_key != account.key);

    // Everyone else is told at once, iPhones too, although this one was just sent a push.
    let pushes = server.send_due().await;
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].token.0, token(&phone));
    assert_eq!(pushes[0].parsed(), Push::sync(vec![], false));

    // Writing goes on, in new changes after the new cursor.
    account.write(&rule("lunch", "at two"), 2).await;
    let next = phone.changes(changes.cursor, 2).await;
    assert_eq!(next.records.len(), 1);
}

#[tokio::test]
async fn while_a_rotation_is_open_writes_wait_and_all_else_works() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let alert = account.publish_one("event", NOW, NOW + 900).await;
    let later = account.publish_one("later", NOW + 100, NOW + 900).await;
    let mac = account.mac.clone();
    let session = PairingSessionId([1; 16]);
    let open = OpenPairingRequest {
        session_id: session,
        flow: PairingFlow::AddIphone,
        device: None,
    };
    let _: OpenPairingResponse = mac.post("/v1/pairing", &open).await.ok();
    let started: StartRotationResponse = mac
        .post("/v1/rotations", &StartRotationRequest { generation: 1 })
        .await
        .ok();
    assert_eq!(started.expires_at, NOW + 600);

    let refused = |reply: Reply| {
        let error = reply.error(ErrorCode::RotationInProgress);
        assert!(error.retry_after.is_some());
    };
    let record = account.put_records(vec![seal_record(&account.key, &rule("a", "x"), 0)]);
    refused(phone.post("/v1/records", &record).await);
    refused(
        phone
            .publish(
                account.calendar("x"),
                1,
                0,
                AlertSetChange::Replace { alerts: vec![] },
            )
            .await,
    );
    let channel = PutChannelRequest {
        calendar_id: CalendarId([1; 16]),
        token: Sensitive("t".repeat(32)),
        expires_at: NOW + 1000,
    };
    let channel_path = format!("/v1/channels/{}", ChannelId([1; 16]));
    refused(phone.put(&channel_path, &channel).await);
    refused(phone.delete(&channel_path).await);
    refused(account.replace_recovery(&server, &mac).await);
    refused(phone.post("/v1/pairing", &open).await);
    let newcomer = server.device(Platform::Ios);
    let claim = ClaimPairingRequest {
        device: newcomer.as_new(),
        proof: Bytes([1; 32]),
    };
    refused(
        newcomer
            .post(&format!("/v1/pairing/{session}/claim"), &claim)
            .await,
    );
    refused(
        phone
            .post("/v1/rotations", &StartRotationRequest { generation: 1 })
            .await,
    );

    // Reading and dismissing work, and alerts are sent.
    assert_eq!(phone.changes(0, 1).await.records.len(), 1);
    let sent = server.send_due().await;
    assert_eq!(sent.len(), 1);
    assert_eq!(alert_of(&sent[0]).alert_id, alert);
    mac.dismiss(later, NOW + 100).await.done();
    phone.register_push(&"cd".repeat(32)).await;
}

#[tokio::test]
async fn an_approval_waits_for_the_rotation_too() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let by = account.mac.clone();
    let mac = server.device(Platform::Macos);
    let waiting = NewMac::start(&mac.keys, NOW, &mut os_random());
    let id = PairingSessionId(*waiting.session().as_bytes());
    let open = OpenPairingRequest {
        session_id: id,
        flow: PairingFlow::AddMac,
        device: Some(mac.as_new()),
    };
    let _: OpenPairingResponse = mac.post("/v1/pairing", &open).await.ok();
    let _: StartRotationResponse = by
        .post("/v1/rotations", &StartRotationRequest { generation: 1 })
        .await
        .ok();
    let approval = daze_crypto::pairing::ScannedMac::scan(&waiting.code(), &by.keys, NOW)
        .unwrap()
        .approve(
            &account.key,
            &account.roster,
            &by.keys,
            NOW,
            &mut os_random(),
        )
        .unwrap();
    account
        .approve(&by, &format!("/v1/pairing/{id}"), mac.as_new(), approval)
        .await
        .error(ErrorCode::RotationInProgress);
}

#[tokio::test]
async fn an_abandoned_or_idle_rotation_leaves_everything_as_it_was() {
    let server = Server::start().await;
    let (account, lost) = server.account_with_phone().await;
    let mac = &account.mac;
    account.write(&rule("a", "x"), 0).await;
    account.publish_one("event", NOW + 5000, NOW + 9000).await;
    account.remove(mac, &lost).await;
    let pin = account.roster.head();
    let before = contents(&server, &account).await;

    let rotating = account.prepare_rotation(&server, mac, &[&lost], &pin).await;
    assert_ne!(contents(&server, &account).await, before);
    mac.delete(&rotating.path("")).await.done();
    assert_eq!(contents(&server, &account).await, before);
    mac.post(&rotating.path("/commit"), &rotating.commit)
        .await
        .error(ErrorCode::NotFound);

    // One that nobody continues ends by itself, ten minutes after its last request.
    let rotating = account.prepare_rotation(&server, mac, &[&lost], &pin).await;
    server.clock.advance(599);
    let record = EncryptedRecord {
        id: RecordId([1; 16]),
        version: 1,
        sealed: Blob(vec![0; 60]),
    };
    let stage = StageRecordsRequest {
        records: vec![record],
    };
    mac.post(&rotating.path("/records"), &stage).await.done();
    server.clock.advance(599);
    let write = account.put_records(vec![seal_record(&account.key, &rule("b", "x"), 0)]);
    mac.post("/v1/records", &write)
        .await
        .error(ErrorCode::RotationInProgress);
    server.clock.advance(1);
    for path in ["/records", "/commit"] {
        let reply = if path == "/commit" {
            mac.post(&rotating.path(path), &rotating.commit).await
        } else {
            mac.post(&rotating.path(path), &stage).await
        };
        reply.error(ErrorCode::NotFound);
    }
    let _: PutRecordsResponse = mac.post("/v1/records", &write).await.ok();
    let seen: AccountResponse = mac.get("/v1/account").await.ok();
    assert_eq!((seen.generation, seen.rotation_needed), (1, true));
    daze_server::cleanup::run(&server.db.pool, server.now())
        .await
        .unwrap();
    for table in ["rotations", "staged_records", "staged_alerts"] {
        let rows = contents(&server, &account).await;
        assert!(!rows.iter().any(|row| row.starts_with(table)));
    }
}

#[tokio::test]
async fn only_the_device_that_opened_a_rotation_can_use_it() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    let mac = &account.mac;
    let start = StartRotationRequest { generation: 1 };
    let first: StartRotationResponse = mac.post("/v1/rotations", &start).await.ok();
    phone
        .delete(&format!("/v1/rotations/{}", first.rotation_id))
        .await
        .error(ErrorCode::NotFound);
    phone
        .post("/v1/rotations", &start)
        .await
        .error(ErrorCode::RotationInProgress);
    // It may start over, as after a crash. The first is gone.
    let second: StartRotationResponse = mac.post("/v1/rotations", &start).await.ok();
    assert_ne!(first.rotation_id, second.rotation_id);
    mac.delete(&format!("/v1/rotations/{}", first.rotation_id))
        .await
        .error(ErrorCode::NotFound);
    mac.post("/v1/rotations", &StartRotationRequest { generation: 2 })
        .await
        .error(ErrorCode::StaleGeneration);
    // Once its device is removed, the account isn't frozen anymore.
    account.remove(&phone, mac).await;
    let _: StartRotationResponse = phone.post("/v1/rotations", &start).await.ok();
}

#[tokio::test]
async fn a_commit_that_does_not_add_up_changes_nothing() {
    let server = Server::start().await;
    let (mut account, lost) = server.account_with_phone().await;
    let mac = account.mac.clone();
    account.write(&rule("a", "x"), 0).await;
    account.publish_one("event", NOW + 500, NOW + 900).await;
    account.remove(&mac, &lost).await;
    let other = server.account().await;
    let pin = account.roster.head();
    let rotating = account
        .prepare_rotation(&server, &mac, &[&lost], &pin)
        .await;
    let before = contents(&server, &account).await;
    let commit = || rotating.commit.clone();
    let extra = DeviceKey {
        device_id: lost.id(),
        sealed_key: Bytes([0; 205]),
    };
    let staged = {
        let content = rule("a", "x");
        let id = rotating
            .rotation
            .new_key()
            .id_key()
            .record_id(content.kind, &content.key);
        RecordId(*id.as_bytes())
    };
    let wrong = [
        (
            CommitRotationRequest {
                keys: [commit().keys, vec![extra]].concat(),
                ..commit()
            },
            ErrorCode::DeviceSetMismatch,
        ),
        (
            CommitRotationRequest {
                keys: vec![],
                ..commit()
            },
            ErrorCode::InvalidRequest,
        ),
        (
            CommitRotationRequest {
                record_count: 2,
                ..commit()
            },
            ErrorCode::InvalidRequest,
        ),
        (
            CommitRotationRequest {
                alert_count: 0,
                ..commit()
            },
            ErrorCode::InvalidRequest,
        ),
        (
            CommitRotationRequest {
                roster: EncryptedRecord {
                    version: 9,
                    ..commit().roster
                },
                ..commit()
            },
            ErrorCode::StaleVersion,
        ),
        (
            CommitRotationRequest {
                roster: EncryptedRecord {
                    id: staged,
                    ..commit().roster
                },
                ..commit()
            },
            ErrorCode::InvalidRequest,
        ),
        // These are found out last, after everything has been replaced in the transaction.
        (
            CommitRotationRequest {
                recovery_login_key: Bytes(*other.recovery.recipient().login_key()),
                ..commit()
            },
            ErrorCode::AlreadyExists,
        ),
        (
            CommitRotationRequest {
                recovery_login_key: Bytes([0; 32]),
                ..commit()
            },
            ErrorCode::InvalidRequest,
        ),
    ];
    for (commit, code) in wrong {
        mac.post(&rotating.path("/commit"), &commit)
            .await
            .error(code);
        assert_eq!(contents(&server, &account).await, before);
    }
    account.commit_rotation(&mac, rotating).await;
}

#[tokio::test]
async fn a_device_added_by_recovery_meanwhile_stops_the_commit() {
    let server = Server::start().await;
    let (account, lost) = server.account_with_phone().await;
    let mac = &account.mac;
    account.remove(mac, &lost).await;
    let pin = account.roster.head();
    let rotating = account.prepare_rotation(&server, mac, &[&lost], &pin).await;
    let newcomer = server.device(Platform::Macos);
    let _: RecoveryLoginResponse = newcomer
        .send_raw(recovery_login(&newcomer, &account.recovery))
        .await
        .ok();
    mac.post(&rotating.path("/commit"), &rotating.commit)
        .await
        .error(ErrorCode::DeviceSetMismatch);
    account.remove(mac, &newcomer).await;
    let _: CommitRotationResponse = mac
        .post(&rotating.path("/commit"), &rotating.commit)
        .await
        .ok();
}

#[tokio::test]
async fn a_commit_swaps_the_recovery_key_and_the_old_one_is_refused() {
    let server = Server::start().await;
    let (mut account, thief) = server.account_with_phone().await;
    let mac = account.mac.clone();
    let reviewed = account.roster.head();
    let first = RecoveryKey::from_text(&account.recovery.to_text()).unwrap();
    // The device that is about to be removed set a recovery key that only its holder knows.
    account.replace_recovery(&server, &thief).await.done();
    let thiefs = RecoveryKey::from_text(&account.recovery.to_text()).unwrap();
    account.remove(&mac, &thief).await;
    let rotating = account
        .prepare_rotation(&server, &mac, &[&thief], &reviewed)
        .await;
    assert!(rotating.new_recovery.is_some());

    // Until the commit, nothing is swapped.
    let try_login = async |key: &RecoveryKey| {
        let device = server.device(Platform::Macos);
        (device.send_raw(recovery_login(&device, key)).await, device)
    };
    let (reply, device) = try_login(&thiefs).await;
    let _: RecoveryLoginResponse = reply.ok();
    account.remove(&mac, &device).await;

    account.commit_rotation(&mac, rotating).await;
    for old in [&first, &thiefs] {
        let (reply, device) = try_login(old).await;
        reply.error(ErrorCode::BadSignature);
        device
            .get("/v1/account")
            .await
            .error(ErrorCode::BadSignature);
    }
    let (reply, _) = try_login(&account.recovery).await;
    let response: RecoveryLoginResponse = reply.ok();
    assert_eq!(response.generation, 2);
    // Both halves were swapped: the copy opens with the same key that signed in.
    let wrapped = daze_crypto::WrappedAccountKey::from_bytes(&response.wrapped_key.0).unwrap();
    let recovered = account
        .recovery
        .unwrap(account.key.account_id(), &wrapped)
        .unwrap();
    assert_eq!(
        *recovered.roster_id().as_bytes(),
        response.roster.id.0,
        "it is the new key"
    );
}

/// A device that logged in with the recovery key and never signed itself into the roster.
#[tokio::test]
async fn a_device_outside_the_roster_is_shut_out_by_replacing_only_the_keys() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    let mac = account.mac.clone();
    let known = RecoveryKey::from_text(&account.recovery.to_text()).unwrap();
    let intruder = server.device(Platform::Macos);
    let _: RecoveryLoginResponse = intruder
        .send_raw(recovery_login(&intruder, &known))
        .await
        .ok();
    account.remove(&mac, &intruder).await;

    let pin = account.roster.head();
    let rotating = account.prepare_rotation(&server, &mac, &[], &pin).await;
    let _: CommitRotationResponse = mac
        .post(&rotating.path("/commit"), &rotating.commit)
        .await
        .ok();
    assert!(adopt(&account, &phone).await == *rotating.rotation.new_key());
    // It can't come back for the new key the way it came for the old one.
    let again = server.device(Platform::Macos);
    again
        .send_raw(recovery_login(&again, &known))
        .await
        .error(ErrorCode::BadSignature);
}

#[tokio::test]
async fn several_devices_can_be_removed_before_one_rotation() {
    let server = Server::start().await;
    let (mut account, one) = server.account_with_phone().await;
    let two = account.add_phone(&server).await;
    let reviewed = account.roster.head();
    let three = account.add_mac(&server, &two).await;
    let kept = account.add_phone(&server).await;
    let mac = account.mac.clone();
    // The third was brought in by the second, so the plan removes it as well.
    for device in [&one, &two, &three] {
        account.remove(&mac, device).await;
        device
            .get("/v1/account")
            .await
            .error(ErrorCode::DeviceRemoved);
    }
    let rotating = account
        .prepare_rotation(&server, &mac, &[&one, &two], &reviewed)
        .await;
    assert_eq!(rotating.commit.keys.len(), 2);
    let new_key = rotating.rotation.new_key().clone();
    let _: CommitRotationResponse = mac
        .post(&rotating.path("/commit"), &rotating.commit)
        .await
        .ok();
    assert!(adopt(&account, &kept).await == new_key);
    let list: DevicesResponse = kept.get("/v1/devices").await.ok();
    assert_eq!(list.devices.len(), 2);
    let seen: AccountResponse = kept.get("/v1/account").await.ok();
    assert!(!seen.rotation_needed);
    for device in [&one, &two, &three] {
        device
            .get("/v1/devices/me/key")
            .await
            .error(ErrorCode::DeviceRemoved);
    }
}

#[tokio::test]
async fn an_alert_due_around_a_commit_is_sent_once() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let mac = account.mac.clone();
    let lost = account.add_phone(&server).await;
    account.publish_one("already sent", NOW, NOW + 900).await;
    account.publish_one("due", NOW + 10, NOW + 900).await;
    account.publish_one("later", NOW + 100, NOW + 900).await;
    assert_eq!(server.send_due().await.len(), 1);
    account.remove(&mac, &lost).await;
    let pin = account.roster.head();
    let rotating = account
        .prepare_rotation(&server, &mac, &[&lost], &pin)
        .await;

    // Due when the commit comes, but not sent yet.
    server.clock.advance(10);
    let old_key = account.key.clone();
    account.commit_rotation(&mac, rotating).await;
    let new_key = std::mem::replace(&mut account.key, old_key);
    let alerts = |pushes: Vec<daze_server::push::OutgoingPush>| -> Vec<AlertPush> {
        let is_alert = |push: &&daze_server::push::OutgoingPush| push.priority == 10;
        pushes.iter().filter(is_alert).map(alert_of).collect()
    };
    let sent = alerts(server.send_due().await);
    assert_eq!(sent.len(), 1);
    assert_eq!(account.open_push(&sent[0]), "due", "with the old key");

    // A device that publishes them again doesn't change that.
    account.key = new_key;
    account.mac = phone.clone();
    server.clock.advance(100);
    let sent = alerts(server.send_due().await);
    assert_eq!(sent.len(), 1);
    assert_eq!(account.open_push(&sent[0]), "later", "with the new key");
}

#[tokio::test]
async fn an_alert_that_is_being_retried_survives_the_commit() {
    let server = Server::start().await;
    let (mut account, _) = server.account_with_phone().await;
    let mac = account.mac.clone();
    let lost = account.add_phone(&server).await;
    account.remove(&mac, &lost).await;
    account.publish_one("event", NOW, NOW + 900).await;
    server
        .pusher
        .answer_next(Err(daze_server::push::PushError::Temporary {
            reason: daze_server::push::Reason::new("Busy"),
            retry_after: None,
        }));
    let first = server.send_due().await;
    let pin = account.roster.head();
    let rotating = account
        .prepare_rotation(&server, &mac, &[&lost], &pin)
        .await;
    account.commit_rotation(&mac, rotating).await;
    server.clock.advance(10);
    let second: Vec<_> = server
        .send_due()
        .await
        .into_iter()
        .filter(|push| push.priority == 10)
        .collect();
    assert_eq!(second, first);
}

/// Readers see the account before the commit or after it, and never a mixture.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_commit_happens_all_at_once() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let mac = account.mac.clone();
    let lost = account.add_phone(&server).await;
    for n in 0..30 {
        account.write(&rule(&format!("rule {n}"), "x"), 0).await;
    }
    account.remove(&mac, &lost).await;
    let pin = account.roster.head();
    let rotating = account
        .prepare_rotation(&server, &mac, &[&lost], &pin)
        .await;
    let keys = [account.key.clone(), rotating.rotation.new_key().clone()];
    let reader = tokio::spawn(async move {
        let mut seen = [0, 0];
        while seen[1] < 3 {
            for generation in [1, 2] {
                let path = format!("/v1/changes?since=0&generation={generation}");
                let reply = phone.get(&path).await;
                if reply.status.is_success() {
                    let changes: ChangesResponse = reply.ok();
                    assert_eq!(changes.records.len(), 31);
                    for record in &changes.records {
                        open_record(&keys[generation - 1], record);
                    }
                    seen[generation - 1] += 1;
                } else {
                    reply.error(ErrorCode::StaleGeneration);
                }
            }
        }
        seen
    });
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    account.commit_rotation(&mac, rotating).await;
    let seen = reader.await.unwrap();
    assert!(seen[0] > 0);
}
