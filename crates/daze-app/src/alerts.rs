//! Synced alert tracking and publishing.
//!
//! Account devices derive identical alert IDs so deliveries and dismissals deduplicate
//! across devices. While in an account, handled state lives in `daze_sync::handled` rather
//! than the engine's local table; state is migrated in on join and back out on leave so
//! in-progress events do not re-alert.

use std::collections::{HashMap, HashSet};

use daze_core::engine::shared::AlertedOccurrence;
use daze_core::engine::{AlertItem, ChangeSet, DueAlert};
use daze_core::model::{CalendarId, EventId, OccurrenceKey, SourceKind};
use daze_core::provider::ICloudProvider;
use daze_core::store::{AlertState, OneOffAlert, StoreTransaction};
use daze_sync::{
    AlertContent, AlertIds, AlertTime, AlertTiming, AlertToSend, AlertedEvent, FormerAlert, alerts,
    handled,
};
use jiff::Timestamp;
use sha2::{Digest, Sha256};

use crate::driver::Core;
use crate::error::Result;
use crate::keys::Keys;
use crate::state::{TransactionState, key, space, write};

/// Publish lookahead window in days. The server accepts up to 91 days; the remainder
/// provides buffer for an offline Mac or unopened iPhone.
const PUBLISH_AHEAD_DAYS: i64 = 60;
const DAY_SECONDS: i64 = 24 * 60 * 60;
/// Grace window for publishing alerts that became due shortly before upload. Older
/// overdue alerts were either already shown locally or are stale (such as in-progress
/// events during initial account setup).
const LATE_SECONDS: i64 = 10 * 60;

/// Cap for the in-memory `recent` alert cache (a few days of alerts is a few hundred).
const MOST_REMEMBERED: usize = 10_000;

/// Key-independent metadata identifying a recently listed alert.
#[derive(Clone)]
pub(crate) struct Known {
    /// `None` for alerts imported before joining whose event could not be matched.
    event: Option<AlertedEvent>,
    send_at: i64,
}

/// Last published alert snapshot for one calendar: `(send_at, content_hash)` pairs.
pub(crate) type Fingerprints = Vec<(i64, String)>;

/// Planned alerts across all currently readable calendars.
pub(crate) struct Planned {
    /// Keyed by stable calendar key; includes readable calendars with zero alerts.
    pub by_key: HashMap<String, Vec<AlertToSend>>,
    pub through: i64,
    pub keys: Keys,
}

fn time_of(
    start: Timestamp,
    end: Timestamp,
    all_day: Option<daze_core::model::AllDaySpan>,
) -> AlertTime {
    match all_day {
        Some(days) => AlertTime::AllDay {
            start: days.start,
            end: days.end,
        },
        None => AlertTime::Timed {
            start: start.as_second(),
            end: end.as_second(),
        },
    }
}

fn from_seconds(seconds: i64) -> Timestamp {
    Timestamp::from_second(seconds).unwrap_or(Timestamp::MAX)
}

/// Builds an `AlertedEvent` using the calendar's stable key (falling back to its local ID).
fn event_of(alert: &DueAlert, keys: &Keys) -> AlertedEvent {
    let calendar = &alert.item.calendar_id;
    AlertedEvent {
        calendar: keys.of(calendar).unwrap_or(&calendar.0).clone(),
        uid: alert.uid.clone(),
        occurrence: alert.item.key.to_string(),
        timing: match alert.spec {
            Some(spec) => AlertTiming::Planned(spec),
            None => AlertTiming::Snoozed {
                until: alert.item.fire_at.as_second(),
            },
        },
    }
}

pub(crate) fn fingerprints(alerts: &[AlertToSend]) -> Fingerprints {
    let mut prints: Fingerprints = alerts
        .iter()
        .map(|alert| {
            // Local-only comparison; if format changes in a future version, each calendar
            // simply re-publishes once harmlessly.
            let hash = Sha256::digest(format!("{alert:?}"));
            let text = hash[..12].iter().map(|byte| format!("{byte:02x}"));
            (alert.send_at, text.collect())
        })
        .collect();
    prints.sort();
    prints
}

