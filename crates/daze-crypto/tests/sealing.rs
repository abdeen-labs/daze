//! Records, alerts, request signing, recovery and rotation, and what must not open.

mod common;

use common::*;
use daze_crypto::*;

fn other_account() -> AccountKey {
    AccountKey::from_parts(
        AccountId::from_bytes(range(1)),
        7,
        account_key().expose_bytes(),
    )
    .unwrap()
}

/// The same secret under another generation number, to show that the number alone matters.
fn renumbered(generation: u32) -> AccountKey {
    AccountKey::from_parts(account(), generation, account_key().expose_bytes()).unwrap()
}

#[test]
fn a_record_opens_only_in_its_place() {
    let key = account_key().record_key();
    let id = account_key().id_key().record_id(RecordKind::RULE, "rule-1");
    let sealed = key.seal(id, 3, &rule(), &mut TestRng::new(1)).unwrap();
    assert!(key.open(id, 3, &sealed) == Ok(rule()));

    let elsewhere = account_key().id_key().record_id(RecordKind::RULE, "rule-2");
    assert_eq!(key.open(elsewhere, 3, &sealed), Err(Error::CannotOpen));
    assert_eq!(key.open(id, 2, &sealed), Err(Error::CannotOpen));
    assert_eq!(key.open(id, 4, &sealed), Err(Error::CannotOpen));
    let foreign = other_account().record_key();
    assert_eq!(foreign.open(id, 3, &sealed), Err(Error::CannotOpen));
}

#[test]
fn a_blob_relabeled_with_another_generation_does_not_open() {
    let id = account_key().id_key().record_id(RecordKind::RULE, "rule-1");
    let mut sealed = account_key()
        .record_key()
        .seal(id, 3, &rule(), &mut TestRng::new(1))
        .unwrap();
    let later = renumbered(8).record_key();
    assert_eq!(
        later.open(id, 3, &sealed),
        Err(Error::WrongGeneration {
            expected: 8,
            found: 7
        })
    );
    sealed[1..5].copy_from_slice(&8u32.to_be_bytes());
    assert_eq!(later.open(id, 3, &sealed), Err(Error::CannotOpen));
}

#[test]
fn changing_any_byte_of_a_record_or_cutting_it_short_is_noticed() {
    let key = account_key().record_key();
    let id = account_key().id_key().record_id(RecordKind::RULE, "rule-1");
    let sealed = key.seal(id, 3, &rule(), &mut TestRng::new(1)).unwrap();
    for changed in flips(&sealed) {
        assert!(key.open(id, 3, &changed).is_err());
    }
    for len in 0..sealed.len() {
        assert!(key.open(id, 3, &sealed[..len]).is_err());
    }
}

#[test]
fn a_deleted_record_and_an_empty_one_are_told_apart() {
    let key = account_key().record_key();
    let id = account_key().id_key().record_id(RecordKind::RULE, "rule-1");
    for body in [None, Some(Vec::new())] {
        let content = RecordContent { body, ..rule() };
        let sealed = key.seal(id, 1, &content, &mut TestRng::new(1)).unwrap();
        assert!(key.open(id, 1, &sealed) == Ok(content));
    }
}

#[test]
fn sealing_the_same_thing_twice_gives_different_blobs() {
    let key = account_key().record_key();
    let id = account_key().id_key().record_id(RecordKind::RULE, "rule-1");
    let mut rng = os_random();
    assert_ne!(
        key.seal(id, 1, &rule(), &mut rng),
        key.seal(id, 1, &rule(), &mut rng)
    );
}

fn alert_ids() -> (CalendarId, AlertId) {
    let ids = account_key().id_key();
    (
        ids.calendar_id("google:me@example.com"),
        ids.snoozed_alert_id("standup@example.com", "20270314T130000Z", NOW),
    )
}

