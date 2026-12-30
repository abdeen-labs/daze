//! Reading iCalendar (RFC 5545) text into [`crate::model::Event`]s.
//!
//! Feeds are untrusted and often sloppy, so the reader is built to keep whatever is usable:
//! a malformed event is skipped with a warning, and only text that isn't a calendar at all
//! is an error. The `icalendar` crate parses each content line; the component structure is
//! read here, because the crate's own document parser gives up on the whole feed at the
//! first bad line and recurses on nested components.
//!
//! # Time zones
//! A `TZID` is resolved to an IANA name (see `zones.rs`). When a feed defines a zone that
//! matches no IANA zone, its times are converted to UTC with a warning, so that
//! [`Zone::Named`] always holds a name the engine can look up later.
//!
//! # Limits
//! Anything past these is dropped with a warning:
//! [`MAX_EVENTS`] events per feed, [`MAX_LINE_BYTES`] per unfolded line,
//! [`MAX_PROPERTIES`] properties per event, [`MAX_NOTES_BYTES`] of notes,
//! [`MAX_TEXT_BYTES`] of title, location or URL, [`MAX_DATES`] each of `RDATE` and `EXDATE`,
//! [`MAX_RULES`] rules of [`MAX_RULE_BYTES`], [`MAX_ATTENDEES`] attendees and
//! [`MAX_ATTACHMENTS`] attachments per event.

mod color;
mod conference;
mod lines;
mod values;
mod zones;

use std::collections::HashMap;
use std::fmt::Write as _;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use uuid::Uuid;

use crate::calls::detect_conference;
use crate::error::{Error, Result};
use crate::model::{
    Attachment, Attendee, Availability, CalendarId, Event, EventId, EventStatus, EventTime,
    OccurrenceKey, OverrideOf, Person, Recurrence, RsvpStatus, Visibility, Zone, to_civil,
    to_instant,
};

use lines::{Prop, Props, RawFeed};
use values::{Duration, RawMoment, days_later, seconds_later};
use zones::{Resolved, ZoneResolver};

pub const MAX_EVENTS: usize = 50_000;
pub const MAX_LINE_BYTES: usize = 256 * 1024;
pub const MAX_PROPERTIES: usize = 20_000;
pub const MAX_NOTES_BYTES: usize = 64 * 1024;
pub const MAX_TEXT_BYTES: usize = 4 * 1024;
pub const MAX_DATES: usize = 10_000;
pub const MAX_RULES: usize = 16;
pub const MAX_RULE_BYTES: usize = 1024;
pub const MAX_ATTENDEES: usize = 1_000;
pub const MAX_ATTACHMENTS: usize = 50;
const MAX_UID_BYTES: usize = 1024;
const MAX_WARNINGS: usize = 200;

/// Every ID derived from a feed hangs off this. Changing it changes the ID of every link
/// event, which would orphan stored alert state.
const ID_NAMESPACE: Uuid = Uuid::from_u128(0x6f1d_9c52_3b7e_4a0c_9d28_51e7_a4c6_0b93);

/// What a feed contains.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParsedFeed {
    /// The feed's name for itself (`X-WR-CALNAME`, or `NAME` from RFC 7986).
    pub name: Option<String>,
    /// `#RRGGBB`, when the feed supplies a color.
    pub color: Option<String>,
    /// Series and single events first, then overrides.
    pub events: Vec<Event>,
    /// The feed ended early or held more than [`MAX_EVENTS`] events, so `events` is only
    /// part of it. The caller should still store what is here, but must not delete stored
    /// events that are absent, and should not keep the fetch's `ETag` or `Last-Modified`:
    /// with them, the next fetch could answer "not modified" and leave the gap in place.
    ///
    /// A malformed event that was skipped doesn't set this; it only adds a warning.
    pub truncated: bool,
    /// One line for each thing skipped or guessed.
    pub warnings: Vec<String>,
}

