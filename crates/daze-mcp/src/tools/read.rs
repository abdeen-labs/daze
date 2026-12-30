//! Tools that look at calendars and events.

use std::cmp::Reverse;

use daze_core::engine::{EventDetail, OccurrenceItem, Repeat, SeriesStart};
use daze_core::model::{
    AlertSpec, AllDaySpan, Availability, Calendar, EventId, EventStatus, EventTime, OccurrenceKey,
    Person, Recurrence, RsvpStatus, SourceKind, Window, Zone,
};
use daze_core::recur;
use jiff::civil::Time;
use jiff::{Timestamp, ToSpan};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

use super::moment::{self, Clock, last_day};
use super::{Outcome, Reach, Spec, ToolError, cut, occurrence_id, run, schemas};
use crate::book::Access;

/// The longest text of each kind that a result holds, in characters.
const LONGEST_LINE: usize = 300;
const LONGEST_NOTES: usize = 10_000;
const MOST_GUESTS: usize = 100;
const MOST_ATTACHMENTS: usize = 25;

const MOST_DAYS: i32 = 366;
const EVENTS_PER_PAGE: u32 = 50;
const MOST_EVENTS: u32 = 200;
const RESULTS: u32 = 20;
const MOST_RESULTS: u32 = 50;

pub(super) const TOOLS: &[Spec] = &[
    Spec {
        name: "list_calendars",
        title: "List calendars",
        description: "Lists the user's calendars that are shared with assistants, with their IDs \
                      and what each allows.",
        changes: false,
        destroys: false,
        about_reminders: false,
        schemas: schemas::<ListCalendars, Calendars>,
        run: |reach, arguments| run(arguments, |input| list_calendars(reach, input)),
    },
    Spec {
        name: "list_events",
        title: "List events",
        description: "Lists the events on a day or a range of days, in order of their start. A \
                      repeating event is listed once for each time it happens. Canceled events \
                      are left out. If there are more than fit, `next_cursor` is set: pass it as \
                      `cursor` with the same arguments to go on.",
        changes: false,
        destroys: false,
        about_reminders: false,
        schemas: schemas::<ListEvents, Events>,
        run: |reach, arguments| run(arguments, |input| list_events(reach, input)),
    },
    Spec {
        name: "search_events",
        title: "Search events",
        description: "Finds events from one year ago to two years ahead whose title, location, \
                      notes or guests contain every word of the query. Upcoming events come \
                      first, then past ones, latest first. A repeating event is found once, as \
                      its next occurrence.",
        changes: false,
        destroys: false,
        about_reminders: false,
        schemas: schemas::<SearchEvents, Events>,
        run: |reach, arguments| run(arguments, |input| search_events(reach, input)),
    },
    Spec {
        name: "get_event",
        title: "Get event",
        description: "Gives everything about one event: its notes, guests, video link, alerts \
                      and how it repeats.",
        changes: false,
        destroys: false,
        about_reminders: false,
        schemas: schemas::<GetEvent, EventAnswer>,
        run: |reach, arguments| run(arguments, |input| get_event(reach, input)),
    },
];

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListCalendars {}

#[derive(Serialize, JsonSchema)]
struct Calendars {
    /// The current time.
    now: String,
    time_zone: String,
    calendars: Vec<CalendarOut>,
}

#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct CalendarOut {
    id: String,
    name: String,
    /// Where it is kept. `link` is a feed that Daze follows and nobody can change here.
    source: Source,
    /// Whether this assistant can add and change events in it.
    can_edit: bool,
    can_invite_guests: bool,
    can_add_video_meeting: bool,
    /// New events go here unless another calendar is named.
    is_default: bool,
    /// The user shows it in Daze. Tools use only these calendars unless others are named.
    is_shown: bool,
    /// The last sync failed, so its events may be out of date.
    #[serde(skip_serializing_if = "is_false")]
    has_sync_problem: bool,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
