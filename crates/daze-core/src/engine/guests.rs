//! Who a change to an event reaches, and copies of an event without its guests.
//!
//! Nothing emails anyone unless the caller sets `notify_guests`. The app first asks for a
//! [`Notice`], and when there is one, asks the user.
//!
//! On Google, a guest's edits stay on the guest's own copy unless the organizer lets guests
//! modify the event, so they reach nobody. An update from the organizer can overwrite them. A
//! copy made with [`Engine::copy_without_guests`] has no such tie.

use super::events::{draft_of, is_unchanged, with_series_alerts};
use super::{ChangeSet, Core, Engine, EventDraft, EventExtras, lock};
use crate::error::{Error, Result};
use crate::model::{Calendar, Event, EventId, OccurrenceKey, SourceKind};
use crate::moving::{Company, company, is_recreated, prepare, zone_name};
use crate::provider::{Located, WriteContext};
use crate::recur::EditScope;
use crate::store::{Departure, WholeEvent};

/// Who hears of a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Guests,
    /// The event is someone else's invitation.
    Organizer,
}

/// A change that can reach other people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    pub audience: Audience,
    /// Whether `notify_guests` decides. iCloud always tells them.
    pub is_optional: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Edit,
    Delete,
}

impl Engine {
    /// Who saving the draft can reach. `None` when nobody hears of it, such as when only
    /// alerts change.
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

    /// Who moving or resizing the occurrence can reach.
    pub fn shift_notice(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
    ) -> Result<Option<Notice>> {
        self.notice_of(event_id, key, scope, Change::Edit)
    }

    /// Who deleting the event can reach.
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

    /// Creates a copy of the event, or of its whole series, without guests in the same
    /// calendar. With `replaces`, also deletes the original without emailing anyone, which
    /// declines someone else's invitation. Returns the copy and the key of its occurrence.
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
        // Snoozed alerts stay with an original that stays, and with the rest of its series.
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

/// The occurrence as an event of its own.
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

/// Whether the draft changes only what others never see: alerts, and on Google also the color
/// and whether the time shows as busy.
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
                // Assume that they hear of it when that can't be ruled out.
                tells.unwrap_or(true).then_some(Notice {
                    audience: whom,
                    is_optional: false,
                })
            }
            SourceKind::Local | SourceKind::Link | SourceKind::Birthdays => None,
        }
    }
}
