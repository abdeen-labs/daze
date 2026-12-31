//! Moving events between calendars and merging calendars.

use daze_core::moving as core;

use crate::convert::{each, key, same_cases};
use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};

/// Something that changes when an event moves to a calendar of another source or account, where
/// it is created again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MoveEffectView {
    /// Guests get a cancellation and a new invitation.
    InvitesAgain,
    /// Guests get a cancellation, and the event has none anymore.
    CancelsForGuests,
    /// Declines someone else's invitation. The user keeps a copy.
    LeavesInvitation,
    /// Focus time, out of office and the like become ordinary events.
    BecomesOrdinary,
    LosesColor,
    LosesVisibility,
    AttachmentsInNotes,
}

same_cases!(core::MoveEffect => MoveEffectView {
    InvitesAgain,
    CancelsForGuests,
    LeavesInvitation,
    BecomesOrdinary,
    LosesColor,
    LosesVisibility,
    AttachmentsInNotes,
});

/// A calendar whose events are on their way to another one.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MergeView {
    pub source_id: String,
    pub destination_id: String,
    /// Events still to be moved, as of the last look.
    pub left: u32,
    /// Set when the merge stopped because only these are left. The calendar is kept then.
    pub stuck: Option<StuckEventsView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct StuckEventsView {
    /// Events with guests or from someone else, which moving would cancel or decline.
    pub with_others: u32,
    /// Events the other calendar can't hold or refused.
    pub unsupported: u32,
}

#[uniffi::export]
impl DazeEngine {
    /// What moving the event to another calendar changes, for a note before saving. Empty when
    /// it stays the same event.
    pub fn move_effects(
        &self,
        event_id: String,
        key: String,
        destination_id: String,
    ) -> Result<Vec<MoveEffectView>, DazeError> {
        let key = self::key(&key)?;
        let effects = self
            .engine
            .move_effects(&event_id.into(), &key, &destination_id.into());
        Ok(each(effects.map_err(bad_input)?))
    }

    /// IDs of the calendars that this one can be merged into. Empty when it can't be merged.
    pub fn merge_destinations(&self, calendar_id: String) -> Result<Vec<String>, DazeError> {
        let calendars = self.engine.merge_destinations(&calendar_id.into());
        let calendars = calendars.map_err(bad_input)?.into_iter();
        Ok(calendars.map(|calendar| calendar.id.0).collect())
    }

    /// Merges in progress and those that stopped.
    pub fn merges(&self) -> Result<Vec<MergeView>, DazeError> {
        let merges = self.engine.merges().map_err(bad_input)?.into_iter();
        Ok(merges
            .map(|merge| MergeView {
                source_id: merge.source.0,
                destination_id: merge.destination.0,
                left: merge.left,
                stuck: merge.stuck.map(|stuck| StuckEventsView {
                    with_others: stuck.with_others,
                    unsupported: stuck.unsupported,
                }),
            })
            .collect())
    }

    /// Ends a merge, or dismisses one that stopped. Events that were moved stay moved.
    pub fn stop_merging(&self, calendar_id: String) -> Result<(), DazeError> {
        self.engine
            .stop_merging(&calendar_id.into())
            .map_err(bad_input)
    }
}

#[uniffi::export]
impl DazeEngine {
    /// Moves every event to the other calendar and then deletes this one. Returns once that is
    /// done or has to wait, such as for a connection; the engine then goes on by itself.
    pub async fn merge_calendar(
        &self,
        calendar_id: String,
        destination_id: String,
    ) -> Result<(), DazeError> {
        self.engine
            .merge_calendar(&calendar_id.into(), &destination_id.into())
            .await
            .map_err(bad_input)
    }
}
