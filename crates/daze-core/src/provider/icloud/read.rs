//! From what the system's store says to the engine's own types.

use std::collections::HashMap;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use super::identity::{EventName, uid_of};
use crate::calls::detect_conference;
use crate::error::{Error, Result};
use crate::mirroring::mark_in;
use crate::model::{
    AllDaySpan, Attendee, Availability, CalendarId, Event, EventAlerts, EventStatus, EventTime,
    EventType, Occurrence, OccurrenceKey, OverrideOf, Person, Recurrence, RsvpStatus, Zone,
    to_civil, to_instant,
};
use crate::platform::{SystemAvailability, SystemEvent, SystemEventRef, SystemPerson, SystemReply};
use crate::provider::PlacedOccurrence;
use crate::recur::rrule_from_system;
use crate::store::LiveAlerts;
use std::sync::Arc;

/// An occurrence, and what the store calls it.
#[derive(Debug, Clone)]
pub(super) struct Found {
    pub placed: Arc<PlacedOccurrence>,
    pub name: EventName,
    pub reference: SystemEventRef,
    pub is_detached: bool,
}

impl Found {
    /// When it is, on the clock.
    pub fn time(&self) -> &EventTime {
        &self.placed.event.time
    }

    pub fn key(&self) -> &OccurrenceKey {
        &self.placed.occurrence.key
    }

    pub fn repeats(&self) -> bool {
        self.placed.series.is_some()
    }

    /// Where its rule put it, for as long as it is now.
    pub fn scheduled_time(&self, device_zone: &TimeZone) -> Result<EventTime> {
        let length = self.reference.start.duration_until(self.reference.end);
        let start = self.reference.occurrence_date;
        let end = start.checked_add(length).map_err(out_of_range)?;
        Ok(clock_time(
            start,
            end,
            self.time().is_all_day(),
            self.time().start_zone().clone(),
            device_zone,
        ))
    }
}

pub(super) struct Reader<'a> {
    pub device_zone: &'a TimeZone,
    pub alerts: &'a HashMap<String, LiveAlerts>,
}

impl Reader<'_> {
    /// `local_id` is set when the event has to be told apart from another one; see
    /// [`EventName::local_id`].
    pub fn read(
        &self,
        event: &SystemEvent,
        calendar: &CalendarId,
        local_id: Option<String>,
    ) -> Result<Found> {
        let at = &event.reference;
        let zone = zone_of(event);
        let time = clock_time(
            at.start,
            at.end,
            event.all_day,
            zone.clone(),
            self.device_zone,
        );
        let repeats = event.is_detached || event.is_birthday || !event.rules.is_empty();
        let scheduled = if repeats && !event.is_birthday {
            at.occurrence_date
        } else {
            at.start
        };
        let key = key_at(scheduled, event.all_day, &zone, self.device_zone)?;

        let series_name = EventName {
            calendar: calendar.clone(),
            key: None,
            local_id,
            uid: uid_of(event),
        };
        let name = EventName {
            key: event.is_detached.then(|| key.clone()),
            ..series_name.clone()
        };
        let own = self.alerts.get(&series_name.uid);
        let custom = |specs: Option<&Vec<_>>| match specs {
            Some(specs) => EventAlerts::Custom(specs.clone()),
            None => EventAlerts::Inherit,
        };
        let of_series = own.and_then(|own| own.of_series(&key));
        let of_occurrence = own
            .and_then(|own| own.of_occurrence(&key))
            .filter(|_| repeats);

        let text = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
        let mut row = Event::new(calendar.clone(), event.title.clone(), time);
        row.id = name.id();
        row.uid = series_name.uid.clone();
        row.location = text(&event.location);
        row.notes = text(&event.notes);
        row.url = text(&event.url);
        row.conference = detect_conference(
            row.location.as_deref(),
            row.notes.as_deref(),
            row.url.as_deref(),
        );
        row.status = match (event.is_canceled, event.is_tentative) {
            (true, _) => EventStatus::Cancelled,
            (false, true) => EventStatus::Tentative,
            (false, false) => EventStatus::Confirmed,
        };
        row.availability = match event.availability {
            _ if event.is_birthday => Availability::Free,
            SystemAvailability::Free => Availability::Free,
            _ => Availability::Busy,
        };
        if event.is_birthday {
            row.event_type = EventType::Birthday;
        }
        row.organizer = event.organizer.as_ref().map(person);
        row.attendees = event
            .attendees
            .iter()
            .map(|attendee| Attendee {
                person: person(&attendee.person),
                rsvp: match attendee.reply {
                    SystemReply::Accepted | SystemReply::Completed | SystemReply::InProcess => {
                        RsvpStatus::Accepted
                    }
                    SystemReply::Declined => RsvpStatus::Declined,
                    SystemReply::Tentative => RsvpStatus::Tentative,
                    SystemReply::Unknown | SystemReply::Pending | SystemReply::Delegated => {
                        RsvpStatus::NeedsAction
                    }
                },
                is_self: attendee.is_current_user,
                is_organizer: event
                    .organizer
                    .as_ref()
                    .is_some_and(|organizer| organizer.url == attendee.person.url),
                is_optional: attendee.is_optional,
                is_resource: attendee.is_resource,
                comment: None,
            })
            .collect();
        row.alerts = custom(of_occurrence.or(of_series));
        row.mirror = mark_in(&row.uid);
        row.created_at = event.created_at;
        row.updated_at = event.modified_at;

        let mut series = None;
        if repeats {
            let mut whole = row.clone();
            whole.id = series_name.id();
            whole.alerts = custom(of_series);
            whole.recurrence = Some(Recurrence {
                rules: if event.is_birthday {
                    // Synthesize a yearly rule regardless of the store's underlying calendar system;
                    // actual occurrences are still read directly from EventKit.
                    vec!["FREQ=YEARLY".to_string()]
                } else {
                    let rules = event.rules.iter();
                    rules
                        .map(|rule| rrule_from_system(rule, &row.time, self.device_zone))
                        .collect::<Result<_>>()?
                },
                ..Recurrence::default()
            });
            if event.is_detached {
                row.override_of = Some(OverrideOf {
                    series_id: whole.id.clone(),
                    key: key.clone(),
                });
            } else {
                row.recurrence = whole.recurrence.clone();
            }
            series = Some(whole);
        }

        let all_day = match &row.time {
            EventTime::AllDay { start, end } => Some(AllDaySpan {
                start: *start,
                end: *end,
            }),
            EventTime::Timed { .. } => None,
        };
        let (start, end) = match &row.time {
            // To the midnight after the last day rather than the second before it.
            EventTime::AllDay { .. } => (
                row.time.start_instant(self.device_zone)?,
                row.time.end_instant(self.device_zone)?,
            ),
            // As given. The clock reading can't say which of two 1:30s it is on the night the
            // clocks go back.
            EventTime::Timed { .. } => (at.start, at.end.max(at.start)),
        };
        Ok(Found {
            placed: Arc::new(PlacedOccurrence {
                occurrence: Occurrence {
                    event_id: row.id.clone(),
                    series_id: series.as_ref().map(|series| series.id.clone()),
                    key,
                    start,
                    end,
                    all_day,
                    is_override: event.is_detached,
                },
                event: row,
                series,
            }),
            name,
            reference: at.clone(),
            is_detached: event.is_detached,
        })
    }
}

