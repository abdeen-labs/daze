use daze_crypto::os_random;
use daze_proto::*;

use crate::common::*;

#[tokio::test]
async fn an_account_starts_with_its_first_device_and_roster() {
    let server = Server::start().await;
    let account = server.account().await;
    let seen: AccountResponse = account.mac.get("/v1/account").await.ok();
    assert_eq!(
        seen,
        AccountResponse {
            account_id: account.id(),
            generation: 1,
            rotation_needed: false,
        }
    );
    let devices: DevicesResponse = account.mac.get("/v1/devices").await.ok();
    assert_eq!(
        devices.devices,
        [Device {
            id: account.mac.id(),
            platform: Platform::Macos,
            added_at: NOW,
            has_push_token: false,
        }]
    );
    assert_eq!(devices.roster.version, 1);
    assert_eq!(
        open_record(&account.key, &devices.roster),
        account.roster.to_record().unwrap()
    );
}

#[tokio::test]
async fn repeating_the_creation_after_a_lost_answer_succeeds() {
    let server = Server::start().await;
    let mac = server.device(Platform::Macos);
    let new = NewAccount::make(&mac, Some(server.invite().await));
    mac.post("/v1/accounts", &new.request).await.done();
    mac.post("/v1/accounts", &new.request).await.done();
    assert_eq!(server.count("SELECT count(*) FROM accounts").await, 1);
}

#[tokio::test]
async fn an_account_id_or_a_device_is_registered_only_once() {
    let server = Server::start().await;
    let account = server.account().await;

    // The same account ID with other keys.
    let other = server.device(Platform::Macos);
    let mut new = NewAccount::make(&other, Some(server.invite().await));
    new.request.account_id = account.id();
    other
        .post("/v1/accounts", &new.request)
        .await
        .error(ErrorCode::AlreadyExists);

    // The same device in a second account.
    let new = NewAccount::make(&account.mac, Some(server.invite().await));
    account
        .mac
        .post("/v1/accounts", &new.request)
        .await
        .error(ErrorCode::AlreadyExists);

    // The same recovery login key, which a login could then not tell apart.
    let mut new = NewAccount::make(&other, Some(server.invite().await));
    new.request.recovery.login_key = Bytes(*account.recovery.recipient().login_key());
    other
        .post("/v1/accounts", &new.request)
        .await
        .error(ErrorCode::AlreadyExists);
    assert_eq!(server.count("SELECT count(*) FROM accounts").await, 1);
}

#[tokio::test]
async fn a_removed_device_cannot_start_an_account() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.remove(&account.mac, &phone).await;
    let new = NewAccount::make(&phone, Some(server.invite().await));
    let reply = phone.post("/v1/accounts", &new.request).await;
    assert!(!reply.status.is_success());
    assert_eq!(server.count("SELECT count(*) FROM accounts").await, 1);
}

#[tokio::test]
async fn an_invite_works_once_however_it_is_typed() {
    let server = Server::start().await;
    let invite = server.invite().await;
    let mac = server.device(Platform::Macos);
    for wrong in [None, Some("wrong".into()), Some(format!("{invite}0"))] {
        let new = NewAccount::make(&mac, wrong);
        mac.post("/v1/accounts", &new.request)
            .await
            .error(ErrorCode::InvalidInvite);
    }
    let typed = invite.to_lowercase().replace('-', " ");
    let new = NewAccount::make(&mac, Some(typed));
    mac.post("/v1/accounts", &new.request).await.done();

    let other = server.device(Platform::Macos);
    let new = NewAccount::make(&other, Some(invite));
    other
        .post("/v1/accounts", &new.request)
        .await
        .error(ErrorCode::InvalidInvite);
}

