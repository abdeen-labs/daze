//! The JSON forms, tolerance for later versions, limits, and agreement with `daze-crypto`.

use std::fmt::Debug;

use daze_crypto as crypto;
use daze_proto::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const NOW: i64 = 1_805_029_200;

/// Checks that a value survives JSON, also when a later version has added a field to it.
fn round_trips<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T) -> Value {
    let mut json = serde_json::to_value(&value).unwrap();
    assert_eq!(serde_json::from_value::<T>(json.clone()).unwrap(), value);
    let original = json.clone();
    if let Value::Object(fields) = &mut json {
        fields.insert("added_later".into(), json!({"x": [1]}));
        assert_eq!(serde_json::from_value::<T>(json).unwrap(), value);
    }
    original
}

fn keys(fill: u8) -> DeviceKeys {
    DeviceKeys {
        signing: Bytes([fill; 32]),
        sealing: Bytes([fill + 1; 32]),
    }
}

fn device(platform: Platform) -> NewDevice {
    NewDevice {
        keys: keys(1),
        platform,
    }
}

fn put(id: u8, base_version: u64) -> PutRecord {
    PutRecord {
        id: RecordId([id; 16]),
        base_version,
        sealed: Blob(vec![7; 100]),
    }
}

fn record(id: u8) -> EncryptedRecord {
    EncryptedRecord {
        id: RecordId([id; 16]),
        version: 3,
        sealed: Blob(vec![7; 100]),
    }
}

fn upload(id: u8) -> AlertUpload {
    AlertUpload {
        id: AlertId([id; 16]),
        send_at: NOW,
        expires_at: NOW + 1800,
        sealed: Blob(vec![7; SEALED_ALERT_LENS[0]]),
    }
}

fn stored_alert(id: u8) -> EncryptedAlert {
    EncryptedAlert {
        id: AlertId([id; 16]),
        version: 2,
        send_at: NOW,
        expires_at: NOW + 1800,
        sealed: Blob(vec![7; SEALED_ALERT_LENS[2]]),
    }
}

fn recovery() -> RecoverySetup {
    RecoverySetup {
        login_key: Bytes([4; 32]),
        wrapped_key: Bytes([5; 125]),
        generation: 1,
    }
}

fn create_account() -> CreateAccountRequest {
    CreateAccountRequest {
        account_id: AccountId([1; 16]),
        invite_code: Some(Sensitive("WELCOME".into())),
        device: device(Platform::Macos),
        recovery: recovery(),
        roster: put(1, 0),
    }
}

fn publish(change: AlertSetChange) -> PublishAlertsRequest {
    PublishAlertsRequest {
        generation: 1,
        base_revision: 4,
        change,
    }
}

fn dismissal(id: u8) -> Dismissal {
    Dismissal {
        alert_id: AlertId([id; 16]),
        send_at: NOW,
    }
}

fn alert_push(sealed_len: usize) -> AlertPush {
    AlertPush {
        account_id: AccountId([0xff; 16]),
        calendar_id: CalendarId([0xff; 16]),
        alert_id: AlertId([0xff; 16]),
        version: u64::MAX,
        send_at: i64::MIN,
        sealed: Blob(vec![0xff; sealed_len]),
    }
}

#[test]
fn account_and_device_types_round_trip() {
    round_trips(create_account());
    round_trips(AccountResponse {
        account_id: AccountId([1; 16]),
        generation: 2,
        rotation_needed: true,
    });
    round_trips(DevicesResponse {
        devices: vec![Device {
            id: DeviceId([1; 16]),
            platform: Platform::Ios,
            added_at: NOW,
            has_push_token: true,
        }],
        rotation_needed: true,
        removed: vec![DeviceId([2; 16])],
        roster: record(1),
    });
    round_trips(PushRegistration {
        token: Sensitive("ab".repeat(32)),
        environment: PushEnvironment::Production,
    });
    round_trips(RotatedKeyResponse {
        generation: 2,
        sealed_key: Bytes([1; 205]),
        roster: record(1),
    });
    round_trips(ReplaceRecoveryRequest {
        recovery: recovery(),
        roster: put(1, 4),
    });
    round_trips(RecoveryLoginRequest {
        login_key: Bytes([1; 32]),
        login_signature: Bytes([2; 64]),
        device: device(Platform::Ios),
    });
    round_trips(RecoveryLoginResponse {
        account_id: AccountId([1; 16]),
        generation: 2,
        wrapped_key: Bytes([1; 125]),
        roster: record(1),
    });
}

