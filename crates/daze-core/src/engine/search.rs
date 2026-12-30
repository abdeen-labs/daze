//! Finding events by what they say.

use std::cmp::Reverse;
use std::collections::HashMap;

use icu_normalizer::DecomposingNormalizerBorrowed;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use super::events::item;
use super::{Engine, OccurrenceItem};
use crate::error::Result;
use crate::model::{Attendee, Event, EventId, SourceKind, Window};
use crate::store::EventText;

const YEARS_BACK: i32 = 1;
const YEARS_AHEAD: i32 = 2;

impl Engine {
    /// Finds events in visible calendars from a year before `now` to two years after it.
    /// Every word of `query` has to be part of the title, location, notes, or a guest's name
    /// or email. Case and accents make no difference. A query without words finds nothing.
    ///
    /// A repeating event is found once, as its next matching occurrence or, when none is left,
    /// its latest one. An occurrence changed on its own is found by itself when only its own
    /// text matches. Events that aren't over come first, soonest first, followed by past ones,
    /// latest first.
    pub fn search_events(
        &self,
        query: &str,
        now: Timestamp,
        limit: usize,
    ) -> Result<Vec<OccurrenceItem>> {
        let query = Query::new(query);
        if query.words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let core = &self.core;
        let mut calendars = core.calendars()?;
        calendars.retain(|calendar| calendar.visible);

        // Each occurrence of a series has the same text, so it is looked at once.
        let mut checked: HashMap<EventId, bool> = HashMap::new();
        let mut matches = |event: &Event| match checked.get(&event.id) {
            Some(known) => *known,
            None => {
                let matches = query.matches_event(event);
                checked.insert(event.id.clone(), matches);
                matches
            }
        };
        // The best occurrence of each single event and of each series that itself matches.
        let mut best: HashMap<EventId, OccurrenceItem> = HashMap::new();
        // Changed occurrences of series not known to match.
        let mut changed = Vec::new();
        core.each_matching(
            &calendars,
            window_around(now, &core.device().zone),
            Some(&|text| query.matches_text(text)),
            &mut |calendar, occurrence, event, series| {
                if !matches(event) {
                    return;
                }
                let group = match &occurrence.series_id {
                    Some(series_id) if occurrence.is_override => {
                        // iCloud describes the series of a changed occurrence with that
                        // occurrence's own text, which says nothing about the series.
                        let series_matches = calendar.source != SourceKind::ICloud
                            && series.is_some_and(&mut matches);
                        if !series_matches {
                            changed.push(item(calendar, occurrence, event));
                            return;
                        }
                        series_id
                    }
                    _ => &occurrence.event_id,
                };
                let place = place(occurrence.start, occurrence.end, now);
                if best.get(group).is_none_or(|old| place < place_of(old, now)) {
                    best.insert(group.clone(), item(calendar, occurrence, event));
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
        // Ties are broken as in `Engine::occurrences`.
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

/// Sorts what isn't over first, soonest first, and then what is, latest first.
fn place(start: Timestamp, end: Timestamp, now: Timestamp) -> (bool, i64) {
    let is_past = end <= now && start < now;
    let start = start.as_microsecond();
    (is_past, if is_past { -start } else { start })
}

fn place_of(item: &OccurrenceItem, now: Timestamp) -> (bool, i64) {
    place(item.start, item.end, now)
}

struct Query {
    words: Vec<String>,
}

impl Query {
    fn new(query: &str) -> Self {
        let mut folded = String::new();
        fold_into(&mut folded, query);
        Self {
            words: folded.split_whitespace().map(str::to_string).collect(),
        }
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

    fn matches(
        &self,
        title: &str,
        location: Option<&str>,
        notes: Option<&str>,
        attendees: &[Attendee],
    ) -> bool {
        // As in `Event::has_guests`: the user is on the list of every meeting they have, and
        // a room isn't a guest.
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
            // No word contains a line break, so none can match across two parts.
            text.push('\n');
        }
        self.words.iter().all(|word| text.contains(word))
    }
}

/// Appends `text` in lowercase and without accents.
fn fold_into(folded: &mut String, text: &str) {
    if text.is_ascii() {
        folded.extend(text.chars().map(|c| c.to_ascii_lowercase()));
        return;
    }
    // Only the accents of Latin, Greek and Cyrillic letters. The marks of other scripts, such
    // as Japanese voicing or Hindi vowels, make a different word.
    folded.extend(
        DecomposingNormalizerBorrowed::new_nfkd()
            .normalize_iter(text.chars())
            .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
            .flat_map(char::to_lowercase),
    );
}
