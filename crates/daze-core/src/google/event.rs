//! Bidirectional conversion between Google Calendar API event JSON and [`Event`].
//!
//! Unrecognized fields never fail parsing: the raw JSON is preserved in [`Event::raw`], and
//! only user-modified fields are patched back.
//!
//! https://developers.google.com/workspace/calendar/api/v3/reference/events

use std::collections::{BTreeMap, HashSet};

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};

use crate::calls::detect_conference;
use crate::error::{DraftField, Error, Result};
use crate::model::{
    AlertSpec, Attachment, Attendee, AutoDecline, Availability, Calendar, Conference, Event,
    EventAlerts, EventId, EventStatus, EventTime, EventType, Mirror, OccurrenceKey, OverrideOf,
    Person, Recurrence, RsvpStatus, TypeDetails, Visibility, WorkPlace, Zone, to_civil, to_instant,
};

/// "The maximum number of override reminders is 5", by email included.
pub const MOST_REMINDERS: usize = 5;
/// "Valid values are between 0 and 40320 (4 weeks in minutes)."
pub const MOST_REMINDER_MINUTES: u32 = 40_320;
const MINUTES_PER_DAY: u32 = 24 * 60;

/// The colors an event can have, by Google's number for each.
pub type Palette = BTreeMap<String, String>;

/// What reading an event takes besides the event.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    pub calendar: &'a Calendar,
    pub palette: &'a Palette,
}

pub fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

pub fn is_cancelled(resource: &Value) -> bool {
    resource["status"] == "cancelled"
}

/// The series that an occurrence with content of its own belongs to.
pub fn series_of(resource: &Value) -> Option<&str> {
    resource["recurringEventId"].as_str()
}

/// The ID Google gives one occurrence of a series. Its form isn't documented, so this is only
/// a first guess: when Google doesn't know it, the occurrence is looked up by its time.
pub fn instance_id(series: &str, key: &OccurrenceKey) -> String {
    format!("{series}_{key}")
}

/// A new event ID. Google allows "characters used in base32hex encoding", lowercase.
pub fn new_event_id() -> String {
    let mut bits = uuid::Uuid::new_v4().as_u128();
    let mut id = String::with_capacity(26);
    for _ in 0..26 {
        id.push(char::from(
            b"0123456789abcdefghijklmnopqrstuv"[(bits & 31) as usize],
        ));
        bits >>= 5;
    }
    id
}

/// Private extended property key storing a copy's marker ("Properties that are private to the
/// copy of the event that appears on this calendar").
const MIRROR: &str = "dazeMirror";

pub fn read_mirror(resource: &Value) -> Option<Mirror> {
    let value = resource["extendedProperties"]["private"][MIRROR].as_str()?;
    let (rule, source) = value.split_once('.')?;
    Some(Mirror {
        rule: rule.to_string(),
        source: source.to_string(),
    })
}

/// Returns whether `event`'s raw Google payload reports `email` as the creator (case-insensitive).
pub fn is_created_by(event: &Event, email: &str) -> bool {
    let raw = event.raw.as_deref();
    let raw: Option<Value> = raw.and_then(|raw| serde_json::from_str(raw).ok());
    raw.is_some_and(|raw| {
        let creator = raw["creator"]["email"].as_str();
        creator.is_some_and(|creator| creator.eq_ignore_ascii_case(email))
    })
}

/// The occurrence that `originalStartTime` names.
pub fn read_key(original: &Value) -> Option<OccurrenceKey> {
    if let Some(date) = original["date"].as_str() {
        return date.parse().ok().map(OccurrenceKey::Date);
    }
    let instant = read_moment(original, "UTC")?;
    Timestamp::from_second(instant.instant()?.as_second())
        .ok()
        .map(OccurrenceKey::Instant)
}

pub fn write_key(key: &OccurrenceKey) -> Value {
    match key {
        OccurrenceKey::Date(date) => json!({ "date": date.to_string() }),
        OccurrenceKey::Instant(instant) => json!({ "dateTime": instant.to_string() }),
        OccurrenceKey::Floating(civil) => json!({ "dateTime": format!("{civil}Z") }),
    }
}

struct Moment {
    civil: DateTime,
    zone: String,
}

impl Moment {
    fn instant(&self) -> Option<Timestamp> {
        to_instant(self.civil, &TimeZone::get(&self.zone).ok()?).ok()
    }
}

/// `dateTime` as a time on the clock of `timeZone`, or of `fallback` when there is none or it
/// isn't one Daze knows.
fn read_moment(value: &Value, fallback: &str) -> Option<Moment> {
    let known = |name: &str| {
        TimeZone::get(name)
            .ok()
            .map(|zone| (zone, name.to_string()))
    };
    let (zone, name) = value["timeZone"]
        .as_str()
        .and_then(known)
        .or_else(|| known(fallback))
        .unwrap_or_else(|| (TimeZone::UTC, "UTC".to_string()));
    let text = value["dateTime"].as_str()?;
    let civil = match text.parse::<Timestamp>() {
        Ok(instant) => to_civil(instant, &zone),
        // Without an offset, which "is required unless a time zone is explicitly specified".
        Err(_) => text.parse().ok()?,
    };
    Some(Moment { civil, zone: name })
}

