//! Events, as every calendar source hands them to the engine.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::alert::EventAlerts;
use super::ids::{CalendarId, EventId};
use super::mirroring::Mirror;
use super::time::{EventTime, OccurrenceKey};

/// One stored event. It is one of three things:
///
/// - a single event: `recurrence` and `override_of` are both `None`;
/// - a series: `recurrence` is set, and `time` describes its first occurrence;
/// - an override: `override_of` names the series and the occurrence it replaces. A moved
///   or edited occurrence carries its new content here. A deleted occurrence is an
///   override whose `status` is [`EventStatus::Cancelled`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: EventId,
    pub calendar_id: CalendarId,
    /// The identifier that is the same on every device and in every copy of this event:
    /// the iCalendar `UID`, Google's event ID, or EventKit's external identifier. Overrides
    /// share their series' `uid`. Alert IDs are built from it.
    pub uid: String,
    /// The provider's own handle for this row, when it differs from `uid`.
    pub remote_id: Option<String>,
    /// The provider's version tag, sent back to detect a conflicting change.
    pub etag: Option<String>,
    /// iCalendar `SEQUENCE`.
    pub sequence: i64,

    pub title: String,
    pub notes: Option<String>,
    pub location: Option<String>,
    pub url: Option<String>,

    pub time: EventTime,
    pub recurrence: Option<Recurrence>,
    pub override_of: Option<OverrideOf>,

    pub status: EventStatus,
    pub availability: Availability,
    pub visibility: Visibility,
    pub event_type: EventType,
    /// What only events of this type have. Absent in rows from before it existed.
    #[serde(default)]
    pub type_details: Option<TypeDetails>,
    /// A color for this event alone, as `#RRGGBB`. `None` uses the calendar's color.
    pub color: Option<String>,

    pub organizer: Option<Person>,
    pub attendees: Vec<Attendee>,
    pub conference: Option<Conference>,
    pub attachments: Vec<Attachment>,

    pub alerts: EventAlerts,

    /// Set on a copy that a mirroring rule made. This is a claim that anyone can make, except
    /// that such an event is never copied again; see [`crate::mirroring`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Mirror>,

    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    /// The provider's original payload (Google's JSON, for example), kept so that an edit
    /// in Daze never wipes a field Daze doesn't show. Opaque to everything but its provider.
    pub raw: Option<String>,
}

impl Event {
    /// A blank single event, ready to be filled in.
    pub fn new(calendar_id: CalendarId, title: impl Into<String>, time: EventTime) -> Self {
        let id = EventId::generate();
        Self {
            uid: id.0.clone(),
            id,
            calendar_id,
            remote_id: None,
            etag: None,
            sequence: 0,
            title: title.into(),
            notes: None,
            location: None,
            url: None,
            time,
            recurrence: None,
            override_of: None,
            status: EventStatus::Confirmed,
            availability: Availability::Busy,
            visibility: Visibility::Default,
            event_type: EventType::Default,
            type_details: None,
            color: None,
            organizer: None,
            attendees: Vec::new(),
            conference: None,
            attachments: Vec::new(),
            alerts: EventAlerts::Inherit,
            mirror: None,
            created_at: None,
            updated_at: None,
            raw: None,
        }
    }

    pub fn is_series(&self) -> bool {
        self.recurrence.is_some()
    }

    pub fn is_override(&self) -> bool {
        self.override_of.is_some()
    }

    pub fn is_cancelled(&self) -> bool {
        self.status == EventStatus::Cancelled
    }

    /// Whether anyone besides the user is invited. A booked room isn't a guest.
    pub fn has_guests(&self) -> bool {
        self.attendees
            .iter()
            .any(|attendee| !attendee.is_self && !attendee.is_resource)
    }

    /// The user's own reply, when they are on the guest list.
    pub fn self_rsvp(&self) -> Option<RsvpStatus> {
        self.attendees
            .iter()
            .find(|attendee| attendee.is_self)
            .map(|attendee| attendee.rsvp)
    }
}

