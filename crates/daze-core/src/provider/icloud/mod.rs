//! iCloud calendars, read live from the system's own store (EventKit).
//!
//! EventKit is the source of truth and expands repeating events itself. The device database
//! holds only what belongs to Daze:
//!
//! - **A row for each calendar**, with its visibility, place in the sidebar and default
//!   alerts. Its name and color are copies, brought up to date by [`ICloudProvider::sync`].
//! - **The alerts set in Daze on an event** ([`LiveAlerts`]), by the event's `uid`.
//! - **Snoozed alerts**, by event ID and occurrence key.
//!
//! [`identity`] says how events are named, and [`write`] how an edit becomes EventKit calls.
//!
//! # Which calendar is which
//!
//! EventKit has no calendar identifier that two devices share, and even the local one can
//! change after a full sync. So a calendar gets a random ID in Daze when it is first seen, and
//! its row remembers the local identifier. When that is gone, the row is matched to a new
//! calendar of the same name and color, or of the same name if only one has it. No alert ID
//! contains a calendar ID, so two devices that gave a calendar different IDs still agree on
//! alerts. A calendar that was given a new identifier and renamed at the same time can't be
//! recognized, and starts over with default settings.
//!
//! Where new events go doesn't follow the name and color. That choice is by the local identifier
//! ([`crate::store::DEFAULT_CALENDAR_HERE`]), and is void while no calendar has it.
//!
//! # Birthdays
//!
//! The device's contacts' birthdays calendar lives in the same EventKit store, but is
//! independent of iCloud and exists even without an iCloud account. It uses
//! [`SourceKind::Birthdays`] and is strictly read-only.
//!
//! # When something is missing
//!
//! Without access, or without an iCloud account, there are no iCloud calendars, and nothing of
//! Daze's is deleted: access may come back. A calendar or event that is missing while others
//! are there may be in the middle of a sync, so Daze's data about it is kept for
//! [`KEEP_MISSING`]. The presence of the birthdays calendar does not imply an iCloud account
//! is active.
//!
//! # Alarms
//!
//! Alarms in EventKit are neither read nor written. Daze's own rules decide which alerts an
//! event has. An alarm set in Apple's Calendar app stays there and that app keeps showing it;
//! treating it as the event's own alert would announce it twice, and since Calendar adds its
//! default alarm to most events, Daze's rules would hardly ever apply.
//!
//! # Speed
//!
//! Asking EventKit crosses into another process, so the occurrences of a span are kept until
//! the store reports a change. Spans are rounded out to whole weeks: the alert scheduler asks
//! from "now", which would otherwise never be the same span twice.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use super::{
    CalendarProvider, EventAccess, Everything, LiveEvents, Located, PlacedOccurrence, SaveRequest,
    WriteContext,
};
use crate::error::{Error, Result};
use crate::model::{
    Calendar, CalendarId, Capabilities, Event, EventAlerts, EventId, OccurrenceKey, SourceKind,
    Window,
};
use crate::moving::Arrival;
use crate::platform::{
    SystemAccess, SystemAttendee, SystemCalendar, SystemCalendarError, SystemCalendarStore,
    SystemEvent,
};
use crate::recur::EditScope;
use crate::store::{LiveAlerts, Store};

mod identity;
mod moves;
mod read;
mod whole;
mod write;

use identity::{EventName, Uid, id_prefix, uid_of};
use read::{Found, Reader, key_instant, out_of_range};

/// How long Daze's settings for a calendar or event that disappeared are kept.
pub const KEEP_MISSING: SignedDuration = SignedDuration::from_hours(7 * 24);

/// How often to look for events that are gone.
const SWEEP_EVERY: SignedDuration = SignedDuration::from_hours(1);

/// How many spans are kept. The window, the menu bar and the alert scheduler each ask for
/// their own.
const SPANS: usize = 6;

const WEEK: i64 = 7 * 86_400;

/// EventKit cuts a longer span off after four years.
const LONGEST_SPAN: i64 = 200 * WEEK;

/// Lookahead horizon (~12 years) when scanning for recurring occurrences with their own guests.
const GUEST_HORIZON: i64 = 3 * LONGEST_SPAN;

/// Beyond these years there is nothing to ask for, and no end to the asking.
const EARLIEST: i64 = -2_208_988_800; // 1900
const LATEST: i64 = 7_258_118_400; // 2200

/// Where a calendar's row notes since when the calendar has been missing.
const MISSING_SINCE: &str = "missing_since";

const DEFAULT_COLOR: &str = "#2F80ED";

#[derive(Default)]
struct State {
    system: Option<Arc<dyn SystemCalendarStore>>,
    /// The calendars there are now, by their ID in Daze. Empty without access.
    calendars: HashMap<CalendarId, SystemCalendar>,
    /// Goes up when what was read may be out of date, so that a read already under way isn't
    /// kept.
    generation: u64,
    /// Most recently used last.
    spans: Vec<Span>,
    alerts: Option<Arc<HashMap<String, LiveAlerts>>>,
    /// The device's zone when it was last asked for something.
    zone: Option<TimeZone>,
    last_sweep: Option<Timestamp>,
    /// Timestamp of the last calendar sync.
    synced_at: Option<Timestamp>,
    /// Calendars and `uid`s that several events have been seen to share.
    shared: HashSet<(CalendarId, String)>,
}

/// What was read for a span of time, in every calendar.
#[derive(Clone)]
struct Span {
    window: Window,
    /// All-day and floating events are placed by the device's zone.
    zone: TimeZone,
    found: Arc<Vec<Found>>,
}