/// Reads a feed. Fails only when `text` isn't an iCalendar document.
///
/// The same text and calendar always give the same event IDs.
pub fn parse_feed(text: &str, calendar_id: &CalendarId) -> Result<ParsedFeed> {
    let mut warnings = Warnings::default();
    let raw = lines::scan(text, &mut warnings);
    if !raw.is_calendar {
        return Err(Error::InvalidData(
            "this isn't a calendar feed (no VCALENDAR found)".to_string(),
        ));
    }
    let RawFeed {
        calendar,
        events,
        zones,
        truncated,
        ..
    } = raw;

    let name = ["X-WR-CALNAME", "NAME"]
        .iter()
        .find_map(|name| clean_text(calendar.value(name), MAX_TEXT_BYTES));
    let color = ["X-APPLE-CALENDAR-COLOR", "COLOR"]
        .iter()
        .find_map(|name| calendar.value(name).and_then(color::to_hex));
    let mut reader = Reader {
        calendar_id,
        zones: ZoneResolver::new(zones, calendar.value("X-WR-TIMEZONE")),
        warnings,
    };
    let events = reader.read_events(&events);
    Ok(ParsedFeed {
        name,
        color,
        events,
        truncated,
        warnings: reader.warnings.finish(),
    })
}

/// Turns a feed's bytes into text: UTF-8, without a byte order mark, and with any invalid
/// bytes replaced rather than refused.
pub fn decode_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        // Lines are folded by byte count, so a careless exporter can split a character in
        // two. Joining the lines first puts it back together.
        Err(_) => String::from_utf8_lossy(&unfold_bytes(bytes)).into_owned(),
    }
}

fn unfold_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some((&first, tail)) = rest.split_first() {
        let after_break = match rest {
            [b'\r', b'\n', after @ ..] | [b'\n', after @ ..] => Some(after),
            _ => None,
        };
        if let Some([b' ' | b'\t', after @ ..]) = after_break {
            rest = after;
        } else {
            out.push(first);
            rest = tail;
        }
    }
    out
}

/// Collects warnings without letting a hostile feed fill memory with them.
#[derive(Default)]
struct Warnings {
    lines: Vec<String>,
    dropped: usize,
}

impl Warnings {
    fn push(&mut self, line: impl Into<String>) {
        if self.lines.len() < MAX_WARNINGS {
            self.lines.push(line.into());
        } else {
            self.dropped += 1;
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.dropped > 0 {
            self.lines
                .push(format!("{} more warnings not shown", self.dropped));
        }
        self.lines
    }
}

/// A date or time from the feed after its zone is resolved.
#[derive(Clone)]
struct Moment {
    civil: DateTime,
    zone: Zone,
    /// `None` when floating.
    tz: Option<TimeZone>,
    date_only: bool,
}

impl Moment {
    /// The instant, reading a floating time as if it were UTC. Good enough for ordering.
    fn instant(&self) -> Result<Timestamp> {
        to_instant(self.civil, self.tz.as_ref().unwrap_or(&TimeZone::UTC))
    }
}

/// What a series' occurrence keys must look like to match the occurrences it generates.
#[derive(Clone)]
struct Shape {
    all_day: bool,
    start: Moment,
}

impl Shape {
    /// The key for an `EXDATE`, `RDATE` or `RECURRENCE-ID`. Exporters often write these in a
    /// different form than `DTSTART` (a bare date for a timed series, a time without its
    /// `TZID`), so the value is read the way the series' own start is.
    fn key(&self, moment: &Moment) -> Result<OccurrenceKey> {
        if self.all_day {
            return Ok(OccurrenceKey::Date(moment.civil.date()));
        }
        let civil = if moment.date_only {
            moment.civil.date().to_datetime(self.start.civil.time())
        } else {
            moment.civil
        };
        match (&self.start.tz, &moment.tz) {
            (None, _) => Ok(OccurrenceKey::Floating(civil)),
            (Some(_), Some(own)) => to_instant(civil, own).map(OccurrenceKey::Instant),
            (Some(series), None) => to_instant(civil, series).map(OccurrenceKey::Instant),
        }
    }

    fn start_key(&self) -> Result<OccurrenceKey> {
        self.key(&self.start)
    }
}

/// An event being read, with what is needed to choose between duplicates.
struct Draft {
    event: Event,
    shape: Shape,
    /// Later revisions compare greater.
    revision: (i64, Option<Timestamp>),
}

struct Reader<'a> {
    calendar_id: &'a CalendarId,
    zones: ZoneResolver,
    warnings: Warnings,
}

