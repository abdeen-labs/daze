//! The account's own list of its devices, which the server can't change.
//!
//! The server also has a list of devices, but believing it would let the server add a device
//! of its own and be handed the next account key. An account key is only ever sealed to a
//! device in this roster, and only accepted from one.
//!
//! # A signed log
//!
//! The roster is a log of changes. Each entry is signed by the device that made the change
//! and contains the hash of the entry before it, so entries can't be inserted, left out,
//! reordered or edited. The log is stored as one record, sealed under the record key
//! ([`RecordKind::ROSTER`]). The sealing keeps it from the server. The signatures protect it
//! from someone who has the record key but shouldn't be in the account anymore: a removed
//! device.
//!
//! | Tag | Change | Value | Who may sign |
//! | --- | --- | --- | --- |
//! | 1 | the account is created | first device's keys 64, [`RecoveryRecipient`] 96 | that device; only as entry 0 |
//! | 2 | a device is added | its keys 64 | a member |
//! | 3 | devices are removed | their IDs, 16 each | a member not among them |
//! | 4 | the recovery key is replaced | [`RecoveryRecipient`] 96, with a login key the log hasn't had | a member |
//! | 5 | a device names itself | UTF-8 | a member |
//! | 6 | a device joins by recovery | its keys 64 | the current recovery login key |
//! | 7 | the roster is repaired | the new [`RecoveryRecipient`] 96, as for tag 4, then the IDs of the devices removed, 16 each, or none | a member not among them |
//!
//! A member is a device added before the entry and not removed before it. A device ID that was
//! removed can never come back; a device that returns makes new keys. Nor can a recovery key
//! that was replaced, whoever asks for it: it may have been replaced because it leaked.
//!
//! The signed message is the field list `daze roster entry v1`, account ID (16), sequence
//! number (`u64`, from 0), previous entry's hash (32, zeros for entry 0), time (`i64` Unix
//! seconds), signer's device ID (16; the joining device's for tag 6), tag (1), value. An
//! entry's hash is the SHA-256 of the fields `daze roster hash v1`, the signed message, the
//! signature (64).
//!
//! The record's body is version `1`, a `u16` count, then for each entry: time 8, signer 16,
//! tag 1, value length `u16`, value, signature 64. An unknown tag makes the roster unreadable:
//! skipping a change nobody understands wouldn't be safe.
//!
//! # Limits
//!
//! The log only grows, and the server takes records up to a certain size. Without limits a
//! member could fill it, with new names for itself for instance, until no entry that removes
//! that member fits. So room is kept for the entries that matter in such a case. An entry
//! that breaks these limits makes the log invalid. The size is that of the record's body, with
//! the entry in it.
//!
//! | Entry | Largest size | Members before it |
//! | --- | --- | --- |
//! | a device is added, or names itself | 160 KiB | for an addition, fewer than 64 |
//! | the recovery key is replaced, a device joins by recovery, a repair that removes nobody | 192 KiB | for joining, fewer than 80 |
//! | devices are removed, also by a repair; the recovery key is replaced right after that, by the same device | any | any |
//!
//! **A removal always fits.** Past 192 KiB each entry is a removal or the one new recovery key
//! after it, and nobody can come in. There are at most 80 members then. Each removal takes away
//! at least one, and never the last, as nobody can remove themselves. For each device it
//! removes, a removal has 16 bytes, and with its other 91 and a new recovery key of 187 it
//! can't take more than 294 per device; a repair takes less. So the body never exceeds 192 KiB + 79 × 294 bytes,
//! about 215 KiB, whatever the members do.
//!
//! **Nor can a member keep the user from recovering**, unless it replaces the recovery key,
//! which a member may do anyway. While it doesn't, it can only remove devices beyond 160 KiB:
//! at most 63 of them, as it can add none, which takes 7 KiB of the 32 that joining has. And it
//! can't add members beyond 64, which leaves places for 16 that join.
//!
//! What a hostile member used up stays used up. If it was all of it, no device can be added
//! after its removal except by recovery, and the user needs a new account in the long run.
//!
//! # Trust
//!
//! Signatures alone prove little, since anyone can create a log. A device therefore keeps a
//! [`RosterPin`], the number and hash of the last entry it accepted, in its Keychain, and
//! accepts only a log that contains it. An older log lacks the entry, and a different one has
//! another hash there. The first pin arrives with the account key: whoever seals the key
//! seals the roster's head with it ([`crate::ReceivedKey`]). The first device pins the log it
//! creates.
//!
//! Move the pin forward whenever a longer log is verified. Keep a second one, the *reviewed*
//! pin, that moves only when the app has shown the user the devices in that log. Tell the
//! user about every device that appears after it.
//!
//! # Whom a removal trusts
//!
//! A stolen device can, before it is removed, add an accomplice, replace the recovery key, or
//! remove honest devices to make *them* look suspect. [`VerifiedRoster::plan_removal`] sorts
//! this out for everything after the reviewed pin; what is at or before it stands.
//!
//! The device that makes the plan is trusted: it is the one in the user's hands.
//!
//! A device was *brought in* by the one that added it or, if it joined by recovery, by the one
//! that set the recovery key it used. This counts only if that addition, or that setting of
//! the key, came after the pin.
//!
//! 1. **Untrusted** are the devices being removed now, every device removed before, and any
//!    brought in by an untrusted one, except the device that makes the plan. All others are **trusted**. The untrusted that are still
//!    members are removed; the trusted are what remains, for the user to confirm.
//! 2. **Distrusted**, among the untrusted, are the devices being removed now, those whose
//!    removal a trusted device signed, and any brought in by a distrusted one. Whether such a
//!    device was retired or compromised can't be told.
//! 3. The other untrusted ones are **in doubt**: they were removed by an untrusted device, or
//!    brought in by a device in doubt. Nothing says that they are hostile, and nothing says
//!    that they aren't. They are reported, never reinstated and never kept.
//! 4. The **recovery key** is kept only if trusted devices made every change to it since the
//!    pin. If not, the user must get a new one. No earlier key is ever made valid again:
//!    otherwise, whoever got an honest device removed could bring back a leaked key that this
//!    device had replaced.
//!
//! A removal of no device at all replaces only the keys, and always needs a new recovery key.
//! It is for a device that has the account key without being in the roster. A likely way to
//! get there is to log in with the recovery key and never sign itself in. Such a device could
//! open the next backup copy too, and with it the new account key, if the recovery key stayed.
//!
//! The result doesn't depend on the order in which the rules are applied. Rule 1 doesn't ask
//! who signed a removal, so it needs nothing from rule 2, and rule 2 takes the outcome of
//! rule 1 as given. Each only ever adds devices to its set, so each has one smallest
//! solution. A device is brought in by one that was there before it, so a single pass through
//! the log finds that solution, even where two devices account for each other: one that
//! added its own remover is in doubt, and so is the remover.
//!
//! # Repairing a spoiled roster
//!
//! Every member has the record key and can overwrite the roster's record with garbage, or with
//! a log that the others refuse. Nobody could then add a removal to it. So a member may go on
//! from the last roster that it verified itself: [`VerifiedRoster::plan_repair`]. A repair is
//! always part of a [`crate::Rotation`], confirmed by the user like any removal, and always
//! has a new recovery key. In the log it is one entry of its own kind.
//!
//! To a device that had seen no more than the repairing one, the repaired log simply is a
//! continuation. But another may have verified entries that were added before the record was
//! spoiled and that the repairing device never saw. These are missing in the repaired log, and
//! to this device it looks like a rollback. [`crate::ReceivedKey::finish_after_repair`] accepts
//! it only if all of this holds, and otherwise it is an alarm:
//!
//! 1. It came with a new account key, signed by a device in the roster that this one trusts.
//! 2. The two logs are the same up to some entry, and the next one in the new log is a repair,
//!    signed by a member *of the roster that this device trusts*, not just of the older one.
//! 3. No device that this one knows to be removed is in the new roster or signed anything
//!    since the two logs parted.
//! 4. No recovery key set since then is one that this device has seen in its own log.
//!
//! **This gives a hostile member nothing that it can't do anyway.** It can make a repair that
//! drops entries, and what follows for the others is that some devices are out, that the
//! recovery key is one the member chose, and that names are lost. Ordinary entries do all of
//! that. What they can't do, a repair can't either: a removed device can't sign one, by rule 2,
//! and can't be brought back by an accomplice, by rule 3; and a recovery key that was replaced
//! doesn't return, by rule 4. An ordinary entry signed for another occasion, such as a removal
//! that lost a race, can't pass for a repair, as the kind of entry is signed.
//!
//! What the repairing device never saw is lost, and nothing of it silently:
//!
//! - A device that was added there **loses access**. The repairing device can't tell it from an
//!   intruder. It shows up there as one that only the server lists, and on devices that knew it
//!   in [`AcceptedRepair::dropped`]. It has to be paired again.
//! - A recovery key that was set there is replaced by the new one, like any other.
//! - The *reviewed* pin moves back to the last common entry if it was after it. So everything
//!   that comes with the repair counts as not yet seen by the user.
//! - A removal there can't be an ordinary one, since that comes with a new account key, without
//!   which nobody can repair anything. If a hostile member wrote one into the record alone,
//!   the devices that saw it refuse, by rule 3, a repair that keeps the device. They have to
//!   be paired again. Undoing removals would be worse.
//!
//! Who spoiled the record can't be told: any member could have, and the server too. Removing
//! nobody leaves the culprit in, to do it again. And a device can repair only if it verified a
//! roster under the present account key; one that missed the last rotation has to wait for
//! another to do it.
//!
//! # What remains a matter of trust
//!
//! - All members are equal. A stolen, unlocked device can remove the others before they remove
//!   it. The recovery key is the answer to that, or a new account.
//! - The server can withhold new entries. A device then acts on an old roster, though never
//!   one older than its pin. Removing a device through [`crate::Rotation`] can't go wrong
//!   this way unnoticed: the server refuses a roster that isn't based on its latest version,
//!   and a server that lies about that only splits the account's history, after which the
//!   devices refuse each other's rosters ([`Error::RosterNotTrusted`]).
//! - A device that was offline trusts, on its next sync, any continuation of its pinned log
//!   that is signed by the members it knew. See [`crate::rotation`] for what a removed device
//!   and the server can do together with that.
//! - A new device trusts the device that approved it, and one that recovers trusts whoever
//!   made the backup copy: a device that knew the recovery PSK.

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

/// A roster whose every signature was checked and which contains the entries this device
/// already trusted. The only ways to get one are to create an account, to verify a log
/// against a pin, and to add an entry to one that is verified.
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

    /// Adds a device whose keys a pairing proved genuine. One that is already there stays as
    /// it is, so that a pairing can be repeated.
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

    /// Works out what removing `remove` leaves, for the user to confirm. The [module
    /// documentation](self) has the rules.
    ///
    /// `remove` may be empty, to replace only the keys because a device that isn't in the
    /// roster may have them. The plan can still remove devices then, if one that was removed
    /// earlier had brought them in, and it needs a new recovery key.
    ///
    /// This can undo something harmless, done by a device that was simply retired. The user
    /// sees that in the plan and can do it again.
    ///
    /// Sync first, so that the roster is the latest one.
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

    /// Plans a repair: like [`VerifiedRoster::plan_removal`], but to be written over a roster on
    /// the server that can't be opened or verified. See the [module documentation](self).
    ///
    /// Call it on the last roster that this device verified, and only if the user wants it:
    /// a device that was added since then loses access. `remove` may be empty, but
    /// then whoever spoiled the roster can do it again. It always needs a new recovery key, as
    /// the present one may have been replaced in what this device can't see.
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
