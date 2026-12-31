//! Authoritative signed device roster that the server cannot modify.
//!
//! The server maintains its own device table for API access, but trusting it would allow the
//! server to inject an attacker device and receive rotated account keys. Account keys are
//! sealed only to devices in this roster and accepted only from devices in it.
//!
//! # Signed append-only log
//!
//! The roster is a hash-chained log of signed entries. Each entry is signed by the authoring
//! device and commits to the previous entry's hash, preventing insertion, omission, reordering,
//! or tampering. The log is stored as an encrypted record ([`RecordKind::ROSTER`]): AEAD hides
//! it from the server, while signatures protect it from removed devices that still know the old
//! record key.
//!
//! | Tag | Change | Value | Authorized signer |
//! | --- | --- | --- | --- |
//! | 1 | account creation | first device's keys 64, [`RecoveryRecipient`] 96 | first device; entry 0 only |
//! | 2 | device addition | device keys 64 | active member |
//! | 3 | device removal | removed device IDs, 16 each | active member not in the removed list |
//! | 4 | recovery key replacement | [`RecoveryRecipient`] 96 (unused login key) | active member |
//! | 5 | device rename | UTF-8 name | active member (renames itself) |
//! | 6 | recovery join | joining device's keys 64 | current recovery login key |
//!
//! A *member* is a device added prior to the entry and not yet removed. Removed device IDs can
//! never be re-added (a returning device generates new keys). Replaced recovery login keys can
//! never be reused, preventing rollback to a leaked recovery key.
//!
//! The signed message is the field list `daze roster entry v1`, account ID (16), sequence
//! number (`u64`, starting at 0), previous entry hash (32, all zeros for entry 0), timestamp
//! (`i64` Unix seconds), signer device ID (16; joining device ID for tag 6), tag (1), and
//! value. An entry's hash is SHA-256 over the field list `daze roster hash v1`, the signed
//! message, and the 64-byte signature.
//!
//! The record body layout is version `1`, big-endian `u16` entry count, then for each entry:
//! timestamp (8), signer (16), tag (1), value length (`u16`), value, signature (64). Unknown
//! tags fail verification because skipping unrecognized authorization changes is unsafe.
//!
//! # Growth limits
//!
//! Because the log is append-only and records have a maximum server size, an unbounded log
//! would let a malicious member fill it (e.g. via renames) until no removal entry fits. Size
//! and membership budgets therefore reserve space for removals and recovery. Any entry
//! violating these limits invalidates the log. Sizes refer to the record body including the
//! entry:
//!
//! | Entry | Max body size | Active members before entry |
//! | --- | --- | --- |
//! | device addition or rename | 160 KiB | < 64 (for additions) |
//! | recovery key replacement or recovery join | 192 KiB | < 80 (for recovery joins) |
//! | device removal, plus an immediately following recovery key replacement by the same signer | unbounded | unbounded |
//!
//! **Removals always fit.** Beyond 192 KiB, only removals (and the single recovery key
//! replacement immediately following each) are allowed, and no new devices can join. At most
//! 80 members can exist at that point. Each removal removes at least one member and never the
//! last (a device cannot remove itself), costing at most 16 bytes per removed device plus 91
//! bytes overhead plus 187 bytes for a follow-up recovery replacement (294 bytes per device).
//! The total body size therefore never exceeds 192 KiB + 79 × 294 bytes
//! (~215 KiB), regardless of malicious member behavior.
//!
//! **Recovery cannot be blocked** unless the malicious member replaces the recovery key (which
//! any member may do regardless). Without replacing the recovery key, a member can only append
//! removals past 160 KiB—at most 63 removals (~7 KiB out of the 32 KiB reserved for recovery)
//! —and cannot add past 64 members, leaving 16 slots for recovery joins.
//!
//! Space consumed by a malicious member is not reclaimed. If it exhausts the 160 KiB budget,
//! new devices can only join via recovery until the user migrates to a new account.
//!
//! # Pinning and trust
//!
//! Signatures alone do not prevent history replacement, since any party can create a fresh
//! log. Each device stores a [`RosterPin`] (sequence number and hash of the latest accepted
//! entry) in its Keychain and accepts only logs containing that pin—rejecting rollbacks and
//! forks. The initial pin arrives sealed inside the account key ([`crate::ReceivedKey`]); the
//! creating device pins the log it creates.
//!
//! Advance the pin whenever a longer log verifies. If the server returns a log without the
//! pin, reject it: the device stops syncing until the server returns a valid log again, or
//! the user signs out and rejoins.
//!
//! # Removing a device
//!
//! Only the devices selected by the user are removed; remaining devices receive a new account
//! key (see [`crate::Rotation`]). The recovery key is preserved unless a removed device could
//! know it, as determined by [`VerifiedRoster::recovery_key_known_to`]: devices never store
//! the recovery key, so only a device that joined using it or replaced it could know it.
//! Retaining it in that case would allow the removed device to rejoin.
//!
//! # Residual trust assumptions
//!
//! - All active members have equal privileges. A stolen unlocked device can remove other
//!   devices before they remove it; recovery requires the recovery key or a new account. It can
//!   also add devices, which other devices flag as new so the user can remove them
//!   individually.
//! - Any member can overwrite the roster record with corrupt data. Every device then stops
//!   syncing, and recovery requires creating a new account.
//! - The server can withhold recent entries so a device operates on an older (still pinned)
//!   roster. This cannot silently corrupt a [`crate::Rotation`]: the server rejects stale
//!   roster versions, and a server that lies about the version splits the log history, causing
//!   devices to reject each other's rosters ([`Error::RosterNotTrusted`]).
//! - An offline device trusts any continuation of its pinned log signed by members it knew;
//!   see [`crate::rotation`] for collusion between a removed device and the server.
//! - A joining device trusts its approver; a recovering device trusts whoever wrapped the
//!   backup copy (a device holding the recovery PSK).

