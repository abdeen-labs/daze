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
//! | 7 | roster repair | new [`RecoveryRecipient`] 96 (as tag 4), then removed device IDs (16 each, may be empty) | active member not in the removed list |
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
//! | recovery key replacement, recovery join, or zero-removal repair | 192 KiB | < 80 (for recovery joins) |
//! | device removal (or repair removing >= 1 device), plus an immediately following recovery key replacement by the same signer | unbounded | unbounded |
//!
//! **Removals always fit.** Beyond 192 KiB, only removals (and the single recovery key
//! replacement immediately following each) are allowed, and no new devices can join. At most
//! 80 members can exist at that point. Each removal removes at least one member and never the
//! last (a device cannot remove itself), costing at most 16 bytes per removed device plus 91
//! bytes overhead plus 187 bytes for a follow-up recovery replacement (294 bytes per device;
//! repairs cost less). The total body size therefore never exceeds 192 KiB + 79 × 294 bytes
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
//! Advance the pin whenever a longer log verifies. Maintain a second *reviewed* pin that
//! advances only after the user has explicitly reviewed the device list; surface every device
//! added after the reviewed pin.
//!
//! # Removal trust model
//!
//! Before being removed, a compromised device could add an accomplice, replace the recovery
//! key, or remove legitimate devices to shift suspicion. [`VerifiedRoster::plan_removal`]
//! evaluates all entries after the reviewed pin (entries at or before the pin stand).
//!
//! The planning device itself is trusted (it is currently in the user's hands).
//!
//! A device was *brought in* by the device that added it or, for recovery joins, by the device
//! that set the recovery key used—provided that addition or recovery key update occurred after
//! the reviewed pin.
//!
//! 1. **Untrusted**: devices being removed now, all previously removed devices, and any device
//!    brought in by an untrusted device (excluding the planning device). All other members are
//!    **trusted**. Active untrusted devices are removed; trusted devices remain for user
//!    confirmation.
//! 2. **Distrusted** (subset of untrusted): devices being removed now, devices whose removal
//!    was signed by a trusted device, and any device brought in by a distrusted device.
//!    Retired and compromised devices cannot be distinguished automatically.
//! 3. **In doubt** (untrusted minus distrusted): devices removed by an untrusted device or
//!    brought in by an in-doubt device. They cannot be proven benign or malicious; they are
//!    reported to the user and neither reinstated nor retained.
//! 4. **Recovery key**: retained only if every post-pin recovery key change was signed by a
//!    trusted device; otherwise the user must generate a new recovery key. Earlier recovery
//!    keys are never reactivated, preventing an attacker who removes an honest device from
//!    reinstating a previously leaked key.
//!
//! Removing an empty list of devices rotates keys without removing any roster member, and
//! always requires a new recovery key. Use this when an unlisted device may hold the account
//! key (e.g. a device that completed recovery login without appending itself to the roster)
//! and could otherwise unwrap the next backup copy.
//!
//! Rule evaluation is order-independent: rule 1 does not depend on who signed removals, and
//! rule 2 consumes rule 1's output. Both are monotone, yielding a unique minimal fixed point.
//! Because any device can only be brought in by a predecessor in the log, a single forward
//! pass computes this fixed point—even in mutual cases where a device added its own remover
//! (both become in doubt).
//!
//! # Repairing a corrupted roster
//!
//! Because every member holds the record key, a malicious member (or server) can overwrite the
//! roster record with garbage or an unverifiable log, blocking ordinary removals. In that case
//! a member may branch from the last roster it verified using [`VerifiedRoster::plan_repair`].
//! A repair is always part of a [`crate::Rotation`], requires user confirmation like any
//! removal, always sets a new recovery key, and is recorded as a dedicated tag-7 entry.
//!
//! For devices whose pin is at or before the repairing device's base log, the repaired log is
//! a normal continuation. Devices that had verified entries added after that point (before
//! corruption) will see a rollback; [`crate::ReceivedKey::finish_after_repair`] accepts the
//! repaired log only if all four conditions hold (otherwise it raises an alarm):
//!
//! 1. It arrived with a rotated account key signed by a device in this device's trusted roster.
//! 2. Both logs share a non-empty prefix, and the first diverging entry in the new log is a
//!    repair entry signed by a member of *this device's trusted roster* (not merely the common
//!    prefix).
//! 3. No device known to this device as removed appears in the new roster or signed any entry
//!    after the divergence point.
//! 4. No recovery key set at or after the divergence point previously appeared in this device's
//!    log.
//!
//! **Repair grants no additional capability to a malicious member.** A malicious member can
//! drop unseen entries (evicting newly added devices, replacing the recovery key, losing
//! renames), all of which it could already accomplish with ordinary entries. Conversely, a
//! repair cannot violate existing invariants: removed devices cannot sign a repair (rule 2) or
//! be re-admitted by an accomplice (rule 3), and replaced recovery keys cannot be reinstated
//! (rule 4). Ordinary entries cannot be replayed as repairs because the tag byte is signed.
//!
//! Effects of unseen entries dropped by a repair (none occur silently):
//!
//! - **Dropped devices lose access**: the repairing device cannot distinguish them from
//!   intruders. They appear as server-only devices on the repairing device and in
//!   [`AcceptedRepair::dropped`] on devices that knew them, and must be paired again.
//! - **Dropped recovery key updates**: superseded by the repair's mandatory new recovery key.
//! - **Reviewed pin**: rolls back to the last common entry if it was past the divergence point,
//!   requiring the user to review all changes introduced by the repair.
//! - **Dropped unrotated removals**: ordinary removals always accompany a key rotation (which
//!   the repairing device would need in order to rotate). If a malicious member wrote a bare
//!   removal without rotating, devices that observed it reject (by rule 3) any repair that
//!   retains the removed device and must be re-paired rather than silently undoing removals.
//!
//! Because any member or the server could have corrupted the record, repairing without removing
//! any device leaves a malicious member able to corrupt it again. A device can only initiate a
//! repair if it verified a roster under the current account key; a device that missed the last
//! rotation must wait for another device to repair.
//!
//! # Residual trust assumptions
//!
//! - All active members have equal privileges. A stolen unlocked device can remove other
//!   devices before they remove it; recovery requires the recovery key or a new account.
//! - The server can withhold recent entries so a device operates on an older (still pinned)
//!   roster. This cannot silently corrupt a [`crate::Rotation`]: the server rejects stale
//!   roster versions, and a server that lies about the version splits the log history, causing
//!   devices to reject each other's rosters ([`Error::RosterNotTrusted`]).
//! - An offline device trusts any continuation of its pinned log signed by members it knew;
//!   see [`crate::rotation`] for collusion between a removed device and the server.
//! - A joining device trusts its approver; a recovering device trusts whoever wrapped the
//!   backup copy (a device holding the recovery PSK).