/// Returns true if publishing `now_planned` would add or remove any future alert
/// relative to `published`.
pub(crate) fn differ(published: &Fingerprints, now_planned: &Fingerprints, now: i64) -> bool {
    let there: HashSet<_> = published.iter().collect();
    let wanted: HashSet<_> = now_planned.iter().collect();
    // Alerts already at or past their fire time remain on the server regardless of plan.
    now_planned.iter().any(|alert| !there.contains(alert))
        || published
            .iter()
            .any(|alert| alert.0 > now && !wanted.contains(alert))
}

impl Core {
    /// See [`daze_core::Engine::pending_alerts`].
    pub fn pending_alerts(
        &self,
        ids: &AlertIds,
        from: Timestamp,
        to: Timestamp,
        limit: usize,
    ) -> Result<Vec<AlertItem>> {
        let keys = self.keys()?;
        let one_offs = self.one_offs(ids, &keys)?;
        let due = self.engine.alerts_under(ids.key(), from, to, &one_offs)?;
        let mut items = Vec::new();
        self.within(|_, state| {
            let mut recent = self.recent.lock();
            for alert in due.alerts {
                let Ok(id) = alert.item.id.parse() else {
                    continue;
                };
                let send_at = alert.item.fire_at.as_second();
                let event = Some(event_of(&alert, &keys));
                if recent.len() > MOST_REMEMBERED {
                    recent.clear();
                }
                recent.insert(alert.item.id.clone(), Known { event, send_at });
                if handled::get(state, id, send_at)?.is_none() {
                    items.push(alert.item);
                }
            }
            Ok(())
        })?;
        items.truncate(limit);
        Ok(items)
    }

    /// Collects all active snoozed alerts from local and synced sources under current IDs.
    fn one_offs(&self, ids: &AlertIds, keys: &Keys) -> Result<Vec<OneOffAlert>> {
        let now = self.engine.now();
        let far = from_seconds(now.as_second().saturating_add(400 * DAY_SECONDS));
        let mut all = Vec::new();
        for mut alert in self.engine.one_off_alerts(far)? {
            // Orphaned snoozes retain their ID and are filtered out during alert planning.
            if let Ok(occurrence) = self.engine.alerted_occurrence(&alert.event_id, &alert.key) {
                let event = snoozed(&occurrence, keys, alert.fire_at.as_second());
                if let Some(id) = ids.id(&event) {
                    alert.id = id.to_string();
                }
            }
            all.push(alert);
        }
        let theirs = self.within(|_, state| alerts::one_offs(state, now.as_second()))?;
        for alert in theirs {
            let Some(event) = alert.content.event else {
                continue;
            };
            let Ok(key) = event.occurrence.parse::<OccurrenceKey>() else {
                continue;
            };
            for id in keys.ids(&event.calendar) {
                let Some(calendar) = keys.calendar(id) else {
                    continue;
                };
                if let Some(event_id) = self.engine.event_with_uid(calendar, &event.uid)? {
                    all.push(OneOffAlert {
                        id: alert.id.to_string(),
                        event_id,
                        key: key.clone(),
                        fire_at: from_seconds(alert.send_at),
                    });
                }
            }
        }
        Ok(all)
    }

    /// Resolves metadata for an alert ID from the recent cache, persisted handled table
    /// (including pre-rotation IDs), or a fresh 24-hour alert scan.
    fn recall(&self, ids: &AlertIds, id: &str) -> Result<Option<Known>> {
        if let Some(known) = self.recent.lock().get(id) {
            return Ok(Some(known.clone()));
        }
        if let Ok(id) = id.parse()
            && let Some(alert) = self.within(|_, state| handled::find(state, id))?
        {
            return Ok(Some(Known {
                event: alert.event,
                send_at: alert.send_at,
            }));
        }
        let now = self.engine.now();
        let soon = from_seconds(now.as_second() + DAY_SECONDS);
        self.pending_alerts(ids, now, soon, 0)?;
        Ok(self.recent.lock().get(id).cloned())
    }