use std::collections::HashMap;
use std::fmt;

use rand_core::CryptoRng;
use sha2::{Digest, Sha256};

use crate::encoding::{Reader, field_list, utf8};
use crate::recovery::RECOVERY_RECIPIENT_LEN;
use crate::{
    AccountId, AccountKey, DeviceId, DeviceKeys, DevicePublicKeys, Error, RecordContent,
    RecordKind, RecoveryKey, RecoveryRecipient, Result, WrappedAccountKey,
};

const VERSION: u8 = 1;
pub const MAX_DEVICE_NAME_LEN: usize = 256;

/// Per-entry record overhead excluding the value: timestamp, signer, tag, length, and signature.
const ENTRY_OVERHEAD: usize = 8 + 16 + 1 + 2 + 64;
/// Record header length: version byte and entry count.
const HEADER_LEN: usize = 1 + 2;

// See module documentation for the rationale behind these limits. All devices must enforce
// identical limits so rosters are accepted or rejected consistently.
const ORDINARY_LIMIT: usize = 160 * 1024;
const RECOVERY_LIMIT: usize = 192 * 1024;
const MAX_MEMBERS_BY_ADDING: usize = 64;
const MAX_MEMBERS_BY_RECOVERY: usize = 80;

/// Serialized size of a [`RosterPin`]: 8-byte sequence number and 32-byte hash.
pub const ROSTER_PIN_LEN: usize = 40;

/// Identifies a log entry and, via the hash chain, commits to all preceding entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RosterPin {
    sequence: u64,
    hash: [u8; 32],
}

impl RosterPin {
    pub fn to_bytes(self) -> [u8; ROSTER_PIN_LEN] {
        let mut out = [0; ROSTER_PIN_LEN];
        out[..8].copy_from_slice(&self.sequence.to_be_bytes());
        out[8..].copy_from_slice(&self.hash);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes);
        let pin = Self {
            sequence: u64::from_be_bytes(reader.array()?),
            hash: reader.array()?,
        };
        reader.finish()?;
        Ok(pin)
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Change {
    Create {
        keys: DevicePublicKeys,
        recovery: RecoveryRecipient,
    },
    Add(DevicePublicKeys),
    Remove(Vec<DeviceId>),
    SetRecovery(RecoveryRecipient),
    Rename(String),
    JoinByRecovery(DevicePublicKeys),
}

impl Change {
    /// Returns the recovery recipient activated by this entry, if any.
    fn recovery(&self) -> Option<&RecoveryRecipient> {
        match self {
            Self::Create { recovery, .. } | Self::SetRecovery(recovery) => Some(recovery),
            _ => None,
        }
    }

