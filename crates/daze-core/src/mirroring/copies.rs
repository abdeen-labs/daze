//! What a rule makes of a source event.

use std::collections::BTreeMap;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::mark;
use crate::error::Result;
use crate::model::{
    CalendarId, Event, EventAlerts, EventStatus, EventTime, EventType, Mirror, MirrorTitle,
    MirroringRule, OccurrenceKey, Recurrence, RsvpStatus, Visibility, Window, Zone, to_instant,
};
use crate::recur;

/// An event of the source calendar.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// A single event or a whole series.
    pub event: Event,
    pub overrides: Vec<Event>,
    /// The span in which the exclusions and overrides are known. `None` is all of them. EventKit
    /// has to be read a span at a time.
    pub known: Option<Window>,
}

/// An event as the destination should have it.
#[derive(Debug, Clone, PartialEq)]
pub struct Copy {
    pub mark: Mirror,
    /// Everything but the IDs.
    pub event: Event,
    /// False for one just outside of the rule's window. It is kept up to date if it is there, but
    /// not made, so that two devices whose clocks or zones differ don't undo each other's work.
    pub is_due: bool,
    pub known: Option<Window>,
}

/// The spans a rule looks at.
#[derive(Debug, Clone, Copy)]
pub struct Reach {
    /// Events in this window are copied.
    pub due: Window,
    /// Copies of events in this wider one are kept.
    pub kept: Window,
}

fn qualifies(rule: &MirroringRule, event: &Event) -> bool {
    let options = &rule.options;
    let answered = match event.self_rsvp() {
        Some(RsvpStatus::Declined) => false,
        Some(RsvpStatus::NeedsAction) => options.unanswered,
        _ => true,
    };
    let is_busy = event.availability == crate::model::Availability::Busy;
    !event.is_cancelled()
        && answered
        && (options.free || is_busy)
        && (options.all_day || !event.time.is_all_day())
        && !matches!(
            event.event_type,
            EventType::Birthday | EventType::WorkingLocation
        )
}

/// A blank event with everything the rule copies. What isn't named here is never copied.
fn content(rule: &MirroringRule, destination: &CalendarId, source: &Event, mark: Mirror) -> Event {
    let options = &rule.options;
    let title = match &options.title {
        MirrorTitle::Original => source.title.clone(),
        MirrorTitle::Text(text) => text.clone(),
    };
    let says_nothing =
        matches!(options.title, MirrorTitle::Text(_)) && !options.location && !options.notes;
    let mut copy = Event::new(destination.clone(), title, source.time.clone());
    if options.location {
        copy.location.clone_from(&source.location);
    }
    if options.notes {
        copy.notes.clone_from(&source.notes);
    }
    copy.availability = source.availability;
    // A copy that says something is as private as what it says.
    if !says_nothing {
        copy.visibility = match source.visibility {
            Visibility::Confidential => Visibility::Private,
            other => other,
        };
    }
    copy.status = EventStatus::Confirmed;
    copy.alerts = EventAlerts::Custom(Vec::new());
    copy.mirror = Some(mark);
    copy
}

/// The copies of one source event: usually one, and one more for each occurrence that differs.
/// Those outside of `reach` are left out.
pub fn copies_of(
    rule: &MirroringRule,
    destination: &CalendarId,
    source: &Source,
    reach: Reach,
    zone: &TimeZone,
) -> Result<Vec<Copy>> {
    let event = &source.event;
    let mut copies = Vec::new();
    // An occurrence can still have a mark that was taken off its series, and counts as the series
    // does.
    if event.is_cancelled() || event.mirror.is_some() {
        return Ok(copies);
    }
    let mut add_single = |row: &Event, key: Option<&OccurrenceKey>| -> Result<()> {
        if !qualifies(rule, row) {
            return Ok(());
        }
        let (start, end) = span(&row.time, zone)?;
        if reach.kept.overlaps(start, end) {
            copies.push(Copy {
                event: content(rule, destination, row, mark(&rule.id, &event.uid, key)),
                mark: mark(&rule.id, &event.uid, key),
                is_due: reach.due.overlaps(start, end),
                known: None,
            });
        }
        Ok(())
    };
    let Some(recurrence) = &event.recurrence else {
        // An occurrence whose series isn't here is named the way it would be with it.
        let key = event.override_of.as_ref().map(|of| &of.key);
        add_single(event, key)?;
        return Ok(copies);
    };

    // A feed can hold several versions of one changed occurrence.
    let mut overrides: BTreeMap<&OccurrenceKey, &Event> = BTreeMap::new();
    for row in &source.overrides {
        if let Some(of) = &row.override_of
            && overrides
                .get(&of.key)
                .is_none_or(|other| other.sequence <= row.sequence)
        {
            overrides.insert(&of.key, row);
        }
    }
    let is_copied = qualifies(rule, event);
    let mut series = content(rule, destination, event, mark(&rule.id, &event.uid, None));
    let mut recurrence = Recurrence {
        ..recurrence.clone()
    };
    for (key, row) in overrides {
        if is_copied && is_like_series(rule, destination, event, row, key, zone)? {
            // Only something changed that isn't copied.
            recurrence.excluded_dates.retain(|other| other != key);
            continue;
        }
        recurrence.excluded_dates.push(key.clone());
        add_single(row, Some(key))?;
    }
    recurrence.excluded_dates.sort();
    recurrence.excluded_dates.dedup();
    series.recurrence = Some(recurrence);
    // One without a single occurrence left isn't a series anymore.
    if is_copied && !recur::expand(&series, &[], reach.kept, zone)?.is_empty() {
        copies.push(Copy {
            is_due: !recur::expand(&series, &[], reach.due, zone)?.is_empty(),
            mark: mark(&rule.id, &event.uid, None),
            event: series,
            known: source.known,
        });
    }
    Ok(copies)
}

