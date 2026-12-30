//! Tracking expected alerts so overdue alerts fire only when previously anticipated.
//!
//! After every change, upcoming alerts are precomputed and recorded ([`Core::note_alerts`]).
//! [`Engine::pending_alerts`](super::Engine::pending_alerts) only fires an overdue alert if it
//! was previously recorded for that exact fire time. Newly imported feeds or events moved into
//! the past stay silent, while alerts missed while Daze was closed still fire.
//!
//! Because computed alert times are compared directly, this works identically regardless of
//! whether an alert came from the event, its series, a rule, or a default, and regardless of
//! calendar source.

use std::collections::{HashMap, HashSet};

use jiff::{SignedDuration, Timestamp};

use super::events::with_series_alerts;
use super::{ChangeSet, Core, INSTANT_EVENT, alerts, kind, lock};
use crate::alerts::plan;
use crate::error::Result;
use crate::model::{CalendarId, Window};
use crate::store::{KnownAlerts, KnownSpan};

/// Lookahead horizon for recording expected alerts. Alerts beyond the last recorded horizon
/// count as expected (after a month offline, firing an extra alert is preferable to missing one).
const AHEAD: SignedDuration = SignedDuration::from_hours(30 * 24);

/// Refresh threshold for re-recording expected alerts when no calendar edits occur.
const REFILL: SignedDuration = SignedDuration::from_hours(15 * 24);

/// Until when alerts are noted. `None` when the last attempt failed.
#[derive(Default)]
pub(super) struct Noted {
    until: Option<Timestamp>,
}

impl KnownAlerts {
    /// Whether an alert that is over was expected. `alert` is its ID without the key.
    pub(super) fn expected(&self, calendar: &CalendarId, alert: &str, fire_at: Timestamp) -> bool {
        // In any calendar, because an event can move between them.
        self.alerts
            .values()
            .filter_map(|alerts| alerts.get(alert))
            .any(|times| times.contains(&fire_at))
            || self
                .spans
                .get(calendar)
                .is_some_and(|span| fire_at >= span.until)
    }

    /// Whether the alert is only at another time because the device's zone changed.
    fn follows_zone(&self, calendar: &CalendarId, alert: &str, zone: &str) -> bool {
        self.spans
            .get(calendar)
            .is_some_and(|span| span.zone != zone)
            && self
                .alerts
                .get(calendar)
                .is_some_and(|alerts| alerts.contains_key(alert))
    }
}

impl Core {
    /// Notes what a change did to the alerts, then tells the app about it. The change is made
    /// whether or not this works, so a failure is made up for later.
    pub(super) fn announce(&self, changes: ChangeSet) {
        if changes.calendars || changes.events || changes.alerts {
            self.try_note_alerts();
        }
        if changes.calendars || changes.events {
            self.mirroring.wake();
        }
        self.notifier.notify(changes);
    }

    /// Notes alerts again if it failed the last time or they are running out.
    pub(super) fn keep_alerts_noted(&self, now: Timestamp) {
        let until = lock(&self.noted).until;
        if until.is_none_or(|until| now.duration_until(until) < REFILL) {
            self.try_note_alerts();
        }
    }

    pub(super) fn try_note_alerts(&self) {
        if let Err(error) = self.note_alerts() {
            log::warn!("couldn't note the coming alerts: {}", kind(&error));
        }
    }

    fn note_alerts(&self) -> Result<()> {
        // Hold throughout so a stale snapshot cannot overwrite a newer one.
        let mut noted = lock(&self.noted);
        noted.until = None;
        let now = (self.clock)();
        let until = alerts::later(now, AHEAD);
        let known = self.store.known_alerts()?;
        let calendars = self.calendars()?;
        let zone = self.device().name;
        // Without the ID key: it can be out of reach, and will be replaced one day.
        let settings = self.planning_with(Vec::new())?;
        let copies = self.copies(&calendars)?;
        let mut expected: HashMap<CalendarId, HashSet<(String, Timestamp)>> = calendars
            .iter()
            .map(|calendar| (calendar.id.clone(), HashSet::new()))
            .collect();
        let window = Window::new(
            alerts::earlier(now, INSTANT_EVENT),
            alerts::later(until, alerts::ALERT_REACH),
        );
        let unread = self.each_occurrence(
            &calendars,
            window,
            &mut |calendar, occurrence, event, series| {
                if alerts::ends_at(occurrence) <= now || copies.is_copy(event, series) {
                    return;
                }
                let event = with_series_alerts(event, series);
                // An event that can't be planned is reported when its alerts are asked for.
                let planned = plan(&event, occurrence, &settings.context(calendar));
                for alert in planned.unwrap_or_default() {
                    let is_expected = alert.fire_at < until
                        && (alert.fire_at >= now
                            || known.expected(&calendar.id, &alert.id, alert.fire_at)
                            || known.follows_zone(&calendar.id, &alert.id, &zone));
                    if is_expected && let Some(alerts) = expected.get_mut(&calendar.id) {
                        alerts.insert((alert.id, alert.fire_at));
                    }
                }
            },
        )?;
        // What couldn't be read isn't gone. The same goes for calendars that aren't available,
        // which aren't among `calendars`.
        expected.retain(|id, _| !unread.contains(id));
        self.store
            .set_known_alerts(&expected, &KnownSpan { until, zone })?;
        if unread.is_empty() {
            noted.until = Some(until);
        }
        Ok(())
    }
}