    fn tag(&self) -> u8 {
        match self {
            Self::Create { .. } => 1,
            Self::Add(_) => 2,
            Self::Remove(_) => 3,
            Self::SetRecovery(_) => 4,
            Self::Rename(_) => 5,
            Self::JoinByRecovery(_) => 6,
        }
    }

    fn value(&self) -> Vec<u8> {
        match self {
            Self::Create { keys, recovery } => {
                [&keys.to_bytes()[..], recovery.expose_bytes().as_slice()].concat()
            }
            Self::Add(keys) | Self::JoinByRecovery(keys) => keys.to_bytes().to_vec(),
            Self::Remove(ids) => ids.iter().flat_map(|id| *id.as_bytes()).collect(),
            Self::SetRecovery(recovery) => recovery.expose_bytes().to_vec(),
            Self::Rename(name) => name.as_bytes().to_vec(),
        }
    }

    fn decode(tag: u8, value: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(value);
        let recovery = |reader: &mut Reader| {
            RecoveryRecipient::from_bytes(reader.take(RECOVERY_RECIPIENT_LEN)?)
        };
        let change = match tag {
            1 => Self::Create {
                keys: DevicePublicKeys::from_slice(&reader.array()?)?,
                recovery: recovery(&mut reader)?,
            },
            2 => Self::Add(DevicePublicKeys::from_slice(&reader.array()?)?),
            3 => {
                let mut ids = Vec::new();
                while !reader.is_empty() {
                    ids.push(DeviceId::from_bytes(reader.array()?));
                }
                Self::Remove(ids)
            }
            4 => Self::SetRecovery(recovery(&mut reader)?),
            5 => return utf8(value).map(Self::Rename),
            6 => Self::JoinByRecovery(DevicePublicKeys::from_slice(&reader.array()?)?),
            _ => return Err(Error::Malformed),
        };
        reader.finish()?;
        Ok(change)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    at: i64,
    signer: DeviceId,
    change: Change,
    signature: [u8; 64],
}

/// Origin of a device's membership in the roster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddedBy {
    /// Created the account.
    Itself,
    Device(DeviceId),
    RecoveryKey,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RosterDevice {
    pub keys: DevicePublicKeys,
    pub added_by: AddedBy,
    /// Unix timestamp in seconds according to the signing device's clock.
    pub added_at: i64,
    /// Empty until the device publishes its name.
    pub name: String,
}

/// A roster whose signatures have all been verified and that descends from this device's
/// trusted pin. Constructible only via account creation, pin verification, or extending an
/// existing verified roster.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedRoster {
    account: AccountId,
    entries: Vec<Entry>,
    /// Hash of each entry.
    hashes: Vec<[u8; 32]>,
    devices: Vec<RosterDevice>,
    /// Metadata of removed devices at the time of removal.
    removed: HashMap<DeviceId, RosterDevice>,
    recovery: RecoveryRecipient,
    /// Serialized record body size in bytes.
    size: usize,
}

impl fmt::Debug for VerifiedRoster {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedRoster")
            .field("entries", &self.entries.len())
            .field("devices", &self.devices.len())
            .finish_non_exhaustive()
    }
}

impl VerifiedRoster {
    /// Internal constructor; entry 0 (which sets the initial recovery key) is always pushed
    /// before returning.
    fn empty(account: AccountId, recovery: RecoveryRecipient) -> Self {
        Self {
            account,
            entries: Vec::new(),
            hashes: Vec::new(),
            devices: Vec::new(),
            removed: HashMap::new(),
            recovery,
            size: HEADER_LEN,
        }
    }

    /// Creates the initial roster for a new account with its first device.
    pub fn create(
        account: AccountId,
        first: &DeviceKeys,
        recovery: RecoveryRecipient,
        now: i64,
    ) -> Self {
        let keys = *first.public();
        let mut roster = Self::empty(account, recovery.clone());
        roster
            .sign_and_push(first, Change::Create { keys, recovery }, now)
            .expect("a device may always create an account");
        roster
    }

