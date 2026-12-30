//! Builders and shorthand shared by the recurrence tests.
#![allow(dead_code)] // Each test binary uses a different part of this.

use daze_core::model::{
    CalendarId, Changes, Event, EventId, EventTime, Occurrence, OccurrenceKey, OverrideOf,
    Recurrence, Window, Zone,
};
use daze_core::recur::expand;
use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

pub const NEW_YORK: &str = "America/New_York";

pub fn tz(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap()
}

pub fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

pub fn key(text: &str) -> OccurrenceKey {
    text.parse().unwrap()
}

pub fn timed(start: &str, end: &str, zone: &str) -> EventTime {
    EventTime::Timed {
        start: start.parse::<DateTime>().unwrap(),
        start_zone: Zone::named(zone),
        end: end.parse::<DateTime>().unwrap(),
        end_zone: Zone::named(zone),
    }
}

pub fn floating(start: &str, end: &str) -> EventTime {
    EventTime::Timed {
        start: start.parse::<DateTime>().unwrap(),
        start_zone: Zone::Floating,
        end: end.parse::<DateTime>().unwrap(),
        end_zone: Zone::Floating,
    }
}

pub fn all_day(start: &str, end: &str) -> EventTime {
    EventTime::AllDay {
        start: start.parse::<Date>().unwrap(),
        end: end.parse::<Date>().unwrap(),
    }
}

pub fn single(time: EventTime) -> Event {
    Event::new(CalendarId::from("calendar"), "Standup", time)
}

pub fn series(time: EventTime, rules: &[&str]) -> Event {
    let mut event = single(time);
    event.recurrence = Some(Recurrence {
        rules: rules.iter().map(|rule| rule.to_string()).collect(),
        ..Recurrence::default()
    });
    event
}

pub fn exclude(event: &mut Event, keys: &[&str]) {
    let recurrence = event.recurrence.as_mut().unwrap();
    recurrence
        .excluded_dates
        .extend(keys.iter().map(|k| key(k)));
}

pub fn add_dates(event: &mut Event, keys: &[&str]) {
    let recurrence = event.recurrence.as_mut().unwrap();
    recurrence.extra_dates.extend(keys.iter().map(|k| key(k)));
}

pub fn override_of(series: &Event, original: &str, time: EventTime, title: &str) -> Event {
    let mut row = series.clone();
    row.id = EventId::generate();
    row.title = title.to_string();
    row.time = time;
    row.recurrence = None;
    row.override_of = Some(OverrideOf {
        series_id: series.id.clone(),
        key: key(original),
    });
    row
}

/// A window from one UTC midnight to another.
pub fn window(from: &str, to: &str) -> Window {
    Window::new(
        at(&format!("{from}T00:00:00Z")),
        at(&format!("{to}T00:00:00Z")),
    )
}

pub fn expand_in(event: &Event, from: &str, to: &str, device: &str) -> Vec<Occurrence> {
    expand(event, &[], window(from, to), &tz(device)).unwrap()
}

pub fn starts(occurrences: &[Occurrence]) -> Vec<String> {
    occurrences.iter().map(|o| o.start.to_string()).collect()
}

/// Local starts as `2027-03-14T09:00`.
pub fn local(occurrences: &[Occurrence], zone: &str) -> Vec<String> {
    let zone = tz(zone);
    occurrences
        .iter()
        .map(|o| {
            zone.to_datetime(o.start)
                .strftime("%Y-%m-%dT%H:%M")
                .to_string()
        })
        .collect()
}

pub fn keys(occurrences: &[Occurrence]) -> Vec<String> {
    occurrences.iter().map(|o| o.key.to_string()).collect()
}

/// The dates of an all-day series in UTC.
pub fn dates(event: &Event, from: &str, to: &str) -> Vec<String> {
    keys(&expand_in(event, from, to, "UTC"))
}

/// A tiny stand-in for the database: the rows of one calendar.
#[derive(Clone)]
pub struct Rows(pub Vec<Event>);

impl Rows {
    pub fn new(series: &Event, overrides: &[Event]) -> Self {
        let mut rows = vec![series.clone()];
        rows.extend_from_slice(overrides);
        Rows(rows)
    }

    /// Applies changes the way the database will, and checks what must always hold.
    pub fn apply(&mut self, changes: &Changes) {
        for row in &changes.upsert {
            assert!(
                !changes.delete.contains(&row.id),
                "a row is both kept and deleted"
            );
            match self.0.iter_mut().find(|old| old.id == row.id) {
                Some(old) => {
                    assert!(row.sequence > old.sequence, "sequence must go up");
                    *old = row.clone();
                }
                None => self.0.push(row.clone()),
            }
        }
        for id in &changes.delete {
            assert!(
                self.0.iter().any(|row| row.id == *id),
                "deletes an unknown row"
            );
            self.0.retain(|row| {
                row.id != *id && row.override_of.as_ref().is_none_or(|o| o.series_id != *id)
            });
        }
        for row in &self.0 {
            if let Some(replaces) = &row.override_of {
                let series = self.0.iter().find(|s| s.id == replaces.series_id);
                let series = series.expect("an override lost its series");
                assert!(series.is_series(), "an override names a single event");
                assert_eq!(
                    series.uid, row.uid,
                    "an override must share its series' uid"
                );
                assert_eq!(series.calendar_id, row.calendar_id);
                assert!(row.recurrence.is_none());
            }
        }
    }

    pub fn series(&self) -> Vec<&Event> {
        self.0
            .iter()
            .filter(|row| row.override_of.is_none())
            .collect()
    }

    pub fn overrides(&self, series: &Event) -> Vec<Event> {
        self.0
            .iter()
            .filter(|row| {
                row.override_of
                    .as_ref()
                    .is_some_and(|o| o.series_id == series.id)
            })
            .cloned()
            .collect()
    }

    /// Everything on the calendar as `local start, title`, in order.
    pub fn agenda(&self, from: &str, to: &str, zone: &str) -> Vec<String> {
        let mut all: Vec<(Timestamp, String)> = Vec::new();
        for event in self.series() {
            let overrides = self.overrides(event);
            let found = expand(event, &overrides, window(from, to), &tz(zone)).unwrap();
            for occurrence in found {
                let row = self
                    .0
                    .iter()
                    .find(|row| row.id == occurrence.event_id)
                    .unwrap();
                let start = tz(zone).to_datetime(occurrence.start);
                let text = format!("{} {}", start.strftime("%Y-%m-%d %H:%M"), row.title);
                all.push((occurrence.start, text));
            }
        }
        all.sort();
        all.into_iter().map(|(_, text)| text).collect()
    }
}