#[tokio::test]
async fn one_invite_used_by_many_at_once_makes_one_account() {
    let server = Server::start().await;
    let invite = server.invite().await;
    let tries = (0..8).map(|_| {
        let mac = server.device(Platform::Macos);
        let new = NewAccount::make(&mac, Some(invite.clone()));
        async move { mac.post("/v1/accounts", &new.request).await }
    });
    let replies = futures_util::future::join_all(tries).await;
    let made = replies.iter().filter(|it| it.status.is_success()).count();
    assert_eq!(made, 1);
    for reply in replies.into_iter().filter(|it| !it.status.is_success()) {
        reply.error(ErrorCode::InvalidInvite);
    }
    assert_eq!(server.count("SELECT count(*) FROM accounts").await, 1);
}

#[tokio::test]
async fn no_invite_is_needed_once_that_is_turned_off() {
    let server = Server::start_with(|config| config.invites_required = false).await;
    let mac = server.device(Platform::Macos);
    let new = NewAccount::make(&mac, None);
    mac.post("/v1/accounts", &new.request).await.done();
}

#[tokio::test]
async fn an_impossible_account_is_refused() {
    let server = Server::start().await;
    let mac = server.device(Platform::Macos);
    let invite = server.invite().await;
    type Change = fn(&mut CreateAccountRequest);
    let changes: [(Change, ErrorCode); 5] = [
        (
            |it| it.device.platform = Platform::Unknown,
            ErrorCode::InvalidRequest,
        ),
        (|it| it.roster.base_version = 1, ErrorCode::InvalidRequest),
        (
            |it| it.roster.sealed = Blob(vec![0; 10]),
            ErrorCode::InvalidRequest,
        ),
        (
            |it| it.recovery.login_key = Bytes([0; 32]),
            ErrorCode::InvalidRequest,
        ),
        (|it| it.recovery.generation = 2, ErrorCode::StaleGeneration),
    ];
    for (change, code) in changes {
        let mut new = NewAccount::make(&mac, Some(invite.clone()));
        change(&mut new.request);
        mac.post("/v1/accounts", &new.request).await.error(code);
    }
    // None of it used up the invite.
    let new = NewAccount::make(&mac, Some(invite));
    mac.post("/v1/accounts", &new.request).await.done();
}

#[tokio::test]
async fn keys_that_are_not_the_signers_are_a_bad_signature() {
    let server = Server::start().await;
    let (mac, other) = (
        server.device(Platform::Macos),
        server.device(Platform::Macos),
    );
    let mut new = NewAccount::make(&mac, Some(server.invite().await));
    new.request.device = other.as_new();
    mac.post("/v1/accounts", &new.request)
        .await
        .error(ErrorCode::BadSignature);
}

#[tokio::test]
async fn a_push_token_belongs_to_the_device_that_registered_it_last() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let has_token = async |client: &Client, id: DeviceId| {
        let list: DevicesResponse = client.get("/v1/devices").await.ok();
        let device = list.devices.iter().find(|device| device.id == id).unwrap();
        device.has_push_token
    };
    assert!(has_token(&account.mac, phone.id()).await);

    // The app was reinstalled and paired again as a new device with the old token.
    let again = account.add_phone(&server).await;
    again.register_push(&token(&phone)).await;
    assert!(!has_token(&account.mac, phone.id()).await);
    assert!(has_token(&account.mac, again.id()).await);

    again.delete("/v1/devices/me/push-token").await.done();
    again.delete("/v1/devices/me/push-token").await.done();
    assert!(!has_token(&account.mac, again.id()).await);

    let bad = PushRegistration {
        token: Sensitive("not hexadecimal, though quite long enough".into()),
        environment: PushEnvironment::Production,
    };
    again
        .put("/v1/devices/me/push-token", &bad)
        .await
        .error(ErrorCode::InvalidRequest);
}

#[tokio::test]
async fn a_removed_device_is_refused_at_once_and_a_rotation_is_asked_for() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.remove(&account.mac, &phone).await;
    phone
        .get("/v1/account")
        .await
        .error(ErrorCode::DeviceRemoved);
    let seen: AccountResponse = account.mac.get("/v1/account").await.ok();
    assert!(seen.rotation_needed);
    // Again, for a lost answer.
    account.remove(&account.mac, &phone).await;
    account
        .mac
        .delete(&format!(
            "/v1/devices/{}",
            server.device(Platform::Ios).id()
        ))
        .await
        .error(ErrorCode::NotFound);
}