    /// Verifies a roster record from the server against `trusted` (either the locally pinned
    /// head or the pin received with the account key).
    pub fn verify(record: &RecordContent, account: AccountId, trusted: &RosterPin) -> Result<Self> {
        let (RecordKind::ROSTER, Some(body)) = (record.kind, &record.body) else {
            return Err(Error::Malformed);
        };
        let mut reader = Reader::new(body);
        reader.version(VERSION)?;
        let count = reader.u16()?;
        let mut roster: Option<Self> = None;
        for _ in 0..count {
            let at = reader.i64()?;
            let signer = DeviceId::from_bytes(reader.array()?);
            let tag = reader.u8()?;
            let len = reader.u16()?;
            let entry = Entry {
                at,
                signer,
                change: Change::decode(tag, reader.take(usize::from(len))?)?,
                signature: reader.array()?,
            };
            let mut next = match (roster.take(), &entry.change) {
                (Some(roster), _) => roster,
                (None, Change::Create { recovery, .. }) => Self::empty(account, recovery.clone()),
                (None, _) => return Err(Error::InvalidRoster),
            };
            next.push(entry)?;
            roster = Some(next);
        }
        reader.finish()?;
        let roster = roster.ok_or(Error::InvalidRoster)?;
        if !roster.contains(trusted) {
            return Err(Error::RosterNotTrusted);
        }
        Ok(roster)
    }

    /// Serializes the roster into a [`RecordContent`] to be sealed under
    /// [`crate::IdKey::record_id`] with [`RecordKind::ROSTER`] and an empty key.
    pub fn to_record(&self) -> Result<RecordContent> {
        let count = u16::try_from(self.entries.len()).map_err(|_| Error::TooLong)?;
        let mut out = vec![VERSION];
        out.extend(count.to_be_bytes());
        for entry in &self.entries {
            let value = entry.change.value();
            let len = u16::try_from(value.len()).map_err(|_| Error::TooLong)?;
            out.extend(entry.at.to_be_bytes());
            out.extend(entry.signer.as_bytes());
            out.push(entry.change.tag());
            out.extend(len.to_be_bytes());
            out.extend(value);
            out.extend(entry.signature);
        }
        Ok(RecordContent {
            kind: RecordKind::ROSTER,
            key: String::new(),
            body: Some(out),
        })
    }

    /// Returns the [`RosterPin`] for the latest entry, to be pinned once stored on the server.
    pub fn head(&self) -> RosterPin {
        RosterPin {
            sequence: self.hashes.len() as u64 - 1,
            hash: *self.hashes.last().expect("a roster has an entry 0"),
        }
    }

    pub fn contains(&self, pin: &RosterPin) -> bool {
        usize::try_from(pin.sequence)
            .ok()
            .and_then(|index| self.hashes.get(index))
            == Some(&pin.hash)
    }

    pub fn account_id(&self) -> AccountId {
        self.account
    }

    pub fn devices(&self) -> &[RosterDevice] {
        &self.devices
    }

    pub fn find(&self, id: DeviceId) -> Option<&RosterDevice> {
        self.devices.iter().find(|device| device.keys.id() == id)
    }

    /// Looks up a previously removed device by ID (e.g., for displaying its name).
    pub fn find_removed(&self, id: DeviceId) -> Option<&RosterDevice> {
        self.removed.get(&id)
    }

    /// Returns whether `id` could know the current recovery key (it either joined with that key
    /// or set it). Removing such a device requires replacing the recovery key so it cannot
    /// rejoin.
    ///
    /// The account-creating device is excluded for the initial recovery key so retiring the
    /// original device does not force a recovery key replacement.
    pub fn recovery_key_known_to(&self, id: DeviceId) -> bool {
        let is_set = |entry: &Entry| matches!(entry.change, Change::SetRecovery(_));
        let set = self.entries.iter().rposition(is_set).unwrap_or(0);
        self.entries[set..].iter().any(|entry| {
            entry.signer == id
                && matches!(
                    entry.change,
                    Change::SetRecovery(_) | Change::JoinByRecovery(_)
                )
        })
    }

    /// Returns the current recovery recipient for wrapping backup copies of the account key.
    pub fn recovery(&self) -> &RecoveryRecipient {
        &self.recovery
    }

    /// Wraps the account key for recovery backup during initial setup or recovery key
    /// replacement. Key rotations produce their own wrapped copy.
    pub fn wrap_for_recovery(
        &self,
        key: &AccountKey,
        rng: &mut impl CryptoRng,
    ) -> Result<WrappedAccountKey> {
        self.recovery.wrap(key, self, rng)
    }

    /// Appends a self-signed rename entry for `signer`.
    pub fn with_name(&self, signer: &DeviceKeys, name: &str, now: i64) -> Result<Self> {
        self.with(signer, Change::Rename(name.to_owned()), now)
    }

