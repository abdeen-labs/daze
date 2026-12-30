//! Both pairing flows from end to end, and every attack `pairing`'s documentation claims to
//! stop.

mod common;

use common::*;
use daze_crypto::pairing::*;
use daze_crypto::*;

fn intruder() -> DeviceKeys {
    DeviceKeys::generate(&mut TestRng::new(666))
}

/// The account key a hostile server would like a new device to use.
fn servers_key() -> AccountKey {
    AccountKey::from_parts(account(), 7, &[9; 32]).unwrap()
}

/// The roster of an account that so far has only the phone.
fn phones_roster() -> VerifiedRoster {
    VerifiedRoster::create(account(), &phone(), recovery_key().recipient(), NOW)
}

fn intruders_roster() -> VerifiedRoster {
    VerifiedRoster::create(account(), &intruder(), recovery_key().recipient(), NOW)
}

fn start_mac(seed: u64) -> NewMac {
    NewMac::start(&mac(), NOW, &mut TestRng::new(seed))
}

fn approve_mac(waiting: &NewMac) -> Approval {
    ScannedMac::scan(&waiting.code(), &phone(), NOW)
        .unwrap()
        .approve(
            &account_key(),
            &phones_roster(),
            &phone(),
            NOW,
            &mut TestRng::new(2),
        )
        .unwrap()
}

fn start_invite(seed: u64) -> NewIphoneInvite {
    NewIphoneInvite::start(&account_key(), &mac(), NOW, &mut TestRng::new(seed))
}

fn approve_iphone(invite: NewIphoneInvite, claim: &PairingClaim) -> Result<Approval> {
    invite.verify(claim, NOW)?.approve(
        &account_key(),
        &new_roster(),
        &mac(),
        NOW,
        &mut TestRng::new(2),
    )
}

/// The grant and the iPhone waiting for it.
fn granted_iphone(seed: u64) -> (JoiningIphone, PairingGrant) {
    let invite = start_invite(seed);
    let joining = JoiningIphone::scan(&invite.code(), &phone(), NOW).unwrap();
    let grant = approve_iphone(invite, &joining.claim(&phone()))
        .unwrap()
        .grant;
    (joining, grant)
}

#[test]
fn a_new_mac_gets_the_account_key_from_the_iphone_that_scanned_it() {
    let waiting = start_mac(1);
    assert_eq!(flow_of(&waiting.code()), Ok(Flow::AddMac));
    let approval = approve_mac(&waiting);
    assert_eq!(approval.session, waiting.session());
    assert_eq!(approval.new_device, *mac().public());
    let received = waiting.accept(&approval.grant, &mac(), NOW + 10).unwrap();
    assert_eq!(received.sender(), phone().public());
    let (key, roster) = received
        .finish(&approval.roster.to_record().unwrap())
        .unwrap();
    assert!(key == account_key());
    assert_eq!(ids(roster.devices()), [phone().id(), mac().id()]);
}

#[test]
fn a_new_iphone_gets_the_account_key_from_the_mac_it_scanned() {
    let invite = start_invite(1);
    assert_eq!(flow_of(&invite.code()), Ok(Flow::AddIphone));
    let joining = JoiningIphone::scan(&invite.code(), &phone(), NOW + 5).unwrap();
    assert_eq!(joining.session(), invite.session());
    let approval = approve_iphone(invite, &joining.claim(&phone())).unwrap();
    assert_eq!(approval.new_device, *phone().public());
    let received = joining.accept(&approval.grant, &phone(), NOW + 10).unwrap();
    assert_eq!(received.sender(), mac().public());
    let (key, roster) = received
        .finish(&approval.roster.to_record().unwrap())
        .unwrap();
    assert!(key == account_key());
    assert_eq!(ids(roster.devices()), [mac().id(), phone().id()]);
}

