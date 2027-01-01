//! Full-series iCloud event loading and adoption for cross-calendar moves.
//!
//! EventKit creates a recurring series from its rule alone; modified and deleted occurrences
//! are applied afterward one by one on the created series.

use std::collections::{BTreeMap, HashMap, HashSet};

use jiff::tz::TimeZone;

use super::identity::EventName;
use super::read::{Found, key_instant};
use super::write::{content_changes, edit, time_change};
use super::{EARLIEST, GUEST_HORIZON, ICloudProvider, LATEST, LONGEST_SPAN, WEEK, located, window};
use crate::error::{Error, Result};
use crate::model::{Calendar, EventAlerts, EventId, OccurrenceKey, OverrideOf, Window};
use crate::moving::Arrival;
use crate::platform::{SystemChange, SystemRemoval, SystemSpan};
use crate::provider::{Everything, Located, SaveRequest, WriteContext, stored};
use crate::store::{EventMove, LiveAlerts};

/// Padding around occurrence keys when fetching newly created EventKit occurrences.
const NEARBY: i64 = 9 * WEEK;

fn within_reason(from: i64, to: i64) -> Result<Window> {
    window(from.clamp(EARLIEST, LATEST), to.clamp(EARLIEST, LATEST))
}

impl ICloudProvider {
    /// See [`CalendarProvider::complete`](crate::provider::CalendarProvider::complete). Scans
    /// up to [`GUEST_HORIZON`] ahead because EventKit provides no direct list of overrides.
    pub(super) fn complete_series(
        &self,
        of: &Located,
        context: &WriteContext<'_>,
    ) -> Result<Located> {
        let Some(series) = &of.series else {
            return Ok(of.clone());
        };
        let zone = context.device_zone;
        let gone = || Error::NotFound(format!("event {}", series.id));
        let found = self.target(of, zone)?;
        let first = self.first(&found)?.ok_or_else(gone)?;
        let start = first.reference.occurrence_date.min(of.occurrence.start);
        let end = context.now.max(of.occurrence.start);
        let window = within_reason(
            start.as_second() - 53 * WEEK,
            end.as_second() + GUEST_HORIZON,
        )?;
        let all = self.fetch(window, Some(&found.name.calendar), zone)?;
        let name = found.name.series();
        let group: Vec<&Found> = all.iter().filter(|one| one.name.series() == name).collect();
        if group.is_empty() {
            return Err(gone());
        }
        let whole = self.whole(&group, window, zone)?.ok_or_else(gone)?;
        let mut event = whole.event;
        // Preserve the alerts associated with the located series.
        event.alerts = series.alerts.clone();
        let mut overrides = whole.overrides;
        // EventKit is unaware of Daze's custom alerts, so per-occurrence alerts do not detach occurrences.
        let alerts = self.store.live_alerts()?.remove(&name.uid);
        for (key, specs) in alerts.iter().flat_map(|alerts| &alerts.one) {
            let regular = group
                .iter()
                .find(|one| !one.is_detached && one.key() == key);
            if let Some(regular) = regular {
                let mut row = regular.placed.event.clone();
                row.id = EventName {
                    key: Some(key.clone()),
                    ..name.clone()
                }
                .id();
                row.alerts = EventAlerts::Custom(specs.clone());
                row.recurrence = None;
                row.override_of = Some(OverrideOf {
                    series_id: event.id.clone(),
                    key: key.clone(),
                });
                overrides.push(row);
            }
        }
        Ok(Located {
            series: Some(event),
            overrides,
            ..of.clone()
        })
    }

    pub(super) fn all_events(
        &self,
        calendar: &Calendar,
        fully: bool,
        context: &WriteContext<'_>,
    ) -> Result<Everything> {
        let now = context.now.as_second();
        let window = if fully {
            window(EARLIEST, LATEST)?
        } else {
            within_reason(now - LONGEST_SPAN, now + LONGEST_SPAN)?
        };
        let zone = context.device_zone;
        let (found, unreadable) = self.fetch_counting(window, Some(&calendar.id), zone)?;
        let mut events: BTreeMap<EventId, &Found> = BTreeMap::new();
        // Prefer the next upcoming non-detached occurrence as the representative, else the most recent one.
        let rank = |one: &Found| {
            let start = one.reference.start.as_second();
            let is_over = start < now;
            let distance = if is_over { now - start } else { start - now };
            (one.is_detached, is_over, distance)
        };
        for one in &found {
            let best = events.entry(one.name.series().id()).or_insert(one);
            if rank(one) < rank(best) {
                *best = one;
            }
        }
        Ok(Everything {
            events: events.into_values().map(located).collect(),
            unreadable,
        })
    }

