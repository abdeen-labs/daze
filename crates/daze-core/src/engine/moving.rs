//! Moving events between calendars that can't hand them over, and merging whole calendars.
//!
//! # Moving one event
//!
//! [`crate::moving`] says how an event is made ready for a calendar of another source or
//! account. It is stored there together with an [`EventMove`], which hides the original. The
//! original is deleted, and the move forgotten, once the new event is safe: at once for a local
//! or iCloud calendar, and after Google has taken it for a Google calendar. Until then the
//! original only seems to be gone. If Google refuses the new event and the user gives it up, or
//! the calendar it was to go to disappears, the original shows again.
//!
//! # Merging
//!
//! [`Engine::merge_calendar`] moves everything in a calendar to another one, and then deletes it.
//! That can take long and be interrupted, so it goes in rounds, each of which starts from what
//! is in the calendar at that moment. The calendar is deleted only after a look at all of it
//! finds nothing left. An event that can't be moved stays, and so does the calendar then.
//!
//! Events that involve other people aren't recreated by a merge. It would send out a
//! cancellation for each, or decline it, without the user having seen which.

use tokio::task::block_in_place;

use super::mirroring::Copies;
use super::{ChangeSet, Core, Engine, is_removed, kind, lock};
use crate::error::{DraftField, Error, Result};
use crate::google::Delivery;
use crate::model::{
    AccessRole, Calendar, CalendarId, Event, EventId, Occurrence, OccurrenceKey, SourceKind,
};
use crate::moving::{Company, MoveEffect, edited, effects, is_recreated, prepare, zone_name};
use crate::provider::{Located, SaveRequest, SaveTarget, WriteContext, stored};
use crate::recur::EditScope;
use crate::store::{CalendarMerge, Departure, EventMove, MergeState, PendingMove, StuckEvents};

/// How many events a merge moves before it sends them and looks again. Enough for most
/// calendars, and few enough that nothing else waits long for the editing lock.
const ROUND: usize = 50;

/// What a merge is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeItem {
    pub source: CalendarId,
    pub destination: CalendarId,
    /// How many events are still to be moved, as of the last look.
    pub left: u32,
    /// Set when it stopped because only these are left.
    pub stuck: Option<StuckEvents>,
}

/// The originals of events on their way to another calendar.
#[derive(Default)]
pub(super) struct Departing(Vec<Departure>);

impl Departing {
    pub fn includes(&self, occurrence: &Occurrence) -> bool {
        let root = occurrence.series_id.as_ref();
        self.has(root.unwrap_or(&occurrence.event_id), &occurrence.key)
    }

    fn has(&self, root: &EventId, key: &OccurrenceKey) -> bool {
        self.0.iter().any(|from| from.includes(root, key))
    }
}

/// What came of a round of merging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Round {
    /// There may be more to do right away.
    Progress,
    /// Nothing can be done until something else happens.
    Idle,
}

impl Engine {
    /// What moving the event to `destination` changes besides its calendar.
    pub fn move_effects(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        destination: &CalendarId,
    ) -> Result<Vec<MoveEffect>> {
        let core = &self.core;
        let located = core.locate(event_id, Some(key))?;
        let from = core.calendar(&located.event.calendar_id)?;
        let to = core.calendar(destination)?;
        if !is_recreated(&from, &to) {
            return Ok(Vec::new());
        }
        let device = core.device();
        let context = WriteContext {
            device_zone: &device.zone,
            now: (core.clock)(),
            notify_guests: false,
        };
        let whole = core.provider(from.source)?.complete(&located, &context)?;
        Ok(effects(&whole.whole(), &from, &to))
    }

    /// The calendars that `source` can be merged into. Empty when it can't be merged at all,
    /// because deleting it isn't the user's to do.
    pub fn merge_destinations(&self, source: &CalendarId) -> Result<Vec<Calendar>> {
        let core = &self.core;
        let source = core.calendar(source)?;
        if !can_be_emptied(&source) {
            return Ok(Vec::new());
        }
        let merges = core.store.merges()?;
        // One that others are being merged into has to stay until they are.
        if merges.iter().any(|merge| merge.destination == source.id) {
            return Ok(Vec::new());
        }
        let mut calendars = core.calendars()?;
        calendars.retain(|calendar| {
            calendar.id != source.id
                && calendar.capabilities.edit_events
                && !merges.iter().any(|merge| merge.source == calendar.id)
        });
        Ok(calendars)
    }