#[test]
fn a_new_device_refuses_any_roster_but_the_approvers() {
    let (joining, grant) = granted_iphone(1);
    let received = joining.accept(&grant, &phone(), NOW).unwrap();
    // From before the approval, by a stranger, and with a stranger's device in it.
    let by_stranger = add(&intruders_roster(), &intruder(), &phone());
    for roster in [
        new_roster(),
        by_stranger,
        add(&new_roster(), &mac(), &tablet()),
    ] {
        assert_eq!(
            received.finish(&roster.to_record().unwrap()),
            Err(Error::RosterNotTrusted)
        );
    }
    // One that has grown since is fine.
    let later = add(&roster(), &mac(), &tablet());
    assert!(received.finish(&later.to_record().unwrap()).is_ok());
}

#[test]
fn an_approval_can_be_repeated_when_the_roster_has_changed() {
    let waiting = start_mac(1);
    let scanned = ScannedMac::scan(&waiting.code(), &phone(), NOW).unwrap();
    let approve = |roster: &VerifiedRoster| {
        scanned
            .approve(&account_key(), roster, &phone(), NOW, &mut TestRng::new(2))
            .unwrap()
    };
    let first = approve(&phones_roster());
    let second = approve(&add(&phones_roster(), &phone(), &tablet()));
    assert_eq!(first.new_device, second.new_device);
    let received = waiting.accept(&second.grant, &mac(), NOW).unwrap();
    assert!(received.finish(&second.roster.to_record().unwrap()).is_ok());
}

#[test]
fn only_a_device_in_the_roster_can_approve() {
    let scanned = ScannedMac::scan(&start_mac(1).code(), &phone(), NOW).unwrap();
    assert_eq!(
        scanned.approve(
            &account_key(),
            &intruders_roster(),
            &phone(),
            NOW,
            &mut TestRng::new(2)
        ),
        Err(Error::InvalidRoster)
    );
}

#[test]
fn the_code_fits_qr_alphanumeric_mode() {
    for code in [start_mac(1).code(), start_invite(1).code()] {
        assert!(code.len() <= 226);
        assert!(
            code.chars()
                .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase() || c == ':')
        );
    }
}

#[test]
fn the_server_cannot_give_a_new_mac_a_key_of_its_own() {
    // It knows the Mac's public keys and the session, but not the secret, so the best it can
    // do is a grant made from a code with a secret it picked.
    let waiting = start_mac(1);
    let guess = start_mac(2);
    let forged = ScannedMac::scan(&guess.code(), &intruder(), NOW)
        .unwrap()
        .approve(
            &servers_key(),
            &intruders_roster(),
            &intruder(),
            NOW,
            &mut TestRng::new(3),
        )
        .unwrap();
    assert!(waiting.accept(&forged.grant, &mac(), NOW).is_err());
}

#[test]
fn a_mac_refuses_a_grant_made_without_the_secret_even_with_the_right_transcript() {
    // Rebuild the genuine code with only the 32 secret bytes changed, which is everything
    // the server knows. The signature is then valid and only the PSK can catch it.
    let waiting = start_mac(1);
    let without_secret = replace_code_bytes(&waiting.code(), 90..122, 0);
    let forged = ScannedMac::scan(&without_secret, &intruder(), NOW)
        .unwrap()
        .approve(
            &servers_key(),
            &intruders_roster(),
            &intruder(),
            NOW,
            &mut TestRng::new(3),
        )
        .unwrap();
    assert_eq!(
        waiting.accept(&forged.grant, &mac(), NOW),
        Err(Error::CannotOpen)
    );
}

#[test]
fn the_server_cannot_swap_the_new_iphones_keys() {
    let invite = start_invite(1);
    let joining = JoiningIphone::scan(&invite.code(), &phone(), NOW).unwrap();
    let swapped = PairingClaim {
        device: *intruder().public(),
        ..joining.claim(&phone())
    };
    assert_eq!(approve_iphone(invite, &swapped), Err(Error::BadSignature));
}

