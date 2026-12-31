//! Reconstructs complete iCloud events for mirroring and moving from EventKit occurrences.

use std::collections::{BTreeMap, HashSet};

use jiff::tz::TimeZone;

use super::ICloudProvider;
use super::read::Found;
use crate::error::Result;
use crate::mirroring::copies::Source;
use crate::model::{CalendarId, OccurrenceKey, Window};
use crate::recur;

/// Events reconstructed from an iCloud calendar.
#[derive(Debug, Default)]
pub(crate) struct WholeEvents {
    pub events: Vec<Source>,
    /// UIDs of events present in the calendar that could not be uniquely identified or reconstructed.
    pub unread: HashSet<String>,
}

impl ICloudProvider {
    /// Returns every event with an occurrence overlapping `window`. Each series uses its first
    /// occurrence's start time and is reconciled against EventKit's occurrences in `window`:
    /// missing occurrences become exclusions, extra occurrences become RDATEs, and detached
    /// occurrences become overrides.
    ///
    /// Events without an iCloud-assigned identifier are skipped because they exist only on this
    /// device.
    pub(crate) fn whole_events(
        &self,
        calendar: &CalendarId,
        window: Window,
        zone: &TimeZone,
    ) -> Result<WholeEvents> {
        let found = self.span(window, zone)?;
        let mut whole = WholeEvents::default();
        let mut groups: BTreeMap<String, Vec<&Found>> = BTreeMap::new();
        for one in found.iter() {
            let at = &one.placed.occurrence;
            let uid = &one.placed.event.uid;
            if one.name.calendar != *calendar
                || !window.overlaps(at.start, at.end)
                || Self::is_only_here(uid)
            {
                continue;
            }
            groups.entry(uid.clone()).or_default().push(one);
        }
        for (uid, group) in groups {
            let events: HashSet<_> = group.iter().map(|one| one.name.series().id()).collect();
            if events.len() > 1 {
                whole.unread.insert(uid);
                continue;
            }
            match self.whole(&group, window, zone) {
                Ok(Some(event)) => whole.events.push(event),
                Ok(None) => {
                    whole.unread.insert(uid);
                }
                Err(error) => {
                    log::warn!("failed to copy iCloud event: {error}");
                    whole.unread.insert(uid);
                }
            }
        }
        Ok(whole)
    }

    pub(super) fn whole(
        &self,
        group: &[&Found],
        window: Window,
        zone: &TimeZone,
    ) -> Result<Option<Source>> {
        let one = group[0];
        if !one.repeats() {
            return Ok(Some(Source {
                event: one.placed.event.clone(),
                overrides: Vec::new(),
                known: None,
            }));
        }
        let Some(first) = self.first(one)? else {
            return Ok(None);
        };
        let regular = group.iter().copied().find(|one| !one.is_detached);
        let content = regular.unwrap_or(&first);
        let Some(mut event) = content.placed.series.clone() else {
            return Ok(None);
        };
        event.time = first.scheduled_time(zone)?;

        let given: HashSet<OccurrenceKey> = recur::expand(&event, &[], window, zone)?
            .into_iter()
            .map(|at| at.key)
            .collect();
        let shown: HashSet<&OccurrenceKey> = group.iter().map(|one| one.key()).collect();
        if let Some(recurrence) = &mut event.recurrence {
            let missing = given.iter().filter(|key| !shown.contains(key)).cloned();
            recurrence.excluded_dates.extend(missing);
            recurrence.excluded_dates.sort();
            let extra = group
                .iter()
                .filter(|one| !one.is_detached && !given.contains(one.key()))
                .map(|one| one.key().clone());
            recurrence.extra_dates.extend(extra);
            recurrence.extra_dates.sort();
        }
        Ok(Some(Source {
            event,
            overrides: group
                .iter()
                .filter(|one| one.is_detached)
                .map(|one| one.placed.event.clone())
                .collect(),
            known: Some(window),
        }))
    }
}
