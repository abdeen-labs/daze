//! Derives desired destination copies from source events.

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

/// A source calendar event with its overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// Standalone event or recurring master series.
    pub event: Event,
    pub overrides: Vec<Event>,
    /// Window over which exclusions and overrides are known, or `None` if complete (EventKit is
    /// read by window).
    pub known: Option<Window>,
}

/// Desired destination event derived from a source event.
#[derive(Debug, Clone, PartialEq)]
pub struct Copy {
    pub mark: Mirror,
    /// Event payload without destination-assigned IDs.
    pub event: Event,
    /// False when the event falls only in the outer retention buffer; existing copies are updated
    /// but new ones are not created, preventing clock/zone drift across devices from oscillating.
    pub is_due: bool,
    pub known: Option<Window>,
}

/// Active and retention time windows for a mirroring rule.
#[derive(Debug, Clone, Copy)]
pub struct Reach {
    /// Events overlapping this window are created and updated.
    pub due: Window,
    /// Existing copies overlapping this wider window are retained.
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

/// Constructs a fresh event containing only the fields enabled by `rule`.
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
    // Preserve source privacy when any identifying detail is copied.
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

/// Produces the desired copies for a source event (typically one, plus one per modified
/// occurrence). Events outside `reach` are omitted.
pub fn copies_of(
    rule: &MirroringRule,
    destination: &CalendarId,
    source: &Source,
    reach: Reach,
    zone: &TimeZone,
) -> Result<Vec<Copy>> {
    let event = &source.event;
    let mut copies = Vec::new();
    // Skip canceled events and existing copies (including overrides whose series was unmarked).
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
        // Preserve the occurrence key for orphan overrides so their marker matches the series form.
        let key = event.override_of.as_ref().map(|of| &of.key);
        add_single(event, key)?;
        return Ok(copies);
    };

    // ICS feeds may include multiple sequence versions of the same override; keep the latest.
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
            // Only unmirrored fields changed; keep the occurrence in the series.
            recurrence.excluded_dates.retain(|other| other != key);
            continue;
        }
        recurrence.excluded_dates.push(key.clone());
        add_single(row, Some(key))?;
    }
    recurrence.excluded_dates.sort();
    recurrence.excluded_dates.dedup();
    series.recurrence = Some(recurrence);
    // Skip a series if no occurrences remain within the retention window.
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

/// Returns whether mirroring `row` produces the same event as the parent series at `key`.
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
    // An override can reference a recurrence date not generated by the series rule.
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

/// Assigns `name` to floating times for destinations that require a time zone, updating
/// recurrence rules and dates to match.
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
    let clock = start.time();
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
            *key = anchored_key(key, clock, &zone)?;
        }
    }
    Ok(())
}

/// Converts an occurrence `key` to match a series whose start time was anchored by [`anchor`].
pub(crate) fn anchor_key(key: &OccurrenceKey, anchored: &EventTime) -> Result<OccurrenceKey> {
    let EventTime::Timed {
        start, start_zone, ..
    } = anchored
    else {
        return Ok(key.clone());
    };
    anchored_key(key, start.time(), &start_zone.resolve(&TimeZone::UTC)?)
}

fn anchored_key(
    key: &OccurrenceKey,
    clock: jiff::civil::Time,
    zone: &TimeZone,
) -> Result<OccurrenceKey> {
    let civil = match key {
        OccurrenceKey::Floating(civil) => *civil,
        OccurrenceKey::Date(date) => date.to_datetime(clock),
        OccurrenceKey::Instant(_) => return Ok(key.clone()),
    };
    Ok(OccurrenceKey::Instant(to_instant(civil, zone)?))
}

/// Converts floating or date-only UNTIL values to UTC as required by RFC 5545 §3.3.10 for zoned
/// events.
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
            // Include the entire final day.
            Ok(OccurrenceKey::Date(date)) => Date::at(date, 23, 59, 59, 0),
            _ => return Ok(part.to_string()),
        };
        let end = OccurrenceKey::Instant(to_instant(civil, zone)?);
        Ok(format!("UNTIL={end}"))
    });
    Ok(parts.collect::<Result<Vec<String>>>()?.join(";"))
}