    /// Moves every event of `source` to `destination` and then deletes `source`. Returns once
    /// that is done or has to wait, for a connection for example; it then goes on by itself.
    /// See [`Engine::merges`] for how far it is.
    pub async fn merge_calendar(
        &self,
        source: &CalendarId,
        destination: &CalendarId,
    ) -> Result<()> {
        let choices = self.merge_destinations(source)?;
        if !choices.iter().any(|calendar| calendar.id == *destination) {
            return Err(Error::ReadOnly(format!(
                "calendar {source} can't be merged into {destination}"
            )));
        }
        let merge = CalendarMerge {
            source: source.clone(),
            destination: destination.clone(),
            state: MergeState::default(),
        };
        let core = self.core.clone();
        self.run(async move {
            block_in_place(|| core.start_merge(&merge))?;
            core.carry_on().await;
            Ok(())
        })
        .await
    }

    pub fn merges(&self) -> Result<Vec<MergeItem>> {
        let merges = self.core.store.merges()?.into_iter();
        Ok(merges
            .map(|merge| MergeItem {
                source: merge.source,
                destination: merge.destination,
                left: merge.state.left,
                stuck: merge.state.stuck,
            })
            .collect())
    }

    /// Leaves both calendars as they are now. Events that were moved stay moved.
    pub fn stop_merging(&self, source: &CalendarId) -> Result<()> {
        let ended = {
            // A round in progress would go on with what it is doing, up to deleting the calendar.
            let _editing = lock(&self.core.editing);
            self.core.store.end_merge(source)?
        };
        if ended {
            self.core.announce(ChangeSet::CALENDARS);
        }
        Ok(())
    }
}

/// Whether a calendar's events and the calendar itself are the user's to take away.
fn can_be_emptied(calendar: &Calendar) -> bool {
    let can = calendar.capabilities;
    let is_own = match calendar.source {
        SourceKind::Local | SourceKind::ICloud => true,
        // For anyone else, deleting it only takes it off their list.
        SourceKind::Google => {
            let google = calendar.google.as_ref();
            google.is_some_and(|google| google.role == AccessRole::Owner)
        }
        SourceKind::Link | SourceKind::Birthdays => false,
    };
    is_own && can.edit_events && can.delete_calendar
}

impl Core {
    fn start_merge(&self, merge: &CalendarMerge) -> Result<()> {
        // Copies of these events would end up next to the events themselves.
        for rule in self.store.mirroring_rules()? {
            let ends = (rule.source.id.as_ref(), rule.destination.id.as_ref());
            if ends == (Some(&merge.source), Some(&merge.destination)) {
                self.delete_mirroring_rule(&rule.id, false)?;
            }
        }
        self.store.set_merge(merge)?;
        self.announce(ChangeSet::CALENDARS);
        Ok(())
    }

    pub(super) fn departing(&self) -> Result<Departing> {
        let moves = self.store.pending_moves()?.into_iter();
        Ok(Departing(moves.map(|one| one.event.from).collect()))
    }

    pub(super) fn is_departing(&self, located: &Located) -> Result<bool> {
        Ok(self.departing()?.includes(&located.occurrence))
    }

    /// Creates an event in a calendar of another source or account, with `event` as its content,
    /// and takes the original away as soon as that is safe. The caller holds the editing lock.
    pub(super) fn recreate(
        &self,
        (from, to): (&Calendar, &Calendar),
        located: &Located,
        scope: EditScope,
        event: &Event,
        context: &WriteContext<'_>,
    ) -> Result<EventId> {
        if located.series.is_some() && scope == EditScope::ThisEvent {
            return Err(stored::occurrence_cant_move());
        }
        let whole = self.provider(from.source)?.complete(located, context)?;
        let plan = stored::plan_save(&SaveRequest {
            calendar: from,
            event,
            target: Some(SaveTarget {
                located: &whole,
                scope,
                only_time: false,
            }),
            move_to: None,
            context: *context,
        })?;
        let departure = Departure {
            calendar: from.id.clone(),
            event: located.root().id.clone(),
            key: located.occurrence.key.clone(),
            only_following: located.series.is_some() && scope == EditScope::ThisAndFollowing,
            notify_guests: context.notify_guests,
        };
        let whole = edited(&whole.whole(), plan)?;
        let zone = zone_name(context.device_zone);
        let arrival = prepare(&whole, departure.clone(), to, zone, context.now)?;
        let provider = self.provider(to.source)?;
        let id = provider.adopt(to, &arrival, context).map_err(|error| {
            // The rule was fine where it was, so it is the calendar that can't have it.
            match error {
                Error::InvalidRecurrence(why) => Error::InvalidDraft {
                    field: DraftField::Calendar,
                    message: why,
                },
                error => error,
            }
        })?;
        let moves = self.store.pending_moves()?.into_iter();
        let mut own = moves.rev().filter(|one| one.event.from == departure);
        let Some(own) = own.next() else {
            return Err(Error::Other("the move wasn't recorded".to_string()));
        };
        if let Err(error) = self.finish_move(&own) {
            // The original can't be deleted, so the new event has to go again.
            self.take_back(to, &id, &own, context)?;
            return Err(error);
        }
        Ok(id)
    }