impl Reader<'_> {
    fn read_events(&mut self, raw: &[Props]) -> Vec<Event> {
        let (overrides, masters): (Vec<&Props>, Vec<&Props>) = raw
            .iter()
            .partition(|props| props.get("RECURRENCE-ID").is_some());

        let mut by_uid: HashMap<String, usize> = HashMap::new();
        let mut groups: Vec<Vec<Draft>> = Vec::new();
        for props in masters {
            match self.read_master(props) {
                Ok(draft) => {
                    let group = *by_uid.entry(draft.event.uid.clone()).or_insert_with(|| {
                        groups.push(Vec::new());
                        groups.len() - 1
                    });
                    groups[group].push(draft);
                }
                Err(problem) => self.skip(props, &problem),
            }
        }

        let mut events = Vec::with_capacity(raw.len());
        let mut series: HashMap<String, (Event, Shape)> = HashMap::new();
        for group in groups {
            for draft in self.settle_duplicates(group) {
                if draft.event.is_series() {
                    series
                        .entry(draft.event.uid.clone())
                        .or_insert_with(|| (draft.event.clone(), draft.shape));
                }
                events.push(draft.event);
            }
        }

        let mut placed: HashMap<EventId, (usize, (i64, Option<Timestamp>))> = HashMap::new();
        for props in overrides {
            let uid = uid_of(props);
            match self.read_override(props, series.get(&uid)) {
                Ok(draft) => match placed.get_mut(&draft.event.id) {
                    Some((index, revision)) => {
                        self.warnings.push(format!(
                            "{} changes the same occurrence more than once; kept the latest",
                            describe(props)
                        ));
                        if draft.revision >= *revision {
                            *revision = draft.revision;
                            events[*index] = draft.event;
                        }
                    }
                    None => {
                        placed.insert(draft.event.id.clone(), (events.len(), draft.revision));
                        events.push(draft.event);
                    }
                },
                Err(problem) => self.skip(props, &problem),
            }
        }
        events
    }

    fn skip(&mut self, props: &Props, problem: &Error) {
        self.warnings
            .push(format!("Skipped {}: {problem}", describe(props)));
    }

    /// Decides what several components with one `UID` mean. A higher `SEQUENCE` is a newer
    /// revision and replaces the others, as the RFC says. Components with equal sequences and
    /// different starts are separate events from an exporter that reuses UIDs; dropping them
    /// would lose events, so each gets an ID that includes its start.
    fn settle_duplicates(&mut self, mut group: Vec<Draft>) -> Vec<Draft> {
        if group.len() < 2 {
            return group;
        }
        let what = quoted(&group[0].event.title);
        let newest = group.iter().map(|d| d.event.sequence).max().unwrap_or(0);
        let before = group.len();
        group.retain(|draft| draft.event.sequence == newest);

        let mut kept: Vec<Draft> = Vec::new();
        let mut by_start: HashMap<OccurrenceKey, usize> = HashMap::new();
        for draft in group {
            let Ok(key) = draft.shape.start_key() else {
                continue;
            };
            match by_start.get(&key) {
                Some(&index) => {
                    if draft.revision >= kept[index].revision {
                        kept[index] = draft;
                    }
                }
                None => {
                    by_start.insert(key, kept.len());
                    kept.push(draft);
                }
            }
        }
        if kept.len() < before {
            self.warnings.push(format!(
                "{what} appears {before} times under one UID; kept the latest revision"
            ));
        }
        if kept.len() > 1 {
            self.warnings.push(format!(
                "{what} shares its UID with other events; kept all {}",
                kept.len()
            ));
            for (key, index) in by_start {
                let uid = kept[index].event.uid.clone();
                kept[index].event.id = self.event_id(&uid, "start", &key.to_string());
            }
        }
        kept
    }

    fn read_master(&mut self, props: &Props) -> Result<Draft> {
        let (time, start) = self.read_time(props, None)?;
        let shape = Shape {
            all_day: time.is_all_day(),
            start,
        };
        let recurrence = self.read_recurrence(props, &shape)?;
        let uid = uid_of(props);
        let id = self.event_id(&uid, "", "");
        if props.get("UID").is_none() {
            self.warnings.push(format!(
                "{} has no UID; made one from its start and title",
                describe(props)
            ));
        }
        let mut draft = self.read_details(props, id, uid, time, shape);
        draft.event.recurrence = recurrence;
        Ok(draft)
    }

    fn read_override(&mut self, props: &Props, series: Option<&(Event, Shape)>) -> Result<Draft> {
        let recurrence_id = props
            .get("RECURRENCE-ID")
            .ok_or_else(|| Error::InvalidData("no RECURRENCE-ID".to_string()))?;
        let original = self.read_moment(recurrence_id, &recurrence_id.value)?;
        let (time, start) = self.read_time(props, series.map(|(event, _)| &event.time))?;
        let shape = Shape {
            all_day: time.is_all_day(),
            start,
        };
        let key = match series {
            Some((_, series_shape)) => series_shape.key(&original)?,
            None => shape.key(&original)?,
        };
        if recurrence_id
            .param("RANGE")
            .is_some_and(|range| range.eq_ignore_ascii_case("THISANDFUTURE"))
        {
            self.warnings.push(format!(
                "{} changes an occurrence and all later ones; applied to that occurrence only",
                describe(props)
            ));
        }
        let uid = uid_of(props);
        let id = self.event_id(&uid, "occurrence", &key.to_string());
        let mut draft = self.read_details(props, id, uid, time, shape);
        match series {
            Some((event, _)) => {
                draft.event.override_of = Some(OverrideOf {
                    series_id: event.id.clone(),
                    key,
                });
            }
            None => self.warnings.push(format!(
                "{} changes a repeating event that isn't in the feed; shown as a single event",
                describe(props)
            )),
        }
        Ok(draft)
    }

    /// Everything about an event except when it happens.
    fn read_details(
        &mut self,
        props: &Props,
        id: EventId,
        uid: String,
        time: EventTime,
        shape: Shape,
    ) -> Draft {
        let title = clean_text(props.value("SUMMARY"), MAX_TEXT_BYTES).unwrap_or_default();
        let mut event = Event::new(self.calendar_id.clone(), title, time);
        event.id = id;
        event.mirror = crate::mirroring::mark_in(&uid);
        event.uid = uid;
        event.sequence = props
            .value("SEQUENCE")
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(0);
        event.notes = clean_text(props.value("DESCRIPTION"), MAX_NOTES_BYTES);
        event.location = clean_text(props.value("LOCATION"), MAX_TEXT_BYTES);
        event.url = self.read_url(props);
        event.status = match keyword(props.value("STATUS")).as_str() {
            "TENTATIVE" => EventStatus::Tentative,
            "CANCELLED" | "CANCELED" => EventStatus::Cancelled,
            _ => EventStatus::Confirmed,
        };
        let is_free = match props.value("TRANSP") {
            Some(value) => keyword(Some(value)) == "TRANSPARENT",
            None => keyword(props.value("X-MICROSOFT-CDO-BUSYSTATUS")) == "FREE",
        };
        event.availability = if is_free {
            Availability::Free
        } else {
            Availability::Busy
        };
        event.visibility = match keyword(props.value("CLASS")).as_str() {
            "" => Visibility::Default,
            "PUBLIC" => Visibility::Public,
            "CONFIDENTIAL" => Visibility::Confidential,
            // The RFC says to treat a class we don't know as private.
            _ => Visibility::Private,
        };
        event.color = props.value("COLOR").and_then(color::to_hex);
        event.organizer = props.get("ORGANIZER").map(read_person);
        event.attendees = read_attendees(props, event.organizer.as_ref());
        event.attachments = read_attachments(props);
        event.conference = conference::from_properties(props).or_else(|| {
            detect_conference(
                event.location.as_deref(),
                event.notes.as_deref(),
                event.url.as_deref(),
            )
        });
        event.created_at = props.value("CREATED").and_then(read_stamp);
        event.updated_at = props.value("LAST-MODIFIED").and_then(read_stamp);
        let modified = event
            .updated_at
            .or_else(|| props.value("DTSTAMP").and_then(read_stamp));
        Draft {
            revision: (event.sequence, modified),
            event,
            shape,
        }
    }

    /// The event's `URL`, if it is a web address. The app opens it on a click, and an
    /// untrusted feed must not get to open local files, scripts or other apps that way.
    fn read_url(&mut self, props: &Props) -> Option<String> {
        let url = props.value("URL")?.trim();
        if url.is_empty() {
            return None;
        }
        // A shortened URL is a broken one, so an oversized one is left out instead.
        let problem = if !lines::is_web_url(url) {
            "isn't a web address"
        } else if url.len() > MAX_TEXT_BYTES {
            "is too long"
        } else {
            return Some(url.to_string());
        };
        self.warnings.push(format!(
            "{} has a URL that {problem}; ignored it",
            describe(props)
        ));
        None
    }

    /// Reads when an event happens. `series` is the time of the series an override belongs
    /// to; an override that gives no start of its own keeps its original slot and length.
    fn read_time(
        &mut self,
        props: &Props,
        series: Option<&EventTime>,
    ) -> Result<(EventTime, Moment)> {
        let Some(start_prop) = props.get("DTSTART") else {
            return match (props.get("RECURRENCE-ID"), series) {
                (Some(slot), Some(series)) => {
                    let start = self.read_moment(slot, &slot.value)?;
                    same_length(series, start)
                }
                _ => Err(Error::InvalidTime("it has no start time".to_string())),
            };
        };
        let mut start = self.read_moment(start_prop, &start_prop.value)?;
        let mut end = match props.get("DTEND") {
            Some(prop) => Some(self.read_moment(prop, &prop.value)?),
            None => None,
        };

        // Outlook writes some all-day events as midnight to midnight plus this flag.
        let midnight = jiff::civil::Time::midnight();
        if !start.date_only
            && keyword(props.value("X-MICROSOFT-CDO-ALLDAYEVENT")) == "TRUE"
            && start.civil.time() == midnight
            && end.as_ref().is_none_or(|end| end.civil.time() == midnight)
        {
            start.date_only = true;
            if let Some(end) = &mut end {
                end.date_only = true;
            }
        }

        let duration = match (&end, props.value("DURATION")) {
            (None, Some(text)) => Some(Duration::parse(text)?),
            _ => None,
        };
        let time = if start.date_only {
            self.all_day_time(props, &start, end, duration)?
        } else {
            self.timed_time(props, &start, end, duration)?
        };
        Ok((time, start))
    }

    fn all_day_time(
        &mut self,
        props: &Props,
        start: &Moment,
        end: Option<Moment>,
        duration: Option<Duration>,
    ) -> Result<EventTime> {
        let first = start.civil.date();
        let next = days_later(first.to_datetime(jiff::civil::Time::midnight()), 1)?.date();
        let end = match (end, duration) {
            (Some(end), _)
                if end.date_only || end.civil.time() == jiff::civil::Time::midnight() =>
            {
                end.civil.date()
            }
            (Some(end), _) => days_later(end.civil, 1)?.date(),
            (None, Some(duration)) => days_later(start.civil, duration.whole_days())?.date(),
            (None, None) => next,
        };
        if end < first {
            self.warn_backward(props);
        }
        Ok(EventTime::AllDay {
            start: first,
            end: check_year(end.max(next))?,
        })
    }

    fn timed_time(
        &mut self,
        props: &Props,
        start: &Moment,
        end: Option<Moment>,
        duration: Option<Duration>,
    ) -> Result<EventTime> {
        let start_instant = start.instant()?;
        let mut end = match (end, duration) {
            (Some(end), _) if end.date_only => Moment {
                civil: end.civil,
                date_only: false,
                ..start.clone()
            },
            (Some(end), _) => end,
            (None, Some(duration)) => after(start, duration)?,
            (None, None) => start.clone(),
        };
        if end.instant()? < start_instant {
            self.warn_backward(props);
            end = start.clone();
        }
        check_year(end.civil.date())?;
        Ok(EventTime::Timed {
            start: start.civil,
            start_zone: start.zone.clone(),
            end: end.civil,
            end_zone: end.zone,
        })
    }

    fn warn_backward(&mut self, props: &Props) {
        self.warnings.push(format!(
            "{} ends before it starts; ignored its end",
            describe(props)
        ));
    }

    fn read_recurrence(&mut self, props: &Props, shape: &Shape) -> Result<Option<Recurrence>> {
        let recurrence = Recurrence {
            rules: self.read_rules(props, "RRULE"),
            exclusion_rules: self.read_rules(props, "EXRULE"),
            extra_dates: self.read_dates(props, "RDATE", shape),
            excluded_dates: self.read_dates(props, "EXDATE", shape),
        };
        // Exclusions alone don't make an event repeat.
        let repeats = !recurrence.rules.is_empty() || !recurrence.extra_dates.is_empty();
        Ok(repeats.then_some(recurrence))
    }

    fn read_rules(&mut self, props: &Props, name: &str) -> Vec<String> {
        let mut rules = Vec::new();
        for prop in props.all(name) {
            let rule = prop.value.trim();
            if rule.is_empty() {
                continue;
            }
            if rule.len() > MAX_RULE_BYTES || rules.len() == MAX_RULES {
                self.warnings.push(format!(
                    "{} has an oversized {name} or too many of them; ignored the excess",
                    describe(props)
                ));
                continue;
            }
            rules.push(rule.to_string());
        }
        rules
    }

    fn read_dates(&mut self, props: &Props, name: &str, shape: &Shape) -> Vec<OccurrenceKey> {
        let mut keys = Vec::new();
        let mut unreadable = 0;
        let values = props
            .all(name)
            .flat_map(|prop| prop.value.split(',').map(move |value| (prop, value.trim())))
            .filter(|(_, value)| !value.is_empty());
        for (prop, value) in values {
            if keys.len() == MAX_DATES {
                self.warnings.push(format!(
                    "{} has more than {MAX_DATES} {name} values; ignored the rest",
                    describe(props)
                ));
                break;
            }
            // A PERIOD is "start/end" or "start/duration"; only its start names an occurrence.
            let start = value.split('/').next().unwrap_or(value);
            match self
                .read_moment(prop, start)
                .and_then(|moment| shape.key(&moment))
            {
                Ok(key) => keys.push(key),
                Err(_) => unreadable += 1,
            }
        }
        if unreadable > 0 {
            self.warnings.push(format!(
                "{} has {unreadable} unreadable {name} values; ignored them",
                describe(props)
            ));
        }
        keys.sort();
        keys.dedup();
        keys
    }

    /// Reads one date or time, resolving the property's `TZID`.
    fn read_moment(&mut self, prop: &Prop, value: &str) -> Result<Moment> {
        let date_only = prop
            .param("VALUE")
            .is_some_and(|kind| kind.eq_ignore_ascii_case("DATE"));
        let floating = |civil, date_only| Moment {
            civil,
            zone: Zone::Floating,
            tz: None,
            date_only,
        };
        let utc = |civil| Moment {
            civil,
            zone: Zone::utc(),
            tz: Some(TimeZone::UTC),
            date_only: false,
        };
        let moment = match RawMoment::parse(value)? {
            RawMoment::Date(date) => {
                floating(date.to_datetime(jiff::civil::Time::midnight()), true)
            }
            RawMoment::Local(civil) | RawMoment::Utc(civil) if date_only => floating(
                civil.date().to_datetime(jiff::civil::Time::midnight()),
                true,
            ),
            RawMoment::Utc(civil) => utc(civil),
            RawMoment::Local(civil) => match prop.param("TZID").map(str::trim) {
                None | Some("") => floating(civil, false),
                Some(tzid) => match self.zones.resolve(tzid, &mut self.warnings) {
                    Resolved::Named(name, tz) => Moment {
                        civil,
                        zone: Zone::Named(name),
                        tz: Some(tz),
                        date_only: false,
                    },
                    Resolved::Custom(rules) => {
                        utc(to_civil(rules.to_instant(civil)?, &TimeZone::UTC))
                    }
                    Resolved::Unknown => floating(civil, false),
                },
            },
        };
        check_year(moment.civil.date())?;
        Ok(moment)
    }

    /// An ID that is the same every time the feed is read. Lengths are included so that no
    /// two different sets of parts can run together into the same name.
    fn event_id(&self, uid: &str, kind: &str, key: &str) -> EventId {
        let mut name = String::new();
        for part in [self.calendar_id.as_str(), uid, kind, key] {
            // Writing to a String can't fail.
            let _ = write!(name, "{}:{part}", part.len());
        }
        EventId(Uuid::new_v5(&ID_NAMESPACE, name.as_bytes()).to_string())
    }
}