#[test]
fn an_alert_opens_only_in_its_place() {
    let key = account_key().alert_key();
    let (calendar, alert) = alert_ids();
    let sealed = key.seal(calendar, alert, 9, &alert_payload(), &mut TestRng::new(2));
    assert!(key.open(calendar, alert, 9, &sealed) == Ok(alert_payload()));

    let refused = Err(Error::CannotOpen);
    let other_calendar = account_key().id_key().calendar_id("other");
    assert_eq!(key.open(other_calendar, alert, 9, &sealed), refused);
    let other_alert = AlertId::from_bytes(range(5));
    assert_eq!(key.open(calendar, other_alert, 9, &sealed), refused);
    assert_eq!(key.open(calendar, alert, 8, &sealed), refused);
    let foreign = other_account().alert_key();
    assert_eq!(foreign.open(calendar, alert, 9, &sealed), refused);
    for changed in flips(&sealed) {
        assert!(key.open(calendar, alert, 9, &changed).is_err());
    }
}

#[test]
fn the_extension_can_open_alerts_with_only_the_alert_key() {
    let (calendar, alert) = alert_ids();
    let key = account_key().alert_key();
    let sealed = key.seal(calendar, alert, 9, &alert_payload(), &mut TestRng::new(2));
    let generation = AlertKey::generation_of(&sealed).unwrap();
    let stored = AlertKey::from_parts(account(), generation, key.expose_bytes()).unwrap();
    assert!(stored.open(calendar, alert, 9, &sealed) == Ok(alert_payload()));
}

#[test]
fn a_sealed_alerts_length_reveals_only_its_bucket() {
    let (calendar, alert) = alert_ids();
    let key = account_key().alert_key();
    for title_len in 0..4000 {
        let payload = AlertPayload {
            title: "x".repeat(title_len),
            ..alert_payload()
        };
        let sealed = key.seal(calendar, alert, 1, &payload, &mut TestRng::new(1));
        assert!(ALERT_BUCKETS.contains(&(sealed.len() - SEAL_OVERHEAD)));
        if title_len <= 350 {
            assert_eq!(sealed.len(), 512 + SEAL_OVERHEAD);
        }
    }
}

#[test]
fn every_kind_of_time_and_timing_survives_sealing() {
    let (calendar, alert) = alert_ids();
    let key = account_key().alert_key();
    let all_day = EventTime::AllDay {
        first_day: -3,
        end_day: 20_892,
    };
    for timing in [
        AlertTiming::OnDay {
            days_before: 1,
            minute_of_day: 540,
        },
        AlertTiming::Snoozed { until: NOW },
    ] {
        let mut payload = alert_payload();
        payload.time = all_day;
        payload.location = None;
        payload.event.as_mut().unwrap().timing = timing;
        let sealed = key.seal(calendar, alert, 1, &payload, &mut TestRng::new(1));
        assert!(key.open(calendar, alert, 1, &sealed) == Ok(payload));
    }
}

#[test]
fn calendar_record_and_alert_ids_do_not_overlap() {
    let ids = account_key().id_key();
    assert_ne!(
        ids.calendar_id("a").as_bytes(),
        ids.record_id(RecordKind::RULE, "a").as_bytes()
    );
    assert_ne!(
        ids.record_id(RecordKind::RULE, "a"),
        ids.record_id(RecordKind::SETTINGS, "a")
    );
}

#[test]
fn ids_have_exactly_one_text_form() {
    let id = mac().id();
    let text = id.to_string();
    assert_eq!(text.parse(), Ok(id));
    assert!(text.to_uppercase().parse::<DeviceId>().is_err());
    assert!(text[1..].parse::<DeviceId>().is_err());
    assert!("é".repeat(16).parse::<DeviceId>().is_err());
}

fn request(keys: &DeviceKeys) -> RequestToSign<'static> {
    RequestToSign {
        host: "alerts.example.com",
        method: "POST",
        path_and_query: "/v1/records",
        device_id: keys.id(),
        timestamp: NOW,
        nonce: range(0),
        body: b"{}",
    }
}