#[test]
fn the_server_cannot_swap_one_half_of_the_new_iphones_keys() {
    let invite = start_invite(1);
    let joining = JoiningIphone::scan(&invite.code(), &phone(), NOW).unwrap();
    let mixed =
        DevicePublicKeys::new(*phone().public().signing(), *intruder().public().sealing()).unwrap();
    let swapped = PairingClaim {
        device: mixed,
        ..joining.claim(&phone())
    };
    assert_eq!(approve_iphone(invite, &swapped), Err(Error::BadSignature));
}

#[test]
fn a_claim_with_any_byte_of_its_proof_changed_is_refused() {
    let claim = JoiningIphone::scan(&start_invite(1).code(), &phone(), NOW)
        .unwrap()
        .claim(&phone());
    for proof in flips(&claim.proof) {
        let changed = PairingClaim {
            device: claim.device,
            proof: proof.try_into().unwrap(),
        };
        assert_eq!(
            approve_iphone(start_invite(1), &changed),
            Err(Error::BadSignature)
        );
    }
}

#[test]
fn an_iphone_accepts_only_the_mac_whose_code_it_scanned() {
    let (joining, grant) = granted_iphone(1);
    let posing = PairingGrant {
        approver: *intruder().public(),
        ..grant
    };
    assert_eq!(
        joining.accept(&posing, &phone(), NOW),
        Err(Error::UnknownSender)
    );
}

#[test]
fn neither_device_accepts_another_account_id() {
    let elsewhere = AccountId::from_bytes(range(1));
    let (joining, grant) = granted_iphone(1);
    let renamed = PairingGrant {
        account: elsewhere,
        ..grant
    };
    assert_eq!(
        joining.accept(&renamed, &phone(), NOW),
        Err(Error::WrongCode)
    );
    let waiting = start_mac(1);
    let renamed = PairingGrant {
        account: elsewhere,
        ..approve_mac(&waiting).grant
    };
    assert_eq!(
        waiting.accept(&renamed, &mac(), NOW),
        Err(Error::BadSignature)
    );
}

#[test]
fn a_mac_notices_a_swapped_approver() {
    let waiting = start_mac(1);
    let swapped = PairingGrant {
        approver: *intruder().public(),
        ..approve_mac(&waiting).grant
    };
    assert!(waiting.accept(&swapped, &mac(), NOW).is_err());
}

#[test]
fn changing_any_byte_of_the_sealed_key_is_noticed() {
    let original = approve_mac(&start_mac(1)).grant;
    for changed in flips(&original.sealed_key.to_bytes()) {
        let Ok(sealed_key) = SealedAccountKey::from_bytes(&changed) else {
            continue;
        };
        let grant = PairingGrant {
            sealed_key,
            ..original.clone()
        };
        assert!(start_mac(1).accept(&grant, &mac(), NOW).is_err());
    }
}

#[test]
fn messages_from_an_earlier_session_are_refused() {
    let old_grant = approve_mac(&start_mac(1)).grant;
    assert!(start_mac(2).accept(&old_grant, &mac(), NOW).is_err());

    let old_claim = JoiningIphone::scan(&start_invite(1).code(), &phone(), NOW)
        .unwrap()
        .claim(&phone());
    assert_eq!(
        approve_iphone(start_invite(2), &old_claim),
        Err(Error::BadSignature)
    );

    let (_, old_grant) = granted_iphone(1);
    let (joining, _) = granted_iphone(2);
    assert!(joining.accept(&old_grant, &phone(), NOW).is_err());
}

