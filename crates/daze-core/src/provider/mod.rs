//! The one interface every calendar source implements.
//!
//! The engine does what is the same for every source: validating input, checking
//! [`Capabilities`], applying alert rules, merging and sorting occurrences, telling the app
//! what changed. A [`CalendarProvider`] does what differs: where events are read, how an
//! edit is carried out, and how changes made elsewhere arrive.
//!
//! # Two kinds of source
//!
//! **Store-backed** sources keep their events in the device database, and
//! [`CalendarProvider::events`] returns [`EventAccess::Stored`]. The engine reads all of
//! them with one range query. [`stored`] has what they share: finding an occurrence and
//! working out which rows an edit changes.
//!
//! - [`LocalProvider`]: the database is the only copy.
//! - [`LinkProvider`]: read-only rows, replaced by each refresh.
//! - [`GoogleProvider`](crate::google::GoogleProvider): `save` and `delete` get their changes
//!   from [`stored`], then store them together with the requests to send, so an offline edit
//!   shows at once and is sent later. `refresh` sends what is in the outbox, in order, and then
//!   syncs from the calendar's saved cursor. `capabilities` narrows what a calendar shared
//!   read-only allows. Things to know:
//!   - Row IDs come from [`EventId::for_provider`]; Google's own ID goes in `remote_id`.
//!   - A split ("this and following") gives the new series a new `id` and `uid` and no
//!     `remote_id` or `etag`, but it keeps the old series' `raw`. That is there so the insert
//!     can carry over fields Daze doesn't show; the IDs inside it are the old series' own.
//!   - `uid` isn't unique within a calendar. Always look rows up by `id`.
//!   - A series row can hold a wall-clock time that a spring-forward night skips. Don't run
//!     `EventTime::validate` on rows that come from an edit.
//!
//! **Live** sources have a source of truth of their own on the device.
//!
//! - [`ICloudProvider`]: EventKit holds the events, and the database only what is Daze's own:
//!   the calendar rows with their settings, and alerts set in Daze. `events` returns
//!   [`EventAccess::Live`], backed by a bridge that the app implements like
//!   [`SecretStore`](crate::platform::SecretStore). The engine asks it for occurrences,
//!   which EventKit has already expanded, and merges them with the stored ones. An edit
//!   becomes one or more saves with EventKit's own spans; [`EditScope::AllEvents`] has none,
//!   and `icloud/write.rs` says how it is done. `EKEventStoreChanged` becomes a change
//!   notification with no refresh. Without access the source has no calendars
//!   ([`CalendarProvider::is_available`]) and everything else works as before. It also serves
//!   the device's birthdays calendar ([`SourceKind::Birthdays`]).

use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::Arc;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::error::{Error, Result};
use crate::model::{
    Calendar, CalendarId, Capabilities, Event, EventId, EventTime, Occurrence, OccurrenceKey,
    SourceKind, Window,
};
use crate::moving::Arrival;
use crate::recur::EditScope;
use crate::store::WholeEvent;

mod icloud;
mod link;
mod local;
pub mod stored;

pub use icloud::ICloudProvider;
pub use link::{FeedFetcher, HttpFetcher, LinkProvider, LinkSubscription};
pub use local::LocalProvider;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A calendar source. See the module documentation for how each one fits.
pub trait CalendarProvider: Send + Sync {
    fn source(&self) -> SourceKind;

    /// Returns whether this provider handles calendars of the given `source`.
    fn serves(&self, source: SourceKind) -> bool {
        source == self.source()
    }

    /// What this calendar supports. The engine refuses anything else before it gets here.
    fn capabilities(&self, calendar: &Calendar) -> Capabilities {
        let _ = calendar;
        Capabilities::for_source(self.source())
    }

    /// Whether the calendar is there right now. One that isn't is left out everywhere, and
    /// keeps its row until it is back or its provider gives up on it.
    fn is_available(&self, calendar: &Calendar) -> bool {
        let _ = calendar;
        true
    }