pub struct ICloudProvider {
    store: Arc<Store>,
    state: Mutex<State>,
    /// Held while calendar rows are matched to calendars, so none is added twice.
    syncing: Mutex<()>,
}

/// Where an occurrence of a series was, to notice later that it moved.
pub(crate) type Places = HashMap<(EventId, OccurrenceKey), Timestamp>;

impl ICloudProvider {
    pub fn new(store: Arc<Store>) -> Self {
        Self {
            store,
            state: Mutex::default(),
            syncing: Mutex::default(),
        }
    }

    pub fn set_system(&self, system: Arc<dyn SystemCalendarStore>) {
        self.state().system = Some(system);
        self.forget();
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets everything read from the system's store.
    pub(crate) fn forget(&self) {
        let mut state = self.state();
        state.generation += 1;
        state.spans.clear();
    }

    /// Whether the calendar exists right now, as far as the system lets Daze see.
    pub fn is_available(&self, id: &CalendarId) -> bool {
        self.state().calendars.contains_key(id)
    }

    /// Returns the cached EventKit calendar metadata, if currently present.
    pub(crate) fn system_calendar(&self, id: &CalendarId) -> Option<SystemCalendar> {
        self.state().calendars.get(id).cloned()
    }

    fn system(&self) -> Result<Arc<dyn SystemCalendarStore>> {
        let system = self.state().system.clone();
        system.ok_or_else(|| SystemCalendarError::NoAccess.into())
    }

    /// What the system calls a calendar.
    fn system_id(&self, id: &CalendarId) -> Result<String> {
        let state = self.state();
        let calendar = state.calendars.get(id);
        calendar
            .map(|calendar| calendar.id.clone())
            .ok_or_else(|| Error::NotFound(format!("calendar {id}")))
    }

    /// The ID of the event with this `uid`, whether or not there is one.
    pub(crate) fn event_id(calendar: &CalendarId, uid: &str) -> EventId {
        let name = EventName {
            calendar: calendar.clone(),
            key: None,
            local_id: None,
            uid: uid.to_string(),
        };
        name.id()
    }

    /// Whether the `uid` only means something on this device, because iCloud hasn't given the
    /// event its own yet.
    pub fn is_only_here(uid: &str) -> bool {
        matches!(Uid::parse(uid), Uid::Local(_))
    }

    /// Returns whether full system calendar access is currently granted.
    pub(crate) fn has_access(&self) -> bool {
        let system = self.state().system.clone();
        system.is_some_and(|system| system.access() == SystemAccess::Full)
    }

    // ----- Calendars -----

    /// Brings the calendar rows in line with the system's calendars, and forgets Daze's data
    /// about what has been gone for long. Returns whether any calendar changed.
    pub fn sync(&self, now: Timestamp) -> Result<bool> {
        let _syncing = self.syncing.lock().unwrap_or_else(PoisonError::into_inner);
        let system = self.state().system.clone();
        let calendars = match system {
            Some(system) if system.access() == SystemAccess::Full => match system.calendars() {
                Ok(calendars) => calendars.unwrap_or_default(),
                // It was taken away in between.
                Err(SystemCalendarError::NoAccess) => Vec::new(),
                Err(error) => return Err(error.into()),
            },
            _ => Vec::new(),
        };
        if calendars.is_empty() {
            // No access, no account, or not yet loaded—do not treat calendars as permanently deleted.
            let before = std::mem::take(&mut self.state().calendars);
            return Ok(!before.is_empty());
        }

        let mut all = self.store.calendars()?;
        let mut next = all
            .last()
            .map_or(0, |last| last.sort_order.saturating_add(1));
        all.retain(|row| row.source.is_live());
        let has_icloud = calendars.iter().any(|calendar| !calendar.is_birthdays);
        let rows = match_rows(&calendars, all);
        let mut changed = false;
        let mut live = HashMap::new();
        for (calendar, row) in calendars.into_iter().zip(rows.matched) {
            let capabilities = capabilities(&calendar);
            let color = if crate::engine::check_color(&calendar.color).is_ok() {
                calendar.color.clone()
            } else {
                DEFAULT_COLOR.to_string()
            };
            let id = match row {
                Some(row) => {
                    let after = self.store.update_calendar(&row.id, |row| {
                        row.remote_id = Some(calendar.id.clone());
                        row.name = calendar.title.clone();
                        row.color = color;
                        row.capabilities = capabilities;
                    })?;
                    self.store.delete_calendar_setting(&row.id, MISSING_SINCE)?;
                    changed |= after != row;
                    row.id
                }
                None => {
                    let row = Calendar {
                        id: CalendarId::generate(),
                        source: source_of(&calendar),
                        account_id: None,
                        remote_id: Some(calendar.id.clone()),
                        name: calendar.title.clone(),
                        color,
                        visible: true,
                        sort_order: next,
                        default_alerts: None,
                        muted: false,
                        link: None,
                        google: None,
                        capabilities,
                    };
                    next = next.saturating_add(1);
                    self.store.upsert_calendar(&row)?;
                    changed = true;
                    row.id
                }
            };
            live.insert(id, calendar);
        }
        for row in rows.missing {
            if row.source == SourceKind::ICloud && !has_icloud {
                continue;
            }
            let since: Option<Timestamp> = self.store.calendar_setting(&row.id, MISSING_SINCE)?;
            match since {
                None => self
                    .store
                    .set_calendar_setting(&row.id, MISSING_SINCE, &now)?,
                Some(since) if since.duration_until(now) >= KEEP_MISSING => {
                    self.delete_row(&row.id)?;
                }
                Some(_) => {}
            }
        }
        {
            let mut state = self.state();
            changed |= state.calendars != live;
            state.calendars = live;
            state.synced_at = Some(now);
        }
        self.sweep(now)?;
        Ok(changed)
    }

    pub fn create_calendar(&self, name: &str, color: &str, now: Timestamp) -> Result<CalendarId> {
        let system = self.system()?;
        let created = system.create_calendar(name, color)?;
        self.forget();
        self.sync(now)?;
        let state = self.state();
        let mut calendars = state.calendars.iter();
        calendars
            .find(|(_, calendar)| calendar.id == created.id)
            .map(|(id, _)| id.clone())
            .ok_or_else(|| Error::NotFound("the new calendar".to_string()))
    }

    fn delete_row(&self, id: &CalendarId) -> Result<()> {
        self.store.delete_calendar(id)?;
        self.store
            .delete_one_off_alerts_under(&id_prefix(Some(id)), Timestamp::MAX)?;
        Ok(())
    }

    // ----- Daze's own alerts -----

    fn alerts(&self) -> Result<Arc<HashMap<String, LiveAlerts>>> {
        if let Some(alerts) = &self.state().alerts {
            return Ok(alerts.clone());
        }
        let alerts = Arc::new(self.store.live_alerts()?);
        self.state().alerts = Some(alerts.clone());
        Ok(alerts)
    }

    fn set_alerts(&self, uid: &str, alerts: &LiveAlerts) -> Result<()> {
        let result = self.store.set_live_alerts(uid, alerts);
        self.alerts_changed();
        result
    }

    /// Call when Daze's own alerts of events were changed in the database.
    pub(crate) fn alerts_changed(&self) {
        self.state().alerts = None;
        self.forget();
    }

    /// Periodically checks whether live events with custom alerts have been deleted.
    fn sweep(&self, now: Timestamp) -> Result<()> {
        let has_icloud = {
            let mut state = self.state();
            let is_due = |last: Timestamp| last.duration_until(now) >= SWEEP_EVERY;
            if state.calendars.is_empty() || !state.last_sweep.is_none_or(is_due) {
                return Ok(());
            }
            state.last_sweep = Some(now);
            state.calendars.values().any(|one| !one.is_birthdays)
        };
        // Custom alerts only apply to iCloud events, so skip sweeping when only birthdays exist.
        let alerts = self.alerts()?;
        for (uid, alerts) in alerts.iter().filter(|_| has_icloud) {
            let is_there = !self.find(uid)?.is_empty();
            let mut updated = alerts.clone();
            match alerts.missing_since {
                _ if is_there => updated.missing_since = None,
                None => updated.missing_since = Some(now),
                Some(since) if since.duration_until(now) >= KEEP_MISSING => {
                    updated = LiveAlerts::default();
                }
                Some(_) => {}
            }
            if updated.is_empty() {
                // Keep sync quiet: the event may still exist in another device's iCloud account.
                self.store.forget_live_alerts(uid)?;
                self.alerts_changed();
            } else if updated != *alerts {
                self.set_alerts(uid, &updated)?;
            }
        }
        // Expire old snoozed alerts for live events, which have no local event rows to cascade from.
        let cutoff = now.checked_sub(KEEP_MISSING).unwrap_or(Timestamp::MIN);
        self.store
            .delete_one_off_alerts_under(&id_prefix(None), cutoff)?;
        Ok(())
    }

    /// After a deletion, forgets the event's alerts unless a copy of it is left somewhere.
    fn forget_if_gone(&self, uid: &str) -> Result<()> {
        if self.alerts()?.contains_key(uid) && self.find(uid)?.is_empty() {
            self.set_alerts(uid, &LiveAlerts::default())?;
        }
        Ok(())
    }

    /// Deletes the snoozed alerts of one event, those of its changed occurrences included.
    fn delete_snoozes(&self, name: &EventName) -> Result<()> {
        // A row ID can have been made with or without the local identifier.
        let is_last = self.namesakes(name)?.is_empty();
        for id in self.store.one_off_alert_events()? {
            let is_its = EventName::parse(&id).is_some_and(|other| {
                other.calendar == name.calendar
                    && other.uid == name.uid
                    && (is_last || other.local_id == name.local_id)
            });
            if is_its {
                self.store.delete_one_off_alerts_of(&id)?;
            }
        }
        Ok(())
    }

    // ----- Reading -----

    /// Returns whether editing or deleting the event would cause iCloud to notify others.
    /// iCloud sends notifications automatically and provides no opt-out. An error means
    /// notifications cannot be ruled out.
    ///
    /// Scopes wider than a single occurrence affect the entire series (including earlier
    /// occurrences, since splitting rewrites the preceding part). Detached occurrences can carry
    /// attendees independent of the master series; because EventKit provides no direct list of
    /// overrides, this scans from one year before the series start (to catch moved-earlier
    /// occurrences) through [`GUEST_HORIZON`] past `now` or the occurrence.
    pub(crate) fn tells_others(
        &self,
        located: &Located,
        scope: EditScope,
        zone: &TimeZone,
        now: Timestamp,
    ) -> Result<bool> {
        let gone = || Error::NotFound(format!("event {}", located.event.id));
        if involves_others(&located.event) {
            return Ok(true);
        }
        let Some(series) = &located.series else {
            return Ok(false);
        };
        if scope == EditScope::ThisEvent {
            return Ok(false);
        }
        if involves_others(series) {
            return Ok(true);
        }
        let name = EventName::parse(&located.event.id).ok_or_else(gone)?;
        let system = self.system_id(&name.calendar)?;
        let is_told =
            |attendee: &SystemAttendee| !attendee.is_current_user && !attendee.is_resource;
        for event in self.find(&name.uid)? {
            if event.reference.calendar_id == system && event.attendees.iter().any(is_told) {
                return Ok(true);
            }
        }
        let found = self.find_occurrence(&name, Some(&located.occurrence.key), zone)?;
        let first = self.first(&found.ok_or_else(gone)?)?;
        let first = first.ok_or_else(gone)?.reference.occurrence_date;
        let start = first.min(located.occurrence.start).as_second();
        let end = now.max(located.occurrence.start).as_second();
        let whole = window(start - 53 * WEEK, end + GUEST_HORIZON)?;
        let found = self.fetch(whole, Some(&name.calendar), zone)?;
        Ok(found
            .iter()
            .any(|found| found.name.uid == name.uid && involves_others(&found.placed.event)))
    }

    /// The first occurrence of every event with this `uid` in the iCloud calendars.
    fn find(&self, uid: &str) -> Result<Vec<SystemEvent>> {
        let system = self.system()?;
        let mut events = match Uid::parse(uid) {
            Uid::Local(id) => system.find_by_local_id(id)?.into_iter().collect(),
            Uid::External(id) => system.find_by_external_id(id)?,
            Uid::Birthday(_) => return self.find_birthday(uid),
        };
        let state = self.state();
        let ids: HashSet<&str> = state.calendars.values().map(|c| c.id.as_str()).collect();
        events.retain(|event| ids.contains(event.reference.calendar_id.as_str()));
        Ok(events)
    }

    /// Finds the next occurrence of each birthday matching `uid`. EventKit cannot query birthdays
    /// by title, so this scans the birthdays calendar.
    fn find_birthday(&self, uid: &str) -> Result<Vec<SystemEvent>> {
        let (ids, now) = {
            let state = self.state();
            let calendars = state.calendars.values();
            let ids: Vec<String> = calendars
                .filter(|calendar| calendar.is_birthdays)
                .map(|calendar| calendar.id.clone())
                .collect();
            (ids, state.synced_at)
        };
        let Some(now) = now.filter(|_| !ids.is_empty()) else {
            return Ok(Vec::new());
        };
        let now = now.as_second();
        let system = self.system()?;
        // A February 29 birthday only occurs in leap years, so widen to 5 years if 1 year finds none.
        for years in [1, 5] {
            let window = window(now - WEEK, now + years * 53 * WEEK)?;
            let mut events = read_all(system.as_ref(), &ids, window)?;
            events.retain(|event| uid_of(event) == uid);
            if events.is_empty() {
                continue;
            }
            events.sort_by_key(|event| event.reference.start);
            let mut seen = HashSet::new();
            events.retain(|event| seen.insert(event.reference.local_id.clone()));
            return Ok(events);
        }
        Ok(Vec::new())
    }

    /// Every event a name could mean, whatever has been read so far: the first occurrence of
    /// each. More than one only if they share an identifier within the calendar.
    fn namesakes(&self, name: &EventName) -> Result<Vec<Found>> {
        let calendar = self.system_id(&name.calendar)?;
        let mut events = self.find(&name.uid)?;
        events.retain(|event| event.reference.calendar_id == calendar);
        // A changed occurrence isn't an event of its own if its series is there.
        if events.iter().any(|event| !event.is_detached) {
            events.retain(|event| !event.is_detached);
        }
        let mut seen = HashSet::new();
        events.retain(|event| seen.insert(event.reference.local_id.clone()));
        let is_shared = events.len() > 1;
        if is_shared {
            let mut state = self.state();
            let entry = (name.calendar.clone(), name.uid.clone());
            // From now on their row IDs tell them apart.
            if state.shared.insert(entry) {
                state.generation += 1;
                state.spans.clear();
            }
        }
        let (alerts, zone) = (self.alerts()?, self.zone());
        let reader = Reader {
            device_zone: &zone,
            alerts: &alerts,
        };
        events
            .iter()
            .map(|event| {
                let local_id = is_shared.then(|| event.reference.local_id.clone());
                reader.read(event, &name.calendar, local_id)
            })
            .collect()
    }

    /// The first occurrence of the series this is one of, or the event itself if it doesn't
    /// repeat.
    fn first(&self, of: &Found) -> Result<Option<Found>> {
        let mut events = self.namesakes(&of.name)?;
        let own = &of.reference.local_id;
        if let Some(at) = events.iter().position(|e| e.reference.local_id == *own) {
            return Ok(Some(events.swap_remove(at)));
        }
        if events.len() > 1 {
            return Err(ambiguous(&of.name));
        }
        Ok(events.pop())
    }

    /// Returns the first non-detached occurrence after `after`.
    fn next_regular(&self, after: &Found) -> Result<Option<Found>> {
        const DAY: i64 = 86_400;
        let from = after.reference.occurrence_date.as_second() - DAY;
        for reach in [62 * DAY, 400 * DAY, LONGEST_SPAN] {
            let window = window(from, from + reach)?;
            let found = self.fetch(window, Some(&after.name.calendar), &self.zone())?;
            let mut later: Vec<Found> = found
                .into_iter()
                .filter(|found| {
                    !found.is_detached
                        && found.name.uid == after.name.uid
                        && found.key() > after.key()
                })
                .collect();
            let own = &after.reference.local_id;
            if later.iter().any(|found| found.reference.local_id == *own) {
                later.retain(|found| found.reference.local_id == *own);
            }
            let series: HashSet<_> = later.iter().map(|f| &f.reference.local_id).collect();
            if series.len() > 1 {
                return Err(ambiguous(&after.name));
            }
            let next = later
                .into_iter()
                .min_by_key(|found| found.reference.occurrence_date);
            if next.is_some() {
                return Ok(next);
            }
        }
        Ok(None)
    }

    /// The zone the last question was asked in.
    fn zone(&self) -> TimeZone {
        let state = self.state();
        state.zone.clone().unwrap_or(TimeZone::UTC)
    }

    /// Everything in the window, from the last time it was read if nothing changed since.
    fn span(&self, window: Window, zone: &TimeZone) -> Result<Arc<Vec<Found>>> {
        let generation = {
            let mut state = self.state();
            state.zone = Some(zone.clone());
            let position = state.spans.iter().position(|span| {
                span.window.start <= window.start
                    && span.window.end >= window.end
                    && span.zone == *zone
            });
            if let Some(position) = position {
                let span = state.spans.remove(position);
                let found = span.found.clone();
                state.spans.push(span);
                return Ok(found);
            }
            state.generation
        };
        let rounded = weeks_around(window)?;
        let found = Arc::new(self.fetch(rounded, None, zone)?);
        let mut state = self.state();
        if state.generation == generation {
            if state.spans.len() >= SPANS {
                state.spans.remove(0);
            }
            state.spans.push(Span {
                window: rounded,
                zone: zone.clone(),
                found: found.clone(),
            });
        }
        Ok(found)
    }

    /// Asks the system's store.
    fn fetch(
        &self,
        window: Window,
        only: Option<&CalendarId>,
        zone: &TimeZone,
    ) -> Result<Vec<Found>> {
        self.fetch_counting(window, only, zone)
            .map(|(found, _)| found)
    }

    /// Like [`ICloudProvider::fetch`], also returning the number of skipped occurrences.
    fn fetch_counting(
        &self,
        window: Window,
        only: Option<&CalendarId>,
        zone: &TimeZone,
    ) -> Result<(Vec<Found>, u32)> {
        let (system, calendars) = {
            let state = self.state();
            let calendars: HashMap<String, CalendarId> = state
                .calendars
                .iter()
                .filter(|(id, _)| only.is_none_or(|only| only == *id))
                .map(|(id, calendar)| (calendar.id.clone(), id.clone()))
                .collect();
            (state.system.clone(), calendars)
        };
        let Some(system) = system.filter(|_| !calendars.is_empty()) else {
            return Ok((Vec::new(), 0));
        };
        let ids: Vec<String> = calendars.keys().cloned().collect();
        let events = read_all(system.as_ref(), &ids, window)?;

        self.adopt_external_ids(&events)?;
        let mut namesakes: HashMap<(&str, String), BTreeSet<&str>> = HashMap::new();
        for event in events.iter().filter(|event| !event.is_detached) {
            let at = &event.reference;
            namesakes
                .entry((&at.calendar_id, uid_of(event)))
                .or_default()
                .insert(&at.local_id);
        }
        let shared = self.state().shared.clone();
        let alerts = self.alerts()?;
        let reader = Reader {
            device_zone: zone,
            alerts: &alerts,
        };
        let mut found = Vec::with_capacity(events.len());
        let mut left_out = 0;
        for event in &events {
            let at = &event.reference;
            let Some(calendar) = calendars.get(&at.calendar_id) else {
                continue;
            };
            let uid = uid_of(event);
            let same = namesakes.get(&(at.calendar_id.as_str(), uid.clone()));
            let is_shared =
                same.is_some_and(|ids| ids.len() > 1) || shared.contains(&(calendar.clone(), uid));
            // A changed occurrence may have a local identifier that isn't its series'.
            let is_known = same.is_some_and(|ids| ids.contains(at.local_id.as_str()));
            let local_id =
                (is_shared && (is_known || !event.is_detached)).then(|| at.local_id.clone());
            match reader.read(event, calendar, local_id) {
                Ok(event) => found.push(event),
                Err(_) => {
                    left_out += 1;
                    log::warn!("skipped iCloud event with invalid times");
                }
            }
        }
        Ok((found, left_out))
    }

    /// Moves what Daze keeps under a local identifier to the real one, once an event has it.
    fn adopt_external_ids(&self, events: &[SystemEvent]) -> Result<()> {
        let alerts = self.alerts()?;
        if !alerts
            .keys()
            .any(|uid| matches!(Uid::parse(uid), Uid::Local(_)))
        {
            return Ok(());
        }
        for event in events {
            let local = Uid::Local(&event.reference.local_id).to_string();
            let uid = uid_of(event);
            if uid != local
                && let Some(own) = alerts.get(&local)
            {
                self.set_alerts(&uid, own)?;
                self.set_alerts(&local, &LiveAlerts::default())?;
            }
        }
        Ok(())
    }

    /// The one occurrence this names, `None` if there is no such event, and an error if the
    /// event has no such occurrence or if several could be meant. Never a guess: what it finds
    /// is what gets changed or deleted.
    fn find_occurrence(
        &self,
        name: &EventName,
        key: Option<&OccurrenceKey>,
        zone: &TimeZone,
    ) -> Result<Option<Found>> {
        self.state().zone = Some(zone.clone());
        let events = self.namesakes(name)?;
        // The local identifier decides, unless a full sync replaced it.
        let is_own = |found: &Found| Some(&found.reference.local_id) == name.local_id.as_ref();
        let pinned = events.iter().any(is_own);
        let candidates: Vec<&Found> = events
            .iter()
            .filter(|found| !pinned || is_own(found))
            .collect();
        let Some(key) = key else {
            return match candidates.as_slice() {
                [] => Ok(None),
                [one] if !one.repeats() => Ok(Some((*one).clone())),
                [one] => Err(Error::InvalidData(format!(
                    "event {} repeats, so its occurrence has to be named",
                    one.name.id()
                ))),
                _ => Err(ambiguous(name)),
            };
        };
        if candidates.iter().filter(|found| found.repeats()).count() > 1 {
            return Err(ambiguous(name));
        }
        let is_it = |found: &Found| {
            found.name.calendar == name.calendar
                && found.name.uid == name.uid
                && found.key() == key
                && (!pinned || is_own(found))
        };
        // Those with the key among what was read, each once.
        let matching = |all: &[Found]| -> Result<Option<Found>> {
            // One that doesn't repeat may share the identifier and lie outside of what was read.
            let singles = candidates.iter().copied().filter(|found| !found.repeats());
            let mut matches = all.iter().chain(singles).filter(|found| is_it(found));
            let Some(one) = matches.next() else {
                return Ok(None);
            };
            if matches.any(|other| other.reference != one.reference) {
                return Err(ambiguous(name));
            }
            Ok(Some(one.clone()))
        };
        if candidates.iter().all(|found| !found.repeats()) && !candidates.is_empty() {
            return matching(&[])?
                .map(Some)
                .ok_or_else(|| Error::NotFound(format!("event {} at {key}", name.id())));
        }
        // An occurrence can be far from where its key says, so look first in what was read.
        let known = self.state().spans.clone();
        for span in known.iter().filter(|span| span.zone == *zone) {
            if let Some(found) = matching(&span.found)? {
                return Ok(Some(found));
            }
        }
        if events.is_empty() {
            return Ok(None);
        }
        const DAY: i64 = 86_400;
        let at = key_instant(key, zone)?.as_second();
        for reach in [2 * DAY, 62 * DAY] {
            let nearby = self.fetch(window(at - reach, at + reach)?, Some(&name.calendar), zone)?;
            if let Some(found) = matching(&nearby)? {
                return Ok(Some(found));
            }
        }
        Err(Error::NotFound(format!("occurrence {key}")))
    }

    /// Where the occurrences of series in the window are now, if they were read already.
    pub(crate) fn places(&self, window: Window) -> Places {
        let state = self.state();
        let found = state.spans.iter().flat_map(|span| span.found.iter());
        found
            .filter(|found| found.repeats())
            .map(|found| &found.placed.occurrence)
            .filter(|at| window.overlaps(at.start, at.end))
            .filter_map(|at| Some(((at.series_id.clone()?, at.key.clone()), at.start)))
            .collect()
    }

    /// The occurrences that aren't where they were.
    pub(crate) fn moved_since(
        &self,
        before: &Places,
        window: Window,
        zone: &TimeZone,
    ) -> Result<Vec<Located>> {
        if before.is_empty() {
            return Ok(Vec::new());
        }
        let found = self.span(window, zone)?;
        let moved = found.iter().filter(|found| {
            let at = &found.placed.occurrence;
            at.series_id.as_ref().is_some_and(|series| {
                before
                    .get(&(series.clone(), at.key.clone()))
                    .is_some_and(|start| *start != at.start)
            })
        });
        Ok(moved.map(located).collect())
    }

    // ----- Writing -----

    /// What is being changed, as the store calls it.
    fn target(&self, located: &Located, zone: &TimeZone) -> Result<Found> {
        let missing = || Error::NotFound(format!("event {}", located.event.id));
        let name = EventName::parse(&located.event.id).ok_or_else(missing)?;
        self.find_occurrence(&name, Some(&located.occurrence.key), zone)?
            .ok_or_else(missing)
    }

    fn write(&self, request: &SaveRequest<'_>) -> Result<EventId> {
        let zone = request.context.device_zone;
        let system = self.system()?;
        let Some(target) = &request.target else {
            let plan = self.plan_new(request)?;
            let saved = system.save(&plan.edits)?;
            let event = saved.first().ok_or_else(nothing_saved)?;
            let uid = uid_of(event);
            if let EventAlerts::Custom(specs) = &request.event.alerts {
                let own = LiveAlerts {
                    all: Some(specs.clone()),
                    ..LiveAlerts::default()
                };
                self.set_alerts(&uid, &own)?;
            }
            let name = EventName {
                calendar: request.calendar.id.clone(),
                key: None,
                local_id: None,
                uid,
            };
            return Ok(name.id());
        };

        let found = self.target(target.located, zone)?;
        let plan = self.plan_change(request, target, &found)?;
        let calendar = request.move_to.unwrap_or(&request.calendar.id);
        let is_wide = target.located.series.is_some() && target.scope != EditScope::ThisEvent;
        let mut name = found.name.clone();
        if is_wide {
            name = name.series();
        }
        name.calendar = calendar.clone();
        let old_uid = name.uid.clone();
        if !plan.edits.is_empty() {
            let saved = system.save(&plan.edits)?;
            let event = saved.get(plan.main).ok_or_else(nothing_saved)?;
            name.uid = uid_of(event);
            if name.uid != old_uid {
                name.local_id = None;
            }
            if !is_wide && event.is_detached {
                name.key = Some(target.located.occurrence.key.clone());
            }
        }

        let own = self.alerts()?.get(&old_uid).cloned().unwrap_or_default();
        let is_split = name.uid != old_uid && target.scope == EditScope::ThisAndFollowing;
        let (kept, split) = write::follow_edit(&own, request, target, is_split)?;
        if name.uid == old_uid || is_split {
            if kept != own {
                self.set_alerts(&old_uid, &kept)?;
            }
            if !split.is_empty() {
                self.set_alerts(&name.uid, &split)?;
            }
        } else {
            // The store gave the whole event another identifier, as a move to another
            // calendar can.
            self.set_alerts(&old_uid, &LiveAlerts::default())?;
            self.set_alerts(&name.uid, &kept)?;
        }
        if !is_split {
            let (old, new) = (found.name.series().id(), name.series().id());
            if old != new {
                self.store.rename_one_off_alerts(&old, &new)?;
            }
        }
        Ok(name.id())
    }
}

fn located(found: &Found) -> Located {
    let placed = &found.placed;
    Located {
        occurrence: placed.occurrence.clone(),
        time: placed.event.time.clone(),
        event: placed.event.clone(),
        series: placed.series.clone(),
        overrides: Vec::new(),
    }
}

fn ambiguous(name: &EventName) -> Error {
    Error::NotFound(format!(
        "several events share the identifier of event {}",
        name.id()
    ))
}

fn nothing_saved() -> Error {
    Error::Other("the system calendar didn't return the saved event".to_string())
}

fn window(from: i64, to: i64) -> Result<Window> {
    let at = |second: i64| Timestamp::from_second(second).map_err(out_of_range);
    Ok(Window::new(at(from)?, at(to)?))
}

/// Reads all occurrences across a window of arbitrary length, chunking by `LONGEST_SPAN`.
fn read_all(
    system: &dyn SystemCalendarStore,
    calendars: &[String],
    window: Window,
) -> Result<Vec<SystemEvent>> {
    let mut events = Vec::new();
    let (mut from, end) = (window.start.as_second(), window.end.as_second());
    while from < end {
        let to = end.min(from + LONGEST_SPAN);
        let part = self::window(from, to)?;
        events.extend(system.occurrences(calendars, part.start, part.end)?);
        from = to;
    }
    // Deduplicate occurrences that span a chunk boundary.
    if window.end.as_second() - window.start.as_second() > LONGEST_SPAN {
        let mut seen = HashSet::new();
        events.retain(|event| {
            let at = &event.reference;
            seen.insert((at.local_id.clone(), at.occurrence_date))
        });
    }
    Ok(events)
}

fn weeks_around(window: Window) -> Result<Window> {
    let from = window.start.as_second().clamp(EARLIEST, LATEST);
    let to = window.end.as_second().clamp(EARLIEST, LATEST);
    self::window(
        from.div_euclid(WEEK) * WEEK,
        (to.div_euclid(WEEK) + 1) * WEEK,
    )
}

fn source_of(calendar: &SystemCalendar) -> SourceKind {
    if calendar.is_birthdays {
        SourceKind::Birthdays
    } else {
        SourceKind::ICloud
    }
}

fn capabilities(calendar: &SystemCalendar) -> Capabilities {
    if calendar.is_birthdays {
        return Capabilities::for_source(SourceKind::Birthdays);
    }
    let all = Capabilities::for_source(SourceKind::ICloud);
    Capabilities {
        edit_events: calendar.allows_changes,
        edit_calendar: !calendar.is_immutable,
        // Removing one that someone else publishes or shares isn't deleting it, and the store
        // doesn't say what it would be.
        delete_calendar: !calendar.is_immutable
            && calendar.allows_changes
            && !calendar.is_subscribed,
        availability: calendar.supports_availability,
        ..all
    }
}

/// Returns whether the event has other attendees or is organized by someone else. Organizers
/// are not always listed in `attendees`, yet still receive update notifications.
fn involves_others(event: &Event) -> bool {
    let is_own = || {
        let mut attendees = event.attendees.iter();
        attendees.any(|attendee| attendee.is_self && attendee.is_organizer)
    };
    event.has_guests() || (event.organizer.is_some() && !is_own())
}

struct Matches {
    /// The row of each calendar, in the order of the calendars.
    matched: Vec<Option<Calendar>>,
    missing: Vec<Calendar>,
}

/// See "Which calendar is which" in the module documentation.
fn match_rows(calendars: &[SystemCalendar], mut rows: Vec<Calendar>) -> Matches {
    let mut matched: Vec<Option<Calendar>> = calendars
        .iter()
        .map(|calendar| {
            // At most one birthdays calendar exists per device regardless of its localized title.
            let same = |row: &Calendar| {
                row.source == source_of(calendar)
                    && (calendar.is_birthdays || row.remote_id.as_deref() == Some(&calendar.id))
            };
            let position = rows.iter().position(same)?;
            Some(rows.remove(position))
        })
        .collect();
    for with_color in [true, false] {
        let same_calendar = |a: &SystemCalendar, b: &SystemCalendar| {
            !b.is_birthdays && a.title == b.title && (!with_color || a.color == b.color)
        };
        let same_row = |calendar: &SystemCalendar, row: &Calendar| {
            row.source == source_of(calendar)
                && calendar.title == row.name
                && (!with_color || calendar.color == row.color)
        };
        for (at, calendar) in calendars.iter().enumerate() {
            let is_only = calendars
                .iter()
                .zip(&matched)
                .filter(|(other, row)| row.is_none() && same_calendar(other, calendar))
                .count()
                == 1;
            let mut candidates = (0..rows.len()).filter(|n| same_row(calendar, &rows[*n]));
            if matched[at].is_none()
                && is_only
                && let (Some(position), None) = (candidates.next(), candidates.next())
            {
                matched[at] = Some(rows.remove(position));
            }
        }
    }
    Matches {
        matched,
        missing: rows,
    }
}

impl CalendarProvider for ICloudProvider {
    fn source(&self) -> SourceKind {
        SourceKind::ICloud
    }

