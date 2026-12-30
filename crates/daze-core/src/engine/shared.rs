//! What an engine offers to the crate that keeps the user's devices in step (`daze-app`).
//!
//! The engine doesn't know the alert server. It lets that crate read and change what is stored,
//! in one transaction with sync's own state, plan alerts under the key that all devices share,
//! and watch Google calendars with somebody else's server. The app itself has no use for any
//! of this.

use std::sync::Arc;

use jiff::Timestamp;
use sha2::{Digest, Sha256};
use tokio::runtime::Handle;

use super::alerts::{ends_at, snoozed_event};
use super::{ChangeSet, DueAlerts, Engine, lock};
use crate::error::{Error, Result};
use crate::google::channels::NoticeServer;
use crate::model::{AllDaySpan, Calendar, CalendarId, EventId, OccurrenceKey, SourceKind, Window};
use crate::provider::ICloudProvider;
use crate::store::{OneOffAlert, StoreTransaction};

/// An occurrence that has an alert, as far as the alert says something about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertedOccurrence {
    /// The event, or the series.
    pub event_id: EventId,
    pub calendar_id: CalendarId,
    pub uid: String,
    pub key: OccurrenceKey,
    pub title: String,
    pub location: Option<String>,
    pub start: Timestamp,
    pub end: Timestamp,
    pub all_day: Option<AllDaySpan>,
    /// When it is over as far as alerts are concerned.
    pub ends_at: Timestamp,
}

impl Engine {
    /// Where the engine does its work in the background. It ends with the engine.
    pub fn runtime(&self) -> Result<&Handle> {
        match &self.runtime {
            Some(runtime) => Ok(runtime.handle()),
            None => Err(Error::Other("the engine is closed".to_string())),
        }
    }

    pub fn now(&self) -> Timestamp {
        (self.core.clock)()
    }

    /// Runs `work` in one transaction, while no edit is under way, and then tells the app what
    /// `work` says it changed. See [`Store::transaction`](crate::store::Store::transaction).
    pub fn transaction<T, E: From<Error>>(
        &self,
        work: impl FnOnce(&StoreTransaction) -> std::result::Result<(T, ChangeSet), E>,
    ) -> std::result::Result<T, E> {
        let (value, changes) = {
            let _editing = lock(&self.core.editing);
            self.core.store.transaction::<_, E>(work)?
        };
        if changes.events || changes.alerts {
            self.core.icloud.alerts_changed();
        }
        self.core.announce(changes);
        Ok(value)
    }

    /// Reports a change that was made somewhere else.
    pub fn report(&self, changes: ChangeSet) {
        self.core.announce(changes);
    }

    /// Every calendar there is a row for, also those that can't be used right now.
    pub fn stored_calendars(&self) -> Result<Vec<Calendar>> {
        self.core.store.calendars()
    }

    /// Whether the calendar's events can be read right now.
    pub fn is_available(&self, calendar: &Calendar) -> bool {
        !super::is_removed(calendar) && self.core.is_available(calendar)
    }

    /// The key that names this device's alerts while it doesn't sync.
    pub fn own_alert_key(&self) -> Result<Vec<u8>> {
        self.core.id_key()
    }

    /// The alerts from `from` until `to`, soonest first, whatever has become of them. IDs are
    /// made under `id_key`. `one_offs` are the snoozed alerts to include.
    ///
    /// The rule of [`Engine::pending_alerts`] holds here too: an alert that was over when Daze
    /// first learned of it isn't among them.
    pub fn alerts_under(
        &self,
        id_key: &[u8],
        from: Timestamp,
        to: Timestamp,
        one_offs: &[OneOffAlert],
    ) -> Result<DueAlerts> {
        self.due_alerts(from, to, id_key, one_offs)
    }

    /// The alerts snoozed on this device, soonest first.
    pub fn one_off_alerts(&self, before: Timestamp) -> Result<Vec<OneOffAlert>> {
        let window = Window::new(Timestamp::MIN, before);
        self.core.store.one_off_alerts(window)
    }

    /// The occurrence with an alert, by the event's row. [`Error::NotFound`] if it is gone.
    pub fn alerted_occurrence(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
    ) -> Result<AlertedOccurrence> {
        let located = self.core.locate_for_alert(event_id, key)?;
        Ok(AlertedOccurrence {
            event_id: snoozed_event(&located),
            calendar_id: located.event.calendar_id,
            uid: located.event.uid,
            key: located.occurrence.key.clone(),
            title: located.event.title,
            location: located.event.location,
            start: located.occurrence.start,
            end: located.occurrence.end,
            ends_at: ends_at(&located.occurrence),
            all_day: located.occurrence.all_day,
        })
    }

    /// The row ID of the event with this `uid` in the calendar: of the series, if it repeats.
    /// Events that are read live always get one, whether or not they exist.
    pub fn event_with_uid(&self, calendar: &Calendar, uid: &str) -> Result<Option<EventId>> {
        if calendar.source == SourceKind::ICloud {
            return Ok(Some(ICloudProvider::event_id(&calendar.id, uid)));
        }
        let rows = self.core.store.events_by_uid(&calendar.id, uid)?;
        Ok(rows.into_iter().next().map(|event| event.id))
    }

    /// A name for the feed of a link calendar that is the same on every device that follows it.
    /// It is a hash, because the address itself can be a secret.
    pub fn feed_name(&self, id: &CalendarId) -> Result<String> {
        let address = self.core.link.address(id)?;
        let mut hash = Sha256::new_with_prefix(b"daze feed name v1\0");
        hash.update(address);
        Ok(hash.finalize()[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }

    /// Makes Google tell `server` about changes to a calendar, over a new channel: the server
    /// says that it has none it can use, so one that is left from before is worth nothing.
    pub async fn watch_google_calendar(
        &self,
        id: &CalendarId,
        server: Arc<dyn NoticeServer>,
    ) -> Result<Timestamp> {
        let (core, id) = (self.core.clone(), id.clone());
        self.run(async move {
            let calendar = core.calendar(&id)?;
            if let Err(error) = core.google.unwatch(&calendar).await {
                log::warn!("an old channel couldn't be ended: {}", super::kind(&error));
                core.google.forget_channel(&calendar)?;
            }
            core.google.watch(&calendar, &*server).await
        })
        .await
    }

    /// Ends the notices about a calendar. Google is told; the server isn't.
    pub async fn unwatch_google_calendar(&self, id: &CalendarId) -> Result<()> {
        let (core, id) = (self.core.clone(), id.clone());
        self.run(async move {
            let calendar = core.calendar(&id)?;
            core.google.unwatch(&calendar).await
        })
        .await
    }
}