    /// Where the engine reads this source's events.
    fn events(&self) -> EventAccess<'_> {
        EventAccess::Stored
    }

    /// Creates or changes an event, all or nothing, and returns the ID of the event that now
    /// has the saved content. The input is already validated.
    fn save(&self, request: &SaveRequest<'_>) -> Result<EventId>;

    /// Deletes an event or some occurrences of it, all or nothing. `scope` means nothing for
    /// an event that doesn't repeat.
    fn delete(
        &self,
        calendar: &Calendar,
        target: &Located,
        scope: EditScope,
        context: &WriteContext<'_>,
    ) -> Result<()>;

    /// Loads full series details omitted from `located`, including excluded dates and modified
    /// occurrences.
    fn complete(&self, located: &Located, context: &WriteContext<'_>) -> Result<Located> {
        let _ = context;
        Ok(located.clone())
    }

    /// Returns one occurrence per event in `calendar`, sufficient to move or delete each event.
    /// Live sources may scan only a bounded window around now unless `fully` is true.
    fn everything(
        &self,
        calendar: &Calendar,
        fully: bool,
        context: &WriteContext<'_>,
    ) -> Result<Everything> {
        let _ = (fully, context);
        Err(Error::ReadOnly(format!(
            "calendar {} cannot export events",
            calendar.id
        )))
    }

    /// Atomically creates an event moved from another source or account and records an
    /// [`EventMove`](crate::store::EventMove) for the original. The caller deletes the original.
    fn adopt(
        &self,
        calendar: &Calendar,
        arrival: &Arrival,
        context: &WriteContext<'_>,
    ) -> Result<EventId> {
        let _ = (arrival, context);
        Err(Error::ReadOnly(format!(
            "calendar {} is read-only",
            calendar.id
        )))
    }

    /// Renames or recolors the calendar where it lives. The engine updates its row.
    fn update_calendar(
        &self,
        calendar: &Calendar,
        name: Option<&str>,
        color: Option<&str>,
    ) -> Result<()> {
        let _ = (calendar, name, color);
        Ok(())
    }

    /// Deletes the calendar with its events and secrets, or stops following it.
    fn remove_calendar(&self, calendar: &Calendar) -> Result<()>;

    /// Whether it is time to look for changes made elsewhere.
    fn is_due(&self, calendar: &Calendar, now: Timestamp) -> bool {
        let _ = (calendar, now);
        false
    }

    /// Synchronizes the calendar with its remote source. The engine serializes refreshes per
    /// calendar on its multi-thread tokio runtime. Implementations also persist failure state
    /// on the calendar for UI display.
    fn refresh<'a>(
        &'a self,
        calendar: &'a Calendar,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Refreshed>> {
        let _ = (calendar, now);
        Box::pin(ready(Ok(Refreshed::default())))
    }
}

/// Where a source's events are.
pub enum EventAccess<'a> {
    /// In the device database.
    Stored,
    /// Somewhere that has to be asked each time.
    Live(&'a dyn LiveEvents),
}

/// Events read from outside the device database.
pub trait LiveEvents: Send + Sync {
    /// Every occurrence in these calendars that overlaps the window, in any order.
    fn occurrences(
        &self,
        calendars: &[CalendarId],
        window: Window,
        device_zone: &TimeZone,
    ) -> Result<Vec<Arc<PlacedOccurrence>>>;

    /// `None` when this source has no such event or occurrence.
    fn locate(
        &self,
        event_id: &EventId,
        key: Option<&OccurrenceKey>,
        device_zone: &TimeZone,
    ) -> Result<Option<Located>>;
}

/// An occurrence with the content it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedOccurrence {
    pub occurrence: Occurrence,
    /// The event whose content it shows: the override when there is one.
    pub event: Event,
    /// The series it belongs to, when it repeats.
    pub series: Option<Event>,
}

/// One occurrence, with everything needed to show or edit it.
#[derive(Debug, Clone, PartialEq)]
pub struct Located {
    pub occurrence: Occurrence,
    /// The occurrence's time on the clock, in the event's own zone.
    pub time: EventTime,
    /// The event whose content it shows: the override when there is one.
    pub event: Event,
    /// The series it belongs to, when it repeats.
    pub series: Option<Event>,
    /// Every stored override of the series. Empty for a live source.
    pub overrides: Vec<Event>,
}

impl Located {
    /// Returns the root event and all loaded overrides as a [`WholeEvent`].
    pub fn whole(&self) -> WholeEvent {
        WholeEvent {
            event: self.root().clone(),
            overrides: self.overrides.clone(),
        }
    }

    /// Returns the parent series for a repeating event, or the event itself for a single event.
    pub fn root(&self) -> &Event {
        self.series.as_ref().unwrap_or(&self.event)
    }
}

/// All events discovered in a calendar.
#[derive(Debug, Default)]
pub struct Everything {
    pub events: Vec<Located>,
    /// Count of events that could not be parsed or loaded.
    pub unreadable: u32,
}

/// What a write needs to know besides the edit.
#[derive(Clone, Copy)]
pub struct WriteContext<'a> {
    pub device_zone: &'a TimeZone,
    pub now: Timestamp,
    /// Whether the provider tells an event's guests about the change.
    pub notify_guests: bool,
}

/// An event to store.
pub struct SaveRequest<'a> {
    /// The calendar the event is in now, or is created in.
    pub calendar: &'a Calendar,
    /// The content and time as the user wants them. For an existing event, `time` is that of
    /// the edited occurrence, and `recurrence` is the rule wanted from there on.
    pub event: &'a Event,
    /// What is being changed. `None` creates the event.
    pub target: Option<SaveTarget<'a>>,
    /// Another calendar of the same source to move the event to.
    pub move_to: Option<&'a CalendarId>,
    pub context: WriteContext<'a>,
}

pub struct SaveTarget<'a> {
    pub located: &'a Located,
    /// Means nothing for an event that doesn't repeat.
    pub scope: EditScope,
    /// True when only the event time changed (e.g., drag/resize). `event` then carries the
    /// series' content for wider scopes, and detached occurrences preserve their own content.
    pub only_time: bool,
}

/// What a refresh changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Refreshed {
    /// The calendar's own row, its status included.
    pub calendar: bool,
    pub events: bool,
    /// Overrides now at another time than before. Their alerts keep their IDs, so the engine
    /// has to forget that the old ones were already delivered.
    pub moved: Vec<EventId>,
}
