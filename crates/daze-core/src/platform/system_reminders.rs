//! Platform-agnostic representation of the system's reminders (EventKit).
//!
//! The app implements [`SystemReminderStore`] as a thin field-copying bridge. What the fields
//! mean, and which of them an edit may touch, is decided in [`reminders`](crate::reminders).

use jiff::Timestamp;

use super::{SystemAccess, SystemCalendarError, SystemRule};

type Result<T> = std::result::Result<T, SystemCalendarError>;

/// A list, of any account on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemReminderList {
    /// `calendarIdentifier`. Only means something on this device.
    pub id: String,
    pub title: String,
    /// `#RRGGBB`.
    pub color: String,
    /// `sourceIdentifier`. A reminder can only move between lists of one account.
    pub account_id: String,
    pub account: String,
    pub allows_changes: bool,
}

/// `dueDateComponents` as they are. The numbers come from other apps and can be nonsense.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemDue {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    /// Hour, minute and second. `None` when only a date is set.
    pub time: Option<(i32, i32, i32)>,
    /// `None` when the components have no zone of their own.
    pub time_zone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemReminder {
    /// `calendarItemIdentifier`.
    pub id: String,
    pub list_id: String,
    pub title: String,
    pub notes: Option<String>,
    pub url: Option<String>,
    pub due: Option<SystemDue>,
    /// 0 is none, 1 to 4 high, 5 medium and 6 to 9 low.
    pub priority: i32,
    pub is_completed: bool,
    pub completed_at: Option<Timestamp>,
    pub rules: Vec<SystemRule>,
    /// When its alarms at a fixed time go off. Alarms relative to a date and alarms at a place
    /// aren't listed.
    pub alarms: Vec<Timestamp>,
}

/// One field to set. Every field that isn't named keeps its value, including those the system
/// doesn't show to apps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemReminderChange {
    List(String),
    Title(String),
    Notes(Option<String>),
    Url(Option<String>),
    Due(Option<SystemDue>),
    Priority(i32),
    Completed(bool),
    /// `None` stops the reminder from repeating.
    Rule(Option<SystemRule>),
    AddAlarm(Timestamp),
    /// Removes one alarm at this time that has no place.
    RemoveAlarm(Timestamp),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemReminderEdit {
    /// `None` creates a reminder; the changes then name its list.
    pub id: Option<String>,
    pub changes: Vec<SystemReminderChange>,
}

/// Bridge to the system's reminders. Calls must never prompt the user for permission.
pub trait SystemReminderStore: Send + Sync {
    fn access(&self) -> SystemAccess;

    /// The lists of every account.
    fn lists(&self) -> Result<Vec<SystemReminderList>>;

    /// The list the user chose for new reminders in the system's settings.
    fn default_list(&self) -> Result<Option<String>>;

    /// Every reminder that isn't completed. One that repeats appears once, as its current
    /// instance.
    fn open_reminders(&self) -> Result<Vec<SystemReminder>>;

    /// Those that were completed since then.
    fn completed_reminders(&self, since: Timestamp) -> Result<Vec<SystemReminder>>;

    fn find_reminder(&self, id: &str) -> Result<Option<SystemReminder>>;

    /// Applies the changes in order and returns the reminder as it is afterwards. Completing
    /// one that repeats moves it to its next date, still under the same identifier, and leaves
    /// a completed copy behind.
    fn save_reminder(&self, edit: &SystemReminderEdit) -> Result<SystemReminder>;

    fn remove_reminder(&self, id: &str) -> Result<()>;
}