#[tokio::test]
async fn a_device_can_remove_itself() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    account.remove(&phone, &phone).await;
    phone
        .get("/v1/account")
        .await
        .error(ErrorCode::DeviceRemoved);
    let list: DevicesResponse = account.mac.get("/v1/devices").await.ok();
    assert_eq!(list.devices.len(), 1);
}

#[tokio::test]
async fn a_new_device_joins_with_only_the_recovery_key() {
    let server = Server::start().await;
    let account = server.account().await;
    let mac = server.device(Platform::Macos);
    let response: RecoveryLoginResponse = mac
        .send_raw(recovery_login(&mac, &account.recovery))
        .await
        .ok();
    assert_eq!(response.account_id, account.id());
    let wrapped = daze_crypto::WrappedAccountKey::from_bytes(&response.wrapped_key.0).unwrap();
    let recovered = account
        .recovery
        .unwrap(account.key.account_id(), &wrapped)
        .unwrap();
    let roster = recovered
        .record_key()
        .open(
            recovered.roster_id(),
            response.roster.version,
            &response.roster.sealed.0,
        )
        .unwrap();
    let (key, roster) = recovered
        .finish(&roster, &account.recovery, &mac.keys, NOW)
        .unwrap();
    assert!(key == account.key);

    // It is a member now, and writes the roster it signed itself into.
    let request = account.put_records(vec![seal_roster(&key, &roster, response.roster.version)]);
    let written: PutRecordsResponse = mac.post("/v1/records", &request).await.ok();
    assert_eq!(written.results, [PutRecordResult::Stored { version: 2 }]);

    // Again, for a lost answer.
    let _: RecoveryLoginResponse = mac
        .send_raw(recovery_login(&mac, &account.recovery))
        .await
        .ok();
}

#[tokio::test]
async fn an_unknown_recovery_key_and_a_bad_login_signature_look_the_same() {
    let server = Server::start().await;
    let account = server.account().await;
    let mac = server.device(Platform::Macos);
    let unknown = daze_crypto::RecoveryKey::generate(&mut os_random());
    let first = mac
        .send_raw(recovery_login(&mac, &unknown))
        .await
        .error(ErrorCode::BadSignature);

    // The right login key, with a signature by another.
    let mut draft = mac.draft("POST", "/v1/recovery/login", Vec::new());
    let request = RecoveryLoginRequest {
        login_key: Bytes(*account.recovery.recipient().login_key()),
        login_signature: Bytes(unknown.sign_login(&draft.to_sign(&mac.keys))),
        device: mac.as_new(),
    };
    draft.body = serde_json::to_vec(&request).unwrap();
    let second = mac
        .send_raw(draft.sign(&mac.keys))
        .await
        .error(ErrorCode::BadSignature);
    assert_eq!(first, second);
    mac.get("/v1/account").await.error(ErrorCode::BadSignature);
}

#[tokio::test]
async fn a_replaced_recovery_key_stops_working_at_once() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let old = daze_crypto::RecoveryKey::from_text(&account.recovery.to_text()).unwrap();
    let mac = account.mac.clone();
    account.replace_recovery(&server, &mac).await.done();

    let newcomer = server.device(Platform::Macos);
    newcomer
        .send_raw(recovery_login(&newcomer, &old))
        .await
        .error(ErrorCode::BadSignature);
    let _: RecoveryLoginResponse = newcomer
        .send_raw(recovery_login(&newcomer, &account.recovery))
        .await
        .ok();
}

