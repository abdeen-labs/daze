//! Guest notification checks and copying events without guests.
//!
//! No notification emails are sent unless the caller sets `notify_guests`. Callers first query
//! for a [`Notice`] and prompt the user when one is returned.
//!
//! On Google Calendar, an attendee's edits apply only to their local copy unless the organizer
//! enables `guestsCanModify`, so no notifications are sent to other attendees. Subsequent updates
//! from the organizer can overwrite those local edits. Copies created with
//! [`Engine::copy_without_guests`] are independent events with no link to the original.

use super::events::{draft_of, is_unchanged, with_series_alerts};
use super::{ChangeSet, Core, Engine, EventDraft, EventExtras, lock};
use crate::error::{Error, Result};
use crate::model::{Calendar, Event, EventId, OccurrenceKey, SourceKind};
use crate::moving::{Company, company, is_recreated, prepare, zone_name};
use crate::provider::{Located, WriteContext};
use crate::recur::EditScope;
use crate::store::{Departure, WholeEvent};

/// Recipient group notified by an event change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Guests,
    /// The event is an invitation organized by someone else.
    Organizer,
}

/// Notification metadata for an event change that may notify other attendees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    pub audience: Audience,
    /// Whether `notify_guests` controls sending notifications; `false` for providers like iCloud
    /// that always notify automatically.
    pub is_optional: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Edit,
    Delete,
}

impl Engine {
    /// Returns who would be notified when saving `draft`, or `None` if no notifications are sent
    /// (for example, when only alerts change).
    pub fn save_notice(
        &self,
        draft: &EventDraft,
        extras: &EventExtras,
        scope: EditScope,
    ) -> Result<Option<Notice>> {
        let core = &self.core;
        let destination = core.draft_calendar(draft)?;
        let invites = extras.guests.as_ref().is_some_and(|all| !all.is_empty());
        let invited = (invites && destination.source == SourceKind::Google).then_some(Notice {
            audience: Audience::Guests,
            is_optional: true,
        });
        let Some(id) = &draft.event_id else {
            return Ok(invited);
        };
        let located = core.locate(id, draft.key.as_ref())?;
        let calendar = core.calendar(&located.event.calendar_id)?;
        let change = if is_recreated(&calendar, &destination) {
            Change::Delete
        } else if is_private(draft, extras, &located, &calendar) {
            return Ok(None);
        } else {
            Change::Edit
        };
        Ok(core.notice(&located, &calendar, scope, change).or(invited))
    }

    /// Returns who would be notified when moving or resizing the occurrence, or `None` if no
    /// notifications are sent.
    pub fn shift_notice(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
    ) -> Result<Option<Notice>> {
        self.notice_of(event_id, key, scope, Change::Edit)
    }

    /// Returns who would be notified when deleting the event, or `None` if no notifications are
    /// sent.
    pub fn delete_notice(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
    ) -> Result<Option<Notice>> {
        self.notice_of(event_id, key, scope, Change::Delete)
    }

    fn notice_of(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
        change: Change,
    ) -> Result<Option<Notice>> {
        let located = self.core.locate(event_id, Some(key))?;
        let calendar = self.core.calendar(&located.event.calendar_id)?;
        Ok(self.core.notice(&located, &calendar, scope, change))
    }

