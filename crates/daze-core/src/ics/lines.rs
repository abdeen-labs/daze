//! From text to components: unfolding, content lines and `BEGIN`/`END` structure.

use std::borrow::Cow;

use icalendar::parser::Property;

use super::{MAX_EVENTS, MAX_LINE_BYTES, MAX_PROPERTIES, Warnings};

const MAX_ZONES: usize = 1_000;
const MAX_OBSERVANCES: usize = 500;

/// One content line with its parameters. `value` is unescaped when the property holds text.
#[derive(Debug, Clone)]
pub(super) struct Prop {
    pub name: String,
    pub value: String,
    params: Vec<(String, String)>,
}

impl Prop {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn parse(line: &str) -> Option<Self> {
        // The parser decides what to unescape by an uppercase name, but names are
        // case-insensitive.
        let name_end = line.find([':', ';'])?;
        let line: Cow<str> = if line[..name_end].contains(|c: char| c.is_ascii_lowercase()) {
            Cow::Owned(line[..name_end].to_ascii_uppercase() + &line[name_end..])
        } else {
            Cow::Borrowed(line)
        };
        let property = Property::try_from(line.as_ref()).ok()?;
        Some(Self {
            name: property.name.as_str().to_string(),
            value: property.val.as_str().to_string(),
            params: property
                .params
                .iter()
                .map(|param| {
                    let value = param.val.as_ref().map_or("", |value| value.as_str());
                    (param.key.as_str().to_string(), value.to_string())
                })
                .collect(),
        })
    }
}

/// The properties of one component, in feed order.
#[derive(Debug, Clone, Default)]
pub(super) struct Props(Vec<Prop>);

impl Props {
    pub fn get(&self, name: &str) -> Option<&Prop> {
        self.0.iter().find(|prop| prop.name == name)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.get(name).map(|prop| prop.value.as_str())
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> {
        self.0.iter().filter(move |prop| prop.name == name)
    }
}

/// A `VTIMEZONE`.
#[derive(Debug, Clone, Default)]
pub(super) struct RawZone {
    pub props: Props,
    /// Its `STANDARD` and `DAYLIGHT` parts.
    pub observances: Vec<Props>,
}

#[derive(Default)]
pub(super) struct RawFeed {
    pub is_calendar: bool,
    /// Events are missing because the text ended early or the event limit was reached.
    pub truncated: bool,
    pub calendar: Props,
    pub events: Vec<Props>,
    pub zones: Vec<RawZone>,
}

/// The properties the reader uses. Dropping the rest early keeps large feeds cheap.
const EVENT_PROPERTIES: &[&str] = &[
    "ATTACH",
    "ATTENDEE",
    "CLASS",
    "COLOR",
    "CONFERENCE",
    "CREATED",
    "DESCRIPTION",
    "DTEND",
    "DTSTAMP",
    "DTSTART",
    "DURATION",
    "EXDATE",
    "EXRULE",
    "LAST-MODIFIED",
    "LOCATION",
    "ORGANIZER",
    "RDATE",
    "RECURRENCE-ID",
    "RRULE",
    "SEQUENCE",
    "STATUS",
    "SUMMARY",
    "TRANSP",
    "UID",
    "URL",
    "X-GOOGLE-CONFERENCE",
    "X-MICROSOFT-CDO-ALLDAYEVENT",
    "X-MICROSOFT-CDO-BUSYSTATUS",
    "X-MICROSOFT-SKYPETEAMSMEETINGURL",
];

/// Which component the scanner is inside. Components it doesn't read are counted in
/// `nested`, so depth costs nothing and a stray `END` does no harm.
#[derive(Default)]
struct Position {
    event: Option<Props>,
    zone: Option<RawZone>,
    observance: Option<Props>,
    nested: usize,
}

/// Splits a feed into components. Never fails: lines it can't read are ignored.
pub(super) fn scan(text: &str, warnings: &mut Warnings) -> RawFeed {
    let mut feed = RawFeed::default();
    let mut at = Position::default();
    let mut events_over_limit = 0usize;
    let mut open_calendars = 0usize;

    for line in LogicalLines::new(text.trim_start_matches('\u{feff}')) {
        let (text, was_cut) = (line.text.trim_end(), line.was_cut);
        if let Some(name) = strip_marker(text, "BEGIN:") {
            match name.as_str() {
                "VCALENDAR" => {
                    feed.is_calendar = true;
                    open_calendars += 1;
                    abandon(&mut at, warnings);
                }
                "VEVENT" => {
                    abandon(&mut at, warnings);
                    at.event = Some(Props::default());
                }
                "VTIMEZONE" => {
                    abandon(&mut at, warnings);
                    at.zone = Some(RawZone::default());
                }
                "STANDARD" | "DAYLIGHT" if at.zone.is_some() => {
                    at.observance = Some(Props::default());
                }
                _ => at.nested += 1,
            }
            continue;
        }
        if let Some(name) = strip_marker(text, "END:") {
            match name.as_str() {
                "VCALENDAR" => {
                    open_calendars = open_calendars.saturating_sub(1);
                    abandon(&mut at, warnings);
                }
                "VEVENT" => {
                    at.nested = 0;
                    if let Some(event) = at.event.take() {
                        if feed.events.len() < MAX_EVENTS {
                            feed.events.push(event);
                        } else {
                            events_over_limit += 1;
                        }
                    }
                }
                "VTIMEZONE" => {
                    at.nested = 0;
                    at.observance = None;
                    if let Some(zone) = at.zone.take()
                        && feed.zones.len() < MAX_ZONES
                    {
                        feed.zones.push(zone);
                    }
                }
                "STANDARD" | "DAYLIGHT" if at.zone.is_some() => {
                    if let (Some(zone), Some(observance)) = (&mut at.zone, at.observance.take())
                        && zone.observances.len() < MAX_OBSERVANCES
                    {
                        zone.observances.push(observance);
                    }
                }
                _ => at.nested = at.nested.saturating_sub(1),
            }
            continue;
        }
        if at.nested > 0 || !feed.is_calendar {
            continue;
        }
        // Once the limit is reached there is no point in reading more events.
        if at.event.is_some() && feed.events.len() >= MAX_EVENTS {
            continue;
        }
        let Some(prop) = Prop::parse(text) else {
            continue;
        };
        if let Some(event) = &mut at.event {
            if !EVENT_PROPERTIES.contains(&prop.name.as_str()) || is_inline_attachment(&prop) {
                continue;
            }
            if was_cut {
                warnings.push(format!(
                    "Cut an overlong {} line in {}",
                    prop.name,
                    super::describe(event)
                ));
            }
            if event.0.len() < MAX_PROPERTIES {
                event.0.push(prop);
            } else if event.0.len() == MAX_PROPERTIES {
                warnings.push(format!(
                    "{} has more than {MAX_PROPERTIES} properties; ignored the rest",
                    super::describe(event)
                ));
                // One past the limit marks the warning as given; nothing reads this name.
                event.0.push(Prop {
                    name: String::new(),
                    value: String::new(),
                    params: Vec::new(),
                });
            }
        } else {
            let props = match (&mut at.observance, &mut at.zone) {
                (Some(observance), _) => observance,
                (None, Some(zone)) => &mut zone.props,
                (None, None) => &mut feed.calendar,
            };
            if props.0.len() < 1_000 {
                props.0.push(prop);
            }
        }
    }

    if at.event.is_some() || (feed.is_calendar && open_calendars > 0) {
        abandon(&mut at, warnings);
        feed.truncated = true;
        warnings.push("The feed ends early; some events may be missing");
    }
    if events_over_limit > 0 {
        feed.truncated = true;
        warnings.push(format!(
            "The feed has more than {MAX_EVENTS} events; ignored the last {events_over_limit}"
        ));
    }
    feed
}

/// Leaves whatever component is open, reporting an event that never got its `END`.
fn abandon(at: &mut Position, warnings: &mut Warnings) {
    if let Some(event) = &at.event {
        warnings.push(format!(
            "Skipped {}: it is incomplete",
            super::describe(event)
        ));
    }
    *at = Position::default();
}

fn is_inline_attachment(prop: &Prop) -> bool {
    prop.name == "ATTACH" && !is_web_url(prop.value.trim())
}

/// The uppercase component name of a `BEGIN:` or `END:` line.
fn strip_marker(line: &str, marker: &str) -> Option<String> {
    let head = line.get(..marker.len())?;
    head.eq_ignore_ascii_case(marker)
        .then(|| truncate(line[marker.len()..].trim(), 64).to_ascii_uppercase())
}

pub(super) fn is_web_url(url: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    })
}

