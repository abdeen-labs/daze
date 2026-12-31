//! iCloud calendars backed by EventKit (`EKEventStore`).
//!
//! The host app implements [`SystemCalendarStore`] over `EKEventStore` and registers it
//! via [`DazeEngine::set_system_calendars`]. Records mirror EventKit fields directly with
//! all business logic handled in the engine. Timestamps are Unix milliseconds.

use std::sync::Arc;

use daze_core::platform as core;
use jiff::Timestamp;

use crate::convert::{clamped, each, same_cases};
use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};
use crate::types::CalendarView;

/// Mirrors `EKAuthorizationStatus` for events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SystemAccess {
    /// User has not been prompted for calendar access yet.
    NotDetermined,
    /// Restricted by device policy or parental controls.
    Restricted,
    Denied,
    /// Write-only access; insufficient for reading calendars.
    WriteOnly,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum SystemCalendarError {
    #[error("no access")]
    NoAccess,
    /// The event or calendar no longer exists.
    #[error("not found")]
    NotFound,
    /// The calendar or event does not permit modifications.
    #[error("read-only: {message}")]
    ReadOnly { message: String },
    /// EventKit rejected the edit (e.g., moving an occurrence past the next one).
    #[error("refused: {message}")]
    Refused { message: String },
    #[error("failed: {message}")]
    Failed { message: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for SystemCalendarError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        SystemCalendarError::Failed {
            message: error.reason,
        }
    }
}