    pub fn mark_alert_delivered(&self, ids: &AlertIds, id: &str) -> Result<bool> {
        let (Some(known), Ok(alert)) = (self.recall(ids, id)?, id.parse()) else {
            return Ok(self.engine.mark_alert_delivered(id)?);
        };
        let now = self.engine.now().as_second();
        self.within(|_, state| {
            if handled::get(state, alert, known.send_at)?.is_some() {
                return Ok(false);
            }
            handled::delivered(state, alert, known.send_at, known.event.as_ref(), now)?;
            Ok(true)
        })
    }

    pub fn dismiss_alert(&self, ids: &AlertIds, id: &str) -> Result<()> {
        let (Some(known), Ok(alert)) = (self.recall(ids, id)?, id.parse()) else {
            return Ok(self.engine.dismiss_alert(id)?);
        };
        let now = self.engine.now().as_second();
        let is_news = self.within(|_, state| {
            let before = handled::get(state, alert, known.send_at)?;
            if before.is_some_and(|alert| alert.dismissed_at.is_some()) {
                return Ok(false);
            }
            alerts::dismiss(state, alert, known.send_at, known.event.as_ref(), now)?;
            Ok(true)
        })?;
        if is_news {
            self.engine.report(ChangeSet::ALERTS);
        }
        Ok(())
    }

    pub fn alerted_event(
        &self,
        ids: &AlertIds,
        id: &str,
    ) -> Result<Option<(EventId, OccurrenceKey)>> {
        let known = self.recall(ids, id)?;
        let Some(event) = known.and_then(|known| known.event) else {
            return Ok(None);
        };
        let Ok(key) = event.occurrence.parse::<OccurrenceKey>() else {
            return Ok(None);
        };
        let keys = self.keys()?;
        for calendar in keys.ids(&event.calendar) {
            let Some(calendar) = keys.calendar(calendar) else {
                continue;
            };
            if let Some(event_id) = self.engine.event_with_uid(calendar, &event.uid)?
                && let Ok(at) = self.engine.alerted_occurrence(&event_id, &key)
            {
                return Ok(Some((at.event_id, at.key)));
            }
        }
        Ok(None)
    }

    pub fn snooze_alert(
        &self,
        ids: &AlertIds,
        id: &str,
        event_id: &EventId,
        key: &OccurrenceKey,
        until: Timestamp,
    ) -> Result<()> {
        let occurrence = self.engine.alerted_occurrence(event_id, key)?;
        let known = self.recall(ids, id)?;
        let shown = known.and_then(|known| Some((id.parse().ok()?, known.send_at)));
        // Truncate to whole seconds so all devices compute the same snoozed alert ID.
        let until = until.as_second();
        let keys = self.keys()?;
        let event = snoozed(&occurrence, &keys, until);
        let new_id = ids.id(&event);
        let content = AlertContent {
            title: occurrence.title.clone(),
            location: occurrence.location.clone(),
            time: time_of(occurrence.start, occurrence.end, occurrence.all_day),
            event: Some(event),
            call: occurrence.conference_url.clone(),
        };
        let ends_at = occurrence.ends_at.as_second();
        let now = self.engine.now().as_second();
        let is_shared = is_shared(&keys, &occurrence.calendar_id, &occurrence.uid);
        self.engine.transaction(|tx| {
            let state = TransactionState(tx);
            let one_off = OneOffAlert {
                id: match &new_id {
                    Some(id) => id.to_string(),
                    None => format!("{id}/{until}"),
                },
                event_id: occurrence.event_id.clone(),
                key: occurrence.key.clone(),
                fire_at: from_seconds(until),
            };
            tx.upsert_one_off_alert(&one_off)?;
            if is_shared {
                self.client
                    .snooze(&state, shown, &content, until, ends_at)?;
            } else if let Some((id, send_at)) = shown {
                alerts::dismiss(&state, id, send_at, content.event.as_ref(), now)?;
            }
            Ok::<_, crate::Error>(((), ChangeSet::ALERTS))
        })
    }

