//! Alert payload content and deterministic cross-device alert IDs.

use daze_core::model::{AlertSpec, OccurrenceKey};
use daze_crypto::{AlertPayload, EventRef, IdKey};
use daze_proto::AlertId;
use jiff::ToSpan;
use jiff::civil::{Date, date};
use serde::{Deserialize, Serialize};

use crate::convert::{alert_out, calendar_out};

/// Display payload for an alert notification (relative timing copy is formatted by the UI).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertContent {
    /// Truncated if excessively long.
    pub title: String,
    pub location: Option<String>,
    pub time: AlertTime,
    /// `None` if an event identifier exceeded the payload size limit.
    pub event: Option<AlertedEvent>,
    /// Link to the event's call. Untrusted, like the rest of the event. `None` if the alert had
    /// no room for it, so `None` doesn't mean that the event has no call.
    #[serde(default)]
    pub call: Option<String>,
}

/// Redacts event fields to prevent leaking private calendar data in logs.
impl std::fmt::Debug for AlertContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AlertContent(..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertTime {
    /// Unix seconds.
    Timed { start: i64, end: i64 },
    /// Exclusive end date (day after the last day).
    AllDay { start: Date, end: Date },
}

/// Stable reference identifying a specific alert of an event across devices.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AlertedEvent {
    /// Cross-device stable calendar key (never a device-local identifier except for synced
    /// local calendars).
    pub calendar: String,
    pub uid: String,
    /// Serialized occurrence key.
    pub occurrence: String,
    pub timing: AlertTiming,
}

impl std::fmt::Debug for AlertedEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AlertedEvent(..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AlertTiming {
    /// Derived from event alerts, alert rules, or defaults.
    Planned(AlertSpec),
    /// Unix seconds.
    Snoozed { until: i64 },
}

/// Derives deterministic cross-device alert and calendar IDs under the account key.
/// Rotates whenever a device is removed.
#[derive(Clone)]
pub struct AlertIds(IdKey);

impl AlertIds {
    pub(crate) fn new(key: IdKey) -> Self {
        Self(key)
    }

    /// Returns `None` if `event.occurrence` is not a valid occurrence key.
    pub fn id(&self, event: &AlertedEvent) -> Option<AlertId> {
        match event.timing {
            AlertTiming::Planned(spec) => {
                planned_id(self.0.expose_bytes(), &event.uid, &event.occurrence, spec)
            }
            AlertTiming::Snoozed { until } => Some(alert_out(self.0.snoozed_alert_id(
                &event.uid,
                &event.occurrence,
                until,
            ))),
        }
    }

    /// Raw ID derivation key passed to `daze-core`. Cannot decrypt payloads, but allows
    /// correlating opaque alert IDs on the server.
    pub fn key(&self) -> &[u8] {
        self.0.expose_bytes()
    }

    /// Derives the opaque server-side calendar ID from a stable calendar key.
    pub fn calendar(&self, stable_key: &str) -> daze_proto::CalendarId {
        calendar_out(self.0.calendar_id(stable_key))
    }
}

/// Computes a planned alert ID under an arbitrary key (e.g., pre-sync local key).
pub(crate) fn planned_id(
    id_key: &[u8],
    uid: &str,
    occurrence: &str,
    spec: AlertSpec,
) -> Option<AlertId> {
    let key: OccurrenceKey = occurrence.parse().ok()?;
    daze_core::alerts::alert_id(id_key, uid, &key, spec)
        .parse()
        .ok()
}

const EPOCH: Date = date(1970, 1, 1);

fn days(day: Date) -> i32 {
    EPOCH.until(day).map_or(0, |span| span.get_days())
}

fn day(days: i32) -> Option<Date> {
    EPOCH.checked_add(days.days()).ok()
}

impl From<&AlertedEvent> for EventRef {
    fn from(event: &AlertedEvent) -> Self {
        Self {
            calendar_key: event.calendar.clone(),
            uid: event.uid.clone(),
            occurrence: event.occurrence.clone(),
            timing: match event.timing {
                AlertTiming::Planned(AlertSpec::Before { minutes }) => {
                    daze_crypto::AlertTiming::Before { minutes }
                }
                AlertTiming::Planned(AlertSpec::OnDay {
                    days_before,
                    minute_of_day,
                }) => daze_crypto::AlertTiming::OnDay {
                    days_before,
                    minute_of_day,
                },
                AlertTiming::Snoozed { until } => daze_crypto::AlertTiming::Snoozed { until },
            },
        }
    }
}

impl From<&EventRef> for AlertedEvent {
    fn from(event: &EventRef) -> Self {
        Self {
            calendar: event.calendar_key.clone(),
            uid: event.uid.clone(),
            occurrence: event.occurrence.clone(),
            timing: match event.timing {
                daze_crypto::AlertTiming::Before { minutes } => {
                    AlertTiming::Planned(AlertSpec::Before { minutes })
                }
                daze_crypto::AlertTiming::OnDay {
                    days_before,
                    minute_of_day,
                } => AlertTiming::Planned(AlertSpec::OnDay {
                    days_before,
                    minute_of_day,
                }),
                daze_crypto::AlertTiming::Snoozed { until } => AlertTiming::Snoozed { until },
            },
        }
    }
}

impl From<&AlertContent> for AlertPayload {
    fn from(content: &AlertContent) -> Self {
        Self {
            title: content.title.clone(),
            location: content.location.clone(),
            time: match content.time {
                AlertTime::Timed { start, end } => daze_crypto::EventTime::Timed { start, end },
                AlertTime::AllDay { start, end } => daze_crypto::EventTime::AllDay {
                    first_day: days(start),
                    end_day: days(end),
                },
            },
            event: content.event.as_ref().map(EventRef::from),
            call: content.call.clone(),
        }
    }
}

impl AlertContent {
    /// Returns `None` if an all-day date offset is out of range.
    pub(crate) fn from_payload(payload: AlertPayload) -> Option<Self> {
        Some(Self {
            title: payload.title,
            location: payload.location,
            time: match payload.time {
                daze_crypto::EventTime::Timed { start, end } => AlertTime::Timed { start, end },
                daze_crypto::EventTime::AllDay { first_day, end_day } => AlertTime::AllDay {
                    start: day(first_day)?,
                    end: day(end_day)?,
                },
            },
            event: payload.event.as_ref().map(AlertedEvent::from),
            call: payload.call,
        })
    }
}