impl From<SystemCalendarError> for core::SystemCalendarError {
    fn from(error: SystemCalendarError) -> Self {
        match error {
            SystemCalendarError::NoAccess => Self::NoAccess,
            SystemCalendarError::NotFound => Self::NotFound,
            SystemCalendarError::ReadOnly { message } => Self::ReadOnly(message),
            SystemCalendarError::Refused { message } => Self::Refused(message),
            SystemCalendarError::Failed { message } => Self::Failed(message),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemCalendar {
    /// `calendarIdentifier`.
    pub id: String,
    pub title: String,
    /// The title of its `source`.
    pub account: String,
    /// `#RRGGBB`.
    pub color: String,
    /// `allowsContentModifications`.
    pub allows_changes: bool,
    pub is_immutable: bool,
    pub is_subscribed: bool,
    /// `supportedEventAvailabilities` has both busy and free.
    pub supports_availability: bool,
    /// True for the contacts' birthdays calendar (`EKCalendarType.birthday`).
    pub is_birthdays: bool,
}

/// Identifies a specific EventKit occurrence. To re-locate it, query `local_id` in the
/// calendar around `start_ms` and match `occurrence_ms`; all fields must match.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemEventRef {
    pub calendar_id: String,
    /// `calendarItemIdentifier`.
    pub local_id: String,
    /// `occurrenceDate`, or the start if there is none.
    pub occurrence_ms: i64,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemEvent {
    pub reference: SystemEventRef,
    /// `calendarItemExternalIdentifier`.
    pub external_id: Option<String>,
    pub is_detached: bool,
    /// True if this event belongs to the contacts' birthdays calendar.
    pub is_birthday: bool,
    pub title: String,
    pub location: Option<String>,
    pub notes: Option<String>,
    pub url: Option<String>,
    pub all_day: bool,
    /// The time zone's identifier. `None` for a floating event.
    pub time_zone: Option<String>,
    pub availability: SystemAvailability,
    /// From `status`.
    pub is_canceled: bool,
    pub is_tentative: bool,
    pub organizer: Option<SystemPerson>,
    pub attendees: Vec<SystemAttendee>,
    pub rules: Vec<SystemRule>,
    pub created_ms: Option<i64>,
    pub modified_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SystemAvailability {
    NotSupported,
    Busy,
    Free,
    Tentative,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemPerson {
    pub name: Option<String>,
    /// Usually a `mailto:` address.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemAttendee {
    pub person: SystemPerson,
    pub reply: SystemReply,
    pub is_current_user: bool,
    pub is_optional: bool,
    /// A room or piece of equipment.
    pub is_resource: bool,
}

/// `EKParticipantStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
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

/// `EKRecurrenceRule`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemRule {
    pub frequency: SystemFrequency,
    pub interval: u32,
    pub days_of_week: Vec<SystemWeekday>,
    pub days_of_month: Vec<i32>,
    pub months_of_year: Vec<i32>,
    pub weeks_of_year: Vec<i32>,
    pub days_of_year: Vec<i32>,
    pub set_positions: Vec<i32>,
    /// 1 = Sunday; 0 = unset (read-only when creating rules).
    pub first_day_of_week: u8,
    pub end: SystemRuleEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SystemFrequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SystemWeekday {
    /// 1 = Sunday.
    pub weekday: u8,
    /// 0 = every occurrence in the month/year.
    pub week_number: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SystemRuleEnd {
    Never,
    Count { count: u32 },
    Until { ms: i64 },
}

/// `EKSpan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SystemSpan {
    ThisEvent,
    FutureEvents,
}

/// Single field patch; all other fields remain unchanged.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SystemChange {
    Calendar {
        id: String,
    },
    Title {
        text: String,
    },
    Location {
        text: Option<String>,
    },
    Notes {
        text: Option<String>,
    },
    Url {
        text: Option<String>,
    },
    Time {
        start_ms: i64,
        end_ms: i64,
        all_day: bool,
        time_zone: Option<String>,
    },
    /// Free or busy.
    Availability {
        is_free: bool,
    },
    /// Replaces the event's single recurrence rule; `None` removes recurrence.
    Rule {
        rule: Option<SystemRule>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemEdit {
    /// `None` creates an event.
    pub target: Option<SystemEventRef>,
    pub span: SystemSpan,
    pub changes: Vec<SystemChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SystemRemoval {
    pub target: SystemEventRef,
    pub span: SystemSpan,
}

/// Thin EventKit bridge implemented by the host app over `EKEventStore`.
///
/// Called on the invoking engine thread. Methods must never trigger permission prompts;
/// without full access, every method except `access` must fail with `NoAccess`.
///
/// `save` and `remove` must resolve all targets before mutating any, apply changes in
/// order without committing, and commit once; on any error, reset the store so no partial
/// changes persist.
#[uniffi::export(foreign)]
pub trait SystemCalendarStore: Send + Sync {
    fn access(&self) -> SystemAccess;

    /// Returns only iCloud event calendars and the contacts' birthdays calendar, or `None` if
    /// this device has neither.
    fn calendars(&self) -> Result<Option<Vec<SystemCalendar>>, SystemCalendarError>;

    /// Returns all occurrences in `calendar_ids` overlapping `[start_ms, end_ms]` in any
    /// order. The requested span never exceeds four years.
    fn occurrences(
        &self,
        calendar_ids: Vec<String>,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<SystemEvent>, SystemCalendarError>;

    /// Wraps `calendarItems(withExternalIdentifier:)`, filtered to events.
    fn find_by_external_id(
        &self,
        external_id: String,
    ) -> Result<Vec<SystemEvent>, SystemCalendarError>;

    /// Wraps `calendarItem(withIdentifier:)` if it is an event.
    fn find_by_local_id(
        &self,
        local_id: String,
    ) -> Result<Option<SystemEvent>, SystemCalendarError>;

    /// Applies edits atomically and returns each resulting event in edit order.
    fn save(&self, edits: Vec<SystemEdit>) -> Result<Vec<SystemEvent>, SystemCalendarError>;

    fn remove(&self, removals: Vec<SystemRemoval>) -> Result<(), SystemCalendarError>;

    /// Creates a new calendar in the iCloud account.
    fn create_calendar(
        &self,
        title: String,
        color: String,
    ) -> Result<SystemCalendar, SystemCalendarError>;

    /// Updates a calendar, leaving `None` fields unchanged.
    fn update_calendar(
        &self,
        id: String,
        title: Option<String>,
        color: Option<String>,
    ) -> Result<(), SystemCalendarError>;

    fn remove_calendar(&self, id: String) -> Result<(), SystemCalendarError>;
}

#[uniffi::export]
impl DazeEngine {
    /// Attaches the EventKit calendar store (exposed as `ICloud` calendars). Without
    /// permission or an iCloud account, no iCloud calendars appear and nothing else changes.
    pub fn set_system_calendars(
        &self,
        store: Arc<dyn SystemCalendarStore>,
    ) -> Result<(), DazeError> {
        let store = Arc::new(System(store));
        Ok(self.engine.set_system_calendars(store)?)
    }

    /// Call on every `EKEventStoreChanged` notification and after calendar permission
    /// changes so the engine notifies the listener to reload.
    pub fn system_calendars_changed(&self) -> Result<(), DazeError> {
        Ok(self.engine.system_calendars_changed()?)
    }

    pub fn create_icloud_calendar(
        &self,
        name: String,
        color: String,
    ) -> Result<CalendarView, DazeError> {
        let calendar = self.engine.create_icloud_calendar(&name, &color);
        Ok(calendar.map_err(bad_input)?.into())
    }
}

// ----- Conversions -------------------------------------------------------------------------

same_cases! {
    core::SystemAccess => SystemAccess { NotDetermined, Restricted, Denied, WriteOnly, Full }
    core::SystemAvailability => SystemAvailability {
        NotSupported, Busy, Free, Tentative, Unavailable,
    }
    core::SystemReply => SystemReply {
        Unknown, Pending, Accepted, Declined, Tentative, Delegated, Completed, InProcess,
    }
    core::SystemFrequency => SystemFrequency { Daily, Weekly, Monthly, Yearly }
    core::SystemSpan => SystemSpan { ThisEvent, FutureEvents }
}

/// Generates `From` impls for structs with matching field names.
macro_rules! same_fields {
    ($($from:ty => $to:ty { $($field:ident),+ $(,)? } $({ $($name:ident: $value:expr),+ })?)+) => {$(
        impl From<$from> for $to {
            fn from(value: $from) -> Self {
                Self { $($field: value.$field.into(),)+ $($($name: $value(value.$name),)+)? }
            }
        }
    )+};
}

same_fields! {
    SystemCalendar => core::SystemCalendar {
        id, title, account, color, allows_changes, is_immutable, is_subscribed, supports_availability,
        is_birthdays,
    }
    SystemPerson => core::SystemPerson { name, url }
    SystemAttendee => core::SystemAttendee {
        person, reply, is_current_user, is_optional, is_resource,
    }
    SystemWeekday => core::SystemWeekday { weekday, week_number }
    core::SystemWeekday => SystemWeekday { weekday, week_number }
    SystemRule => core::SystemRule {
        frequency, interval, days_of_month, months_of_year, weeks_of_year, days_of_year,
        set_positions, first_day_of_week, end,
    } { days_of_week: each }
    core::SystemRule => SystemRule {
        frequency, interval, days_of_month, months_of_year, weeks_of_year, days_of_year,
        set_positions, first_day_of_week, end,
    } { days_of_week: each }
    core::SystemRemoval => SystemRemoval { target, span }
}

impl From<SystemRuleEnd> for core::SystemRuleEnd {
    fn from(end: SystemRuleEnd) -> Self {
        match end {
            SystemRuleEnd::Never => Self::Never,
            SystemRuleEnd::Count { count } => Self::Count(count),
            SystemRuleEnd::Until { ms } => Self::Until(clamped(ms)),
        }
    }
}

impl From<core::SystemRuleEnd> for SystemRuleEnd {
    fn from(end: core::SystemRuleEnd) -> Self {
        match end {
            core::SystemRuleEnd::Never => Self::Never,
            core::SystemRuleEnd::Count(count) => Self::Count { count },
            core::SystemRuleEnd::Until(at) => Self::Until {
                ms: at.as_millisecond(),
            },
        }
    }
}

impl From<SystemEventRef> for core::SystemEventRef {
    fn from(at: SystemEventRef) -> Self {
        Self {
            calendar_id: at.calendar_id,
            local_id: at.local_id,
            occurrence_date: clamped(at.occurrence_ms),
            start: clamped(at.start_ms),
            end: clamped(at.end_ms),
        }
    }
}

impl From<core::SystemEventRef> for SystemEventRef {
    fn from(at: core::SystemEventRef) -> Self {
        Self {
            calendar_id: at.calendar_id,
            local_id: at.local_id,
            occurrence_ms: at.occurrence_date.as_millisecond(),
            start_ms: at.start.as_millisecond(),
            end_ms: at.end.as_millisecond(),
        }
    }
}

impl From<SystemEvent> for core::SystemEvent {
    fn from(event: SystemEvent) -> Self {
        Self {
            reference: event.reference.into(),
            external_id: event.external_id,
            is_detached: event.is_detached,
            is_birthday: event.is_birthday,
            title: event.title,
            location: event.location,
            notes: event.notes,
            url: event.url,
            all_day: event.all_day,
            time_zone: event.time_zone,
            availability: event.availability.into(),
            is_canceled: event.is_canceled,
            is_tentative: event.is_tentative,
            organizer: event.organizer.map(Into::into),
            attendees: each(event.attendees),
            rules: each(event.rules),
            created_at: event.created_ms.map(clamped),
            modified_at: event.modified_ms.map(clamped),
        }
    }
}

impl From<core::SystemChange> for SystemChange {
    fn from(change: core::SystemChange) -> Self {
        match change {
            core::SystemChange::Calendar(id) => Self::Calendar { id },
            core::SystemChange::Title(text) => Self::Title { text },
            core::SystemChange::Location(text) => Self::Location { text },
            core::SystemChange::Notes(text) => Self::Notes { text },
            core::SystemChange::Url(text) => Self::Url { text },
            core::SystemChange::Time {
                start,
                end,
                all_day,
                time_zone,
            } => Self::Time {
                start_ms: start.as_millisecond(),
                end_ms: end.as_millisecond(),
                all_day,
                time_zone,
            },
            core::SystemChange::IsFree(is_free) => Self::Availability { is_free },
            core::SystemChange::Rule(rule) => Self::Rule {
                rule: rule.map(Into::into),
            },
        }
    }
}

impl From<core::SystemEdit> for SystemEdit {
    fn from(edit: core::SystemEdit) -> Self {
        Self {
            target: edit.target.map(Into::into),
            span: edit.span.into(),
            changes: each(edit.changes),
        }
    }
}

struct System(Arc<dyn SystemCalendarStore>);

type CoreResult<T> = Result<T, core::SystemCalendarError>;

impl core::SystemCalendarStore for System {
    fn access(&self) -> core::SystemAccess {
        self.0.access().into()
    }

    fn calendars(&self) -> CoreResult<Option<Vec<core::SystemCalendar>>> {
        Ok(self.0.calendars()?.map(each))
    }

    fn occurrences(
        &self,
        calendar_ids: &[String],
        start: Timestamp,
        end: Timestamp,
    ) -> CoreResult<Vec<core::SystemEvent>> {
        let (start, end) = (start.as_millisecond(), end.as_millisecond());
        Ok(each(self.0.occurrences(
            calendar_ids.to_vec(),
            start,
            end,
        )?))
    }

    fn find_by_external_id(&self, external_id: &str) -> CoreResult<Vec<core::SystemEvent>> {
        Ok(each(self.0.find_by_external_id(external_id.to_string())?))
    }

    fn find_by_local_id(&self, local_id: &str) -> CoreResult<Option<core::SystemEvent>> {
        let found = self.0.find_by_local_id(local_id.to_string())?;
        Ok(found.map(Into::into))
    }

    fn save(&self, edits: &[core::SystemEdit]) -> CoreResult<Vec<core::SystemEvent>> {
        Ok(each(self.0.save(each(edits.to_vec()))?))
    }

    fn remove(&self, removals: &[core::SystemRemoval]) -> CoreResult<()> {
        Ok(self.0.remove(each(removals.to_vec()))?)
    }

    fn create_calendar(&self, title: &str, color: &str) -> CoreResult<core::SystemCalendar> {
        let created = self
            .0
            .create_calendar(title.to_string(), color.to_string())?;
        Ok(created.into())
    }

    fn update_calendar(
        &self,
        id: &str,
        title: Option<&str>,
        color: Option<&str>,
    ) -> CoreResult<()> {
        let owned = |text: Option<&str>| text.map(str::to_string);
        Ok(self
            .0
            .update_calendar(id.to_string(), owned(title), owned(color))?)
    }

    fn remove_calendar(&self, id: &str) -> CoreResult<()> {
        Ok(self.0.remove_calendar(id.to_string())?)
    }
}
