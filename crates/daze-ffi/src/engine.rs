//! Primary FFI entry point for the Swift app.
//!
//! Methods are synchronous unless they perform network I/O. Synchronous methods
//! execute local database operations quickly, but should still be called off the
//! main thread. All methods are thread-safe.

use std::sync::Arc;

use daze_app::App;
use daze_core::engine::{self as core, Engine};
use daze_core::model as m;
use daze_core::platform;
use daze_core::provider::LinkSubscription;

use crate::assistants::AssistantServer;
use crate::convert::{clamped, clamped_window, key};
use crate::error::{DazeError, SecretError, bad_input};
use crate::logging;
use crate::types::*;

/// Keychain-backed secret store implemented by the host app. Stores feed URLs with
/// private tokens, account credentials, and encryption keys; none of these are ever
/// written to the SQLite database.
#[uniffi::export(foreign)]
pub trait SecretStore: Send + Sync {
    /// Returns the bytes stored under `key`, or `None` if absent.
    fn get(&self, key: String) -> Result<Option<Vec<u8>>, SecretError>;
    /// Stores `value` under `key`, overwriting any existing value.
    fn set(&self, key: String, value: Vec<u8>) -> Result<(), SecretError>;
    /// Deletes `key`. Succeeds if the key does not exist.
    fn delete(&self, key: String) -> Result<(), SecretError>;
}

/// Foreign callback notified when engine state changes.
#[uniffi::export(foreign)]
pub trait EngineListener: Send + Sync {
    /// Invoked on a background thread after local mutations or sync refreshes.
    /// Dispatch to the main actor before updating UI state, and do not re-enter
    /// the engine synchronously inside this callback.
    fn engine_changed(&self, changes: ChangeSet);
}

pub(crate) struct Secrets(pub Arc<dyn SecretStore>);

impl platform::SecretStore for Secrets {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, platform::SecretError> {
        Ok(self.0.get(key.to_string())?)
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), platform::SecretError> {
        Ok(self.0.set(key.to_string(), value.to_vec())?)
    }

    fn delete(&self, key: &str) -> Result<(), platform::SecretError> {
        Ok(self.0.delete(key.to_string())?)
    }
}

struct Listener(Arc<dyn EngineListener>);

impl core::ChangeListener for Listener {
    fn engine_changed(&self, changes: core::ChangeSet) {
        self.0.engine_changed(changes.into());
    }
}

/// Calendar engine managing calendars, events, alert rules, pending alerts, and sync.
#[derive(uniffi::Object)]
pub struct DazeEngine {
    /// Routes alert and sync operations; other operations delegate directly to `engine`.
    pub(crate) app: App,
    pub(crate) engine: Arc<Engine>,
    pub(crate) assistants: AssistantServer,
}