pub fn read_time(resource: &Value, calendar_zone: &str) -> Option<EventTime> {
    let (start, end) = (&resource["start"], &resource["end"]);
    if let Some(first) = start["date"].as_str() {
        let first: Date = first.parse().ok()?;
        let next = first.tomorrow().ok()?;
        let end = end["date"].as_str().and_then(|end| end.parse().ok());
        return Some(EventTime::AllDay {
            start: first,
            end: end.unwrap_or(next).max(next),
        });
    }
    let start = read_moment(start, calendar_zone)?;
    let end = read_moment(end, &start.zone).unwrap_or(Moment {
        civil: start.civil,
        zone: start.zone.clone(),
    });
    Some(EventTime::Timed {
        start: start.civil,
        start_zone: Zone::Named(start.zone),
        end: end.civil,
        end_zone: Zone::Named(end.zone),
    })
}

/// The time without zones that float, which Google doesn't have.
pub fn anchored(time: &EventTime, device_zone: &str) -> EventTime {
    let named = |zone: &Zone| match zone {
        Zone::Floating => Zone::named(device_zone),
        named => named.clone(),
    };
    match time {
        EventTime::Timed {
            start,
            start_zone,
            end,
            end_zone,
        } => EventTime::Timed {
            start: *start,
            start_zone: named(start_zone),
            end: *end,
            end_zone: named(end_zone),
        },
        all_day => all_day.clone(),
    }
}

/// `start` and `end`. The time on the clock goes with its zone and no offset, so that Google
/// keeps the hour the user sees. The nulls clear the other form when an event becomes all-day
/// or stops being it.
fn write_time(time: &EventTime) -> (Value, Value) {
    let day = |date: &Date| json!({ "date": date.to_string(), "dateTime": null, "timeZone": null });
    let moment = |civil: &DateTime, zone: &Zone| {
        let zone = match zone {
            Zone::Named(name) => name.as_str(),
            Zone::Floating => "UTC",
        };
        let civil = civil.strftime("%Y-%m-%dT%H:%M:%S").to_string();
        json!({ "date": null, "dateTime": civil, "timeZone": zone })
    };
    match time {
        EventTime::AllDay { start, end } => (day(start), day(end)),
        EventTime::Timed {
            start,
            start_zone,
            end,
            end_zone,
        } => (moment(start, start_zone), moment(end, end_zone)),
    }
}

/// Splits `NAME;PARAM=X:VALUE`.
fn split_line(line: &str) -> Option<(String, &str, &str)> {
    let (head, value) = line.split_once(':')?;
    let (name, parameters) = head.split_once(';').unwrap_or((head, ""));
    Some((name.trim().to_ascii_uppercase(), parameters, value.trim()))
}

fn read_dates(parameters: &str, value: &str, start: &EventTime) -> Option<Vec<OccurrenceKey>> {
    let named = parameters.split(';').find_map(|p| p.strip_prefix("TZID="));
    let zone = match (named, start.start_zone()) {
        (Some(name), _) => TimeZone::get(name).ok()?,
        (None, Zone::Named(name)) => TimeZone::get(name).ok()?,
        (None, Zone::Floating) => TimeZone::UTC,
    };
    let second = |instant: Timestamp| Timestamp::from_second(instant.as_second()).ok();
    value
        .split(',')
        .map(|one| {
            let key: OccurrenceKey = one.trim().parse().ok()?;
            Some(match (key, start) {
                (OccurrenceKey::Date(date), EventTime::Timed { start, .. }) => {
                    let civil = date.to_datetime(start.time());
                    OccurrenceKey::Instant(second(to_instant(civil, &zone).ok()?)?)
                }
                (OccurrenceKey::Floating(civil), EventTime::AllDay { .. }) => {
                    OccurrenceKey::Date(civil.date())
                }
                (OccurrenceKey::Instant(instant), EventTime::AllDay { .. }) => {
                    OccurrenceKey::Date(to_civil(instant, &TimeZone::UTC).date())
                }
                (OccurrenceKey::Floating(civil), EventTime::Timed { .. }) => {
                    OccurrenceKey::Instant(to_instant(civil, &zone).ok()?)
                }
                (key, _) => key,
            })
        })
        .collect()
}

