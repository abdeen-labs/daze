//! Adversarial roster verification and growth-limit tests.

mod common;

use common::*;
use daze_crypto::*;
use daze_proto::MAX_SEALED_RECORD_LEN;

fn stranger() -> DeviceKeys {
    DeviceKeys::generate(&mut TestRng::new(666))
}

fn other_recovery() -> RecoveryKey {
    RecoveryKey::generate(&mut TestRng::new(667))
}

fn record(roster: &VerifiedRoster) -> RecordContent {
    roster.to_record().unwrap()
}

fn verify(roster: &RecordContent, trusted: &RosterPin) -> Result<VerifiedRoster> {
    VerifiedRoster::verify(roster, account(), trusted)
}

/// Splits a roster record body into individual encoded entries (timestamp 8, signer 16, tag 1,
/// length 2, value, and signature 64).
fn entries(record: &RecordContent) -> Vec<Vec<u8>> {
    let mut rest = &record.body.as_ref().unwrap()[3..];
    let mut out = Vec::new();
    while !rest.is_empty() {
        let len = 27 + usize::from(u16::from_be_bytes([rest[25], rest[26]])) + 64;
        out.push(rest[..len].to_vec());
        rest = &rest[len..];
    }
    out
}

fn from_entries(entries: &[Vec<u8>]) -> RecordContent {
    let mut body = vec![1];
    body.extend((entries.len() as u16).to_be_bytes());
    body.extend(entries.concat());
    RecordContent {
        kind: RecordKind::ROSTER,
        key: String::new(),
        body: Some(body),
    }
}

#[test]
fn a_roster_grows_and_still_verifies_against_an_older_pin() {
    let first = new_roster();
    let grown = roster()
        .with_name(&phone(), "Phone", NOW)
        .unwrap()
        .with_recovery(&phone(), other_recovery().recipient(), NOW)
        .unwrap();
    assert!(verify(&record(&grown), &grown.head()).is_ok());
    let verified = verify(&record(&grown), &first.head()).unwrap();
    assert!(verified == grown);
    assert_eq!(ids(verified.devices()), [mac().id(), phone().id()]);
    let listed = verified.find(phone().id()).unwrap();
    assert_eq!(listed.name, "Phone");
    assert_eq!(listed.added_by, AddedBy::Device(mac().id()));
    assert!(*verified.recovery() == other_recovery().recipient());
}

#[test]
fn a_pin_survives_the_keychain() {
    let pin = roster().head();
    assert_eq!(RosterPin::from_bytes(&pin.to_bytes()), Ok(pin));
    assert!(RosterPin::from_bytes(&pin.to_bytes()[1..]).is_err());
}

#[test]
fn a_device_the_server_inserts_is_rejected() {
    // A non-member with the record key signs a valid entry in a separate log and splices it in.
    let theirs = VerifiedRoster::create(account(), &stranger(), recovery_key().recipient(), NOW);
    let theirs = add(&theirs, &stranger(), &tablet());
    let mut spliced = entries(&record(&roster()));
    spliced.push(entries(&record(&theirs))[1].clone());
    assert_eq!(
        verify(&from_entries(&spliced), &roster().head()),
        Err(Error::InvalidRoster)
    );
    // Spoofing the Mac's device ID as the signer fails signature verification.
    let last = spliced.last_mut().unwrap();
    last[8..24].copy_from_slice(mac().id().as_bytes());
    assert_eq!(
        verify(&from_entries(&spliced), &roster().head()),
        Err(Error::BadSignature)
    );
}

#[test]
fn a_whole_roster_made_by_the_server_is_rejected() {
    let theirs = VerifiedRoster::create(account(), &stranger(), recovery_key().recipient(), NOW);
    let theirs = add(&theirs, &stranger(), &phone());
    assert_eq!(
        verify(&record(&theirs), &roster().head()),
        Err(Error::RosterNotTrusted)
    );
}

#[test]
fn a_replayed_older_roster_is_rejected() {
    let with_tablet = add(&roster(), &mac(), &tablet());
    let remaining = without(&with_tablet, &tablet());
    assert_eq!(
        verify(&record(&with_tablet), &remaining.head()),
        Err(Error::RosterNotTrusted)
    );
    assert!(verify(&record(&remaining), &with_tablet.head()).is_ok());
}

