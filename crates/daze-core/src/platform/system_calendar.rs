//! Platform-agnostic representation of the system calendar store (EventKit).
//!
//! The app implements [`SystemCalendarStore`] as a thin field-copying bridge; calendar
//! filtering, time zone and repeat-rule translation, edit span mapping, and error handling live
//! in [`ICloudProvider`](crate::provider::ICloudProvider).

use jiff::Timestamp;

use crate::error::Error;

/// Calendar authorization status granted by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAccess {
    /// Permission has not been requested yet.
    NotDetermined,
    /// Restricted by a device policy.
    Restricted,
    Denied,
    /// Write-only access; insufficient for reading calendars.
    WriteOnly,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SystemCalendarError {
    #[error("no access to system calendars")]
    NoAccess,
    /// Event or calendar no longer exists.
    #[error("item not found in system calendar")]
    NotFound,
    /// Calendar or event does not permit modifications.
    #[error("system calendar is read-only: {0}")]
    ReadOnly(String),
    /// Store rejected the edit (e.g., moving an occurrence past the next one).
    #[error("system calendar rejected the change: {0}")]
    Refused(String),
    #[error("system calendar error: {0}")]
    Failed(String),
}

impl From<SystemCalendarError> for Error {
    fn from(error: SystemCalendarError) -> Self {
        let message = error.to_string();
        match error {
            SystemCalendarError::NoAccess | SystemCalendarError::ReadOnly(_) => {
                Error::ReadOnly(message)
            }
            SystemCalendarError::NotFound => Error::NotFound(message),
            // Nothing says which part of the change it was.
            SystemCalendarError::Refused(_) => Error::InvalidData(message),
            SystemCalendarError::Failed(_) => Error::Other(message),
        }
    }
}

type Result<T> = std::result::Result<T, SystemCalendarError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemCalendar {
    /// `calendarIdentifier`. Only means something on this device, and a full sync can
    /// replace it.
    pub id: String,
    pub title: String,
    /// Owning account title. Shared calendars also appear under the user's account because
    /// EventKit does not expose the calendar owner.
    pub account: String,
    /// `#RRGGBB`.
    pub color: String,
    /// Events can be added, changed and removed.
    pub allows_changes: bool,
    /// The calendar itself can't be renamed or deleted.
    pub is_immutable: bool,
    pub is_subscribed: bool,
    /// Events can be marked as free or busy.
    pub supports_availability: bool,
    /// Whether this is the system-populated contacts' birthdays calendar (present even without
    /// an iCloud account).
    pub is_birthdays: bool,
}

/// Which occurrence a call is about: what the store said about it when it was last read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemEventRef {
    pub calendar_id: String,
    /// `calendarItemIdentifier`.
    pub local_id: String,
    /// Where the repeat rule put it (`occurrenceDate`). Its start, if it doesn't repeat.
    pub occurrence_date: Timestamp,
    /// Where it is now, which is where to look for it.
    pub start: Timestamp,
    pub end: Timestamp,
}