/// The repeat rule, and the lines that say something Daze doesn't know.
pub fn read_recurrence(resource: &Value, start: &EventTime) -> (Option<Recurrence>, Vec<String>) {
    let mut recurrence = Recurrence::default();
    let mut unknown = Vec::new();
    let lines = resource["recurrence"].as_array();
    for line in lines.into_iter().flatten().filter_map(Value::as_str) {
        let known = split_line(line).and_then(|(name, parameters, value)| {
            match name.as_str() {
                "RRULE" => recurrence.rules.push(value.to_string()),
                "EXRULE" => recurrence.exclusion_rules.push(value.to_string()),
                "RDATE" => recurrence
                    .extra_dates
                    .extend(read_dates(parameters, value, start)?),
                "EXDATE" => recurrence
                    .excluded_dates
                    .extend(read_dates(parameters, value, start)?),
                _ => return None,
            }
            Some(())
        });
        if known.is_none() {
            unknown.push(line.to_string());
        }
    }
    let repeats = !recurrence.rules.is_empty() || !recurrence.extra_dates.is_empty();
    (repeats.then_some(recurrence), unknown)
}

fn write_recurrence(recurrence: Option<&Recurrence>, unknown: Vec<String>) -> Value {
    let Some(recurrence) = recurrence else {
        return Value::Null;
    };
    let dates = |name: &str, keys: &[OccurrenceKey]| {
        let days = matches!(keys.first(), Some(OccurrenceKey::Date(_)));
        let list: Vec<String> = keys.iter().map(OccurrenceKey::to_string).collect();
        let kind = if days { ";VALUE=DATE" } else { "" };
        (!list.is_empty()).then(|| format!("{name}{kind}:{}", list.join(",")))
    };
    let mut lines: Vec<String> = Vec::new();
    lines.extend(recurrence.rules.iter().map(|rule| format!("RRULE:{rule}")));
    let exclusions = recurrence.exclusion_rules.iter();
    lines.extend(exclusions.map(|rule| format!("EXRULE:{rule}")));
    lines.extend(dates("RDATE", &recurrence.extra_dates));
    lines.extend(dates("EXDATE", &recurrence.excluded_dates));
    lines.extend(unknown);
    json!(lines)
}

/// Notes as text. Google's can contain HTML, which its own editor writes.
pub fn read_notes(description: &str) -> String {
    const TAGS: [&str; 16] = [
        "<br", "<p>", "<p ", "</", "<b>", "<i>", "<u>", "<ul", "<ol", "<li", "<a ", "<span",
        "<div", "<html", "<h1", "<h2",
    ];
    let lower = description.to_ascii_lowercase();
    if !TAGS.iter().any(|tag| lower.contains(tag)) {
        return description.to_string();
    }
    let mut out = String::new();
    let mut link: Option<(String, usize)> = None;
    let mut rest = description;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let Some(length) = rest[at..].find('>') else {
            rest = &rest[at..];
            break;
        };
        let tag = &rest[at + 1..at + length];
        let name: String = tag
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '/')
            .collect::<String>()
            .to_ascii_lowercase();
        match name.trim_end_matches('/') {
            "br" | "/p" | "/div" | "/li" | "/ul" | "/ol" | "/h1" | "/h2" | "/h3" => out.push('\n'),
            "li" => out.push_str("- "),
            "a" => {
                let address = tag.split(['"', '\'']).nth(1).unwrap_or_default();
                link = Some((address.to_string(), out.len()));
            }
            "/a" => {
                if let Some((address, from)) = link.take()
                    && address.starts_with("http")
                    && !out[from..].contains(address.trim_end_matches('/'))
                {
                    out.push_str(&format!(" ({address})"));
                }
            }
            _ => {}
        }
        rest = &rest[at + length + 1..];
    }
    out.push_str(rest);
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        // Last, or "&amp;lt;" would be decoded twice.
        .replace("&amp;", "&");
    decoded.trim().to_string()
}

pub fn read_visibility(resource: &Value) -> Visibility {
    match resource["visibility"].as_str() {
        Some("public") => Visibility::Public,
        Some("private") => Visibility::Private,
        // "The event is private. This value is provided for compatibility reasons."
        Some("confidential") => Visibility::Confidential,
        _ => Visibility::Default,
    }
}

pub fn read_rsvp(attendee: &Value) -> RsvpStatus {
    match attendee["responseStatus"].as_str() {
        Some("accepted") => RsvpStatus::Accepted,
        Some("declined") => RsvpStatus::Declined,
        Some("tentative") => RsvpStatus::Tentative,
        _ => RsvpStatus::NeedsAction,
    }
}

pub fn write_rsvp(rsvp: RsvpStatus) -> &'static str {
    match rsvp {
        RsvpStatus::Accepted => "accepted",
        RsvpStatus::Declined => "declined",
        RsvpStatus::Tentative => "tentative",
        RsvpStatus::NeedsAction => "needsAction",
    }
}