use std::collections::{HashMap, HashSet};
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

/// What an entry takes in the record besides its value: time, signer, tag, length, signature.
const ENTRY_OVERHEAD: usize = 8 + 16 + 1 + 2 + 64;
/// The version and the count.
const HEADER_LEN: usize = 1 + 2;

// The module documentation has the reasons for these. Every device must apply the same ones,
// or some would refuse a roster that others accept.
const ORDINARY_LIMIT: usize = 160 * 1024;
const RECOVERY_LIMIT: usize = 192 * 1024;
const MAX_MEMBERS_BY_ADDING: usize = 64;
const MAX_MEMBERS_BY_RECOVERY: usize = 80;

/// The size of a [`RosterPin`]: sequence number 8, hash 32.
pub const ROSTER_PIN_LEN: usize = 40;

/// Names one entry of the log and, through the chain of hashes, everything before it.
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
    Repair {
        recovery: RecoveryRecipient,
        removed: Vec<DeviceId>,
    },
}

impl Change {
    /// The recovery key that this entry puts in force.
    fn recovery(&self) -> Option<&RecoveryRecipient> {
        match self {
            Self::Create { recovery, .. }
            | Self::SetRecovery(recovery)
            | Self::Repair { recovery, .. } => Some(recovery),
            _ => None,
        }
    }