#[test]
fn pairing_types_round_trip() {
    round_trips(OpenPairingRequest {
        session_id: PairingSessionId([1; 16]),
        flow: PairingFlow::AddMac,
        device: Some(device(Platform::Macos)),
    });
    round_trips(OpenPairingResponse { expires_at: NOW });
    round_trips(ClaimPairingRequest {
        device: device(Platform::Ios),
        proof: Bytes([3; 32]),
    });
    round_trips(ApprovePairingRequest {
        device: device(Platform::Ios),
        generation: 1,
        approver: keys(3),
        sealed_key: Bytes([1; 205]),
        roster: put(1, 1),
    });
    for status in [
        PairingStatus::Open,
        PairingStatus::Claimed {
            device: device(Platform::Ios),
            proof: Bytes([3; 32]),
        },
        PairingStatus::Approved {
            account_id: AccountId([1; 16]),
            approver: keys(3),
            sealed_key: Bytes([1; 205]),
            roster: record(1),
        },
        PairingStatus::Completed,
    ] {
        round_trips(status);
    }
}

#[test]
fn record_types_round_trip() {
    round_trips(PutRecordsRequest {
        generation: 1,
        records: vec![put(1, 0), put(2, 5)],
    });
    round_trips(PutRecordsResponse {
        results: vec![
            PutRecordResult::Stored { version: 1 },
            PutRecordResult::Stale {
                current: Some(record(2)),
            },
            PutRecordResult::Stale { current: None },
        ],
    });
    round_trips(ChangesQuery {
        since: 0,
        generation: 1,
        limit: Some(10),
    });
    round_trips(ChangesResponse {
        records: vec![record(1)],
        alert_sets: vec![AlertSetRevision {
            calendar_id: CalendarId([1; 16]),
            revision: 3,
        }],
        dismissals: vec![dismissal(1)],
        cursor: 9,
        more: false,
    });
}

#[test]
fn alert_types_round_trip() {
    round_trips(publish(AlertSetChange::Replace {
        alerts: vec![upload(1)],
    }));
    round_trips(publish(AlertSetChange::Delta {
        upsert: vec![upload(1)],
        remove: vec![AlertId([2; 16])],
    }));
    round_trips(PublishAlertsResponse { revision: 5 });
    round_trips(AlertSetsResponse {
        generation: 1,
        sets: vec![],
    });
    round_trips(AlertSetQuery {
        generation: 1,
        since: 3,
        after: Some(AlertId([1; 16])),
    });
    round_trips(AlertSetResponse {
        revision: 5,
        full: false,
        alerts: vec![stored_alert(1)],
        removed: vec![AlertId([2; 16])],
        next: None,
    });
    round_trips(DismissRequest {
        dismissals: vec![dismissal(1)],
    });
}

