//! Cross-calendar event moves (recreate-and-delete) and full calendar merges.
//!
//! # Moving one event
//!
//! [`crate::moving`] adapts an event for a calendar on a different source or account. The
//! recreated event is stored in the destination together with an [`EventMove`] record that
//! hides the original. Once the destination event is durably saved—immediately for local or
//! iCloud calendars, and after Google accepts the insert for Google calendars—the original is
//! deleted and the move record is removed. Until then, the original is merely hidden: if
//! Google rejects the new event and the user discards it, or if the destination calendar
//! disappears, the original becomes visible again.
//!
//! # Merging
//!
//! [`Engine::merge_calendar`] moves all events from one calendar into another and deletes the
//! source calendar once empty. Because a merge may be large or interrupted, it runs in
//! bounded rounds, each starting from the source calendar's current state. The source
//! calendar is deleted only after a full scan confirms no events remain; any event that
//! cannot be moved stays in place, and the source calendar is kept.
//!
//! A merge never recreates events that involve other attendees, since doing so would
//! automatically send cancellations or decline invitations without the user reviewing each
//! event.

use tokio::task::block_in_place;

use super::mirroring::Copies;
use super::{ChangeSet, Core, Engine, is_removed, kind, lock};
use crate::error::{DraftField, Error, Result};
use crate::google::Delivery;
use crate::model::{
    AccessRole, Calendar, CalendarId, Event, EventId, Occurrence, OccurrenceKey, SourceKind,
};
use crate::moving::{
    Arrival, Company, MoveEffect, edited, effects, is_recreated, prepare, zone_name,
};
use crate::provider::{Located, SaveRequest, SaveTarget, WriteContext, stored};
use crate::recur::EditScope;
use crate::store::{CalendarMerge, Departure, EventMove, MergeState, PendingMove, StuckEvents};

/// Maximum events moved per merge round before flushing edits and rescanning. Large enough
/// for most calendars, yet small enough to avoid holding the editing lock for long.
const ROUND: usize = 50;

/// Status of an active calendar merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeItem {
    pub source: CalendarId,
    pub destination: CalendarId,
    /// Estimated number of remaining events to move as of the last scan.
    pub left: u32,
    /// Present when the merge stopped because only unmovable events remain.
    pub stuck: Option<StuckEvents>,
}

/// Originals of events currently moving to another calendar.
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

/// Outcome of a single merge round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Round {
    /// Work was performed and another round may be able to continue immediately.
    Progress,
    /// No further progress can be made until external state changes (e.g., network sync).
    Idle,
}

impl Engine {
    /// Returns the side effects of moving the event to `destination` beyond changing its calendar.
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

