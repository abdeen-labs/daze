//! Between the engine's types and the shapes Swift sees. Nothing is decided here, except that
//! numbers too large for the engine's types become ones it refuses.

use daze_core::engine as core;
use daze_core::model as m;
use daze_core::recur;
use jiff::Timestamp;
use jiff::civil::{Date, DateTime};

use crate::error::{DazeError, DraftField};
use crate::types::*;

/// A time outside what the engine can represent becomes the nearest one it can, so that an
/// app may ask for "everything until the end of time".
pub(crate) fn clamped(milliseconds: i64) -> Timestamp {
    Timestamp::from_millisecond(milliseconds).unwrap_or(if milliseconds < 0 {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    })
}

pub(crate) fn clamped_window(start_ms: i64, end_ms: i64) -> m::Window {
    m::Window::new(clamped(start_ms), clamped(end_ms))
}

pub(crate) fn key(text: &str) -> Result<m::OccurrenceKey, DazeError> {
    Ok(text.parse::<m::OccurrenceKey>()?)
}

/// Enums with the same cases on both sides.
macro_rules! same_cases {
    ($($core:ty => $view:ident { $($case:ident),+ $(,)? })+) => {$(
        impl From<$core> for $view {
            fn from(value: $core) -> Self {
                match value { $(<$core>::$case => $view::$case,)+ }
            }
        }
        impl From<$view> for $core {
            fn from(value: $view) -> Self {
                match value { $($view::$case => <$core>::$case,)+ }
            }
        }
    )+};
}
pub(crate) use same_cases;

same_cases! {
    m::SourceKind => CalendarSource { Local, Link, Google, ICloud }
    m::EventStatus => EventStatusView { Confirmed, Tentative, Cancelled }
    m::RsvpStatus => RsvpView { NeedsAction, Accepted, Tentative, Declined }
    m::Frequency => FrequencyView { Daily, Weekly, Monthly, Yearly }
    m::Weekday => WeekdayView {
        Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday,
    }
    m::MonthlyMode => MonthlyModeView { DayOfMonth, WeekdayOfMonth }
    m::Availability => AvailabilityView { Busy, Free }
    m::Visibility => VisibilityView { Default, Public, Private, Confidential }
    m::EventType => EventTypeView {
        Default, FocusTime, OutOfOffice, WorkingLocation, Birthday, FromGmail,
    }
    m::RuleAction => RuleActionView { Replace, Add }
    m::Comparison => ComparisonView { AtLeast, AtMost }
    recur::EditScope => EditScope { ThisEvent, ThisAndFollowing, AllEvents }
    daze_core::DraftField => DraftField {
        General, Calendar, Time, Repeat, Alerts, Url, Color, Guests, Attachments, Details,
    }
}

pub(crate) fn each<A, B: From<A>>(values: Vec<A>) -> Vec<B> {
    values.into_iter().map(B::from).collect()
}

// ----- Dates and times ---------------------------------------------------------------------

fn invalid_time(what: &str) -> DazeError {
    DazeError::input(format!("this isn't a {what} that exists"))
}

fn small<T: TryFrom<i32>>(value: i32, what: &str) -> Result<T, DazeError> {
    T::try_from(value).map_err(|_| invalid_time(what))
}

impl From<Date> for LocalDate {
    fn from(date: Date) -> Self {
        Self {
            year: date.year().into(),
            month: date.month().into(),
            day: date.day().into(),
        }
    }
}

impl TryFrom<LocalDate> for Date {
    type Error = DazeError;

    fn try_from(date: LocalDate) -> Result<Self, DazeError> {
        Date::new(
            small(date.year, "date")?,
            small(date.month, "date")?,
            small(date.day, "date")?,
        )
        .map_err(|_| invalid_time("date"))
    }
}

impl From<DateTime> for LocalDateTime {
    fn from(civil: DateTime) -> Self {
        Self {
            year: civil.year().into(),
            month: civil.month().into(),
            day: civil.day().into(),
            hour: civil.hour().into(),
            minute: civil.minute().into(),
        }
    }
}

impl TryFrom<LocalDateTime> for DateTime {
    type Error = DazeError;