#[test]
fn channel_and_rotation_types_round_trip() {
    round_trips(PutChannelRequest {
        calendar_id: CalendarId([1; 16]),
        token: Sensitive("t".repeat(43)),
        expires_at: NOW,
    });
    round_trips(ChannelsResponse {
        channels: vec![Channel {
            id: ChannelId([1; 16]),
            calendar_id: CalendarId([1; 16]),
            created_by: DeviceId([2; 16]),
            expires_at: NOW,
        }],
    });
    round_trips(StartRotationRequest { generation: 1 });
    round_trips(StartRotationResponse {
        rotation_id: RotationId([1; 16]),
        expires_at: NOW,
    });
    round_trips(StageRecordsRequest {
        records: vec![record(1)],
    });
    round_trips(StageAlertsRequest {
        sets: vec![StagedAlertSet {
            calendar_id: CalendarId([1; 16]),
            revision: 5,
            alerts: vec![stored_alert(1)],
        }],
    });
    round_trips(CommitRotationRequest {
        keys: vec![DeviceKey {
            device_id: DeviceId([1; 16]),
            sealed_key: Bytes([1; 205]),
        }],
        roster: record(1),
        recovery_login_key: Bytes([1; 32]),
        wrapped_key: Bytes([1; 125]),
        record_count: 1,
        alert_count: 0,
    });
    round_trips(CommitRotationResponse { generation: 2 });
}

#[test]
fn an_upload_is_one_flat_object() {
    let json = round_trips(publish(AlertSetChange::Delta {
        upsert: vec![],
        remove: vec![AlertId([0xab; 16])],
    }));
    assert_eq!(
        json,
        json!({
            "generation": 1,
            "base_revision": 4,
            "mode": "delta",
            "upsert": [],
            "remove": ["ab".repeat(16)],
        })
    );
}

#[test]
fn pushes_have_the_form_apple_and_the_app_expect() {
    let alert = round_trips(Push::alert(AlertPush {
        account_id: AccountId([1; 16]),
        calendar_id: CalendarId([2; 16]),
        alert_id: AlertId([3; 16]),
        version: 9,
        send_at: NOW,
        sealed: Blob(vec![0, 1, 2, 3]),
    }));
    assert_eq!(
        alert,
        json!({
            "aps": {
                "alert": {"title": "Upcoming event"},
                "sound": "default",
                "category": "alert",
                "mutable-content": 1,
            },
            "daze": {
                "kind": "alert",
                "account_id": "01".repeat(16),
                "calendar_id": "02".repeat(16),
                "alert_id": "03".repeat(16),
                "version": 9,
                "send_at": NOW,
                "sealed": "AAECAw==",
            },
        })
    );
    assert_eq!(
        round_trips(Push::dismiss(vec![dismissal(1)])),
        json!({
            "aps": {"content-available": 1},
            "daze": {
                "kind": "dismiss",
                "alerts": [{"alert_id": "01".repeat(16), "send_at": NOW}],
            },
        })
    );
    assert_eq!(
        round_trips(Push::sync(vec![CalendarId([1; 16])], true)),
        json!({
            "aps": {"content-available": 1},
            "daze": {"kind": "sync", "calendars": ["01".repeat(16)], "google": true},
        })
    );
}

#[test]
fn the_largest_pushes_fit_apples_limit() {
    let size = |push: &Push| serde_json::to_vec(push).unwrap().len();
    let largest = SEALED_ALERT_LENS[2];
    assert!(size(&Push::alert(alert_push(largest))) <= MAX_PUSH_BYTES);
    // A bucket of 3072 would not have fit.
    assert!(size(&Push::alert(alert_push(3072 + SEAL_OVERHEAD))) > MAX_PUSH_BYTES);
    let far = Dismissal {
        alert_id: AlertId([0xff; 16]),
        send_at: i64::MIN,
    };
    assert!(size(&Push::dismiss(vec![far; MAX_DISMISSALS_PER_PUSH])) <= MAX_PUSH_BYTES);
    let calendars = vec![CalendarId([0xff; 16]); MAX_CALENDARS_PER_SYNC];
    assert!(size(&Push::sync(calendars, true)) <= MAX_PUSH_BYTES);
}

#[test]
fn the_largest_batch_of_alerts_fits_the_body_limit() {
    let alerts: Vec<AlertUpload> = (0..MAX_ALERTS_PER_REQUEST)
        .map(|_| AlertUpload {
            sealed: Blob(vec![0xff; SEALED_ALERT_LENS[2]]),
            ..upload(0xff)
        })
        .collect();
    let body = serde_json::to_vec(&publish(AlertSetChange::Replace { alerts })).unwrap();
    assert!(body.len() <= MAX_BODY_BYTES);
}