    // ----- Publishing -----

    /// Plans upcoming alerts for every currently readable calendar.
    pub fn plan_all(&self) -> Result<Planned> {
        let ids = self.require_ids()?;
        let now = self.engine.now().as_second();
        // Snap horizon to end-of-day UTC so all devices agree and minute ticks do not re-publish.
        let through = (now.div_euclid(DAY_SECONDS) + PUBLISH_AHEAD_DAYS + 1) * DAY_SECONDS - 1;
        let due = self.engine.alerts_under(
            ids.key(),
            from_seconds(now),
            from_seconds(through + 1),
            &[],
        )?;
        let keys = self.keys()?;
        let mut by_key: HashMap<String, Vec<AlertToSend>> = HashMap::new();
        for (key, calendars) in keys.iter() {
            let can_be_read = |id: &CalendarId| {
                !due.unread.contains(id)
                    && keys
                        .calendar(id)
                        .is_some_and(|calendar| self.engine.is_available(calendar))
            };
            if calendars.iter().all(can_be_read) {
                by_key.insert(key.clone(), Vec::new());
            }
        }
        self.within(|_, state| {
            for alert in due.alerts {
                let item = &alert.item;
                let send_at = item.fire_at.as_second();
                let (Some(spec), Some(key)) = (alert.spec, keys.of(&item.calendar_id)) else {
                    continue;
                };
                if !is_shared(&keys, &item.calendar_id, &alert.uid) {
                    continue;
                }
                if send_at <= now {
                    let Ok(id) = item.id.parse() else { continue };
                    let handled = handled::get(state, id, send_at)?;
                    if send_at < now - LATE_SECONDS
                        || handled.is_some_and(|alert| alert.dismissed_at.is_some())
                    {
                        continue;
                    }
                }
                if let Some(alerts) = by_key.get_mut(key) {
                    alerts.push(AlertToSend {
                        uid: alert.uid.clone(),
                        occurrence: item.key.to_string(),
                        spec,
                        title: item.title.clone(),
                        location: item.location.clone(),
                        call: item.conference_url.clone(),
                        time: time_of(item.start, item.end, item.all_day),
                        send_at,
                        ends_at: alert.ends_at.as_second(),
                    });
                }
            }
            Ok(())
        })?;
        Ok(Planned {
            by_key,
            through,
            keys,
        })
    }

    // ----- Joining and leaving -----

    /// Enables synced membership and migrates local alert state to account-derived IDs.
    pub fn begin_membership(&self) -> Result<()> {
        let ids = self.client.alert_ids()?;
        let now = self.engine.now();
        let far = from_seconds(now.as_second() + PUBLISH_AHEAD_DAYS * DAY_SECONDS);
        // Compute outside the transaction because alert planning manages its own DB access.
        let own_key = self.engine.own_alert_key()?;
        let planned = self.engine.alerts_under(&own_key, now, far, &[])?.alerts;
        let keys = self.keys()?;
        let candidates: Vec<AlertedEvent> =
            planned.iter().map(|alert| event_of(alert, &keys)).collect();
        let times: HashMap<&str, i64> = planned
            .iter()
            .map(|alert| (alert.item.id.as_str(), alert.item.fire_at.as_second()))
            .collect();
        let mut snoozes = Vec::new();
        for alert in self.engine.one_off_alerts(far)? {
            if alert.fire_at > now
                && let Ok(at) = self.engine.alerted_occurrence(&alert.event_id, &alert.key)
            {
                snoozes.push((alert.fire_at.as_second(), at));
            }
        }
        self.engine.transaction(|tx| {
            let state = TransactionState(tx);
            write(tx, space::APP, key::ON, &true)?;
            write(tx, space::APP, key::JOINING, &true)?;
            tx.clear_marks()?;
            let former: Vec<FormerAlert> = tx
                .alert_states()?
                .into_iter()
                .filter_map(|(id, alert)| {
                    Some(FormerAlert {
                        send_at: *times.get(id.as_str())?,
                        delivered_at: alert.fired_at.map(Timestamp::as_second),
                        dismissed_at: alert.dismissed_at.map(Timestamp::as_second),
                        id,
                    })
                })
                .collect();
            self.client
                .import_handled(&state, &own_key, &former, candidates)?;
            for (until, occurrence) in &snoozes {
                if !is_shared(&keys, &occurrence.calendar_id, &occurrence.uid) {
                    continue;
                }
                let event = snoozed(occurrence, &keys, *until);
                let content = AlertContent {
                    title: occurrence.title.clone(),
                    location: occurrence.location.clone(),
                    time: time_of(occurrence.start, occurrence.end, occurrence.all_day),
                    event: Some(event),
                    call: occurrence.conference_url.clone(),
                };
                let ends_at = occurrence.ends_at.as_second();
                self.client
                    .snooze(&state, None, &content, *until, ends_at)?;
            }
            Ok::<_, crate::Error>(((), ChangeSet::ALERTS))
        })?;
        *self.ids.lock() = Some(ids);
        self.recent.lock().clear();
        Ok(())
    }