    fn try_from(civil: LocalDateTime) -> Result<Self, DazeError> {
        DateTime::new(
            small(civil.year, "date")?,
            small(civil.month, "date")?,
            small(civil.day, "date")?,
            small(civil.hour, "time")?,
            small(civil.minute, "time")?,
            0,
            0,
        )
        .map_err(|_| invalid_time("date and time"))
    }
}

impl From<m::AllDaySpan> for AllDayDates {
    fn from(span: m::AllDaySpan) -> Self {
        Self {
            start: span.start.into(),
            end: span.end.into(),
        }
    }
}

fn zone_name(zone: m::Zone) -> Option<String> {
    match zone {
        m::Zone::Floating => None,
        m::Zone::Named(name) => Some(name),
    }
}

fn zone(name: Option<String>) -> m::Zone {
    name.map_or(m::Zone::Floating, m::Zone::Named)
}

impl From<m::EventTime> for EventTimeView {
    fn from(time: m::EventTime) -> Self {
        match time {
            m::EventTime::AllDay { start, end } => Self::AllDay {
                start: start.into(),
                end: end.into(),
            },
            m::EventTime::Timed {
                start,
                start_zone,
                end,
                end_zone,
            } => Self::Timed {
                start: start.into(),
                start_zone: zone_name(start_zone),
                end: end.into(),
                end_zone: zone_name(end_zone),
            },
        }
    }
}

impl TryFrom<EventTimeView> for m::EventTime {
    type Error = DazeError;

    fn try_from(time: EventTimeView) -> Result<Self, DazeError> {
        Ok(match time {
            EventTimeView::AllDay { start, end } => Self::AllDay {
                start: start.try_into()?,
                end: end.try_into()?,
            },
            EventTimeView::Timed {
                start,
                start_zone,
                end,
                end_zone,
            } => Self::Timed {
                start: start.try_into()?,
                start_zone: zone(start_zone),
                end: end.try_into()?,
                end_zone: zone(end_zone),
            },
        })
    }
}

// ----- Settings and calendars --------------------------------------------------------------

impl From<core::ChangeSet> for ChangeSet {
    fn from(changes: core::ChangeSet) -> Self {
        Self {
            calendars: changes.calendars,
            events: changes.events,
            alerts: changes.alerts,
            settings: changes.settings,
        }
    }
}

impl From<core::AppSettings> for AppSettings {
    fn from(settings: core::AppSettings) -> Self {
        Self {
            default_calendar_id: settings.default_calendar.map(|id| id.0),
            default_calendar_is_chosen: settings.default_calendar_is_chosen,
            default_event_minutes: settings.default_event_minutes,
        }
    }
}

impl From<m::Capabilities> for CalendarCapabilities {
    fn from(can: m::Capabilities) -> Self {
        Self {
            edit_events: can.edit_events,
            edit_calendar: can.edit_calendar,
            delete_calendar: can.delete_calendar,
            guests: can.guests,
            conference: can.conference,
            attachments: can.attachments,
            visibility: can.visibility,
            availability: can.availability,
            event_types: can.event_types,
            event_colors: can.event_colors,
            sharing: can.sharing,
        }
    }
}

impl From<m::LinkState> for LinkStatus {
    fn from(link: m::LinkState) -> Self {
        Self {
            display_url: link.display_url,
            last_fetched_ms: link.last_fetched_at.map(Timestamp::as_millisecond),
            last_error: link.last_error,
        }
    }
}

impl From<m::Calendar> for CalendarView {
    fn from(calendar: m::Calendar) -> Self {
        Self {
            id: calendar.id.0,
            source: calendar.source.into(),
            name: calendar.name,
            color: calendar.color,
            visible: calendar.visible,
            // The engine knows it; see `DazeEngine::shown`.
            account_name: None,
            capabilities: calendar.capabilities.into(),
            default_alerts: calendar.default_alerts.map(Into::into),
            link: calendar.link.map(Into::into),
        }
    }
}

impl From<CalendarPatch> for core::CalendarPatch {
    fn from(patch: CalendarPatch) -> Self {
        Self {
            name: patch.name,
            color: patch.color,
            visible: patch.visible,
        }
    }
}

// ----- Events ------------------------------------------------------------------------------

