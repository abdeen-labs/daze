//! Core calendar engine facade. `daze-ffi` exposes this directly to Swift.
//!
//! All methods are thread-safe. Synchronous methods perform local database reads or writes;
//! async methods run on the engine's internal tokio runtime so they can be awaited from any
//! executor and complete even if the caller cancels.
//!
//! Error logs include only IDs and error categories—never event content, feed URLs, or secrets.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use tokio::runtime::Runtime;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::error::{Error, Result};
use crate::google::GoogleProvider;
use crate::google::http::Endpoints;
use crate::model::{
    AlertDefaults, Calendar, CalendarId, Capabilities, Event, EventId, OccurrenceKey, SourceKind,
};
use crate::platform::SecretStore;
use crate::provider::{
    CalendarProvider, EventAccess, FeedFetcher, HttpFetcher, ICloudProvider, LinkProvider,
    LinkSubscription, LocalProvider, Located, Refreshed, stored,
};
use crate::reminders::Reminders;
use crate::store::{DEFAULT_CALENDAR, DEFAULT_CALENDAR_HERE, DEFAULT_EVENT_MINUTES, Store};

mod alerts;
mod assistants;
mod events;
mod google;
mod guests;
mod icloud;
mod known;
mod mirroring;
mod moving;
mod notify;
mod reminders;
mod search;
pub mod shared;
mod validate;
mod view;

pub use alerts::{DueAlert, DueAlerts};
pub use assistants::ChosenOccurrences;
pub(crate) use events::shown_repeat;
pub use google::{
    AccountItem, ConflictItem, ConflictItemField, ConflictText, EventMore, ProblemItem, SyncStatus,
};
pub use guests::{Audience, Notice};
pub use mirroring::{MirroringDraft, MirroringRuleItem, MirroringStatus, MirroringWait};
pub use moving::MergeItem;
use notify::Notifier;
pub use reminders::ReminderSettings;
pub(crate) use search::Query;
pub(crate) use validate::check_color;
use validate::{check_defaults, check_name, find_zone};
pub(crate) use view::web_url;
pub use view::{
    AlertItem, AlertSettings, AppSettings, CalendarPatch, ChangeSet, EventDetail, EventDraft,
    EventExtras, Guest, OccurrenceItem, Repeat, SeriesStart,
};

/// Maximum duration for a newly created default event (24 hours).
const MAX_EVENT_MINUTES: u32 = 24 * 60;
/// Persisted once the initial local calendar is created so deleting it doesn't recreate it.
const IS_SET_UP: &str = "is_set_up";

const FIRST_CALENDAR_NAME: &str = "Personal";
const FIRST_CALENDAR_COLOR: &str = "#2F80ED";

/// Maximum concurrent feed refreshes.
const CONCURRENT_REFRESHES: usize = 4;

/// Observer for engine state changes. Invoked on a background thread with no internal locks held.
pub trait ChangeListener: Send + Sync {
    fn engine_changed(&self, changes: ChangeSet);
}

/// Time source abstraction; tests inject a controllable clock.
pub type Clock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

/// Dependencies for [`Engine::with_parts`]. [`Engine::open`] constructs the production defaults.
pub struct EngineParts {
    pub store: Store,
    /// Device time zone as an IANA identifier.
    pub device_zone: String,
    pub secrets: Arc<dyn SecretStore>,
    pub fetcher: Arc<dyn FeedFetcher>,
    /// Google API endpoints (overridden in tests).
    pub google: Endpoints,
    pub clock: Clock,
}

/// Calendar engine entry point.
pub struct Engine {
    core: Arc<Core>,
    /// Taken and shut down in `Drop`.
    runtime: Option<Runtime>,
}