    fn take_back(
        &self,
        calendar: &Calendar,
        id: &EventId,
        own: &PendingMove,
        context: &WriteContext<'_>,
    ) -> Result<()> {
        let located = self.locate_whole(id, &own.event.from.key)?;
        let context = WriteContext {
            notify_guests: false,
            ..*context
        };
        self.provider(calendar.source)?.delete(
            calendar,
            &located,
            EditScope::AllEvents,
            &context,
        )?;
        self.store.end_move(own.id)
    }

    /// Finds an event to do something with all of it. A stored one is found even when it has no
    /// occurrence `key` anymore.
    fn locate_whole(&self, id: &EventId, key: &OccurrenceKey) -> Result<Located> {
        let missing = match self.locate_any(id, Some(key)) {
            Err(Error::NotFound(missing)) => missing,
            result => return result,
        };
        let event = self.store.event(id)?.ok_or(Error::NotFound(missing))?;
        let whole = crate::store::WholeEvent {
            overrides: self.store.overrides(&event.calendar_id, id)?,
            event,
        };
        stored::locate_whole(whole, &self.device().zone)
    }

    /// Completes a move if the new event is safe. Returns whether the move is over, one way or
    /// another. The caller holds the editing lock.
    fn finish_move(&self, own: &PendingMove) -> Result<bool> {
        let EventMove { calendar, uid, .. } = &own.event;
        let destination = self.store.calendar(calendar)?;
        let destination = destination.filter(|calendar| !is_removed(calendar));
        let is_safe = match destination {
            None => false,
            Some(calendar) => match calendar.source {
                SourceKind::Google => match self.google.delivery(&calendar, uid)? {
                    Delivery::Waiting | Delivery::Refused(_) => return Ok(false),
                    Delivery::Arrived => true,
                    Delivery::Gone => false,
                },
                SourceKind::Local => !self.store.events_by_uid(&calendar.id, uid)?.is_empty(),
                _ => true,
            },
        };
        if is_safe && !self.take_away(&own.event.from)? {
            return Ok(false);
        }
        if !is_safe {
            self.leave_behind(&own.event.from)?;
        }
        self.store.end_move(own.id)?;
        Ok(true)
    }