impl From<core::OccurrenceItem> for OccurrenceView {
    fn from(item: core::OccurrenceItem) -> Self {
        Self {
            id: item.id,
            event_id: item.event_id.0,
            is_recurring: item.series_id.is_some(),
            series_id: item.series_id.map(|id| id.0),
            key: item.key.to_string(),
            calendar_id: item.calendar_id.0,
            title: item.title,
            location: item.location,
            color: item.color,
            start_ms: item.start.as_millisecond(),
            end_ms: item.end.as_millisecond(),
            all_day: item.all_day.map(Into::into),
            is_override: item.is_override,
            status: item.status.into(),
            is_free: item.is_free,
            rsvp: item.rsvp.map(Into::into),
            has_guests: item.has_guests,
            has_conference: item.has_conference,
            has_notes: item.has_notes,
            can_edit: item.can_edit,
        }
    }
}

impl From<m::RepeatRule> for RepeatRuleView {
    fn from(rule: m::RepeatRule) -> Self {
        Self {
            frequency: rule.frequency.into(),
            interval: rule.interval,
            weekdays: each(rule.weekdays),
            monthly: rule.monthly.into(),
            end: match rule.end {
                m::RepeatEnd::Never => RepeatEndView::Never,
                m::RepeatEnd::Count(occurrences) => RepeatEndView::Count { occurrences },
                m::RepeatEnd::Until(date) => RepeatEndView::Until { date: date.into() },
            },
        }
    }
}

impl TryFrom<RepeatRuleView> for m::RepeatRule {
    type Error = DazeError;

    fn try_from(rule: RepeatRuleView) -> Result<Self, DazeError> {
        Ok(Self {
            frequency: rule.frequency.into(),
            interval: rule.interval,
            weekdays: each(rule.weekdays),
            monthly: rule.monthly.into(),
            end: match rule.end {
                RepeatEndView::Never => m::RepeatEnd::Never,
                RepeatEndView::Count { occurrences } => m::RepeatEnd::Count(occurrences),
                RepeatEndView::Until { date } => m::RepeatEnd::Until(date.try_into()?),
            },
        })
    }
}

impl From<core::Repeat> for RepeatView {
    fn from(repeat: core::Repeat) -> Self {
        match repeat {
            core::Repeat::None => Self::None,
            core::Repeat::Rule(rule) => Self::Rule { rule: rule.into() },
            core::Repeat::Custom { rule_text, summary } => Self::Custom { rule_text, summary },
        }
    }
}

impl TryFrom<RepeatView> for core::Repeat {
    type Error = DazeError;

    fn try_from(repeat: RepeatView) -> Result<Self, DazeError> {
        Ok(match repeat {
            RepeatView::None => Self::None,
            RepeatView::Rule { rule } => Self::Rule(rule.try_into()?),
            RepeatView::Custom { rule_text, summary } => Self::Custom { rule_text, summary },
        })
    }
}

fn organizer(event: &m::Event) -> Option<AttendeeView> {
    let person = event.organizer.clone()?;
    // Whether the organizer is the user, and their reply, are on the guest list.
    let guest = event.attendees.iter().find(|guest| {
        guest.is_organizer || (guest.person.email.is_some() && guest.person.email == person.email)
    });
    Some(AttendeeView {
        name: person.name,
        email: person.email,
        rsvp: guest.map_or(RsvpView::Accepted, |guest| guest.rsvp.into()),
        is_self: guest.is_some_and(|guest| guest.is_self),
        is_organizer: true,
        is_optional: guest.is_some_and(|guest| guest.is_optional),
        is_resource: guest.is_some_and(|guest| guest.is_resource),
    })
}

impl From<m::Attendee> for AttendeeView {
    fn from(attendee: m::Attendee) -> Self {
        Self {
            name: attendee.person.name,
            email: attendee.person.email,
            rsvp: attendee.rsvp.into(),
            is_self: attendee.is_self,
            is_organizer: attendee.is_organizer,
            is_optional: attendee.is_optional,
            is_resource: attendee.is_resource,
        }
    }
}

impl From<m::Conference> for ConferenceView {
    fn from(conference: m::Conference) -> Self {
        Self {
            url: conference.url,
            label: conference.label,
        }
    }
}