    /// Appends an entry replacing the recovery key with a previously unused key. Upload the
    /// updated roster alongside a new [`VerifiedRoster::wrap_for_recovery`], or pass it to
    /// [`crate::Rotation::start`].
    pub fn with_recovery(
        &self,
        signer: &DeviceKeys,
        recovery: RecoveryRecipient,
        now: i64,
    ) -> Result<Self> {
        self.with(signer, Change::SetRecovery(recovery), now)
    }

    /// Appends an entry removing `gone`, signed by `signer`. Follow with a
    /// [`crate::Rotation`] because removed devices still possess the previous account key.
    pub fn without(&self, signer: &DeviceKeys, gone: &[DeviceId], now: i64) -> Result<Self> {
        if gone.iter().any(|id| self.find(*id).is_none()) {
            return Err(Error::NotInRoster);
        }
        self.with(signer, Change::Remove(gone.to_vec()), now)
    }

    /// Adds a device whose keys were authenticated by pairing. Idempotent if the device is
    /// already present so interrupted pairings can be retried.
    pub(crate) fn with_device(
        &self,
        signer: &DeviceKeys,
        device: DevicePublicKeys,
        now: i64,
    ) -> Result<Self> {
        if self.find(device.id()).is_some() && self.find(signer.id()).is_some() {
            return Ok(self.clone());
        }
        self.with(signer, Change::Add(device), now)
    }

    /// Adds `device` with the authority of the recovery key.
    pub(crate) fn with_recovered_device(
        &self,
        key: &RecoveryKey,
        device: DevicePublicKeys,
        now: i64,
    ) -> Result<Self> {
        if self.find(device.id()).is_some() {
            return Ok(self.clone());
        }
        let change = Change::JoinByRecovery(device);
        let message = self.message(now, device.id(), &change);
        let mut next = self.clone();
        next.push(Entry {
            at: now,
            signer: device.id(),
            change,
            signature: key.sign_roster_entry(&message),
        })?;
        Ok(next)
    }

    fn with(&self, signer: &DeviceKeys, change: Change, now: i64) -> Result<Self> {
        let mut next = self.clone();
        next.sign_and_push(signer, change, now)?;
        Ok(next)
    }

    fn sign_and_push(&mut self, signer: &DeviceKeys, change: Change, now: i64) -> Result<()> {
        let signature = signer.sign(&self.message(now, signer.id(), &change));
        self.push(Entry {
            at: now,
            signer: signer.id(),
            change,
            signature,
        })
    }

    /// Encodes the signed payload for the next entry to be appended.
    fn message(&self, at: i64, signer: DeviceId, change: &Change) -> Vec<u8> {
        field_list(
            "daze roster entry v1",
            &[
                self.account.as_bytes(),
                &(self.hashes.len() as u64).to_be_bytes(),
                self.hashes.last().unwrap_or(&[0; 32]),
                &at.to_be_bytes(),
                signer.as_bytes(),
                &[change.tag()],
                &change.value(),
            ],
        )
    }

    /// Validates an entry against the current roster state and applies it. Both locally created
    /// entries and server entries follow this path.
    fn push(&mut self, entry: Entry) -> Result<()> {
        let message = self.message(entry.at, entry.signer, &entry.change);
        let invalid = Err(Error::InvalidRoster);
        let is_first = self.entries.is_empty();
        match &entry.change {
            Change::Create { keys, .. } if is_first && keys.id() == entry.signer => {
                keys.verify(&message, &entry.signature)?;
            }
            Change::Create { .. } => return invalid,
            _ if is_first => return invalid,
            Change::JoinByRecovery(keys) if keys.id() == entry.signer => {
                crate::device::verify(self.recovery.login_key(), &message, &entry.signature)?;
            }
            Change::JoinByRecovery(_) => return invalid,
            _ => self
                .find(entry.signer)
                .ok_or(Error::InvalidRoster)?
                .keys
                .verify(&message, &entry.signature)?,
        }
        let size = self.size + ENTRY_OVERHEAD + entry.change.value().len();
        if !self.has_room(&entry, size) {
            return Err(Error::RosterFull);
        }

        match &entry.change {
            Change::Create { keys, recovery } => {
                self.recovery = recovery.clone();
                self.admit(*keys, AddedBy::Itself, entry.at)?;
            }
            Change::Add(keys) => self.admit(*keys, AddedBy::Device(entry.signer), entry.at)?,
            Change::JoinByRecovery(keys) => {
                self.admit(*keys, AddedBy::RecoveryKey, entry.at)?;
            }
            Change::Remove(ids) => {
                if ids.is_empty() {
                    return invalid;
                }
                self.expel(ids, entry.signer)?;
            }
            Change::SetRecovery(recovery) => self.replace_recovery(recovery)?,
            Change::Rename(name) => {
                if name.len() > MAX_DEVICE_NAME_LEN {
                    return Err(Error::TooLong);
                }
                if let Some(device) = self
                    .devices
                    .iter_mut()
                    .find(|device| device.keys.id() == entry.signer)
                {
                    device.name.clone_from(name);
                }
            }
        }
        let hash = Sha256::digest(field_list(
            "daze roster hash v1",
            &[&message, &entry.signature],
        ));
        self.hashes.push(hash.into());
        self.entries.push(entry);
        self.size = size;
        Ok(())
    }

