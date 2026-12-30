//! What the server, a removed device, or both can try with the roster.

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

fn verify(roster: &RecordContent, trusted: &[RosterPin]) -> Result<VerifiedRoster> {
    VerifiedRoster::verify(roster, account(), trusted)
}

/// One entry's bytes: time 8, signer 16, tag 1, length 2, value, signature 64.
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
    let verified = verify(&record(&grown), &[first.head(), grown.head()]).unwrap();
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
fn nothing_is_trusted_without_a_pin() {
    assert_eq!(
        verify(&record(&roster()), &[]),
        Err(Error::RosterNotTrusted)
    );
}

#[test]
fn a_device_the_server_inserts_is_rejected() {
    // Someone who has the record key but isn't in the account writes an entry for itself.
    // It signs correctly, in another account's log, and splices the entry in.
    let theirs = VerifiedRoster::create(account(), &stranger(), recovery_key().recipient(), NOW);
    let theirs = add(&theirs, &stranger(), &tablet());
    let mut spliced = entries(&record(&roster()));
    spliced.push(entries(&record(&theirs))[1].clone());
    assert_eq!(
        verify(&from_entries(&spliced), &[roster().head()]),
        Err(Error::InvalidRoster)
    );
    // Claiming that the Mac signed it doesn't help.
    let last = spliced.last_mut().unwrap();
    last[8..24].copy_from_slice(mac().id().as_bytes());
    assert_eq!(
        verify(&from_entries(&spliced), &[roster().head()]),
        Err(Error::BadSignature)
    );
}

#[test]
fn a_whole_roster_made_by_the_server_is_rejected() {
    let theirs = VerifiedRoster::create(account(), &stranger(), recovery_key().recipient(), NOW);
    let theirs = add(&theirs, &stranger(), &phone());
    assert_eq!(
        verify(&record(&theirs), &[roster().head()]),
        Err(Error::RosterNotTrusted)
    );
}

#[test]
fn a_replayed_older_roster_is_rejected() {
    let with_tablet = add(&roster(), &mac(), &tablet());
    let remaining = confirm_removal(&with_tablet, tablet().id(), &with_tablet.head());
    let rotation = Rotation::start(&account_key(), remaining, &mut TestRng::new(1)).unwrap();
    let pin = rotation.remaining().head();
    assert_eq!(
        verify(&record(&with_tablet), &[pin]),
        Err(Error::RosterNotTrusted)
    );
    assert!(verify(&record(rotation.remaining()), &[pin, with_tablet.head()]).is_ok());
}

#[test]
fn entries_cannot_be_left_out_reordered_or_edited() {
    let full = add(&roster(), &mac(), &tablet());
    let original = entries(&record(&full));
    assert!(verify(&from_entries(&original), &[full.head()]).is_ok());

    let mut without = original.clone();
    without.remove(1);
    let mut swapped = original.clone();
    swapped.swap(1, 2);
    let mut repeated = original.clone();
    repeated.push(original[2].clone());
    for changed in [without, swapped, repeated] {
        assert!(verify(&from_entries(&changed), &[new_roster().head()]).is_err());
    }
    let body = record(&full).body.unwrap();
    for changed in flips(&body) {
        let changed = RecordContent {
            body: Some(changed),
            ..record(&full)
        };
        assert!(verify(&changed, &[new_roster().head()]).is_err());
    }
    for len in 0..body.len() {
        let cut = RecordContent {
            body: Some(body[..len].to_vec()),
            ..record(&full)
        };
        assert!(verify(&cut, &[new_roster().head()]).is_err());
    }
}

#[test]
fn a_roster_from_another_account_is_rejected() {
    let elsewhere = AccountId::from_bytes(range(1));
    assert_eq!(
        VerifiedRoster::verify(&record(&roster()), elsewhere, &[roster().head()]),
        Err(Error::BadSignature)
    );
}

#[test]
fn a_removed_device_can_change_nothing_and_never_returns() {
    let remaining = confirm_removal(&roster(), phone().id(), &roster().head());
    let rotation = Rotation::start(&account_key(), remaining, &mut TestRng::new(1)).unwrap();
    let after = rotation.remaining();
    assert_eq!(
        after.with_recovery(&phone(), other_recovery().recipient(), NOW),
        Err(Error::InvalidRoster)
    );
    let waiting = pairing::NewMac::start(&phone(), NOW, &mut TestRng::new(1));
    let again = pairing::ScannedMac::scan(&waiting.code(), &mac(), NOW)
        .unwrap()
        .approve(&account_key(), after, &mac(), NOW, &mut TestRng::new(2));
    assert_eq!(again, Err(Error::InvalidRoster));
}

#[test]
fn a_swapped_recovery_recipient_is_rejected() {
    // Put the bytes of another recovery key where the real one is.
    let genuine = record(&roster());
    let theirs = VerifiedRoster::create(account(), &mac(), other_recovery().recipient(), NOW);
    let mut swapped = entries(&genuine);
    let value = 27 + 64..27 + 64 + 96;
    let foreign = entries(&record(&theirs))[0][value.clone()].to_vec();
    swapped[0][value].copy_from_slice(&foreign);
    assert_eq!(
        verify(&from_entries(&swapped), &[roster().head()]),
        Err(Error::BadSignature)
    );
    // The same change, signed by a device that isn't in the roster.
    assert_eq!(
        roster().with_recovery(&stranger(), other_recovery().recipient(), NOW),
        Err(Error::InvalidRoster)
    );
}