#[test]
fn values_from_a_later_version_are_tolerated_where_a_client_reads_them() {
    let code: ErrorCode = serde_json::from_value(json!("brand_new")).unwrap();
    assert_eq!(code, ErrorCode::Unknown);
    let platform: Platform = serde_json::from_value(json!("windows")).unwrap();
    assert_eq!(platform, Platform::Unknown);
    let push: Push = serde_json::from_value(json!({
        "aps": {"content-available": 1, "relevance-score": 1},
        "daze": {"kind": "brand_new", "x": 1},
    }))
    .unwrap();
    assert_eq!(push.daze, PushBody::Unknown);
    // The server must not store a platform it can't name.
    assert!(device(Platform::Unknown).validate().is_err());
}

#[test]
fn errors_leave_out_what_does_not_apply() {
    let mut error = ErrorResponse::new(ErrorCode::StaleRevision, "the set moved on");
    error.error.current = Some(7);
    assert_eq!(
        round_trips(error),
        json!({"error": {
            "code": "stale_revision",
            "message": "the set moved on",
            "current": 7,
        }})
    );
    assert_eq!(ErrorCode::StaleRevision.status(), 409);
    assert_eq!(ErrorCode::PairingExpired.status(), 410);
}

#[test]
fn binary_data_of_the_wrong_length_or_alphabet_does_not_parse() {
    assert!(serde_json::from_value::<PublicKey>(json!("AAAA")).is_err());
    assert!(serde_json::from_value::<Blob>(json!("AA")).is_err());
    assert!(serde_json::from_value::<Blob>(json!("_-__")).is_err());
    for id in ["AB".repeat(16), "ab".repeat(15), "zz".repeat(16)] {
        assert!(serde_json::from_value::<AlertId>(json!(id)).is_err());
    }
}

#[test]
fn printing_a_request_hides_tokens_and_contents() {
    let printed = format!(
        "{:?} {:?}",
        create_account(),
        PushRegistration {
            token: Sensitive("abcdef".into()),
            environment: PushEnvironment::Development,
        }
    );
    assert!(!printed.contains("WELCOME") && !printed.contains("abcdef"));
    assert!(printed.contains("Blob(100 bytes)"));
}

#[test]
fn account_and_push_token_rules_are_enforced() {
    assert_eq!(create_account().validate(), Ok(()));
    let mut request = create_account();
    request.roster.base_version = 1;
    assert!(request.validate().is_err());
    let mut request = create_account();
    request.invite_code = Some(Sensitive("x".repeat(65)));
    assert!(request.validate().is_err());

    let token = |text: &str| PushRegistration {
        token: Sensitive(text.into()),
        environment: PushEnvironment::Production,
    };
    assert_eq!(token(&"0a".repeat(32)).validate(), Ok(()));
    for bad in [
        "",
        "0a",
        &"0A".repeat(32),
        &"0a".repeat(257),
        &"0".repeat(33),
    ] {
        assert!(token(bad).validate().is_err());
    }
}

#[test]
fn each_pairing_flow_takes_the_right_kind_of_device() {
    let open = |flow, device| {
        OpenPairingRequest {
            session_id: PairingSessionId([1; 16]),
            flow,
            device,
        }
        .validate()
    };
    assert_eq!(
        open(PairingFlow::AddMac, Some(device(Platform::Macos))),
        Ok(())
    );
    assert!(open(PairingFlow::AddMac, Some(device(Platform::Ios))).is_err());
    assert!(open(PairingFlow::AddMac, None).is_err());
    assert_eq!(open(PairingFlow::AddIphone, None), Ok(()));
    assert!(open(PairingFlow::AddIphone, Some(device(Platform::Ios))).is_err());
}