    pub(super) fn take_in(
        &self,
        calendar: &Calendar,
        arrival: &Arrival,
        context: &WriteContext<'_>,
    ) -> Result<EventId> {
        let zone = context.device_zone;
        let event = &arrival.whole.event;
        if let Some(recurrence) = &event.recurrence {
            let is_plain = recurrence.rules.len() == 1
                && recurrence.exclusion_rules.is_empty()
                && recurrence.extra_dates.is_empty();
            if !is_plain || stored::with_first_match(event, zone)?.time != event.time {
                return Err(Error::InvalidRecurrence(
                    "iCloud calendars do not support this repeat rule".to_string(),
                ));
            }
        }
        let id = self.write(&SaveRequest {
            calendar,
            event,
            target: None,
            move_to: None,
            context: *context,
        })?;
        self.forget();
        let name = EventName::parse(&id).ok_or_else(|| Error::NotFound(format!("event {id}")))?;
        let result = self
            .fit_occurrences(calendar, &name, arrival, zone)
            .and_then(|()| match arrival.from.clone() {
                Some(from) => self.store.add_move(&EventMove {
                    from,
                    calendar: calendar.id.clone(),
                    uid: name.uid.clone(),
                }),
                None => Ok(()),
            });
        if let Err(error) = result {
            // Roll back partial series creation; the original event is still intact.
            if let Err(error) = self.take_back(&name) {
                log::warn!("left incomplete iCloud event behind: {error}");
            }
            return Err(error);
        }
        if let Some((old, _)) = arrival.renamed.first() {
            self.store.rename_one_off_alerts(old, &id)?;
        }
        Ok(id)
    }

    /// Applies modified occurrences, exclusions, and per-occurrence alerts to a newly created iCloud series.
    fn fit_occurrences(
        &self,
        calendar: &Calendar,
        name: &EventName,
        arrival: &Arrival,
        zone: &TimeZone,
    ) -> Result<()> {
        let whole = &arrival.whole;
        let Some(recurrence) = &whole.event.recurrence else {
            return Ok(());
        };
        let changed = whole
            .overrides
            .iter()
            .filter_map(|row| Some((&row.override_of.as_ref()?.key, row)));
        let changed: BTreeMap<&OccurrenceKey, _> = changed.collect();
        let excluded: HashSet<&OccurrenceKey> = recurrence.excluded_dates.iter().collect();
        let mut times = Vec::new();
        for key in changed.keys().chain(&excluded) {
            times.push(key_instant(key, zone)?.as_second());
        }
        let (Some(from), Some(to)) = (times.iter().min(), times.iter().max()) else {
            return Ok(());
        };
        let window = within_reason(from - NEARBY, to + NEARBY)?;
        let found = self.fetch(window, Some(&name.calendar), zone)?;
        let regular: HashMap<&OccurrenceKey, &Found> = found
            .iter()
            .filter(|one| one.name.uid == name.uid && !one.is_detached)
            .map(|one| (one.key(), one))
            .collect();

        let mut edits = Vec::new();
        let mut own = Vec::new();
        for (key, row) in &changed {
            let at = regular.get(*key).ok_or_else(|| {
                Error::InvalidRecurrence(
                    "modified occurrence does not match the iCloud series".to_string(),
                )
            })?;
            let mut changes = content_changes(&at.placed.event, row);
            if !calendar.capabilities.availability {
                changes.retain(|change| !matches!(change, SystemChange::IsFree(_)));
            }
            if row.time != *at.time() {
                changes.push(time_change(&row.time, zone)?);
            }
            if !changes.is_empty() {
                edits.push(edit(at, SystemSpan::ThisEvent, changes));
            }
            if let EventAlerts::Custom(specs) = &row.alerts
                && row.alerts != whole.event.alerts
            {
                own.push(((*key).clone(), specs.clone()));
            }
        }
        // Exclusions whose occurrences were not generated require no removal.
        let removals: Vec<SystemRemoval> = excluded
            .iter()
            .filter(|key| !changed.contains_key(**key))
            .filter_map(|key| regular.get(*key))
            .map(|at| SystemRemoval {
                target: at.reference.clone(),
                span: SystemSpan::ThisEvent,
            })
            .collect();
        let system = self.system()?;
        if !edits.is_empty() {
            system.save(&edits)?;
        }
        if !removals.is_empty() {
            system.remove(&removals)?;
        }
        if !own.is_empty() {
            let mut alerts = LiveAlerts {
                one: own,
                ..LiveAlerts::default()
            };
            if let EventAlerts::Custom(specs) = &whole.event.alerts {
                alerts.all = Some(specs.clone());
            }
            self.set_alerts(&name.uid, &alerts)?;
        }
        Ok(())
    }

    fn take_back(&self, name: &EventName) -> Result<()> {
        self.forget();
        for first in self.namesakes(name)? {
            let removals =
                self.plan_delete(&located(&first), &first, crate::recur::EditScope::AllEvents)?;
            self.system()?.remove(&removals)?;
            self.forget();
        }
        self.forget_if_gone(&name.uid)
    }
}
