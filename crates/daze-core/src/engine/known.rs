//! Which alerts may still be shown once their time has passed.
//!
//! An alert is due only if Daze expected it before its time came. After every change the
//! alerts of the coming weeks are worked out and noted ([`Core::note_alerts`]), and
//! [`Engine::pending_alerts`](super::Engine::pending_alerts) lists a past alert only if it was
//! noted for exactly that time. So a feed full of events that are under way stays silent, and
//! so does an event moved to a time whose alert is over, while an alert that came due while
//! Daze wasn't running is still shown.
//!
//! What is compared is the result, not the event, so it makes no difference whether an alert
//! time came from the event, its series, a rule or a default, nor which source has the event.

use std::collections::{HashMap, HashSet};

use jiff::{SignedDuration, Timestamp};

use super::events::with_series_alerts;
use super::{ChangeSet, Core, INSTANT_EVENT, alerts, kind, lock};
use crate::alerts::plan;
use crate::error::Result;
use crate::model::{CalendarId, Window};
use crate::store::{KnownAlerts, KnownSpan};

/// How far ahead alerts are noted. One that is further away than this when it was last looked
/// at counts as known: after an absence of more than a month, an alert too many is better
/// than one too few.
const AHEAD: SignedDuration = SignedDuration::from_hours(30 * 24);

/// Without any change, alerts are noted again when less than this is left.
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
        // Held throughout, so that an older look at the events can't replace a newer one.
        let mut noted = lock(&self.noted);
        noted.until = None;
        let now = (self.clock)();
        let until = alerts::later(now, AHEAD);
        let known = self.store.known_alerts()?;
        let calendars = self.calendars()?;
        let zone = self.device().name;
        // Without the ID key: it can be out of reach, and will be replaced one day.
        let settings = self.planning_with(Vec::new())?;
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
                if alerts::ends_at(occurrence) <= now {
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
