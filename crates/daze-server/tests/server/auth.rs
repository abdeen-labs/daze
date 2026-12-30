use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use daze_proto::*;
use futures_util::stream;
use tokio::sync::oneshot;

use crate::common::*;

#[tokio::test]
async fn a_signature_covers_every_part_of_the_request() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    // Signs one request and sends another.
    let changes: [fn(&mut Draft); 7] = [
        |it| it.host = "alerts.example.com".into(),
        |it| it.method = "DELETE".into(),
        |it| it.path = "/v1/devices".into(),
        |it| it.path = "/v1/account?a=b".into(),
        |it| it.timestamp += 1,
        |it| it.nonce[0] ^= 1,
        |it| it.body = b"{}".to_vec(),
    ];
    for change in changes {
        let draft = mac.draft("GET", "/v1/account", Vec::new());
        let mut signed = mac.draft("GET", "/v1/account", Vec::new());
        signed.nonce = draft.nonce;
        change(&mut signed);
        let signature = signed.to_sign(&mac.keys).sign(&mac.keys);
        mac.send_raw(draft.with_signature(&mac.keys, signature))
            .await
            .error(ErrorCode::BadSignature);
    }
}

#[tokio::test]
async fn the_host_header_has_no_say_in_what_was_signed() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    // Signed for another server and passed on by it, with the header to match.
    let mut draft = mac.draft("GET", "/v1/account", Vec::new());
    draft.host = "evil.example".into();
    let mut request = draft.sign(&mac.keys);
    request
        .headers_mut()
        .insert("host", "evil.example".parse().unwrap());
    mac.send_raw(request).await.error(ErrorCode::BadSignature);

    // Signed for this one, whatever a proxy made of the header.
    let mut request = mac.draft("GET", "/v1/account", Vec::new()).sign(&mac.keys);
    request
        .headers_mut()
        .insert("host", "10.0.0.1:8080".parse().unwrap());
    let _: AccountResponse = mac.send_raw(request).await.ok();
}

#[tokio::test]
async fn a_strangers_and_a_wrong_signature_look_the_same() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    let stranger = server.device(Platform::Macos);
    let unknown = stranger
        .get("/v1/account")
        .await
        .error(ErrorCode::BadSignature);
    // The device's ID, but not its key.
    let draft = mac.draft("GET", "/v1/account", Vec::new());
    let signature = draft.to_sign(&mac.keys).sign(&stranger.keys);
    let wrong = mac
        .send_raw(draft.with_signature(&mac.keys, signature))
        .await
        .error(ErrorCode::BadSignature);
    assert_eq!(unknown, wrong);
}

#[tokio::test]
async fn missing_or_malformed_signature_headers_are_a_bad_signature() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    let names = [
        headers::DEVICE,
        headers::TIMESTAMP,
        headers::NONCE,
        headers::SIGNATURE,
    ];
    for name in names {
        for value in [None, Some(""), Some("?"), Some("+5")] {
            let mut request = mac.draft("GET", "/v1/account", Vec::new()).sign(&mac.keys);
            request.headers_mut().remove(name);
            if let Some(value) = value {
                request.headers_mut().insert(name, value.parse().unwrap());
            }
            mac.send_raw(request).await.error(ErrorCode::BadSignature);
        }
        // Twice: which one counts?
        let mut request = mac.draft("GET", "/v1/account", Vec::new()).sign(&mac.keys);
        let value = request.headers()[name].clone();
        request.headers_mut().append(name, value);
        mac.send_raw(request).await.error(ErrorCode::BadSignature);
    }
}

#[tokio::test]
async fn a_clock_may_be_off_by_two_minutes_and_no_more() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    for (offset, allowed) in [(-120, true), (120, true), (-121, false), (121, false)] {
        let mut draft = mac.draft("GET", "/v1/account", Vec::new());
        draft.timestamp += offset;
        let reply = mac.send_raw(draft.sign(&mac.keys)).await;
        if allowed {
            let _: AccountResponse = reply.ok();
        } else {
            let error = reply.error(ErrorCode::ClockSkew);
            assert_eq!(error.server_time, Some(NOW));
        }
    }
}