    fn removed(&self) -> &[DeviceId] {
        match self {
            Self::Remove(removed) | Self::Repair { removed, .. } => removed,
            _ => &[],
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
            Self::Repair { .. } => 7,
        }
    }

    fn value(&self) -> Vec<u8> {
        match self {
            Self::Create { keys, recovery } => {
                [&keys.to_bytes()[..], recovery.expose_bytes().as_slice()].concat()
            }
            Self::Add(keys) | Self::JoinByRecovery(keys) => keys.to_bytes().to_vec(),
            Self::Remove(ids) => id_bytes(ids),
            Self::Repair { recovery, removed } => {
                [recovery.expose_bytes().as_slice(), &id_bytes(removed)].concat()
            }
            Self::SetRecovery(recovery) => recovery.expose_bytes().to_vec(),
            Self::Rename(name) => name.as_bytes().to_vec(),
        }
    }

    fn decode(tag: u8, value: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(value);
        let recovery = |reader: &mut Reader| {
            RecoveryRecipient::from_bytes(reader.take(RECOVERY_RECIPIENT_LEN)?)
        };
        let ids = |reader: &mut Reader| {
            let mut ids = Vec::new();
            while !reader.is_empty() {
                ids.push(DeviceId::from_bytes(reader.array()?));
            }
            Ok::<_, Error>(ids)
        };
        let change = match tag {
            1 => Self::Create {
                keys: DevicePublicKeys::from_slice(&reader.array()?)?,
                recovery: recovery(&mut reader)?,
            },
            2 => Self::Add(DevicePublicKeys::from_slice(&reader.array()?)?),
            3 => Self::Remove(ids(&mut reader)?),
            4 => Self::SetRecovery(recovery(&mut reader)?),
            5 => return utf8(value).map(Self::Rename),
            6 => Self::JoinByRecovery(DevicePublicKeys::from_slice(&reader.array()?)?),
            7 => Self::Repair {
                recovery: recovery(&mut reader)?,
                removed: ids(&mut reader)?,
            },
            _ => return Err(Error::Malformed),
        };
        reader.finish()?;
        Ok(change)
    }
}

fn id_bytes(ids: &[DeviceId]) -> Vec<u8> {
    ids.iter().flat_map(|id| *id.as_bytes()).collect()
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    at: i64,
    signer: DeviceId,
    change: Change,
    signature: [u8; 64],
}

/// How a device got into the roster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddedBy {
    /// It created the account.
    Itself,
    Device(DeviceId),
    RecoveryKey,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RosterDevice {
    pub keys: DevicePublicKeys,
    pub added_by: AddedBy,
    /// Unix seconds, by the clock of the device that signed.
    pub added_at: i64,
    /// Empty until the device names itself.
    pub name: String,
}

/// What an entry of the log did to who is in and what gets one in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RosterEvent {
    CameIn(DeviceId),
    Removed(DeviceId),
    RecoveryKeySet,
}

/// One entry of the log, as far as [`RosterEvent`] goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterEntry {
    /// The device that signed it. One that joined with the recovery key signed its own.
    pub by: DeviceId,
    /// Unix seconds, by that device's clock.
    pub at: i64,
    pub events: Vec<RosterEvent>,
}