#[test]
fn a_code_cannot_be_used_after_five_minutes() {
    let last = NOW + CODE_LIFETIME_SECONDS - 1;
    let expired = NOW + CODE_LIFETIME_SECONDS;

    let mac_code = start_mac(1).code();
    let scanned = ScannedMac::scan(&mac_code, &phone(), last).unwrap();
    assert_eq!(
        scanned.approve(
            &account_key(),
            &phones_roster(),
            &phone(),
            expired,
            &mut TestRng::new(2)
        ),
        Err(Error::CodeExpired)
    );
    assert_eq!(
        ScannedMac::scan(&mac_code, &phone(), expired).err(),
        Some(Error::CodeExpired)
    );

    let invite = start_invite(1);
    let joining = JoiningIphone::scan(&invite.code(), &phone(), last).unwrap();
    assert_eq!(
        JoiningIphone::scan(&invite.code(), &phone(), expired).err(),
        Some(Error::CodeExpired)
    );
    assert_eq!(
        invite.verify(&joining.claim(&phone()), expired).err(),
        Some(Error::CodeExpired)
    );
}

#[test]
fn a_grant_held_back_too_long_is_refused() {
    let limit = NOW + CODE_LIFETIME_SECONDS + DELIVERY_GRACE_SECONDS;
    let grant = approve_mac(&start_mac(1)).grant;
    assert!(start_mac(1).accept(&grant, &mac(), limit - 1).is_ok());
    assert_eq!(
        start_mac(1).accept(&grant, &mac(), limit),
        Err(Error::CodeExpired)
    );
    let (joining, grant) = granted_iphone(1);
    assert_eq!(
        joining.accept(&grant, &phone(), limit),
        Err(Error::CodeExpired)
    );
}

#[test]
fn a_code_from_the_future_is_refused_but_a_small_clock_difference_is_not() {
    let code = start_mac(1).code();
    assert!(ScannedMac::scan(&code, &phone(), NOW - 60).is_ok());
    assert_eq!(
        ScannedMac::scan(&code, &phone(), NOW - 61).err(),
        Some(Error::ClockSkew)
    );
}

#[test]
fn a_code_for_the_other_flow_or_from_the_same_device_is_refused() {
    let wrong = Some(Error::WrongCode);
    let (mac_code, iphone_code) = (start_mac(1).code(), start_invite(1).code());
    assert_eq!(JoiningIphone::scan(&mac_code, &phone(), NOW).err(), wrong);
    assert_eq!(ScannedMac::scan(&iphone_code, &phone(), NOW).err(), wrong);
    assert_eq!(ScannedMac::scan(&mac_code, &mac(), NOW).err(), wrong);
}

#[test]
fn a_damaged_or_foreign_code_is_refused() {
    let code = start_mac(1).code().to_string();
    assert_eq!(flow_of("https://example.com"), Err(Error::Malformed));
    assert_eq!(flow_of(&code[..code.len() - 2]), Err(Error::Malformed));
    assert_eq!(flow_of(&format!("{code}00")), Err(Error::Malformed));
    assert_eq!(
        flow_of(&replace_code_bytes(&code, 0..1, 2)),
        Err(Error::UnsupportedVersion(2))
    );
    assert_eq!(
        flow_of(&replace_code_bytes(&code, 1..2, 3)),
        Err(Error::Malformed)
    );
}

#[test]
fn printing_a_pairing_in_progress_does_not_reveal_its_secret() {
    assert!(format!("{:?}", start_mac(1)).contains("secret: [secret]"));
}

const ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Sets a range of a code's bytes to one value, working on the bits of its text.
fn replace_code_bytes(code: &str, bytes: std::ops::Range<usize>, value: u8) -> String {
    let mut bits: Vec<u8> = code["DAZE:".len()..]
        .chars()
        .flat_map(|c| {
            let symbol = ALPHABET.find(c).unwrap() as u8;
            (0..5).rev().map(move |bit| symbol >> bit & 1)
        })
        .collect();
    for index in bytes {
        for bit in 0..8 {
            bits[index * 8 + bit] = value >> (7 - bit) & 1;
        }
    }
    let text: String = bits
        .chunks(5)
        .map(|chunk| {
            let symbol = chunk.iter().fold(0, |sum, bit| sum << 1 | *bit);
            ALPHABET.chars().nth(usize::from(symbol)).unwrap()
        })
        .collect();
    format!("DAZE:{text}")
}