#[test]
fn a_signature_covers_every_part_of_a_request() {
    let keys = mac();
    let good = request(&keys);
    let signature = good.sign(&keys);
    assert_eq!(good.verify(keys.public(), &signature, NOW), Ok(()));
    for changed in [
        RequestToSign {
            host: "test.example.com",
            ..good
        },
        RequestToSign {
            method: "PUT",
            ..good
        },
        RequestToSign {
            path_and_query: "/v1/records?",
            ..good
        },
        RequestToSign {
            device_id: phone().id(),
            ..good
        },
        RequestToSign {
            timestamp: NOW + 1,
            ..good
        },
        RequestToSign {
            nonce: range(1),
            ..good
        },
        RequestToSign {
            body: b"{} ",
            ..good
        },
    ] {
        assert_eq!(
            changed.verify(keys.public(), &signature, NOW),
            Err(Error::BadSignature)
        );
    }
    assert!(good.verify(phone().public(), &signature, NOW).is_err());
    for changed in flips(&signature) {
        let changed = changed.try_into().unwrap();
        assert!(good.verify(keys.public(), &changed, NOW).is_err());
    }
}

#[test]
fn a_request_is_refused_outside_the_time_window_even_after_its_nonce_is_forgotten() {
    let keys = mac();
    let good = request(&keys);
    let signature = good.sign(&keys);
    let at = |now| good.verify(keys.public(), &signature, now);
    assert_eq!(at(NOW + MAX_CLOCK_SKEW_SECONDS), Ok(()));
    assert_eq!(at(NOW - MAX_CLOCK_SKEW_SECONDS), Ok(()));
    assert_eq!(at(NOW + MAX_CLOCK_SKEW_SECONDS + 1), Err(Error::ClockSkew));
    assert_eq!(at(NOW - MAX_CLOCK_SKEW_SECONDS - 1), Err(Error::ClockSkew));
    // Accepted as early as possible, then replayed once the nonce is gone.
    let earliest = NOW - MAX_CLOCK_SKEW_SECONDS;
    assert!(at(earliest + NONCE_RETENTION_SECONDS).is_err());
}

#[test]
fn a_signing_key_that_anyone_can_forge_for_is_refused() {
    // The identity point: a valid encoding of small order.
    let mut identity = [0; 32];
    identity[0] = 1;
    assert_eq!(
        DevicePublicKeys::new(identity, *mac().public().sealing()),
        Err(Error::InvalidPublicKey)
    );
}

#[test]
fn a_device_id_commits_to_both_keys() {
    let (mac, phone) = (mac(), phone());
    let mixed = DevicePublicKeys::new(*mac.public().signing(), *phone.public().sealing()).unwrap();
    assert_ne!(mixed.id(), mac.id());
    assert_ne!(mixed.id(), phone.id());
}

#[test]
fn keys_survive_the_keychain() {
    let keys = DeviceKeys::generate(&mut os_random());
    let restored = DeviceKeys::from_bytes(keys.expose_bytes().as_slice()).unwrap();
    assert_eq!(keys.public(), restored.public());
    assert!(DeviceKeys::from_bytes(&[0; 63]).is_err());
    assert!(AccountKey::from_parts(account(), 0, &[0; 32]).is_err());
    assert!(AccountKey::from_parts(account(), 1, &[0; 31]).is_err());
}

#[test]
fn debug_output_never_contains_secrets_or_event_text() {
    let recovery = recovery_key();
    let printed = format!(
        "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        account_key(),
        account_key().alert_key(),
        account_key().record_key(),
        account_key().id_key(),
        mac(),
        recovery,
        recovery.recipient(),
        roster(),
        alert_payload(),
        rule(),
    );
    assert!(printed.contains("[secret]"));
    for hidden in ["Café", "Room 4", "standup", "body", "rule-1", "iPhone"] {
        assert!(!printed.contains(hidden), "{hidden} in {printed}");
    }
    // Key bytes as a derived Debug would print them.
    assert!(!printed.contains("32, 33, 34") && !printed.contains("64, 65, 66"));
}

