//! What this device's user hasn't confirmed, and what follows from it for a removal.
//!
//! # The rule
//!
//! **Only an explicit confirmation by the user on this device clears suspicion on this device.**
//! They confirm by saying that they recognize every device in the list
//! ([`crate::SyncClient::mark_reviewed`]), or by agreeing to a removal, which names every device
//! that stays. A confirmation covers the devices in that list and what the list says up to there,
//! and nothing that came later. It isn't inherited at pairing, it isn't inferred from who let in
//! whom, and a new recovery key doesn't stand in for it. A device that has just come into the
//! account has confirmed only itself. What the user does on this device once they have confirmed
//! all there was, such as approving another device or setting a new recovery key, is confirmed by
//! their doing it, and confirms nothing else.
//!
//! Suspicion costs a new recovery key, so it takes more than being unconfirmed: the *way in* of a
//! device has to lead to the recovery key. The way in is the device itself, the one that let it
//! in, the one that let that one in, and so on, also through devices that are gone, as far as the
//! first that the user has confirmed. If one of these came in with a recovery key, whichever it
//! was, somebody typed it who may not be the user. The present key then has to go when
//!
//! 1. such a device is removed, or
//! 2. such a device was thrown out, since the last confirmation, by one that is going now, or by
//!    one that was itself thrown out by one that is going now, and so on. If a device that stays
//!    had removed the one in question, the user has answered for it there, by this same rule. Or
//! 3. one of which 1 or 2 says that it goes, whatever its way in, set the present key since the
//!    last confirmation.
//!
//! So a device that was only ever paired, by devices that were only ever paired, is removed without
//! a new key, by any device, confirmed or not. So is the user's own recovered Mac on a device where
//! they have confirmed it.
//!
//! # Why nothing slips through
//!
//! Someone who has the recovery key gets into the list only with an entry that says so, and
//! whomever they let in has that entry in their way in. Entries are never taken out. So whatever
//! they do to each other or to the key, any of them that is removed is a case of 1, unless the user
//! has said on this very device that it is theirs. Case 2 is for when only a device with another
//! way in is left to be found, and case 3 for a device that didn't need the key to replace it.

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
    /// As text, as they are stored.
    confirmed: HashSet<String>,
    /// The last entry that a confirmation covers, or entry 0.
    since: u64,
    never_confirmed: bool,
    /// When each removed device was removed, and by whom.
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

    /// The device and those through which it came in, up to the first that is confirmed.
    fn way_in(&self, id: DeviceId) -> impl Iterator<Item = DeviceId> {
        let next = |id: &DeviceId| match self.added_by(*id)? {
            AddedBy::Device(by) => Some(by),
            AddedBy::Itself | AddedBy::RecoveryKey => None,
        };
        // Each was there before the one it let in, so this ends.
        std::iter::successors(Some(id), next).take_while(|id| !self.is_confirmed(*id))
    }

    fn may_know_key(&self, id: DeviceId) -> bool {
        let mut way = self.way_in(id);
        way.any(|id| self.added_by(id) == Some(AddedBy::RecoveryKey))
    }

    /// The members that go with `remove`, because one of these had let them in, or had set the
    /// recovery key that let them in, and the user hasn't confirmed them. The plan itself finds only those that came after the reviewed entry, and on
    /// a device whose user never confirmed anything that entry says nothing.
    ///
    /// The device that let this one in stays: they would have it in their hands and no reason to
    /// expect it gone. It is still named among those to confirm.
    ///
    /// On a device that came in with the recovery key, those go too whose way in leads through any
    /// device that is gone.
    pub fn brought_in_by(&self, remove: &[DeviceId]) -> Vec<DeviceId> {
        let my_way = self.added_by(self.me);
        let is_recovered = self.never_confirmed && my_way == Some(AddedBy::RecoveryKey);
        let goes =
            |id: DeviceId| remove.contains(&id) || is_recovered && self.removals.contains_key(&id);
        let members = self.roster.devices().iter().map(|device| device.keys.id());
        members
            .filter(|id| !remove.contains(id))
            .filter(|id| {
                // One to be removed counts even if it is confirmed or let this device in.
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

    /// Who had set the recovery key with which this device came in, unless it was still the one that
    /// the account was made with: that was the user's.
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

    /// Whether the user has to be asked for a new recovery key on account of who goes.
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

    /// Whether the device was thrown out by one that is going now, or by one of which the same is
    /// true.
    fn is_open(&self, id: DeviceId, leaving: &HashSet<DeviceId>) -> bool {
        let remover = |id: &DeviceId| self.removals.get(id).map(|(_, by)| *by);
        // Each was removed later than the one before, so this ends.
        let mut removers = std::iter::successors(remover(&id), remover);
        removers.any(|by| leaving.contains(&by))
    }

    /// Every time the recovery key was replaced that the user hasn't confirmed, oldest first,
    /// whoever did it. Not what came before they typed the key on this device: that was the one in
    /// force then, and they had it.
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