/// Keeps dates well inside the range the engine can compute with, so that adding days or
/// applying a zone later can't fail.
fn check_year(date: Date) -> Result<Date> {
    if (1..=9000).contains(&date.year()) {
        Ok(date)
    } else {
        Err(Error::InvalidTime(format!("{date} is out of range")))
    }
}

/// `start` plus a duration. Days are calendar days and the rest is exact time, per the RFC.
fn after(start: &Moment, duration: Duration) -> Result<Moment> {
    let civil = days_later(start.civil, duration.days)?;
    let Some(tz) = &start.tz else {
        return Ok(Moment {
            civil: seconds_later(civil, duration.seconds)?,
            ..start.clone()
        });
    };
    let instant = to_instant(civil, tz)?
        .checked_add(jiff::SignedDuration::from_secs(duration.seconds))
        .map_err(|e| Error::InvalidTime(e.to_string()))?;
    let end = to_civil(instant, tz);
    if to_instant(end, tz)? == instant {
        return Ok(Moment {
            civil: end,
            ..start.clone()
        });
    }
    // The end falls in the second pass of a repeated hour, which wall time can't say.
    Ok(Moment {
        civil: to_civil(instant, &TimeZone::UTC),
        zone: Zone::utc(),
        tz: Some(TimeZone::UTC),
        date_only: false,
    })
}