    /// Returns whether size and membership limits permit appending `entry` at total body size
    /// `size`.
    fn has_room(&self, entry: &Entry, size: usize) -> bool {
        let members = self.devices.len();
        match &entry.change {
            Change::Create { .. } | Change::Remove(_) => true,
            Change::Add(_) => size <= ORDINARY_LIMIT && members < MAX_MEMBERS_BY_ADDING,
            Change::Rename(_) => size <= ORDINARY_LIMIT,
            Change::JoinByRecovery(_) => {
                size <= RECOVERY_LIMIT && members < MAX_MEMBERS_BY_RECOVERY
            }
            Change::SetRecovery(_) => {
                let completes_removal = self.entries.last().is_some_and(|last| {
                    matches!(last.change, Change::Remove(_)) && last.signer == entry.signer
                });
                size <= RECOVERY_LIMIT || completes_removal
            }
        }
    }

    fn had_recovery(&self, recovery: &RecoveryRecipient) -> bool {
        let had = self.entries.iter().filter_map(|it| it.change.recovery());
        let mut had = had.map(RecoveryRecipient::login_key);
        had.any(|login| login == recovery.login_key())
    }

    fn replace_recovery(&mut self, recovery: &RecoveryRecipient) -> Result<()> {
        if self.had_recovery(recovery) {
            return Err(Error::InvalidRoster);
        }
        self.recovery = recovery.clone();
        Ok(())
    }

    fn expel(&mut self, ids: &[DeviceId], signer: DeviceId) -> Result<()> {
        if ids.contains(&signer) {
            return Err(Error::InvalidRoster);
        }
        for id in ids {
            let index = self
                .devices
                .iter()
                .position(|device| device.keys.id() == *id)
                .ok_or(Error::InvalidRoster)?;
            self.removed.insert(*id, self.devices.remove(index));
        }
        Ok(())
    }

    fn admit(&mut self, keys: DevicePublicKeys, added_by: AddedBy, added_at: i64) -> Result<()> {
        if self.find(keys.id()).is_some() || self.removed.contains_key(&keys.id()) {
            return Err(Error::InvalidRoster);
        }
        self.devices.push(RosterDevice {
            keys,
            added_by,
            added_at,
            name: String::new(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies that a roster exceeding size limits is rejected even when validly signed by a
    /// member.
    #[test]
    fn a_log_that_goes_past_the_limits_is_refused() {
        let mut rng = crate::os_random();
        let device = DeviceKeys::generate(&mut rng);
        let recovery = RecoveryKey::generate(&mut rng).recipient();
        let account = AccountId::from_bytes([1; 16]);
        let mut roster = VerifiedRoster::create(account, &device, recovery, 0);
        let pin = roster.head();
        let name = "n".repeat(MAX_DEVICE_NAME_LEN);
        while let Ok(next) = roster.with_name(&device, &name, 0) {
            roster = next;
        }
        let full = roster.to_record().unwrap();
        assert!(VerifiedRoster::verify(&full, account, &pin).is_ok());

        let change = Change::Rename(name);
        roster.entries.push(Entry {
            at: 0,
            signer: device.id(),
            signature: device.sign(&roster.message(0, device.id(), &change)),
            change,
        });
        let longer = roster.to_record().unwrap();
        assert_eq!(
            VerifiedRoster::verify(&longer, account, &pin),
            Err(Error::RosterFull)
        );
    }
}