#[test]
fn entries_cannot_be_left_out_reordered_or_edited() {
    let full = add(&roster(), &mac(), &tablet());
    let original = entries(&record(&full));
    assert!(verify(&from_entries(&original), &full.head()).is_ok());

    let mut without = original.clone();
    without.remove(1);
    let mut swapped = original.clone();
    swapped.swap(1, 2);
    let mut repeated = original.clone();
    repeated.push(original[2].clone());
    for changed in [without, swapped, repeated] {
        assert!(verify(&from_entries(&changed), &new_roster().head()).is_err());
    }
    let body = record(&full).body.unwrap();
    for changed in flips(&body) {
        let changed = RecordContent {
            body: Some(changed),
            ..record(&full)
        };
        assert!(verify(&changed, &new_roster().head()).is_err());
    }
    for len in 0..body.len() {
        let cut = RecordContent {
            body: Some(body[..len].to_vec()),
            ..record(&full)
        };
        assert!(verify(&cut, &new_roster().head()).is_err());
    }
}

#[test]
fn a_roster_from_another_account_is_rejected() {
    let elsewhere = AccountId::from_bytes(range(1));
    assert_eq!(
        VerifiedRoster::verify(&record(&roster()), elsewhere, &roster().head()),
        Err(Error::BadSignature)
    );
}

#[test]
fn a_removed_device_can_change_nothing_and_never_returns() {
    let after = without(&roster(), &phone());
    assert_eq!(
        after.with_recovery(&phone(), other_recovery().recipient(), NOW),
        Err(Error::InvalidRoster)
    );
    let waiting = pairing::NewMac::start(&phone(), NOW, &mut TestRng::new(1));
    let again = pairing::ScannedMac::scan(&waiting.code(), &mac(), NOW)
        .unwrap()
        .approve(&account_key(), &after, &mac(), NOW, &mut TestRng::new(2));
    assert_eq!(again, Err(Error::InvalidRoster));
}

#[test]
fn a_swapped_recovery_recipient_is_rejected() {
    // Replace the recovery recipient bytes with a different recovery key.
    let genuine = record(&roster());
    let theirs = VerifiedRoster::create(account(), &mac(), other_recovery().recipient(), NOW);
    let mut swapped = entries(&genuine);
    let value = 27 + 64..27 + 64 + 96;
    let foreign = entries(&record(&theirs))[0][value.clone()].to_vec();
    swapped[0][value].copy_from_slice(&foreign);
    assert_eq!(
        verify(&from_entries(&swapped), &roster().head()),
        Err(Error::BadSignature)
    );
    // A recovery key replacement signed by a non-member is rejected.
    assert_eq!(
        roster().with_recovery(&stranger(), other_recovery().recipient(), NOW),
        Err(Error::InvalidRoster)
    );
}

#[test]
fn a_device_removes_neither_itself_nor_one_that_is_not_there() {
    let roster = roster();
    assert_eq!(
        roster.without(&mac(), &[mac().id()], NOW),
        Err(Error::InvalidRoster)
    );
    for gone in [vec![stranger().id()], vec![phone().id(), stranger().id()]] {
        assert_eq!(roster.without(&mac(), &gone, NOW), Err(Error::NotInRoster));
    }
    assert_eq!(
        roster.without(&stranger(), &[phone().id()], NOW),
        Err(Error::InvalidRoster)
    );
}

#[test]
fn the_recovery_key_is_known_to_whoever_used_or_set_the_present_one() {
    let knowing = |roster: &VerifiedRoster| -> Vec<DeviceId> {
        let devices = ids(roster.devices()).into_iter();
        devices
            .filter(|id| roster.recovery_key_known_to(*id))
            .collect()
    };
    // The account creator is not counted for the initial recovery key.
    assert_eq!(knowing(&roster()), []);

    let joined = join(&roster(), &recovery_key(), &tablet());
    assert_eq!(knowing(&joined), [tablet().id()]);
    // Devices added by a recovered device do not inherit recovery-key knowledge.
    let joined = add(&joined, &tablet(), &stranger());
    assert_eq!(knowing(&joined), [tablet().id()]);

    let replaced = joined
        .with_recovery(&phone(), other_recovery().recipient(), NOW)
        .unwrap();
    assert_eq!(knowing(&replaced), [phone().id()]);
    // Subsequent unrelated entries do not clear recovery-key knowledge.
    let replaced = replaced.with_name(&mac(), "Mac", NOW).unwrap();
    let last = device(668);
    let replaced = join(&replaced, &other_recovery(), &last);
    assert_eq!(knowing(&replaced), [phone().id(), last.id()]);
}