/// An event at `start` that is as long as `series` is on the clock.
fn same_length(series: &EventTime, mut start: Moment) -> Result<(EventTime, Moment)> {
    let time = match series {
        EventTime::AllDay {
            start: first,
            end: last,
        } => {
            start.date_only = true;
            let days = last.duration_since(*first).as_hours() / 24;
            EventTime::AllDay {
                start: start.civil.date(),
                end: check_year(days_later(start.civil, days)?.date())?,
            }
        }
        EventTime::Timed {
            start: first,
            start_zone,
            end: last,
            end_zone,
        } => {
            // The slot may be written in UTC or as a bare date; show it in the series' zone.
            if start.date_only {
                start.civil = start.civil.date().to_datetime(first.time());
                start.date_only = false;
            } else if let (Some(tz), Zone::Named(name)) = (&start.tz, start_zone) {
                let zone = TimeZone::get(name).map_err(|e| Error::InvalidTime(e.to_string()))?;
                start.civil = to_civil(to_instant(start.civil, tz)?, &zone);
            }
            start.zone = start_zone.clone();
            start.tz = match start_zone {
                Zone::Floating => None,
                Zone::Named(name) => TimeZone::get(name).ok(),
            };
            let end = seconds_later(start.civil, last.duration_since(*first).as_secs())?;
            check_year(end.date())?;
            EventTime::Timed {
                start: start.civil,
                start_zone: start_zone.clone(),
                end,
                end_zone: end_zone.clone(),
            }
        }
    };
    Ok((time, start))
}