fn read_attendee(attendee: &Value) -> Attendee {
    Attendee {
        person: Person {
            name: text(&attendee["displayName"]),
            email: text(&attendee["email"]),
        },
        rsvp: read_rsvp(attendee),
        is_self: attendee["self"] == true,
        is_organizer: attendee["organizer"] == true,
        is_optional: attendee["optional"] == true,
        is_resource: attendee["resource"] == true,
        comment: text(&attendee["comment"]),
    }
}

/// The link that joins the meeting: Google's own list of ways in first, and then a link in
/// the text, for meetings elsewhere.
fn read_conference(resource: &Value) -> Option<Conference> {
    let data = &resource["conferenceData"];
    let video = data["entryPoints"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["entryPointType"] == "video")
        .and_then(|entry| text(&entry["uri"]));
    if let Some(url) = video.or_else(|| text(&resource["hangoutLink"])) {
        return Some(Conference {
            url,
            label: text(&data["conferenceSolution"]["name"])
                .or_else(|| Some("Google Meet".to_string())),
        });
    }
    if data["createRequest"].is_object()
        && data["createRequest"]["status"]["statusCode"] != "failure"
    {
        return Some(Conference::requested());
    }
    detect_conference(
        resource["location"].as_str(),
        resource["description"].as_str(),
        resource["source"]["url"].as_str(),
    )
}

fn read_type(resource: &Value) -> EventType {
    match resource["eventType"].as_str() {
        Some("focusTime") => EventType::FocusTime,
        Some("outOfOffice") => EventType::OutOfOffice,
        Some("workingLocation") => EventType::WorkingLocation,
        Some("birthday") => EventType::Birthday,
        Some("fromGmail") => EventType::FromGmail,
        _ => EventType::Default,
    }
}

/// Returns whether a Google birthday-type event represents a non-birthday date (such as an
/// anniversary or custom contact date).
pub fn marks_another_date(event: &Event) -> bool {
    let raw = event.raw.as_deref();
    let resource = raw.and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    resource.is_some_and(|resource| {
        matches!(
            resource["birthdayProperties"]["type"].as_str(),
            Some("anniversary" | "custom" | "other")
        )
    })
}

fn write_type(kind: EventType) -> &'static str {
    match kind {
        EventType::Default => "default",
        EventType::FocusTime => "focusTime",
        EventType::OutOfOffice => "outOfOffice",
        EventType::WorkingLocation => "workingLocation",
        EventType::Birthday => "birthday",
        EventType::FromGmail => "fromGmail",
    }
}

pub fn read_details(resource: &Value) -> Option<TypeDetails> {
    let decline = |details: &Value| match details["autoDeclineMode"].as_str() {
        Some("declineAllConflictingInvitations") => AutoDecline::AllConflicts,
        Some("declineOnlyNewConflictingInvitations") => AutoDecline::NewConflicts,
        _ => AutoDecline::Nothing,
    };
    match read_type(resource) {
        EventType::FocusTime => {
            let details = &resource["focusTimeProperties"];
            Some(TypeDetails::FocusTime {
                decline: decline(details),
                decline_message: text(&details["declineMessage"]),
                do_not_disturb: details["chatStatus"] == "doNotDisturb",
            })
        }
        EventType::OutOfOffice => {
            let details = &resource["outOfOfficeProperties"];
            Some(TypeDetails::OutOfOffice {
                decline: decline(details),
                decline_message: text(&details["declineMessage"]),
            })
        }
        EventType::WorkingLocation => {
            let details = &resource["workingLocationProperties"];
            Some(TypeDetails::WorkingLocation(
                match details["type"].as_str() {
                    Some("officeLocation") => WorkPlace::Office {
                        label: text(&details["officeLocation"]["label"]),
                    },
                    Some("customLocation") => WorkPlace::Custom {
                        label: text(&details["customLocation"]["label"]),
                    },
                    _ => WorkPlace::Home,
                },
            ))
        }
        _ => None,
    }
}

fn write_details(details: &TypeDetails) -> Value {
    let mode = |decline: &AutoDecline| match decline {
        AutoDecline::Nothing => "declineNone",
        AutoDecline::AllConflicts => "declineAllConflictingInvitations",
        AutoDecline::NewConflicts => "declineOnlyNewConflictingInvitations",
    };
    match details {
        TypeDetails::FocusTime {
            decline,
            decline_message,
            do_not_disturb,
        } => json!({ "focusTimeProperties": {
            "autoDeclineMode": mode(decline),
            "declineMessage": decline_message,
            "chatStatus": if *do_not_disturb { "doNotDisturb" } else { "available" },
        }}),
        TypeDetails::OutOfOffice {
            decline,
            decline_message,
        } => json!({ "outOfOfficeProperties": {
            "autoDeclineMode": mode(decline),
            "declineMessage": decline_message,
        }}),
        TypeDetails::WorkingLocation(place) => {
            let properties = match place {
                WorkPlace::Home => json!({ "type": "homeOffice", "homeOffice": {} }),
                WorkPlace::Office { label } => {
                    json!({ "type": "officeLocation", "officeLocation": { "label": label } })
                }
                WorkPlace::Custom { label } => {
                    json!({ "type": "customLocation", "customLocation": { "label": label } })
                }
            };
            json!({ "workingLocationProperties": properties })
        }
    }
}

