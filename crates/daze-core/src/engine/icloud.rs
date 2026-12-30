//! iCloud calendars, which the app's bridge to the system's store brings in.

use std::sync::Arc;

use jiff::SignedDuration;

use super::{ChangeSet, Core, Engine, check_color, check_name, kind};
use crate::error::Result;
use crate::model::{Calendar, Window};
use crate::platform::SystemCalendarStore;

impl Engine {
    /// Connects the system's calendars. Without this, or without the person's permission,
    /// there are simply no iCloud calendars.
    pub fn set_system_calendars(&self, system: Arc<dyn SystemCalendarStore>) -> Result<()> {
        self.core.icloud.set_system(system);
        self.system_calendars_changed()
    }

    /// Call when the system's calendars may have changed, and when access to them was given or
    /// taken away.
    pub fn system_calendars_changed(&self) -> Result<()> {
        let core = &self.core;
        let before = self.app_settings()?;
        let now = (core.clock)();
        // What the alert scheduler asks for next, so this doesn't read anything in vain.
        let ahead = now.checked_add(SignedDuration::from_hours(37 * 24));
        let soon = Window::new(now, ahead.unwrap_or(now));
        let places = core.icloud.places(soon);
        core.icloud.forget();
        let changed = core.icloud.sync(now);
        // An alert keeps its ID when its occurrence is moved. Without this an occurrence that
        // was moved to later in another app after its alert was shown would stay silent.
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
