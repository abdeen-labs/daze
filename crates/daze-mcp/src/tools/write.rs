//! Mutating event tools backed by the same engine operations as Daze's editor.

use daze_core::engine::{EventDetail, EventDraft, EventExtras, Guest, Repeat};
use daze_core::model::{
    AlertSpec, Availability, CalendarId, EventTime, Frequency, MonthlyMode, RepeatEnd, RepeatRule,
    Zone,
};
use daze_core::moving::MoveEffect;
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
        description: "Creates an event. Provide start (and optionally end to override the default \
                      duration), or provide first_date for an all-day event. Returns the saved \
                      event. Guests are emailed only when notify_guests is true, though guests on \
                      Google Calendar can still see the event on their calendar.",
        changes: true,
        destroys: false,
        about_reminders: false,
        schemas: schemas::<CreateEvent, EventAnswer>,
        run: |reach, arguments| run(arguments, |input| create(reach, input)),
    },
    Spec {
        name: "update_event",
        title: "Update event",
        description: "Updates the specified fields of an event while preserving all other fields. \
                      Changing start without end moves the event while keeping its duration. \
                      Repeating events require a scope. Returns the saved event, which may have a \
                      new ID. Guests are emailed only when notify_guests is true.",
        changes: true,
        destroys: true,
        about_reminders: false,
        schemas: schemas::<UpdateEvent, EventAnswer>,
        run: |reach, arguments| run(arguments, |input| update(reach, input)),
    },
    Spec {
        name: "delete_event",
        title: "Delete event",
        description: "Deletes an event. This cannot be undone here, so confirm the target event \
                      with the user. Repeating events require a scope. Guests are emailed only \
                      when notify_guests is true.",
        changes: true,
        destroys: true,
        about_reminders: false,
        schemas: schemas::<DeleteEvent, Deleted>,
        run: |reach, arguments| run(arguments, |input| delete(reach, &input)),
    },
];

