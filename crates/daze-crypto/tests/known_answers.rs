//! Expected values computed by `vectors.py`, which shares no code with this crate. If one
//! fails, the format changed: devices and stored data would stop understanding each other.
//! Fix the code, or introduce a new version, but don't update the value.

mod common;

use common::*;
use daze_crypto::pairing::*;
use daze_crypto::*;
use sha2::{Digest, Sha256};

#[test]
fn derived_keys_never_change() {
    let key = account_key();
    assert_eq!(
        hex(key.alert_key().expose_bytes()),
        "8966f61270402868b43bbafca1fb4137d44886e0053571286948525306a5745f"
    );
    assert_eq!(
        hex(key.id_key().expose_bytes()),
        "4ddf33c44a3311d5a38a335628e8f3d492b2c9e1a2624b6d010a3c9f2fe1b138"
    );
    // The record key is never exposed; the sealed record below covers it.
}

#[test]
fn opaque_ids_never_change() {
    let ids = account_key().id_key();
    assert_eq!(
        ids.calendar_id("google:me@example.com").to_string(),
        "d4be83b2e129950f4b0ee4ae0a2678c5"
    );
    assert_eq!(
        ids.record_id(RecordKind::RULE, "rule-1").to_string(),
        "2346c8e93fbedea3275ebbfa67ee792d"
    );
    assert_eq!(
        ids.snoozed_alert_id("standup@example.com", "20270314T130000Z", NOW)
            .to_string(),
        "e5ef40e841dd1658fdad15d1569618b4"
    );
}

#[test]
fn device_public_keys_and_id_never_change() {
    let keys = mac();
    assert_eq!(
        hex(keys.public().signing()) + &hex(keys.public().sealing()),
        "2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d675dd574ed7789310b3d2e7681f3790b466c773b1521fecf36577958371ea52f"
    );
    assert_eq!(keys.id().to_string(), "34ebb27420ee429e41e071c538988744");
}

#[test]
fn a_sealed_record_never_changes() {
    let id = account_key().id_key().record_id(RecordKind::RULE, "rule-1");
    let sealed = account_key()
        .record_key()
        .seal(id, 3, &rule(), &mut TestRng::new(1))
        .unwrap();
    assert_eq!(
        hex(&sealed),
        "0100000007783825822a6f9e62da2190e828e4c9d2576e5977e3a0b3624bc5b415435aa3f947d306dd328486bd27ae86c407f19ae6897b212c29d976"
    );
}

#[test]
fn a_sealed_alert_with_a_call_never_changes() {
    let ids = account_key().id_key();
    let payload = AlertPayload {
        call: Some("https://meet.google.com/abc-defg-hij".into()),
        ..alert_payload()
    };
    let sealed = account_key().alert_key().seal(
        ids.calendar_id("google:me@example.com"),
        ids.snoozed_alert_id("standup@example.com", "20270314T130000Z", NOW),
        9,
        &payload,
        &mut TestRng::new(2),
    );
    assert_eq!(sealed.len(), 512 + SEAL_OVERHEAD);
    assert_eq!(
        hex(&Sha256::digest(&sealed)),
        "4b0aab9809dc41c8ebd6332579ce4f7acf672cf5f399151950f18efdd94deb3f"
    );
}

#[test]
fn a_sealed_alert_never_changes() {
    let ids = account_key().id_key();
    let sealed = account_key().alert_key().seal(
        ids.calendar_id("google:me@example.com"),
        ids.snoozed_alert_id("standup@example.com", "20270314T130000Z", NOW),
        9,
        &alert_payload(),
        &mut TestRng::new(2),
    );
    assert_eq!(sealed.len(), 512 + SEAL_OVERHEAD);
    // Too long to spell out, so its SHA-256.
    assert_eq!(
        hex(&Sha256::digest(&sealed)),
        "ff9a5dffee4d96f9b7927caefd31f91fb24a73a197213a4e7413ff756b5ecf0e"
    );
}

#[test]
fn signatures_never_change() {
    let request = RequestToSign {
        host: "alerts.example.com",
        method: "POST",
        path_and_query: "/v1/records?x=1",
        device_id: mac().id(),
        timestamp: NOW,
        nonce: range(0),
        body: br#"{"a":1}"#,
    };
    assert_eq!(
        hex(&request.sign(&mac())),
        "7b6d41de36eb2afe07da8aca92ad50939a91ab26fd3828c86f34a765c7f4107cdab4902f073cb1c56bc07841c0886c2f7de3796743bf403ae377fe8488d10407"
    );
    assert_eq!(
        hex(&recovery_key().sign_login(&request)),
        "4aeba164f74b06333af670a0a2883c088bfb6f0095747e8ea34884de109378dcbc42d8d4360579b302a7693f7d5d045e2252cc817a4a0fbeebde0ca9ce8b0f0e"
    );
}

