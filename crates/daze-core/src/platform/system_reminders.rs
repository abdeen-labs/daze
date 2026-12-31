//! Platform-agnostic representation of system reminders (EventKit).
//!
//! The app implements [`SystemReminderStore`] as a thin field-copying bridge. Field semantics
//! and edit validation live in [`reminders`](crate::reminders).

use jiff::Timestamp;

use super::{SystemAccess, SystemCalendarError, SystemRule};

type Result<T> = std::result::Result<T, SystemCalendarError>;

/// A reminder list from any account on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemReminderList {
    /// `calendarIdentifier`; local to this device.
    pub id: String,
    pub title: String,
    /// `#RRGGBB`.
    pub color: String,
    /// `sourceIdentifier`; reminders can only move between lists in the same account.
    pub account_id: String,
    pub account: String,
    pub allows_changes: bool,
}

/// Raw `dueDateComponents` from EventKit; values written by other apps may be invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemDue {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    /// Hour, minute, and second, or `None` for date-only reminders.
    pub time: Option<(i32, i32, i32)>,
    /// IANA time zone name, or `None` if floating.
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
    /// Priority level: 0 = none, 1–4 = high, 5 = medium, 6–9 = low.
    pub priority: i32,
    pub is_completed: bool,
    pub completed_at: Option<Timestamp>,
    pub rules: Vec<SystemRule>,
    /// Absolute alarm timestamps. Relative and location-based alarms are omitted.
    pub alarms: Vec<Timestamp>,
}

/// Single-field mutation. Omitted fields keep their existing values, including system fields
/// not exposed to third-party apps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemReminderChange {
    List(String),
    Title(String),
    Notes(Option<String>),
    Url(Option<String>),
    Due(Option<SystemDue>),
    Priority(i32),
    Completed(bool),
    /// `None` clears recurrence.
    Rule(Option<SystemRule>),
    AddAlarm(Timestamp),
    /// Removes one non-location alarm matching this timestamp.
    RemoveAlarm(Timestamp),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemReminderEdit {
    /// `None` creates a new reminder; `changes` must include [`SystemReminderChange::List`].
    pub id: Option<String>,
    pub changes: Vec<SystemReminderChange>,
}

/// Bridge to system reminders. Implementations must never prompt for permission.
pub trait SystemReminderStore: Send + Sync {
    fn access(&self) -> SystemAccess;

    /// Returns all reminder lists across all accounts.
    fn lists(&self) -> Result<Vec<SystemReminderList>>;

    /// Returns the system default list ID for new reminders.
    fn default_list(&self) -> Result<Option<String>>;

    /// Returns all incomplete reminders. Repeating reminders appear once as their current instance.
    fn open_reminders(&self) -> Result<Vec<SystemReminder>>;

    /// Returns reminders completed at or after `since`.
    fn completed_reminders(&self, since: Timestamp) -> Result<Vec<SystemReminder>>;

    fn find_reminder(&self, id: &str) -> Result<Option<SystemReminder>>;

    /// Applies `edit.changes` in order and returns the updated reminder. Completing a repeating
    /// reminder advances it to the next due date under the same ID and leaves a completed copy.
    fn save_reminder(&self, edit: &SystemReminderEdit) -> Result<SystemReminder>;

    fn remove_reminder(&self, id: &str) -> Result<()>;
}