#[tokio::test]
async fn a_replayed_request_is_refused_for_as_long_as_its_timestamp_would_pass() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    let mut draft = mac.draft("GET", "/v1/account", Vec::new());
    draft.timestamp += 120;
    let _: AccountResponse = mac.send_raw(draft.sign(&mac.keys)).await.ok();
    mac.send_raw(draft.sign(&mac.keys))
        .await
        .error(ErrorCode::Replayed);
    server.clock.advance(240);
    daze_server::cleanup::run(&server.db.pool, server.now())
        .await
        .unwrap();
    mac.send_raw(draft.sign(&mac.keys))
        .await
        .error(ErrorCode::Replayed);
    server.clock.advance(1);
    mac.send_raw(draft.sign(&mac.keys))
        .await
        .error(ErrorCode::ClockSkew);
}

#[tokio::test]
async fn one_request_sent_many_times_at_once_is_handled_once() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    let draft = mac.draft("GET", "/v1/account", Vec::new());
    let replies = (0..10).map(|_| mac.send_raw(draft.sign(&mac.keys)));
    let replies = futures_util::future::join_all(replies).await;
    let handled = replies.iter().filter(|it| it.status.is_success()).count();
    assert_eq!(handled, 1);
    for reply in replies.into_iter().filter(|it| !it.status.is_success()) {
        reply.error(ErrorCode::Replayed);
    }
}

#[tokio::test]
async fn two_devices_may_use_the_same_nonce() {
    let server = Server::start().await;
    let (one, two) = (server.account().await.mac, server.account().await.mac);
    let draft = one.draft("GET", "/v1/account", Vec::new());
    let _: AccountResponse = one.send_raw(draft.sign(&one.keys)).await.ok();
    let _: AccountResponse = two.send_raw(draft.sign(&two.keys)).await.ok();
}

#[tokio::test]
async fn a_body_that_is_too_large_or_not_json_is_refused() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    let large = vec![b' '; MAX_BODY_BYTES + 1];
    mac.send("POST", "/v1/records", large)
        .await
        .error(ErrorCode::TooLarge);
    for body in ["", "{", "[]", r#"{"generation":1}"#, "\u{1}"] {
        mac.send("POST", "/v1/records", body.into())
            .await
            .error(ErrorCode::InvalidRequest);
    }
    // A stranger's body isn't even read that far.
    let stranger = server.device(Platform::Macos);
    let large = vec![b' '; MAX_BODY_BYTES + 1];
    stranger
        .send("POST", "/v1/records", large)
        .await
        .error(ErrorCode::BadSignature);
}

#[tokio::test]
async fn an_unknown_path_or_method_is_an_error_like_any_other() {
    let server = Server::start().await;
    let mac = server.account().await.mac;
    for (method, path) in [
        ("GET", "/"),
        ("GET", "/v1/nothing"),
        ("PATCH", "/v1/account"),
        ("GET", "/v1/google/notifications"),
    ] {
        mac.send(method, path, Vec::new())
            .await
            .error(ErrorCode::NotFound);
    }
    mac.get("/v1/records/not-an-id")
        .await
        .error(ErrorCode::InvalidRequest);
}