// ----- Alerts ------------------------------------------------------------------------------

/// The alert as minutes before the start, if that is what Google would make of it.
///
/// Google knows whole minutes before the start, up to four weeks. For an all-day event that
/// is counted from the midnight its first day begins, so "9:00 the day before" is 900 minutes
/// and "9:00 on the day" can't be said. On a timed event a time of day would be another
/// number of minutes for every event that moves, so it stays in Daze.
fn as_reminder(spec: &AlertSpec, all_day: bool) -> Option<u32> {
    let minutes = match *spec {
        AlertSpec::Before { minutes } => minutes,
        AlertSpec::OnDay {
            days_before,
            minute_of_day,
        } if all_day => days_before
            .checked_mul(MINUTES_PER_DAY)?
            .checked_sub(minute_of_day.into())?,
        AlertSpec::OnDay { .. } => return None,
    };
    (minutes <= MOST_REMINDER_MINUTES).then_some(minutes)
}

fn from_reminder(minutes: u32, all_day: bool) -> AlertSpec {
    if !all_day {
        return AlertSpec::Before { minutes };
    }
    let days_before = minutes.div_ceil(MINUTES_PER_DAY);
    AlertSpec::OnDay {
        days_before,
        minute_of_day: (days_before * MINUTES_PER_DAY - minutes) as u16,
    }
}

fn popups(overrides: &Value) -> Vec<u32> {
    let overrides = overrides.as_array().into_iter().flatten();
    overrides
        .filter(|one| one["method"] == "popup")
        .filter_map(|one| u32::try_from(one["minutes"].as_u64()?).ok())
        .collect()
}

/// The reminder list for these alerts. What is by email stays, since Daze doesn't show it,
/// and takes up its places. The alerts closest to the start get the others.
pub fn write_reminders(specs: &[AlertSpec], all_day: bool, before: &Value) -> Value {
    let mut list: Vec<Value> = before
        .as_array()
        .into_iter()
        .flatten()
        .filter(|one| one["method"] != "popup")
        .cloned()
        .collect();
    let mut minutes: Vec<u32> = specs
        .iter()
        .filter_map(|spec| as_reminder(spec, all_day))
        .collect();
    minutes.sort_unstable();
    minutes.dedup();
    let room = MOST_REMINDERS.saturating_sub(list.len());
    list.extend(
        minutes
            .into_iter()
            .take(room)
            .map(|minutes| json!({ "method": "popup", "minutes": minutes })),
    );
    json!(list)
}

/// The alerts after Google's list changed from `before` to `after`: Google's, and those of
/// Daze's that Google's list never had.
pub fn merge_alerts(
    specs: &[AlertSpec],
    before: &Value,
    after: &Value,
    all_day: bool,
) -> Vec<AlertSpec> {
    let (old, new) = (popups(before), popups(after));
    let mut merged: Vec<AlertSpec> = specs
        .iter()
        .filter(|spec| match as_reminder(spec, all_day) {
            Some(minutes) => new.contains(&minutes) || !old.contains(&minutes),
            None => true,
        })
        .copied()
        .collect();
    for minutes in new {
        if !merged
            .iter()
            .any(|spec| as_reminder(spec, all_day) == Some(minutes))
        {
            merged.push(from_reminder(minutes, all_day));
        }
    }
    merged
}

fn read_alerts(resource: &Value, all_day: bool, previous: Option<(&Event, &Value)>) -> EventAlerts {
    // While Google's list stays the same, Daze's own alerts do too: Google can't say which of
    // them it doesn't have.
    if let Some((event, raw)) = previous
        && canonical_reminders(raw) == canonical_reminders(resource)
    {
        return event.alerts.clone();
    }
    let reminders = &resource["reminders"];
    // Absent on events that were never given any, which follow the default.
    if reminders["useDefault"] != false {
        return EventAlerts::Inherit;
    }
    let none = Value::Null;
    let (specs, before) = match previous {
        Some((event, raw)) => match &event.alerts {
            EventAlerts::Custom(specs) => (specs.as_slice(), &raw["reminders"]["overrides"]),
            EventAlerts::Inherit => (&[][..], &none),
        },
        None => (&[][..], &none),
    };
    EventAlerts::Custom(merge_alerts(
        specs,
        before,
        &reminders["overrides"],
        all_day,
    ))
}