/// A roster whose signatures have all been verified and that descends from this device's
/// trusted pin(s). Constructible only via account creation, pin verification, or extending an
/// existing verified roster.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedRoster {
    account: AccountId,
    entries: Vec<Entry>,
    /// The hash of each entry.
    hashes: Vec<[u8; 32]>,
    devices: Vec<RosterDevice>,
    /// As they were when they were removed.
    removed: HashMap<DeviceId, RosterDevice>,
    recovery: RecoveryRecipient,
    /// The size of the record's body.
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
    /// Never leaves this module before entry 0, which sets the recovery key itself, is in.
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

    /// The roster of a new account, with its first device.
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

    /// Checks a log from the server. It must contain every one of `trusted`, of which there
    /// must be at least one: what this device pinned before, or received with the account key.
    pub fn verify(
        record: &RecordContent,
        account: AccountId,
        trusted: &[RosterPin],
    ) -> Result<Self> {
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
        if trusted.is_empty() || !trusted.iter().all(|pin| roster.contains(pin)) {
            return Err(Error::RosterNotTrusted);
        }
        Ok(roster)
    }

    /// The record to seal, with the ID [`crate::IdKey::record_id`] gives
    /// [`RecordKind::ROSTER`] and an empty key.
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

    /// What to pin once the server has this roster.
    pub fn head(&self) -> RosterPin {
        RosterPin {
            sequence: self.hashes.len() as u64 - 1,
            hash: *self.hashes.last().expect("a roster has an entry 0"),
        }
    }

    /// The pin of entry 0, for [`VerifiedRoster::plan_removal`] when nothing in the log was
    /// ever reviewed, as after a recovery: the plan then judges all that happened since the
    /// account was created.
    ///
    /// Never use it to verify another log. It says nothing about later entries, so an old
    /// log would pass. Pins to verify with come from [`VerifiedRoster::head`].
    pub fn origin(&self) -> RosterPin {
        RosterPin {
            sequence: 0,
            hash: self.hashes[0],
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

    /// A device that used to be in the roster, to show its name.
    pub fn find_removed(&self, id: DeviceId) -> Option<&RosterDevice> {
        self.removed.get(&id)
    }

    /// The whole log, from entry 0 on: the position is the number that
    /// [`RosterPin::sequence`] has. For questions that go beyond a removal plan.
    pub fn events(&self) -> impl Iterator<Item = RosterEntry> {
        self.entries.iter().map(|entry| {
            let change = &entry.change;
            let mut events = Vec::new();
            if let Change::Create { keys, .. } | Change::Add(keys) | Change::JoinByRecovery(keys) =
                change
            {
                events.push(RosterEvent::CameIn(keys.id()));
            }
            events.extend(change.removed().iter().copied().map(RosterEvent::Removed));
            events.extend(change.recovery().map(|_| RosterEvent::RecoveryKeySet));
            RosterEntry {
                by: entry.signer,
                at: entry.at,
                events,
            }
        })
    }

    /// Where backup copies of the account key go.
    pub fn recovery(&self) -> &RecoveryRecipient {
        &self.recovery
    }

    /// Makes the backup copy of the account key: at setup, and after replacing the recovery
    /// key. A rotation makes its own.
    pub fn wrap_for_recovery(
        &self,
        key: &AccountKey,
        rng: &mut impl CryptoRng,
    ) -> Result<WrappedAccountKey> {
        self.recovery.wrap(key, self, rng)
    }

    /// Adds the entry with which `signer` names itself.
    pub fn with_name(&self, signer: &DeviceKeys, name: &str, now: i64) -> Result<Self> {
        self.with(signer, Change::Rename(name.to_owned()), now)
    }

    /// Adds the entry that replaces the recovery key, with one this account never had. Upload it together with a new
    /// [`VerifiedRoster::wrap_for_recovery`].
    pub fn with_recovery(
        &self,
        signer: &DeviceKeys,
        recovery: RecoveryRecipient,
        now: i64,
    ) -> Result<Self> {
        self.with(signer, Change::SetRecovery(recovery), now)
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

    /// What is signed for an entry that comes after the present ones.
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

    /// Checks an entry against the state the ones before it left, and applies it. New entries
    /// and those from the server take the same path.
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
            Change::Repair { recovery, removed } => {
                self.expel(removed, entry.signer)?;
                self.replace_recovery(recovery)?;
            }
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

    /// Whether the limits allow this entry, which brings the log to `size`.
    fn has_room(&self, entry: &Entry, size: usize) -> bool {
        let members = self.devices.len();
        match &entry.change {
            Change::Create { .. } | Change::Remove(_) => true,
            Change::Add(_) => size <= ORDINARY_LIMIT && members < MAX_MEMBERS_BY_ADDING,
            Change::Rename(_) => size <= ORDINARY_LIMIT,
            Change::JoinByRecovery(_) => {
                size <= RECOVERY_LIMIT && members < MAX_MEMBERS_BY_RECOVERY
            }
            Change::Repair { removed, .. } => !removed.is_empty() || size <= RECOVERY_LIMIT,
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

    /// Computes the remaining devices and recovery key impact of removing `remove`, for user
    /// confirmation. See the [module documentation](self) for the trust rules.
    ///
    /// `remove` may be empty to rotate keys without removing a roster member (e.g. when an
    /// unlisted device may hold the keys). The plan may still remove devices brought in by
    /// previously removed devices and always requires a new recovery key.
    ///
    /// This can revert benign changes made by a retired device; the user sees those in the
    /// plan and can reapply them. Sync first so this operates on the latest roster.
    pub fn plan_removal(
        &self,
        me: DeviceId,
        remove: &[DeviceId],
        reviewed: &RosterPin,
    ) -> Result<RemovalPlan> {
        if !self.contains(reviewed) {
            return Err(Error::RosterNotTrusted);
        }
        if remove.iter().any(|id| self.find(*id).is_none()) {
            return Err(Error::NotInRoster);
        }

        // What happened since the review, oldest first.
        let mut brought_in: Vec<(DeviceId, DeviceId)> = Vec::new();
        let mut removals: Vec<(DeviceId, &Entry)> = Vec::new();
        let mut recovery_entries: Vec<&Entry> = Vec::new();
        for (sequence, entry) in (0..).zip(&self.entries) {
            if sequence <= reviewed.sequence {
                continue;
            }
            removals.extend(entry.change.removed().iter().map(|id| (*id, entry)));
            if entry.change.recovery().is_some() {
                recovery_entries.push(entry);
            }
            match &entry.change {
                Change::Add(keys) => brought_in.push((keys.id(), entry.signer)),
                Change::JoinByRecovery(keys) => {
                    if let Some(set) = recovery_entries.last() {
                        brought_in.push((keys.id(), set.signer));
                    }
                }
                _ => {}
            }
        }
        let with_those_brought_in = |mut devices: HashSet<DeviceId>| {
            for (device, by) in &brought_in {
                if *device != me && devices.contains(by) {
                    devices.insert(*device);
                }
            }
            devices
        };
        let untrusted =
            with_those_brought_in(remove.iter().chain(self.removed.keys()).copied().collect());
        let removed_by_trusted: HashSet<DeviceId> = removals
            .iter()
            .filter(|(_, entry)| !untrusted.contains(&entry.signer))
            .map(|(id, _)| *id)
            .collect();
        let distrusted =
            with_those_brought_in(removed_by_trusted.iter().chain(remove).copied().collect());

        if untrusted.contains(&me) || self.find(me).is_none() {
            return Err(Error::NotInRoster);
        }
        let (removed, remaining): (Vec<_>, Vec<_>) = self
            .devices
            .iter()
            .cloned()
            .partition(|device| untrusted.contains(&device.keys.id()));
        let in_doubt = removed
            .iter()
            .filter(|device| !distrusted.contains(&device.keys.id()))
            .cloned()
            .collect();
        let wrongly_removed = removals
            .iter()
            .filter(|(id, _)| !distrusted.contains(id))
            .filter_map(|(id, entry)| {
                Some(WronglyRemoved {
                    device: self.removed.get(id)?.clone(),
                    removed_by: entry.signer,
                    removed_at: entry.at,
                })
            })
            .collect();
        let why_untrusted = |id: DeviceId| {
            if !untrusted.contains(&id) {
                None
            } else if remove.contains(&id) {
                Some(Untrusted::BeingRemoved)
            } else if removed_by_trusted.contains(&id) {
                Some(Untrusted::RemovedEarlier)
            } else if self.removed.contains_key(&id) && !distrusted.contains(&id) {
                Some(Untrusted::WronglyRemoved)
            } else {
                Some(Untrusted::BroughtIn)
            }
        };
        let recovery_changes = recovery_entries
            .iter()
            .map(|entry| RecoveryChange {
                changed_by: entry.signer,
                changed_at: entry.at,
                untrusted: why_untrusted(entry.signer),
            })
            .collect();
        Ok(RemovalPlan {
            me,
            removed,
            remaining,
            in_doubt,
            wrongly_removed,
            recovery_changes,
            recovery_key_may_be_known: remove.is_empty(),
            is_repair: false,
            roster: self.clone(),
        })
    }

    /// Plans a repair to overwrite a server roster record that cannot be decrypted or verified.
    /// See the [module documentation](self).
    ///
    /// Call on the last locally verified roster only after user confirmation, as any device
    /// added since then loses access. `remove` may be empty, though the party that corrupted
    /// the roster may still have access. Always requires a new recovery key since the current
    /// key may have been replaced in unseen entries.
    pub fn plan_repair(
        &self,
        me: DeviceId,
        remove: &[DeviceId],
        reviewed: &RosterPin,
    ) -> Result<RemovalPlan> {
        let mut plan = self.plan_removal(me, remove, reviewed)?;
        plan.is_repair = true;
        Ok(plan.requiring_new_recovery_key())
    }

    /// Whether this roster may take the place of `known`, which it needn't contain: rules 2 to
    /// 4 of the module documentation. Returns the reviewed pin to go on with and the devices
    /// that are lost.
    pub(crate) fn replaces(
        &self,
        known: &Self,
        reviewed: RosterPin,
    ) -> Result<(RosterPin, Vec<RosterDevice>)> {
        if !known.contains(&reviewed) {
            return Err(Error::RosterNotTrusted);
        }
        if self.contains(&known.head()) {
            return Ok((reviewed, Vec::new()));
        }
        let common = self.hashes.iter().zip(&known.hashes);
        let common = common.take_while(|(ours, theirs)| ours == theirs).count();
        let since = &self.entries[common..];
        let is_repair = common > 0
            && since.first().is_some_and(|entry| {
                matches!(entry.change, Change::Repair { .. }) && known.find(entry.signer).is_some()
            });
        let removed_return = known.removed.keys().any(|id| self.find(*id).is_some())
            || since
                .iter()
                .any(|entry| known.removed.contains_key(&entry.signer));
        let recovery_returns = since
            .iter()
            .filter_map(|entry| entry.change.recovery())
            .any(|recovery| known.had_recovery(recovery));
        if !is_repair || removed_return || recovery_returns {
            return Err(Error::RosterNotTrusted);
        }
        let last_common = RosterPin {
            sequence: common as u64 - 1,
            hash: self.hashes[common - 1],
        };
        let is_unknown = |id| self.find(id).is_none() && self.find_removed(id).is_none();
        let dropped = known.devices.iter().filter(|it| is_unknown(it.keys.id()));
        Ok((
            if self.contains(&reviewed) {
                reviewed
            } else {
                last_common
            },
            dropped.cloned().collect(),
        ))
    }
}

/// A new account key with a repaired roster that this device may go on with. Save the key, pin
/// the roster's head and take over `reviewed` together. **If `dropped` isn't empty, tell the
/// user.**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedRepair {
    pub key: AccountKey,
    pub roster: VerifiedRoster,
    /// The reviewed pin from now on. It is an earlier one if the entry isn't in the new log.
    pub reviewed: RosterPin,
    /// Devices this one knew and the repairing one didn't. They are out, and have to be paired
    /// again if they are the user's.
    pub dropped: Vec<RosterDevice>,
}

/// A device that was removed, after the reviewed entry, by one that isn't trusted, and that
/// isn't distrusted for another reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WronglyRemoved {
    pub device: RosterDevice,
    /// Look it up with [`VerifiedRoster::find`] or [`VerifiedRoster::find_removed`].
    pub removed_by: DeviceId,
    pub removed_at: i64,
}

/// A recovery key that was set after the reviewed entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryChange {
    /// Look it up with [`VerifiedRoster::find`] or [`VerifiedRoster::find_removed`].
    pub changed_by: DeviceId,
    pub changed_at: i64,
    /// Why the device that set it isn't trusted, or `None` if it is. A single change that has
    /// a reason here is enough to need a new recovery key.
    pub untrusted: Option<Untrusted>,
}

/// Why a removal doesn't trust what a device did after the reviewed entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untrusted {
    /// The user is removing it now.
    BeingRemoved,
    /// A trusted device removed it. It may have been retired or compromised.
    RemovedEarlier,
    /// An untrusted device removed it. It may well be the user's own, and is listed in
    /// [`RemovalPlan::wrongly_removed`].
    WronglyRemoved,
    /// An untrusted device brought it in; [`RosterDevice::added_by`] says how.
    BroughtIn,
}

