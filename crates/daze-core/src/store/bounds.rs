//! The span of time in which an event row could appear, for the range index.
//!
//! The span only has to be wide enough: the recurrence module clips exactly afterwards.

use jiff::civil::{Date, DateTime, date};

use crate::model::{Event, EventTime, OccurrenceKey, Recurrence};

/// How far an instant can be from the same wall-clock reading taken as UTC, in seconds.
///
/// An all-day or floating event has no instant until the device's zone is known, and that
/// zone can change after the row is written. So bounds are the wall-clock time read as UTC,
/// widened by more than the largest UTC offset there can be. Real zones span UTC-12 to
/// UTC+14 (almost 16 hours in 19th-century data), and jiff rejects any offset of 26 hours or
/// more, so no zone can put the event outside them. A time skipped by a daylight saving
/// change is covered too, because it resolves with an offset the zone really uses.
///
/// Events in a named zone get the same treatment instead of an exact instant. It costs a
/// few extra candidate rows, and in return the stored bounds stay right when a time zone
/// database update moves the event, and a feed's unknown zone name needs no special case.
const PAD: i64 = 26 * 60 * 60;

/// The slack after a series' last start. The start can be off by one `PAD`. Its length can
/// be off by two more, because a wall-clock length ignores that the start and end may be in
/// different zones (a flight).
const TAIL_PAD: i64 = 3 * PAD;

const DAY: i64 = 24 * 60 * 60;

/// The upper bound of a series that never ends.
pub(super) const UNBOUNDED: i64 = i64::MAX;

/// Unix seconds. The row can only appear at times strictly between the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Bounds {
    pub lower: i64,
    pub upper: i64,
}

impl Bounds {
    pub fn of(event: &Event) -> Self {
        let (start, end) = match &event.time {
            EventTime::AllDay { start, end } => (date_seconds(*start), date_seconds(*end)),
            EventTime::Timed { start, end, .. } => (civil_seconds(*start), civil_seconds(*end)),
        };
        // A malformed event can end before it starts; it still has to be findable.
        let mut bounds = Bounds {
            lower: start.min(end) - PAD,
            upper: start.max(end) + PAD,
        };
        // An override can carry a stray repeat rule in a feed. It still happens only once.
        if let (Some(recurrence), None) = (&event.recurrence, &event.override_of) {
            bounds.extend(recurrence, (end - start).max(0));
        }
        bounds
    }

    fn extend(&mut self, recurrence: &Recurrence, length: i64) {
        for key in &recurrence.extra_dates {
            self.lower = self.lower.min(key_seconds(key) - PAD);
            self.upper = self.upper.max(key_seconds(key) + length + TAIL_PAD);
        }
        for rule in &recurrence.rules {
            self.upper = match last_start(rule) {
                Some(last) => self.upper.max(last + length + TAIL_PAD),
                None => UNBOUNDED,
            };
            if self.upper == UNBOUNDED {
                return;
            }
        }
    }
}

/// The latest time a rule's `UNTIL` allows an occurrence to start. `None` when the rule has
/// no `UNTIL` or it can't be read. A rule that ends by `COUNT` also gives `None`: finding its
/// last occurrence means expanding it, which is the recurrence module's job.
fn last_start(rule: &str) -> Option<i64> {
    let until = rule.split(';').find_map(|part| {
        let (name, value) = part.split_once('=')?;
        name.trim().eq_ignore_ascii_case("UNTIL").then_some(value)
    })?;
    // `UNTIL` takes the same three forms as an occurrence key.
    let key: OccurrenceKey = until.trim().to_ascii_uppercase().parse().ok()?;
    Some(match key {
        // A bare date includes the whole day.
        OccurrenceKey::Date(_) => key_seconds(&key) + DAY,
        _ => key_seconds(&key),
    })
}

fn key_seconds(key: &OccurrenceKey) -> i64 {
    match key {
        OccurrenceKey::Date(date) => date_seconds(*date),
        OccurrenceKey::Instant(instant) => instant.as_second(),
        OccurrenceKey::Floating(civil) => civil_seconds(*civil),
    }
}

fn date_seconds(date: Date) -> i64 {
    civil_seconds(date.at(0, 0, 0, 0))
}

/// Seconds from 1970 to a wall-clock time, as if it were UTC. Not `to_instant`, because this
/// isn't an instant, and because it also has to work at the very ends of the calendar.
fn civil_seconds(civil: DateTime) -> i64 {
    civil
        .duration_since(date(1970, 1, 1).at(0, 0, 0, 0))
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CalendarId;

    fn series(rules: &[&str]) -> Event {
        let time = EventTime::AllDay {
            start: date(2027, 1, 1),
            end: date(2027, 1, 2),
        };
        let mut event = Event::new(CalendarId::from("c"), "t", time);
        event.recurrence = Some(Recurrence {
            rules: rules.iter().map(|r| r.to_string()).collect(),
            ..Recurrence::default()
        });
        event
    }

    #[test]
    fn a_series_is_bounded_only_when_every_rule_has_a_readable_until() {
        let upper = |rules: &[&str]| Bounds::of(&series(rules)).upper;
        assert_eq!(upper(&["FREQ=DAILY"]), UNBOUNDED);
        assert_eq!(upper(&["FREQ=DAILY;COUNT=3"]), UNBOUNDED);
        assert_eq!(upper(&["FREQ=DAILY;UNTIL=soon"]), UNBOUNDED);
        assert_eq!(
            upper(&["FREQ=DAILY;UNTIL=20270301", "FREQ=YEARLY"]),
            UNBOUNDED
        );
        for until in ["20270301", "20270301T120000Z", "20270301t120000"] {
            let upper = upper(&[&format!("FREQ=DAILY;until={until}")]);
            assert!(upper > date_seconds(date(2027, 3, 2)));
            assert!(upper < date_seconds(date(2027, 3, 8)));
        }
    }

    #[test]
    fn an_until_before_the_first_occurrence_keeps_the_first_occurrence_in_bounds() {
        let bounds = Bounds::of(&series(&["FREQ=DAILY;UNTIL=20200101"]));
        assert!(bounds.upper > date_seconds(date(2027, 1, 2)));
    }

    #[test]
    fn dates_at_the_ends_of_the_calendar_do_not_overflow() {
        let mut event = series(&[]);
        event.time = EventTime::AllDay {
            start: Date::MIN,
            end: Date::MAX,
        };
        let bounds = Bounds::of(&event);
        assert!(bounds.lower < bounds.upper);
    }
}