#[test]
fn the_recovery_text_is_read_whatever_its_case_and_spacing() {
    let key = recovery_key();
    let text = key.to_text().to_string();
    assert_eq!(text.len(), 44);
    for typed in [
        text.clone(),
        text.to_lowercase(),
        text.replace('-', ""),
        text.replace('-', " "),
        format!("  {}\n", text.replace('-', " - ")),
        text.replace('-', "–"),
        text.replace('0', "O").replace('1', "l"),
        text.replace('0', "o").replace('1', "I"),
    ] {
        assert!(RecoveryKey::from_text(&typed) == Ok(key.clone()), "{typed}");
    }
}

#[test]
fn a_typo_in_the_recovery_key_is_detected() {
    let text = recovery_key().to_text().to_string();
    let letters: Vec<char> = text.chars().collect();
    for index in (0..letters.len()).filter(|index| letters[*index] != '-') {
        for replacement in "0123456789ABCDEFGHJKMNPQRSTVWXYZ".chars() {
            if replacement == letters[index] {
                continue;
            }
            let mut typed = letters.clone();
            typed[index] = replacement;
            let typed: String = typed.into_iter().collect();
            assert_eq!(
                RecoveryKey::from_text(&typed),
                Err(Error::RecoveryKeyChecksum)
            );
        }
        if let Some(next) = letters.get(index + 1)
            && *next != '-'
            && *next != letters[index]
        {
            let mut typed = letters.clone();
            typed.swap(index, index + 1);
            let typed: String = typed.into_iter().collect();
            assert_eq!(
                RecoveryKey::from_text(&typed),
                Err(Error::RecoveryKeyChecksum)
            );
        }
    }
}

#[test]
fn a_recovery_key_of_the_wrong_shape_is_refused() {
    let text = recovery_key().to_text().to_string();
    let format = Err(Error::RecoveryKeyFormat);
    assert_eq!(RecoveryKey::from_text(""), format);
    assert_eq!(RecoveryKey::from_text(&text[1..]), format);
    assert_eq!(RecoveryKey::from_text(&format!("{text}0")), format);
    assert_eq!(RecoveryKey::from_text(&text.replacen('5', "U", 1)), format);
    assert_eq!(RecoveryKey::from_text(&text.replacen('5', "é", 1)), format);
}

#[test]
fn confirming_accepts_only_the_group_asked_for() {
    let key = recovery_key();
    let text = key.to_text().to_string();
    let groups: Vec<&str> = text.split('-').collect();
    for (index, group) in groups.iter().enumerate() {
        assert!(key.confirms(index, &format!(" {} ", group.to_lowercase())));
        assert!(!key.confirms(index, groups[(index + 1) % groups.len()]));
        assert!(!key.confirms(index, &group[..3]));
        assert!(!key.confirms(index, ""));
    }
    assert!(!key.confirms(RECOVERY_GROUPS, groups[0]));
}

#[test]
fn the_groups_to_confirm_are_distinct_and_reach_all_nine() {
    let mut rng = TestRng::new(1);
    let mut seen = [false; RECOVERY_GROUPS];
    for _ in 0..500 {
        let [first, second] = RecoveryKey::groups_to_confirm(&mut rng);
        assert!(first < second);
        seen[first] = true;
        seen[second] = true;
    }
    assert_eq!(seen, [true; RECOVERY_GROUPS]);
}

#[test]
fn the_backup_copy_opens_only_with_its_recovery_key_and_account() {
    let recovery = recovery_key();
    let wrapped = roster()
        .wrap_for_recovery(&account_key(), &mut TestRng::new(4))
        .unwrap();
    assert!(recovery.unwrap(account(), &wrapped).is_ok());

    let other = RecoveryKey::generate(&mut TestRng::new(99));
    assert_eq!(other.unwrap(account(), &wrapped), Err(Error::CannotOpen));
    let other_account = AccountId::from_bytes(range(1));
    assert_eq!(
        recovery.unwrap(other_account, &wrapped),
        Err(Error::CannotOpen)
    );
    for changed in flips(&wrapped.to_bytes()) {
        let opened = WrappedAccountKey::from_bytes(&changed)
            .and_then(|wrapped| recovery.unwrap(account(), &wrapped));
        assert!(opened.is_err());
    }
}