/// Whether the event has alerts of its own that another device wouldn't get from Google: more
/// than fit, or of a kind that comes back as another one.
pub fn has_alerts_beyond_google(event: &Event) -> bool {
    let EventAlerts::Custom(specs) = &event.alerts else {
        return false;
    };
    let raw: Value = event
        .raw
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let all_day = event.time.is_all_day();
    let list = write_reminders(specs, all_day, &raw["reminders"]["overrides"]);
    let back: HashSet<AlertSpec> = popups(&list)
        .into_iter()
        .map(|minutes| from_reminder(minutes, all_day))
        .collect();
    back != specs.iter().copied().collect()
}

/// The alerts that Google has for the event, without what only Daze knows.
pub fn alerts_at_google(event: &Event) -> EventAlerts {
    let raw = event.raw.as_deref();
    match raw.and_then(|raw| serde_json::from_str::<Value>(raw).ok()) {
        Some(resource) => read_alerts(&resource, event.time.is_all_day(), None),
        None => EventAlerts::Inherit,
    }
}

pub fn canonical_reminders(resource: &Value) -> Value {
    let reminders = &resource["reminders"];
    if reminders["useDefault"] != false {
        return json!("default");
    }
    let overrides = reminders["overrides"].as_array().into_iter().flatten();
    let mut list: Vec<(String, u64)> = overrides
        .map(|one| {
            let method = one["method"].as_str().unwrap_or_default().to_string();
            (method, one["minutes"].as_u64().unwrap_or(0))
        })
        .collect();
    list.sort();
    json!(list)
}

// ----- Whole events ------------------------------------------------------------------------

fn timestamp(value: &Value) -> Option<Timestamp> {
    value.as_str()?.parse().ok()
}

impl Reader<'_> {
    fn zone(&self) -> &str {
        self.calendar
            .google
            .as_ref()
            .and_then(|google| google.time_zone.as_deref())
            .unwrap_or("UTC")
    }

    pub fn time(&self, resource: &Value) -> Option<EventTime> {
        read_time(resource, self.zone())
    }

    /// The row for a resource. `previous` is the one it replaces, for what only Daze knows.
    /// `None` when the resource has no ID or no usable time.
    pub fn event(&self, resource: &Value, previous: Option<&Event>) -> Option<Event> {
        let id = resource["id"].as_str()?;
        let calendar_id = &self.calendar.id;
        let series = series_of(resource);
        let key = read_key(&resource["originalStartTime"]);
        let time = self.time(resource).or_else(|| {
            // A canceled occurrence may include only its ID, series ID, and originalStartTime.
            let time = json!({
                "start": resource["originalStartTime"],
                "end": resource["originalStartTime"],
            });
            series.and_then(|_| self.time(&time))
        })?;
        let old_raw: Option<Value> = previous
            .and_then(|event| event.raw.as_deref())
            .and_then(|raw| serde_json::from_str(raw).ok());
        let (recurrence, _) = read_recurrence(resource, &time);
        let mut event = Event::new(calendar_id.clone(), "", time);
        event.id = EventId::for_provider(calendar_id, id);
        event.uid = series.unwrap_or(id).to_string();
        event.remote_id = Some(id.to_string());
        event.etag = text(&resource["etag"]);
        event.sequence = resource["sequence"].as_i64().unwrap_or(0);
        event.title = text(&resource["summary"]).unwrap_or_else(|| {
            // Someone else's event of which only the time may be seen.
            let hidden = self
                .calendar
                .google
                .as_ref()
                .is_some_and(|google| google.role == crate::model::AccessRole::FreeBusy);
            if hidden {
                "Busy".to_string()
            } else {
                String::new()
            }
        });
        event.notes = text(&resource["description"]).map(|notes| read_notes(&notes));
        event.location = text(&resource["location"]);
        event.url = text(&resource["source"]["url"]);
        event.override_of = match (series, key) {
            (Some(series), Some(key)) => Some(OverrideOf {
                series_id: EventId::for_provider(calendar_id, series),
                key,
            }),
            _ => None,
        };
        event.recurrence = recurrence.filter(|_| event.override_of.is_none());
        event.status = match resource["status"].as_str() {
            Some("cancelled") => EventStatus::Cancelled,
            Some("tentative") => EventStatus::Tentative,
            _ => EventStatus::Confirmed,
        };
        event.availability = if resource["transparency"] == "transparent" {
            Availability::Free
        } else {
            Availability::Busy
        };
        event.visibility = read_visibility(resource);
        event.event_type = read_type(resource);
        event.type_details = read_details(resource);
        event.color = resource["colorId"]
            .as_str()
            .and_then(|id| self.palette.get(id).cloned());
        let organizer = &resource["organizer"];
        event.organizer = organizer.is_object().then(|| Person {
            name: text(&organizer["displayName"]),
            email: text(&organizer["email"]),
        });
        let attendees = resource["attendees"].as_array().into_iter().flatten();
        event.attendees = attendees.map(read_attendee).collect();
        event.conference = read_conference(resource);
        let attachments = resource["attachments"].as_array().into_iter().flatten();
        event.attachments = attachments
            .filter_map(|one| {
                Some(Attachment {
                    url: text(&one["fileUrl"])?,
                    title: text(&one["title"]),
                    mime_type: text(&one["mimeType"]),
                })
            })
            .collect();
        event.alerts = read_alerts(
            resource,
            event.time.is_all_day(),
            previous.zip(old_raw.as_ref()),
        );
        // User-duplicated events inherit the extended property but get a new ID; ignore stale markers.
        event.mirror = read_mirror(resource)
            .filter(|mark| crate::mirroring::mark_in(&event.uid).as_ref() == Some(mark));
        event.created_at = timestamp(&resource["created"]);
        event.updated_at = timestamp(&resource["updated"]);
        event.raw = Some(resource.to_string());
        Some(event)
    }
}