/// What removing a device would leave. **The app must show the user
/// [`RemovalPlan::remaining`]**, by name and with when and by whom each was added, and go on
/// only if they recognize every one: each is about to get the new account key. It must also
/// ask about the recovery key if [`RemovalPlan::recovery_key_is_new`], announce a new one if
/// [`RemovalPlan::needs_new_recovery_key`], and tell the user about any device in
/// [`RemovalPlan::wrongly_removed`] and [`RemovalPlan::in_doubt`].
#[derive(Debug, Clone)]
pub struct RemovalPlan {
    me: DeviceId,
    removed: Vec<RosterDevice>,
    remaining: Vec<RosterDevice>,
    in_doubt: Vec<RosterDevice>,
    wrongly_removed: Vec<WronglyRemoved>,
    recovery_changes: Vec<RecoveryChange>,
    /// To a device that isn't in the roster.
    recovery_key_may_be_known: bool,
    is_repair: bool,
    roster: VerifiedRoster,
}

impl RemovalPlan {
    /// The devices that will get the new account key, this one included.
    pub fn remaining(&self) -> &[RosterDevice] {
        &self.remaining
    }

    /// The devices that go: the ones asked for, and any brought in by an untrusted device.
    pub fn removed(&self) -> &[RosterDevice] {
        &self.removed
    }

