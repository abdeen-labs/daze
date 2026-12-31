//! Reminders backed by EventKit (`EKEventStore`).
//!
//! The host app implements [`SystemReminderStore`] and registers it via
//! [`DazeEngine::set_system_reminders`]. Records mirror EventKit fields directly, while the
//! engine handles domain interpretation. Reminders are distinct from calendar events.

use std::sync::Arc;

use daze_core::platform as core;
use daze_core::reminders as r;
use jiff::Timestamp;
use jiff::civil::{Date, DateTime};

use crate::convert::{clamped, each, same_cases};
use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};
use crate::system_calendar::{SystemAccess, SystemCalendarError, SystemRule};
use crate::types::{LocalDate, LocalDateTime, RepeatView};

// ----- System reminder store ---------------------------------------------------------------

/// EventKit reminder list (`EKCalendar`) across any account.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemReminderList {
    /// `calendarIdentifier`.
    pub id: String,
    pub title: String,
    /// `#RRGGBB`.
    pub color: String,
    /// `source.sourceIdentifier`.
    pub account_id: String,
    pub account: String,
    /// `allowsContentModifications`.
    pub allows_changes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SystemDueTime {
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

/// `dueDateComponents` in the Gregorian calendar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemDue {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    /// `None` when components have no hour (date-only reminder).
    pub time: Option<SystemDueTime>,
    /// IANA time zone identifier. `None` for floating times and date-only reminders.
    pub time_zone: Option<String>,
}

/// `EKReminder`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemReminder {
    /// `calendarItemIdentifier`.
    pub id: String,
    pub list_id: String,
    pub title: String,
    pub notes: Option<String>,
    pub url: Option<String>,
    pub due: Option<SystemDue>,
    pub priority: i32,
    pub is_completed: bool,
    pub completed_ms: Option<i64>,
    pub rules: Vec<SystemRule>,
    /// `absoluteDate` (epoch ms) for each non-location-based alarm.
    pub alarms_ms: Vec<i64>,
}