/// Shared engine state used by both synchronous APIs and background tasks.
struct Core {
    store: Arc<Store>,
    secrets: Arc<dyn SecretStore>,
    local: LocalProvider,
    link: LinkProvider,
    google: GoogleProvider,
    icloud: ICloudProvider,
    reminders: Reminders,
    device: RwLock<DeviceZone>,
    clock: Clock,
    notifier: Notifier,
    noted: Mutex<known::Noted>,
    mirroring: mirroring::Mirroring,
    /// Serializes read-modify-write event edits so concurrent edits to the same series cannot
    /// overwrite each other.
    editing: Arc<Mutex<()>>,
    /// Serializes background move completion and calendar merges so only one task runs them at a time.
    carrying_on: tokio::sync::Mutex<()>,
    refreshing: Mutex<HashMap<CalendarId, Arc<tokio::sync::Mutex<()>>>>,
    id_key: Mutex<Option<Vec<u8>>>,
    last_prune: Mutex<Option<Timestamp>>,
    /// Event IDs already logged as unreadable, to avoid log spam on repeated queries.
    reported: Mutex<HashSet<EventId>>,
}

#[derive(Clone)]
struct DeviceZone {
    zone: TimeZone,
    name: String,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing guarded here can be left half-changed by a panic.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Returns true if the calendar was deleted locally and is pending remote removal.
fn is_removed(calendar: &Calendar) -> bool {
    calendar
        .google
        .as_ref()
        .is_some_and(|google| google.removing)
}

/// Returns a safe error category label for logging (avoids logging raw error details).
fn kind(error: &Error) -> &'static str {
    match error {
        Error::UnknownTimeZone(_) => "unknown time zone",
        Error::InvalidTime(_) => "invalid time",
        Error::InvalidRecurrence(_) => "invalid repeat rule",
        Error::InvalidData(_) => "invalid data",
        Error::InvalidDraft { .. } => "invalid event",
        Error::NotFound(_) => "not found",
        Error::ReadOnly(_) => "read-only",
        Error::Database(_) => "database error",
        Error::Network(_) => "network error",
        Error::Other(_) => "other error",
    }
}