/// One request to every endpoint for members, about things of `account`.
async fn every_member_request(
    account: &Account,
    phone: &Client,
    ids: &Ids,
) -> Vec<(&'static str, String, Vec<u8>)> {
    fn json(value: &impl serde::Serialize) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }
    let alert = account.alert("a", "b", 1, NOW + 100, NOW + 200);
    let rotation = Rotation::of(account);
    vec![
        ("GET", "/v1/account".into(), vec![]),
        ("GET", "/v1/devices".into(), vec![]),
        ("GET", "/v1/devices/me/key".into(), vec![]),
        ("GET", format!("/v1/records/{}", ids.record), vec![]),
        ("GET", "/v1/changes?since=0&generation=1".into(), vec![]),
        ("GET", "/v1/alert-sets".into(), vec![]),
        (
            "GET",
            format!("/v1/alert-sets/{}?since=0&generation=1", ids.calendar),
            vec![],
        ),
        ("GET", "/v1/channels".into(), vec![]),
        ("GET", format!("/v1/pairing/{}", ids.session), vec![]),
        (
            "PUT",
            "/v1/devices/me/push-token".into(),
            json(&PushRegistration {
                token: Sensitive("ab".repeat(32)),
                environment: PushEnvironment::Production,
            }),
        ),
        ("DELETE", "/v1/devices/me/push-token".into(), vec![]),
        (
            "POST",
            "/v1/records".into(),
            json(&account.put_records(vec![seal_record(&account.key, &rule("a", "x"), 1)])),
        ),
        (
            "POST",
            format!("/v1/alert-sets/{}", ids.calendar),
            json(&PublishAlertsRequest {
                generation: 1,
                base_revision: 1,
                change: AlertSetChange::Replace {
                    alerts: vec![alert],
                },
            }),
        ),
        (
            "POST",
            "/v1/dismissals".into(),
            json(&DismissRequest {
                dismissals: vec![Dismissal {
                    alert_id: ids.alert,
                    send_at: NOW + 1000,
                }],
            }),
        ),
        (
            "PUT",
            format!("/v1/channels/{}", ids.channel),
            json(&PutChannelRequest {
                calendar_id: CalendarId([1; 16]),
                token: Sensitive("x".repeat(32)),
                expires_at: NOW + 5000,
            }),
        ),
        ("DELETE", format!("/v1/channels/{}", ids.channel), vec![]),
        (
            "PUT",
            "/v1/recovery".into(),
            json(&ReplaceRecoveryRequest {
                recovery: recovery_setup(&account.key, &account.roster),
                roster: seal_roster(&account.key, &account.roster, account.roster_version),
            }),
        ),
        (
            "POST",
            "/v1/pairing".into(),
            json(&OpenPairingRequest {
                session_id: PairingSessionId([3; 16]),
                flow: PairingFlow::AddIphone,
                device: None,
            }),
        ),
        ("DELETE", format!("/v1/pairing/{}", ids.session), vec![]),
        (
            "POST",
            "/v1/rotations".into(),
            json(&StartRotationRequest { generation: 1 }),
        ),
        (
            "POST",
            format!("/v1/rotations/{}/records", ids.rotation),
            json(&rotation.records),
        ),
        (
            "POST",
            format!("/v1/rotations/{}/alerts", ids.rotation),
            json(&rotation.alerts),
        ),
        (
            "POST",
            format!("/v1/rotations/{}/commit", ids.rotation),
            json(&rotation.commit),
        ),
        ("DELETE", format!("/v1/rotations/{}", ids.rotation), vec![]),
        ("DELETE", format!("/v1/devices/{}", phone.id()), vec![]),
        ("DELETE", "/v1/account".into(), vec![]),
    ]
}

/// Bodies that are well-formed, for a rotation that isn't meant to happen.
struct Rotation {
    records: StageRecordsRequest,
    alerts: StageAlertsRequest,
    commit: CommitRotationRequest,
}

impl Rotation {
    fn of(account: &Account) -> Self {
        let record = EncryptedRecord {
            id: RecordId([5; 16]),
            version: 2,
            sealed: Blob(vec![0; 100]),
        };
        let alert = EncryptedAlert {
            id: AlertId([5; 16]),
            version: 1,
            send_at: NOW + 1,
            expires_at: NOW + 2,
            sealed: Blob(vec![0; SEALED_ALERT_LENS[0]]),
        };
        Self {
            records: StageRecordsRequest {
                records: vec![record.clone()],
            },
            alerts: StageAlertsRequest {
                sets: vec![StagedAlertSet {
                    calendar_id: CalendarId([5; 16]),
                    revision: 1,
                    alerts: vec![alert],
                }],
            },
            commit: CommitRotationRequest {
                keys: vec![DeviceKey {
                    device_id: account.mac.id(),
                    sealed_key: Bytes([0; 205]),
                }],
                roster: record,
                recovery_login_key: Bytes(*account.recovery.recipient().login_key()),
                wrapped_key: Bytes([0; 125]),
                record_count: 0,
                alert_count: 0,
            },
        }
    }
}

