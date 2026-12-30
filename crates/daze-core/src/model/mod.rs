//! The engine's vocabulary. Every calendar source produces these types, and every other
//! module consumes them.

pub mod alert;
pub mod calendar;
pub mod event;
pub mod ids;
pub mod mirroring;
pub mod repeat;
pub mod time;

pub use alert::{
    AlertDefaults, AlertRule, AlertSpec, Comparison, Condition, EventAlerts, PlannedAlert,
    RuleAction,
};
pub use calendar::{
    AccessRole, Account, Calendar, Capabilities, GoogleState, LinkState, SourceKind,
};
pub use event::{
    AllDaySpan, Attachment, Attendee, AutoDecline, Availability, Changes, Conference, Event,
    EventStatus, EventType, Occurrence, OverrideOf, Person, Recurrence, RsvpStatus, TypeDetails,
    Visibility, WorkPlace,
};
pub use ids::{AccountId, CalendarId, EventId, MirroringRuleId, RuleId};
pub use mirroring::{Mirror, MirrorTitle, MirroredCalendar, MirroringOptions, MirroringRule};
pub use repeat::{Frequency, MonthlyMode, RepeatEnd, RepeatRule, Weekday};
pub use time::{EventTime, OccurrenceKey, Window, Zone, to_civil, to_instant};
