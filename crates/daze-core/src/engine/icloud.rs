//! iCloud calendar integration via the platform's EventKit bridge.

use std::sync::Arc;

use jiff::SignedDuration;

use super::{ChangeSet, Core, Engine, check_color, check_name, kind};
use crate::error::Result;
use crate::model::{Calendar, Window};
use crate::platform::SystemCalendarStore;

impl Engine {
    /// Connects the system calendar store. Without it (or without user permission), no iCloud
    /// calendars are exposed.
    pub fn set_system_calendars(&self, system: Arc<dyn SystemCalendarStore>) -> Result<()> {
        self.core.icloud.set_system(system);
        self.system_calendars_changed()
    }

    /// Refreshes iCloud state when system calendars or permissions change.
    pub fn system_calendars_changed(&self) -> Result<()> {
        let core = &self.core;
        let before = self.app_settings()?;
        let now = (core.clock)();
        // Matches the alert scheduler's lookahead window so the span is reused.
        let ahead = now.checked_add(SignedDuration::from_hours(37 * 24));
        let soon = Window::new(now, ahead.unwrap_or(now));
        let places = core.icloud.places(soon);
        core.icloud.forget();
        let changed = core.icloud.sync(now);
        // Alert IDs are invariant across moves; re-arm occurrences moved later in another app
        // so their alerts can fire at the new time.
        let zone = core.device().zone;
        let moved = core.icloud.moved_since(&places, soon, &zone);
        let rearmed = moved.and_then(|moved| {
            moved
                .iter()
                .try_for_each(|located| core.rearm_occurrence(located, now))
        });
        if let Err(error) = rearmed {
            log::warn!("alerts of moved iCloud events: {}", kind(&error));
        }
        let changes = match changed {
            Ok(false) => ChangeSet::EVENTS,
            _ => ChangeSet::ALL,
        };
        self.notify_since(&before, changes)?;
        changed.map(|_| ())
    }

    pub fn create_icloud_calendar(&self, name: &str, color: &str) -> Result<Calendar> {
        check_color(color)?;
        let name = check_name(name)?;
        let before = self.app_settings()?;
        let core: &Core = &self.core;
        let id = core.icloud.create_calendar(&name, color, (core.clock)())?;
        self.notify_since(&before, ChangeSet::CALENDARS)?;
        core.calendar(&id)
    }
}