#[test]
fn a_recovery_login_is_tied_to_the_new_device_and_the_request() {
    let recovery = recovery_key();
    let new_device = phone();
    let good = request(&new_device);
    let signature = recovery.sign_login(&good);
    let recipient = recovery.recipient();
    let login = recipient.login_key();
    assert_eq!(verify_recovery_login(login, &good, &signature), Ok(()));
    for changed in [
        RequestToSign {
            host: "test.example.com",
            ..good
        },
        RequestToSign {
            device_id: mac().id(),
            ..good
        },
        RequestToSign {
            timestamp: NOW + 1,
            ..good
        },
        RequestToSign {
            nonce: range(1),
            ..good
        },
    ] {
        assert!(verify_recovery_login(login, &changed, &signature).is_err());
    }
}

/// The Mac removes the tablet; the phone stays.
fn rotation() -> Rotation {
    let roster = add(&roster(), &mac(), &tablet());
    let remaining = confirm_removal(&roster, tablet().id(), &roster.head());
    Rotation::start(&account_key(), remaining, &mut TestRng::new(51)).unwrap()
}

#[test]
fn remaining_devices_get_the_next_key_and_the_removed_one_does_not() {
    let known = add(&roster(), &mac(), &tablet());
    let rotation = rotation();
    let new_key = rotation.new_key();
    assert_eq!(new_key.generation(), 8);
    assert_ne!(new_key.expose_bytes(), account_key().expose_bytes());

    let sealed = rotation
        .seal_to_devices(&mac(), &mut TestRng::new(52))
        .unwrap();
    let recipients: Vec<DeviceId> = sealed.iter().map(|(id, _)| *id).collect();
    assert_eq!(recipients, [mac().id(), phone().id()]);
    let record = rotation.remaining().to_record().unwrap();
    for ((_, sealed), keys) in sealed.iter().zip([mac(), phone()]) {
        let received = sealed.open_rotated(&account_key(), &known, &keys).unwrap();
        let (key, roster) = received.finish(&record).unwrap();
        assert!(key == *new_key);
        assert!(roster == *rotation.remaining());
        let stolen = sealed.open_rotated(&account_key(), &known, &tablet());
        assert_eq!(stolen, Err(Error::BadSignature));
    }
}

#[test]
fn a_rotated_key_is_taken_only_from_a_device_in_the_roster() {
    // A stranger's rotation, built on an account of its own with the same account ID.
    let intruder = DeviceKeys::generate(&mut TestRng::new(60));
    let theirs = VerifiedRoster::create(account(), &intruder, recovery_key().recipient(), NOW);
    let theirs = add(&add(&theirs, &intruder, &phone()), &intruder, &tablet());
    let plan = theirs
        .plan_removal(intruder.id(), &[tablet().id()], &theirs.head())
        .unwrap();
    let kept = ids(plan.remaining());
    let forged = Rotation::start(
        &account_key(),
        ready(plan.confirm(&kept, &intruder, NOW).unwrap()),
        &mut TestRng::new(61),
    )
    .unwrap()
    .seal_to_devices(&intruder, &mut TestRng::new(62))
    .unwrap();
    assert_eq!(
        forged[1]
            .1
            .open_rotated(&account_key(), &roster(), &phone()),
        Err(Error::UnknownSender)
    );
    // Naming the Mac as the sender doesn't help without its private key.
    let mut bytes = forged[1].1.to_bytes();
    bytes[5..21].copy_from_slice(mac().id().as_bytes());
    let disguised = SealedAccountKey::from_bytes(&bytes).unwrap();
    assert_eq!(
        disguised.open_rotated(&account_key(), &roster(), &phone()),
        Err(Error::BadSignature)
    );
}

