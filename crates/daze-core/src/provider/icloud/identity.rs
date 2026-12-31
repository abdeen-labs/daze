//! Stable identity mapping for iCloud (EventKit) events.
//!
//! # Event UID
//!
//! `Event::uid` maps to EventKit's `calendarItemExternalIdentifier`, which is server-assigned
//! and shared across devices and occurrences (required for cross-device alert deduplication).
//! Known edge cases:
//!
//! - **Shared external IDs**: importing an ICS file into two calendars or appearing in both a
//!   shared calendar and an invite gives multiple events the same `uid`. Across calendars, the
//!   row ID disambiguates by including `calendar_id`. If two distinct events share a `uid`
//!   within the same calendar, their row IDs also embed `local_id`. If a stale row ID without
//!   `local_id` is ambiguous even after matching by occurrence key, the operation fails.
//! - **Missing external ID**: newly created local events may lack one until iCloud syncs.
//!   `local_id` stands in (tagged `local:`) and migrates once the external ID appears.
//! - **Detached occurrence suffix**: synced detached occurrences may carry an undocumented
//!   `/RID=<num>` suffix, which is stripped because the occurrence key identifies the slot.
//! - **Birthdays**: each device generates birthday events locally from its contacts, so
//!   their identifiers are not shared across devices. The age-stripped title stands in
//!   (tagged `birthday:`) because the age changes each year. Two contacts with the same name
//!   share a `uid`, and devices using different locales produce different `uid`s.
//! - **Untrusted values**: remote invitees/sharers can choose arbitrary external IDs, so
//!   values colliding with internal prefixes are escaped with `external:`.
//!
//! `eventIdentifier` and `calendarItemIdentifier` are device-local and volatile across full
//! syncs, so they are only used transiently.
//!
//! # Occurrence key
//!
//! Derived from `occurrenceDate` (the rule-scheduled slot), which EventKit preserves across
//! moves. All-day keys use a date and floating keys use civil time, keeping keys independent
//! of device time zone.
//!
//! # Row ID
//!
//! Encodes `calendar_id`, optional detached occurrence key, optional `local_id`, and `uid`.
//! This allows re-resolving an event across restarts without storing a mapping table, while
//! staying disjoint from other providers' IDs.

use crate::model::{CalendarId, EventId, OccurrenceKey};
use crate::platform::SystemEvent;

const PREFIX: &str = "icloud:";
/// Marks a `uid` that is a local identifier.
const LOCAL: &str = "local:";
/// Marks a `uid` derived from a birthday event's title.
const BIRTHDAY: &str = "birthday:";
/// Marks one that is an external identifier but starts like a mark.
const EXTERNAL: &str = "external:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EventName {
    pub calendar: CalendarId,
    /// Set for detached occurrences.
    pub key: Option<OccurrenceKey>,
    /// Set only to tell apart events of one calendar that share a `uid`.
    pub local_id: Option<String>,
    pub uid: String,
}

impl EventName {
    pub fn id(&self) -> EventId {
        let key = self.key.as_ref().map(|key| key.to_string());
        let local = self.local_id.as_deref().unwrap_or_default();
        // The length says where the local ID ends, since neither ID's alphabet is known.
        EventId(format!(
            "{PREFIX}{}:{}:{}:{local}{}",
            self.calendar,
            key.unwrap_or_default(),
            local.len(),
            self.uid
        ))
    }

    /// `None` for the ID of another source's event.
    pub fn parse(id: &EventId) -> Option<Self> {
        let rest = id.as_str().strip_prefix(PREFIX)?;
        let (calendar, rest) = rest.split_once(':')?;
        let (key, rest) = rest.split_once(':')?;
        let (length, rest) = rest.split_once(':')?;
        let (local, uid) = rest.split_at_checked(length.parse().ok()?)?;
        Some(Self {
            calendar: calendar.into(),
            key: if key.is_empty() {
                None
            } else {
                Some(key.parse().ok()?)
            },
            local_id: (!local.is_empty()).then(|| local.to_string()),
            uid: uid.to_string(),
        })
    }

    /// The name of the series this is an occurrence of.
    pub fn series(&self) -> Self {
        Self {
            key: None,
            ..self.clone()
        }
    }
}

/// How the IDs of all events in a calendar start.
pub(super) fn id_prefix(calendar: Option<&CalendarId>) -> String {
    match calendar {
        Some(calendar) => format!("{PREFIX}{calendar}:"),
        None => PREFIX.to_string(),
    }
}

/// What a `uid` is in the store's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Uid<'a> {
    External(&'a str),
    /// Stands in for a missing external one.
    Local(&'a str),
    /// Birthday title with the age stripped.
    Birthday(&'a str),
}

impl<'a> Uid<'a> {
    pub fn parse(uid: &'a str) -> Self {
        if let Some(local) = uid.strip_prefix(LOCAL) {
            Uid::Local(local)
        } else if let Some(title) = uid.strip_prefix(BIRTHDAY) {
            Uid::Birthday(title)
        } else {
            Uid::External(uid.strip_prefix(EXTERNAL).unwrap_or(uid))
        }
    }
}

impl std::fmt::Display for Uid<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Uid::Local(id) => write!(f, "{LOCAL}{id}"),
            Uid::Birthday(title) => write!(f, "{BIRTHDAY}{title}"),
            Uid::External(id)
                if [LOCAL, BIRTHDAY, EXTERNAL]
                    .iter()
                    .any(|mark| id.starts_with(mark)) =>
            {
                write!(f, "{EXTERNAL}{id}")
            }
            Uid::External(id) => f.write_str(id),
        }
    }
}

pub(super) fn uid_of(event: &SystemEvent) -> String {
    if event.is_birthday {
        return Uid::Birthday(&without_age(&event.title)).to_string();
    }
    let external = event.external_id.as_deref().unwrap_or_default();
    let of_series = match external.rsplit_once("/RID=") {
        Some((series, number))
            if event.is_detached && !series.is_empty() && number.parse::<i64>().is_ok() =>
        {
            series
        }
        _ => external,
    };
    if of_series.is_empty() {
        return Uid::Local(&event.reference.local_id).to_string();
    }
    Uid::External(of_series).to_string()
}

/// Strips numbers and their ordinal suffixes (such as `"48th"` or `"48."`) from `title`.
fn without_age(title: &str) -> String {
    let mut kept = String::with_capacity(title.len());
    let mut is_number = false;
    for c in title.chars() {
        let is_ending = c.is_ascii_lowercase() || matches!(c, '.' | ':' | 'º' | 'ª' | '°');
        is_number = c.is_numeric() || (is_number && is_ending);
        if !is_number {
            kept.push(c);
        }
    }
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}