#[test]
fn the_recovery_key_and_backup_copy_never_change() {
    let recovery = recovery_key();
    assert_eq!(
        *recovery.to_text(),
        "5DZB-WV16-77E1-G6Q4-5FJ2-7WF1-69WE-8264-E0KV"
    );
    assert_eq!(
        hex(recovery.recipient().login_key()),
        "3fec7fce347d3168c598919953adad4c83ac6e3fee10a5d05dd5d26c98e27071"
    );
    let wrapped = new_roster()
        .wrap_for_recovery(&account_key(), &mut TestRng::new(4))
        .unwrap();
    assert_eq!(
        hex(&wrapped.to_bytes()),
        "0100000007065c85c042084474a479ae73eddabe7a95aa95042c1cb710fd42ce9c8e2f403b83663b7ffcee299a35e3ba1b81143a1e08d1437eeb6655708dbb8e959fceb281d09f588bb3d6c6e1944d591484d00b5281c09248b189d5a8accd960632b12637731605ba725092309d4e54a7ec0fc4dca9c45c98095ea309"
    );
}

/// The Mac removes the tablet.
fn rotation() -> Rotation {
    let roster = add(&roster(), &mac(), &tablet());
    let remaining = confirm_removal(&roster, tablet().id(), &roster.head());
    Rotation::start(&account_key(), remaining, &mut TestRng::new(5)).unwrap()
}

#[test]
fn the_signed_roster_never_changes() {
    let rotation = rotation();
    let record = rotation.remaining().to_record().unwrap();
    assert_eq!(
        hex(&Sha256::digest(record.body.unwrap())),
        "7287397e66804d71c4b3c9814bae60c1b64e4a2e4b8517dcb519a5f81f8ed4d7"
    );
    assert_eq!(
        hex(&rotation.remaining().head().to_bytes()),
        "0000000000000003c1a486d4e354d4829ee89922eaba5aaba1851def3be3ca106a372c18266c4525"
    );
}

#[test]
fn a_repair_of_the_roster_never_changes() {
    let known = roster();
    let plan = known
        .plan_repair(mac().id(), &[phone().id()], &known.head())
        .unwrap();
    let Confirmed::NeedsRecoveryKey(repair) = plan.confirm(&[mac().id()], &mac(), NOW).unwrap()
    else {
        panic!("a repair needs a new recovery key");
    };
    let recovery = RecoveryKey::generate(&mut TestRng::new(9));
    let repaired = repair.with_recovery_key(&recovery, &mac(), NOW).unwrap();
    let rotation = Rotation::start(&account_key(), repaired, &mut TestRng::new(5)).unwrap();
    assert_eq!(
        hex(&rotation.remaining().head().to_bytes()),
        "00000000000000022ebd00af040ee2f1ec69c386dd6487711df35d1a6f171a2c9b4ccf952f6b74d8"
    );
}

#[test]
fn a_rotated_account_key_never_changes() {
    let rotation = rotation();
    let sealed = rotation
        .seal_to_devices(&mac(), &mut TestRng::new(6))
        .unwrap();
    assert_eq!(
        hex(&sealed[1].1.to_bytes()),
        "010000000834ebb27420ee429e41e071c53898874437878f6477d6b39fdd8f369143cc956c9ca20cd7c7e66d3c3cdfe02f888fa34087f85e69a9cd6cfaf0ff5a5da7a775dff18a23d5fd8a88f5c42c1d4f9cfcb4195e529746495c2c7a033286e70da389321dac1037296756e540aa62f3285a3db7089036d85955f6bec453c2fbf56a6d91ba4486beca50ec97e2eb40d8a43eeeb24375d72a2a473b2f035eb665f10c9709dd2194fa822e6f8017bd612c1faecdec63a9c02176208cecb9dd2dfc7b61b530862f4857ff48bc05"
    );
}

#[test]
fn pairing_messages_never_change() {
    let invite = NewIphoneInvite::start(&account_key(), &mac(), NOW, &mut TestRng::new(7));
    assert_eq!(
        *invite.code(),
        "DAZE:041EHQCM7MV6SAQ7QTVGDHNECT7FY0000006Q5MFA0JM7E9FY44NA4A7DBE86TEVDQE96DK5M4CQHQD1817E21KCN5ASTSTXTNTETXW9645KTBKPG7SQJ2T6DHVKP591ZV7KCNVSB0VHX99F18JQZHBEVGKXFCQT3GRVVWQER57Z345MRB2Q7V4SKP6VEQS0CH3G00820C20A1G7104GM2RC1M70Y"
    );
    let joining = JoiningIphone::scan(&invite.code(), &phone(), NOW).unwrap();
    let claim = joining.claim(&phone());
    assert_eq!(
        hex(&claim.proof),
        "b7bd8d657ae11fc22d4f8da090ef8f94435f62bd552819f91760e38d30802e02"
    );
    let approval = invite
        .verify(&claim, NOW)
        .unwrap()
        .approve(
            &account_key(),
            &new_roster(),
            &mac(),
            NOW,
            &mut TestRng::new(8),
        )
        .unwrap();
    assert_eq!(
        hex(&approval.grant.sealed_key.to_bytes()),
        "010000000734ebb27420ee429e41e071c5389887445e5dc7e0d1835d973dde7c2dad5281e31f7368de69d2ec9bbdd0596bf4403f0ccd17bc7e9afec63ec00a4468ba965a98dd848c9272473e369f5463066adba69282b90e99a6c64fa4092f0783b1ce76d302c2f3180d0da84431f35368a1e0aeadf4910783e0f78e92c5d5d138eb2970cef16f1445ff80ee80a520217901fcdece00beebb91f7385251b66bca23edb49efcedde2fa942af304faf359791c2f0fc808b773eacc3aa7bd1907e8574fa9c31e07464e0cad11dc03"
    );
}