    fn serves(&self, source: SourceKind) -> bool {
        source.is_live()
    }

    fn capabilities(&self, calendar: &Calendar) -> Capabilities {
        match self.state().calendars.get(&calendar.id) {
            Some(system) => capabilities(system),
            None => calendar.capabilities,
        }
    }

    fn is_available(&self, calendar: &Calendar) -> bool {
        ICloudProvider::is_available(self, &calendar.id)
    }

    fn events(&self) -> EventAccess<'_> {
        EventAccess::Live(self)
    }

    fn save(&self, request: &SaveRequest<'_>) -> Result<EventId> {
        let result = self.write(request);
        // Also after a failure, which can mean that what was read is out of date.
        self.forget();
        result
    }

    fn delete(
        &self,
        _calendar: &Calendar,
        target: &Located,
        scope: EditScope,
        context: &WriteContext<'_>,
    ) -> Result<()> {
        let result = (|| {
            let found = self.target(target, context.device_zone)?;
            let removals = self.plan_delete(target, &found, scope)?;
            self.system()?.remove(&removals)?;
            self.forget();
            let uid = &found.name.uid;
            if target.series.is_none() || scope == EditScope::AllEvents {
                self.delete_snoozes(&found.name)?;
            } else if let Some(own) = self.alerts()?.get(uid) {
                let kept = write::follow_delete(own, &target.occurrence.key, scope);
                self.set_alerts(uid, &kept)?;
            }
            self.forget_if_gone(uid)
        })();
        self.forget();
        result
    }

