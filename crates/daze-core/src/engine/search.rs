//! Full-text event search.

use std::cmp::Reverse;
use std::collections::HashMap;

use icu_normalizer::DecomposingNormalizerBorrowed;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use super::events::item;
use super::{Engine, OccurrenceItem};
use crate::error::Result;
use crate::model::{Attendee, Calendar, CalendarId, Event, EventId, SourceKind, Window};
use crate::store::EventText;

const YEARS_BACK: i32 = 1;
const YEARS_AHEAD: i32 = 2;

impl Engine {
    /// Searches visible calendars from one year before `now` to two years after `now`.
    /// Every token in `query` must appear in the title, location, notes, or a guest's name or
    /// email (case- and diacritic-insensitive). A blank query returns no results.
    ///
    /// Each recurring series appears at most once: as its next matching occurrence, or as its
    /// latest matching occurrence if no upcoming occurrence remains. A modified occurrence is
    /// returned separately when only its override text matches. Ongoing and upcoming events
    /// come first (earliest start first), followed by past events (most recent start first),
    /// up to `limit`.
    pub fn search_events(
        &self,
        query: &str,
        now: Timestamp,
        limit: usize,
    ) -> Result<Vec<OccurrenceItem>> {
        let mut calendars = self.core.calendars()?;
        calendars.retain(|calendar| calendar.visible);
        self.search(&calendars, query, now, limit)
    }

    /// [`Engine::search_events`] in these calendars instead, whether or not they are shown.
    pub fn search_events_in(
        &self,
        calendars: &[CalendarId],
        query: &str,
        now: Timestamp,
        limit: usize,
    ) -> Result<Vec<OccurrenceItem>> {
        self.search(&self.core.chosen(calendars)?, query, now, limit)
    }

    fn search(
        &self,
        calendars: &[Calendar],
        query: &str,
        now: Timestamp,
        limit: usize,
    ) -> Result<Vec<OccurrenceItem>> {
        let query = Query::new(query);
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let core = &self.core;
        let copies = core.copies(calendars)?;

        // Cache per-event match results so shared series text is evaluated once.
        let mut checked: HashMap<EventId, bool> = HashMap::new();
        let mut matches = |event: &Event| match checked.get(&event.id) {
            Some(known) => *known,
            None => {
                let matches = query.matches_event(event);
                checked.insert(event.id.clone(), matches);
                matches
            }
        };
        // Best matching occurrence per standalone event or matching series.
        let mut best: HashMap<EventId, OccurrenceItem> = HashMap::new();
        // Matching overrides whose parent series has not been seen to match.
        let mut changed = Vec::new();
        core.each_matching(
            calendars,
            window_around(now, &core.device().zone),
            Some(&|text| query.matches_text(text)),
            &mut |calendar, occurrence, event, series| {
                if copies.is_hidden(event, series) || !matches(event) {
                    return;
                }
                let is_copy = copies.is_copy(event, series);
                let group = match &occurrence.series_id {
                    Some(series_id) if occurrence.is_override => {
                        // iCloud returns the override's own text on its parent series record, so
                        // `series` does not reflect whether the base series matches.
                        let series_matches = calendar.source != SourceKind::ICloud
                            && series.is_some_and(&mut matches);
                        if !series_matches {
                            changed.push(item(calendar, occurrence, event, is_copy));
                            return;
                        }
                        series_id
                    }
                    _ => &occurrence.event_id,
                };
                let place = place(occurrence.start, occurrence.end, now);
                if best.get(group).is_none_or(|old| place < place_of(old, now)) {
                    best.insert(group.clone(), item(calendar, occurrence, event, is_copy));
                }
            },
        )?;

        let mut results = Vec::new();
        for item in changed {
            let series = item.series_id.as_ref().and_then(|id| best.get_mut(id));
            match series {
                Some(old) if place_of(&item, now) < place_of(old, now) => *old = item,
                Some(_) => {}
                None => results.push(item),
            }
        }
        results.extend(best.into_values());
        // Match `Engine::occurrences` tie-breaking order.
        results.sort_by(|a, b| {
            let order = |item: &OccurrenceItem| (place_of(item, now), item.all_day.is_none());
            (order(a), Reverse(a.end), &a.id).cmp(&(order(b), Reverse(b.end), &b.id))
        });
        results.truncate(limit);
        Ok(results)
    }
}

fn window_around(now: Timestamp, zone: &TimeZone) -> Window {
    let now = now.to_zoned_datetime(zone.clone());
    let start = now.checked_sub(YEARS_BACK.years());
    let end = now.checked_add(YEARS_AHEAD.years());
    Window::new(
        start.map_or(Timestamp::MIN, |start| start.timestamp()),
        end.map_or(Timestamp::MAX, |end| end.timestamp()),
    )
}

/// Sort key: ongoing and upcoming events first (ascending start), then past events (descending start).
fn place(start: Timestamp, end: Timestamp, now: Timestamp) -> (bool, i64) {
    let is_past = end <= now && start < now;
    let start = start.as_microsecond();
    (is_past, if is_past { -start } else { start })
}

fn place_of(item: &OccurrenceItem, now: Timestamp) -> (bool, i64) {
    place(item.start, item.end, now)
}

/// Words to look for, without regard to case and accents.
pub(crate) struct Query {
    words: Vec<String>,
}

impl Query {
    pub(crate) fn new(query: &str) -> Self {
        let mut folded = String::new();
        fold_into(&mut folded, query);
        Self {
            words: folded.split_whitespace().map(str::to_string).collect(),
        }
    }

    /// A query without words is a blank one, and finds nothing.
    pub(crate) fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    fn matches_event(&self, event: &Event) -> bool {
        self.matches(
            &event.title,
            event.location.as_deref(),
            event.notes.as_deref(),
            &event.attendees,
        )
    }

    fn matches_text(&self, text: &EventText) -> bool {
        self.matches(
            &text.title,
            text.location.as_deref(),
            text.notes.as_deref(),
            &text.attendees,
        )
    }

    pub(crate) fn matches(
        &self,
        title: &str,
        location: Option<&str>,
        notes: Option<&str>,
        attendees: &[Attendee],
    ) -> bool {
        // Match `Event::has_guests`: exclude self and room/resource attendees.
        let guests = attendees
            .iter()
            .filter(|attendee| !attendee.is_self && !attendee.is_resource)
            .flat_map(|guest| [&guest.person.name, &guest.person.email])
            .filter_map(Option::as_deref);
        let mut text = String::new();
        for part in [Some(title), location, notes]
            .into_iter()
            .flatten()
            .chain(guests)
        {
            fold_into(&mut text, part);
            // Delimit fields with newlines so tokens cannot match across field boundaries.
            text.push('\n');
        }
        self.words.iter().all(|word| text.contains(word))
    }
}

/// Appends case- and diacritic-folded `text` to `folded`.
fn fold_into(folded: &mut String, text: &str) {
    if text.is_ascii() {
        folded.extend(text.chars().map(|c| c.to_ascii_lowercase()));
        return;
    }
    // Strip combining diacritical marks (U+0300..=U+036F) for Latin, Greek, and Cyrillic.
    // Combining marks in other scripts (such as Japanese voicing marks or Hindi vowel signs)
    // change word meaning and are preserved.
    folded.extend(
        DecomposingNormalizerBorrowed::new_nfkd()
            .normalize_iter(text.chars())
            .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
            .flat_map(char::to_lowercase),
    );
}
