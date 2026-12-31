//! Engine APIs for `daze-mcp`: querying arbitrary calendars (including hidden ones) and storing
//! device-local settings.

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::events::item;
use super::{Core, Engine, OccurrenceItem};
use crate::error::Result;
use crate::model::{Calendar, CalendarId, EventId, OccurrenceKey, SourceKind, Window};
use crate::recur::EditScope;

/// Occurrences collected from an explicit set of calendars.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChosenOccurrences {
    /// Unordered occurrences.
    pub items: Vec<OccurrenceItem>,
    /// Calendars that failed to load; their events are omitted from `items`.
    pub unread: Vec<CalendarId>,
}

impl Engine {
    /// Returns occurrences overlapping `window` in `calendars`, including hidden calendars.
    /// Unknown calendar IDs are skipped, and mirrored copies whose source is also in `calendars`
    /// are hidden unless the user enabled showing mirrored copies.
    pub fn occurrences_in(
        &self,
        calendars: &[CalendarId],
        window: Window,
    ) -> Result<ChosenOccurrences> {
        let calendars = self.core.chosen(calendars)?;
        let copies = self.core.copies(&calendars)?;
        let mut items = Vec::new();
        let unread = self.core.each_occurrence(
            &calendars,
            window,
            &mut |calendar, occurrence, event, series| {
                if !copies.is_hidden(event, series) {
                    let is_copy = copies.is_copy(event, series);
                    items.push(item(calendar, occurrence, event, is_copy));
                }
            },
        )?;
        Ok(ChosenOccurrences { items, unread })
    }

    /// Returns whether modifying or deleting the event would notify others even with
    /// `notify_guests` disabled. Google respects `notify_guests`, whereas iCloud always notifies
    /// attendees and wider scopes can affect occurrences with separate guests. Errors mean
    /// notifications cannot be ruled out.
    pub fn always_tells_others(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
    ) -> Result<bool> {
        let core = &self.core;
        let located = core.locate(event_id, Some(key))?;
        if core.calendar(&located.event.calendar_id)?.source != SourceKind::ICloud {
            return Ok(false);
        }
        let zone = core.device().zone;
        core.icloud
            .tells_others(&located, scope, &zone, (core.clock)())
    }

    /// Returns the device's IANA time zone name.
    pub fn device_zone(&self) -> String {
        self.core.device().name
    }

    /// Reads a device-local setting, returning `None` if unset. Must not store secrets.
    pub fn device_setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.core.store.setting(key)
    }

    /// Writes a device-local setting. `key` must not collide with any synced setting key.
    pub fn set_device_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.core.store.set_setting(key, value)
    }
}

impl Core {
    pub(super) fn chosen(&self, ids: &[CalendarId]) -> Result<Vec<Calendar>> {
        let mut calendars = self.calendars()?;
        calendars.retain(|calendar| ids.contains(&calendar.id));
        Ok(calendars)
    }
}
