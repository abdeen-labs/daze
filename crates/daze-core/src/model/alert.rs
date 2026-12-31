//! Alerts and the rules that decide which alerts an event gets.
//!
//! Alerts are set in Daze and sent by Daze. The most specific match wins:
//!
//! 1. the event's own alerts ([`EventAlerts::Custom`]);
//! 2. conditional rules ([`AlertRule`]), highest priority first;
//! 3. the calendar's default ([`super::calendar::Calendar::default_alerts`]);
//! 4. the app default.
//!
//! A conditional rule either replaces the calendar default or adds to it. Muted calendars
//! ([`super::calendar::Calendar::muted`]) suppress all alerts regardless of these settings.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::event::{EventType, RsvpStatus};
use super::ids::{CalendarId, EventId, RuleId};
use super::time::OccurrenceKey;

/// When one alert fires, relative to the event it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AlertSpec {
    /// This many minutes before the event starts; `0` is at the start. For an all-day
    /// event the start is local midnight on its first day, which is how Google counts.
    Before { minutes: u32 },
    /// At a time of day (`minute_of_day`, minutes after midnight) this many days before
    /// the day the event starts; `0` is the day itself. "9:00 the day before" is
    /// `days_before: 1, minute_of_day: 540`. The clock is the event's own zone for a timed
    /// event and the device's for an all-day one.
    OnDay {
        days_before: u32,
        minute_of_day: u16,
    },
}

/// A default set of alerts, kept separately for timed and all-day events because "10
/// minutes before" makes no sense for a birthday.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AlertDefaults {
    pub timed: Vec<AlertSpec>,
    pub all_day: Vec<AlertSpec>,
}

/// The alerts set on an event itself.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EventAlerts {
    /// Use the rules and defaults.
    #[default]
    Inherit,
    /// Exactly these and nothing from the rules. An empty list means no alerts.
    Custom(Vec<AlertSpec>),
}

/// A conditional rule, such as "any event with a location also alerts at 2 hours".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertRule {
    pub id: RuleId,
    pub name: String,
    pub enabled: bool,
    /// Higher numbers are considered first.
    pub priority: i64,
    /// The calendars this rule covers. `None` is every calendar.
    pub calendars: Option<Vec<CalendarId>>,
    /// All of these must hold. An empty list always matches.
    pub conditions: Vec<Condition>,
    pub action: RuleAction,
    pub alerts: Vec<AlertSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuleAction {
    /// Use this rule's alerts instead of the calendar default. When several matching
    /// rules replace, the one with the highest priority wins.
    Replace,
    /// Add this rule's alerts to whatever the default or the winning replacement gives.
    Add,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Condition {
    AllDay(bool),
    HasGuests(bool),
    HasLocation(bool),
    HasVideoLink(bool),
    /// The user's own reply is one of these. An event with no guest list doesn't match.
    Rsvp(Vec<RsvpStatus>),
    EventType(Vec<EventType>),
    /// The title contains this text, ignoring case.
    TitleContains(String),
    /// The event's length compared with a number of minutes.
    Duration {
        comparison: Comparison,
        minutes: u32,
    },
    /// The event starts within this span of the day, in minutes after midnight on the
    /// device's clock. `from > to` wraps past midnight (22:00 to 06:00). All-day events
    /// never match.
    TimeOfDay {
        from_minute: u16,
        to_minute: u16,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Comparison {
    AtLeast,
    AtMost,
}

/// One alert that should fire: an [`AlertSpec`] resolved against a concrete occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedAlert {
    /// An HMAC of the event's `uid`, the occurrence key and the spec, under the ID key.
    /// Two devices compute the same ID for the same alert, so nothing sends twice.
    pub id: String,
    pub event_id: EventId,
    pub key: OccurrenceKey,
    pub spec: AlertSpec,
    pub fire_at: Timestamp,
    pub occurrence_start: Timestamp,
    pub occurrence_end: Timestamp,
}