/// Only this tells another device that an intruder was there.
#[tokio::test]
async fn removed_devices_are_reported_beyond_a_rotation() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let second = account.add_phone(&server).await;
    let mac = account.mac.clone();
    let removed = async || {
        let list: DevicesResponse = mac.get("/v1/devices").await.ok();
        let mut ids: Vec<_> = list.removed.iter().map(|id| id.0).collect();
        ids.sort();
        ids
    };
    assert!(removed().await.is_empty());
    account.remove(&mac, &phone).await;
    account.remove(&second, &second).await;
    let mut both = [phone.id().0, second.id().0];
    both.sort();
    assert_eq!(removed().await, both);
    // A rotation that keeps the recovery key says nothing about who knows it.
    let reviewed = account.roster.head();
    let rotating = account
        .prepare_rotation(&server, &mac, &[&phone, &second], &reviewed)
        .await;
    let list: DevicesResponse = mac.get("/v1/devices").await.ok();
    assert!(list.rotation_needed);
    let _: daze_proto::CommitRotationResponse = mac
        .post(&rotating.path("/commit"), &rotating.commit)
        .await
        .ok();
    let list: DevicesResponse = mac.get("/v1/devices").await.ok();
    assert!(!list.rotation_needed);
    assert_eq!(removed().await, both);
}

#[tokio::test]
async fn a_replaced_recovery_key_settles_who_was_removed_before() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let mac = account.mac.clone();
    account.remove(&mac, &phone).await;
    account.replace_recovery(&server, &mac).await.done();
    let list: DevicesResponse = mac.get("/v1/devices").await.ok();
    assert_eq!(list.removed, []);
}

/// It isn't known under which recovery key they were removed, so they count until it is replaced.
#[tokio::test]
async fn devices_removed_before_that_was_recorded_are_reported_too() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let mac = account.mac.clone();
    account.remove(&mac, &phone).await;
    let pool = &server.db.pool;
    sqlx::raw_sql(
        "ALTER TABLE removed_devices DROP COLUMN recovery_login_key;
         DELETE FROM schema_migrations WHERE version = 4;",
    )
    .execute(pool)
    .await
    .unwrap();
    daze_server::db::migrate(pool).await.unwrap();
    let list: DevicesResponse = mac.get("/v1/devices").await.ok();
    assert_eq!(list.removed, [phone.id()]);
    account.replace_recovery(&server, &mac).await.done();
    let list: DevicesResponse = mac.get("/v1/devices").await.ok();
    assert_eq!(list.removed, []);
}

#[tokio::test]
async fn a_recovery_key_is_replaced_only_on_top_of_the_current_roster_and_key() {
    let server = Server::start().await;
    let mut account = server.account().await;
    let mac = account.mac.clone();
    account.replace_recovery(&server, &mac).await.done();
    account.roster_version = 1;
    let error = account
        .replace_recovery(&server, &mac)
        .await
        .error(ErrorCode::StaleVersion);
    assert_eq!(error.current, Some(2));

    account.roster_version = 2;
    let mut request = ReplaceRecoveryRequest {
        recovery: recovery_setup(&account.key, &account.roster),
        roster: seal_roster(&account.key, &account.roster, 2),
    };
    request.recovery.generation = 2;
    let error = mac
        .put("/v1/recovery", &request)
        .await
        .error(ErrorCode::StaleGeneration);
    assert_eq!(error.generation, Some(1));

    // A login key that another account has.
    let other = server.account().await;
    request.recovery.generation = 1;
    request.recovery.login_key = Bytes(*other.recovery.recipient().login_key());
    mac.put("/v1/recovery", &request)
        .await
        .error(ErrorCode::AlreadyExists);
}