    fn complete(&self, located: &Located, context: &WriteContext<'_>) -> Result<Located> {
        self.complete_series(located, context)
    }

    fn everything(
        &self,
        calendar: &Calendar,
        fully: bool,
        context: &WriteContext<'_>,
    ) -> Result<Everything> {
        // Verify the calendar exists; otherwise an unknown calendar would appear empty.
        self.system_id(&calendar.id)?;
        self.all_events(calendar, fully, context)
    }

    fn adopt(
        &self,
        calendar: &Calendar,
        arrival: &Arrival,
        context: &WriteContext<'_>,
    ) -> Result<EventId> {
        let result = self.take_in(calendar, arrival, context);
        self.forget();
        result
    }

    fn update_calendar(
        &self,
        calendar: &Calendar,
        name: Option<&str>,
        color: Option<&str>,
    ) -> Result<()> {
        let id = self.system_id(&calendar.id)?;
        self.system()?.update_calendar(&id, name, color)?;
        if let Some(system) = self.state().calendars.get_mut(&calendar.id) {
            system.title = name.map_or(system.title.clone(), str::to_string);
            system.color = color.map_or(system.color.clone(), str::to_string);
        }
        Ok(())
    }

    fn remove_calendar(&self, calendar: &Calendar) -> Result<()> {
        let id = self.system_id(&calendar.id)?;
        self.system()?.remove_calendar(&id)?;
        self.state().calendars.remove(&calendar.id);
        self.forget();
        self.delete_row(&calendar.id)
    }
}