/// The longest prefix of at most `max` bytes that doesn't split a character.
pub(super) fn truncate(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

/// Undoes RFC 6868 escaping, which parameter values use for quotes and line breaks.
pub(super) fn decode_caret(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let decoded = match (c, chars.peek()) {
            ('^', Some('n')) => Some('\n'),
            ('^', Some('^')) => Some('^'),
            ('^', Some('\'')) => Some('"'),
            _ => None,
        };
        if decoded.is_some() {
            chars.next();
        }
        out.push(decoded.unwrap_or(c));
    }
    out
}

/// A content line with its folds removed.
struct LogicalLine<'a> {
    text: Cow<'a, str>,
    /// It was longer than [`MAX_LINE_BYTES`] and lost its tail.
    was_cut: bool,
}

/// Unfolds lazily, so a feed is never copied whole.
struct LogicalLines<'a> {
    physical: std::iter::Peekable<std::str::Split<'a, char>>,
}

impl<'a> LogicalLines<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            physical: text.split('\n').peekable(),
        }
    }
}

impl<'a> Iterator for LogicalLines<'a> {
    type Item = LogicalLine<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let first = self.physical.next()?;
        let first = first.strip_suffix('\r').unwrap_or(first);
        let mut text = Cow::Borrowed(truncate(first, MAX_LINE_BYTES));
        let mut was_cut = text.len() < first.len();
        while let Some(next) = self.physical.next_if(|line| line.starts_with([' ', '\t'])) {
            let next = &next[1..];
            let next = next.strip_suffix('\r').unwrap_or(next);
            if was_cut {
                continue;
            }
            let room = MAX_LINE_BYTES - text.len();
            let piece = truncate(next, room);
            was_cut = piece.len() < next.len();
            text.to_mut().push_str(piece);
        }
        Some(LogicalLine { text, was_cut })
    }
}