/// Goes by the catalog, so that a table added later is covered too.
#[tokio::test]
async fn deleting_an_account_leaves_no_row_about_it() {
    let server = Server::start().await;
    let (mut account, phone) = server.account_with_phone().await;
    let mac = account.mac.clone();
    let second = account.add_phone(&server).await;
    account.remove(&mac, &second).await;

    // Something in every table: first what a rotation leaves, then what an open one has.
    account.write(&rule("a", "b"), 0).await;
    let due = account.publish_one("due", NOW - 10, NOW + 3600).await;
    server.sender().send_due().await.unwrap();
    server.pusher.take();
    server
        .pusher
        .answer_next(Err(daze_server::push::PushError::Temporary {
            reason: daze_server::push::Reason::new("Busy"),
            retry_after: Some(600),
        }));
    account.publish_one("busy", NOW - 10, NOW + 3600).await;
    server.send_due().await;
    let pin = account.roster.head();
    let rotating = account
        .prepare_rotation(&server, &mac, &[&second], &pin)
        .await;
    account.commit_rotation(&mac, rotating).await;
    let calendar = account.calendar("one");
    let alert = account.alert("one", "one", 1, NOW + 100, NOW + 200);
    let change = AlertSetChange::Replace {
        alerts: vec![alert.clone()],
    };
    let _: PublishAlertsResponse = mac.publish(calendar, 2, 0, change).await.ok();
    let change = AlertSetChange::Delta {
        upsert: vec![],
        remove: vec![alert.id],
    };
    let _: PublishAlertsResponse = mac.publish(calendar, 2, 1, change).await.ok();
    account.publish_one("kept", NOW + 100, NOW + 200).await;
    let channel = PutChannelRequest {
        calendar_id: calendar,
        token: Sensitive("t".repeat(32)),
        expires_at: NOW + 1000,
    };
    let channel_id = RotationId([7; 16]);
    mac.put(&format!("/v1/channels/{channel_id}"), &channel)
        .await
        .done();
    mac.dismiss(due, NOW - 10).await.done();
    // The second session is one that a device of the account opened as if it were new.
    for client in [&mac, &phone] {
        let request = OpenPairingRequest {
            session_id: PairingSessionId(client.id().0),
            flow: PairingFlow::AddIphone,
            device: None,
        };
        let _: OpenPairingResponse = client.post("/v1/pairing", &request).await.ok();
    }
    let request = OpenPairingRequest {
        session_id: PairingSessionId([9; 16]),
        flow: PairingFlow::AddMac,
        device: Some(mac.as_new()),
    };
    let _: OpenPairingResponse = mac.post("/v1/pairing", &request).await.ok();
    let pin = account.roster.head();
    account.remove(&mac, &phone).await;
    account
        .prepare_rotation(&server, &mac, &[&phone], &pin)
        .await;
    // What only a phone has, and it is gone.
    for statement in [
        "INSERT INTO deliveries (account_id, device_id, alert_id, send_at, apns_id, expires_at,
             next_attempt_at)
         SELECT account_id, device_id, device_id, 1, device_id, 1, 1 FROM devices",
        "INSERT INTO sync_pushes SELECT account_id, device_id, '{}', true, true, 1 FROM devices",
        "INSERT INTO dismiss_pushes (account_id, device_id, alert_ids, send_ats, retry_at)
         SELECT account_id, device_id, '{}', '{}', 1 FROM devices",
    ] {
        sqlx::query(statement)
            .execute(&server.db.pool)
            .await
            .unwrap();
    }

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = 'public' ORDER BY 1",
    )
    .fetch_all(&server.db.pool)
    .await
    .unwrap();
    assert!(tables.len() > 20);
    let rows = async |table: &str| -> i64 {
        let query = format!("SELECT count(*) FROM {table}");
        sqlx::query_scalar(sqlx::AssertSqlSafe(query))
            .fetch_one(&server.db.pool)
            .await
            .unwrap()
    };
    for table in &tables {
        assert!(rows(table).await > 0, "the test puts nothing into {table}");
    }

    mac.delete("/v1/account").await.done();
    for table in &tables {
        // Neither is about an account: see the migration.
        if !["schema_migrations", "request_nonces"].contains(&table.as_str()) {
            assert_eq!(rows(table).await, 0, "{table}");
        }
    }
    mac.get("/v1/account").await.error(ErrorCode::BadSignature);
}

#[tokio::test]
async fn deleting_one_account_leaves_the_others_alone() {
    let server = Server::start().await;
    let (one, _) = server.account_with_phone().await;
    let (two, phone) = server.account_with_phone().await;
    two.write(&rule("a", "b"), 0).await;
    one.mac.delete("/v1/account").await.done();
    assert_eq!(two.mac.changes(0, 1).await.records.len(), 2);
    let _: AccountResponse = phone.get("/v1/account").await.ok();
}