fn person(person: &SystemPerson) -> Person {
    let is_mail = person
        .url
        .get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"));
    Person {
        name: person.name.clone().filter(|name| !name.is_empty()),
        email: is_mail.then(|| person.url[7..].to_string()),
    }
}

fn zone_of(event: &SystemEvent) -> Zone {
    match &event.time_zone {
        None => Zone::Floating,
        Some(name) if TimeZone::get(name).is_ok() => Zone::named(name),
        // A fixed offset, usually. In UTC the event is still at the right moment.
        Some(_) => Zone::utc(),
    }
}

fn clock_time(
    start: Timestamp,
    end: Timestamp,
    all_day: bool,
    zone: Zone,
    device_zone: &TimeZone,
) -> EventTime {
    let end = end.max(start);
    if !all_day {
        let clock = zone.resolve(device_zone).unwrap_or(TimeZone::UTC);
        return EventTime::Timed {
            start: to_civil(start, &clock),
            start_zone: zone.clone(),
            end: to_civil(end, &clock),
            end_zone: zone,
        };
    }
    // The store gives whole days in the device's zone and ends them a second before midnight.
    // An end right at midnight is the end of the day before.
    let first = to_civil(start, device_zone).date();
    let end = to_civil(end, device_zone);
    let day_after = |date: Date| date.saturating_add(1.day());
    let after_last = if end == end.date().at(0, 0, 0, 0) {
        end.date()
    } else {
        day_after(end.date())
    };
    EventTime::AllDay {
        start: first,
        end: after_last.max(day_after(first)),
    }
}

fn key_at(
    scheduled: Timestamp,
    all_day: bool,
    zone: &Zone,
    device_zone: &TimeZone,
) -> Result<OccurrenceKey> {
    // Keys are whole seconds.
    let scheduled = Timestamp::from_second(scheduled.as_second()).map_err(out_of_range)?;
    Ok(match zone {
        _ if all_day => OccurrenceKey::Date(to_civil(scheduled, device_zone).date()),
        Zone::Floating => OccurrenceKey::Floating(to_civil(scheduled, device_zone)),
        Zone::Named(_) => OccurrenceKey::Instant(scheduled),
    })
}

/// The moment a key names, to look for the occurrence there.
pub(super) fn key_instant(key: &OccurrenceKey, device_zone: &TimeZone) -> Result<Timestamp> {
    match key {
        OccurrenceKey::Instant(instant) => Ok(*instant),
        OccurrenceKey::Floating(civil) => to_instant(*civil, device_zone),
        OccurrenceKey::Date(date) => to_instant(date.at(0, 0, 0, 0), device_zone),
    }
}

pub(super) fn out_of_range(error: jiff::Error) -> Error {
    Error::InvalidTime(error.to_string())
}