/// The event's `UID`, or one derived from its content when the feed leaves it out.
fn uid_of(props: &Props) -> String {
    match props.value("UID").map(str::trim) {
        Some(uid) if !uid.is_empty() && uid.len() <= MAX_UID_BYTES => uid.to_string(),
        Some(uid) if !uid.is_empty() => Uuid::new_v5(&ID_NAMESPACE, uid.as_bytes()).to_string(),
        _ => {
            let content = format!(
                "{}\n{}",
                props.value("DTSTART").unwrap_or_default(),
                props.value("SUMMARY").unwrap_or_default()
            );
            Uuid::new_v5(&ID_NAMESPACE, content.as_bytes()).to_string()
        }
    }
}

/// How a warning refers to an event.
fn describe(props: &Props) -> String {
    match props.value("SUMMARY").map(str::trim) {
        Some(title) if !title.is_empty() => quoted(title),
        _ => match props.value("UID") {
            Some(uid) => format!("the event with UID {}", quoted(uid)),
            None => "an event with no title or UID".to_string(),
        },
    }
}

/// A short, single-line, quoted form of feed text for a warning.
fn quoted(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    let short: String = line.chars().take(80).collect();
    let more = if short.len() < line.len() { "..." } else { "" };
    format!("\"{short}{more}\"")
}

