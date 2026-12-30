//! What an iCloud event is called.
//!
//! # The event
//!
//! `Event::uid` is EventKit's external identifier. The server hands it out, so it is the same
//! on every device and for every occurrence of a series, which is what alert IDs need. Its
//! documented weaknesses, and what happens here:
//!
//! - **Several events can share it**: one file imported into two calendars, or an event in a
//!   shared calendar that the person is also invited to. Those are copies of one event, so
//!   they share a `uid`, and so also their alerts. They differ in row ID, which names the
//!   calendar too. Two different events in *one* calendar aren't a documented case. Should it
//!   happen, their row IDs also carry the local identifier, so that both can be shown and
//!   edited. A row ID made before the other event was seen doesn't have it. What it means is
//!   decided by asking for every event with the identifier, whatever was on screen, and when
//!   the key doesn't settle it either, the call fails.
//! - **It can be missing** until a new event has been synced. The local identifier stands in
//!   for it, marked as local. When the real one appears, Daze's data moves over to it. Until
//!   then the alert IDs of that event don't match those of another device, which doesn't have
//!   the event yet either.
//! - **A changed occurrence can have a suffix**, `/RID=` and a number. It isn't documented,
//!   but it is what a changed occurrence of a synced series looks like. It is cut off, because
//!   which occurrence it is comes from the key.
//! - **Someone else can choose it**: whoever sends an invitation or writes to a shared
//!   calendar. So text that looks like one of Daze's own marks is escaped, and an event is
//!   only ever changed when the calendar, the identifier and the key single it out.
//!
//! `eventIdentifier` and `calendarItemIdentifier` aren't used to name anything for longer than
//! that: they differ between devices, and a full sync replaces them.
//!
//! # The occurrence
//!
//! The key is made from `occurrenceDate`, where the repeat rule put the occurrence. EventKit
//! keeps it when the occurrence is moved. An all-day key is a date and a floating one a clock
//! time, so neither depends on the zone a device is in.
//!
//! # The row ID
//!
//! It spells out the calendar's ID in Daze, the key if the occurrence was changed on its own,
//! and the `uid`. An event can then be found again from its ID alone, after a relaunch and
//! without a table of every event that was ever seen. The fixed start and Daze's own calendar
//! ID keep it apart from every other source's IDs, whatever the server put in the `uid`.

use crate::model::{CalendarId, EventId, OccurrenceKey};
use crate::platform::SystemEvent;

const PREFIX: &str = "icloud:";
/// Marks a `uid` that is a local identifier.
const LOCAL: &str = "local:";
/// Marks one that is an external identifier but starts like a mark.
const EXTERNAL: &str = "external:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EventName {
    pub calendar: CalendarId,
    /// Set for an occurrence that was changed on its own.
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
}

impl<'a> Uid<'a> {
    pub fn parse(uid: &'a str) -> Self {
        if let Some(local) = uid.strip_prefix(LOCAL) {
            Uid::Local(local)
        } else {
            Uid::External(uid.strip_prefix(EXTERNAL).unwrap_or(uid))
        }
    }
}

impl std::fmt::Display for Uid<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Uid::Local(id) => write!(f, "{LOCAL}{id}"),
            Uid::External(id) if id.starts_with(LOCAL) || id.starts_with(EXTERNAL) => {
                write!(f, "{EXTERNAL}{id}")
            }
            Uid::External(id) => f.write_str(id),
        }
    }
}

pub(super) fn uid_of(event: &SystemEvent) -> String {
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
