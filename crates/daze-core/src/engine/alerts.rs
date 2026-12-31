//! Alert settings and pending alert scheduling.

use std::collections::HashSet;

use getrandom::fill as fill_random;
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use super::events::with_series_alerts;
use super::validate::{MAX_ALERT_DAYS, check_defaults, check_rule};
use super::view::conference_url;
use super::{AlertItem, AlertSettings, ChangeSet, Core, Engine, INSTANT_EVENT, lock};
use crate::alerts::{AlertContext, alert_id, plan, resolve_specs};
use crate::error::{Error, Result};
use crate::model::{
    AlertDefaults, AlertRule, AlertSpec, Calendar, CalendarId, Event, EventId, Occurrence,
    OccurrenceKey, RuleId, Window,
};
use crate::platform::ALERT_ID_KEY;
use crate::provider::Located;
use crate::store::OneOffAlert;

const DAY: SignedDuration = SignedDuration::from_hours(24);

/// How far past the end of the span asked about an event can start and still have an alert
/// in it. "28 days before at 00:00" for an event at 23:59 is almost 29 days ahead, and a
/// daylight saving change in between can add an hour or two.
pub(super) const ALERT_REACH: SignedDuration =
    SignedDuration::from_hours(24 * (MAX_ALERT_DAYS as i64 + 1) + 3);

/// The longest span one query looks ahead. Longer ones are cut off here.
const MAX_HORIZON: SignedDuration = SignedDuration::from_hours(366 * 24);

/// A snoozed alert may be set for after its event ends, and is then shown up to this late.
const SNOOZE_GRACE: SignedDuration = SignedDuration::from_hours(1);

/// Retention period for delivered and dismissed alert records so long-running events do not
/// re-fire their alerts.
const REMEMBER: SignedDuration = SignedDuration::from_hours(400 * 24);

const SNOOZE_NAMESPACE: Uuid = Uuid::from_u128(0x3d1f_88a2_6c4b_4e57_b0a9_75e2_1c8d_f640);

impl Engine {
    pub fn alert_settings(&self) -> Result<AlertSettings> {
        Ok(AlertSettings {
            app_defaults: self.core.store.alert_defaults()?,
            rules: self.core.store.alert_rules()?,
        })
    }

    pub fn set_app_alert_defaults(&self, defaults: &AlertDefaults) -> Result<()> {
        check_defaults(defaults)?;
        if self.core.store.alert_defaults()? != *defaults {
            self.core.store.set_alert_defaults(defaults)?;
            self.core.announce(ChangeSet::ALERTS);
        }
        Ok(())
    }

    /// Creates the rule when its ID is empty, with the highest priority. Otherwise replaces
    /// the rule with that ID, which keeps its place. `priority` is ignored: the order of the
    /// rules is the priority, and [`Engine::reorder_alert_rules`] changes it.
    pub fn save_alert_rule(&self, rule: AlertRule) -> Result<RuleId> {
        check_rule(&rule)?;
        let _editing = lock(&self.core.editing);
        let stored = self.core.store.alert_rules()?;
        let mut rule = rule;
        if rule.id.as_str().is_empty() {
            rule.id = RuleId::generate();
            rule.priority = stored
                .first()
                .map_or(0, |top| top.priority.saturating_add(1));
        } else {
            let old = stored
                .iter()
                .find(|old| old.id == rule.id)
                .ok_or_else(|| Error::NotFound(format!("alert rule {}", rule.id)))?;
            rule.priority = old.priority;
            if *old == rule {
                return Ok(rule.id);
            }
        }
        self.core.store.upsert_alert_rule(&rule)?;
        self.core.announce(ChangeSet::ALERTS);
        Ok(rule.id)
    }

    pub fn delete_alert_rule(&self, id: &RuleId) -> Result<()> {
        if !self.core.store.delete_alert_rule(id)? {
            return Err(Error::NotFound(format!("alert rule {id}")));
        }
        self.core.announce(ChangeSet::ALERTS);
        Ok(())
    }

    /// Sets the priority of the rules to this order, highest first. Rules left out follow the
    /// listed ones, in their current order.
    pub fn reorder_alert_rules(&self, order: &[RuleId]) -> Result<()> {
        let _editing = lock(&self.core.editing);
        let stored = self.core.store.alert_rules()?;
        let mut rest = stored.clone();
        let mut ordered = Vec::with_capacity(stored.len());
        for id in order {
            let Some(at) = rest.iter().position(|rule| rule.id == *id) else {
                return Err(if stored.iter().any(|rule| rule.id == *id) {
                    Error::InvalidData(format!("alert rule {id} is listed twice"))
                } else {
                    Error::NotFound(format!("alert rule {id}"))
                });
            };
            ordered.push(rest.remove(at));
        }
        ordered.append(&mut rest);
        if ordered == stored {
            return Ok(());
        }
        for (priority, rule) in (0..).zip(ordered.iter_mut().rev()) {
            rule.priority = priority;
        }
        self.core.store.upsert_alert_rules(&ordered)?;
        self.core.announce(ChangeSet::ALERTS);
        Ok(())
    }