#[test]
fn record_limits_are_enforced() {
    let request = |records| PutRecordsRequest {
        generation: 1,
        records,
    };
    let sized = |len| PutRecord {
        sealed: Blob(vec![0; len]),
        ..put(1, 0)
    };
    assert_eq!(request(vec![sized(SEAL_OVERHEAD)]).validate(), Ok(()));
    assert_eq!(
        request(vec![sized(MAX_SEALED_RECORD_LEN)]).validate(),
        Ok(())
    );
    assert!(request(vec![sized(SEAL_OVERHEAD - 1)]).validate().is_err());
    assert!(
        request(vec![sized(MAX_SEALED_RECORD_LEN + 1)])
            .validate()
            .is_err()
    );
    assert!(request(vec![]).validate().is_err());
    assert!(request(vec![put(1, 0), put(1, 1)]).validate().is_err());
    assert!(request(vec![put(1, u64::MAX)]).validate().is_err());
    let many = (0..=MAX_RECORDS_PER_REQUEST)
        .map(|index| PutRecord {
            id: RecordId((index as u128).to_be_bytes()),
            ..put(1, 0)
        })
        .collect();
    assert!(request(many).validate().is_err());
}

#[test]
fn alert_limits_are_enforced() {
    let check = |alert: AlertUpload| {
        publish(AlertSetChange::Replace {
            alerts: vec![alert],
        })
        .validate(NOW)
    };
    for len in SEALED_ALERT_LENS {
        let sealed = Blob(vec![0; len]);
        assert_eq!(
            check(AlertUpload {
                sealed,
                ..upload(1)
            }),
            Ok(())
        );
        let unpadded = Blob(vec![0; len - 1]);
        assert!(
            check(AlertUpload {
                sealed: unpadded,
                ..upload(1)
            })
            .is_err()
        );
    }
    let last = NOW + MAX_SEND_AHEAD_SECONDS;
    let at = |send_at| AlertUpload {
        send_at,
        expires_at: send_at + 60,
        ..upload(1)
    };
    assert_eq!(check(at(last)), Ok(()));
    assert!(check(at(last + 1)).is_err());
    let expired = AlertUpload {
        expires_at: NOW,
        ..upload(1)
    };
    assert!(check(expired).is_err());
}

#[test]
fn an_upload_cannot_name_an_alert_twice() {
    let delta = |remove| {
        publish(AlertSetChange::Delta {
            upsert: vec![upload(1)],
            remove: vec![AlertId([remove; 16])],
        })
        .validate(NOW)
    };
    assert_eq!(delta(2), Ok(()));
    assert!(delta(1).is_err());
    let twice = AlertSetChange::Replace {
        alerts: vec![upload(1), upload(1)],
    };
    assert!(publish(twice).validate(NOW).is_err());
    let none = AlertSetChange::Replace { alerts: vec![] };
    assert_eq!(publish(none).validate(NOW), Ok(()));
}

#[test]
fn rotation_limits_are_enforced() {
    let stage = |revision| {
        StageAlertsRequest {
            sets: vec![StagedAlertSet {
                calendar_id: CalendarId([1; 16]),
                revision,
                alerts: vec![stored_alert(1)],
            }],
        }
        .validate()
    };
    assert_eq!(stage(2), Ok(()));
    assert!(stage(1).is_err());

    let key = DeviceKey {
        device_id: DeviceId([1; 16]),
        sealed_key: Bytes([1; 205]),
    };
    let commit = |keys, version| {
        CommitRotationRequest {
            keys,
            roster: EncryptedRecord {
                version,
                ..record(1)
            },
            recovery_login_key: Bytes([1; 32]),
            wrapped_key: Bytes([1; 125]),
            record_count: 0,
            alert_count: 0,
        }
        .validate()
    };
    assert_eq!(commit(vec![key.clone()], 2), Ok(()));
    assert!(commit(vec![], 2).is_err());
    assert!(commit(vec![key.clone(), key.clone()], 2).is_err());
    // There was a roster before, so this one can't be the first version.
    assert!(commit(vec![key], 1).is_err());
}