#[test]
fn a_rotated_key_is_not_released_with_another_roster() {
    let known = add(&roster(), &mac(), &tablet());
    let remaining = without(&known, &tablet());
    let rotation = Rotation::start(&account_key(), remaining, &mut TestRng::new(1)).unwrap();
    let sealed = rotation
        .seal_to_devices(&mac(), &mut TestRng::new(2))
        .unwrap();
    let received = sealed[1]
        .1
        .open_rotated(&account_key(), &known, &phone())
        .unwrap();
    assert!(received.finish(&record(rotation.remaining())).is_ok());
    // Both the pre-removal roster and a forked roster with an entry from the tablet fail verification.
    let hijacked = known.with_name(&tablet(), "Mac", NOW).unwrap();
    for roster in [&known, &hijacked] {
        assert_eq!(
            received.finish(&record(roster)),
            Err(Error::RosterNotTrusted)
        );
    }
}

#[test]
fn recovery_joins_the_roster_and_other_devices_accept_it() {
    let wrapped = new_roster()
        .wrap_for_recovery(&account_key(), &mut TestRng::new(1))
        .unwrap();
    let recovered = recovery_key().unwrap(account(), &wrapped).unwrap();
    // The roster may have advanced since the backup copy was wrapped.
    let (key, joined) = recovered
        .finish(&record(&roster()), &recovery_key(), &tablet(), NOW)
        .unwrap();
    assert!(key == account_key());
    let seen = verify(&record(&joined), &roster().head()).unwrap();
    assert_eq!(
        seen.find(tablet().id()).unwrap().added_by,
        AddedBy::RecoveryKey
    );
}

#[test]
fn recovery_refuses_a_roster_that_is_not_the_users() {
    let wrapped = roster()
        .wrap_for_recovery(&account_key(), &mut TestRng::new(1))
        .unwrap();
    let recovered = recovery_key().unwrap(account(), &wrapped).unwrap();
    let theirs = VerifiedRoster::create(account(), &stranger(), recovery_key().recipient(), NOW);
    let replaced = roster()
        .with_recovery(&mac(), other_recovery().recipient(), NOW)
        .unwrap();
    // Reject an unrelated roster, a roster older than the backup pin, and a roster with a different recovery key.
    for roster in [theirs, new_roster(), replaced] {
        let result = recovered.finish(&record(&roster), &recovery_key(), &tablet(), NOW);
        assert_eq!(result, Err(Error::RosterNotTrusted));
    }
}

#[test]
fn a_name_that_is_too_long_is_refused() {
    let longest = "n".repeat(MAX_DEVICE_NAME_LEN);
    assert!(roster().with_name(&mac(), &longest, NOW).is_ok());
    assert_eq!(
        roster().with_name(&mac(), &(longest + "n"), NOW),
        Err(Error::TooLong)
    );
}

/// `device` joins using the recovery key.
fn join(roster: &VerifiedRoster, key: &RecoveryKey, device: &DeviceKeys) -> VerifiedRoster {
    let wrapped = roster
        .wrap_for_recovery(&account_key(), &mut TestRng::new(1))
        .unwrap();
    key.unwrap(account(), &wrapped)
        .unwrap()
        .finish(&record(roster), key, device, NOW)
        .unwrap()
        .1
}

fn device(seed: u64) -> DeviceKeys {
    DeviceKeys::generate(&mut TestRng::new(seed))
}

#[test]
fn a_replaced_recovery_key_can_never_return() {
    let changed = roster()
        .with_recovery(&mac(), other_recovery().recipient(), NOW)
        .unwrap();
    for old in [recovery_key(), other_recovery()] {
        assert_eq!(
            changed.with_recovery(&phone(), old.recipient(), NOW),
            Err(Error::InvalidRoster)
        );
    }
}