impl LiveEvents for ICloudProvider {
    fn occurrences(
        &self,
        calendars: &[CalendarId],
        window: Window,
        device_zone: &TimeZone,
    ) -> Result<Vec<Arc<PlacedOccurrence>>> {
        let found = self.span(window, device_zone)?;
        let wanted: HashSet<&CalendarId> = calendars.iter().collect();
        Ok(found
            .iter()
            .map(|found| &found.placed)
            .filter(|placed| {
                let at = &placed.occurrence;
                window.overlaps(at.start, at.end) && wanted.contains(&placed.event.calendar_id)
            })
            .cloned()
            .collect())
    }

    fn locate(
        &self,
        event_id: &EventId,
        key: Option<&OccurrenceKey>,
        device_zone: &TimeZone,
    ) -> Result<Option<Located>> {
        let Some(name) = EventName::parse(event_id) else {
            return Ok(None);
        };
        if !ICloudProvider::is_available(self, &name.calendar) {
            return Ok(None);
        }
        let key = key.or(name.key.as_ref());
        let Some(found) = self.find_occurrence(&name, key, device_zone)? else {
            return Ok(None);
        };
        let mut located = located(&found);
        // What an occurrence says about its series doesn't include when it started, which
        // the last day of a rule is checked against.
        if located.series.is_some()
            && let Some(first) = self.first(&found)?
            && let Some(mut series) = first.placed.series.clone()
        {
            series.time = first.scheduled_time(device_zone)?;
            if let Some(of_occurrence) = &located.series {
                series.alerts = of_occurrence.alerts.clone();
            }
            located.series = Some(series);
        }
        Ok(Some(located))
    }
}