#[test]
fn a_device_added_by_the_removed_one_just_before_does_not_get_the_new_key() {
    let reviewed = roster().head();
    // The phone is stolen. It adds an accomplice, which adds another.
    let hostile = add(&roster(), &phone(), &tablet());
    let hostile = add(&hostile, &tablet(), &stranger());

    let plan = hostile
        .plan_removal(mac().id(), &[phone().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_eq!(
        ids(plan.removed()),
        [phone().id(), tablet().id(), stranger().id()]
    );
    let confirmed = ready(plan.confirm(&[mac().id()], &mac(), NOW).unwrap());
    let rotation = Rotation::start(&account_key(), confirmed, &mut TestRng::new(1)).unwrap();
    let sealed = rotation
        .seal_to_devices(&mac(), &mut TestRng::new(2))
        .unwrap();
    assert_eq!(sealed.len(), 1);
    assert_eq!(sealed[0].0, mac().id());
}

#[test]
fn a_device_the_user_had_already_seen_stays_whoever_added_it() {
    let seen = add(&roster(), &phone(), &tablet());
    let plan = seen
        .plan_removal(mac().id(), &[phone().id()], &seen.head())
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id(), tablet().id()]);
}

#[test]
fn a_recovery_key_set_by_the_removed_device_must_be_replaced() {
    let reviewed = roster().head();
    let hostile = roster()
        .with_recovery(&phone(), other_recovery().recipient(), NOW)
        .unwrap();
    // Someone joins with it, too.
    let hostile = join(&hostile, &other_recovery(), &tablet());

    let plan = hostile
        .plan_removal(mac().id(), &[phone().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_eq!(ids(plan.removed()), [phone().id(), tablet().id()]);
    assert!(plan.in_doubt().is_empty());
    assert_must_replace(plan, &[(&phone(), Some(Untrusted::BeingRemoved))]);
}

#[test]
fn a_recovery_key_the_user_changed_themselves_is_kept() {
    let changed = roster()
        .with_recovery(&mac(), other_recovery().recipient(), NOW)
        .unwrap();
    let plan = changed
        .plan_removal(mac().id(), &[phone().id()], &roster().head())
        .unwrap();
    assert!(plan.recovery_key_is_new());
    assert_eq!(changes(&plan), [(mac().id(), None)]);
    assert_backup_opens_with(&rotate(plan), &other_recovery(), &[recovery_key()]);
}

#[test]
fn a_removal_needs_exactly_the_list_the_user_confirmed() {
    let full = add(&roster(), &mac(), &tablet());
    let plan = || {
        full.plan_removal(mac().id(), &[phone().id()], &full.head())
            .unwrap()
    };
    let (mac_id, tablet_id) = (mac().id(), tablet().id());
    assert!(plan().confirm(&[tablet_id, mac_id], &mac(), NOW).is_ok());
    for wrong in [
        vec![],
        vec![mac_id],
        vec![mac_id, tablet_id, phone().id()],
        vec![mac_id, stranger().id()],
    ] {
        let refused = plan().confirm(&wrong, &mac(), NOW);
        assert_eq!(refused.err(), Some(Error::NotInRoster));
    }
    let by_another = plan().confirm(&[mac_id, tablet_id], &tablet(), NOW);
    assert_eq!(by_another.err(), Some(Error::NotInRoster));
}

#[test]
fn a_removal_is_not_planned_from_a_rolled_back_or_senseless_state() {
    let old = roster();
    let newer = add(&old, &mac(), &tablet());
    let plan = |roster: &VerifiedRoster, remove: &[DeviceId], reviewed: &RosterPin| {
        roster.plan_removal(mac().id(), remove, reviewed).err()
    };
    assert_eq!(
        plan(&old, &[phone().id()], &newer.head()),
        Some(Error::RosterNotTrusted)
    );
    let head = newer.head();
    for remove in [vec![mac().id()], vec![stranger().id()]] {
        assert_eq!(plan(&newer, &remove, &head), Some(Error::NotInRoster));
    }
}

#[test]
fn a_rotated_key_is_not_released_with_another_roster() {
    let known = add(&roster(), &mac(), &tablet());
    let remaining = confirm_removal(&known, tablet().id(), &known.head());
    let rotation = Rotation::start(&account_key(), remaining, &mut TestRng::new(1)).unwrap();
    let sealed = rotation
        .seal_to_devices(&mac(), &mut TestRng::new(2))
        .unwrap();
    let received = sealed[1]
        .1
        .open_rotated(&account_key(), &known, &phone())
        .unwrap();
    assert!(received.finish(&record(rotation.remaining())).is_ok());
    // The roster from before the removal, and one where the tablet acted instead.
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
    // The roster may have grown since the copy was made.
    let (key, joined) = recovered
        .finish(&record(&roster()), &recovery_key(), &tablet(), NOW)
        .unwrap();
    assert!(key == account_key());
    let seen = verify(&record(&joined), &[roster().head()]).unwrap();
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
    // A stranger's, one from before the copy was made, and one whose recovery key is another.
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

/// `remover` removes `device`, trusting everything in the roster, as a hostile or unaware
/// device would.
fn removed_by(
    roster: &VerifiedRoster,
    remover: &DeviceKeys,
    device: &DeviceKeys,
) -> VerifiedRoster {
    let plan = roster
        .plan_removal(remover.id(), &[device.id()], &roster.head())
        .unwrap();
    let kept = ids(plan.remaining());
    let confirmed = ready(plan.confirm(&kept, remover, NOW).unwrap());
    Rotation::start(&account_key(), confirmed, &mut TestRng::new(80))
        .unwrap()
        .remaining()
        .clone()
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

/// Who changed the recovery key and why they aren't trusted.
fn changes(plan: &RemovalPlan) -> Vec<(DeviceId, Option<Untrusted>)> {
    plan.recovery_changes()
        .iter()
        .map(|change| (change.changed_by, change.untrusted))
        .collect()
}

/// Checks that a plan of the Mac's explains itself with `expected`, can't bring back an old
/// recovery key, and makes the backup copy for the new one only.
fn assert_must_replace(plan: RemovalPlan, expected: &[(&DeviceKeys, Option<Untrusted>)]) {
    assert_must_replace_with(plan, expected, &[recovery_key(), other_recovery()]);
}

/// The same, for an account that has had the recovery keys `old`.
fn assert_must_replace_with(
    plan: RemovalPlan,
    expected: &[(&DeviceKeys, Option<Untrusted>)],
    old: &[RecoveryKey],
) {
    let expected: Vec<_> = expected.iter().map(|(by, why)| (by.id(), *why)).collect();
    assert_eq!(changes(&plan), expected);
    assert!(plan.needs_new_recovery_key());
    assert!(!plan.recovery_key_is_new());
    let kept = ids(plan.remaining());
    let Confirmed::NeedsRecoveryKey(removal) = plan.confirm(&kept, &mac(), NOW).unwrap() else {
        panic!("the plan kept a recovery key");
    };
    for old in old {
        let refused = removal.clone().with_recovery_key(old, &mac(), NOW);
        assert_eq!(refused.err(), Some(Error::InvalidRoster));
    }
    let new = RecoveryKey::generate(&mut TestRng::new(700));
    let confirmed = removal.with_recovery_key(&new, &mac(), NOW).unwrap();
    let rotation = Rotation::start(&account_key(), confirmed, &mut TestRng::new(81)).unwrap();
    assert_eq!(ids(rotation.remaining().devices()), kept);
    assert!(*rotation.remaining().recovery() == new.recipient());
    assert_backup_opens_with(&rotation, &new, old);
}

/// Confirms a plan of the Mac's that keeps the recovery key, and returns the rotation.
fn rotate(plan: RemovalPlan) -> Rotation {
    let kept = ids(plan.remaining());
    let confirmed = ready(plan.confirm(&kept, &mac(), NOW).unwrap());
    Rotation::start(&account_key(), confirmed, &mut TestRng::new(81)).unwrap()
}

fn assert_backup_opens_with(rotation: &Rotation, good: &RecoveryKey, bad: &[RecoveryKey]) {
    let wrapped = rotation.wrap_for_recovery(&mut TestRng::new(82)).unwrap();
    assert!(good.unwrap(account(), &wrapped).is_ok());
    for bad in bad {
        assert!(bad.unwrap(account(), &wrapped).is_err());
    }
}

#[test]
fn a_leaked_recovery_key_does_not_come_back_when_its_replacer_was_removed() {
    // The user replaces a leaked recovery key on the phone. The stolen tablet then removes
    // the phone, hoping that the phone's change will be undone.
    let start = add(&roster(), &mac(), &tablet());
    let reviewed = start.head();
    let changed = start
        .with_recovery(&phone(), other_recovery().recipient(), NOW)
        .unwrap();
    let hostile = removed_by(&changed, &tablet(), &phone());

    let plan = hostile
        .plan_removal(mac().id(), &[tablet().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_eq!(plan.wrongly_removed()[0].device.keys, *phone().public());
    assert_must_replace(plan, &[(&phone(), Some(Untrusted::WronglyRemoved))]);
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
fn a_planted_recovery_key_must_be_replaced_after_an_accomplice_removed_the_planter() {
    let reviewed = roster().head();
    let hostile = roster()
        .with_recovery(&phone(), other_recovery().recipient(), NOW)
        .unwrap();
    let hostile = add(&hostile, &phone(), &tablet());
    let hostile = removed_by(&hostile, &tablet(), &phone());

    let plan = hostile
        .plan_removal(mac().id(), &[tablet().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_must_replace(plan, &[(&phone(), Some(Untrusted::WronglyRemoved))]);
}

#[test]
fn a_planted_recovery_key_must_be_replaced_after_an_honest_device_removed_the_planter() {
    let start = add(&roster(), &mac(), &tablet());
    let start = add(&start, &mac(), &stranger());
    let reviewed = start.head();
    let planted = start
        .with_recovery(&phone(), other_recovery().recipient(), NOW)
        .unwrap();
    // The tablet removes the phone without noticing the key.
    let after = removed_by(&planted, &tablet(), &phone());

    // Later the Mac removes a device that had nothing to do with it.
    let plan = after
        .plan_removal(mac().id(), &[stranger().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id(), tablet().id()]);
    // The tablet is still trusted, so what it removed is not in question.
    assert!(plan.wrongly_removed().is_empty());
    assert_must_replace(plan, &[(&phone(), Some(Untrusted::RemovedEarlier))]);
}

#[test]
fn a_recovery_key_set_by_a_device_brought_in_must_be_replaced() {
    let start = add(&roster(), &mac(), &tablet());
    let hostile = add(&start, &phone(), &stranger())
        .with_recovery(&stranger(), other_recovery().recipient(), NOW)
        .unwrap();
    let plan = hostile
        .plan_removal(mac().id(), &[phone().id()], &start.head())
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id(), tablet().id()]);
    assert_must_replace(plan, &[(&stranger(), Some(Untrusted::BroughtIn))]);
}

#[test]
fn devices_brought_in_by_a_wrongly_removed_one_are_in_doubt() {
    let start = add(&roster(), &mac(), &tablet());
    let reviewed = start.head();
    let (added, second) = (device(668), device(669));
    let hostile = add(&start, &phone(), &added);
    let hostile = add(&hostile, &added, &second);
    let hostile = removed_by(&hostile, &tablet(), &phone());

    let plan = hostile
        .plan_removal(mac().id(), &[tablet().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_eq!(
        ids(plan.removed()),
        [tablet().id(), added.id(), second.id()]
    );
    assert_eq!(ids(plan.in_doubt()), [added.id(), second.id()]);
    assert_eq!(plan.wrongly_removed().len(), 1);

    // Asking for one of them to go settles the doubt about it and the one it added.
    let plan = hostile
        .plan_removal(mac().id(), &[added.id(), tablet().id()], &reviewed)
        .unwrap();
    assert!(plan.in_doubt().is_empty());
}

#[test]
fn a_device_that_added_its_own_remover_is_in_doubt_and_so_is_the_remover() {
    // Each accounts for the other: the phone is out because of the accomplice, which is
    // untrusted because of the phone. The Mac is removing neither.
    let start = add(&roster(), &mac(), &tablet());
    let accomplice = device(668);
    let hostile = add(&start, &phone(), &accomplice);
    let hostile = removed_by(&hostile, &accomplice, &phone());
    let plan = hostile
        .plan_removal(mac().id(), &[tablet().id()], &start.head())
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_eq!(ids(plan.in_doubt()), [accomplice.id()]);
    assert_eq!(plan.wrongly_removed().len(), 1);
    assert_eq!(plan.wrongly_removed()[0].removed_by, accomplice.id());
}

#[test]
fn a_chain_of_removals_is_judged_from_its_trusted_end() {
    // The phone removed the tablet, then the stranger the phone.
    let start = add(&add(&roster(), &mac(), &tablet()), &mac(), &stranger());
    let last = device(668);
    let start = add(&start, &mac(), &last);
    let (by_tablet, by_phone, by_stranger) = (device(671), device(672), device(673));
    let log = add(&start, &tablet(), &by_tablet);
    let log = add(&log, &phone(), &by_phone);
    let log = add(&log, &stranger(), &by_stranger);
    let log = removed_by(&log, &phone(), &tablet());
    let log = removed_by(&log, &stranger(), &phone());
    let wrongly = |plan: &RemovalPlan| -> Vec<DeviceId> {
        let dropped = plan.wrongly_removed().iter();
        dropped.map(|dropped| dropped.device.keys.id()).collect()
    };

    // With the stranger trusted, the phone was removed honestly, and the tablet wrongly.
    let plan = log
        .plan_removal(mac().id(), &[last.id()], &start.head())
        .unwrap();
    assert_eq!(
        ids(plan.remaining()),
        [mac().id(), stranger().id(), by_stranger.id()]
    );
    assert_eq!(wrongly(&plan), [tablet().id()]);
    assert_eq!(ids(plan.in_doubt()), [by_tablet.id()]);

    // With the stranger removed, nobody trusted vouches for either removal.
    let plan = log
        .plan_removal(mac().id(), &[stranger().id()], &start.head())
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id(), last.id()]);
    assert_eq!(wrongly(&plan), [tablet().id(), phone().id()]);
    assert_eq!(ids(plan.in_doubt()), [by_tablet.id(), by_phone.id()]);

    // With a trusted removal at the end of the chain, the same but for the stranger's part.
    let log = removed_by(&log, &mac(), &stranger());
    let plan = log
        .plan_removal(mac().id(), &[last.id()], &start.head())
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_eq!(wrongly(&plan), [tablet().id(), phone().id()]);
    assert_eq!(ids(plan.in_doubt()), [by_tablet.id(), by_phone.id()]);
}

#[test]
fn the_order_of_independent_entries_does_not_change_the_plan() {
    let extra = device(668);
    let start = add(&add(&roster(), &mac(), &tablet()), &mac(), &stranger());
    let start = add(&start, &mac(), &extra);
    let (by_tablet, by_phone, by_stranger) = (device(671), device(672), device(673));
    type Step<'a> = Box<dyn Fn(&VerifiedRoster) -> VerifiedRoster + 'a>;
    let steps: [Step; 4] = [
        Box::new(|log| add(log, &tablet(), &by_tablet)),
        Box::new(|log| add(log, &phone(), &by_phone)),
        Box::new(|log| add(log, &stranger(), &by_stranger)),
        Box::new(|log| {
            log.with_recovery(&extra, other_recovery().recipient(), NOW)
                .unwrap()
        }),
    ];
    let sorted = |mut ids: Vec<DeviceId>| {
        ids.sort_by_key(|id| *id.as_bytes());
        ids
    };
    let mut plans = Vec::new();
    for order in 0..4usize.pow(4) {
        let order: Vec<usize> = (0..4).map(|place| order / 4usize.pow(place) % 4).collect();
        if (0..4).any(|step| !order.contains(&step)) {
            continue;
        }
        let log = order
            .iter()
            .fold(start.clone(), |log, step| steps[*step](&log));
        // Whether the tablet or the extra device goes first makes no difference either.
        for tablet_first in [true, false] {
            let log = if tablet_first {
                let log = removed_by(&log, &phone(), &tablet());
                removed_by(&log, &phone(), &extra)
            } else {
                let log = removed_by(&log, &phone(), &extra);
                removed_by(&log, &phone(), &tablet())
            };
            for remove in [
                [phone().id(), stranger().id()],
                [stranger().id(), phone().id()],
            ] {
                let plan = log
                    .plan_removal(mac().id(), &remove, &start.head())
                    .unwrap();
                let wrongly = plan.wrongly_removed().iter();
                plans.push((
                    ids(plan.remaining()),
                    sorted(ids(plan.removed())),
                    ids(plan.in_doubt()),
                    sorted(wrongly.map(|dropped| dropped.device.keys.id()).collect()),
                    changes(&plan),
                ));
            }
        }
    }
    assert_eq!(plans.len(), 24 * 4);
    assert!(plans.iter().all(|plan| *plan == plans[0]));
    let (remaining, _, in_doubt, wrongly, changes) = &plans[0];
    assert_eq!(*remaining, [mac().id()]);
    assert_eq!(*in_doubt, [by_tablet.id()]);
    assert_eq!(*wrongly, sorted(vec![tablet().id(), extra.id()]));
    assert_eq!(*changes, [(extra.id(), Some(Untrusted::WronglyRemoved))]);
}

#[test]
fn devices_brought_in_by_one_that_was_removed_earlier_go_too() {
    let start = add(&roster(), &mac(), &tablet());
    let reviewed = start.head();
    let accomplice = DeviceKeys::generate(&mut TestRng::new(668));
    let second = DeviceKeys::generate(&mut TestRng::new(669));
    let hostile = add(&start, &phone(), &accomplice);
    let hostile = add(&hostile, &accomplice, &second);
    let after = removed_by(&hostile, &mac(), &phone());
    assert!(after.find(second.id()).is_some());

    let plan = after
        .plan_removal(mac().id(), &[tablet().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_eq!(
        ids(plan.removed()),
        [tablet().id(), accomplice.id(), second.id()]
    );
    let sealed = rotate(plan)
        .seal_to_devices(&mac(), &mut TestRng::new(1))
        .unwrap();
    assert_eq!(sealed.len(), 1);
}

#[test]
fn what_a_removed_device_did_before_the_review_is_kept() {
    let seen = roster()
        .with_recovery(&phone(), other_recovery().recipient(), NOW)
        .unwrap();
    let seen = add(&seen, &phone(), &tablet());
    let seen = add(&seen, &mac(), &stranger());
    let reviewed = seen.head();
    let after = removed_by(&seen, &mac(), &phone());

    let plan = after
        .plan_removal(mac().id(), &[stranger().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id(), tablet().id()]);
    assert!(!plan.needs_new_recovery_key());
    assert!(!plan.recovery_key_is_new());
    assert!(plan.recovery_changes().is_empty());
    assert_backup_opens_with(&rotate(plan), &other_recovery(), &[recovery_key()]);
}

#[test]
fn a_device_dropped_by_a_distrusted_one_is_reported_and_stays_out() {
    let start = add(&roster(), &mac(), &tablet())
        .with_name(&tablet(), "My iPad", NOW)
        .unwrap();
    let reviewed = start.head();
    let accomplice = DeviceKeys::generate(&mut TestRng::new(668));
    let hostile = add(&start, &phone(), &accomplice);
    let hostile = removed_by(&hostile, &phone(), &tablet());
    // One it brought in itself is nobody the user would miss.
    let hostile = removed_by(&hostile, &phone(), &accomplice);

    let plan = hostile
        .plan_removal(mac().id(), &[phone().id()], &reviewed)
        .unwrap();
    let [dropped] = plan.wrongly_removed() else {
        panic!("expected one device, got {:?}", plan.wrongly_removed());
    };
    assert_eq!(dropped.device.keys, *tablet().public());
    assert_eq!(dropped.device.name, "My iPad");
    assert_eq!(dropped.removed_by, phone().id());
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    let rotation = rotate(plan);
    assert!(rotation.remaining().find(tablet().id()).is_none());
    assert!(rotation.remaining().find_removed(tablet().id()).is_some());
}

#[test]
fn one_untrusted_change_of_the_recovery_key_is_enough_to_replace_it() {
    let third = RecoveryKey::generate(&mut TestRng::new(670));
    let start = add(&roster(), &mac(), &tablet());
    // Whichever of the two came last.
    for (first, second) in [(tablet(), phone()), (phone(), tablet())] {
        let changed = start
            .with_recovery(&first, other_recovery().recipient(), NOW)
            .unwrap()
            .with_recovery(&second, third.recipient(), NOW + 1)
            .unwrap();
        let plan = changed
            .plan_removal(mac().id(), &[phone().id()], &start.head())
            .unwrap();
        assert_eq!(plan.recovery_changes()[1].changed_at, NOW + 1);
        let why =
            |device: &DeviceKeys| (device.id() == phone().id()).then_some(Untrusted::BeingRemoved);
        assert_must_replace(plan, &[(&first, why(&first)), (&second, why(&second))]);
    }
}

#[test]
fn the_keys_can_be_replaced_with_nobody_to_remove() {
    let known = roster();
    let plan = known.plan_removal(mac().id(), &[], &known.head()).unwrap();
    assert!(plan.needs_new_recovery_key());
    assert_eq!(ids(plan.remaining()), [mac().id(), phone().id()]);
    assert!(plan.removed().is_empty());
    let unconfirmed = plan.clone().confirm(&[mac().id()], &mac(), NOW);
    assert_eq!(unconfirmed.err(), Some(Error::NotInRoster));

    // A device that isn't in the roster may have got the account key with the recovery key.
    let kept = ids(plan.remaining());
    let Confirmed::NeedsRecoveryKey(removal) = plan.confirm(&kept, &mac(), NOW).unwrap() else {
        panic!("the plan kept a recovery key that others may know");
    };
    let new = other_recovery();
    let confirmed = removal.with_recovery_key(&new, &mac(), NOW).unwrap();
    let rotation = Rotation::start(&account_key(), confirmed, &mut TestRng::new(1)).unwrap();
    assert_backup_opens_with(&rotation, &new, &[recovery_key()]);
    let sealed = rotation
        .seal_to_devices(&mac(), &mut TestRng::new(2))
        .unwrap();
    let received = sealed[1]
        .1
        .open_rotated(&account_key(), &known, &phone())
        .unwrap();
    let (key, after) = received.finish(&record(rotation.remaining())).unwrap();
    assert!(key == *rotation.new_key());
    assert_eq!(ids(after.devices()), kept);
}

#[test]
fn replacing_only_the_keys_still_drops_what_a_removed_device_brought_in() {
    let start = roster();
    let hostile = add(&start, &phone(), &tablet());
    let after = removed_by(&hostile, &mac(), &phone());
    let plan = after.plan_removal(mac().id(), &[], &start.head()).unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id()]);
    assert_eq!(ids(plan.removed()), [tablet().id()]);
    // Nobody was asked to go, so this is still about keys that someone else may have.
    assert_must_replace_with(plan, &[], &[recovery_key()]);
}

#[test]
fn a_removal_can_be_made_to_need_a_new_recovery_key() {
    let known = roster();
    let plan = known
        .plan_removal(mac().id(), &[phone().id()], &known.head())
        .unwrap()
        .requiring_new_recovery_key();
    assert_must_replace_with(plan, &[], &[recovery_key()]);
}

#[test]
fn a_device_that_recovered_learns_who_was_wrongly_removed_before() {
    // The stolen phone replaces nothing but throws out the tablet. Then the user recovers.
    let start = add(&roster(), &mac(), &tablet());
    let hostile = removed_by(&start, &phone(), &tablet());
    let new = device(668);
    let recovered = join(&hostile, &recovery_key(), &new);

    let plan = |reviewed| {
        recovered
            .plan_removal(new.id(), &[phone().id()], &reviewed)
            .unwrap()
    };
    assert!(plan(recovered.head()).wrongly_removed().is_empty());
    let plan = plan(recovered.origin());
    assert_eq!(plan.wrongly_removed().len(), 1);
    assert_eq!(plan.wrongly_removed()[0].device.keys, *tablet().public());
    assert_eq!(ids(plan.remaining()), [mac().id(), new.id()]);
}

#[test]
fn a_device_that_recovered_can_remove_the_one_that_set_its_recovery_key() {
    // The key was set by the phone, which the user then lost.
    let changed = roster()
        .with_recovery(&phone(), other_recovery().recipient(), NOW)
        .unwrap();
    let new = device(668);
    let recovered = join(&changed, &other_recovery(), &new);
    let plan = recovered
        .plan_removal(new.id(), &[phone().id()], &recovered.origin())
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id(), new.id()]);
    // Whoever has the phone may have seen the key.
    assert!(plan.needs_new_recovery_key());
}

/// The phone writes until nothing more is taken: the largest names, then smaller ones.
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

/// The phone adds devices until no more are taken, and returns them.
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
    let reviewed = roster().head();
    let (log, accomplices) = fill_with_devices(roster());
    let mut log = fill_with_names(log);
    // Recovery keys go on for longer.
    let mut seeds = 10_000..;
    let mut next_key = || RecoveryKey::generate(&mut TestRng::new(seeds.next().unwrap()));
    while let Ok(next) = log.with_recovery(&phone(), next_key().recipient(), NOW) {
        log = next;
    }
    // Last, the one thing that always works: each accomplice goes by itself, with a new
    // recovery key every time, and leaves only one for the Mac to deal with.
    for accomplice in &accomplices[1..] {
        let plan = log
            .plan_removal(phone().id(), &[accomplice.id()], &log.head())
            .unwrap()
            .requiring_new_recovery_key();
        let kept = ids(plan.remaining());
        let Confirmed::NeedsRecoveryKey(removal) = plan.confirm(&kept, &phone(), NOW).unwrap()
        else {
            panic!("the plan was to need a new recovery key");
        };
        let confirmed = removal
            .with_recovery_key(&next_key(), &phone(), NOW)
            .unwrap();
        log = Rotation::start(&account_key(), confirmed, &mut TestRng::new(1))
            .unwrap()
            .remaining()
            .clone();
        let more = log.with_recovery(&phone(), next_key().recipient(), NOW);
        assert_eq!(more, Err(Error::RosterFull));
    }

    // The Mac gets this from the server, and removes the phone.
    let log = verify(&record(&log), &[reviewed]).unwrap();
    let plan = log
        .plan_removal(mac().id(), &[phone().id()], &reviewed)
        .unwrap();
    assert_eq!(ids(plan.removed()), [phone().id(), accomplices[0].id()]);
    let Confirmed::NeedsRecoveryKey(removal) = plan.confirm(&[mac().id()], &mac(), NOW).unwrap()
    else {
        panic!("the phone had replaced the recovery key");
    };
    let confirmed = removal.with_recovery_key(&next_key(), &mac(), NOW).unwrap();
    let rotation = Rotation::start(&account_key(), confirmed, &mut TestRng::new(1)).unwrap();
    let sealed = rotation.roster(1, &mut TestRng::new(2)).unwrap().sealed;
    assert!(sealed.len() <= MAX_SEALED_RECORD_LEN, "{}", sealed.len());
    let after = verify(&record(rotation.remaining()), &[reviewed]).unwrap();
    assert_eq!(ids(after.devices()), [mac().id()]);
}

#[test]
fn a_device_that_fills_the_roster_cannot_keep_the_user_from_recovering() {
    let (log, accomplices) = fill_with_devices(roster());
    let mut log = fill_with_names(log);
    // It can't remove more than it could add.
    for accomplice in &accomplices[1..] {
        log = removed_by(&log, &phone(), accomplice);
    }
    let new = device(668);
    let recovered = join(&log, &recovery_key(), &new);
    let plan = recovered
        .plan_removal(new.id(), &[phone().id()], &recovered.origin())
        .unwrap();
    assert_eq!(ids(plan.remaining()), [mac().id(), new.id()]);

    // Nor by leaving no place for another member.
    let (crowded, _) = fill_with_devices(roster());
    assert!(
        join(&crowded, &recovery_key(), &new)
            .find(new.id())
            .is_some()
    );
}

/// `by` repairs the roster `trusted`, confirming what is left, and sets the recovery key `new`.
fn repair(
    trusted: &VerifiedRoster,
    by: &DeviceKeys,
    remove: &[DeviceId],
    new: &RecoveryKey,
) -> Rotation {
    let plan = trusted
        .plan_repair(by.id(), remove, &trusted.head())
        .unwrap();
    let kept = ids(plan.remaining());
    let Confirmed::NeedsRecoveryKey(repair) = plan.confirm(&kept, by, NOW).unwrap() else {
        panic!("a repair kept the recovery key");
    };
    let confirmed = repair.with_recovery_key(new, by, NOW).unwrap();
    Rotation::start(&account_key(), confirmed, &mut TestRng::new(83)).unwrap()
}

/// What `to`, which trusts `known`, makes of a rotation by `by`, going by the user's last look
/// at `reviewed`.
fn accept(
    rotation: &Rotation,
    by: &DeviceKeys,
    to: &DeviceKeys,
    known: &VerifiedRoster,
    reviewed: RosterPin,
) -> Result<AcceptedRepair> {
    let sealed = rotation.seal_to_devices(by, &mut TestRng::new(84)).unwrap();
    let (_, sealed) = sealed.iter().find(|(id, _)| *id == to.id()).unwrap();
    let received = sealed.open_rotated(&account_key(), known, to)?;
    let roster = record(rotation.remaining());
    // A repair is never taken for an ordinary rotation if anything is missing.
    let is_continuation = rotation.remaining().contains(&known.head());
    assert_eq!(received.finish(&roster).is_ok(), is_continuation);
    received.finish_after_repair(&roster, reviewed)
}

/// The Mac, the phone and the tablet. The Mac knows no more than this.
fn before_spoiling() -> VerifiedRoster {
    add(&roster(), &mac(), &tablet())
}

#[test]
fn a_spoiled_roster_is_repaired_and_the_other_devices_follow() {
    let seen_by_mac = before_spoiling();
    // The phone has seen more: it added a device, and the user looked at the list there.
    let added = device(668);
    let seen_by_phone = add(&seen_by_mac, &phone(), &added);
    // Then the tablet writes a log that isn't a continuation of anything.
    let spoiled = VerifiedRoster::create(account(), &tablet(), other_recovery().recipient(), NOW);
    assert!(verify(&record(&spoiled), &[seen_by_mac.head()]).is_err());

    let new = device_recovery(1);
    let rotation = repair(&seen_by_mac, &mac(), &[tablet().id()], &new);
    assert_backup_opens_with(&rotation, &new, &[recovery_key(), other_recovery()]);

    let reviewed = seen_by_phone.head();
    let accepted = accept(&rotation, &mac(), &phone(), &seen_by_phone, reviewed).unwrap();
    assert!(accepted.key == *rotation.new_key());
    assert_eq!(ids(accepted.roster.devices()), [mac().id(), phone().id()]);
    assert_eq!(ids(&accepted.dropped), [added.id()]);
    // What came with the repair counts as new to the user.
    assert_eq!(accepted.reviewed, seen_by_mac.head());

    // A phone that had seen no more than the Mac takes it like any rotation.
    let reviewed = new_roster().head();
    let accepted = accept(&rotation, &mac(), &phone(), &seen_by_mac, reviewed).unwrap();
    assert!(accepted.dropped.is_empty());
    assert_eq!(accepted.reviewed, reviewed);
}

fn device_recovery(seed: u64) -> RecoveryKey {
    RecoveryKey::generate(&mut TestRng::new(20_000 + seed))
}

#[test]
fn a_device_that_was_offline_during_a_repair_follows_later_changes_too() {
    let seen_by_mac = before_spoiling();
    let seen_by_phone = seen_by_mac.with_name(&phone(), "Phone", NOW).unwrap();
    let rotation = repair(&seen_by_mac, &mac(), &[tablet().id()], &device_recovery(1));
    let later = add(rotation.remaining(), &mac(), &device(668));
    let later = removed_by_rotation(&later, &mac(), &device(668));
    let reviewed = seen_by_phone.head();
    let accepted = accept(&later, &mac(), &phone(), &seen_by_phone, reviewed).unwrap();
    assert_eq!(ids(accepted.roster.devices()), [mac().id(), phone().id()]);
}

/// An ordinary rotation in which `by` removes `gone`.
fn removed_by_rotation(roster: &VerifiedRoster, by: &DeviceKeys, gone: &DeviceKeys) -> Rotation {
    let plan = roster
        .plan_removal(by.id(), &[gone.id()], &roster.head())
        .unwrap();
    let kept = ids(plan.remaining());
    let confirmed = ready(plan.confirm(&kept, by, NOW).unwrap());
    Rotation::start(&account_key(), confirmed, &mut TestRng::new(80)).unwrap()
}

/// A hostile client's: to `roster`, with only a device removed that came and went.
fn repair_free_rotation(roster: VerifiedRoster, by: &DeviceKeys) -> Rotation {
    let passing = device(669);
    removed_by_rotation(&add(&roster, by, &passing), by, &passing)
}

#[test]
fn a_removed_device_cannot_use_a_repair_to_come_back() {
    let old = before_spoiling();
    let rotation = repair(&old, &mac(), &[tablet().id()], &device_recovery(1));
    let after = rotation.remaining();

    // The tablet repairs the log from before, in which it is still a member.
    let own = repair(&old, &tablet(), &[mac().id()], &device_recovery(2));
    let taken = accept(&own, &tablet(), &phone(), after, after.head());
    assert_eq!(taken, Err(Error::UnknownSender));

    // The Mac turns hostile as well, and does it for the tablet.
    let with_help = repair(&old, &mac(), &[], &device_recovery(2));
    let taken = accept(&with_help, &mac(), &phone(), after, after.head());
    assert_eq!(taken, Err(Error::RosterNotTrusted));

    // The same, but the tablet only does some work before it leaves again: it adds another.
    let another = device(668);
    let busy = add(with_help.remaining(), &tablet(), &another);
    let busy = removed_by_rotation(&busy, &mac(), &tablet());
    assert!(busy.remaining().find(another.id()).is_some());
    let taken = accept(&busy, &mac(), &phone(), after, after.head());
    assert_eq!(taken, Err(Error::RosterNotTrusted));

    // Or the tablet signs the repair, and the Mac, which the phone trusts, passes it on.
    let passed_on = repair(&old, &tablet(), &[], &device_recovery(2));
    let passed_on = removed_by_rotation(passed_on.remaining(), &mac(), &tablet());
    let taken = accept(&passed_on, &mac(), &phone(), after, after.head());
    assert_eq!(taken, Err(Error::RosterNotTrusted));
}

#[test]
fn a_repair_cannot_bring_back_a_recovery_key() {
    let old = before_spoiling();
    // The key leaked, and the user replaced it, then once more. The tablet has seen both.
    let leaked = other_recovery();
    let seen_by_phone = old
        .with_recovery(&phone(), leaked.recipient(), NOW)
        .unwrap()
        .with_recovery(&phone(), device_recovery(1).recipient(), NOW)
        .unwrap();
    let reviewed = seen_by_phone.head();
    let at_once = repair(&old, &tablet(), &[], &leaked);
    let taken = accept(&at_once, &tablet(), &phone(), &seen_by_phone, reviewed);
    assert_eq!(taken, Err(Error::RosterNotTrusted));

    // Or first some other key, and the leaked one after that.
    let later = repair(&old, &tablet(), &[], &device_recovery(2));
    let later = later
        .remaining()
        .with_recovery(&tablet(), leaked.recipient(), NOW)
        .unwrap();
    let later = repair_free_rotation(later, &tablet());
    let taken = accept(&later, &tablet(), &phone(), &seen_by_phone, reviewed);
    assert_eq!(taken, Err(Error::RosterNotTrusted));

    // The one from before the logs parted can't be set at all.
    let plan = old.plan_repair(tablet().id(), &[], &old.head()).unwrap();
    let kept = ids(plan.remaining());
    let Confirmed::NeedsRecoveryKey(repair) = plan.confirm(&kept, &tablet(), NOW).unwrap() else {
        panic!("a repair kept the recovery key");
    };
    let refused = repair.with_recovery_key(&recovery_key(), &tablet(), NOW);
    assert_eq!(refused.err(), Some(Error::InvalidRoster));
}

#[test]
fn only_a_repair_may_leave_out_what_a_device_has_seen() {
    let old = before_spoiling();
    let seen_by_phone = add(&old, &phone(), &device(668));
    let reviewed = old.head();
    // An ordinary removal that was signed before the phone's change, and never committed.
    let stale = removed_by_rotation(&old, &mac(), &tablet());
    let taken = accept(&stale, &mac(), &phone(), &seen_by_phone, reviewed);
    assert_eq!(taken, Err(Error::RosterNotTrusted));
    // Nor just the older log.
    let older = repair_free_rotation(old, &mac());
    let taken = accept(&older, &mac(), &phone(), &seen_by_phone, reviewed);
    assert_eq!(taken, Err(Error::RosterNotTrusted));
}