    /// Creates a copy of the event or entire series without guests in the same calendar.
    /// When `replaces` is true, also deletes the original without sending notifications (which
    /// declines an external invitation). Returns the new event ID and its occurrence key.
    pub fn copy_without_guests(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
        replaces: bool,
    ) -> Result<(EventId, OccurrenceKey)> {
        let core = &self.core;
        let _editing = lock(&core.editing);
        let located = core.locate(event_id, Some(key))?;
        let calendar = core.calendar(&located.event.calendar_id)?;
        core.check_editable(&calendar)?;
        core.check_not_copy(&located)?;
        let device = core.device();
        let context = WriteContext {
            device_zone: &device.zone,
            now: (core.clock)(),
            notify_guests: false,
        };
        let only_this = located.series.is_some() && scope == EditScope::ThisEvent;
        let whole = if only_this {
            occurrence_alone(&located)
        } else if located.series.is_some() && scope == EditScope::ThisAndFollowing {
            return Err(Error::InvalidData(
                "only one occurrence or a whole series can be copied".to_string(),
            ));
        } else {
            let provider = core.provider(calendar.source)?;
            provider.complete(&located, &context)?.whole()
        };
        let from = replaces.then(|| Departure {
            calendar: calendar.id.clone(),
            event: located.root().id.clone(),
            key: located.occurrence.key.clone(),
            only_following: false,
            only_this,
            notify_guests: false,
        });
        let zone = zone_name(context.device_zone);
        let mut arrival = prepare(&whole, from, &calendar, zone, context.now, false)?;
        // Keep snoozed alerts on the original event when it remains or other occurrences stay in
        // the series.
        if !replaces || (only_this && !located.event.is_override()) {
            arrival.renamed.clear();
        }
        let repeats = arrival.whole.event.is_series();
        let id = core.take_in(&calendar, &arrival, &context)?;
        core.announce(ChangeSet::EVENTS);
        self.send_soon();
        let key = if repeats {
            key.clone()
        } else {
            core.locate(&id, None)?.occurrence.key
        };
        Ok((id, key))
    }
}

/// Builds a standalone event from a single occurrence.
fn occurrence_alone(located: &Located) -> WholeEvent {
    let mut event = with_series_alerts(&located.event, located.series.as_ref());
    event.time = located.time.clone();
    event.recurrence = None;
    event.override_of = None;
    WholeEvent {
        event,
        overrides: Vec::new(),
    }
}

/// Returns whether `draft` modifies only private fields not shared with other attendees: alerts,
/// and on Google Calendar also color and availability.
fn is_private(
    draft: &EventDraft,
    extras: &EventExtras,
    located: &Located,
    calendar: &Calendar,
) -> bool {
    let extras = EventExtras {
        notify_guests: false,
        ..extras.clone()
    };
    if extras != EventExtras::default() {
        return false;
    }
    let before = draft_of(located);
    let mut shared = EventDraft {
        alerts: before.alerts.clone(),
        ..draft.clone()
    };
    if calendar.source == SourceKind::Google {
        shared.color.clone_from(&before.color);
        shared.availability = before.availability;
    }
    is_unchanged(&shared, &before, located)
}

fn guests_can_modify(event: &Event) -> bool {
    let raw = event.raw.as_deref();
    let raw = raw.and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
    raw.is_some_and(|raw| raw["guestsCanModify"] == true)
}

impl Core {
    fn notice(
        &self,
        located: &Located,
        calendar: &Calendar,
        scope: EditScope,
        change: Change,
    ) -> Option<Notice> {
        let company = if located.series.is_some() && scope == EditScope::ThisEvent {
            company(&located.event)
        } else {
            located.whole().company()
        };
        let whom = match company {
            Company::Organizer => Audience::Organizer,
            Company::Guests | Company::Nobody => Audience::Guests,
        };
        match calendar.source {
            SourceKind::Google => {
                let audience = match (company, change) {
                    (Company::Nobody, _) => return None,
                    (Company::Organizer, Change::Edit) => {
                        if !guests_can_modify(&located.event) {
                            return None;
                        }
                        Audience::Guests
                    }
                    _ => whom,
                };
                Some(Notice {
                    audience,
                    is_optional: true,
                })
            }
            SourceKind::ICloud => {
                let zone = self.device().zone;
                let tells = self
                    .icloud
                    .tells_others(located, scope, &zone, (self.clock)());
                // Assume notifications will be sent when that cannot be ruled out.
                tells.unwrap_or(true).then_some(Notice {
                    audience: whom,
                    is_optional: false,
                })
            }
            SourceKind::Local | SourceKind::Link | SourceKind::Birthdays => None,
        }
    }
}