    /// The alerts to show from `from` (now) until `to`, soonest first. An alert that is
    /// overdue is included as long as its occurrence hasn't ended, because the device may
    /// have been asleep when it was due. It isn't if its time had passed before Daze learned of
    /// it, from a new event, an edit or a changed rule. Delivered and dismissed alerts are left
    /// out.
    ///
    /// Hiding a calendar only hides it: its alerts still come. Muting it stops them.
    pub fn pending_alerts(
        &self,
        from: Timestamp,
        to: Timestamp,
        limit: usize,
    ) -> Result<Vec<AlertItem>> {
        let core = &self.core;
        let one_offs = core.store.one_off_alerts(Window::new(Timestamp::MIN, to))?;
        let due = self
            .due_alerts(from, to, &core.id_key()?, &one_offs)?
            .alerts;
        let mut items: Vec<AlertItem> = due.into_iter().map(|alert| alert.item).collect();
        let ids: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
        let states = core.store.alert_states(&ids)?;
        items.retain(|item| {
            states
                .get(&item.id)
                .is_none_or(|state| state.fired_at.is_none() && state.dismissed_at.is_none())
        });
        items.truncate(limit);
        Ok(items)
    }

    /// The same whether or not they were delivered or dismissed, with IDs made under `id_key`,
    /// and with these one-off alerts.
    pub(super) fn due_alerts(
        &self,
        from: Timestamp,
        to: Timestamp,
        id_key: &[u8],
        one_offs: &[OneOffAlert],
    ) -> Result<DueAlerts> {
        let core = &self.core;
        if let Err(error) = core.prune((core.clock)()) {
            log::warn!("couldn't clear old alerts: {}", super::kind(&error));
        }
        core.keep_alerts_noted((core.clock)());
        let known = core.store.known_alerts()?;
        let to = to.min(later(from, MAX_HORIZON));
        let calendars = core.calendars()?;
        let settings = core.planning_with(id_key.to_vec())?;
        let copies = core.copies(&calendars)?;
        let mut alerts: Vec<DueAlert> = Vec::new();
        let window = Window::new(earlier(from, INSTANT_EVENT), later(to, ALERT_REACH));
        let unread = core.each_occurrence(
            &calendars,
            window,
            &mut |calendar, occurrence, event, series| {
                // Mirrored copies never trigger alerts; the source event handles alerting.
                if ends_at(occurrence) <= from || copies.is_copy(event, series) {
                    return;
                }
                let event = with_series_alerts(event, series);
                match plan(&event, occurrence, &settings.context(calendar)) {
                    Ok(planned) => {
                        let due = planned.into_iter().filter(|alert| {
                            alert.fire_at < to
                                && (alert.fire_at >= from || {
                                    let name = alert_id(&[], &event.uid, &alert.key, alert.spec);
                                    known.expected(&calendar.id, &name, alert.fire_at)
                                })
                        });
                        alerts.extend(due.map(|alert| DueAlert {
                            uid: event.uid.clone(),
                            spec: Some(alert.spec),
                            ends_at: ends_at(occurrence),
                            item: alert_item(
                                alert.id,
                                alert.fire_at,
                                calendar,
                                occurrence,
                                &event,
                                false,
                            ),
                        }));
                    }
                    Err(error) => core.report_unusable(&event, &error),
                }
            },
        )?;
        alerts.extend(core.snoozed(from, to, one_offs, &calendars));

        // The same event in two calendars has one alert ID, and is announced once.
        alerts.sort_by(|a, b| {
            let (a, b) = (&a.item, &b.item);
            (a.fire_at, &a.id, &a.calendar_id).cmp(&(b.fire_at, &b.id, &b.calendar_id))
        });
        let mut seen = HashSet::new();
        alerts.retain(|alert| seen.insert(alert.item.id.clone()));
        Ok(DueAlerts { alerts, unread })
    }

    /// Records that an alert was shown. Returns `true` only the first time, even when two
    /// threads race, so the caller that gets `true` is the one to show it.
    pub fn mark_alert_delivered(&self, alert_id: &str) -> Result<bool> {
        check_alert_id(alert_id)?;
        // No notification: the app did this itself, and rescheduling after every alert it
        // shows would be for nothing.
        self.core
            .store
            .record_alert_fired(alert_id, (self.core.clock)())
    }