/// Whether the copy of a changed occurrence would be the same as what the series has there.
fn is_like_series(
    rule: &MirroringRule,
    destination: &CalendarId,
    series: &Event,
    row: &Event,
    key: &OccurrenceKey,
    zone: &TimeZone,
) -> Result<bool> {
    if !qualifies(rule, row) {
        return Ok(false);
    }
    // An override can name an occurrence that the rule doesn't have.
    let Ok(time) = recur::occurrence_time(series, &[], key, zone) else {
        return Ok(false);
    };
    let same_time =
        time.is_all_day() == row.time.is_all_day() && span(&time, zone)? == span(&row.time, zone)?;
    let mark = mark(&rule.id, &series.uid, None);
    let plain = |event: &Event| {
        let mut copy = content(rule, destination, event, mark.clone());
        copy.id = "".into();
        copy.uid.clear();
        copy.time = time.clone();
        copy
    };
    Ok(same_time && plain(series) == plain(row))
}

pub(super) fn span(time: &EventTime, zone: &TimeZone) -> Result<(Timestamp, Timestamp)> {
    let start = time.start_instant(zone)?;
    Ok((start, time.end_instant(zone)?.max(start)))
}

/// Gives a time without a zone the zone `name`, for a destination that needs one. The repeat rule
/// is changed to match.
pub fn anchor(event: &mut Event, name: &str) -> Result<()> {
    let EventTime::Timed {
        start,
        start_zone,
        end_zone,
        ..
    } = &mut event.time
    else {
        return Ok(());
    };
    let was_floating = *start_zone == Zone::Floating;
    for zone in [&mut *start_zone, end_zone] {
        if *zone == Zone::Floating {
            *zone = Zone::named(name);
        }
    }
    let zone = start_zone.resolve(&TimeZone::UTC)?;
    let start = *start;
    let Some(recurrence) = &mut event.recurrence else {
        return Ok(());
    };
    for rule in recurrence
        .rules
        .iter_mut()
        .chain(&mut recurrence.exclusion_rules)
    {
        *rule = with_utc_end(rule, &zone)?;
    }
    if was_floating {
        for key in recurrence
            .extra_dates
            .iter_mut()
            .chain(&mut recurrence.excluded_dates)
        {
            let civil = match key {
                OccurrenceKey::Floating(civil) => *civil,
                OccurrenceKey::Date(date) => date.to_datetime(start.time()),
                OccurrenceKey::Instant(_) => continue,
            };
            *key = OccurrenceKey::Instant(to_instant(civil, &zone)?);
        }
    }
    Ok(())
}

/// The end of a rule has to be in UTC when the event has a zone (RFC 5545, 3.3.10).
fn with_utc_end(rule: &str, zone: &TimeZone) -> Result<String> {
    let parts = rule.split(';').map(|part| {
        let Some(until) = part
            .split_once('=')
            .filter(|(name, _)| name.eq_ignore_ascii_case("UNTIL"))
            .map(|(_, until)| until.trim())
        else {
            return Ok(part.to_string());
        };
        let civil = match until.parse::<OccurrenceKey>() {
            Ok(OccurrenceKey::Floating(civil)) => civil,
            // The whole of its last day.
            Ok(OccurrenceKey::Date(date)) => Date::at(date, 23, 59, 59, 0),
            _ => return Ok(part.to_string()),
        };
        let end = OccurrenceKey::Instant(to_instant(civil, zone)?);
        Ok(format!("UNTIL={end}"))
    });
    Ok(parts.collect::<Result<Vec<String>>>()?.join(";"))
}