/// One occurrence, with the store having worked out the repeating.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemEvent {
    pub reference: SystemEventRef,
    /// `calendarItemExternalIdentifier`.
    pub external_id: Option<String>,
    /// True if this occurrence was detached (edited separately from its series).
    pub is_detached: bool,
    /// True if this event comes from the contacts' birthdays calendar.
    pub is_birthday: bool,
    pub title: String,
    pub location: Option<String>,
    pub notes: Option<String>,
    pub url: Option<String>,
    pub all_day: bool,
    /// An IANA name. `None` means floating.
    pub time_zone: Option<String>,
    pub availability: SystemAvailability,
    pub is_canceled: bool,
    pub is_tentative: bool,
    pub organizer: Option<SystemPerson>,
    pub attendees: Vec<SystemAttendee>,
    pub rules: Vec<SystemRule>,
    pub created_at: Option<Timestamp>,
    pub modified_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAvailability {
    NotSupported,
    Busy,
    Free,
    Tentative,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPerson {
    pub name: Option<String>,
    /// Usually a `mailto:` address.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemAttendee {
    pub person: SystemPerson,
    pub reply: SystemReply,
    pub is_current_user: bool,
    pub is_optional: bool,
    /// A room or piece of equipment.
    pub is_resource: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemReply {
    Unknown,
    Pending,
    Accepted,
    Declined,
    Tentative,
    Delegated,
    Completed,
    InProcess,
}

/// A repeat rule in the store's terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRule {
    pub frequency: SystemFrequency,
    pub interval: u32,
    pub days_of_week: Vec<SystemWeekday>,
    pub days_of_month: Vec<i32>,
    pub months_of_year: Vec<i32>,
    pub weeks_of_year: Vec<i32>,
    pub days_of_year: Vec<i32>,
    pub set_positions: Vec<i32>,
    /// 1 is Sunday, and 0 means it isn't set. The store ignores it when a rule is saved.
    pub first_day_of_week: u8,
    pub end: SystemRuleEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemFrequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemWeekday {
    /// 1 is Sunday.
    pub weekday: u8,
    /// Its position in the month or year, from the end when negative. 0 means every one.
    pub week_number: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemRuleEnd {
    Never,
    Count(u32),
    Until(Timestamp),
}

/// `EKSpan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemSpan {
    ThisEvent,
    FutureEvents,
}

/// One field to set. Every field that isn't named keeps its value, including those Daze
/// doesn't show.
#[derive(Debug, Clone, PartialEq)]
pub enum SystemChange {
    Calendar(String),
    Title(String),
    Location(Option<String>),
    Notes(Option<String>),
    Url(Option<String>),
    /// An all-day event ends in the last second of its last day, as the store has it.
    Time {
        start: Timestamp,
        end: Timestamp,
        all_day: bool,
        time_zone: Option<String>,
    },
    IsFree(bool),
    /// `None` stops the event from repeating.
    Rule(Option<SystemRule>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SystemEdit {
    /// `None` creates an event; the changes then name its calendar.
    pub target: Option<SystemEventRef>,
    pub span: SystemSpan,
    pub changes: Vec<SystemChange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRemoval {
    pub target: SystemEventRef,
    pub span: SystemSpan,
}

/// System calendar store bridge. Calls must never prompt the user for permission.
///
/// Multi-item writes resolve all targets first, apply changes in order, and commit atomically;
/// if any item fails, no changes are persisted.
pub trait SystemCalendarStore: Send + Sync {
    fn access(&self) -> SystemAccess;

    /// Returns iCloud event calendars and the contacts' birthdays calendar, excluding other
    /// accounts. Returns `None` when this device has neither.
    fn calendars(&self) -> Result<Option<Vec<SystemCalendar>>>;

    /// Every occurrence that overlaps the span, which is never longer than four years.
    fn occurrences(
        &self,
        calendar_ids: &[String],
        start: Timestamp,
        end: Timestamp,
    ) -> Result<Vec<SystemEvent>>;

    /// The first occurrence of every event with this external identifier, in any calendar.
    fn find_by_external_id(&self, external_id: &str) -> Result<Vec<SystemEvent>>;

    /// The first occurrence of the event with this local identifier.
    fn find_by_local_id(&self, local_id: &str) -> Result<Option<SystemEvent>>;

    /// Returns what each edit's target is after all of them, in order.
    fn save(&self, edits: &[SystemEdit]) -> Result<Vec<SystemEvent>>;

    fn remove(&self, removals: &[SystemRemoval]) -> Result<()>;

    /// Creates a calendar in the iCloud account.
    fn create_calendar(&self, title: &str, color: &str) -> Result<SystemCalendar>;

    /// Leaves whatever is `None` as it is.
    fn update_calendar(&self, id: &str, title: Option<&str>, color: Option<&str>) -> Result<()>;

    fn remove_calendar(&self, id: &str) -> Result<()>;
}
