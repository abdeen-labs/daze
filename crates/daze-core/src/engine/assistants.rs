//! What `daze-mcp` needs beyond the calls that the app uses: reading chosen calendars whether or
//! not they are shown, and settings that stay on this device.

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::events::item;
use super::{Core, Engine, OccurrenceItem};
use crate::error::Result;
use crate::model::{Calendar, CalendarId, EventId, OccurrenceKey, SourceKind, Window};
use crate::recur::EditScope;

/// Occurrences from a chosen set of calendars.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChosenOccurrences {
    /// In no particular order.
    pub items: Vec<OccurrenceItem>,
    /// The calendars that couldn't be read, whose events are missing from `items`.
    pub unread: Vec<CalendarId>,
}

impl Engine {
    /// Every occurrence in these calendars that overlaps the window, also in calendars that
    /// aren't shown. A calendar that isn't there is skipped, and so is a mirrored copy of an
    /// event in another of these calendars, unless the user has copies shown.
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

    /// Whether other people would hear about an edit or a deletion even with `notify_guests`
    /// off. Google leaves that to Daze, for every request that an edit takes. iCloud doesn't,
    /// and with a wider scope any occurrence in the series can have guests. An error means that
    /// it can't be ruled out.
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

    /// The device's zone, by its IANA name.
    pub fn device_zone(&self) -> String {
        self.core.device().name
    }

    /// A setting that stays on this device. `None` if it was never set. Never put a secret here.
    pub fn device_setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.core.store.setting(key)
    }

    /// Stores a setting that stays on this device. `key` must not be the name of one that syncs.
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