    /// Those of [`RemovalPlan::removed`] that go only because a device in doubt brought them
    /// in, such as one that was wrongly removed. Tell the user that they have to be paired
    /// again if they are theirs.
    pub fn in_doubt(&self) -> &[RosterDevice] {
        &self.in_doubt
    }

    /// Devices that an untrusted one had removed. They stay out. Tell the user that they were
    /// dropped by a device that isn't trusted, and have to be paired again if they are still
    /// theirs.
    pub fn wrongly_removed(&self) -> &[WronglyRemoved] {
        &self.wrongly_removed
    }

    /// Every time the recovery key was set since the reviewed entry, oldest first.
    pub fn recovery_changes(&self) -> &[RecoveryChange] {
        &self.recovery_changes
    }

    /// The recovery key stays, but isn't the one from the reviewed entry: a device that is
    /// still trusted set it, the last in [`RemovalPlan::recovery_changes`]. **Ask the user
    /// whether they did that.** If not, remove that device too.
    ///
    /// Always false if [`RemovalPlan::needs_new_recovery_key`].
    pub fn recovery_key_is_new(&self) -> bool {
        !self.recovery_changes.is_empty() && !self.needs_new_recovery_key()
    }

    /// The present recovery key can't be relied on, nor any earlier one, and the user must write
    /// down a new one. Either an untrusted device had replaced it, and
    /// [`RemovalPlan::recovery_changes`] says who and why that can't be kept. Or no such change
    /// is listed, and a device that isn't in the roster may know the key, or the plan is a
    /// repair.
    /// [`RemovalPlan::confirm`] then returns [`Confirmed::NeedsRecoveryKey`].
    pub fn needs_new_recovery_key(&self) -> bool {
        self.recovery_key_may_be_known
            || self
                .recovery_changes
                .iter()
                .any(|change| change.untrusted.is_some())
    }

