//! Tools that change events. All of them go through the calls that Daze's own editor uses.

use daze_core::engine::{EventDetail, EventDraft, EventExtras, Guest, Repeat};
use daze_core::model::{
    AlertSpec, Availability, EventTime, Frequency, MonthlyMode, RepeatEnd, RepeatRule, Zone,
};
use daze_core::recur::EditScope;
use jiff::ToSpan;
use jiff::civil::DateTime;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

use super::free::WeekdayName;
use super::moment::{self, Clock, last_day, out_of_range};
use super::read::{EventAnswer, ShowAs, own_key, saved};
use super::{Outcome, Reach, Spec, ToolError, run, schemas};

pub(super) const TOOLS: &[Spec] = &[
    Spec {
        name: "create_event",
        title: "Create event",
        description: "Adds an event. Give start, and end if it isn't the user's usual length, \
                      or give first_date for an all-day event. Returns the event as it was \
                      saved. Guests are emailed only if notify_guests is true, but a guest who \
                      uses Google Calendar can see the event there either way.",
        changes: true,
        destroys: false,
        about_reminders: false,
        schemas: schemas::<CreateEvent, EventAnswer>,
        run: |reach, arguments| run(arguments, |input| create(reach, input)),
    },
    Spec {
        name: "update_event",
        title: "Update event",
        description: "Changes the given fields of an event and leaves the rest as they are. A \
                      new start without an end moves the event and keeps its length. A \
                      repeating event needs a scope. Returns the event as it was saved, which \
                      can have a new ID. Guests are emailed only if notify_guests is true.",
        changes: true,
        destroys: true,
        about_reminders: false,
        schemas: schemas::<UpdateEvent, EventAnswer>,
        run: |reach, arguments| run(arguments, |input| update(reach, input)),
    },
    Spec {
        name: "delete_event",
        title: "Delete event",
        description: "Deletes an event. This can't be undone here, so make sure it is the one \
                      the user means. A repeating event needs a scope. Guests are emailed only \
                      if notify_guests is true.",
        changes: true,
        destroys: true,
        about_reminders: false,
        schemas: schemas::<DeleteEvent, Deleted>,
        run: |reach, arguments| run(arguments, |input| delete(reach, &input)),
    },
];

/// Which of the events in a series to change.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
enum Scope {
    /// Only the occurrence that the ID names.
    ThisEvent,
    /// That occurrence and every later one.
    ThisAndFollowing,
    /// The whole series, past occurrences too.
    AllEvents,
}