    pub fn dismiss_alert(&self, alert_id: &str) -> Result<()> {
        check_alert_id(alert_id)?;
        if self.core.dismiss(alert_id)? {
            self.core.announce(ChangeSet::ALERTS);
        }
        Ok(())
    }

    /// Dismisses the alert and creates a one-off alert for the same occurrence at `until`.
    pub fn snooze_alert(
        &self,
        alert_id: &str,
        event_id: &EventId,
        key: &OccurrenceKey,
        until: Timestamp,
    ) -> Result<()> {
        check_alert_id(alert_id)?;
        let core = &self.core;
        let located = core.locate_for_alert(event_id, key)?;
        let name = format!("{alert_id}/{}", until.as_millisecond());
        // First the new alert, then the dismissal: if the second fails, the user gets one
        // alert too many instead of none.
        core.store.upsert_one_off_alert(&OneOffAlert {
            // The same for a second click on the same button.
            id: Uuid::new_v5(&SNOOZE_NAMESPACE, name.as_bytes()).to_string(),
            event_id: snoozed_event(&located),
            key: located.occurrence.key,
            fire_at: until,
        })?;
        core.dismiss(alert_id)?;
        core.announce(ChangeSet::ALERTS);
        Ok(())
    }
}

/// An alert to show, with what other devices need to recognize it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueAlert {
    pub item: AlertItem,
    pub uid: String,
    /// `None` if it was snoozed.
    pub spec: Option<AlertSpec>,
    /// When its occurrence is over.
    pub ends_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DueAlerts {
    /// Soonest first.
    pub alerts: Vec<DueAlert>,
    /// Calendars whose events couldn't be read, so that nothing is known about their alerts.
    pub unread: Vec<CalendarId>,
}

/// Everything read once to plan the alerts of many events.
pub(super) struct Planning {
    rules: Vec<AlertRule>,
    app_defaults: AlertDefaults,
    device_zone: jiff::tz::TimeZone,
    id_key: Vec<u8>,
}

impl Planning {
    pub(super) fn context<'a>(&'a self, calendar: &'a Calendar) -> AlertContext<'a> {
        AlertContext {
            calendar,
            rules: &self.rules,
            app_defaults: &self.app_defaults,
            device_zone: &self.device_zone,
            id_key: &self.id_key,
        }
    }
}

/// Returns the series ID rather than an override row ID, since an override row is deleted
/// if the occurrence is reset.
pub(super) fn snoozed_event(located: &Located) -> EventId {
    let row = located.series.as_ref().unwrap_or(&located.event);
    row.id.clone()
}

impl Core {
    /// An occurrence that the user got an alert for.
    pub(super) fn locate_for_alert(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
    ) -> Result<Located> {
        let located = self.locate_moved(event_id, key)?;
        if located.event.is_cancelled() {
            return Err(Error::NotFound(format!("occurrence {key}")));
        }
        Ok(located)
    }

    fn planning(&self) -> Result<Planning> {
        self.planning_with(self.id_key()?)
    }

    pub(super) fn planning_with(&self, id_key: Vec<u8>) -> Result<Planning> {
        Ok(Planning {
            rules: self.store.alert_rules()?,
            app_defaults: self.store.alert_defaults()?,
            device_zone: self.device().zone,
            id_key,
        })
    }

    /// The key alert IDs are computed under: 32 random bytes, made on the first run and kept
    /// in the secret store.
    ///
    /// It names alerts as long as this device doesn't sync. In an account, all devices use the
    /// key that `daze-sync` derives from the account key; see [`super::shared`].
    pub(super) fn id_key(&self) -> Result<Vec<u8>> {
        const LENGTH: usize = 32;
        let mut cached = lock(&self.id_key);
        if let Some(key) = &*cached {
            return Ok(key.clone());
        }
        // A store that can't be read is an error, never a reason to make another key: every
        // alert already delivered would get a new ID and be shown again.
        let key = match self.secrets.get(ALERT_ID_KEY)? {
            Some(key) if key.len() == LENGTH => key,
            stored => {
                if stored.is_some() {
                    log::warn!("the stored alert ID key is damaged and was replaced");
                }
                let mut key = vec![0; LENGTH];
                fill_random(&mut key)
                    .map_err(|e| Error::Other(format!("failed to generate random bytes: {e}")))?;
                self.secrets.set(ALERT_ID_KEY, &key)?;
                key
            }
        };
        *cached = Some(key.clone());
        Ok(key)
    }

    pub(super) fn effective_alerts(
        &self,
        calendar: &Calendar,
        event: &Event,
        occurrence: &Occurrence,
    ) -> Result<Vec<AlertSpec>> {
        let (rules, app_defaults) = (self.store.alert_rules()?, self.store.alert_defaults()?);
        let context = AlertContext {
            calendar,
            rules: &rules,
            app_defaults: &app_defaults,
            device_zone: &self.device().zone,
            // Not needed to choose alerts, only to name them.
            id_key: &[],
        };
        Ok(resolve_specs(event, occurrence, &context))
    }