struct Ids {
    record: RecordId,
    calendar: CalendarId,
    alert: AlertId,
    channel: ChannelId,
    session: PairingSessionId,
    rotation: RotationId,
}

/// Gives the account one of everything.
async fn fill(account: &Account, by: &Client, rotate: bool) -> Ids {
    account.write(&rule("a", "b"), 0).await;
    let alert = account.publish_one("x", NOW + 1000, NOW + 2000).await;
    let calendar = account.calendar("calendar of x");
    let channel = ChannelId(by.id().0);
    by.put(
        &format!("/v1/channels/{channel}"),
        &PutChannelRequest {
            calendar_id: calendar,
            token: Sensitive("t".repeat(32)),
            expires_at: NOW + 5000,
        },
    )
    .await
    .done();
    let session = PairingSessionId(by.id().0);
    let _: OpenPairingResponse = by
        .post(
            "/v1/pairing",
            &OpenPairingRequest {
                session_id: session,
                flow: PairingFlow::AddIphone,
                device: None,
            },
        )
        .await
        .ok();
    let rotation = if rotate {
        let started: StartRotationResponse = by
            .post("/v1/rotations", &StartRotationRequest { generation: 1 })
            .await
            .ok();
        started.rotation_id
    } else {
        RotationId([8; 16])
    };
    let id = account
        .key
        .id_key()
        .record_id(daze_crypto::RecordKind::RULE, "a");
    Ids {
        record: RecordId(*id.as_bytes()),
        calendar,
        alert,
        channel,
        session,
        rotation,
    }
}

#[tokio::test]
async fn no_endpoint_shows_or_changes_anything_of_another_account() {
    let server = Server::start().await;
    let (one, phone) = server.account_with_phone().await;
    let ids = fill(&one, &one.mac, true).await;
    let before = contents(&server, &one).await;
    assert!(before.len() > 10);

    let (two, _) = server.account_with_phone().await;
    let mut absent = 0;
    for (method, path, body) in every_member_request(&one, &phone, &ids).await {
        let about = format!("{method} {path}");
        let reply = two.mac.send(method, &path, body).await;
        // Everything that names something of the first account is as if it didn't exist.
        let names_it = [
            ids.record.to_string(),
            ids.session.to_string(),
            ids.rotation.to_string(),
            phone.id().to_string(),
        ]
        .iter()
        .any(|id| path.contains(id.as_str()))
            && !path.contains("/channels/");
        if names_it {
            absent += 1;
            reply.error(ErrorCode::NotFound);
        } else {
            let body = String::from_utf8(reply.body).unwrap();
            for id in [
                one.id().to_string(),
                ids.record.to_string(),
                ids.alert.to_string(),
                phone.id().to_string(),
                one.mac.id().to_string(),
            ] {
                assert!(!body.contains(&id), "{about}: {body}");
            }
        }
        assert_eq!(contents(&server, &one).await, before, "{about}");
        if path == "/v1/account" && method == "DELETE" {
            break;
        }
    }
    assert_eq!(absent, 8);
}

#[tokio::test]
async fn another_accounts_channel_can_neither_be_taken_nor_deleted() {
    let server = Server::start().await;
    let (one, two) = (server.account().await, server.account().await);
    let ids = fill(&one, &one.mac, false).await;
    let path = format!("/v1/channels/{}", ids.channel);
    let request = PutChannelRequest {
        calendar_id: CalendarId([1; 16]),
        token: Sensitive("x".repeat(32)),
        expires_at: NOW + 5000,
    };
    two.mac
        .put(&path, &request)
        .await
        .error(ErrorCode::AlreadyExists);
    two.mac.delete(&path).await.error(ErrorCode::NotFound);
}

