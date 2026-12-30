//! Unconfirmed device lineage analysis for cascading removals and recovery key rotation.
//!
//! # Trust invariant
//!
//! **Only explicit user confirmation on this device clears suspicion on this device**—either
//! via [`crate::SyncClient::mark_reviewed`] or by confirming a removal (which names every
//! remaining device). Confirmation covers only the devices and roster history up to that
//! snapshot; it is never inherited at pairing, inferred transitively from introducers, or
//! satisfied by rotating the recovery key. A newly joined device initially confirms only
//! itself. Once all prior entries are confirmed, subsequent actions performed directly on
//! this device (approving a device, rotating the recovery key) are self-confirmed.
//!
//! Because mandating a new recovery key is disruptive, suspicion requires an unconfirmed
//! *admission chain* tracing back to a recovery key: starting from a device and walking
//! `AddedBy::Device` edges (including through removed devices) until hitting the first
//! locally confirmed device. If any node in that unconfirmed chain joined via `RecoveryKey`,
//! the active recovery key must be rotated when:
//!
//! 1. such a device is being removed;
//! 2. such a device was removed since the last local confirmation by a departing device (or
//!    transitively by a device removed by a departing device)—whereas removal by a remaining
//!    device was already adjudicated there under the same rule; or
//! 3. any device covered by (1) or (2), regardless of admission path, replaced the active
//!    recovery key since the last local confirmation.
//!
//! Consequently, devices added solely through pairing chains can be removed without rotating
//! the recovery key, as can a recovered device once explicitly confirmed on this device.
//!
//! # Completeness
//!
//! An attacker holding the recovery key can enter the signed roster only via an `AddedBy::RecoveryKey`
//! entry, which remains permanently in the append-only roster and propagates through every
//! descendant's admission chain. Case 1 catches direct/descendant removal unless explicitly
//! confirmed locally; Case 2 catches attackers who removed their recovery-joined foothold
//! after admitting a paired device; Case 3 catches key replacements by untrusted devices.

use std::collections::{HashMap, HashSet};

use daze_crypto::{
    AddedBy, DeviceId, RemovalPlan, RosterDevice, RosterEntry, RosterEvent, VerifiedRoster,
};

use crate::Result;
use crate::client::Session;
use crate::state::State;

pub(crate) struct Suspects<'a> {
    roster: &'a VerifiedRoster,
    me: DeviceId,
    /// Confirmed device IDs in string form.
    confirmed: HashSet<String>,
    /// Roster sequence number of the last confirmation, or origin (0).
    since: u64,
    never_confirmed: bool,
    /// Maps each removed device ID to `(roster_sequence, remover_device_id)`.
    removals: HashMap<DeviceId, (u64, DeviceId)>,
}

impl<'a> Suspects<'a> {
    pub fn new(session: &'a Session, state: &dyn State) -> Result<Self> {
        let identity = &session.identity;
        let roster = &session.roster;
        let mut removals = HashMap::new();
        for (at, entry) in (0..).zip(roster.events()) {
            for event in entry.events {
                if let RosterEvent::Removed(id) = event {
                    removals.insert(id, (at, entry.by));
                }
            }
        }
        Ok(Self {
            roster,
            me: session.me(),
            confirmed: crate::client::reviewed(state)?.into_iter().collect(),
            since: if identity.never_reviewed {
                roster.origin().sequence()
            } else {
                identity.reviewed_pin.sequence()
            },
            never_confirmed: identity.never_reviewed,
            removals,
        })
    }

    fn added_by(&self, id: DeviceId) -> Option<AddedBy> {
        let device = self.roster.find(id);
        let device = device.or_else(|| self.roster.find_removed(id));
        device.map(|device| device.added_by)
    }

    fn is_confirmed(&self, id: DeviceId) -> bool {
        id == self.me || self.confirmed.contains(&id.to_string())
    }

    /// Walks `id` and its `AddedBy::Device` ancestors up to the first confirmed device.
    fn way_in(&self, id: DeviceId) -> impl Iterator<Item = DeviceId> {
        let next = |id: &DeviceId| match self.added_by(*id)? {
            AddedBy::Device(by) => Some(by),
            AddedBy::Itself | AddedBy::RecoveryKey => None,
        };
        // Admission graph is a DAG (introducers precede introducees), so iteration terminates.
        std::iter::successors(Some(id), next).take_while(|id| !self.is_confirmed(*id))
    }

