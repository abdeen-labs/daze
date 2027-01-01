//! Who a change reaches, and copies of events without their guests.

use daze_core::engine as core;

use crate::convert::{key, same_cases};
use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};
use crate::google::EventExtras;
use crate::types::{EditScope, EventDraft};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AudienceView {
    Guests,
    /// The event is someone else's invitation.
    Organizer,
}

same_cases!(core::Audience => AudienceView { Guests, Organizer });

/// A change that can reach other people.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct NoticeView {
    pub audience: AudienceView,
    /// `true` when `notify_guests` decides whether they get an email. `false` when the
    /// provider always tells them, as iCloud does.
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

/// A copied event and the occurrence of it to show.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventCopyView {
    pub event_id: String,
    pub key: String,
}

#[uniffi::export]
impl DazeEngine {
    /// Who saving the draft can reach, to ask the user before emailing anyone. `None` when
    /// nobody hears of it.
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

    /// Who moving or resizing the occurrence can reach.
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

    /// Who deleting the event can reach. An `Organizer` audience means the event is someone
    /// else's invitation.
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

    /// Creates a copy without guests in the same calendar, of one occurrence or of the whole
    /// series (`ThisAndFollowing` is rejected). `replaces` also deletes the original without
    /// emailing anyone, which declines someone else's invitation.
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