    /// Migrates synced alert state back to the engine before leaving the account.
    /// Idempotent and safe if the subsequent leave call fails.
    pub fn hand_back_alerts(&self) -> Result<()> {
        let Some(ids) = self.alert_ids()? else {
            return Ok(());
        };
        let own_key = self.engine.own_alert_key()?;
        let mut one_offs = self.one_offs(&ids, &self.keys()?)?;
        let mut seen = HashSet::new();
        one_offs.retain(|alert| seen.insert(alert.id.clone()));
        let now = self.engine.now();
        let far = from_seconds(now.as_second() + PUBLISH_AHEAD_DAYS * DAY_SECONDS);
        let planned = self.engine.alerts_under(&own_key, now, far, &[])?.alerts;
        let times: HashMap<String, i64> = planned
            .into_iter()
            .map(|alert| (alert.item.id, alert.item.fire_at.as_second()))
            .collect();
        self.engine.transaction(|tx| {
            tx.replace_one_off_alerts(&one_offs)?;
            for alert in handled::all(&TransactionState(tx))? {
                let Some(event) = &alert.event else { continue };
                let id = match (event.timing, event.occurrence.parse()) {
                    (AlertTiming::Planned(spec), Ok(key)) => {
                        daze_core::alerts::alert_id(&own_key, &event.uid, &key, spec)
                    }
                    _ => match ids.id(event) {
                        Some(id) => id.to_string(),
                        None => continue,
                    },
                };
                // Engine alert state is keyed without send_at; skip alerts that shifted time.
                if times.get(&id).is_some_and(|at| *at != alert.send_at) {
                    continue;
                }
                let state = AlertState {
                    fired_at: alert.delivered_at.map(from_seconds),
                    dismissed_at: alert.dismissed_at.map(from_seconds),
                };
                tx.add_alert_state(&id, state)?;
            }
            Ok::<_, crate::Error>(((), ChangeSet::default()))
        })
    }

    pub fn keys(&self) -> Result<Keys> {
        Ok(self
            .engine
            .transaction(|tx: &StoreTransaction| -> daze_core::Result<_> {
                Ok((Keys::load(&self.engine, tx)?, ChangeSet::default()))
            })?)
    }
}

fn snoozed(occurrence: &AlertedOccurrence, keys: &Keys, until: i64) -> AlertedEvent {
    let calendar = &occurrence.calendar_id;
    AlertedEvent {
        calendar: keys.of(calendar).unwrap_or(&calendar.0).clone(),
        uid: occurrence.uid.clone(),
        occurrence: occurrence.key.to_string(),
        timing: AlertTiming::Snoozed { until },
    }
}

/// Returns true if other devices can identify this event. Newly created iCloud events
/// without an external UID are local-only until EventKit assigns one.
fn is_shared(keys: &Keys, calendar: &CalendarId, uid: &str) -> bool {
    let source = keys.calendar(calendar).map(|calendar| calendar.source);
    source.is_some() && !(source == Some(SourceKind::ICloud) && ICloudProvider::is_only_here(uid))
}