/// The color of the palette closest to this one.
pub fn color_id(color: &str, palette: &Palette) -> Result<String> {
    let parts = |color: &str| -> Option<[i32; 3]> {
        let hex = color.strip_prefix('#')?;
        let part = |at: usize| i32::from_str_radix(hex.get(at..at + 2)?, 16).ok();
        Some([part(0)?, part(2)?, part(4)?])
    };
    let wanted = parts(color).ok_or_else(|| Error::InvalidData("invalid hex color".to_string()))?;
    palette
        .iter()
        .filter_map(|(id, color)| {
            let color = parts(color)?;
            let distance: i32 = (0..3).map(|i| (color[i] - wanted[i]).pow(2)).sum();
            Some((distance, id))
        })
        .min()
        .map(|(_, id)| id.clone())
        .ok_or_else(|| {
            Error::InvalidData("Google event colors are not loaded yet; try again".to_string())
                .about(DraftField::Color)
        })
}

/// Pieces of the resource for single fields, in the form a PATCH takes: null removes.
pub mod write {
    use super::*;

    pub fn time(before: &Value, before_time: &EventTime, after: &Event) -> Value {
        let mut out = Map::new();
        let (start, end) = write_time(&after.time);
        let (old_start, old_end) = write_time(before_time);
        if start != old_start || before["start"].is_null() {
            out.insert("start".to_string(), start);
        }
        if end != old_end || before["end"].is_null() {
            out.insert("end".to_string(), end);
        }
        let (old, unknown) = read_recurrence(before, before_time);
        if old != after.recurrence {
            let lines = write_recurrence(after.recurrence.as_ref(), unknown);
            out.insert("recurrence".to_string(), lines);
        }
        Value::Object(out)
    }

    pub fn link(before: &Value, url: Option<&str>) -> Value {
        // The title is part of a source, and one left over from another page would be wrong.
        let same = before["source"]["url"].as_str() == url;
        match url {
            Some(url) if !same => json!({ "source": { "url": url, "title": url } }),
            Some(_) => json!({}),
            None => json!({ "source": null }),
        }
    }

    pub fn visibility(visibility: Visibility) -> Value {
        json!({ "visibility": match visibility {
            Visibility::Default => "default",
            Visibility::Public => "public",
            Visibility::Private | Visibility::Confidential => "private",
        }})
    }

    pub fn reminders(before: &Value, alerts: &EventAlerts, all_day: bool) -> Value {
        match alerts {
            EventAlerts::Inherit => {
                json!({ "reminders": { "useDefault": true, "overrides": null } })
            }
            EventAlerts::Custom(specs) => {
                let old = match before["reminders"]["useDefault"] == false {
                    true => before["reminders"]["overrides"].clone(),
                    false => Value::Null,
                };
                let overrides = write_reminders(specs, all_day, &old);
                json!({ "reminders": { "useDefault": false, "overrides": overrides } })
            }
        }
    }

    /// Asking twice with the same `request` makes one meeting: "the ID is regenerated for
    /// every new request. If an ID provided is the same as for the previous request, the
    /// request is ignored."
    pub fn new_meeting(request: &str) -> Value {
        json!({ "conferenceData": { "createRequest": {
            "requestId": request,
            "conferenceSolutionKey": { "type": "hangoutsMeet" },
        }}})
    }

    /// Builds the attachment patch, using `known` for Google attachment metadata from related
    /// occurrences.
    pub fn attachments(before: &Value, known: &[Value], after: &[Attachment]) -> Value {
        let wanted: Vec<Value> = after
            .iter()
            .map(|one| json!({ "fileUrl": one.url, "title": one.title, "mimeType": one.mime_type }))
            .collect();
        let known = attachments_of(before).chain(known);
        json!({ "attachments": fitted_attachments(&wanted, known) })
    }

    pub fn details(details: Option<&TypeDetails>) -> Value {
        details.map_or_else(|| json!({}), write_details)
    }

    pub fn mirror(mirror: Option<&Mirror>) -> Value {
        let value = mirror.map(|mirror| format!("{}.{}", mirror.rule, mirror.source));
        json!({ "extendedProperties": { "private": { MIRROR: value } } })
    }