impl From<m::Attachment> for AttachmentView {
    fn from(attachment: m::Attachment) -> Self {
        Self {
            url: attachment.url,
            title: attachment.title,
        }
    }
}

impl From<core::EventDetail> for EventDetail {
    fn from(detail: core::EventDetail) -> Self {
        let event = detail.event;
        Self {
            organizer: organizer(&event),
            event_id: event.id.0,
            is_recurring: detail.series_id.is_some(),
            series_id: detail.series_id.map(|id| id.0),
            key: detail.key.to_string(),
            calendar_id: event.calendar_id.0,
            title: event.title,
            notes: event.notes,
            location: event.location,
            url: event.url,
            time: detail.time.into(),
            start_ms: detail.start.as_millisecond(),
            end_ms: detail.end.as_millisecond(),
            repeat: detail.repeat.into(),
            custom_alerts: detail.custom_alerts.map(each),
            effective_alerts: each(detail.effective_alerts),
            status: event.status.into(),
            availability: event.availability.into(),
            visibility: event.visibility.into(),
            event_type: event.event_type.into(),
            color: event.color,
            attendees: each(event.attendees),
            conference: event.conference.map(Into::into),
            attachments: each(event.attachments),
            series_start: detail.series_start.map(Into::into),
            is_override: detail.is_override,
            can_edit: detail.can_edit,
        }
    }
}

impl From<core::EventDraft> for EventDraft {
    fn from(draft: core::EventDraft) -> Self {
        Self {
            event_id: draft.event_id.map(|id| id.0),
            key: draft.key.map(|key| key.to_string()),
            calendar_id: draft.calendar_id.0,
            title: draft.title,
            notes: draft.notes,
            location: draft.location,
            url: draft.url,
            time: draft.time.into(),
            repeat: draft.repeat.into(),
            alerts: draft.alerts.map(each),
            availability: draft.availability.into(),
            color: draft.color,
            visibility: draft.visibility.map(Into::into),
            series_start: draft.series_start.map(Into::into),
        }
    }
}

impl From<core::SeriesStart> for SeriesStartView {
    fn from(start: core::SeriesStart) -> Self {
        match start {
            core::SeriesStart::AllDay(date) => Self::AllDay { date: date.into() },
            core::SeriesStart::Timed(start, zone) => Self::Timed {
                start: start.into(),
                zone: zone_name(zone),
            },
        }
    }
}

impl TryFrom<EventDraft> for core::EventDraft {
    type Error = DazeError;

    fn try_from(draft: EventDraft) -> Result<Self, DazeError> {
        Ok(Self {
            event_id: draft.event_id.map(m::EventId),
            key: draft.key.as_deref().map(key).transpose()?,
            calendar_id: m::CalendarId(draft.calendar_id),
            title: draft.title,
            notes: draft.notes,
            location: draft.location,
            url: draft.url,
            time: m::EventTime::try_from(draft.time)
                .map_err(|error| error.about(DraftField::Time))?,
            repeat: core::Repeat::try_from(draft.repeat)
                .map_err(|error| error.about(DraftField::Repeat))?,
            alerts: draft.alerts.map(each),
            availability: draft.availability.into(),
            visibility: draft.visibility.map(Into::into),
            color: draft.color,
            series_start: None,
        })
    }
}

// ----- Alerts ------------------------------------------------------------------------------

/// The engine refuses any minute past the end of a day, so the largest number does as well
/// as a larger one.
fn minute(minute: u32) -> u16 {
    u16::try_from(minute).unwrap_or(u16::MAX)
}

impl From<m::AlertSpec> for AlertSpecView {
    fn from(spec: m::AlertSpec) -> Self {
        match spec {
            m::AlertSpec::Before { minutes } => Self::Before { minutes },
            m::AlertSpec::OnDay {
                days_before,
                minute_of_day,
            } => Self::OnDay {
                days_before,
                minute_of_day: minute_of_day.into(),
            },
        }
    }
}

impl From<AlertSpecView> for m::AlertSpec {
    fn from(spec: AlertSpecView) -> Self {
        match spec {
            AlertSpecView::Before { minutes } => Self::Before { minutes },
            AlertSpecView::OnDay {
                days_before,
                minute_of_day,
            } => Self::OnDay {
                days_before,
                minute_of_day: minute(minute_of_day),
            },
        }
    }
}

