//! Moving events between calendars and merging calendars.

use daze_core::moving as core;

use crate::convert::{each, key, same_cases};
use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};

/// Side effect of moving an event to a calendar on a different source or account, where the
/// event is recreated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MoveEffectView {
    /// Guests receive a cancellation and a new invitation.
    InvitesAgain,
    /// Guests receive a cancellation and are removed from the event.
    CancelsForGuests,
    /// Declines the organizer's invitation; the user keeps a copy.
    LeavesInvitation,
    /// Special event types (focus time, out of office, etc.) become standard events.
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

/// State of a calendar merge into another calendar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MergeView {
    pub source_id: String,
    pub destination_id: String,
    /// Remaining events to move as of the last check.
    pub left: u32,
    /// Present when the merge stopped with only unmovable events remaining; the source calendar
    /// is kept.
    pub stuck: Option<StuckEventsView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct StuckEventsView {
    /// Events with guests or invitations from other organizers that moving would cancel or
    /// decline.
    pub with_others: u32,
    /// Events the destination calendar does not support or rejected.
    pub unsupported: u32,
}

#[uniffi::export]
impl DazeEngine {
    /// Side effects of moving the event to `destination_id`, for warning the user before saving.
    /// Empty when the event moves in place without being recreated.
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

    /// IDs of calendars that `calendar_id` can be merged into. Empty if it cannot be merged.
    pub fn merge_destinations(&self, calendar_id: String) -> Result<Vec<String>, DazeError> {
        let calendars = self.engine.merge_destinations(&calendar_id.into());
        let calendars = calendars.map_err(bad_input)?.into_iter();
        Ok(calendars.map(|calendar| calendar.id.0).collect())
    }

    /// Active and stopped calendar merges.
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

    /// Cancels an active merge or dismisses a stopped one. Already moved events remain in the
    /// destination calendar.
    pub fn stop_merging(&self, calendar_id: String) -> Result<(), DazeError> {
        self.engine
            .stop_merging(&calendar_id.into())
            .map_err(bad_input)
    }
}

#[uniffi::export]
impl DazeEngine {
    /// Moves all events from `calendar_id` to `destination_id` and deletes `calendar_id`.
    /// Returns once the merge finishes or pauses (for example, while offline); the engine
    /// resumes automatically.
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