#[tokio::test]
async fn every_endpoint_refuses_a_removed_device_and_a_stranger() {
    let server = Server::start().await;
    let (account, phone) = server.account_with_phone().await;
    let ids = fill(&account, &phone, false).await;
    account.remove(&account.mac, &phone).await;
    let before = contents(&server, &account).await;
    let stranger = server.device(Platform::Macos);
    for (method, path, body) in every_member_request(&account, &phone, &ids).await {
        phone
            .send(method, &path, body.clone())
            .await
            .error(ErrorCode::DeviceRemoved);
        let error = stranger.send(method, &path, body).await;
        // There is no session for either party with that ID anymore.
        error.error(if path.starts_with("/v1/pairing/") {
            ErrorCode::NotFound
        } else {
            ErrorCode::BadSignature
        });
    }
    assert_eq!(contents(&server, &account).await, before);
}

/// Removes a device as the endpoint would, without a request.
async fn remove_quietly(server: &Server, device: &Client) {
    sqlx::query(
        "WITH gone AS (DELETE FROM devices WHERE device_id = $1 RETURNING *)
         INSERT INTO removed_devices
             (account_id, device_id, signing_key, sealing_key, removed_at, recovery_login_key)
         SELECT account_id, device_id, signing_key, sealing_key, 0, recovery_login_key
         FROM gone JOIN accounts USING (account_id)",
    )
    .bind(device.id().0)
    .execute(&server.db.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_device_removed_while_its_body_is_arriving_is_refused() {
    let server = Server::start().await;
    for of in 0.. {
        let (account, phone) = server.account_with_phone().await;
        let ids = fill(&account, &phone, false).await;
        let mut requests = every_member_request(&account, &phone, &ids).await;
        if of == requests.len() {
            break;
        }
        let (method, path, body) = requests.swap_remove(of);
        let (started, has_started) = oneshot::channel();
        let (finish, may_finish) = oneshot::channel::<()>();
        let slow = stream::once({
            let body = body.clone();
            async move {
                started.send(()).unwrap();
                may_finish.await.unwrap();
                Ok::<_, std::io::Error>(body)
            }
        });
        let (parts, _) = phone
            .draft(method, &path, body)
            .sign(&phone.keys)
            .into_parts();
        let request = Request::from_parts(parts, Body::from_stream(slow));
        let sending = tokio::spawn({
            let phone = phone.clone();
            async move { phone.send_raw(request).await }
        });
        // The server found the device and is now reading.
        has_started.await.unwrap();
        account.remove(&account.mac, &phone).await;
        let before = contents(&server, &account).await;
        finish.send(()).unwrap();
        sending.await.unwrap().error(ErrorCode::DeviceRemoved);
        assert_eq!(contents(&server, &account).await, before, "{method} {path}");
    }
}

/// The narrower gap: the signature has been checked, and nothing been read or written yet.
#[tokio::test]
async fn a_device_removed_after_its_signature_was_checked_is_refused() {
    let server = Server::start().await;
    for of in 0.. {
        let (account, phone) = server.account_with_phone().await;
        let ids = fill(&account, &phone, false).await;
        let mut requests = every_member_request(&account, &phone, &ids).await;
        if of == requests.len() {
            break;
        }
        let (method, path, body) = requests.swap_remove(of);
        // Holds the request up where it stores its nonce, which is after the last lookup that
        // comes before the handler.
        let mut barrier = server.db.pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE request_nonces IN SHARE MODE")
            .execute(&mut *barrier)
            .await
            .unwrap();
        let sending = tokio::spawn({
            let phone = phone.clone();
            let path = path.clone();
            async move { phone.send(method, &path, body).await }
        });
        while server
            .count(
                "SELECT count(*) FROM pg_locks JOIN pg_database d ON d.oid = database
                 WHERE NOT granted AND datname = current_database()",
            )
            .await
            == 0
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        remove_quietly(&server, &phone).await;
        let before = contents(&server, &account).await;
        barrier.commit().await.unwrap();
        let reply = sending.await.unwrap();
        assert!(!reply.status.is_success(), "{method} {path}");
        reply.error(ErrorCode::DeviceRemoved);
        assert_eq!(contents(&server, &account).await, before, "{method} {path}");
    }
}
