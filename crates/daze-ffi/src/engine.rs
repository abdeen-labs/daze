//! The one object the app talks to.
//!
//! Calls are synchronous unless they touch the network. They are quick (a local database
//! read or write), but the app should still make them off the main thread. Any thread may
//! call any method.

use std::sync::Arc;

use daze_app::App;
use daze_core::engine::{self as core, Engine};
use daze_core::model as m;
use daze_core::platform;
use daze_core::provider::LinkSubscription;

use crate::convert::{clamped, clamped_window, key};
use crate::error::{DazeError, SecretError, bad_input};
use crate::logging;
use crate::types::*;

/// Implemented by the app over the Keychain. Everything secret goes through here: feed
/// addresses that carry a private token, account tokens, and encryption keys. None of it
/// is ever written to the database.
#[uniffi::export(foreign)]
pub trait SecretStore: Send + Sync {
    /// The value stored under `key`, or `None` when there isn't one.
    fn get(&self, key: String) -> Result<Option<Vec<u8>>, SecretError>;
    /// Stores `value` under `key`, replacing any earlier value.
    fn set(&self, key: String, value: Vec<u8>) -> Result<(), SecretError>;
    /// Removes `key`. Removing a key that isn't there succeeds.
    fn delete(&self, key: String) -> Result<(), SecretError>;
}