fn keyword(value: Option<&str>) -> String {
    value.unwrap_or_default().trim().to_ascii_uppercase()
}

/// Trims text and shortens it to at most `max` bytes. Blank text is `None`.
fn clean_text(value: Option<&str>, max: usize) -> Option<String> {
    let text = value?.trim();
    let text = lines::truncate(text, max);
    (!text.is_empty()).then(|| text.replace("\r\n", "\n"))
}

fn read_stamp(value: &str) -> Option<Timestamp> {
    let civil = match RawMoment::parse(value).ok()? {
        RawMoment::Utc(civil) | RawMoment::Local(civil) => civil,
        RawMoment::Date(date) => date.to_datetime(jiff::civil::Time::midnight()),
    };
    // Google stamps events it has no creation time for with the year 0.
    check_year(civil.date()).ok()?;
    to_instant(civil, &TimeZone::UTC).ok()
}

fn read_person(prop: &Prop) -> Person {
    // A `CN` with an unquoted colon pushes part of itself into the value, so look for the
    // address rather than assuming the value starts with it.
    let value = prop.value.trim();
    let address = match value.to_ascii_lowercase().rfind("mailto:") {
        Some(index) => &value[index + "mailto:".len()..],
        None => value,
    };
    let email = [Some(address), prop.param("EMAIL")]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|text| text.contains('@') && !text.contains(['/', ' ']) && text.len() <= 320)
        .map(str::to_string);
    let name = clean_text(prop.param("CN"), MAX_TEXT_BYTES)
        .map(|name| lines::decode_caret(name.trim_matches(['"', '\''])))
        // Google repeats the address as the name when it doesn't know one.
        .filter(|name| !name.is_empty() && Some(name) != email.as_ref());
    Person { name, email }
}