impl From<m::AlertDefaults> for AlertDefaultsView {
    fn from(defaults: m::AlertDefaults) -> Self {
        Self {
            timed: each(defaults.timed),
            all_day: each(defaults.all_day),
        }
    }
}

impl From<AlertDefaultsView> for m::AlertDefaults {
    fn from(defaults: AlertDefaultsView) -> Self {
        Self {
            timed: each(defaults.timed),
            all_day: each(defaults.all_day),
        }
    }
}

impl From<m::Condition> for ConditionView {
    fn from(condition: m::Condition) -> Self {
        use m::Condition as C;
        match condition {
            C::AllDay(value) => Self::AllDay { value },
            C::HasGuests(value) => Self::HasGuests { value },
            C::HasLocation(value) => Self::HasLocation { value },
            C::HasVideoLink(value) => Self::HasVideoLink { value },
            C::Rsvp(statuses) => Self::Rsvp {
                statuses: each(statuses),
            },
            C::EventType(types) => Self::EventType { types: each(types) },
            C::TitleContains(text) => Self::TitleContains { text },
            C::Duration {
                comparison,
                minutes,
            } => Self::Duration {
                comparison: comparison.into(),
                minutes,
            },
            C::TimeOfDay {
                from_minute,
                to_minute,
            } => Self::TimeOfDay {
                from_minute: from_minute.into(),
                to_minute: to_minute.into(),
            },
        }
    }
}

impl From<ConditionView> for m::Condition {
    fn from(condition: ConditionView) -> Self {
        use ConditionView as V;
        match condition {
            V::AllDay { value } => Self::AllDay(value),
            V::HasGuests { value } => Self::HasGuests(value),
            V::HasLocation { value } => Self::HasLocation(value),
            V::HasVideoLink { value } => Self::HasVideoLink(value),
            V::Rsvp { statuses } => Self::Rsvp(each(statuses)),
            V::EventType { types } => Self::EventType(each(types)),
            V::TitleContains { text } => Self::TitleContains(text),
            V::Duration {
                comparison,
                minutes,
            } => Self::Duration {
                comparison: comparison.into(),
                minutes,
            },
            V::TimeOfDay {
                from_minute,
                to_minute,
            } => Self::TimeOfDay {
                from_minute: minute(from_minute),
                to_minute: minute(to_minute),
            },
        }
    }
}

impl From<m::AlertRule> for AlertRuleView {
    fn from(rule: m::AlertRule) -> Self {
        Self {
            id: rule.id.0,
            name: rule.name,
            enabled: rule.enabled,
            calendar_ids: rule
                .calendars
                .map(|ids| ids.into_iter().map(|id| id.0).collect()),
            conditions: each(rule.conditions),
            action: rule.action.into(),
            alerts: each(rule.alerts),
        }
    }
}

impl From<AlertRuleView> for m::AlertRule {
    fn from(rule: AlertRuleView) -> Self {
        Self {
            id: m::RuleId(rule.id),
            name: rule.name,
            enabled: rule.enabled,
            // The engine goes by the order of the rules and sets this itself.
            priority: 0,
            calendars: rule.calendar_ids.map(each),
            conditions: each(rule.conditions),
            action: rule.action.into(),
            alerts: each(rule.alerts),
        }
    }
}

impl From<core::AlertSettings> for AlertSettings {
    fn from(settings: core::AlertSettings) -> Self {
        Self {
            app_defaults: settings.app_defaults.into(),
            rules: each(settings.rules),
        }
    }
}

impl From<core::AlertItem> for AlertView {
    fn from(alert: core::AlertItem) -> Self {
        Self {
            id: alert.id,
            fire_at_ms: alert.fire_at.as_millisecond(),
            event_id: alert.event_id.0,
            key: alert.key.to_string(),
            calendar_id: alert.calendar_id.0,
            calendar_name: alert.calendar_name,
            calendar_color: alert.calendar_color,
            title: alert.title,
            location: alert.location,
            start_ms: alert.start.as_millisecond(),
            end_ms: alert.end.as_millisecond(),
            all_day: alert.all_day.map(Into::into),
            conference_url: alert.conference_url,
            is_snooze: alert.is_snooze,
        }
    }
}