#[test]
fn an_old_or_altered_rotated_key_is_refused() {
    let rotation = rotation();
    let all = rotation
        .seal_to_devices(&mac(), &mut TestRng::new(52))
        .unwrap();
    let sealed = &all[1].1;
    assert!(matches!(
        sealed.open_rotated(rotation.new_key(), &roster(), &phone()),
        Err(Error::WrongGeneration { .. })
    ));
    for changed in flips(&sealed.to_bytes()) {
        let opened = SealedAccountKey::from_bytes(&changed)
            .and_then(|sealed| sealed.open_rotated(&account_key(), &roster(), &phone()));
        assert!(opened.is_err());
    }
    assert!(SealedAccountKey::from_bytes(&sealed.to_bytes()[1..]).is_err());
}

#[test]
fn records_move_to_the_new_key_and_neither_key_opens_the_others() {
    let rotation = rotation();
    let (old, new) = (account_key(), rotation.new_key());
    let id = old.id_key().record_id(RecordKind::RULE, "rule-1");
    let before = old
        .record_key()
        .seal(id, 3, &rule(), &mut TestRng::new(1))
        .unwrap();
    let after = rotation
        .record(id, 3, &before, &mut TestRng::new(2))
        .unwrap()
        .unwrap();
    assert_eq!(after.version, 3);
    assert_ne!(after.id, id);
    assert_eq!(after.id, new.id_key().record_id(RecordKind::RULE, "rule-1"));
    assert!(new.record_key().open(after.id, 3, &after.sealed) == Ok(rule()));

    for id in [id, after.id] {
        assert_eq!(
            old.record_key().open(id, 3, &after.sealed),
            Err(Error::WrongGeneration {
                expected: 7,
                found: 8
            })
        );
        assert_eq!(
            new.record_key().open(id, 3, &before),
            Err(Error::WrongGeneration {
                expected: 8,
                found: 7
            })
        );
    }
}

#[test]
fn a_record_of_an_unknown_kind_survives_a_rotation() {
    let rotation = rotation();
    let future = RecordContent {
        kind: RecordKind(200),
        ..rule()
    };
    let id = account_key().id_key().record_id(future.kind, &future.key);
    let sealed = account_key()
        .record_key()
        .seal(id, 1, &future, &mut TestRng::new(1))
        .unwrap();
    let moved = rotation
        .record(id, 1, &sealed, &mut TestRng::new(2))
        .unwrap()
        .unwrap();
    let new = rotation.new_key().record_key();
    assert!(new.open(moved.id, 1, &moved.sealed) == Ok(future));
}

#[test]
fn deleted_records_and_the_old_roster_are_not_carried_over() {
    let rotation = rotation();
    let deleted = RecordContent {
        body: None,
        ..rule()
    };
    for content in [deleted, roster().to_record().unwrap()] {
        let id = account_key().id_key().record_id(content.kind, &content.key);
        let sealed = account_key()
            .record_key()
            .seal(id, 1, &content, &mut TestRng::new(1))
            .unwrap();
        let moved = rotation.record(id, 1, &sealed, &mut TestRng::new(2));
        assert_eq!(moved, Ok(None));
    }
}

#[test]
fn the_new_roster_leaves_the_removed_device_out() {
    let rotation = rotation();
    let moved = rotation.roster(4, &mut TestRng::new(1)).unwrap();
    assert_eq!(moved.version, 5);
    let record = rotation
        .new_key()
        .record_key()
        .open(moved.id, 5, &moved.sealed)
        .unwrap();
    let opened = VerifiedRoster::verify(&record, account(), &[roster().head()]).unwrap();
    assert_eq!(ids(opened.devices()), [mac().id(), phone().id()]);
}

fn snoozed_id(ids: &IdKey, event: &EventRef) -> Option<AlertId> {
    Some(ids.snoozed_alert_id(&event.uid, &event.occurrence, NOW))
}

/// Where the test payload belongs under the old key.
fn placed_alert() -> (CalendarId, AlertId) {
    let ids = account_key().id_key();
    let event = alert_payload().event.unwrap();
    let alert = snoozed_id(&ids, &event).unwrap();
    (ids.calendar_id(&event.calendar_key), alert)
}