    fn may_know_key(&self, id: DeviceId) -> bool {
        let mut way = self.way_in(id);
        way.any(|id| self.added_by(id) == Some(AddedBy::RecoveryKey))
    }

    /// Returns unconfirmed members that must cascade-remove with `remove` because they were
    /// admitted by (or via a recovery key set by) a target in `remove`. Supplements
    /// `VerifiedRoster::plan_removal`, which only walks entries after `reviewed_pin`.
    ///
    /// Never cascades to this device's own direct introducer (it remains listed for explicit
    /// confirmation). On unreviewed recovered devices, also cascades through any previously
    /// removed device.
    pub fn brought_in_by(&self, remove: &[DeviceId]) -> Vec<DeviceId> {
        let my_way = self.added_by(self.me);
        let is_recovered = self.never_confirmed && my_way == Some(AddedBy::RecoveryKey);
        let goes =
            |id: DeviceId| remove.contains(&id) || is_recovered && self.removals.contains_key(&id);
        let members = self.roster.devices().iter().map(|device| device.keys.id());
        members
            .filter(|id| !remove.contains(id))
            .filter(|id| {
                // Explicitly targeted devices trigger cascade even if confirmed or our introducer.
                let mut from = Some(*id);
                while let Some(id) = from {
                    if goes(id) {
                        return true;
                    }
                    if self.is_confirmed(id) || my_way == Some(AddedBy::Device(id)) {
                        return false;
                    }
                    from = match self.added_by(id) {
                        Some(AddedBy::Device(by)) => Some(by),
                        Some(AddedBy::RecoveryKey) => self.setter_of_key_used_by(id),
                        _ => None,
                    };
                }
                false
            })
            .collect()
    }

    /// Returns the device that set the recovery key used to admit `id`, or `None` if it was
    /// still the account's original recovery key.
    fn setter_of_key_used_by(&self, id: DeviceId) -> Option<DeviceId> {
        let mut setter = None;
        for entry in self.roster.events().skip(1) {
            if entry.events.contains(&RosterEvent::CameIn(id)) {
                return setter;
            }
            if entry.events.contains(&RosterEvent::RecoveryKeySet) {
                setter = Some(entry.by);
            }
        }
        None
    }

    /// Returns true if the departing devices require rotating the recovery key.
    pub fn may_know_recovery_key(&self, plan: &RemovalPlan) -> bool {
        let leaving: HashSet<DeviceId> = plan.removed().iter().map(id_of).collect();
        let was_thrown_out = |id: DeviceId| {
            let removal = self.removals.get(&id);
            removal.is_some_and(|(at, _)| *at > self.since) && self.is_open(id, &leaving)
        };
        let mut thrown_out = self.removals.keys().filter(|id| was_thrown_out(**id));
        let changes = self.key_changes();
        let set_by = changes.last().map(|change| change.by);
        leaving.iter().any(|id| self.may_know_key(*id))
            || thrown_out.any(|id| self.may_know_key(*id))
            || set_by.is_some_and(|by| leaving.contains(&by) || self.is_open(by, &leaving))
    }

    /// Returns true if `id` was removed directly or transitively by a device in `leaving`.
    fn is_open(&self, id: DeviceId, leaving: &HashSet<DeviceId>) -> bool {
        let remover = |id: &DeviceId| self.removals.get(id).map(|(_, by)| *by);
        // Removals are strictly ordered in time, so the remover chain is acyclic.
        let mut removers = std::iter::successors(remover(&id), remover);
        removers.any(|by| leaving.contains(&by))
    }

    /// Returns unconfirmed recovery key replacement entries, oldest first. Excludes changes
    /// prior to this device's own recovery join (since the user possessed that key).
    pub fn key_changes(&self) -> Vec<RosterEntry> {
        let typed = self.added_by(self.me) == Some(AddedBy::RecoveryKey);
        let mut all = Vec::new();
        for (at, entry) in (0..).zip(self.roster.events()) {
            if typed && entry.events.contains(&RosterEvent::CameIn(self.me)) {
                all.clear();
            }
            if at > self.since && entry.events.contains(&RosterEvent::RecoveryKeySet) {
                all.push(entry);
            }
        }
        all
    }
}

fn id_of(device: &RosterDevice) -> DeviceId {
    device.keys.id()
}