impl Engine {
    /// Opens (creating if needed) the database at `path`. On the first run this creates one
    /// local calendar, so there is somewhere to put events.
    pub fn open(
        path: impl AsRef<Path>,
        device_zone: &str,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Self> {
        Self::with_parts(EngineParts {
            store: Store::open(path)?,
            device_zone: device_zone.to_string(),
            secrets,
            fetcher: Arc::new(HttpFetcher::new()),
            google: Endpoints::default(),
            clock: Arc::new(Timestamp::now),
        })
    }

    pub fn with_parts(parts: EngineParts) -> Result<Self> {
        let (zone, name) = find_zone(&parts.device_zone)?;
        let store = Arc::new(parts.store);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("daze-engine")
            .enable_all()
            .build()
            .map_err(|e| Error::Other(format!("couldn't start the network runtime: {e}")))?;
        let editing = Arc::new(Mutex::new(()));
        let core = Core {
            google: GoogleProvider::new(
                store.clone(),
                parts.secrets.clone(),
                parts.clock.clone(),
                parts.google,
                editing.clone(),
            ),
            local: LocalProvider::new(store.clone()),
            link: LinkProvider::new(store.clone(), parts.secrets.clone(), parts.fetcher),
            icloud: ICloudProvider::new(store.clone()),
            reminders: Reminders::default(),
            store,
            secrets: parts.secrets,
            device: RwLock::new(DeviceZone { zone, name }),
            clock: parts.clock,
            notifier: Notifier::start()?,
            noted: Mutex::default(),
            mirroring: mirroring::Mirroring::default(),
            editing,
            carrying_on: tokio::sync::Mutex::default(),
            refreshing: Mutex::default(),
            id_key: Mutex::default(),
            last_prune: Mutex::default(),
            reported: Mutex::default(),
        };
        core.set_up()?;
        core.try_note_alerts();
        if let Err(error) = core.id_key() {
            // The Keychain can be locked at launch. The key is asked for again when needed.
            log::warn!("no alert ID key yet: {}", kind(&error));
        }
        Ok(Self {
            core: Arc::new(core),
            runtime: Some(runtime),
        })
    }

    /// Replaces the listener. Only one is kept.
    pub fn set_listener(&self, listener: Arc<dyn ChangeListener>) {
        self.core.notifier.set_listener(Some(listener));
    }

    /// A call that is already under way can still finish after this returns.
    pub fn clear_listener(&self) {
        self.core.notifier.set_listener(None);
    }

    /// Call when the system's zone changes. All-day and floating events move with it.
    pub fn set_device_zone(&self, name: &str) -> Result<()> {
        let (zone, name) = find_zone(name)?;
        {
            let mut device = self
                .core
                .device
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            if device.name == name {
                return Ok(());
            }
            *device = DeviceZone { zone, name };
        }
        self.core.announce(ChangeSet::EVENTS | ChangeSet::REMINDERS);
        Ok(())
    }

    // ----- Settings -----

    pub fn app_settings(&self) -> Result<AppSettings> {
        let (calendar, is_chosen) = self.core.default_calendar()?.unzip();
        Ok(AppSettings {
            default_calendar: calendar.map(|calendar| calendar.id),
            default_calendar_is_chosen: is_chosen.unwrap_or(false),
            default_event_minutes: self.core.default_event_minutes()?,
        })
    }

    /// Sets the default calendar for new events. Pass `None` to fall back to the first
    /// writable calendar owned by the user.
    ///
    /// Choosing an iCloud calendar is stored per-device only (`DEFAULT_CALENDAR_HERE`), because
    /// EventKit calendars have no cross-device stable ID and matching by title/color could
    /// target a shared calendar. Choosing any other calendar syncs across devices and clears
    /// the device-local override.
    pub fn set_default_calendar(&self, id: Option<&CalendarId>) -> Result<()> {
        let before = self.app_settings()?;
        let store = &self.core.store;
        match id {
            Some(id) => {
                let calendar = self.core.calendar(id)?;
                self.core.check_editable(&calendar)?;
                self.core.choose_default(&calendar)?;
            }
            None => {
                store.delete_setting(DEFAULT_CALENDAR)?;
                store.delete_setting(DEFAULT_CALENDAR_HERE)?;
            }
        }
        self.notify_since(&before, ChangeSet::default())
    }

    pub fn set_default_event_minutes(&self, minutes: u32) -> Result<()> {
        if !Self::is_event_length(minutes) {
            return Err(Error::InvalidData(
                "default event duration must be between 1 minute and 24 hours".to_string(),
            ));
        }
        let before = self.app_settings()?;
        self.core
            .store
            .set_setting(DEFAULT_EVENT_MINUTES, &minutes)?;
        self.notify_since(&before, ChangeSet::default())
    }

    /// Whether [`Engine::set_default_event_minutes`] accepts this.
    pub fn is_event_length(minutes: u32) -> bool {
        (1..=MAX_EVENT_MINUTES).contains(&minutes)
    }

    /// Reports `changes`, and the settings too if they are no longer what they were.
    fn notify_since(&self, before: &AppSettings, mut changes: ChangeSet) -> Result<()> {
        // The change is made whether or not this can be read, so report it either way.
        let after = self.app_settings();
        changes.settings = after.as_ref().is_ok_and(|after| after != before);
        self.core.announce(changes);
        after.map(|_| ())
    }

    // ----- Calendars -----

    /// Every calendar, in sidebar order.
    pub fn calendars(&self) -> Result<Vec<Calendar>> {
        self.core.calendars()
    }

    pub fn create_local_calendar(&self, name: &str, color: &str) -> Result<Calendar> {
        let before = self.app_settings()?;
        let calendar = self.core.create_local(name, color)?;
        self.notify_since(&before, ChangeSet::CALENDARS)?;
        Ok(calendar)
    }

    pub fn update_calendar(&self, id: &CalendarId, patch: &CalendarPatch) -> Result<Calendar> {
        let core = &self.core;
        let before = core.calendar(id)?;
        if (patch.name.is_some() || patch.color.is_some()) && !before.capabilities.edit_calendar {
            return Err(Error::ReadOnly(format!(
                "calendar {id} can't be renamed or recolored"
            )));
        }
        let name = patch.name.as_deref().map(check_name).transpose()?;
        if let Some(color) = &patch.color {
            check_color(color)?;
        }
        if name.is_some() || patch.color.is_some() {
            core.provider(before.source)?.update_calendar(
                &before,
                name.as_deref(),
                patch.color.as_deref(),
            )?;
        }
        let change = |calendar: &mut Calendar| {
            if let Some(name) = name {
                calendar.name = name;
            }
            if let Some(color) = &patch.color {
                calendar.color = color.clone();
            }
            if let Some(visible) = patch.visible {
                calendar.visible = visible;
            }
            if let Some(muted) = patch.muted {
                calendar.muted = muted;
            }
        };
        let after = core.change_calendar(&before, change)?;
        self.send_soon();
        let (renamed, recolored) = (after.name != before.name, after.color != before.color);
        let toggled = after.visible != before.visible;
        let muted = after.muted != before.muted;
        core.announce(ChangeSet {
            calendars: renamed || recolored || toggled || muted,
            events: recolored || toggled,
            // An alert shows its calendar's name and color.
            alerts: renamed || recolored || muted,
            settings: false,
            reminders: false,
        });
        Ok(core.with_capabilities(after))
    }

    /// Sets or clears a calendar's own default alerts. Any calendar can have them, because
    /// they belong to Daze and not to the calendar's source.
    pub fn set_calendar_default_alerts(
        &self,
        id: &CalendarId,
        defaults: Option<AlertDefaults>,
    ) -> Result<()> {
        if let Some(defaults) = &defaults {
            check_defaults(defaults)?;
        }
        let before = self.core.calendar(id)?;
        if before.default_alerts != defaults {
            self.core
                .change_calendar(&before, |calendar| calendar.default_alerts = defaults)?;
            self.send_soon();
            self.core.announce(ChangeSet::CALENDARS | ChangeSet::ALERTS);
        }
        Ok(())
    }

    /// Deletes a calendar with its events, or stops following a feed.
    pub fn delete_calendar(&self, id: &CalendarId) -> Result<()> {
        let calendar = self.core.calendar(id)?;
        if !calendar.capabilities.delete_calendar {
            return Err(Error::ReadOnly(format!("calendar {id} can't be deleted")));
        }
        let before = self.app_settings()?;
        {
            let _editing = lock(&self.core.editing);
            self.core
                .provider(calendar.source)?
                .remove_calendar(&calendar)?;
        }
        self.send_soon();
        lock(&self.core.refreshing).remove(id);
        self.notify_since(&before, ChangeSet::ALL)
    }

    /// Sets the sidebar order. Calendars left out follow the listed ones.
    pub fn reorder_calendars(&self, order: &[CalendarId]) -> Result<()> {
        let ids = |calendars: Vec<Calendar>| calendars.into_iter().map(|calendar| calendar.id);
        let settings = self.app_settings()?;
        let before: Vec<CalendarId> = ids(self.core.store.calendars()?).collect();
        self.core.store.reorder_calendars(order)?;
        if !ids(self.core.store.calendars()?).eq(before) {
            self.notify_since(&settings, ChangeSet::CALENDARS)?;
        }
        Ok(())
    }

    /// Follows an ICS feed. It is fetched before this returns, and if that fails nothing is
    /// kept.
    pub async fn subscribe(&self, request: LinkSubscription) -> Result<Calendar> {
        let core = self.core.clone();
        self.run(async move {
            let sort_order = core.next_sort_order()?;
            let calendar = core
                .link
                .subscribe(&request, sort_order, (core.clock)())
                .await?;
            core.announce(ChangeSet::ALL);
            Ok(core.with_capabilities(calendar))
        })
        .await
    }

    /// Refreshes one calendar from its source now. If a refresh of it is already under way,
    /// this waits for that one first. A calendar with no source of its own is always fresh.
    pub async fn refresh_calendar(&self, id: &CalendarId) -> Result<()> {
        let (core, id) = (self.core.clone(), id.clone());
        self.run(async move { core.refresh(&id, false).await.map(|_| ()) })
            .await
    }

    /// Refreshes all due calendars with bounded concurrency and returns the number refreshed.
    /// A failing calendar retains its events, records the error, and does not block others.
    /// A calendar already being refreshed is not counted, and this call waits for it to finish.
    pub async fn refresh_due_calendars(&self) -> Result<u32> {
        let core = self.core.clone();
        self.run(async move {
            // First, because this is where new calendars come from.
            core.sync_due_accounts().await?;
            let slots = Arc::new(Semaphore::new(CONCURRENT_REFRESHES));
            let mut refreshes = JoinSet::new();
            for calendar in core.calendars()? {
                let (core, slots) = (core.clone(), slots.clone());
                refreshes.spawn(async move {
                    // The semaphore is never closed, so this can't fail.
                    let _slot = slots.acquire_owned().await;
                    let result = core.refresh(&calendar.id, true).await;
                    if let Err(error) = &result {
                        log::warn!(
                            "calendar {} couldn't be refreshed: {}",
                            calendar.id,
                            kind(error)
                        );
                    }
                    result.unwrap_or(false)
                });
            }
            let mut refreshed = 0;
            while let Some(result) = refreshes.join_next().await {
                refreshed += u32::from(result.unwrap_or(false));
            }
            core.carry_on().await;
            // Await completion because iOS may suspend the app shortly after background refresh.
            if let Err(error) = core.mirror().await {
                log::warn!("mirroring failed: {}", kind(&error));
            }
            Ok(refreshed)
        })
        .await
    }

    /// Runs `work` on the engine's runtime, wherever the caller is.
    async fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T>> + Send + 'static,
    ) -> Result<T> {
        let Some(runtime) = &self.runtime else {
            return Err(Error::Other("the engine is closed".to_string()));
        };
        runtime
            .spawn(work)
            .await
            .unwrap_or_else(|e| Err(Error::Other(format!("background work failed: {e}"))))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Dropping a runtime waits for its threads, which isn't allowed on one of them, and
        // the last reference to the engine can be let go anywhere.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl Core {
    fn set_up(&self) -> Result<()> {
        if self.store.setting::<bool>(IS_SET_UP)?.unwrap_or(false) {
            return Ok(());
        }
        if self.store.calendars()?.is_empty() {
            self.create_local(FIRST_CALENDAR_NAME, FIRST_CALENDAR_COLOR)?;
        }
        self.store.set_setting(IS_SET_UP, &true)
    }

    fn create_local(&self, name: &str, color: &str) -> Result<Calendar> {
        check_color(color)?;
        let calendar = Calendar {
            id: CalendarId::generate(),
            source: SourceKind::Local,
            account_id: None,
            remote_id: None,
            name: check_name(name)?,
            color: color.to_string(),
            visible: true,
            sort_order: self.next_sort_order()?,
            default_alerts: None,
            muted: false,
            link: None,
            google: None,
            capabilities: Capabilities::for_source(SourceKind::Local),
        };
        self.store.upsert_calendar(&calendar)?;
        Ok(calendar)
    }

    fn next_sort_order(&self) -> Result<i64> {
        let last = self.store.calendars()?.pop();
        Ok(last.map_or(0, |calendar| calendar.sort_order.saturating_add(1)))
    }

    fn device(&self) -> DeviceZone {
        self.device
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn provider(&self, source: SourceKind) -> Result<&dyn CalendarProvider> {
        match source {
            SourceKind::Local => Ok(&self.local),
            SourceKind::Link => Ok(&self.link),
            SourceKind::Google => Ok(&self.google),
            SourceKind::ICloud | SourceKind::Birthdays => Ok(&self.icloud),
        }
    }

    fn providers(&self) -> [&dyn CalendarProvider; 4] {
        [&self.local, &self.link, &self.google, &self.icloud]
    }

    /// Asks the provider, because the capabilities stored with a calendar are those of the
    /// version of Daze that created it.
    fn with_capabilities(&self, mut calendar: Calendar) -> Calendar {
        if let Ok(provider) = self.provider(calendar.source) {
            calendar.capabilities = provider.capabilities(&calendar);
        }
        calendar
    }

    fn is_available(&self, calendar: &Calendar) -> bool {
        self.provider(calendar.source)
            .is_ok_and(|provider| provider.is_available(calendar))
    }

    fn calendars(&self) -> Result<Vec<Calendar>> {
        let calendars = self.store.calendars()?;
        Ok(calendars
            .into_iter()
            .filter(|calendar| !is_removed(calendar) && self.is_available(calendar))
            .map(|calendar| self.with_capabilities(calendar))
            .collect())
    }

    fn calendar(&self, id: &CalendarId) -> Result<Calendar> {
        if id.as_str().is_empty() {
            return Err(Error::InvalidData("choose a calendar".to_string()));
        }
        self.store
            .calendar(id)?
            .filter(|calendar| !is_removed(calendar) && self.is_available(calendar))
            .map(|calendar| self.with_capabilities(calendar))
            .ok_or_else(|| Error::NotFound(format!("calendar {id}")))
    }

    fn check_editable(&self, calendar: &Calendar) -> Result<()> {
        if calendar.capabilities.edit_events {
            return Ok(());
        }
        Err(Error::ReadOnly(format!(
            "calendar {} doesn't accept changes to its events",
            calendar.id
        )))
    }

    /// Where new events go, and whether the user chose it: their choice for this device, else the
    /// one for all devices, else the first calendar that is surely their own.
    fn default_calendar(&self) -> Result<Option<(Calendar, bool)>> {
        let here: Option<String> = self.store.setting(DEFAULT_CALENDAR_HERE)?;
        let everywhere: Option<CalendarId> = self.store.setting(DEFAULT_CALENDAR)?;
        let mut usable = self.calendars()?;
        usable.retain(|calendar| calendar.capabilities.edit_events);
        let is_icloud = |calendar: &Calendar| calendar.source == SourceKind::ICloud;
        let is_chosen_here = |calendar: &Calendar| {
            is_icloud(calendar) && here.is_some() && calendar.remote_id == here
        };
        let is_chosen_everywhere =
            |calendar: &Calendar| !is_icloud(calendar) && Some(&calendar.id) == everywhere.as_ref();
        let chosen = usable
            .iter()
            .position(is_chosen_here)
            .or_else(|| usable.iter().position(is_chosen_everywhere));
        if let Some(position) = chosen {
            return Ok(Some((usable.swap_remove(position), true)));
        }
        let first = usable.into_iter().find(is_surely_own);
        Ok(first.map(|calendar| (calendar, false)))
    }

    /// See [`Engine::set_default_calendar`].
    fn choose_default(&self, calendar: &Calendar) -> Result<()> {
        if calendar.source == SourceKind::ICloud {
            let here = calendar.remote_id.as_ref().ok_or_else(|| {
                Error::InvalidData("calendar has no remote identifier".to_string())
            })?;
            return self.store.set_setting(DEFAULT_CALENDAR_HERE, here);
        }
        self.store.set_setting(DEFAULT_CALENDAR, &calendar.id)?;
        self.store.delete_setting(DEFAULT_CALENDAR_HERE)?;
        Ok(())
    }

    fn default_event_minutes(&self) -> Result<u32> {
        Ok(self.store.setting(DEFAULT_EVENT_MINUTES)?.unwrap_or(60))
    }

    /// Finds an occurrence across all sources. The original copy of an event currently moving
    /// to another calendar is treated as absent.
    fn locate(&self, event_id: &EventId, key: Option<&OccurrenceKey>) -> Result<Located> {
        let located = self.locate_any(event_id, key)?;
        if self.is_departing(&located)? {
            return Err(Error::NotFound(format!("event {event_id}")));
        }
        Ok(located)
    }

    fn locate_any(&self, event_id: &EventId, key: Option<&OccurrenceKey>) -> Result<Located> {
        let zone = self.device().zone;
        if let Some(located) = stored::locate(&self.store, event_id, key, &zone)? {
            return Ok(located);
        }
        for provider in self.providers() {
            if let EventAccess::Live(events) = provider.events()
                && let Some(located) = events.locate(event_id, key, &zone)?
            {
                return Ok(located);
            }
        }
        Err(Error::NotFound(format!("event {event_id}")))
    }

    /// The same for showing it: an event that doesn't repeat is found although its key, its
    /// start, isn't what it was. A change needs [`Core::locate`], which then fails for a live
    /// event, so that what was on screen before isn't written over what is there now.
    fn locate_moved(&self, event_id: &EventId, key: &OccurrenceKey) -> Result<Located> {
        match self.locate(event_id, Some(key)) {
            Err(Error::NotFound(missing)) => self
                .locate(event_id, None)
                .map_err(|_| Error::NotFound(missing)),
            result => result,
        }
    }

    /// Notes, once for each event, that it can't be shown.
    fn report_unusable(&self, event: &Event, error: &Error) {
        /// Past this many the log has said enough.
        const MOST: usize = 1_000;
        let mut reported = lock(&self.reported);
        if reported.len() < MOST && reported.insert(event.id.clone()) {
            log::warn!("event {} was left out: {}", event.id, kind(error));
        }
    }

    /// Returns whether the calendar was refreshed. With `only_if_due`, skips calendars that are
    /// not due and waits for any in-progress refresh to finish without starting a new one.
    async fn refresh(&self, id: &CalendarId, only_if_due: bool) -> Result<bool> {
        // Before taking a turn, so that asking for unknown calendars leaves nothing behind.
        self.calendar(id)?;
        let turn = lock(&self.refreshing)
            .entry(id.clone())
            .or_default()
            .clone();
        let _turn = if only_if_due {
            match turn.try_lock() {
                Ok(turn) => turn,
                Err(_) => {
                    drop(turn.lock().await);
                    return Ok(false);
                }
            }
        } else {
            turn.lock().await
        };
        // Read after waiting, or the validators would be those from before the last refresh.
        let calendar = self.calendar(id)?;
        let now = (self.clock)();
        let provider = self.provider(calendar.source)?;
        if only_if_due && !provider.is_due(&calendar, now) {
            return Ok(false);
        }
        let before = self.store.change_count()?;
        match provider.refresh(&calendar, now).await {
            Ok(refreshed) => {
                self.announce_refresh(&refreshed);
                Ok(true)
            }
            Err(error) => {
                if self.store.change_count()? != before {
                    self.announce(ChangeSet::CALENDARS);
                }
                Err(error)
            }
        }
    }

    /// Tells the app what a refresh changed.
    fn announce_refresh(&self, refreshed: &Refreshed) {
        if let Err(error) = self.rearm(&refreshed.moved, (self.clock)()) {
            log::warn!("alerts of moved events: {}", kind(&error));
        }
        self.announce(ChangeSet {
            calendars: refreshed.calendar,
            events: refreshed.events,
            alerts: refreshed.events,
            settings: false,
            reminders: false,
        });
    }

    /// Lets alerts of events that moved to later fire again. An alert's ID doesn't change
    /// with the time of its occurrence, so one that was already delivered would otherwise
    /// stay silent at the new time.
    fn rearm(&self, moved: &[EventId], now: Timestamp) -> Result<()> {
        for id in moved {
            match self.locate(id, None) {
                Ok(located) => self.rearm_occurrence(&located, now)?,
                // Canceled or already deleted.
                Err(Error::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// Grace window for zero-duration events so at-start alerts can still fire slightly late.
const INSTANT_EVENT: SignedDuration = SignedDuration::from_mins(5);

/// Returns true only for calendars guaranteed not to be shared with others (local calendars
/// and Google primary calendars). Used for implicit default-calendar selection so new events
/// are never silently added to a shared calendar.
fn is_surely_own(calendar: &Calendar) -> bool {
    match calendar.source {
        SourceKind::Local => true,
        SourceKind::Google => calendar.google.as_ref().is_some_and(|it| it.primary),
        SourceKind::ICloud | SourceKind::Birthdays | SourceKind::Link => false,
    }
}