    /// Makes the plan need a new recovery key in any case. Use it when somebody outside the
    /// account may know the present one: there is or was a device that isn't in the roster, or
    /// one is going that got in through a recovery key without the user having said that it is
    /// theirs, which [`VerifiedRoster::events`] shows. A plan that was asked to remove nobody does this by itself.
    pub fn requiring_new_recovery_key(mut self) -> Self {
        self.recovery_key_may_be_known = true;
        self
    }

    /// Signs the removal. `confirmed` are the IDs of the devices the user was shown and
    /// agreed to keep, and must be exactly the remaining ones. If the user rejects one of
    /// them, make a new plan that removes it too.
    pub fn confirm(
        self,
        confirmed: &[DeviceId],
        signer: &DeviceKeys,
        now: i64,
    ) -> Result<Confirmed> {
        let confirmed: HashSet<DeviceId> = confirmed.iter().copied().collect();
        let remaining: HashSet<DeviceId> = self
            .remaining
            .iter()
            .map(|device| device.keys.id())
            .collect();
        if confirmed != remaining || signer.id() != self.me {
            return Err(Error::NotInRoster);
        }
        let needs_new_recovery_key = self.needs_new_recovery_key();
        let removed: Vec<_> = self.removed.iter().map(|device| device.keys.id()).collect();
        if self.is_repair {
            return Ok(Confirmed::NeedsRecoveryKey(IncompleteRemoval {
                roster: self.roster,
                repair: Some(removed),
            }));
        }
        let roster = if removed.is_empty() {
            self.roster
        } else {
            self.roster.with(signer, Change::Remove(removed), now)?
        };
        Ok(if needs_new_recovery_key {
            Confirmed::NeedsRecoveryKey(IncompleteRemoval {
                roster,
                repair: None,
            })
        } else {
            Confirmed::Ready(ConfirmedRoster(roster))
        })
    }
}