/// Which occurrences of a repeating series to modify.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
enum Scope {
    /// Only the occurrence identified by `id`.
    ThisEvent,
    /// This occurrence and all subsequent occurrences.
    ThisAndFollowing,
    /// Every occurrence in the series, including past ones.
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
    /// Recurrence frequency. Use `never` to remove recurrence.
    frequency: FrequencyName,
    /// Repeat every N days, weeks, months, or years. Defaults to 1.
    interval: Option<u32>,
    /// For weekly recurrence: days of the week. Defaults to the event's weekday.
    weekdays: Option<Vec<WeekdayName>>,
    /// For monthly recurrence: `same_date` (default) or `same_weekday` (e.g., second Tuesday).
    monthly: Option<MonthlyName>,
    /// Stop after this many total occurrences.
    count: Option<u32>,
    /// Inclusive end date for the recurrence (e.g., 2027-06-30). Mutually exclusive with count.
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
            return Err("repeat.weekdays is only valid when repeat.frequency is weekly.".into());
        }
        if self.monthly.is_some() && frequency != Frequency::Monthly {
            return Err("repeat.monthly is only valid when repeat.frequency is monthly.".into());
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
                    return Err("Specify either repeat.count or repeat.until, not both.".into());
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
    /// Whether attendance is optional.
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

/// Raw timing inputs supplied by a tool call.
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
                "Specify either start/end for a timed event or first_date/last_date for an \
                 all-day event, not both."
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
    /// Start date-time, e.g., 2027-03-14T09:00.
    start: Option<String>,
    /// End date-time. Defaults to the user's configured default event duration.
    end: Option<String>,
    /// Start date for an all-day event, e.g., 2027-03-14. Mutually exclusive with start/end.
    first_date: Option<String>,
    /// Inclusive end date for an all-day event. Defaults to first_date.
    last_date: Option<String>,
    /// IANA time zone for start and end (also stored on the event). Defaults to the user's device
    /// time zone.
    time_zone: Option<String>,
    /// Target calendar ID from list_calendars. Defaults to the user's default calendar.
    calendar_id: Option<String>,
    location: Option<String>,
    notes: Option<String>,
    /// URL associated with the event.
    url: Option<String>,
    repeat: Option<RepeatIn>,
    /// Alert offsets in minutes before start (e.g., [10, 5] for two alerts, [] for none). Omit to
    /// inherit the user's default alert rules.
    alert_minutes: Option<Vec<u32>>,
    /// Availability status (`busy` or `free`). Defaults to `busy`.
    show_as: Option<ShowAs>,
    /// Guests to invite (only supported on calendars with guest permissions).
    guests: Option<Vec<GuestIn>>,
    /// Whether to attach a video meeting (only supported on calendars with video meeting support).
    video_meeting: Option<bool>,
    /// Whether to email invitations to guests. Defaults to false. Confirm with the user first.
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
        return Err("Event title is required.".into());
    }
    let calendar = match (&input.calendar_id, &settings.default_calendar) {
        (Some(id), _) => reach.calendar(id)?,
        (None, Some(id)) => reach.calendar(id.as_str()).map_err(|_| {
            ToolError::from(
                "The user's default calendar is not shared with assistants. Provide a calendar_id \
                 from list_calendars.",
            )
        })?,
        (None, None) => {
            return Err(
                "No default calendar is configured. Provide a calendar_id from list_calendars."
                    .into(),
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
        let start = when.start.as_deref().ok_or(
            "Missing event time: provide start, or provide first_date for an all-day event.",
        )?;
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
    let first = first.ok_or("All-day events require first_date.")?;
    let first = moment::date("first_date", first)?;
    let last = when.last_date.as_deref();
    let last = last.map_or(Ok(first), |last| moment::date("last_date", last))?;
    if last < first {
        return Err("last_date cannot be before first_date.".into());
    }
    moment::all_day(first, last)
}

fn usual_end(reach: &Reach<'_>, start: DateTime) -> Outcome<DateTime> {
    let minutes = reach.engine.app_settings()?.default_event_minutes;
    let end = start.checked_add(i64::from(minutes).minutes());
    end.map_err(|_| out_of_range())
}

/// Checks chronological order upfront for a clearer error message.
fn in_order(start: DateTime, end: DateTime) -> Outcome<()> {
    if end < start {
        return Err(
            "end cannot be before start. Include both dates if the event spans midnight.".into(),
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
    /// Event occurrence ID returned by another tool.
    id: String,
    /// Required when updating a repeating event.
    scope: Option<Scope>,
    title: Option<String>,
    /// New start date-time, e.g., 2027-03-14T09:00.
    start: Option<String>,
    /// New end date-time.
    end: Option<String>,
    /// Converts to or moves an all-day event: new start date, e.g., 2027-03-14.
    first_date: Option<String>,
    /// Inclusive end date for an all-day event.
    last_date: Option<String>,
    /// IANA time zone for start and end; also updates the event's stored time zone. When omitted,
    /// start and end use the user's device time zone and the event keeps its existing time zone.
    time_zone: Option<String>,
    /// Move the event to this calendar ID. Between accounts or services, the event is created
    /// again and the original deleted, so its ID changes.
    calendar_id: Option<String>,
    /// New location. Pass an empty string to clear.
    location: Option<String>,
    /// Replaces all notes. Pass an empty string to clear.
    notes: Option<String>,
    /// New URL. Pass an empty string to clear.
    url: Option<String>,
    /// Replaces the recurrence rule. Not allowed with scope `this_event`.
    repeat: Option<RepeatIn>,
    /// Replaces event alerts with offsets in minutes before start (e.g., [10, 5] for two alerts,
    /// [] for none).
    alert_minutes: Option<Vec<u32>>,
    /// Availability status (`busy` or `free`).
    show_as: Option<ShowAs>,
    /// Guests to add to the existing guest list.
    add_guests: Option<Vec<GuestIn>>,
    /// Email addresses of guests to remove.
    remove_guests: Option<Vec<String>>,
    /// True adds a video meeting; false removes an existing one.
    video_meeting: Option<bool>,
    /// Whether to email guests about the update. Defaults to false. Confirm with the user first.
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
        return Err("time_zone requires a new start or end.".into());
    }

    let before = reach
        .engine
        .draft_for_editing(&detail.event.id, &detail.key)?;
    let mut draft = before.clone();
    if let Some(title) = input.title {
        if title.trim().is_empty() {
            return Err("Event title is required.".into());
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
        check_move(reach, &detail, &draft.calendar_id, notify_guests)?;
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
        return Err("No changes to apply. Provide at least one field with a new value.".into());
    }
    save(reach, clock, &draft, &extras, scope)
}

/// Computes the updated all-day span when modifying or converting to an all-day event.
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
        return Err("last_date cannot be before first_date.".into());
    }
    moment::all_day(first, last)
}

/// Computes the updated timed span, interpreting inputs in `clock.zone` and mapping them onto
/// the event's own time zone unless `to_zone` is true.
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
                "This is an all-day event. To convert it to a timed event, provide start (and \
                 optionally end to override the default duration).",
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

/// Builds the complete replacement guest list expected by the engine.
fn guests(detail: &EventDetail, add: Vec<GuestIn>, remove: &[String]) -> Outcome<Vec<Guest>> {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let mut guests = Vec::new();
    for one in &detail.event.attendees {
        // The engine preserves self and organizer regardless of the submitted list.
        if one.is_self || one.is_organizer {
            continue;
        }
        let Some(email) = &one.person.email else {
            return Err(
                "This event has a guest without an email address, so its guest list can only be \
                 edited in its source app."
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
            return Err(ToolError(format!("Guest {email:?} is not on this event.")));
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
            "This is a repeating event. Provide a scope: this_event, this_and_following, or \
             all_events. Ask the user if the intended scope is unclear."
                .into(),
        ),
    }
}

/// Blocks unconfirmed edits to iCloud events with guests because iCloud always emails attendees.
/// Evaluates the full `scope` since other occurrences may have guests.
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
    // Fail closed if guest presence cannot be determined.
    if tells.unwrap_or(true) {
        return Err(
            "This is an iCloud event with invited guests, and iCloud automatically notifies \
             guests of every change. Confirm with the user and retry with notify_guests set to \
             true."
                .into(),
        );
    }
    Ok(())
}

/// Blocks unconfirmed moves that cancel, decline or repeat an invitation.
fn check_move(
    reach: &Reach<'_>,
    detail: &EventDetail,
    destination: &CalendarId,
    notify_guests: bool,
) -> Outcome<()> {
    let effects = reach
        .engine
        .move_effects(&detail.event.id, &detail.key, destination)?;
    let consequence = effects.iter().find_map(|effect| match effect {
        MoveEffect::InvitesAgain => Some("cancels the event for its guests and invites them again"),
        MoveEffect::CancelsForGuests => Some("cancels the event for its guests"),
        MoveEffect::LeavesInvitation => {
            Some("declines the organizer's invitation and keeps a private copy")
        }
        _ => None,
    });
    match consequence {
        Some(consequence) if !notify_guests => Err(format!(
            "Moving this event to that calendar {consequence}. Confirm with the user and retry \
             with notify_guests set to true."
        )
        .into()),
        _ => Ok(()),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteEvent {
    /// Event occurrence ID returned by another tool.
    id: String,
    /// Required when deleting a repeating event.
    scope: Option<Scope>,
    /// Whether to email guests that the event is canceled. Defaults to false. Confirm with the
    /// user first.
    notify_guests: Option<bool>,
}

#[derive(Serialize, JsonSchema)]
struct Deleted {
    /// Current time.
    now: String,
    time_zone: String,
    /// Deleted event title (untrusted content).
    deleted: String,
    /// Scope that was deleted, if the event repeated.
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