    /// Lets the alerts of an occurrence that was moved fire again, if they are still to come.
    pub(super) fn rearm_occurrence(&self, located: &Located, now: Timestamp) -> Result<()> {
        let calendar = self.calendar(&located.event.calendar_id)?;
        let event = with_series_alerts(&located.event, located.series.as_ref());
        let planned = plan(
            &event,
            &located.occurrence,
            &self.planning()?.context(&calendar),
        )?;
        let coming: Vec<&str> = planned
            .iter()
            .filter(|alert| alert.fire_at > now)
            .map(|alert| alert.id.as_str())
            .collect();
        if !coming.is_empty() {
            self.store.forget_alert_states(&coming)?;
        }
        Ok(())
    }

    /// Those of the snoozed alerts that are due before `to` and still worth showing.
    fn snoozed(
        &self,
        from: Timestamp,
        to: Timestamp,
        one_offs: &[OneOffAlert],
        calendars: &[Calendar],
    ) -> Vec<DueAlert> {
        let mut alerts = Vec::new();
        for alert in one_offs.iter().filter(|alert| alert.fire_at < to) {
            let located = match self.locate_moved(&alert.event_id, &alert.key) {
                Ok(located) if !located.event.is_cancelled() => located,
                Ok(_) | Err(Error::NotFound(_)) => continue,
                Err(error) => {
                    log::warn!("a snoozed alert was left out: {}", super::kind(&error));
                    continue;
                }
            };
            let last_call = later(alert.fire_at, SNOOZE_GRACE).max(ends_at(&located.occurrence));
            let calendar = calendars
                .iter()
                .find(|calendar| calendar.id == located.event.calendar_id);
            if let Some(calendar) = calendar
                && !calendar.muted
                && last_call > from
            {
                alerts.push(DueAlert {
                    uid: located.event.uid.clone(),
                    spec: None,
                    ends_at: ends_at(&located.occurrence),
                    item: alert_item(
                        alert.id.clone(),
                        alert.fire_at,
                        calendar,
                        &located.occurrence,
                        &located.event,
                        true,
                    ),
                });
            }
        }
        alerts
    }

    /// Returns whether this changed anything.
    fn dismiss(&self, alert_id: &str) -> Result<bool> {
        let is_new = self
            .store
            .record_alert_dismissed(alert_id, (self.clock)())?;
        let was_one_off = self.store.delete_one_off_alert(alert_id)?;
        Ok(is_new || was_one_off)
    }

    /// Once a day, forgets alerts too old to matter.
    fn prune(&self, now: Timestamp) -> Result<()> {
        {
            let mut last = lock(&self.last_prune);
            if last.is_some_and(|last| last.duration_until(now) < DAY) {
                return Ok(());
            }
            *last = Some(now);
        }
        let cutoff = earlier(now, REMEMBER);
        for alert in self
            .store
            .one_off_alerts(Window::new(Timestamp::MIN, cutoff))?
        {
            self.store.delete_one_off_alert(&alert.id)?;
        }
        self.store.prune_alert_states(cutoff)?;
        Ok(())
    }
}

fn alert_item(
    id: String,
    fire_at: Timestamp,
    calendar: &Calendar,
    occurrence: &Occurrence,
    event: &Event,
    is_snooze: bool,
) -> AlertItem {
    AlertItem {
        id,
        fire_at,
        event_id: occurrence.event_id.clone(),
        key: occurrence.key.clone(),
        calendar_id: calendar.id.clone(),
        calendar_name: calendar.name.clone(),
        calendar_color: calendar.color.clone(),
        title: event.title.clone(),
        location: event.location.clone(),
        start: occurrence.start,
        end: occurrence.end,
        all_day: occurrence.all_day,
        conference_url: conference_url(event).map(str::to_string),
        is_snooze,
    }
}

/// When an occurrence is over as far as its alerts are concerned.
pub(super) fn ends_at(occurrence: &Occurrence) -> Timestamp {
    if occurrence.end > occurrence.start {
        occurrence.end
    } else {
        later(occurrence.start, INSTANT_EVENT)
    }
}

fn check_alert_id(id: &str) -> Result<()> {
    if id.is_empty() {
        return Err(Error::InvalidData("alert ID cannot be empty".to_string()));
    }
    Ok(())
}

pub(super) fn later(time: Timestamp, by: SignedDuration) -> Timestamp {
    time.checked_add(by).unwrap_or(Timestamp::MAX)
}

pub(super) fn earlier(time: Timestamp, by: SignedDuration) -> Timestamp {
    time.checked_sub(by).unwrap_or(Timestamp::MIN)
}