/// A removal the user confirmed. Only the [`ConfirmedRoster`] in it can start a rotation.
#[derive(Debug, Clone)]
pub enum Confirmed {
    /// The recovery key stays as it is.
    Ready(ConfirmedRoster),
    NeedsRecoveryKey(IncompleteRemoval),
}

/// A confirmed removal that lacks the new recovery key it needs. It can't be rotated to:
///
/// ```compile_fail,E0308
/// # use daze_crypto::*;
/// fn rotate(key: &AccountKey, removal: IncompleteRemoval, rng: &mut impl rand_core::CryptoRng) {
///     let _ = Rotation::start(key, removal, rng);
/// }
/// ```
#[derive(Debug, Clone)]
pub struct IncompleteRemoval {
    /// With the removal in it, unless this is a repair.
    roster: VerifiedRoster,
    /// The devices that a repair removes. It is signed together with the recovery key.
    repair: Option<Vec<DeviceId>>,
}

impl IncompleteRemoval {
    /// Completes the removal with a key just made by [`RecoveryKey::generate`]. Show it to
    /// the user and have them confirm it, as at setup, before the rotation is committed: from
    /// then on it is the only one that works. If the rotation has to be planned again, the
    /// same key can be used again.
    ///
    /// Fails with [`Error::InvalidRoster`] if the account ever had this key.
    pub fn with_recovery_key(
        self,
        key: &RecoveryKey,
        signer: &DeviceKeys,
        now: i64,
    ) -> Result<ConfirmedRoster> {
        let recovery = key.recipient();
        let change = match self.repair {
            Some(removed) => Change::Repair { recovery, removed },
            None => Change::SetRecovery(recovery),
        };
        self.roster.with(signer, change, now).map(ConfirmedRoster)
    }
}

/// A verified roster after a removal that the user confirmed, with a recovery key that can be
/// relied on. A [`crate::Rotation`] takes nothing else.
#[derive(Debug, Clone)]
pub struct ConfirmedRoster(VerifiedRoster);

impl ConfirmedRoster {
    pub(crate) fn into_roster(self) -> VerifiedRoster {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not every client has to be this one: a hostile one signs what it likes.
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
        assert!(VerifiedRoster::verify(&full, account, &[pin]).is_ok());

        let change = Change::Rename(name);
        roster.entries.push(Entry {
            at: 0,
            signer: device.id(),
            signature: device.sign(&roster.message(0, device.id(), &change)),
            change,
        });
        let longer = roster.to_record().unwrap();
        assert_eq!(
            VerifiedRoster::verify(&longer, account, &[pin]),
            Err(Error::RosterFull)
        );
    }
}