#[test]
fn channel_and_query_limits_are_enforced() {
    let channel = |token: String| {
        PutChannelRequest {
            calendar_id: CalendarId([1; 16]),
            token: Sensitive(token),
            expires_at: NOW,
        }
        .validate()
    };
    assert_eq!(channel("t".repeat(256)), Ok(()));
    assert!(channel("t".repeat(257)).is_err());
    assert!(channel("t".repeat(31)).is_err());
    assert!(channel("t ".repeat(20)).is_err());
    let changes = |limit| {
        ChangesQuery {
            since: 0,
            generation: 1,
            limit,
        }
        .validate()
    };
    assert_eq!(changes(None), Ok(()));
    assert!(changes(Some(0)).is_err());
    assert!(changes(Some(MAX_CHANGES_PER_PAGE + 1)).is_err());
    let dismiss = |count| {
        DismissRequest {
            dismissals: vec![dismissal(1); count],
        }
        .validate()
    };
    assert!(dismiss(0).is_err());
    assert!(dismiss(MAX_DISMISSALS_PER_REQUEST + 1).is_err());
}

#[test]
fn sizes_and_limits_agree_with_the_encryption_crate() {
    assert_eq!(SEAL_OVERHEAD, crypto::SEAL_OVERHEAD);
    assert_eq!(
        SEALED_ALERT_LENS,
        crypto::ALERT_BUCKETS.map(|bucket| bucket + crypto::SEAL_OVERHEAD)
    );
    assert_eq!(
        size_of::<SealedAccountKey>(),
        crypto::SEALED_ACCOUNT_KEY_LEN
    );
    assert_eq!(
        size_of::<WrappedAccountKey>(),
        crypto::WRAPPED_ACCOUNT_KEY_LEN
    );
    assert_eq!(
        PAIRING_LIFETIME_SECONDS,
        crypto::pairing::CODE_LIFETIME_SECONDS
    );
    assert_eq!(
        PAIRING_DELIVERY_GRACE_SECONDS,
        crypto::pairing::DELIVERY_GRACE_SECONDS
    );
}

#[test]
fn ids_have_the_same_text_in_both_crates() {
    let bytes = std::array::from_fn(|i| i as u8 * 16);
    assert_eq!(
        AlertId(bytes).to_string(),
        crypto::AlertId::from_bytes(bytes).to_string()
    );
}

#[test]
fn a_real_alert_goes_through_a_push_and_opens() {
    let mut rng = crypto::os_random();
    let account = crypto::AccountId::random(&mut rng);
    let key = crypto::AccountKey::generate(account, &mut rng);
    let calendar = key.id_key().calendar_id("google:me@example.com");
    let alert = key.id_key().snoozed_alert_id("uid", "20270314", NOW);
    let payload = crypto::AlertPayload {
        title: "Dentist".into(),
        location: None,
        time: crypto::EventTime::Timed {
            start: NOW,
            end: NOW + 60,
        },
        event: None,
        call: None,
    };
    let sealed = key.alert_key().seal(calendar, alert, 1, &payload, &mut rng);
    let json = serde_json::to_string(&Push::alert(AlertPush {
        account_id: AccountId(*account.as_bytes()),
        calendar_id: CalendarId(*calendar.as_bytes()),
        alert_id: AlertId(*alert.as_bytes()),
        version: 1,
        send_at: NOW,
        sealed: Blob(sealed),
    }))
    .unwrap();
    assert!(!json.contains("Dentist"));

    let push: Push = serde_json::from_str(&json).unwrap();
    let PushBody::Alert(body) = push.daze else {
        panic!("not an alert");
    };
    let opened = key.alert_key().open(
        crypto::CalendarId::from_bytes(body.calendar_id.0),
        crypto::AlertId::from_bytes(body.alert_id.0),
        body.version,
        &body.sealed.0,
    );
    assert!(opened == Ok(payload));
}