/// Single field patch; all other fields remain unchanged.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SystemReminderChange {
    List {
        id: String,
    },
    Title {
        text: String,
    },
    Notes {
        text: Option<String>,
    },
    Url {
        text: Option<String>,
    },
    /// Updates due date and aligns the item's time zone with the due date.
    Due {
        due: Option<SystemDue>,
    },
    Priority {
        value: i32,
    },
    Completed {
        is_completed: bool,
    },
    /// Replaces the recurrence rules; `None` removes them.
    Rule {
        rule: Option<SystemRule>,
    },
    AddAlarm {
        ms: i64,
    },
    /// Removes one non-location-based alarm matching this `absoluteDate` (epoch ms).
    RemoveAlarm {
        ms: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemReminderEdit {
    /// `None` to create a new reminder.
    pub id: Option<String>,
    pub changes: Vec<SystemReminderChange>,
}

/// Thin EventKit bridge implemented by the host app over `EKEventStore`.
///
/// Called on the invoking engine thread, which the bridge may block while EventKit fetches.
/// Methods must never trigger permission prompts; without full access, every method except
/// `access` must fail with `NoAccess`. Failed saves must not leave partial mutations behind.
#[uniffi::export(foreign)]
pub trait SystemReminderStore: Send + Sync {
    fn access(&self) -> SystemAccess;

    /// Returns reminder lists across all accounts.
    fn lists(&self) -> Result<Vec<SystemReminderList>, SystemCalendarError>;

    /// Returns the identifier of `defaultCalendarForNewReminders()`.
    fn default_list(&self) -> Result<Option<String>, SystemCalendarError>;

    /// Wraps `predicateForIncompleteReminders` with unbounded dates across all lists.
    fn open_reminders(&self) -> Result<Vec<SystemReminder>, SystemCalendarError>;

    /// Wraps `predicateForCompletedReminders` starting at `since_ms` across all lists.
    fn completed_reminders(
        &self,
        since_ms: i64,
    ) -> Result<Vec<SystemReminder>, SystemCalendarError>;

    /// Wraps `calendarItem(withIdentifier:)`, returning `None` if not a reminder.
    fn find_reminder(&self, id: String) -> Result<Option<SystemReminder>, SystemCalendarError>;

    /// Applies changes in order, commits once, and returns the resulting reminder.
    fn save_reminder(
        &self,
        edit: SystemReminderEdit,
    ) -> Result<SystemReminder, SystemCalendarError>;

    fn remove_reminder(&self, id: String) -> Result<(), SystemCalendarError>;
}

// ----- View models -------------------------------------------------------------------------

/// Reminder due date or timestamp in the device's local time zone.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ReminderDueView {
    /// Floating calendar date without a time component.
    Date {
        date: LocalDate,
    },
    At {
        time: LocalDateTime,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReminderPriorityView {
    None,
    Low,
    Medium,
    High,
}

/// Reminder view model for calendar display. Repeating reminders appear once as their
/// current occurrence.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReminderView {
    pub id: String,
    /// Instance key for a repeating reminder. Pass back to mutation methods targeting this occurrence.
    pub key: String,
    pub list_id: String,
    pub title: String,
    /// Parent list color as `#RRGGBB`.
    pub color: String,
    pub due: Option<ReminderDueView>,
    /// Due timestamp in epoch ms; `None` for date-only reminders.
    pub due_ms: Option<i64>,
    /// Epoch ms after which the reminder is considered overdue; `None` if it cannot become overdue.
    pub overdue_ms: Option<i64>,
    pub is_completed: bool,
    pub repeats: bool,
    pub priority: ReminderPriorityView,
    pub can_edit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReminderOverview {
    /// Incomplete reminders due before today, ordered oldest first.
    pub overdue: Vec<ReminderView>,
    /// Reminders due today, including completed items when enabled.
    pub today: Vec<ReminderView>,
    /// Incomplete reminders with no due date.
    pub undated: Vec<ReminderView>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReminderDetail {
    pub reminder: ReminderView,
    pub notes: Option<String>,
    /// HTTP or HTTPS URL. EventKit does not expose links set inside the system Reminders app.
    pub url: Option<String>,
    pub repeat: RepeatView,
    pub completed_ms: Option<i64>,
}

/// Editable reminder fields. Retain the initial draft to pass as `original` when saving.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReminderDraft {
    /// `None` when creating a new reminder.
    pub id: Option<String>,
    pub key: String,
    pub list_id: String,
    pub title: String,
    pub notes: Option<String>,
    pub url: Option<String>,
    pub due: Option<ReminderDueView>,
    /// Requires a due date. `Custom` preserves the existing recurrence rule.
    pub repeat: RepeatView,
    pub priority: ReminderPriorityView,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReminderListView {
    pub id: String,
    pub title: String,
    pub color: String,
    /// Reminders can only be moved between lists within the same account.
    pub account_id: String,
    pub account: String,
    pub can_edit: bool,
    pub is_visible: bool,
    /// True if this is the default list for new reminders.
    pub is_default: bool,
}

/// Per-device reminder preferences (not synced, since EventKit list identifiers are device-local).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReminderSettings {
    /// Lists sorted by account and title. Empty when permission is not granted.
    pub lists: Vec<ReminderListView>,
    pub shows_completed: bool,
}

#[uniffi::export]
impl DazeEngine {
    /// Registers the EventKit reminder store. No reminders are returned without full access.
    pub fn set_system_reminders(&self, store: Arc<dyn SystemReminderStore>) {
        self.engine.set_system_reminders(Arc::new(System(store)));
    }

    /// Notify the engine on every `EKEventStoreChanged` event and permission status change.
    pub fn system_reminders_changed(&self) {
        self.engine.system_reminders_changed();
    }

    pub fn reminder_settings(&self) -> Result<ReminderSettings, DazeError> {
        let settings = self.engine.reminder_settings()?;
        Ok(ReminderSettings {
            lists: each(settings.lists),
            shows_completed: settings.shows_completed,
        })
    }

    pub fn set_reminder_list_visible(
        &self,
        list_id: String,
        is_visible: bool,
    ) -> Result<(), DazeError> {
        Ok(self
            .engine
            .set_reminder_list_visible(&list_id, is_visible)?)
    }

    /// Sets the default reminder list. `None` defers to the system default.
    pub fn set_default_reminder_list(&self, list_id: Option<String>) -> Result<(), DazeError> {
        Ok(self.engine.set_default_reminder_list(list_id.as_deref())?)
    }

    /// Controls whether reminders completed within the past year are included.
    pub fn set_shows_completed_reminders(&self, shows: bool) -> Result<(), DazeError> {
        Ok(self.engine.set_shows_completed_reminders(shows)?)
    }

    /// Returns reminders due in `[first, end)`, ordered by date and time.
    pub fn reminders(
        &self,
        first: LocalDate,
        end: LocalDate,
    ) -> Result<Vec<ReminderView>, DazeError> {
        let (first, end): (Date, Date) = (first.try_into()?, end.try_into()?);
        Ok(each(self.engine.reminders(first, end)?))
    }

    pub fn reminder_overview(&self) -> Result<ReminderOverview, DazeError> {
        let overview = self.engine.reminder_overview()?;
        Ok(ReminderOverview {
            overdue: each(overview.overdue),
            today: each(overview.today),
            undated: each(overview.undated),
        })
    }

    /// Searches titles and notes in visible lists.
    pub fn search_reminders(
        &self,
        query: String,
        limit: u32,
    ) -> Result<Vec<ReminderView>, DazeError> {
        Ok(each(self.engine.search_reminders(&query, limit as usize)?))
    }

    pub fn reminder_detail(&self, id: String) -> Result<ReminderDetail, DazeError> {
        let detail = self.engine.reminder_detail(&id)?;
        Ok(ReminderDetail {
            reminder: detail.item.into(),
            notes: detail.notes,
            url: detail.url,
            repeat: detail.repeat.into(),
            completed_ms: detail.completed_at.map(Timestamp::as_millisecond),
        })
    }

    /// Builds a draft for a new reminder. Fails with `NotFound` if no writable list exists.
    pub fn draft_for_new_reminder(
        &self,
        due: Option<ReminderDueView>,
    ) -> Result<ReminderDraft, DazeError> {
        let due = due.map(TryInto::try_into).transpose()?;
        Ok(self.engine.draft_for_new_reminder(due)?.into())
    }

    pub fn draft_for_reminder(&self, id: String) -> Result<ReminderDraft, DazeError> {
        Ok(self.engine.draft_for_reminder(&id)?.into())
    }

    /// Creates a new reminder or applies the diff between `original` and `draft`. Returns the
    /// reminder identifier.
    pub fn save_reminder(
        &self,
        draft: ReminderDraft,
        original: Option<ReminderDraft>,
    ) -> Result<String, DazeError> {
        let draft: r::ReminderDraft = draft.try_into()?;
        let original: Option<r::ReminderDraft> = original.map(TryInto::try_into).transpose()?;
        self.engine
            .save_reminder(&draft, original.as_ref())
            .map_err(bad_input)
    }

    pub fn reschedule_reminder(
        &self,
        id: String,
        key: String,
        due: ReminderDueView,
    ) -> Result<(), DazeError> {
        self.engine
            .reschedule_reminder(&id, &key, due.try_into()?)
            .map_err(bad_input)
    }

    /// Marks a reminder complete or incomplete. Completing a repeating reminder advances it to
    /// its next occurrence under the same `id`; stale instance `key` values are ignored.
    pub fn set_reminder_completed(
        &self,
        id: String,
        key: String,
        is_completed: bool,
    ) -> Result<(), DazeError> {
        Ok(self
            .engine
            .set_reminder_completed(&id, &key, is_completed)?)
    }

    pub fn delete_reminder(&self, id: String) -> Result<(), DazeError> {
        Ok(self.engine.delete_reminder(&id)?)
    }
}

// ----- Conversions -------------------------------------------------------------------------

same_cases! {
    r::ReminderPriority => ReminderPriorityView { None, Low, Medium, High }
}

impl From<r::ReminderDue> for ReminderDueView {
    fn from(due: r::ReminderDue) -> Self {
        match due {
            r::ReminderDue::Date(date) => Self::Date { date: date.into() },
            r::ReminderDue::At(time) => Self::At { time: time.into() },
        }
    }
}

impl TryFrom<ReminderDueView> for r::ReminderDue {
    type Error = DazeError;

    fn try_from(due: ReminderDueView) -> Result<Self, DazeError> {
        Ok(match due {
            ReminderDueView::Date { date } => Self::Date(date.try_into()?),
            ReminderDueView::At { time } => Self::At(DateTime::try_from(time)?),
        })
    }
}

impl From<r::ReminderItem> for ReminderView {
    fn from(item: r::ReminderItem) -> Self {
        Self {
            id: item.id,
            key: item.key,
            list_id: item.list_id,
            title: item.title,
            color: item.color,
            due: item.due.map(Into::into),
            due_ms: item.due_at.map(Timestamp::as_millisecond),
            overdue_ms: item.overdue_from.map(Timestamp::as_millisecond),
            is_completed: item.is_completed,
            repeats: item.repeats,
            priority: item.priority.into(),
            can_edit: item.can_edit,
        }
    }
}

impl From<r::ReminderList> for ReminderListView {
    fn from(list: r::ReminderList) -> Self {
        Self {
            id: list.id,
            title: list.title,
            color: list.color,
            account_id: list.account_id,
            account: list.account,
            can_edit: list.can_edit,
            is_visible: list.is_visible,
            is_default: list.is_default,
        }
    }
}

impl From<r::ReminderDraft> for ReminderDraft {
    fn from(draft: r::ReminderDraft) -> Self {
        Self {
            id: draft.id,
            key: draft.key,
            list_id: draft.list_id,
            title: draft.title,
            notes: draft.notes,
            url: draft.url,
            due: draft.due.map(Into::into),
            repeat: draft.repeat.into(),
            priority: draft.priority.into(),
        }
    }
}

impl TryFrom<ReminderDraft> for r::ReminderDraft {
    type Error = DazeError;

    fn try_from(draft: ReminderDraft) -> Result<Self, DazeError> {
        Ok(Self {
            id: draft.id,
            key: draft.key,
            list_id: draft.list_id,
            title: draft.title,
            notes: draft.notes,
            url: draft.url,
            due: draft.due.map(TryInto::try_into).transpose()?,
            repeat: draft.repeat.try_into()?,
            priority: draft.priority.into(),
        })
    }
}

impl From<SystemReminderList> for core::SystemReminderList {
    fn from(list: SystemReminderList) -> Self {
        Self {
            id: list.id,
            title: list.title,
            color: list.color,
            account_id: list.account_id,
            account: list.account,
            allows_changes: list.allows_changes,
        }
    }
}

impl From<SystemDue> for core::SystemDue {
    fn from(due: SystemDue) -> Self {
        Self {
            year: due.year,
            month: due.month,
            day: due.day,
            time: due.time.map(|time| (time.hour, time.minute, time.second)),
            time_zone: due.time_zone,
        }
    }
}

impl From<core::SystemDue> for SystemDue {
    fn from(due: core::SystemDue) -> Self {
        Self {
            year: due.year,
            month: due.month,
            day: due.day,
            time: due.time.map(|(hour, minute, second)| SystemDueTime {
                hour,
                minute,
                second,
            }),
            time_zone: due.time_zone,
        }
    }
}

impl From<SystemReminder> for core::SystemReminder {
    fn from(reminder: SystemReminder) -> Self {
        Self {
            id: reminder.id,
            list_id: reminder.list_id,
            title: reminder.title,
            notes: reminder.notes,
            url: reminder.url,
            due: reminder.due.map(Into::into),
            priority: reminder.priority,
            is_completed: reminder.is_completed,
            completed_at: reminder.completed_ms.map(clamped),
            rules: each(reminder.rules),
            alarms: reminder.alarms_ms.into_iter().map(clamped).collect(),
        }
    }
}

impl From<core::SystemReminderChange> for SystemReminderChange {
    fn from(change: core::SystemReminderChange) -> Self {
        use core::SystemReminderChange as Core;
        match change {
            Core::List(id) => Self::List { id },
            Core::Title(text) => Self::Title { text },
            Core::Notes(text) => Self::Notes { text },
            Core::Url(text) => Self::Url { text },
            Core::Due(due) => Self::Due {
                due: due.map(Into::into),
            },
            Core::Priority(value) => Self::Priority { value },
            Core::Completed(is_completed) => Self::Completed { is_completed },
            Core::Rule(rule) => Self::Rule {
                rule: rule.map(Into::into),
            },
            Core::AddAlarm(at) => Self::AddAlarm {
                ms: at.as_millisecond(),
            },
            Core::RemoveAlarm(at) => Self::RemoveAlarm {
                ms: at.as_millisecond(),
            },
        }
    }
}

struct System(Arc<dyn SystemReminderStore>);

type CoreResult<T> = Result<T, core::SystemCalendarError>;

impl core::SystemReminderStore for System {
    fn access(&self) -> core::SystemAccess {
        self.0.access().into()
    }

    fn lists(&self) -> CoreResult<Vec<core::SystemReminderList>> {
        Ok(each(self.0.lists()?))
    }

    fn default_list(&self) -> CoreResult<Option<String>> {
        Ok(self.0.default_list()?)
    }

    fn open_reminders(&self) -> CoreResult<Vec<core::SystemReminder>> {
        Ok(each(self.0.open_reminders()?))
    }

    fn completed_reminders(&self, since: Timestamp) -> CoreResult<Vec<core::SystemReminder>> {
        Ok(each(self.0.completed_reminders(since.as_millisecond())?))
    }

    fn find_reminder(&self, id: &str) -> CoreResult<Option<core::SystemReminder>> {
        Ok(self.0.find_reminder(id.to_string())?.map(Into::into))
    }

    fn save_reminder(&self, edit: &core::SystemReminderEdit) -> CoreResult<core::SystemReminder> {
        let edit = SystemReminderEdit {
            id: edit.id.clone(),
            changes: each(edit.changes.clone()),
        };
        Ok(self.0.save_reminder(edit)?.into())
    }

    fn remove_reminder(&self, id: &str) -> CoreResult<()> {
        Ok(self.0.remove_reminder(id.to_string())?)
    }
}