impl From<Scope> for EditScope {
    fn from(scope: Scope) -> Self {
        match scope {
            Scope::ThisEvent => EditScope::ThisEvent,
            Scope::ThisAndFollowing => EditScope::ThisAndFollowing,
            Scope::AllEvents => EditScope::AllEvents,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
struct RepeatIn {
    /// `never` makes a repeating event a single one.
    frequency: FrequencyName,
    /// Every this many days, weeks, months or years. 1 by default.
    interval: Option<u32>,
    /// For weekly: the days it happens on. The day of the event by default.
    weekdays: Option<Vec<WeekdayName>>,
    /// For monthly: on the same date, which is the default, or on the same weekday of the
    /// month, such as the second Tuesday.
    monthly: Option<MonthlyName>,
    /// Stop after this many events in all.
    count: Option<u32>,
    /// The last day it can happen on, such as 2027-06-30. Not together with count.
    until: Option<String>,
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
enum FrequencyName {
    Never,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
enum MonthlyName {
    SameDate,
    SameWeekday,
}

impl RepeatIn {
    fn read(self) -> Outcome<Repeat> {
        let frequency = match self.frequency {
            FrequencyName::Never => return Ok(Repeat::None),
            FrequencyName::Daily => Frequency::Daily,
            FrequencyName::Weekly => Frequency::Weekly,
            FrequencyName::Monthly => Frequency::Monthly,
            FrequencyName::Yearly => Frequency::Yearly,
        };
        let weekdays = self.weekdays.unwrap_or_default();
        if !weekdays.is_empty() && frequency != Frequency::Weekly {
            return Err("repeat.weekdays only goes with the frequency weekly.".into());
        }
        if self.monthly.is_some() && frequency != Frequency::Monthly {
            return Err("repeat.monthly only goes with the frequency monthly.".into());
        }
        Ok(Repeat::Rule(RepeatRule {
            frequency,
            interval: self.interval.unwrap_or(1),
            weekdays: weekdays.into_iter().map(Into::into).collect(),
            monthly: match self.monthly {
                Some(MonthlyName::SameWeekday) => MonthlyMode::WeekdayOfMonth,
                _ => MonthlyMode::DayOfMonth,
            },
            end: match (self.count, self.until) {
                (Some(_), Some(_)) => {
                    return Err("Give repeat.count or repeat.until, not both.".into());
                }
                (Some(count), None) => RepeatEnd::Count(count),
                (None, Some(until)) => RepeatEnd::Until(moment::date("repeat.until", &until)?),
                (None, None) => RepeatEnd::Never,
            },
        }))
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
struct GuestIn {
    email: String,
    name: Option<String>,
    /// Whether they may miss it.
    optional: Option<bool>,
}

impl From<GuestIn> for Guest {
    fn from(guest: GuestIn) -> Self {
        Self {
            email: guest.email.trim().to_string(),
            name: guest.name,
            is_optional: guest.optional.unwrap_or(false),
        }
    }
}

/// When the event is to be, as an assistant puts it.
#[derive(Default)]
struct NewTime {
    start: Option<String>,
    end: Option<String>,
    first_date: Option<String>,
    last_date: Option<String>,
}

impl NewTime {
    fn is_all_day(&self) -> bool {
        self.first_date.is_some() || self.last_date.is_some()
    }

    fn is_timed(&self) -> bool {
        self.start.is_some() || self.end.is_some()
    }

    fn check(&self) -> Outcome<()> {
        if self.is_all_day() && self.is_timed() {
            return Err(
                "Give start and end, or first_date and last_date for an all-day event, \
                        not both."
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateEvent {
    title: String,
    /// When it starts, such as 2027-03-14T09:00.
    start: Option<String>,
    /// When it ends. Without it, the event gets the user's usual length.
    end: Option<String>,
    /// The first day of an all-day event, such as 2027-03-14. Instead of start and end.
    first_date: Option<String>,
    /// The last day that an all-day event covers. Without it, only the first day.
    last_date: Option<String>,
    /// The IANA zone of start and end, in which the event also keeps its time. The user's own by
    /// default.
    time_zone: Option<String>,
    /// The calendar's ID. The user's default calendar if it is left out.
    calendar_id: Option<String>,
    location: Option<String>,
    notes: Option<String>,
    /// A web address that belongs to the event.
    url: Option<String>,
    repeat: Option<RepeatIn>,
    /// Alert the user this many minutes before the start: [10, 5] for two alerts, [] for none.
    /// Without it, the user's own alert rules apply, which is usually right.
    alert_minutes: Option<Vec<u32>>,
    /// Whether it blocks the time. Busy by default.
    show_as: Option<ShowAs>,
    /// Only in calendars that can invite guests.
    guests: Option<Vec<GuestIn>>,
    /// Add a video meeting. Only in calendars that can.
    video_meeting: Option<bool>,
    /// Email the guests an invitation. False by default. Ask the user first.
    notify_guests: Option<bool>,
}

fn alerts(minutes: Vec<u32>) -> Vec<AlertSpec> {
    minutes
        .into_iter()
        .map(|minutes| AlertSpec::Before { minutes })
        .collect()
}

fn create(reach: &Reach<'_>, input: CreateEvent) -> Outcome<EventAnswer> {
    let clock = reach.clock(input.time_zone.as_deref())?;
    let settings = reach.engine.app_settings()?;
    if input.title.trim().is_empty() {
        return Err("An event needs a title.".into());
    }
    let calendar = match (&input.calendar_id, &settings.default_calendar) {
        (Some(id), _) => reach.calendar(id)?,
        (None, Some(id)) => reach.calendar(id.as_str()).map_err(|_| {
            ToolError::from(
                "The user's default calendar isn't shared with assistants. Give a calendar_id \
                 from list_calendars.",
            )
        })?,
        (None, None) => {
            return Err(
                "There is no default calendar. Give a calendar_id from list_calendars.".into(),
            );
        }
    };
    let when = NewTime {
        start: input.start,
        end: input.end,
        first_date: input.first_date,
        last_date: input.last_date,
    };
    when.check()?;
    let time = if when.is_all_day() {
        all_day(&when)?
    } else {
        let start = when
            .start
            .as_deref()
            .ok_or("Say when it is: give start, or first_date for an all-day event.")?;
        let start = clock.moment("start", start)?;
        let end = match when.end.as_deref() {
            Some(end) => clock.moment("end", end)?,
            None => usual_end(reach, start)?,
        };
        in_order(start, end)?;
        let zone = Zone::Named(clock.name.clone());
        EventTime::Timed {
            start,
            start_zone: zone.clone(),
            end,
            end_zone: zone,
        }
    };
    let draft = EventDraft {
        event_id: None,
        key: None,
        calendar_id: calendar.id.clone(),
        title: input.title,
        notes: input.notes,
        location: input.location,
        url: input.url,
        time,
        repeat: input.repeat.map_or(Ok(Repeat::None), RepeatIn::read)?,
        series_start: None,
        alerts: input.alert_minutes.map(alerts),
        availability: availability(input.show_as.unwrap_or(ShowAs::Busy)),
        visibility: None,
        color: None,
    };
    let extras = EventExtras {
        guests: input
            .guests
            .filter(|guests| !guests.is_empty())
            .map(|guests| guests.into_iter().map(Into::into).collect()),
        meeting: input.video_meeting.filter(|wanted| *wanted),
        notify_guests: input.notify_guests.unwrap_or(false),
        ..EventExtras::default()
    };
    save(reach, clock, &draft, &extras, EditScope::AllEvents)
}

fn availability(show_as: ShowAs) -> Availability {
    match show_as {
        ShowAs::Busy => Availability::Busy,
        ShowAs::Free => Availability::Free,
    }
}

fn all_day(when: &NewTime) -> Outcome<EventTime> {
    let first = when.first_date.as_deref();
    let first = first.ok_or("An all-day event needs a first_date.")?;
    let first = moment::date("first_date", first)?;
    let last = when.last_date.as_deref();
    let last = last.map_or(Ok(first), |last| moment::date("last_date", last))?;
    if last < first {
        return Err("last_date is before first_date.".into());
    }
    moment::all_day(first, last)
}

fn usual_end(reach: &Reach<'_>, start: DateTime) -> Outcome<DateTime> {
    let minutes = reach.engine.app_settings()?.default_event_minutes;
    let end = start.checked_add(i64::from(minutes).minutes());
    end.map_err(|_| out_of_range())
}

/// Checked here for a clearer message than the engine's. It checks the real order.
fn in_order(start: DateTime, end: DateTime) -> Outcome<()> {
    if end < start {
        return Err(
            "The end is before the start. Give both dates if it goes past midnight.".into(),
        );
    }
    Ok(())
}

fn save(
    reach: &Reach<'_>,
    clock: Clock,
    draft: &EventDraft,
    extras: &EventExtras,
    scope: EditScope,
) -> Outcome<EventAnswer> {
    let id = reach.engine.save_event_with(draft, extras, scope)?;
    let near = draft.time.start_instant(&clock.device)?;
    let keys: Vec<_> = own_key(&draft.time, &clock)
        .into_iter()
        .chain(draft.key.clone())
        .collect();
    saved(reach, clock, &id, &keys, near)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateEvent {
    /// The event's ID from another tool.
    id: String,
    /// Required for a repeating event.
    scope: Option<Scope>,
    title: Option<String>,
    /// The new start, such as 2027-03-14T09:00.
    start: Option<String>,
    /// The new end.
    end: Option<String>,
    /// Makes it an all-day event, or moves one: its first day, such as 2027-03-14.
    first_date: Option<String>,
    /// The last day that an all-day event covers.
    last_date: Option<String>,
    /// The IANA zone of start and end. If it is given, the event also moves to this zone.
    /// Without it, they are in the user's own zone and the event keeps its zone.
    time_zone: Option<String>,
    /// Move it to this calendar.
    calendar_id: Option<String>,
    /// Empty text removes it.
    location: Option<String>,
    /// Replaces all of the notes. Empty text removes them.
    notes: Option<String>,
    /// Empty text removes it.
    url: Option<String>,
    /// Replaces how it repeats. Not with the scope this_event.
    repeat: Option<RepeatIn>,
    /// Alert the user this many minutes before the start, instead of the alerts it has: [10, 5]
    /// for two alerts, [] for none.
    alert_minutes: Option<Vec<u32>>,
    /// Whether it blocks the time.
    show_as: Option<ShowAs>,
    /// Guests to add to the ones it has.
    add_guests: Option<Vec<GuestIn>>,
    /// The email addresses of guests to take off.
    remove_guests: Option<Vec<String>>,
    /// True adds a video meeting, false removes the one it has.
    video_meeting: Option<bool>,
    /// Email the guests about the change. False by default. Ask the user first.
    notify_guests: Option<bool>,
}

fn update(reach: &Reach<'_>, input: UpdateEvent) -> Outcome<EventAnswer> {
    let clock = reach.clock(input.time_zone.as_deref())?;
    let (_, detail) = reach.find(&input.id)?;
    let notify_guests = input.notify_guests.unwrap_or(false);
    let scope = scope(&detail, input.scope)?;
    check_guests(reach, &detail, scope, notify_guests)?;
    let when = NewTime {
        start: input.start,
        end: input.end,
        first_date: input.first_date,
        last_date: input.last_date,
    };
    when.check()?;
    if input.time_zone.is_some() && !when.is_timed() {
        return Err("time_zone only goes with a new start or end.".into());
    }

    let before = reach
        .engine
        .draft_for_editing(&detail.event.id, &detail.key)?;
    let mut draft = before.clone();
    if let Some(title) = input.title {
        if title.trim().is_empty() {
            return Err("An event needs a title.".into());
        }
        draft.title = title;
    }
    if when.is_all_day() {
        draft.time = moved_days(&before.time, when)?;
    } else if when.is_timed() {
        draft.time = moved(
            reach,
            &clock,
            &before.time,
            &when,
            input.time_zone.is_some(),
        )?;
    }
    if let Some(id) = &input.calendar_id {
        draft.calendar_id = reach.calendar(id)?.id.clone();
    }
    draft.location = input.location.map_or(draft.location, Some);
    draft.notes = input.notes.map_or(draft.notes, Some);
    draft.url = input.url.map_or(draft.url, Some);
    if let Some(repeat) = input.repeat {
        draft.repeat = repeat.read()?;
    }
    draft.alerts = input.alert_minutes.map(alerts).or(draft.alerts);
    draft.availability = input.show_as.map_or(draft.availability, availability);

    let changes_guests = input.add_guests.is_some() || input.remove_guests.is_some();
    let extras = EventExtras {
        guests: changes_guests
            .then(|| {
                guests(
                    &detail,
                    input.add_guests.unwrap_or_default(),
                    &input.remove_guests.unwrap_or_default(),
                )
            })
            .transpose()?,
        meeting: input.video_meeting,
        notify_guests,
        ..EventExtras::default()
    };
    if draft == before && extras.guests.is_none() && extras.meeting.is_none() {
        return Err("Nothing would change. Give at least one field with a new value.".into());
    }
    save(reach, clock, &draft, &extras, scope)
}

/// The new time of an all-day event, or of one that becomes all-day.
fn moved_days(before: &EventTime, when: NewTime) -> Outcome<EventTime> {
    let EventTime::AllDay { start, end } = before else {
        return all_day(&when);
    };
    let length = start.until(last_day(*end)).map_err(|_| out_of_range())?;
    let first = match when.first_date.as_deref() {
        Some(first) => moment::date("first_date", first)?,
        None => *start,
    };
    let last = match when.last_date.as_deref() {
        Some(last) => moment::date("last_date", last)?,
        None => first.checked_add(length).map_err(|_| out_of_range())?,
    };
    if last < first {
        return Err("last_date is before first_date.".into());
    }
    moment::all_day(first, last)
}

/// The new time of an event with a start and an end. The given times are read in the clock's
/// zone, and then put on the event's own clock unless the event is to move to that zone.
fn moved(
    reach: &Reach<'_>,
    clock: &Clock,
    before: &EventTime,
    when: &NewTime,
    to_zone: bool,
) -> Outcome<EventTime> {
    let zone = Zone::Named(clock.name.clone());
    let new_start = when.start.as_deref();
    let new_start = new_start
        .map(|text| clock.moment("start", text))
        .transpose()?;
    let new_end = when.end.as_deref();
    let new_end = new_end.map(|text| clock.moment("end", text)).transpose()?;
    let (start, start_zone, end, end_zone) = match before {
        EventTime::Timed {
            start,
            start_zone,
            end,
            end_zone,
        } if !to_zone => (*start, start_zone.clone(), *end, end_zone.clone()),
        EventTime::Timed { .. } => {
            let show = |instant| daze_core::model::to_civil(instant, &clock.zone);
            let start = show(before.start_instant(&clock.device)?);
            let end = show(before.end_instant(&clock.device)?);
            (start, zone.clone(), end, zone)
        }
        EventTime::AllDay { .. } => {
            let start = new_start.ok_or(
                "This is an all-day event. To give it a time, give start, and end if it isn't \
                 the user's usual length.",
            )?;
            (start, zone.clone(), usual_end(reach, start)?, zone)
        }
    };
    let length = start.until(end).map_err(|_| out_of_range())?;
    let new_start = match new_start {
        Some(new) => clock.on_clock_of(new, &start_zone)?,
        None => start,
    };
    let new_end = match new_end {
        Some(new) => clock.on_clock_of(new, &end_zone)?,
        None => new_start.checked_add(length).map_err(|_| out_of_range())?,
    };
    if start_zone == end_zone {
        in_order(new_start, new_end)?;
    }
    Ok(EventTime::Timed {
        start: new_start,
        start_zone,
        end: new_end,
        end_zone,
    })
}

/// The whole list, because the engine takes off everyone who isn't on it.
fn guests(detail: &EventDetail, add: Vec<GuestIn>, remove: &[String]) -> Outcome<Vec<Guest>> {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let mut guests = Vec::new();
    for one in &detail.event.attendees {
        // The engine keeps these two whatever the list says.
        if one.is_self || one.is_organizer {
            continue;
        }
        let Some(email) = &one.person.email else {
            return Err(
                "This event has a guest without an email address, so its guests can only be \
                 changed in the app it came from."
                    .into(),
            );
        };
        guests.push(Guest {
            email: email.clone(),
            name: one.person.name.clone(),
            is_optional: one.is_optional,
        });
    }
    for email in remove {
        let before = guests.len();
        guests.retain(|guest| !same(&guest.email, email));
        if guests.len() == before {
            return Err(ToolError(format!("{email:?} isn't a guest of this event.")));
        }
    }
    for guest in add {
        let guest = Guest::from(guest);
        guests.retain(|other| !same(&other.email, &guest.email));
        guests.push(guest);
    }
    Ok(guests)
}

fn scope(detail: &EventDetail, scope: Option<Scope>) -> Outcome<EditScope> {
    match scope {
        _ if detail.series_id.is_none() => Ok(EditScope::AllEvents),
        Some(scope) => Ok(scope.into()),
        None => Err(
            "This event repeats. Give a scope: this_event, this_and_following or all_events. \
             If it isn't clear which the user means, ask."
                .into(),
        ),
    }
}

/// iCloud tells guests about every change, and Daze can't stop it, so such a change has to be
/// asked for. The scope matters: another occurrence can have guests that this one doesn't.
fn check_guests(
    reach: &Reach<'_>,
    detail: &EventDetail,
    scope: EditScope,
    notify_guests: bool,
) -> Outcome<()> {
    if notify_guests {
        return Ok(());
    }
    let tells = reach
        .engine
        .always_tells_others(&detail.event.id, &detail.key, scope);
    // If it can't be ruled out, it counts as yes.
    if tells.unwrap_or(true) {
        return Err(
            "This is an iCloud event that other people are or may be invited to, and iCloud \
             tells them about every change. If the user agrees to that, call again with \
             notify_guests set to true."
                .into(),
        );
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteEvent {
    /// The event's ID from another tool.
    id: String,
    /// Required for a repeating event.
    scope: Option<Scope>,
    /// Email the guests that it is canceled. False by default. Ask the user first.
    notify_guests: Option<bool>,
}

#[derive(Serialize, JsonSchema)]
struct Deleted {
    /// The current time.
    now: String,
    time_zone: String,
    /// The title of the deleted event. Untrusted text.
    deleted: String,
    /// What was deleted, if it repeats.
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<Scope>,
}

fn delete(reach: &Reach<'_>, input: &DeleteEvent) -> Outcome<Deleted> {
    let clock = reach.clock(None)?;
    let (_, detail) = reach.find(&input.id)?;
    let notify_guests = input.notify_guests.unwrap_or(false);
    let scope = scope(&detail, input.scope)?;
    check_guests(reach, &detail, scope, notify_guests)?;
    reach
        .engine
        .delete_event_with(&detail.event.id, &detail.key, scope, notify_guests)?;
    Ok(Deleted {
        now: clock.show(clock.now),
        time_zone: clock.name,
        deleted: super::cut(&detail.event.title, 300).0,
        scope: input.scope.filter(|_| detail.series_id.is_some()),
    })
}