    /// Deletes what was replaced. Returns `false` if its calendar isn't there right now.
    fn take_away(&self, from: &Departure) -> Result<bool> {
        let calendar = match self.calendar(&from.calendar) {
            Ok(calendar) => calendar,
            // Its row would be gone, and the move with it, if this were for good.
            Err(Error::NotFound(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        self.check_editable(&calendar)?;
        let (scope, located) = if from.only_following {
            let located = self.locate_any(&from.event, Some(&from.key));
            (EditScope::ThisAndFollowing, located)
        } else {
            let located = self.locate_whole(&from.event, &from.key);
            (EditScope::AllEvents, located)
        };
        let located = match located {
            // Someone deleted it already.
            Err(Error::NotFound(_)) => return Ok(true),
            located => located?,
        };
        let device = self.device();
        let context = WriteContext {
            device_zone: &device.zone,
            now: (self.clock)(),
            notify_guests: from.notify_guests,
        };
        self.remove_event(&calendar, &located, scope, &context)?;
        Ok(true)
    }

    /// Deletes an event. If it was still on its way here from another calendar, the original
    /// goes too: the user deleted the event, not the move.
    pub(super) fn remove_event(
        &self,
        calendar: &Calendar,
        located: &Located,
        scope: EditScope,
        context: &WriteContext<'_>,
    ) -> Result<()> {
        let uid = &located.root().uid;
        self.provider(calendar.source)?
            .delete(calendar, located, scope, context)?;
        for one in self.store.pending_moves()? {
            let is_this = one.event.uid == *uid && one.event.calendar == calendar.id;
            if is_this
                && self.store.events_by_uid(&calendar.id, uid)?.is_empty()
                && self.take_away(&one.event.from)?
            {
                self.store.end_move(one.id)?;
            }
        }
        Ok(())
    }

    /// Completes the moves that can be. Returns whether any was. The caller holds the editing
    /// lock.
    pub(super) fn finish_moves(&self) -> Result<bool> {
        let mut changed = false;
        for own in self.store.pending_moves()? {
            match self.finish_move(&own) {
                Ok(is_over) => changed |= is_over,
                Err(error) => {
                    // Both events exist, and hiding one for good would be worse than showing both.
                    log::warn!("an event couldn't leave its calendar: {}", kind(&error));
                    self.store.end_move(own.id)?;
                    self.leave_behind(&own.event.from)?;
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    /// Keeps a merge from moving an event again that is in the other calendar already.
    fn leave_behind(&self, from: &Departure) -> Result<()> {
        let mut merges = self.store.merges()?.into_iter();
        if let Some(mut merge) = merges.find(|merge| merge.source == from.calendar) {
            merge.state.refused.push(from.event.clone());
            self.store.update_merge(&merge.source, &merge.state)?;
        }
        Ok(())
    }

    /// Sends edits, completes moves and goes on with merges, until all of that has to wait.
    pub(super) async fn carry_on(&self) {
        let _turn = self.carrying_on.lock().await;
        loop {
            self.send_edits().await;
            let finished = block_in_place(|| {
                let _editing = lock(&self.editing);
                self.finish_moves()
            });
            let mut progress = match finished {
                Ok(changed) => changed,
                Err(error) => {
                    log::warn!("unfinished moves: {}", kind(&error));
                    return;
                }
            };
            if progress {
                self.announce(ChangeSet::EVENTS);
            }
            for merge in self.store.merges().unwrap_or_default() {
                match self.merge_round(merge).await {
                    Ok(round) => progress |= round == Round::Progress,
                    Err(error) => log::warn!("merge: {}", kind(&error)),
                }
            }
            if !progress {
                return;
            }
        }
    }

    async fn merge_round(&self, merge: CalendarMerge) -> Result<Round> {
        if merge.state.stuck.is_some() {
            return Ok(Round::Idle);
        }
        let (Ok(source), Ok(destination)) = (
            self.calendar(&merge.source),
            self.calendar(&merge.destination),
        ) else {
            // Not available right now.
            return Ok(Round::Idle);
        };
        if source.source == SourceKind::Google {
            // What someone added elsewhere has to come along, so look before each round.
            self.refresh(&source.id, false).await?;
        }
        block_in_place(|| {
            let round = {
                let _editing = lock(&self.editing);
                // It may have been stopped or changed since.
                let mut merges = self.store.merges()?.into_iter();
                match merges.find(|one| one.source == source.id) {
                    Some(own) if own.destination == destination.id => {
                        self.merge_some(own, &source, &destination)?
                    }
                    _ => Round::Idle,
                }
            };
            if round == Round::Progress {
                self.announce(ChangeSet {
                    reminders: false,
                    ..ChangeSet::ALL
                });
            }
            Ok(round)
        })
    }

    /// Moves some events. The caller holds the editing lock.
    fn merge_some(
        &self,
        merge: CalendarMerge,
        source: &Calendar,
        destination: &Calendar,
    ) -> Result<Round> {
        let mut state = merge.state;
        if self.give_up_refused(source, &mut state)? {
            self.store.update_merge(&source.id, &state)?;
            return Ok(Round::Progress);
        }
        let device = self.device();
        let context = WriteContext {
            device_zone: &device.zone,
            now: (self.clock)(),
            notify_guests: false,
        };
        let departing = self.departing()?;
        let leaves = |from: &Departure| from.calendar == source.id;
        let waits = departing.0.iter().any(leaves)
            || (source.source == SourceKind::Google
                && !self.google.leaving(&source.id)?.is_empty());
        if waits {
            return Ok(Round::Idle);
        }

        let copies = self.copies(&self.calendars()?)?;
        let recreates = is_recreated(source, destination);
        // Looking at everything there ever was takes long, so that comes last.
        for fully in [false, true] {
            let everything = self
                .provider(source.source)?
                .everything(source, fully, &context)?;
            let mut stuck = StuckEvents {
                with_others: 0,
                unsupported: everything.unreadable,
            };
            let mut movable = Vec::new();
            for located in everything.events {
                if is_copy(&copies, &located) {
                    // It goes with the calendar.
                    continue;
                }
                if state.refused.contains(&located.root().id) {
                    stuck.unsupported += 1;
                    continue;
                }
                let company = located.whole().company();
                let is_blocked = if recreates {
                    company != Company::Nobody
                } else {
                    // Only the organizer can move an event to another calendar at Google.
                    source.source == SourceKind::Google && company == Company::Organizer
                };
                if is_blocked {
                    stuck.with_others += 1;
                } else {
                    movable.push(located);
                }
            }
            if !movable.is_empty() {
                let some = movable.len().min(ROUND);
                state.left = (movable.len() - some) as u32;
                for located in &movable[..some] {
                    let id = &located.root().id;
                    let result = self.move_whole((source, destination), located, &context);
                    if let Err(error) = result {
                        log::warn!("an event stays in its calendar: {}", kind(&error));
                        state.refused.push(id.clone());
                    } else if source.source.is_live() && !recreates {
                        // It should be gone now. If it shows up again, moving it does nothing.
                        state.refused.push(id.clone());
                    }
                }
                self.store.update_merge(&source.id, &state)?;
                return Ok(Round::Progress);
            }
            state.left = 0;
            if stuck != StuckEvents::default() {
                state.stuck = Some(stuck);
                self.store.update_merge(&source.id, &state)?;
                return Ok(Round::Progress);
            }
            if !source.source.is_live() {
                break;
            }
        }
        self.replace_calendar(source, destination)?;
        Ok(Round::Progress)
    }

    /// Takes back the events of a merge that Google refused, so they stay where they were.
    /// Returns whether there were any.
    fn give_up_refused(&self, source: &Calendar, state: &mut MergeState) -> Result<bool> {
        let mut changed = false;
        for own in self.store.pending_moves()? {
            let EventMove {
                from,
                calendar,
                uid,
            } = &own.event;
            if from.calendar != source.id {
                continue;
            }
            let Some(calendar) = self.store.calendar(calendar)? else {
                continue;
            };
            if calendar.source == SourceKind::Google
                && let Delivery::Refused(edit) = self.google.delivery(&calendar, uid)?
            {
                self.google.discard(edit)?;
                self.store.end_move(own.id)?;
                state.refused.push(from.event.clone());
                changed = true;
            }
        }
        if source.source == SourceKind::Google {
            for (id, edit) in self.google.leaving(&source.id)? {
                if let Some(edit) = edit {
                    self.google.discard(edit)?;
                    state.refused.push(id);
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    fn move_whole(
        &self,
        (from, to): (&Calendar, &Calendar),
        located: &Located,
        context: &WriteContext<'_>,
    ) -> Result<()> {
        let mut event = located.root().clone();
        event.time = located.time.clone();
        let scope = EditScope::AllEvents;
        if is_recreated(from, to) {
            // Only now is it known whether a changed occurrence has guests of its own.
            if from.source.is_live() && located.series.is_some() {
                let whole = self.provider(from.source)?.complete(located, context)?;
                if whole.whole().company() != Company::Nobody {
                    return Err(Error::ReadOnly("an occurrence has guests".to_string()));
                }
            }
            return self
                .recreate((from, to), located, scope, &event, context)
                .map(|_| ());
        }
        let provider = self.provider(from.source)?;
        provider
            .save(&SaveRequest {
                calendar: from,
                event: &event,
                target: Some(SaveTarget {
                    located,
                    scope,
                    only_time: false,
                }),
                move_to: Some(&to.id),
                context: *context,
            })
            .map(|_| ())
    }

    /// Deletes a calendar that has been emptied. New events go to the other one from now on.
    fn replace_calendar(&self, source: &Calendar, destination: &Calendar) -> Result<()> {
        let default = self.default_calendar()?;
        if default.is_some_and(|(calendar, is_chosen)| is_chosen && calendar.id == source.id) {
            self.choose_default(destination)?;
        }
        // Deleting it at Google can take a while, and nothing is left to merge.
        self.store.end_merge(&source.id)?;
        self.provider(source.source)?.remove_calendar(source)?;
        lock(&self.refreshing).remove(&source.id);
        Ok(())
    }
}

fn is_copy(copies: &Copies, located: &Located) -> bool {
    copies.is_copy(&located.event, located.series.as_ref())
}
