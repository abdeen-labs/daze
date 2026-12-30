//! What an alert says, and what identifies it.

use daze_core::model::{AlertSpec, OccurrenceKey};
use daze_crypto::{AlertPayload, EventRef, IdKey};
use daze_proto::AlertId;
use jiff::ToSpan;
use jiff::civil::{Date, date};
use serde::{Deserialize, Serialize};

use crate::convert::{alert_out, calendar_out};

/// What to show for an alert. The app words the rest ("in 10 minutes") itself.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertContent {
    /// Shortened if it was very long.
    pub title: String,
    pub location: Option<String>,
    pub time: AlertTime,
    /// `None` if a part of it was too long to send.
    pub event: Option<AlertedEvent>,
}

/// Prints nothing of the event, so that it can't end up in a log.
impl std::fmt::Debug for AlertContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AlertContent(..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertTime {
    /// Unix seconds.
    Timed { start: i64, end: i64 },
    /// `end` is the day after the last.
    AllDay { start: Date, end: Date },
}

/// Which alert of which event this is.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AlertedEvent {
    /// The calendar's stable key: the same on every device. For a Google calendar, the account's
    /// address and the calendar's ID; never an ID that was made on this device, except for a
    /// local calendar, whose ID is synced.
    pub calendar: String,
    pub uid: String,
    /// The occurrence key's text.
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
    /// As a rule or the event says.
    Planned(AlertSpec),
    /// Unix seconds.
    Snoozed { until: i64 },
}

/// Computes the IDs that all of an account's devices give their alerts. They are what keeps two
/// devices from sending the same alert twice, so the app has to use these for the alerts it
/// shows itself too. They change when a device is removed.
#[derive(Clone)]
pub struct AlertIds(IdKey);

impl AlertIds {
    pub(crate) fn new(key: IdKey) -> Self {
        Self(key)
    }

    /// `None` if the occurrence isn't valid.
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

    /// The key itself, for the engine, which makes the IDs of planned alerts too. It can't
    /// decrypt anything, but whoever has it can recognize alerts on the server.
    pub fn key(&self) -> &[u8] {
        self.0.expose_bytes()
    }

    /// The opaque ID under which the server knows a calendar.
    pub fn calendar(&self, stable_key: &str) -> daze_proto::CalendarId {
        calendar_out(self.0.calendar_id(stable_key))
    }
}

/// The ID under any key, such as the one the engine had before sync was set up.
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
        }
    }
}

impl AlertContent {
    /// `None` if it has a day that doesn't exist.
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
        })
    }
}