fn read_attendees(props: &Props, organizer: Option<&Person>) -> Vec<Attendee> {
    let organizer_email = organizer.and_then(|person| person.email.as_deref());
    props
        .all("ATTENDEE")
        .take(MAX_ATTENDEES)
        .map(|prop| {
            let person = read_person(prop);
            Attendee {
                rsvp: match keyword(prop.param("PARTSTAT")).as_str() {
                    "ACCEPTED" => RsvpStatus::Accepted,
                    "DECLINED" => RsvpStatus::Declined,
                    "TENTATIVE" => RsvpStatus::Tentative,
                    _ => RsvpStatus::NeedsAction,
                },
                // A feed doesn't say who is reading it.
                is_self: false,
                is_organizer: match (&person.email, organizer_email) {
                    (Some(email), Some(organizer)) => email.eq_ignore_ascii_case(organizer),
                    _ => false,
                },
                is_optional: keyword(prop.param("ROLE")) == "OPT-PARTICIPANT",
                is_resource: matches!(keyword(prop.param("CUTYPE")).as_str(), "ROOM" | "RESOURCE"),
                comment: clean_text(prop.param("X-RESPONSE-COMMENT"), MAX_TEXT_BYTES),
                person,
            }
        })
        .collect()
}

/// Linked attachments. Inline ones and links to anything but the web are left out.
fn read_attachments(props: &Props) -> Vec<Attachment> {
    props
        .all("ATTACH")
        .filter_map(|prop| {
            let url = prop.value.trim();
            if url.len() > MAX_TEXT_BYTES || !lines::is_web_url(url) {
                return None;
            }
            Some(Attachment {
                url: url.to_string(),
                title: ["FILENAME", "X-FILENAME", "X-APPLE-FILENAME"]
                    .iter()
                    .find_map(|name| clean_text(prop.param(name), MAX_TEXT_BYTES)),
                mime_type: clean_text(prop.param("FMTTYPE"), 255),
            })
        })
        .take(MAX_ATTACHMENTS)
        .collect()
}