#[uniffi::export]
impl DazeEngine {
    /// Opens (or creates) the database at `config.database_path`. Secrets are stored
    /// exclusively in `secrets`.
    ///
    /// Fails with `InvalidInput` without opening the database if `sync_server.host`
    /// or `device_zone` is invalid.
    #[uniffi::constructor]
    pub fn open(
        config: EngineConfig,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Arc<Self>, DazeError> {
        logging::install();
        let secrets: Arc<dyn platform::SecretStore> = Arc::new(Secrets(secrets));
        let server = config.sync_server.as_ref();
        let server = server.map(|server| (server.host.as_str(), server.device.into()));
        let app = App::open(
            &config.database_path,
            &config.device_zone,
            secrets.clone(),
            server,
        )?;
        let engine = app.engine().clone();
        let assistants = AssistantServer::open(engine.clone(), secrets);
        Ok(Arc::new(Self {
            app,
            engine,
            assistants,
        }))
    }

    /// Replaces the active change listener (only one listener is retained).
    pub fn set_listener(&self, listener: Arc<dyn EngineListener>) {
        self.app.set_listener(Arc::new(Listener(listener)));
    }

    pub fn clear_listener(&self) {
        self.app.clear_listener();
    }

    /// Updates the system time zone; all-day and floating events adjust accordingly.
    pub fn set_device_zone(&self, zone: String) -> Result<(), DazeError> {
        self.engine.set_device_zone(&zone).map_err(bad_input)
    }

    // ----- Settings -----

    pub fn app_settings(&self) -> Result<AppSettings, DazeError> {
        Ok(self.engine.app_settings().map_err(bad_input)?.into())
    }

    /// Sets the default calendar for new events (must be writable). An iCloud calendar
    /// selection stays local to this device; local and Google calendar selections sync
    /// across devices. Passing `None` reverts to automatic selection (the first writable
    /// local or primary Google calendar).
    pub fn set_default_calendar(&self, calendar_id: Option<String>) -> Result<(), DazeError> {
        let id = calendar_id.map(m::CalendarId);
        self.engine
            .set_default_calendar(id.as_ref())
            .map_err(bad_input)
    }

    pub fn set_default_event_minutes(&self, minutes: u32) -> Result<(), DazeError> {
        self.engine
            .set_default_event_minutes(minutes)
            .map_err(bad_input)
    }

    // ----- Calendars -----

    /// Returns all calendars in sidebar display order.
    pub fn calendars(&self) -> Result<Vec<CalendarView>, DazeError> {
        let calendars = self.engine.calendars().map_err(bad_input)?;
        Ok(calendars.into_iter().map(|one| self.shown(one)).collect())
    }

    pub fn create_local_calendar(
        &self,
        name: String,
        color: String,
    ) -> Result<CalendarView, DazeError> {
        let calendar = self.engine.create_local_calendar(&name, &color);
        Ok(calendar.map_err(bad_input)?.into())
    }

    pub fn update_calendar(
        &self,
        calendar_id: String,
        patch: CalendarPatch,
    ) -> Result<CalendarView, DazeError> {
        let calendar = self
            .engine
            .update_calendar(&calendar_id.into(), &patch.into());
        Ok(self.shown(calendar.map_err(bad_input)?))
    }

    /// Sets or clears (`None`) per-calendar default alerts.
    pub fn set_calendar_default_alerts(
        &self,
        calendar_id: String,
        defaults: Option<AlertDefaultsView>,
    ) -> Result<(), DazeError> {
        self.engine
            .set_calendar_default_alerts(&calendar_id.into(), defaults.map(Into::into))
            .map_err(bad_input)
    }

    /// Deletes a local calendar and its events, or unsubscribes from a link calendar.
    /// For Google calendars, deletes the calendar if owned by the user or unsubscribes
    /// otherwise. For iCloud calendars, deletes the calendar from iCloud.
    pub fn delete_calendar(&self, calendar_id: String) -> Result<(), DazeError> {
        self.engine
            .delete_calendar(&calendar_id.into())
            .map_err(bad_input)
    }

    /// Sets the sidebar order to the order of `calendar_ids`.
    pub fn reorder_calendars(&self, calendar_ids: Vec<String>) -> Result<(), DazeError> {
        let order: Vec<_> = calendar_ids.into_iter().map(m::CalendarId).collect();
        self.engine.reorder_calendars(&order).map_err(bad_input)
    }

    // ----- Occurrences -----

    /// Returns all non-canceled occurrences in visible calendars overlapping
    /// `[start_ms, end_ms)`, sorted by start time.
    pub fn occurrences(
        &self,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<OccurrenceView>, DazeError> {
        let items = self.engine.occurrences(clamped_window(start_ms, end_ms));
        Ok(items
            .map_err(bad_input)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Searches visible calendars from one year before `now_ms` to two years after `now_ms`.
    /// Every token in `query` must appear in the title, location, notes, or a guest's name or
    /// email (case- and diacritic-insensitive). A blank query returns no results.
    ///
    /// Returns at most one occurrence per series: the next matching occurrence, or the most
    /// recent matching occurrence if no upcoming one remains (modified occurrences whose own
    /// text matches are returned separately). Ongoing and upcoming events come first (earliest
    /// start first), followed by past events (most recent start first), capped at `limit`.
    pub fn search_events(
        &self,
        query: String,
        now_ms: i64,
        limit: u32,
    ) -> Result<Vec<OccurrenceView>, DazeError> {
        let items = self
            .engine
            .search_events(&query, clamped(now_ms), limit as usize);
        Ok(items
            .map_err(bad_input)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub fn event_detail(&self, event_id: String, key: String) -> Result<EventDetail, DazeError> {
        let detail = self
            .engine
            .event_detail(&event_id.into(), &self::key(&key)?);
        Ok(detail.map_err(bad_input)?.into())
    }

    // ----- Editing -----

    /// Builds a draft for a new event in the default calendar covering `[start_ms, end_ms)`.
    /// Timed drafts with `end_ms <= start_ms` use the default event duration.
    ///
    /// For all-day drafts, pass local midnight of the first day as `start_ms` and local
    /// midnight of the day after the last day as `end_ms` (exclusive end). On DST transitions
    /// that skip midnight, the first valid instant of the day is treated as midnight.
    ///
    /// Fails with `NotFound` if no writable calendar exists.
    pub fn draft_for_new_event(
        &self,
        start_ms: i64,
        end_ms: i64,
        all_day: bool,
    ) -> Result<EventDraft, DazeError> {
        let draft = self
            .engine
            .draft_for_new_event(clamped(start_ms), clamped(end_ms), all_day);
        Ok(draft.map_err(bad_input)?.into())
    }

    /// Returns a draft populated with an existing occurrence's values.
    pub fn draft_for_editing(
        &self,
        event_id: String,
        key: String,
    ) -> Result<EventDraft, DazeError> {
        let draft = self
            .engine
            .draft_for_editing(&event_id.into(), &self::key(&key)?);
        Ok(draft.map_err(bad_input)?.into())
    }

    /// Saves a draft and returns the saved event ID. `scope` applies only to recurring
    /// events (pass `AllEvents` for non-recurring events).
    ///
    /// Under `ThisEvent`, changing the recurrence rule or target calendar is rejected.
    /// Saving an unchanged draft is a no-op.
    pub fn save_event(&self, draft: EventDraft, scope: EditScope) -> Result<String, DazeError> {
        let saved = self.engine.save_event(&draft.try_into()?, scope.into());
        Ok(saved.map_err(bad_input)?.0)
    }

    /// Moves or resizes an occurrence by wall-clock minute deltas (e.g., drag operations).
    /// Moves shift start and end equally; resizes shift one bound. All-day occurrences
    /// shift in whole-day increments (multiples of 1440). `notify_guests` emails guests; ask
    /// the user first when `shift_notice` returns an optional notice.
    pub fn shift_occurrence(
        &self,
        event_id: String,
        key: String,
        start_delta_minutes: i64,
        end_delta_minutes: i64,
        scope: EditScope,
        notify_guests: bool,
    ) -> Result<(), DazeError> {
        self.engine
            .shift_occurrence_with(
                &event_id.into(),
                &self::key(&key)?,
                (start_delta_minutes, end_delta_minutes),
                scope.into(),
                notify_guests,
            )
            .map_err(bad_input)
    }

    /// Deletes an event. `notify_guests` emails guests, or the organizer of an invitation; ask
    /// the user first when `delete_notice` returns an optional notice.
    pub fn delete_event(
        &self,
        event_id: String,
        key: String,
        scope: EditScope,
        notify_guests: bool,
    ) -> Result<(), DazeError> {
        self.engine
            .delete_event_with(
                &event_id.into(),
                &self::key(&key)?,
                scope.into(),
                notify_guests,
            )
            .map_err(bad_input)
    }

    // ----- Alert settings -----

    pub fn alert_settings(&self) -> Result<AlertSettings, DazeError> {
        Ok(self.engine.alert_settings().map_err(bad_input)?.into())
    }

    pub fn set_app_alert_defaults(&self, defaults: AlertDefaultsView) -> Result<(), DazeError> {
        self.engine
            .set_app_alert_defaults(&defaults.into())
            .map_err(bad_input)
    }

    /// Creates a new rule when `rule.id` is empty, or updates the existing rule otherwise.
    /// Returns the rule ID. New rules receive the highest priority.
    pub fn save_alert_rule(&self, rule: AlertRuleView) -> Result<String, DazeError> {
        Ok(self
            .engine
            .save_alert_rule(rule.into())
            .map_err(bad_input)?
            .0)
    }

    pub fn delete_alert_rule(&self, rule_id: String) -> Result<(), DazeError> {
        self.engine
            .delete_alert_rule(&rule_id.into())
            .map_err(bad_input)
    }

    /// Sets rule priority to the order of `rule_ids`, highest first.
    pub fn reorder_alert_rules(&self, rule_ids: Vec<String>) -> Result<(), DazeError> {
        let order: Vec<_> = rule_ids.into_iter().map(m::RuleId).collect();
        self.engine.reorder_alert_rules(&order).map_err(bad_input)
    }

    // ----- Alerts to deliver -----

    /// Returns undelivered, undismissed alerts due in `[from_ms, to_ms)`, sorted soonest
    /// first and capped at `limit`. Includes snoozed alerts at their snoozed fire time.
    ///
    /// Overdue alerts (for example, missed while the device slept) remain included until
    /// their event ends, so `fire_at_ms` may precede `from_ms`; display them immediately.
    /// Includes alerts from hidden calendars. Looks ahead at most one year.
    pub fn pending_alerts(
        &self,
        from_ms: i64,
        to_ms: i64,
        limit: u32,
    ) -> Result<Vec<AlertView>, DazeError> {
        let alerts = self
            .app
            .pending_alerts(clamped(from_ms), clamped(to_ms), limit as usize);
        Ok(alerts?.into_iter().map(Into::into).collect())
    }

    /// Marks an alert as delivered so it is not shown again after relaunch. Returns `true`
    /// only on the first call for this alert; call immediately before displaying and show
    /// the notification only when `true`. Does not notify the change listener.
    pub fn mark_alert_delivered(&self, alert_id: String) -> Result<bool, DazeError> {
        Ok(self.app.mark_alert_delivered(&alert_id)?)
    }

    /// Dismisses the alert locally and across all synced devices if signed in.
    pub fn dismiss_alert(&self, alert_id: String) -> Result<(), DazeError> {
        Ok(self.app.dismiss_alert(&alert_id)?)
    }

    /// Dismisses the alert and schedules a one-off alert for the same occurrence at
    /// `until_ms`, synced across all devices if signed in.
    pub fn snooze_alert(
        &self,
        alert_id: String,
        event_id: String,
        key: String,
        until_ms: i64,
    ) -> Result<(), DazeError> {
        Ok(self.app.snooze_alert(
            &alert_id,
            &event_id.into(),
            &self::key(&key)?,
            clamped(until_ms),
        )?)
    }
}

// Deliberately omit UniFFI's tokio runtime attribute: the engine runs async work
// on its own internal runtime rather than UniFFI's shared thread.
#[uniffi::export]
impl DazeEngine {
    /// Subscribes to an ICS feed, performing an initial fetch before returning so invalid
    /// URLs fail immediately. Uses the feed's own name when `name` is `None`.
    pub async fn subscribe_link_calendar(
        &self,
        url: String,
        name: Option<String>,
        color: String,
    ) -> Result<CalendarView, DazeError> {
        // Validation errors are user input; fetch/parse errors afterward belong to the feed.
        let request = LinkSubscription::new(&url, name.as_deref(), &color).map_err(bad_input)?;
        Ok(self.engine.subscribe(request).await?.into())
    }

    /// Refreshes a single calendar immediately (also used when a change notification arrives).
    pub async fn refresh_calendar(&self, calendar_id: String) -> Result<(), DazeError> {
        Ok(self.engine.refresh_calendar(&calendar_id.into()).await?)
    }

    /// Flushes pending Google edits, discovers new Google calendars, and refreshes all
    /// calendars due for polling (hourly for link feeds, ~5 minutes for Google). Returns
    /// the number of calendars refreshed. Individual calendar failures do not abort the
    /// batch and are surfaced in `LinkStatus` or `SyncStatusView`.
    pub async fn refresh_due_calendars(&self) -> Result<u32, DazeError> {
        Ok(self.engine.refresh_due_calendars().await?)
    }
}