#[test]
fn a_rotation_with_a_new_recovery_key_shuts_the_old_one_out() {
    let new = other_recovery();
    let remaining = without(&roster(), &phone())
        .with_recovery(&mac(), new.recipient(), NOW)
        .unwrap();
    let rotation = Rotation::start(&account_key(), remaining, &mut TestRng::new(1)).unwrap();
    let wrapped = rotation.wrap_for_recovery(&mut TestRng::new(2)).unwrap();
    assert!(new.unwrap(account(), &wrapped).is_ok());
    assert!(recovery_key().unwrap(account(), &wrapped).is_err());
}

/// Appends rename entries from the phone until the size limit is reached (largest names first,
/// then smaller).
fn fill_with_names(mut log: VerifiedRoster) -> VerifiedRoster {
    for len in [MAX_DEVICE_NAME_LEN, 16, 0] {
        loop {
            match log.with_name(&phone(), &"n".repeat(len), NOW) {
                Ok(next) => log = next,
                Err(error) => {
                    assert_eq!(error, Error::RosterFull);
                    break;
                }
            }
        }
    }
    log
}

/// Adds devices from the phone until the membership or size limit is reached, returning the
/// added devices.
fn fill_with_devices(mut log: VerifiedRoster) -> (VerifiedRoster, Vec<DeviceKeys>) {
    let mut added = Vec::new();
    loop {
        let next = device(1000 + added.len() as u64);
        let waiting = pairing::NewMac::start(&next, NOW, &mut TestRng::new(70));
        let approved = pairing::ScannedMac::scan(&waiting.code(), &phone(), NOW)
            .unwrap()
            .approve(&account_key(), &log, &phone(), NOW, &mut TestRng::new(71));
        match approved {
            Ok(approved) => log = approved.roster,
            Err(error) => {
                assert_eq!(error, Error::RosterFull);
                return (log, added);
            }
        }
        added.push(next);
    }
}

#[test]
fn a_device_that_fills_the_roster_still_gets_removed() {
    let known = roster().head();
    let (log, accomplices) = fill_with_devices(roster());
    let mut log = fill_with_names(log);
    // Recovery key replacements have a higher size limit.
    let mut seeds = 10_000..;
    let mut next_key = || RecoveryKey::generate(&mut TestRng::new(seeds.next().unwrap()));
    while let Ok(next) = log.with_recovery(&phone(), next_key().recipient(), NOW) {
        log = next;
    }
    // Even at the limit, single-device removals followed by a recovery key replacement remain
    // permitted; exhaust all but one accomplice.
    for accomplice in &accomplices[1..] {
        log = log
            .without(&phone(), &[accomplice.id()], NOW)
            .unwrap()
            .with_recovery(&phone(), next_key().recipient(), NOW)
            .unwrap();
        let more = log.with_recovery(&phone(), next_key().recipient(), NOW);
        assert_eq!(more, Err(Error::RosterFull));
    }

    // The Mac verifies the filled log and still has room to remove both remaining attackers.
    let log = verify(&record(&log), &known).unwrap();
    let remaining = log
        .without(&mac(), &[phone().id(), accomplices[0].id()], NOW)
        .unwrap()
        .with_recovery(&mac(), next_key().recipient(), NOW)
        .unwrap();
    let rotation = Rotation::start(&account_key(), remaining, &mut TestRng::new(1)).unwrap();
    let sealed = rotation.roster(1, &mut TestRng::new(2)).unwrap().sealed;
    assert!(sealed.len() <= MAX_SEALED_RECORD_LEN, "{}", sealed.len());
    let after = verify(&record(rotation.remaining()), &known).unwrap();
    assert_eq!(ids(after.devices()), [mac().id()]);
}

#[test]
fn a_device_that_fills_the_roster_cannot_keep_the_user_from_recovering() {
    let (log, accomplices) = fill_with_devices(roster());
    let mut log = fill_with_names(log);
    // A malicious member can remove at most as many devices as it added.
    for accomplice in &accomplices[1..] {
        log = log.without(&phone(), &[accomplice.id()], NOW).unwrap();
    }
    let new = device(668);
    let recovered = join(&log, &recovery_key(), &new);
    assert!(recovered.without(&new, &[phone().id()], NOW).is_ok());

    // Filling the regular member limit still leaves reserved slots for recovery joins.
    let (crowded, _) = fill_with_devices(roster());
    assert!(
        join(&crowded, &recovery_key(), &new)
            .find(new.id())
            .is_some()
    );
}