/// How a series repeats. Each list holds iCalendar values without their property name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Recurrence {
    /// `RRULE` bodies, such as `FREQ=WEEKLY;BYDAY=MO,WE`. Kept as text so a provider's rule
    /// round-trips exactly.
    pub rules: Vec<String>,
    /// `EXRULE` bodies. Rare and deprecated, but feeds contain them.
    pub exclusion_rules: Vec<String>,
    /// Extra occurrence starts (`RDATE`).
    pub extra_dates: Vec<OccurrenceKey>,
    /// Occurrences removed from the series (`EXDATE`).
    pub excluded_dates: Vec<OccurrenceKey>,
}

/// Marks an event as the replacement for one occurrence of a series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverrideOf {
    pub series_id: EventId,
    pub key: OccurrenceKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventStatus {
    Confirmed,
    Tentative,
    Cancelled,
}

/// Whether the event blocks time ("busy") or not ("free").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Availability {
    Busy,
    Free,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Visibility {
    Default,
    Public,
    Private,
    Confidential,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventType {
    Default,
    FocusTime,
    OutOfOffice,
    WorkingLocation,
    Birthday,
    FromGmail,
}

/// Settings that belong to one [`EventType`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeDetails {
    FocusTime {
        decline: AutoDecline,
        decline_message: Option<String>,
        /// Show "do not disturb" in chat during the event.
        do_not_disturb: bool,
    },
    OutOfOffice {
        decline: AutoDecline,
        decline_message: Option<String>,
    },
    WorkingLocation(WorkPlace),
}

/// What happens to meetings that overlap focus time or out-of-office events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoDecline {
    Nothing,
    AllConflicts,
    /// Only invitations received after the event was created.
    NewConflicts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkPlace {
    Home,
    Office { label: Option<String> },
    Custom { label: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub name: Option<String>,
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attendee {
    pub person: Person,
    pub rsvp: RsvpStatus,
    /// This attendee is the user.
    pub is_self: bool,
    pub is_organizer: bool,
    pub is_optional: bool,
    /// A room or piece of equipment rather than a person.
    pub is_resource: bool,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RsvpStatus {
    NeedsAction,
    Accepted,
    Tentative,
    Declined,
}

/// A video or phone meeting attached to the event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conference {
    /// The link to join.
    pub url: String,
    /// The service's name, such as "Google Meet", when known.
    pub label: Option<String>,
}

impl Conference {
    /// Stands in for the address of a meeting that the provider has yet to make. It isn't a
    /// web link, so the app never opens it.
    const REQUESTED: &str = "daze:new-meeting";

    /// Asks the calendar's provider for a meeting of its own.
    pub fn requested() -> Self {
        Self {
            url: Self::REQUESTED.to_string(),
            label: None,
        }
    }

    pub fn is_requested(&self) -> bool {
        self.url == Self::REQUESTED
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub url: String,
    pub title: Option<String>,
    pub mime_type: Option<String>,
}

/// One concrete appearance of an event on the calendar: a single event, or one occurrence
/// of a series after overrides and exclusions are applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Occurrence {
    /// The row whose content this occurrence shows: the override when there is one,
    /// otherwise the series or single event.
    pub event_id: EventId,
    /// The series this occurrence belongs to, when it repeats.
    pub series_id: Option<EventId>,
    /// Where the repeat rule placed this occurrence. For a single event, its own start.
    pub key: OccurrenceKey,
    pub start: Timestamp,
    /// Exclusive.
    pub end: Timestamp,
    /// For an all-day occurrence, the dates it covers (`end` exclusive). `start` and `end`
    /// are then local midnights on the device.
    pub all_day: Option<AllDaySpan>,
    /// The content comes from an override rather than the series itself.
    pub is_override: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllDaySpan {
    pub start: jiff::civil::Date,
    /// Exclusive.
    pub end: jiff::civil::Date,
}

/// A set of row changes to store together, all or nothing. Editing one occurrence of a
/// series, or splitting a series in two, produces one of these.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Changes {
    /// Rows to insert or replace, matched by `id`.
    pub upsert: Vec<Event>,
    /// Rows to remove. Removing a series removes its overrides too.
    pub delete: Vec<EventId>,
}