#[test]
fn a_record_under_anothers_id_is_not_carried_over() {
    let ids = account_key().id_key();
    let deleted = RecordContent {
        body: None,
        ..rule()
    };
    let (own, other) = (
        ids.record_id(RecordKind::RULE, "rule-1"),
        ids.record_id(RecordKind::RULE, "rule-2"),
    );
    for content in [rule(), deleted] {
        for (id, is_misplaced) in [(own, false), (other, true)] {
            let sealed = account_key()
                .record_key()
                .seal(id, 1, &content, &mut TestRng::new(1))
                .unwrap();
            let moved = rotation().record(id, 1, &sealed, &mut TestRng::new(2));
            assert_eq!(moved == Err(Error::Misplaced), is_misplaced);
        }
    }
}

#[test]
fn an_alert_in_anothers_place_is_not_carried_over() {
    let (calendar, alert) = placed_alert();
    let ids = account_key().id_key();
    let move_from = |calendar, alert, id: fn(&IdKey, &EventRef) -> Option<AlertId>| {
        let sealed = account_key().alert_key().seal(
            calendar,
            alert,
            1,
            &alert_payload(),
            &mut TestRng::new(1),
        );
        rotation().alert(calendar, alert, 1, &sealed, id, &mut TestRng::new(2))
    };
    assert!(move_from(calendar, alert, snoozed_id).is_ok());
    let elsewhere = ids.calendar_id("google:other@example.com");
    let another = ids.snoozed_alert_id("another", "", NOW);
    for misplaced in [
        move_from(elsewhere, alert, snoozed_id),
        move_from(calendar, another, snoozed_id),
        move_from(calendar, alert, |_, _| None),
    ] {
        assert_eq!(misplaced, Err(Error::Misplaced));
    }
}

#[test]
fn alerts_move_to_the_new_key_under_new_ids() {
    let rotation = rotation();
    let (old, new) = (account_key(), rotation.new_key());
    let (calendar, alert) = placed_alert();
    let one_off = old.id_key().calendar_id(ONE_OFF_CALENDAR_KEY);
    for (calendar, expected_key) in [
        (calendar, "google:me@example.com"),
        (one_off, ONE_OFF_CALENDAR_KEY),
    ] {
        let before =
            old.alert_key()
                .seal(calendar, alert, 9, &alert_payload(), &mut TestRng::new(1));
        let after = rotation
            .alert(
                calendar,
                alert,
                9,
                &before,
                snoozed_id,
                &mut TestRng::new(2),
            )
            .unwrap()
            .unwrap();
        assert_eq!(after.calendar, new.id_key().calendar_id(expected_key));
        assert_ne!(after.alert, alert);
        let opened = new
            .alert_key()
            .open(after.calendar, after.alert, 9, &after.sealed);
        assert!(opened == Ok(alert_payload()));
        assert!(
            old.alert_key()
                .open(calendar, alert, 9, &after.sealed)
                .is_err()
        );
        assert!(
            new.alert_key()
                .open(after.calendar, after.alert, 9, &before)
                .is_err()
        );
    }
}

#[test]
fn an_alert_without_an_event_reference_is_left_for_the_next_sync() {
    let (calendar, alert) = alert_ids();
    let payload = AlertPayload {
        event: None,
        ..alert_payload()
    };
    let sealed = account_key()
        .alert_key()
        .seal(calendar, alert, 1, &payload, &mut TestRng::new(1));
    let moved = rotation().alert(
        calendar,
        alert,
        1,
        &sealed,
        |_, _| unreachable!("there is no event to compute an ID from"),
        &mut TestRng::new(2),
    );
    assert_eq!(moved, Ok(None));
}

#[test]
fn the_last_generation_cannot_wrap_around() {
    assert_eq!(
        Rotation::start(
            &renumbered(u32::MAX),
            confirm_removal(&roster(), phone().id(), &roster().head()),
            &mut TestRng::new(1)
        )
        .err(),
        Some(Error::GenerationExhausted)
    );
}