    /// Returns the calendars that `source` can be merged into, or an empty list if `source`
    /// cannot be merged (for example, when the user cannot delete it).
    pub fn merge_destinations(&self, source: &CalendarId) -> Result<Vec<Calendar>> {
        let core = &self.core;
        let source = core.calendar(source)?;
        if !can_be_emptied(&source) {
            return Ok(Vec::new());
        }
        let merges = core.store.merges()?;
        // A calendar that is currently a merge destination cannot be merged away until those merges finish.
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

    /// Moves all events from `source` to `destination` and deletes `source` once empty. Returns
    /// when the merge finishes or must wait (e.g., for network sync), after which it continues
    /// automatically in the background. See [`Engine::merges`] for current progress.
    pub async fn merge_calendar(
        &self,
        source: &CalendarId,
        destination: &CalendarId,
    ) -> Result<()> {
        let choices = self.merge_destinations(source)?;
        if !choices.iter().any(|calendar| calendar.id == *destination) {
            return Err(Error::ReadOnly(format!(
                "calendar {source} cannot be merged into {destination}"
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

    /// Cancels an active merge, leaving both calendars as they are. Already-moved events remain in the destination.
    pub fn stop_merging(&self, source: &CalendarId) -> Result<()> {
        let ended = {
            // Hold the editing lock so an in-progress round cannot delete the source calendar after cancellation.
            let _editing = lock(&self.core.editing);
            self.core.store.end_merge(source)?
        };
        if ended {
            self.core.announce(ChangeSet::CALENDARS);
        }
        Ok(())
    }
}

/// Returns whether the user owns the calendar and can move its events and delete it.
fn can_be_emptied(calendar: &Calendar) -> bool {
    let can = calendar.capabilities;
    let is_own = match calendar.source {
        SourceKind::Local | SourceKind::ICloud => true,
        // For non-owners, removing a Google calendar only unsubscribes from their list.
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
        // Remove any mirroring rule between source and destination to avoid leaving duplicate copies.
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

    /// Recreates an event in a calendar on another source or account using `event` as its
    /// content, then deletes the original once the destination write is safe. Caller must hold
    /// the editing lock.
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
            only_this: false,
            notify_guests: context.notify_guests,
        };
        let whole = edited(&whole.whole(), plan)?;
        let zone = zone_name(context.device_zone);
        let arrival = prepare(&whole, Some(departure), to, zone, context.now, true)?;
        self.take_in(to, &arrival, context)
    }

    /// Stores an adapted event in `to`, then deletes the replaced source event after the
    /// destination write succeeds. Caller must hold the editing lock.
    pub(super) fn take_in(
        &self,
        to: &Calendar,
        arrival: &Arrival,
        context: &WriteContext<'_>,
    ) -> Result<EventId> {
        let provider = self.provider(to.source)?;
        let id = provider.adopt(to, arrival, context).map_err(|error| {
            // The recurrence rule was valid in the source calendar, so attribute rejection to the destination calendar.
            match error {
                Error::InvalidRecurrence(why) => Error::InvalidDraft {
                    field: DraftField::Calendar,
                    message: why,
                },
                error => error,
            }
        })?;
        let Some(departure) = &arrival.from else {
            return Ok(id);
        };
        let moves = self.store.pending_moves()?.into_iter();
        let mut own = moves.rev().filter(|one| one.event.from == *departure);
        let Some(own) = own.next() else {
            return Err(Error::Other("failed to record event move".to_string()));
        };
        if let Err(error) = self.finish_move(&own) {
            // The original could not be deleted, so roll back the newly created event.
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

    /// Locates an event for whole-event operations. Stored events are found even if `key` no
    /// longer matches an occurrence.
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

    /// Finalizes a pending move once the destination event is durably saved. Returns whether the
    /// move record was resolved (completed or aborted). Caller must hold the editing lock.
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

    /// Deletes the source event replaced by a move. Returns `false` if the source calendar is currently unavailable.
    fn take_away(&self, from: &Departure) -> Result<bool> {
        let calendar = match self.calendar(&from.calendar) {
            Ok(calendar) => calendar,
            // If the calendar were permanently deleted, its row and the move record would have cascaded.
            Err(Error::NotFound(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        self.check_editable(&calendar)?;
        let (scope, located) = if from.only_following || from.only_this {
            let scope = if from.only_this {
                EditScope::ThisEvent
            } else {
                EditScope::ThisAndFollowing
            };
            (scope, self.locate_any(&from.event, Some(&from.key)))
        } else {
            let located = self.locate_whole(&from.event, &from.key);
            (EditScope::AllEvents, located)
        };
        let located = match located {
            // Already deleted externally.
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

    /// Deletes an event. If it is the destination of an in-flight cross-calendar move, also
    /// deletes the hidden original so the user's deletion applies to the whole event.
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

    /// Finalizes all pending moves whose destinations are ready. Returns whether any move was
    /// resolved. Caller must hold the editing lock.
    pub(super) fn finish_moves(&self) -> Result<bool> {
        let mut changed = false;
        for own in self.store.pending_moves()? {
            match self.finish_move(&own) {
                Ok(is_over) => changed |= is_over,
                Err(error) => {
                    // Both copies now exist; exposing both is better than hiding the original permanently.
                    log::warn!(
                        "failed to remove moved event from source calendar: {}",
                        kind(&error)
                    );
                    self.store.end_move(own.id)?;
                    self.leave_behind(&own.event.from)?;
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    /// Marks an event as refused in any active merge from its source calendar so it is not retried.
    fn leave_behind(&self, from: &Departure) -> Result<()> {
        let mut merges = self.store.merges()?.into_iter();
        if let Some(mut merge) = merges.find(|merge| merge.source == from.calendar) {
            merge.state.refused.push(from.event.clone());
            self.store.update_merge(&merge.source, &merge.state)?;
        }
        Ok(())
    }

    /// Pushes pending edits, finalizes ready moves, and advances active merges until no immediate progress remains.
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
                    log::warn!("failed to finish pending moves: {}", kind(&error));
                    return;
                }
            };
            if progress {
                self.announce(ChangeSet::EVENTS);
            }
            for merge in self.store.merges().unwrap_or_default() {
                match self.merge_round(merge).await {
                    Ok(round) => progress |= round == Round::Progress,
                    Err(error) => log::warn!("calendar merge failed: {}", kind(&error)),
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
            // One of the calendars is temporarily unavailable.
            return Ok(Round::Idle);
        };
        if source.source == SourceKind::Google {
            // Refresh Google sources before each round so events added on other devices are included.
            self.refresh(&source.id, false).await?;
        }
        block_in_place(|| {
            let round = {
                let _editing = lock(&self.editing);
                // Re-check in case the merge was stopped or changed while awaiting refresh.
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

    /// Moves up to `ROUND` events from `source` to `destination`. Caller must hold the editing lock.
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
        // Full-history scans on live calendars are expensive, so check the recent window first.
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
                    // Mirrored copies are discarded when the source calendar is deleted.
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
                    // Google Calendar only allows the organizer to move an event to another calendar.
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
                        log::warn!(
                            "failed to move event from source calendar: {}",
                            kind(&error)
                        );
                        state.refused.push(id.clone());
                    } else if source.source.is_live() && !recreates {
                        // Live same-source moves take effect immediately; if the event reappears, do not retry it.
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

    /// Discards Google-rejected edits belonging to a merge from `source` so the original events
    /// remain in place. Returns whether any rejected edits were cleared.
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
            // Inspect detached occurrences for attendees before recreating a live recurring series.
            if from.source.is_live() && located.series.is_some() {
                let whole = self.provider(from.source)?.complete(located, context)?;
                if whole.whole().company() != Company::Nobody {
                    return Err(Error::ReadOnly(
                        "a modified occurrence has guests".to_string(),
                    ));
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

    /// Deletes an emptied source calendar and transfers the default-calendar setting if it pointed there.
    fn replace_calendar(&self, source: &Calendar, destination: &Calendar) -> Result<()> {
        let default = self.default_calendar()?;
        if default.is_some_and(|(calendar, is_chosen)| is_chosen && calendar.id == source.id) {
            self.choose_default(destination)?;
        }
        // Remote deletion on Google may take time, and the merge itself is already complete.
        self.store.end_merge(&source.id)?;
        self.provider(source.source)?.remove_calendar(source)?;
        lock(&self.refreshing).remove(&source.id);
        Ok(())
    }
}

fn is_copy(copies: &Copies, located: &Located) -> bool {
    copies.is_copy(&located.event, located.series.as_ref())
}