/// Implemented by the app to hear about changes.
#[uniffi::export(foreign)]
pub trait EngineListener: Send + Sync {
    /// Something changed, whether the app caused it or a refresh did. Called on a
    /// background thread; hop to the main actor before touching UI state. Don't call back
    /// into the engine from inside this method; schedule the reload instead.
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

/// Daze's calendar engine: calendars, events, alert rules and pending alerts.
#[derive(uniffi::Object)]
pub struct DazeEngine {
    /// Alerts and changes go through this, everything else through the engine in it.
    pub(crate) app: App,
    pub(crate) engine: Arc<Engine>,
}

#[uniffi::export]
impl DazeEngine {
    /// Opens (creating if needed) the database at `config.database_path`. `secrets` is
    /// where the engine keeps anything that must not be in that file.
    ///
    /// `InvalidInput` if the server's host or the time zone isn't one. Then nothing was opened.
    #[uniffi::constructor]
    pub fn open(
        config: EngineConfig,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Arc<Self>, DazeError> {
        logging::install();
        let secrets = Arc::new(Secrets(secrets));
        let server = config.sync_server.as_ref();
        let server = server.map(|server| (server.host.as_str(), server.device.into()));
        let app = App::open(&config.database_path, &config.device_zone, secrets, server)?;
        let engine = app.engine().clone();
        Ok(Arc::new(Self { app, engine }))
    }

    /// Replaces the listener. Only one is kept.
    pub fn set_listener(&self, listener: Arc<dyn EngineListener>) {
        self.app.set_listener(Arc::new(Listener(listener)));
    }

    pub fn clear_listener(&self) {
        self.app.clear_listener();
    }

    /// Call when the system time zone changes. All-day and floating events move with it.
    pub fn set_device_zone(&self, zone: String) -> Result<(), DazeError> {
        self.engine.set_device_zone(&zone).map_err(bad_input)
    }

    // ----- Settings -----

    pub fn app_settings(&self) -> Result<AppSettings, DazeError> {
        Ok(self.engine.app_settings().map_err(bad_input)?.into())
    }

    /// Chooses where new events go. The calendar must accept events. An iCloud calendar is
    /// chosen for this device alone, and stays until another is chosen here; any other is for all
    /// the user's devices. `None` goes back to the engine's own choice: the first calendar that
    /// accepts events and is surely the user's own.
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

    /// Every calendar, in sidebar order.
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

    /// Sets or clears (`None`) a calendar's own default alerts.
    pub fn set_calendar_default_alerts(
        &self,
        calendar_id: String,
        defaults: Option<AlertDefaultsView>,
    ) -> Result<(), DazeError> {
        self.engine
            .set_calendar_default_alerts(&calendar_id.into(), defaults.map(Into::into))
            .map_err(bad_input)
    }

    /// Deletes a local calendar and its events, or unsubscribes from a link calendar. A Google
    /// calendar is deleted for everyone if the user owns it, and otherwise leaves their list.
    /// An iCloud calendar is deleted from iCloud.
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

    /// Every occurrence in visible calendars that overlaps `[start_ms, end_ms)`, sorted by
    /// start. Cancelled occurrences are left out.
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

    pub fn event_detail(&self, event_id: String, key: String) -> Result<EventDetail, DazeError> {
        let detail = self
            .engine
            .event_detail(&event_id.into(), &self::key(&key)?);
        Ok(detail.map_err(bad_input)?.into())
    }

    // ----- Editing -----

    /// A draft for a new event in the default calendar, covering `[start_ms, end_ms)`. A
    /// timed draft whose end isn't after its start gets the default length.
    ///
    /// For an all-day draft, pass local midnight of the first day as `start_ms` and local
    /// midnight of the day after the last day as `end_ms`. The draft's `time` has those two
    /// dates, so its `end` is exclusive. Where a clock change skips midnight, the first
    /// moment of the day counts as its midnight.
    ///
    /// Fails with `NotFound` when no calendar accepts events, which happens once the user has
    /// deleted every calendar that does.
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

    /// A draft holding one occurrence's current values.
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

    /// Saves a draft and returns the saved event's ID. `scope` matters only when the event
    /// already repeats; pass `AllEvents` otherwise.
    ///
    /// With `ThisEvent`, a changed repeat rule is refused, and so is another calendar: one
    /// occurrence can have neither. Saving a draft that changes nothing does nothing.
    pub fn save_event(&self, draft: EventDraft, scope: EditScope) -> Result<String, DazeError> {
        let saved = self.engine.save_event(&draft.try_into()?, scope.into());
        Ok(saved.map_err(bad_input)?.0)
    }

    /// Moves or resizes an occurrence by wall-clock amounts, as a drag does. A move shifts
    /// start and end by the same amount; a resize shifts one of them. All-day occurrences
    /// move in whole days (multiples of 1440).
    pub fn shift_occurrence(
        &self,
        event_id: String,
        key: String,
        start_delta_minutes: i64,
        end_delta_minutes: i64,
        scope: EditScope,
    ) -> Result<(), DazeError> {
        self.engine
            .shift_occurrence(
                &event_id.into(),
                &self::key(&key)?,
                start_delta_minutes,
                end_delta_minutes,
                scope.into(),
            )
            .map_err(bad_input)
    }

    pub fn delete_event(
        &self,
        event_id: String,
        key: String,
        scope: EditScope,
    ) -> Result<(), DazeError> {
        self.engine
            .delete_event(&event_id.into(), &self::key(&key)?, scope.into())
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

    /// Creates the rule when its `id` is empty, otherwise replaces it. Returns its ID. A
    /// new rule gets the highest priority.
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

    /// Alerts to show from `from_ms` (now) until `to_ms` that haven't been delivered or
    /// dismissed, soonest first, at most `limit`. Snoozed alerts are included at their new
    /// time.
    ///
    /// An alert that is overdue, because the Mac was asleep when it was due, is included
    /// until its event ends, so `fire_at_ms` can be before `from_ms`. Show those at once.
    /// Hidden calendars alert too. At most a year ahead is looked at.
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

    /// Records that the alert was shown, so it isn't shown again after a relaunch. Returns
    /// whether this call was the one that did: call it just before showing an alert, and show
    /// it only on `true`. This doesn't notify the listener.
    pub fn mark_alert_delivered(&self, alert_id: String) -> Result<bool, DazeError> {
        Ok(self.app.mark_alert_delivered(&alert_id)?)
    }

    /// Dismisses the alert, on all of the user's devices if there is an account.
    pub fn dismiss_alert(&self, alert_id: String) -> Result<(), DazeError> {
        Ok(self.app.dismiss_alert(&alert_id)?)
    }

    /// Dismisses the alert and creates a one-off alert for the same occurrence at
    /// `until_ms`, on all of the user's devices if there is an account.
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

// Without uniffi's tokio support: that runs calls on one shared thread, and the engine has a
// runtime of its own that it does all the work on.
#[uniffi::export]
impl DazeEngine {
    /// Subscribes to an ICS feed. The feed is fetched once before this returns, so a bad
    /// URL fails here. `name` of `None` uses the feed's own name.
    pub async fn subscribe_link_calendar(
        &self,
        url: String,
        name: Option<String>,
        color: String,
    ) -> Result<CalendarView, DazeError> {
        // Everything wrong up to here is the user's input; after it, it is the feed.
        let request = LinkSubscription::new(&url, name.as_deref(), &color).map_err(bad_input)?;
        Ok(self.engine.subscribe(request).await?.into())
    }

    /// Refreshes one calendar from its source now. Also what to call when a notice arrives
    /// that the calendar changed.
    pub async fn refresh_calendar(&self, calendar_id: String) -> Result<(), DazeError> {
        Ok(self.engine.refresh_calendar(&calendar_id.into()).await?)
    }

    /// Refreshes every calendar that is due (link calendars hourly, Google calendars about
    /// every five minutes), after sending what is unsent and looking for new Google calendars.
    /// Returns how many were refreshed. One calendar failing doesn't stop the others; its
    /// error shows in its `LinkStatus` or `SyncStatusView`.
    pub async fn refresh_due_calendars(&self) -> Result<u32, DazeError> {
        Ok(self.engine.refresh_due_calendars().await?)
    }
}
