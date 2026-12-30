//! Fixtures shared by the tests.
#![allow(dead_code)]

use std::convert::Infallible;
use std::result::Result;

use daze_crypto::pairing::{NewMac, ScannedMac};
use daze_crypto::*;
use rand_core::{TryCryptoRng, TryRng};
use sha2::{Digest, Sha256};

/// A repeatable stream: SHA-256 of the seed and a counter, both big-endian `u64`.
pub struct TestRng {
    seed: u64,
    counter: u64,
    buffer: Vec<u8>,
}

impl TestRng {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            counter: 0,
            buffer: Vec::new(),
        }
    }
}

impl TryRng for TestRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut bytes = [0; 4];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u32::from_be_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut bytes = [0; 8];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u64::from_be_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), Infallible> {
        while self.buffer.len() < out.len() {
            let mut hash = Sha256::new();
            hash.update(self.seed.to_be_bytes());
            hash.update(self.counter.to_be_bytes());
            self.buffer.extend(hash.finalize());
            self.counter += 1;
        }
        out.copy_from_slice(&self.buffer[..out.len()]);
        self.buffer.drain(..out.len());
        Ok(())
    }
}

impl TryCryptoRng for TestRng {}

pub const NOW: i64 = 1_805_029_200;

pub fn range<const N: usize>(from: u8) -> [u8; N] {
    std::array::from_fn(|i| from + i as u8)
}

pub fn account() -> AccountId {
    AccountId::from_bytes(range(0))
}

pub fn account_key() -> AccountKey {
    AccountKey::from_parts(account(), 7, &range::<32>(0x20)).unwrap()
}

pub fn mac() -> DeviceKeys {
    DeviceKeys::from_bytes(&range::<64>(0x40)).unwrap()
}

pub fn phone() -> DeviceKeys {
    DeviceKeys::from_bytes(&range::<64>(0x80)).unwrap()
}

pub fn recovery_key() -> RecoveryKey {
    RecoveryKey::generate(&mut TestRng::new(3))
}

pub fn tablet() -> DeviceKeys {
    DeviceKeys::from_bytes(&range::<64>(0xc0)).unwrap()
}

/// The roster of an account with only the Mac.
pub fn new_roster() -> VerifiedRoster {
    VerifiedRoster::create(account(), &mac(), recovery_key().recipient(), NOW)
}

/// Adds a device the way the app does, by pairing.
pub fn add(roster: &VerifiedRoster, adder: &DeviceKeys, device: &DeviceKeys) -> VerifiedRoster {
    let waiting = NewMac::start(device, NOW, &mut TestRng::new(70));
    ScannedMac::scan(&waiting.code(), adder, NOW)
        .unwrap()
        .approve(&account_key(), roster, adder, NOW, &mut TestRng::new(71))
        .unwrap()
        .roster
}

/// The Mac and the phone it added.
pub fn roster() -> VerifiedRoster {
    add(&new_roster(), &mac(), &phone())
}

pub fn ids(devices: &[RosterDevice]) -> Vec<DeviceId> {
    devices.iter().map(|device| device.keys.id()).collect()
}

/// The outcome of a removal that keeps the recovery key.
pub fn ready(confirmed: Confirmed) -> ConfirmedRoster {
    match confirmed {
        Confirmed::Ready(roster) => roster,
        Confirmed::NeedsRecoveryKey(_) => panic!("needs a new recovery key"),
    }
}

/// Has the Mac remove `device`, with the user confirming what is left.
pub fn confirm_removal(
    roster: &VerifiedRoster,
    device: DeviceId,
    reviewed: &RosterPin,
) -> ConfirmedRoster {
    let plan = roster
        .plan_removal(mac().id(), &[device], reviewed)
        .unwrap();
    let shown = ids(plan.remaining());
    ready(plan.confirm(&shown, &mac(), NOW).unwrap())
}

pub fn alert_payload() -> AlertPayload {
    AlertPayload {
        title: "Café ☕".into(),
        location: Some("Room 4".into()),
        time: EventTime::Timed {
            start: NOW,
            end: NOW + 1800,
        },
        event: Some(EventRef {
            calendar_key: "google:me@example.com".into(),
            uid: "standup@example.com".into(),
            occurrence: "20270314T130000Z".into(),
            timing: AlertTiming::Before { minutes: 10 },
        }),
        call: None,
    }
}

pub fn rule() -> RecordContent {
    RecordContent {
        kind: RecordKind::RULE,
        key: "rule-1".into(),
        body: Some(b"body".to_vec()),
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Every copy of `bytes` with one byte changed.
pub fn flips(bytes: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    (0..bytes.len()).map(|index| {
        let mut copy = bytes.to_vec();
        copy[index] ^= 0x01;
        copy
    })
}
