//! Reminders of the system, shown beside the calendar. They are never events: see
//! [`reminders`](crate::reminders).

use std::sync::Arc;

use jiff::civil::Date;

use super::{ChangeSet, Core, Engine};
use crate::error::{Error, Result};
use crate::platform::SystemReminderStore;
use crate::reminders::{
    Device, ListChoices, ReminderDetail, ReminderDraft, ReminderDue, ReminderItem, ReminderList,
    ReminderOverview,
};

// These stay on the device, because the identifiers of lists mean nothing on another one.
const HIDDEN_LISTS: &str = "hidden_reminder_lists";
const DEFAULT_LIST: &str = "default_reminder_list";
const SHOWS_COMPLETED: &str = "shows_completed_reminders";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderSettings {
    /// By account and name. Empty without access.
    pub lists: Vec<ReminderList>,
    pub shows_completed: bool,
}

impl Core {
    fn list_choices(&self) -> Result<ListChoices> {
        Ok(ListChoices {
            hidden: self.store.setting(HIDDEN_LISTS)?.unwrap_or_default(),
            default: self.store.setting(DEFAULT_LIST)?,
            shows_completed: self.store.setting(SHOWS_COMPLETED)?.unwrap_or(false),
        })
    }

    fn reminder_device(&self) -> Device {
        let device = self.device();
        Device {
            zone: device.zone,
            name: device.name,
        }
    }

    /// Reports a change to reminders, also when it failed: the system may have made part of it.
    fn changed_reminders<T>(&self, result: Result<T>) -> Result<T> {
        self.announce(ChangeSet::REMINDERS);
        result
    }
}

impl Engine {
    /// Connects the system's reminders. Without the user's permission there are none.
    pub fn set_system_reminders(&self, system: Arc<dyn SystemReminderStore>) {
        self.core.reminders.set_system(system);
        self.core.announce(ChangeSet::REMINDERS);
    }

    /// Call when the system's reminders or the permission for them may have changed.
    pub fn system_reminders_changed(&self) {
        self.core.reminders.forget();
        self.core.announce(ChangeSet::REMINDERS);
    }

    // ----- Settings -----

    pub fn reminder_settings(&self) -> Result<ReminderSettings> {
        let core = &self.core;
        let choices = core.list_choices()?;
        Ok(ReminderSettings {
            lists: core.reminders.lists(&choices, (core.clock)())?,
            shows_completed: choices.shows_completed,
        })
    }

    pub fn set_reminder_list_visible(&self, id: &str, is_visible: bool) -> Result<()> {
        let mut hidden = self.core.list_choices()?.hidden;
        hidden.retain(|one| one != id);
        if !is_visible {
            hidden.push(id.to_string());
        }
        let set = self.core.store.set_setting(HIDDEN_LISTS, &hidden);
        self.core.changed_reminders(set)
    }

    /// `None` goes back to the list that is the default in the system's settings.
    pub fn set_default_reminder_list(&self, id: Option<&str>) -> Result<()> {
        let store = &self.core.store;
        let Some(id) = id else {
            store.delete_setting(DEFAULT_LIST)?;
            return self.core.changed_reminders(Ok(()));
        };
        let lists = self.reminder_settings()?.lists;
        let list = lists.into_iter().find(|list| list.id == id);
        let list = list.ok_or_else(|| Error::NotFound(format!("reminder list {id}")))?;
        if !list.can_edit {
            return Err(Error::ReadOnly(format!("reminder list {id}")));
        }
        let set = store.set_setting(DEFAULT_LIST, id);
        self.core.changed_reminders(set)
    }

    pub fn set_shows_completed_reminders(&self, shows: bool) -> Result<()> {
        let set = self.core.store.set_setting(SHOWS_COMPLETED, &shows);
        self.core.changed_reminders(set)
    }

    // ----- Reading -----

    /// Reminders that are due from `first` until before `end`, on this device's calendar.
    pub fn reminders(&self, first: Date, end: Date) -> Result<Vec<ReminderItem>> {
        let core = &self.core;
        let (choices, device) = (core.list_choices()?, core.reminder_device());
        core.reminders
            .due_between(first, end, &choices, &device, (core.clock)())
    }

    /// What is overdue, due today, or has no due date.
    pub fn reminder_overview(&self) -> Result<ReminderOverview> {
        let core = &self.core;
        let (choices, device) = (core.list_choices()?, core.reminder_device());
        core.reminders.overview(&choices, &device, (core.clock)())
    }

    pub fn search_reminders(&self, query: &str, limit: usize) -> Result<Vec<ReminderItem>> {
        let core = &self.core;
        let (choices, device) = (core.list_choices()?, core.reminder_device());
        core.reminders
            .search(query, limit, &choices, &device, (core.clock)())
    }

    pub fn reminder_detail(&self, id: &str) -> Result<ReminderDetail> {
        self.core.reminders.detail(id, &self.core.reminder_device())
    }

    // ----- Changing -----

    /// A new reminder in the default list.
    pub fn draft_for_new_reminder(&self, due: Option<ReminderDue>) -> Result<ReminderDraft> {
        let core = &self.core;
        core.reminders
            .new_draft(due, &core.list_choices()?, (core.clock)())
    }

    pub fn draft_for_reminder(&self, id: &str) -> Result<ReminderDraft> {
        self.core.reminders.draft(id, &self.core.reminder_device())
    }

    /// Saves what the user changed since `original`, the draft the editor started from.
    pub fn save_reminder(
        &self,
        draft: &ReminderDraft,
        original: Option<&ReminderDraft>,
    ) -> Result<String> {
        let device = self.core.reminder_device();
        let saved = self.core.reminders.save(draft, original, &device);
        self.core.changed_reminders(saved)
    }

    pub fn reschedule_reminder(&self, id: &str, key: &str, due: ReminderDue) -> Result<()> {
        let device = self.core.reminder_device();
        let moved = self.core.reminders.reschedule(id, key, due, &device);
        self.core.changed_reminders(moved)
    }

    pub fn set_reminder_completed(&self, id: &str, key: &str, is_completed: bool) -> Result<()> {
        let set = self.core.reminders.set_completed(id, key, is_completed);
        self.core.changed_reminders(set)
    }

    pub fn delete_reminder(&self, id: &str) -> Result<()> {
        let deleted = self.core.reminders.delete(id);
        self.core.changed_reminders(deleted)
    }
}