    pub fn event_type(kind: EventType) -> Value {
        json!({ "eventType": write_type(kind) })
    }
}

/// Strips account-specific and server-managed fields (such as attendees and read-only flags)
/// from raw Google event JSON so it can be reused in another account. Returns `None` if `raw`
/// is not valid JSON.
pub fn portable(raw: &str, with_meeting: bool) -> Option<String> {
    let mut resource: Value = serde_json::from_str(raw).ok()?;
    let fields = resource.as_object_mut()?;
    fields.retain(|name, _| {
        !matches!(
            name.as_str(),
            "attendees" | "attendeesOmitted" | "locked" | "privateCopy"
        )
    });
    if fields
        .get("eventType")
        .is_some_and(|kind| kind == "fromGmail")
    {
        fields.remove("eventType");
    }
    if !with_meeting {
        fields.remove("conferenceData");
        fields.remove("hangoutLink");
    }
    Some(resource.to_string())
}

pub fn attachments_of(resource: &Value) -> impl Iterator<Item = &Value> {
    resource["attachments"].as_array().into_iter().flatten()
}

/// Enriches `wanted` attachments with metadata from `known`, because a PATCH replaces the
/// entire list and Daze does not expose the file ID, the icon, or the type. Entries match by
/// URL, breaking ties by title when multiple entries share a URL; untitled entries keep their
/// known title.
pub fn fitted_attachments<'a>(
    wanted: &[Value],
    known: impl Iterator<Item = &'a Value>,
) -> Vec<Value> {
    fn link(one: &Value) -> Option<&str> {
        one["fileUrl"].as_str().map(str::trim)
    }
    let mut known: Vec<&Value> = known.collect();
    let mut matches: Vec<Option<&Value>> = vec![None; wanted.len()];
    for by_title in [true, false] {
        for (one, found) in wanted.iter().zip(&mut matches) {
            if found.is_some() {
                continue;
            }
            let at = known.iter().position(|other| {
                link(other) == link(one)
                    && (!by_title || text(&other["title"]) == text(&one["title"]))
            });
            *found = at.map(|at| known.remove(at));
        }
    }
    let fitted = wanted.iter().zip(matches).map(|(one, found)| {
        let mut fitted = found.cloned().unwrap_or_else(|| json!({}));
        for (name, value) in one.as_object().into_iter().flatten() {
            if !value.is_null() && (name == "title" || fitted[name].is_null()) {
                fitted[name] = value.clone();
            }
        }
        fitted
    });
    fitted.collect()
}

/// Changes `target` as Google's PATCH does: objects are merged, null removes, and everything
/// else is replaced.
/// https://developers.google.com/workspace/calendar/api/guides/performance
pub fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    if let Value::Object(target) = target {
        for (key, value) in patch {
            if value.is_null() {
                target.remove(key);
            } else {
                merge(target.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_written_in_googles_editor_become_text() {
        for (html, expected) in [
            ("plain & simple, 1 < 2", "plain & simple, 1 < 2"),
            ("one<br>two", "one\ntwo"),
            ("<b>Bold</b> &amp; &lt;odd&gt;", "Bold & <odd>"),
            (
                "See <a href=\"https://example.com/x\">the page</a>",
                "See the page (https://example.com/x)",
            ),
            (
                "<a href=\"https://example.com/\">https://example.com</a>",
                "https://example.com",
            ),
            ("<ul><li>a</li><li>b</li></ul>", "- a\n- b"),
        ] {
            assert_eq!(read_notes(html), expected, "{html}");
        }
    }

    #[test]
    fn an_alert_becomes_a_reminder_only_when_google_means_the_same_by_it() {
        let nine = |days_before| AlertSpec::OnDay {
            days_before,
            minute_of_day: 540,
        };
        assert_eq!(
            as_reminder(&AlertSpec::Before { minutes: 10 }, false),
            Some(10)
        );
        assert_eq!(
            as_reminder(&AlertSpec::Before { minutes: 40_320 }, false),
            Some(40_320)
        );
        assert_eq!(
            as_reminder(&AlertSpec::Before { minutes: 40_321 }, false),
            None
        );
        assert_eq!(as_reminder(&nine(1), true), Some(900));
        assert_eq!(as_reminder(&nine(0), true), None);
        assert_eq!(as_reminder(&nine(1), false), None);
        assert_eq!(from_reminder(900, true), nine(1));
    }

    #[test]
    fn a_patch_merges_objects_replaces_lists_and_removes_nulls() {
        let mut target = json!({ "a": { "b": 1, "c": 2 }, "list": [1, 2], "gone": 1 });
        merge(
            &mut target,
            &json!({ "a": { "c": null, "d": 3 }, "list": [3], "gone": null }),
        );
        assert_eq!(target, json!({ "a": { "b": 1, "d": 3 }, "list": [3] }));
    }
}