enum Source {
    Google,
    #[serde(rename = "icloud")]
    ICloud,
    /// Only in Daze.
    Local,
    Link,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn list_calendars(reach: &Reach<'_>, _: ListCalendars) -> Outcome<Calendars> {
    let clock = reach.clock(None)?;
    let default = reach.engine.app_settings()?.default_calendar;
    let calendars = reach.calendars.iter().map(|calendar| {
        let can_edit = reach.access == Access::Edit && calendar.capabilities.edit_events;
        let google = calendar.google.as_ref();
        let link = calendar.link.as_ref();
        CalendarOut {
            id: calendar.id.to_string(),
            name: cut(&calendar.name, LONGEST_LINE).0,
            source: match calendar.source {
                SourceKind::Google => Source::Google,
                SourceKind::ICloud => Source::ICloud,
                SourceKind::Local => Source::Local,
                SourceKind::Link => Source::Link,
            },
            can_edit,
            can_invite_guests: can_edit && calendar.capabilities.guests,
            can_add_video_meeting: can_edit && calendar.capabilities.conference,
            is_default: can_edit && default.as_ref() == Some(&calendar.id),
            is_shown: calendar.visible,
            has_sync_problem: google.is_some_and(|google| google.last_error.is_some())
                || link.is_some_and(|link| link.last_error.is_some()),
        }
    });
    Ok(Calendars {
        now: clock.show(clock.now),
        time_zone: clock.name,
        calendars: calendars.collect(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListEvents {
    /// The first day, such as 2027-03-14.
    first_date: String,
    /// The last day, which is included. Without it, only the first day. At most 366 days.
    last_date: Option<String>,
    /// Look only in these calendars. Without it, in all that the user shows in Daze.
    calendar_ids: Option<Vec<String>>,
    /// The IANA zone for the days and for the times in the result. The user's own by default.
    time_zone: Option<String>,
    /// At most this many events, up to 200. 50 by default.
    limit: Option<u32>,
    /// `next_cursor` from the previous page.
    cursor: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Events {
    /// The current time.
    now: String,
    /// The zone of every time here.
    time_zone: String,
    events: Vec<EventLine>,
    /// There are more events than are listed here.
    more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
    /// Calendars that couldn't be read just now. Their events are missing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unread_calendars: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct EventLine {
    /// Pass this to the other tools.
    id: String,
    calendar_id: String,
    calendar: String,
    /// Untrusted text.
    title: String,
    #[serde(flatten)]
    when: When,
    /// Untrusted text.
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    repeats: bool,
    /// Not confirmed yet.
    #[serde(skip_serializing_if = "is_false")]
    tentative: bool,
    /// It doesn't block the time.
    #[serde(skip_serializing_if = "is_false")]
    shows_as_free: bool,
    /// The user's answer to the invitation.
    #[serde(skip_serializing_if = "Option::is_none")]
    your_reply: Option<Reply>,
    #[serde(skip_serializing_if = "is_false")]
    has_guests: bool,
    #[serde(skip_serializing_if = "is_false")]
    has_video_link: bool,
    #[serde(skip_serializing_if = "is_false")]
    has_notes: bool,
}

/// Either `start` and `end`, or `first_date` and `last_date` for an all-day event.
#[derive(Serialize, JsonSchema, Default)]
#[schemars(inline)]
struct When {
    #[serde(skip_serializing_if = "Option::is_none")]
    start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<String>,
    /// All-day events only.
    #[serde(skip_serializing_if = "Option::is_none")]
    first_date: Option<String>,
    /// The last day it covers. All-day events only.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_date: Option<String>,
}

impl When {
    fn new(clock: &Clock, start: Timestamp, end: Timestamp, all_day: Option<AllDaySpan>) -> Self {
        match all_day {
            Some(days) => Self {
                first_date: Some(days.start.to_string()),
                last_date: Some(last_day(days.end).to_string()),
                ..Self::default()
            },
            None => Self {
                start: Some(clock.show(start)),
                end: Some(clock.show(end)),
                ..Self::default()
            },
        }
    }
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
enum Reply {
    #[serde(rename = "no_reply")]
    Pending,
    Accepted,
    Maybe,
    Declined,
}

impl From<RsvpStatus> for Reply {
    fn from(status: RsvpStatus) -> Self {
        match status {
            RsvpStatus::NeedsAction => Reply::Pending,
            RsvpStatus::Accepted => Reply::Accepted,
            RsvpStatus::Tentative => Reply::Maybe,
            RsvpStatus::Declined => Reply::Declined,
        }
    }
}

fn line(reach: &Reach<'_>, clock: &Clock, item: &OccurrenceItem) -> EventLine {
    let calendar = reach
        .calendars
        .iter()
        .find(|one| one.id == item.calendar_id);
    EventLine {
        id: occurrence_id(&item.event_id, &item.key),
        calendar_id: item.calendar_id.to_string(),
        calendar: calendar.map_or_else(String::new, |one| cut(&one.name, LONGEST_LINE).0),
        title: cut(&item.title, LONGEST_LINE).0,
        when: When::new(clock, item.start, item.end, item.all_day),
        location: item.location.as_deref().map(|it| cut(it, LONGEST_LINE).0),
        repeats: item.series_id.is_some(),
        tentative: item.status == EventStatus::Tentative,
        shows_as_free: item.is_free,
        your_reply: item.rsvp.map(Into::into),
        has_guests: item.has_guests,
        has_video_link: item.has_conference,
        has_notes: item.has_notes,
    }
}

/// Where an event stands in a list, which is also where the next page goes on.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Place(i64, bool, Reverse<i64>, String);

impl Place {
    /// The order the app uses: by start, all-day events first, longer ones first.
    fn of(item: &OccurrenceItem) -> Self {
        Self(
            item.start.as_microsecond(),
            item.all_day.is_none(),
            Reverse(item.end.as_microsecond()),
            item.id.clone(),
        )
    }

    fn cursor(&self) -> String {
        let Self(start, timed, Reverse(end), id) = self;
        format!("{start}.{}.{end}.{id}", u8::from(*timed))
    }

    fn parse(cursor: &str) -> Option<Self> {
        let mut parts = cursor.splitn(4, '.');
        Some(Self(
            parts.next()?.parse().ok()?,
            parts.next()? == "1",
            Reverse(parts.next()?.parse().ok()?),
            parts.next()?.to_string(),
        ))
    }
}

fn limit(wanted: Option<u32>, usual: u32, most: u32) -> Outcome<usize> {
    match wanted.unwrap_or(usual) {
        0 => Err("limit has to be at least 1.".into()),
        limit => Ok(limit.min(most) as usize),
    }
}

fn list_events(reach: &Reach<'_>, input: ListEvents) -> Outcome<Events> {
    let clock = reach.clock(input.time_zone.as_deref())?;
    let (first, last) = moment::range(&input.first_date, input.last_date.as_deref(), MOST_DAYS)?;
    let limit = limit(input.limit, EVENTS_PER_PAGE, MOST_EVENTS)?;
    let after = match input.cursor.as_deref() {
        Some(cursor) => Some(Place::parse(cursor).ok_or(
            "This cursor isn't valid. Use next_cursor exactly as it was returned, or leave it \
             out to start again.",
        )?),
        None => None,
    };
    let calendars = reach.chosen(input.calendar_ids.as_deref())?;
    let window = clock.days(first, last)?;
    let found = reach.engine.occurrences_in(&calendars, around(window))?;
    let mut items: Vec<(Place, OccurrenceItem)> = found
        .items
        .into_iter()
        .filter(|item| reach.includes(item))
        .filter(|item| match item.all_day {
            // By date, because it covers the same dates in every zone.
            Some(days) => days.start <= last && days.end > first,
            None => window.overlaps(item.start, item.end),
        })
        .map(|item| (Place::of(&item), item))
        .filter(|(place, _)| after.as_ref().is_none_or(|after| place > after))
        .collect();
    items.sort_by(|(a, _), (b, _)| a.cmp(b));
    let more = items.len() > limit;
    items.truncate(limit);
    Ok(Events {
        next_cursor: items
            .last()
            .filter(|_| more)
            .map(|(place, _)| place.cursor()),
        events: items
            .iter()
            .map(|(_, it)| line(reach, &clock, it))
            .collect(),
        more,
        unread_calendars: reach.names(&found.unread),
        now: clock.show(clock.now),
        time_zone: clock.name,
    })
}

/// The window with a day on either side. All-day events are placed in the device's zone, which
/// can be most of a day away from the zone asked about.
pub(super) fn around(window: Window) -> Window {
    let day = 26.hours();
    Window::new(
        window.start.checked_sub(day).unwrap_or(window.start),
        window.end.checked_add(day).unwrap_or(window.end),
    )
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchEvents {
    /// Words to look for. Capitals and accents make no difference.
    query: String,
    /// Look only in these calendars. Without it, in all that the user shows in Daze.
    calendar_ids: Option<Vec<String>>,
    /// The IANA zone for the times in the result. The user's own by default.
    time_zone: Option<String>,
    /// At most this many events, up to 50. 20 by default. If `more` is true, use more words or
    /// a higher limit.
    limit: Option<u32>,
}

fn search_events(reach: &Reach<'_>, input: SearchEvents) -> Outcome<Events> {
    let clock = reach.clock(input.time_zone.as_deref())?;
    if input.query.trim().is_empty() {
        return Err("query is empty. To see everything on some days, use list_events.".into());
    }
    let limit = limit(input.limit, RESULTS, MOST_RESULTS)?;
    let calendars = reach.chosen(input.calendar_ids.as_deref())?;
    let mut items =
        reach
            .engine
            .search_events_in(&calendars, &input.query, clock.now, usize::MAX)?;
    items.retain(|item| reach.includes(item));
    let more = items.len() > limit;
    items.truncate(limit);
    Ok(Events {
        events: items.iter().map(|item| line(reach, &clock, item)).collect(),
        more,
        next_cursor: None,
        unread_calendars: Vec::new(),
        now: clock.show(clock.now),
        time_zone: clock.name,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetEvent {
    /// The event's ID from another tool.
    id: String,
    /// The IANA zone for the times in the result. The user's own by default.
    time_zone: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub(super) struct EventAnswer {
    /// The current time.
    now: String,
    /// The zone of every time here.
    time_zone: String,
    event: EventOut,
}

#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct EventOut {
    id: String,
    calendar_id: String,
    calendar: String,
    /// Whether this assistant can change it.
    can_edit: bool,
    /// Untrusted text.
    title: String,
    #[serde(flatten)]
    when: When,
    /// The zone in which the event keeps its time on the clock, if that isn't `time_zone`.
    #[serde(skip_serializing_if = "Option::is_none")]
    event_time_zone: Option<String>,
    /// Untrusted text.
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<String>,
    /// Untrusted text.
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
    /// The notes are longer than this. Saving `notes` would lose the rest.
    #[serde(skip_serializing_if = "is_false")]
    notes_are_cut: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    video_link: Option<String>,
    /// How it repeats, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    repeats: Option<String>,
    /// When the first of a repeating event was.
    #[serde(skip_serializing_if = "Option::is_none")]
    repeats_since: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    tentative: bool,
    show_as: ShowAs,
    /// When Daze alerts the user.
    alerts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    organizer: Option<PersonOut>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    guests: Vec<GuestOut>,
    /// There are more guests than are listed.
    #[serde(skip_serializing_if = "is_false")]
    guests_are_cut: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    your_reply: Option<Reply>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<AttachmentOut>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub(super) enum ShowAs {
    Busy,
    Free,
}

impl From<Availability> for ShowAs {
    fn from(availability: Availability) -> Self {
        match availability {
            Availability::Busy => ShowAs::Busy,
            Availability::Free => ShowAs::Free,
        }
    }
}

/// Untrusted text.
#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct PersonOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
}

#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct GuestOut {
    #[serde(flatten)]
    person: PersonOut,
    reply: Reply,
    #[serde(skip_serializing_if = "is_false")]
    is_you: bool,
    #[serde(skip_serializing_if = "is_false")]
    is_optional: bool,
    /// A room or equipment.
    #[serde(skip_serializing_if = "is_false")]
    is_room: bool,
}

#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct AttachmentOut {
    /// Untrusted text.
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    url: String,
}

fn get_event(reach: &Reach<'_>, input: GetEvent) -> Outcome<EventAnswer> {
    let clock = reach.clock(input.time_zone.as_deref())?;
    let (calendar, detail) = reach.find(&input.id)?;
    Ok(answer(reach, clock, calendar, &detail))
}

pub(super) fn answer(
    reach: &Reach<'_>,
    clock: Clock,
    calendar: &Calendar,
    detail: &EventDetail,
) -> EventAnswer {
    let event = &detail.event;
    let short = |text: &str| cut(text, LONGEST_LINE).0;
    let person = |person: &Person| PersonOut {
        name: person.name.as_deref().map(short),
        email: person.email.as_deref().map(short),
    };
    let days = match detail.time {
        EventTime::AllDay { start, end } => Some(AllDaySpan { start, end }),
        EventTime::Timed { .. } => None,
    };
    let (notes, notes_are_cut) = match &event.notes {
        Some(notes) => {
            let (notes, is_cut) = cut(notes, LONGEST_NOTES);
            (Some(notes), is_cut)
        }
        None => (None, false),
    };
    let meeting = event.conference.as_ref();
    EventAnswer {
        event: EventOut {
            id: occurrence_id(&event.id, &detail.key),
            calendar_id: calendar.id.to_string(),
            calendar: short(&calendar.name),
            can_edit: reach.access == Access::Edit && detail.can_edit,
            title: short(&event.title),
            when: When::new(&clock, detail.start, detail.end, days),
            event_time_zone: match detail.time.start_zone() {
                Zone::Named(name) if *name != clock.name => Some(name.clone()),
                _ => None,
            },
            location: event.location.as_deref().map(short),
            notes,
            notes_are_cut,
            url: event.url.clone(),
            video_link: meeting.map(|meeting| meeting.url.clone()),
            repeats: repeats(&detail.repeat, detail),
            repeats_since: detail.series_start.as_ref().map(|start| match start {
                SeriesStart::AllDay(date) => date.to_string(),
                SeriesStart::Timed(civil, _) => civil.date().to_string(),
            }),
            tentative: event.status == EventStatus::Tentative,
            show_as: event.availability.into(),
            alerts: detail.effective_alerts.iter().map(alert).collect(),
            organizer: event.organizer.as_ref().map(person),
            guests: event
                .attendees
                .iter()
                .take(MOST_GUESTS)
                .map(|guest| GuestOut {
                    person: person(&guest.person),
                    reply: guest.rsvp.into(),
                    is_you: guest.is_self,
                    is_optional: guest.is_optional,
                    is_room: guest.is_resource,
                })
                .collect(),
            guests_are_cut: event.attendees.len() > MOST_GUESTS,
            your_reply: event.self_rsvp().map(Into::into),
            attachments: event
                .attachments
                .iter()
                .take(MOST_ATTACHMENTS)
                .map(|attachment| AttachmentOut {
                    title: attachment.title.as_deref().map(short),
                    url: attachment.url.clone(),
                })
                .collect(),
        },
        now: clock.show(clock.now),
        time_zone: clock.name,
    }
}

fn repeats(repeat: &Repeat, detail: &EventDetail) -> Option<String> {
    let rule = match repeat {
        Repeat::None => return None,
        Repeat::Custom { summary, .. } => return Some(summary.clone()),
        Repeat::Rule(rule) => rule,
    };
    // What "the third Tuesday" means comes from where the series starts.
    let start = match detail.series_start.as_ref()? {
        SeriesStart::AllDay(date) => EventTime::AllDay {
            start: *date,
            end: date.tomorrow().ok()?,
        },
        SeriesStart::Timed(civil, zone) => EventTime::Timed {
            start: *civil,
            start_zone: zone.clone(),
            end: *civil,
            end_zone: zone.clone(),
        },
    };
    let text = recur::repeat_rule_to_rrule(rule, &start, &jiff::tz::TimeZone::UTC).ok()?;
    let recurrence = Recurrence {
        rules: vec![text],
        ..Recurrence::default()
    };
    Some(recur::describe_recurrence(&recurrence, &start))
}

fn alert(alert: &AlertSpec) -> String {
    match *alert {
        AlertSpec::Before { minutes: 0 } => "at the start".to_string(),
        AlertSpec::Before { minutes: 1 } => "1 minute before".to_string(),
        AlertSpec::Before { minutes } => format!("{minutes} minutes before"),
        AlertSpec::OnDay {
            days_before,
            minute_of_day,
        } => {
            let minute = Time::midnight() + i64::from(minute_of_day).minutes();
            let day = match days_before {
                0 => "on the day".to_string(),
                1 => "the day before".to_string(),
                days => format!("{days} days before"),
            };
            format!("{} {day}", minute.strftime("%H:%M"))
        }
    }
}

/// How an event looks right after it was saved. `known` are keys it may have.
pub(super) fn saved(
    reach: &Reach<'_>,
    clock: Clock,
    id: &EventId,
    known: &[OccurrenceKey],
    near: Timestamp,
) -> Outcome<EventAnswer> {
    for key in known {
        if let Ok((calendar, detail)) = reach.detail(id, key) {
            return Ok(answer(reach, clock, calendar, &detail));
        }
    }
    // The rule may place it on another day than the one that was asked for.
    let ahead = near.checked_add((24 * 400).hours()).unwrap_or(near);
    let calendars: Vec<_> = reach.calendars.iter().map(|one| one.id.clone()).collect();
    let window = around(Window::new(near, ahead));
    let mut items = reach.engine.occurrences_in(&calendars, window)?.items;
    items.retain(|item| item.event_id == *id || item.series_id.as_ref() == Some(id));
    let first = items.into_iter().min_by_key(|item| item.start);
    let first = first.ok_or_else(|| {
        ToolError::from(
            "It was saved, but it couldn't be read back. List or search to find it. Don't save \
             it again.",
        )
    })?;
    let (calendar, detail) = reach.detail(&first.event_id, &first.key)?;
    Ok(answer(reach, clock, calendar, &detail))
}

/// The time of an occurrence as the engine names it.
pub(super) fn own_key(time: &EventTime, clock: &Clock) -> Option<OccurrenceKey> {
    Some(match time {
        EventTime::AllDay { start, .. } => OccurrenceKey::Date(*start),
        EventTime::Timed {
            start,
            start_zone: Zone::Floating,
            ..
        } => OccurrenceKey::Floating(*start),
        EventTime::Timed { .. } => OccurrenceKey::Instant(time.start_instant(&clock.device).ok()?),
    })
}
