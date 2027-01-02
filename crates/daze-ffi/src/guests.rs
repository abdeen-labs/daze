//! Guest notification queries and guest-free event copies over FFI.

use daze_core::engine as core;

use crate::convert::{key, same_cases};
use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};
use crate::google::EventExtras;
use crate::types::{EditScope, EventDraft};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AudienceView {
    Guests,
    /// The event is an invitation organized by someone else.
    Organizer,
}

same_cases!(core::Audience => AudienceView { Guests, Organizer });

/// Notification metadata for an event change that may notify other attendees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct NoticeView {
    pub audience: AudienceView,
    /// `true` when `notify_guests` controls sending notification emails; `false` when the
    /// provider always notifies automatically (such as iCloud).
    pub is_optional: bool,
}

impl From<core::Notice> for NoticeView {
    fn from(notice: core::Notice) -> Self {
        Self {
            audience: notice.audience.into(),
            is_optional: notice.is_optional,
        }
    }
}

/// Identifier and occurrence key of a copied event to display.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventCopyView {
    pub event_id: String,
    pub key: String,
}

#[uniffi::export]
impl DazeEngine {
    /// Returns who would be notified when saving `draft`, so the caller can prompt the user before
    /// sending emails. Returns `None` if no notifications are sent.
    pub fn save_notice(
        &self,
        draft: EventDraft,
        extras: EventExtras,
        scope: EditScope,
    ) -> Result<Option<NoticeView>, DazeError> {
        let notice = self
            .engine
            .save_notice(&draft.try_into()?, &extras.into(), scope.into());
        Ok(notice.map_err(bad_input)?.map(Into::into))
    }

    /// Returns who would be notified when moving or resizing the occurrence, or `None` if no
    /// notifications are sent.
    pub fn shift_notice(
        &self,
        event_id: String,
        key: String,
        scope: EditScope,
    ) -> Result<Option<NoticeView>, DazeError> {
        let key = self::key(&key)?;
        let notice = self
            .engine
            .shift_notice(&event_id.into(), &key, scope.into());
        Ok(notice.map_err(bad_input)?.map(Into::into))
    }

    /// Returns who would be notified when deleting the event. An `Organizer` audience indicates
    /// an invitation organized by someone else.
    pub fn delete_notice(
        &self,
        event_id: String,
        key: String,
        scope: EditScope,
    ) -> Result<Option<NoticeView>, DazeError> {
        let key = self::key(&key)?;
        let notice = self
            .engine
            .delete_notice(&event_id.into(), &key, scope.into());
        Ok(notice.map_err(bad_input)?.map(Into::into))
    }

    /// Creates a copy without guests in the same calendar for a single occurrence or an entire
    /// series (`ThisAndFollowing` is rejected). When `replaces` is true, also deletes the original
    /// without sending notifications, which declines an external invitation.
    pub fn copy_without_guests(
        &self,
        event_id: String,
        key: String,
        scope: EditScope,
        replaces: bool,
    ) -> Result<EventCopyView, DazeError> {
        let key = self::key(&key)?;
        let copied =
            self.engine
                .copy_without_guests(&event_id.into(), &key, scope.into(), replaces);
        let (id, key) = copied.map_err(bad_input)?;
        Ok(EventCopyView {
            event_id: id.0,
            key: key.to_string(),
        })
    }
}
