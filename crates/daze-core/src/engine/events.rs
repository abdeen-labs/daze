//! Event querying, editing, and deletion.

use std::cmp::Reverse;
use std::collections::HashMap;

use jiff::civil::{Date, DateTime};
use jiff::{SignedDuration, Timestamp, ToSpan};

use super::validate::{check_alerts, check_time, is_color};
use super::view::{conference_url, web_url, with_safe_links};
use super::{
    ChangeSet, Core, Engine, EventDetail, EventDraft, EventExtras, Guest, OccurrenceItem, Repeat,
    SeriesStart, check_color, lock,
};
use crate::calls::detect_conference;
use crate::error::{DraftField, Error, Result};
use crate::google::event::marks_another_date;
use crate::model::{
    Attachment, Attendee, Availability, Calendar, CalendarId, Conference, Event, EventAlerts,
    EventId, EventTime, EventType, Occurrence, OccurrenceKey, Person, Recurrence, RepeatEnd,
    RepeatRule, RsvpStatus, TypeDetails, Visibility, Window, Zone, to_civil,
};
use crate::moving::{has_own_meeting, is_recreated};
use crate::provider::{EventAccess, Located, SaveRequest, SaveTarget, WriteContext, stored};
use crate::recur::{self, EditScope};
use crate::store::TextFilter;

const MINUTES_PER_DAY: i64 = 24 * 60;

impl Engine {
    /// Every occurrence in visible calendars that overlaps the window, sorted by start. An
    /// event that can't be used is left out rather than failing the whole query.
    pub fn occurrences(&self, window: Window) -> Result<Vec<OccurrenceItem>> {
        let mut calendars = self.core.calendars()?;
        calendars.retain(|calendar| calendar.visible);
        let copies = self.core.copies(&calendars)?;
        let mut items = Vec::new();
        self.core.each_occurrence(
            &calendars,
            window,
            &mut |calendar, occurrence, event, series| {
                if !copies.is_hidden(event, series) {
                    let is_copy = copies.is_copy(event, series);
                    items.push(item(calendar, occurrence, event, is_copy));
                }
            },
        )?;
        // All-day events first and longer ones before shorter, then by ID so that events at
        // the same time never trade places between two queries.
        items.sort_by(|a, b| {
            let order = |item: &OccurrenceItem| (item.start, item.all_day.is_none());
            (order(a), Reverse(a.end), &a.id).cmp(&(order(b), Reverse(b.end), &b.id))
        });
        Ok(items)
    }

    pub fn event_detail(&self, event_id: &EventId, key: &OccurrenceKey) -> Result<EventDetail> {
        let core = &self.core;
        let located = core.locate_moved(event_id, key)?;
        let calendar = core.calendar(&located.event.calendar_id)?;
        let content = with_series_alerts(&located.event, located.series.as_ref());
        let copies = core.copies(&core.calendars()?)?;
        let mirrored_from = copies.source_of(&located.event, located.series.as_ref());
        let effective_alerts = match mirrored_from {
            Some(_) => Vec::new(),
            None => core.effective_alerts(&calendar, &content, &located.occurrence)?,
        };
        Ok(EventDetail {
            repeat: repeat_of(&located),
            series_start: series_start(&located),
            custom_alerts: custom_alerts(&content),
            effective_alerts,
            series_id: located.occurrence.series_id.clone(),
            key: located.occurrence.key.clone(),
            time: located.time,
            start: located.occurrence.start,
            end: located.occurrence.end,
            is_override: located.occurrence.is_override,
            can_edit: calendar.capabilities.edit_events && mirrored_from.is_none(),
            mirrored_from: mirrored_from.map(str::to_string),
            event: with_safe_links(located.event),
        })
    }

    /// Creates a draft for a new event in the default calendar. A timed draft with no
    /// positive duration uses the default event length. For an all-day draft, pass local
    /// midnight of the first day and of the day after the last day.
    pub fn draft_for_new_event(
        &self,
        start: Timestamp,
        end: Timestamp,
        all_day: bool,
    ) -> Result<EventDraft> {
        let core = &self.core;
        let (calendar, _) = core.default_calendar()?.ok_or_else(|| {
            Error::NotFound(
                "no default calendar available; choose or create a writable calendar first"
                    .to_string(),
            )
        })?;
        let device = core.device();
        let out_of_range = |e: jiff::Error| Error::InvalidTime(e.to_string());
        let time = if all_day {
            let first = to_civil(start, &device.zone).date();
            let after_first = first.checked_add(1.day()).map_err(out_of_range)?;
            let end = end.to_zoned_datetime(device.zone.clone());
            // The end is exclusive, so one where a day begins doesn't touch that day. In some
            // zones a clock change skips midnight, and the day begins at 1:00.
            let end = if end == end.start_of_day().map_err(out_of_range)? {
                end.date()
            } else {
                end.date().checked_add(1.day()).map_err(out_of_range)?
            };
            EventTime::AllDay {
                start: first,
                end: end.max(after_first),
            }
        } else {
            let end = if end > start {
                end
            } else {
                let length = SignedDuration::from_mins(core.default_event_minutes()?.into());
                start.checked_add(length).map_err(out_of_range)?
            };
            EventTime::Timed {
                start: to_the_minute(to_civil(start, &device.zone)),
                start_zone: Zone::Named(device.name.clone()),
                end: to_the_minute(to_civil(end, &device.zone)),
                end_zone: Zone::Named(device.name),
            }
        };
        Ok(EventDraft {
            event_id: None,
            key: None,
            calendar_id: calendar.id,
            title: String::new(),
            notes: None,
            location: None,
            url: None,
            time,
            repeat: Repeat::None,
            series_start: None,
            alerts: None,
            availability: Availability::Busy,
            visibility: Some(Visibility::Default),
            color: None,
        })
    }

    /// A draft holding one occurrence's current values.
    pub fn draft_for_editing(&self, event_id: &EventId, key: &OccurrenceKey) -> Result<EventDraft> {
        let located = self.core.locate(event_id, Some(key))?;
        self.core
            .check_editable(&self.core.calendar(&located.event.calendar_id)?)?;
        self.core.check_not_copy(&located)?;
        Ok(draft_of(&located))
    }

    /// Saves a draft and returns the ID of the saved event. No-ops if nothing changed.
    ///
    /// With [`EditScope::ThisEvent`], the repeat rule cannot change.
    /// Validation errors are returned as [`Error::InvalidDraft`].
    pub fn save_event(&self, draft: &EventDraft, scope: EditScope) -> Result<EventId> {
        self.save_event_with(draft, &EventExtras::default(), scope)
    }

    /// Saves a draft along with optional guests, meeting link, attachments, or special event
    /// type details (focus time, out of office, or working location).
    pub fn save_event_with(
        &self,
        draft: &EventDraft,
        extras: &EventExtras,
        scope: EditScope,
    ) -> Result<EventId> {
        let core = &self.core;
        let _editing = lock(&core.editing);
        let (saved, reschedules) = match &draft.event_id {
            None => {
                let created = core.create_event(draft, extras);
                (created.map_err(Error::about_draft)?, None)
            }
            Some(id) => {
                let located = core.locate(id, draft.key.as_ref())?;
                let changed = core.change_event(draft, extras, &located, scope);
                match changed.map_err(Error::about_draft)? {
                    Some(saved) => (saved, Some(located)),
                    None => return Ok(id.clone()),
                }
            }
        };
        core.announce(ChangeSet::EVENTS);
        if let Some(before) = reschedules {
            core.rearm_if_moved(&saved, &before);
        }
        self.send_soon();
        Ok(saved)
    }

    /// Like [`Engine::shift_occurrence_with`], without emailing guests.
    pub fn shift_occurrence(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        start_delta_minutes: i64,
        end_delta_minutes: i64,
        scope: EditScope,
    ) -> Result<()> {
        let deltas = (start_delta_minutes, end_delta_minutes);
        self.shift_occurrence_with(event_id, key, deltas, scope, false)
    }

    /// Moves or resizes an occurrence by wall-clock minutes at its start and end, as a drag
    /// does. All-day occurrences move in whole days. `notify_guests` controls whether the
    /// provider emails guests; see [`Engine::shift_notice`].
    pub fn shift_occurrence_with(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        (start_delta_minutes, end_delta_minutes): (i64, i64),
        scope: EditScope,
        notify_guests: bool,
    ) -> Result<()> {
        let core = &self.core;
        let _editing = lock(&core.editing);
        let located = core.locate(event_id, Some(key))?;
        let calendar = core.calendar(&located.event.calendar_id)?;
        core.check_editable(&calendar)?;
        core.check_not_copy(&located)?;
        if start_delta_minutes == 0 && end_delta_minutes == 0 {
            return Ok(());
        }
        let device = core.device();
        let context = WriteContext {
            device_zone: &device.zone,
            now: (core.clock)(),
            notify_guests,
        };
        let time = shifted(&located.time, start_delta_minutes, end_delta_minutes)?;
        let mut event = base_row(&located, scope).clone();
        event.time = check_time(&time, &context)?;
        let saved = core.provider(calendar.source)?.save(&SaveRequest {
            calendar: &calendar,
            event: &event,
            target: Some(SaveTarget {
                located: &located,
                scope,
                only_time: true,
            }),
            move_to: None,
            context,
        })?;
        core.announce(ChangeSet::EVENTS);
        core.rearm_if_moved(&saved, &located);
        self.send_soon();
        Ok(())
    }

    /// Like [`Engine::delete_event_with`], without emailing guests.
    pub fn delete_event(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
    ) -> Result<()> {
        self.delete_event_with(event_id, key, scope, false)
    }

    /// Deletes an event. `notify_guests` controls whether the provider sends cancellation emails.
    pub fn delete_event_with(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
        notify_guests: bool,
    ) -> Result<()> {
        let core = &self.core;
        let _editing = lock(&core.editing);
        let located = core.locate(event_id, Some(key))?;
        let calendar = core.calendar(&located.event.calendar_id)?;
        core.check_editable(&calendar)?;
        core.check_not_copy(&located)?;
        let device = core.device();
        let context = WriteContext {
            device_zone: &device.zone,
            now: (core.clock)(),
            notify_guests,
        };
        core.remove_event(&calendar, &located, scope, &context)?;
        core.announce(ChangeSet::EVENTS);
        self.send_soon();
        Ok(())
    }
}

/// Receives an occurrence with its calendar, the event whose content it shows, and its series.
pub(super) type Visit<'a> = dyn FnMut(&Calendar, &Occurrence, &Event, Option<&Event>) + 'a;

impl Core {
    /// Merges the occurrences of every source. Returns the calendars that couldn't be read.
    pub(super) fn each_occurrence(
        &self,
        calendars: &[Calendar],
        window: Window,
        visit: &mut Visit<'_>,
    ) -> Result<Vec<CalendarId>> {
        self.each_matching(calendars, window, None, visit)
    }

    /// Like [`Core::each_occurrence`], skipping stored events rejected by `filter`.
    /// This is a prefilter optimization only: live sources are not filtered, and a recurring
    /// series yields all of its occurrences whenever the series or any override matches.
    pub(super) fn each_matching(
        &self,
        calendars: &[Calendar],
        window: Window,
        filter: Option<&TextFilter<'_>>,
        visit: &mut Visit<'_>,
    ) -> Result<Vec<CalendarId>> {
        let zone = self.device().zone;
        let departing = self.departing()?;
        let by_id: HashMap<&CalendarId, &Calendar> = calendars
            .iter()
            .map(|calendar| (&calendar.id, calendar))
            .collect();
        let mut found = |occurrence: &Occurrence, event: &Event, series: Option<&Event>| {
            if let Some(calendar) = by_id.get(&event.calendar_id)
                && !event.is_cancelled()
                && !departing.includes(occurrence)
            {
                visit(calendar, occurrence, event, series);
            }
        };

        let mut in_store = Vec::new();
        let mut live = Vec::new();
        for provider in self.providers() {
            let ids: Vec<CalendarId> = calendars
                .iter()
                .filter(|calendar| provider.serves(calendar.source))
                .map(|calendar| calendar.id.clone())
                .collect();
            match provider.events() {
                EventAccess::Stored => in_store.extend(ids),
                EventAccess::Live(events) if !ids.is_empty() => live.push((events, ids)),
                EventAccess::Live(_) => {}
            }
        }
        stored::for_each_occurrence(
            &self.store,
            &in_store,
            window,
            filter,
            &zone,
            &mut found,
            &mut |event, error| self.report_unusable(event, error),
        )?;
        let mut unread = Vec::new();
        for (events, ids) in live {
            match events.occurrences(&ids, window, &zone) {
                Ok(placed) => {
                    for placed in placed {
                        found(&placed.occurrence, &placed.event, placed.series.as_ref());
                    }
                }
                // Another app's store failing is no reason to hide everything else.
                Err(error) => {
                    log::warn!("live events were left out: {}", super::kind(&error));
                    unread.extend(ids);
                }
            }
        }
        Ok(unread)
    }

    fn create_event(&self, draft: &EventDraft, extras: &EventExtras) -> Result<EventId> {
        let calendar = self.draft_calendar(draft)?;
        self.check_editable(&calendar)?;
        let device = self.device();
        let context = WriteContext {
            device_zone: &device.zone,
            now: (self.clock)(),
            notify_guests: extras.notify_guests,
        };
        let time = check_time(&draft.time, &context)?;
        let mut event = Event::new(calendar.id.clone(), "", time);
        fill(&mut event, draft, None, &calendar)?;
        fill_extras(&mut event, extras, &calendar, true)?;
        event.recurrence = match &draft.repeat {
            Repeat::None => None,
            Repeat::Rule(rule) => Some(one_rule(rule_text(rule, &event.time, None, &context)?)),
            Repeat::Custom { .. } => return Err(nothing_to_keep()),
        };
        self.provider(calendar.source)?.save(&SaveRequest {
            calendar: &calendar,
            event: &event,
            target: None,
            move_to: None,
            context,
        })
    }

    pub(super) fn draft_calendar(&self, draft: &EventDraft) -> Result<Calendar> {
        self.calendar(&draft.calendar_id)
            .map_err(|error| error.about(DraftField::Calendar))
    }

    /// `None` when the draft is what is stored already.
    fn change_event(
        &self,
        draft: &EventDraft,
        extras: &EventExtras,
        located: &Located,
        scope: EditScope,
    ) -> Result<Option<EventId>> {
        let calendar = self.calendar(&located.event.calendar_id)?;
        self.check_editable(&calendar)?;
        self.check_not_copy(located)?;
        let destination = self.draft_calendar(draft)?;
        self.check_editable(&destination)?;

        let before = draft_of(located);
        let time = keep_seconds(&draft.time, &located.time);
        let same_time = time == located.time;
        let same_repeat = draft.repeat.is_same(&before.repeat);
        let no_extras = EventExtras {
            notify_guests: extras.notify_guests,
            ..EventExtras::default()
        };
        if is_unchanged(draft, &before, located) && *extras == no_extras {
            return Ok(None);
        }

        let device = self.device();
        let context = WriteContext {
            device_zone: &device.zone,
            now: (self.clock)(),
            notify_guests: extras.notify_guests,
        };
        let mut event = base_row(located, scope).clone();
        // An unchanged time isn't checked: a feed's or provider's may break the rules, and
        // that is no reason to refuse a new title.
        event.time = if same_time {
            time
        } else {
            check_time(&time, &context)?
        };
        fill(
            &mut event,
            draft,
            Some((&before, &located.event)),
            &destination,
        )?;
        fill_extras(&mut event, extras, &destination, false)?;
        if let Some(series) = &located.series
            && scope == EditScope::ThisEvent
            && draft.alerts.is_none()
            && before.alerts.is_some()
            && series.alerts != EventAlerts::Inherit
        {
            // Clearing custom alerts on an override causes it to inherit the series' custom
            // alerts rather than alert rules, which would silently ignore the user's choice.
            return Err(refused(
                DraftField::Alerts,
                "this series uses custom alerts, so a single occurrence cannot inherit alert \
                 rules; choose alerts for it or edit all events",
            ));
        }
        event.recurrence = match (&draft.repeat, &located.series) {
            (_, Some(series)) if same_repeat => series.recurrence.clone(),
            (_, Some(_)) if scope == EditScope::ThisEvent => {
                return Err(Error::InvalidRecurrence(
                    "recurrence changes cannot apply to a single occurrence; choose this and \
                     following, or all events"
                        .to_string(),
                ));
            }
            (Repeat::None, _) => None,
            (Repeat::Custom { .. }, Some(series)) => series.recurrence.clone(),
            (Repeat::Custom { .. }, None) => return Err(nothing_to_keep()),
            (Repeat::Rule(rule), None) => {
                Some(one_rule(rule_text(rule, &event.time, None, &context)?))
            }
            (Repeat::Rule(rule), Some(series)) => {
                // The occurrence may sit on another day than its rule put it. What "the third
                // Tuesday" means then comes from the rule's day, unless the user moved it.
                let anchor = if same_time {
                    recur::occurrence_time(series, &[], &located.occurrence.key, &device.zone)
                        .unwrap_or_else(|_| event.time.clone())
                } else {
                    event.time.clone()
                };
                let first = (scope == EditScope::AllEvents).then(|| start_date(&series.time));
                Some(one_rule(rule_text(rule, &anchor, first, &context)?))
            }
        };
        if is_recreated(&calendar, &destination) {
            let ends = (&calendar, &destination);
            return self
                .recreate(ends, located, scope, &event, &context)
                .map(Some);
        }
        self.provider(calendar.source)?
            .save(&SaveRequest {
                calendar: &calendar,
                event: &event,
                target: Some(SaveTarget {
                    located,
                    scope,
                    only_time: false,
                }),
                move_to: (destination.id != calendar.id).then_some(&destination.id),
                context,
            })
            .map(Some)
    }

    /// See [`Core::rearm`]. A failure here isn't worth failing the edit for, which is stored.
    fn rearm_if_moved(&self, saved: &EventId, before: &Located) {
        let now = (self.clock)();
        let result = match self.locate(saved, Some(&before.occurrence.key)) {
            Ok(after)
                if after.occurrence.key == before.occurrence.key
                    && after.occurrence.start != before.occurrence.start =>
            {
                self.rearm_occurrence(&after, now)
            }
            // The occurrence has another key now, and so its alerts have other IDs.
            Ok(_) | Err(Error::NotFound(_)) => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            log::warn!("alerts of moved event {saved}: {}", super::kind(&error));
        }
    }
}

pub(super) fn item(
    calendar: &Calendar,
    occurrence: &Occurrence,
    event: &Event,
    is_copy: bool,
) -> OccurrenceItem {
    let id = match &occurrence.series_id {
        Some(series) => format!("{series}/{}", occurrence.key),
        // Without the key, which is its start: it would change on every move.
        None => occurrence.event_id.0.clone(),
    };
    OccurrenceItem {
        id,
        event_id: occurrence.event_id.clone(),
        series_id: occurrence.series_id.clone(),
        key: occurrence.key.clone(),
        calendar_id: calendar.id.clone(),
        title: event.title.clone(),
        location: event.location.clone(),
        color: event
            .color
            .as_ref()
            .filter(|color| is_color(color))
            .unwrap_or(&calendar.color)
            .clone(),
        start: occurrence.start,
        end: occurrence.end,
        all_day: occurrence.all_day,
        is_override: occurrence.is_override,
        status: event.status,
        is_free: event.availability == Availability::Free,
        rsvp: event.self_rsvp(),
        has_guests: event.has_guests(),
        has_conference: conference_url(event).is_some(),
        has_notes: event.notes.as_ref().is_some_and(|notes| !notes.is_empty()),
        is_birthday: event.event_type == EventType::Birthday && !marks_another_date(event),
        can_edit: calendar.capabilities.edit_events && !is_copy,
    }
}

/// Returns the event with effective alerts: an override with `Inherit` inherits its series'
/// custom alerts.
pub(super) fn with_series_alerts(event: &Event, series: Option<&Event>) -> Event {
    let mut event = event.clone();
    if event.alerts == EventAlerts::Inherit
        && let Some(series) = series
    {
        event.alerts = series.alerts.clone();
    }
    event
}

fn custom_alerts(event: &Event) -> Option<Vec<crate::model::AlertSpec>> {
    match &event.alerts {
        EventAlerts::Inherit => None,
        EventAlerts::Custom(specs) => Some(specs.clone()),
    }
}

/// The row an edit starts from, which supplies everything the editor doesn't show.
fn base_row(located: &Located, scope: EditScope) -> &Event {
    match (&located.series, scope) {
        (Some(series), EditScope::ThisAndFollowing | EditScope::AllEvents) => series,
        _ => &located.event,
    }
}

fn repeat_of(located: &Located) -> Repeat {
    let series = located.series.as_ref();
    series.map_or(Repeat::None, |series| {
        shown_repeat(series.recurrence.as_ref(), &series.time)
    })
}

pub(crate) fn shown_repeat(recurrence: Option<&Recurrence>, start: &EventTime) -> Repeat {
    let Some(recurrence) = recurrence else {
        return Repeat::None;
    };
    if let ([rule], []) = (
        recurrence.rules.as_slice(),
        recurrence.exclusion_rules.as_slice(),
    ) && let Some(rule) = recur::repeat_rule_from_rrule(rule, start)
    {
        return Repeat::Rule(rule);
    }
    let mut lines: Vec<String> = Vec::new();
    lines.extend(recurrence.rules.iter().map(|rule| format!("RRULE:{rule}")));
    lines.extend(
        recurrence
            .exclusion_rules
            .iter()
            .map(|rule| format!("EXRULE:{rule}")),
    );
    if !recurrence.extra_dates.is_empty() {
        let dates: Vec<String> = recurrence
            .extra_dates
            .iter()
            .map(|k| k.to_string())
            .collect();
        lines.push(format!("RDATE:{}", dates.join(",")));
    }
    Repeat::Custom {
        rule_text: lines.join("\n"),
        summary: recur::describe_recurrence(recurrence, start),
    }
}

fn series_start(located: &Located) -> Option<SeriesStart> {
    Some(match &located.series.as_ref()?.time {
        EventTime::AllDay { start, .. } => SeriesStart::AllDay(*start),
        EventTime::Timed {
            start, start_zone, ..
        } => SeriesStart::Timed(to_the_minute(*start), start_zone.clone()),
    })
}

pub(super) fn draft_of(located: &Located) -> EventDraft {
    let content = with_series_alerts(&located.event, located.series.as_ref());
    EventDraft {
        event_id: Some(content.id.clone()),
        key: Some(located.occurrence.key.clone()),
        calendar_id: content.calendar_id.clone(),
        repeat: repeat_of(located),
        series_start: series_start(located),
        alerts: custom_alerts(&content),
        time: match &located.time {
            EventTime::Timed {
                start,
                start_zone,
                end,
                end_zone,
            } => EventTime::Timed {
                start: to_the_minute(*start),
                start_zone: start_zone.clone(),
                end: to_the_minute(*end),
                end_zone: end_zone.clone(),
            },
            all_day => all_day.clone(),
        },
        url: content.url.as_deref().and_then(web_url).map(str::to_string),
        title: content.title,
        notes: content.notes,
        location: content.location,
        availability: content.availability,
        visibility: Some(content.visibility),
        color: content.color,
    }
}

/// Returns whether saving `draft` would produce no changes relative to `before`, the event's
/// current draft.
pub(super) fn is_unchanged(draft: &EventDraft, before: &EventDraft, located: &Located) -> bool {
    let same = EventDraft {
        event_id: before.event_id.clone(),
        key: before.key.clone(),
        time: before.time.clone(),
        series_start: before.series_start.clone(),
        repeat: if draft.repeat.is_same(&before.repeat) {
            before.repeat.clone()
        } else {
            draft.repeat.clone()
        },
        visibility: draft.visibility.or(before.visibility),
        ..draft.clone()
    };
    keep_seconds(&draft.time, &located.time) == located.time && same == *before
}

/// Copies what the editor shows into `event`. `before` is the draft and the row the editor
/// started from: a field the user left alone keeps its stored value, which can hold something
/// the editor didn't show, such as an address that isn't a web link.
fn fill(
    event: &mut Event,
    draft: &EventDraft,
    before: Option<(&EventDraft, &Event)>,
    calendar: &Calendar,
) -> Result<()> {
    let text = |new: &Option<String>| {
        new.as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    match before {
        Some((shown, row)) if shown.title == draft.title => event.title = row.title.clone(),
        _ => event.title = draft.title.trim().to_string(),
    }
    match before {
        Some((shown, row)) if shown.notes == draft.notes => event.notes = row.notes.clone(),
        _ => event.notes = text(&draft.notes),
    }
    match before {
        Some((shown, row)) if shown.location == draft.location => {
            event.location = row.location.clone();
        }
        _ => event.location = text(&draft.location),
    }
    match before {
        Some((shown, row)) if shown.url == draft.url => event.url = row.url.clone(),
        _ => {
            event.url = text(&draft.url);
            if event
                .url
                .as_deref()
                .is_some_and(|url| web_url(url).is_none())
            {
                return Err(refused(
                    DraftField::Url,
                    "event URL must start with http:// or https://",
                ));
            }
        }
    }
    match before {
        Some((shown, row)) if shown.color == draft.color => event.color = row.color.clone(),
        _ => {
            if let Some(color) = &draft.color {
                check_color(color).map_err(|error| error.about(DraftField::Color))?;
                if !calendar.capabilities.event_colors {
                    return Err(Error::ReadOnly(format!(
                        "calendar {} does not support per-event colors",
                        calendar.id
                    )));
                }
            }
            event.color = draft.color.clone();
        }
    }
    match before {
        Some((shown, row)) if shown.alerts == draft.alerts => {
            // `Inherit` on an override means the series' alerts, which `event` already carries
            // when started from the series row.
            if row.alerts != EventAlerts::Inherit {
                event.alerts = row.alerts.clone();
            }
        }
        _ => {
            event.alerts = match &draft.alerts {
                None => EventAlerts::Inherit,
                Some(specs) => {
                    check_alerts(specs).map_err(|error| error.about(DraftField::Alerts))?;
                    EventAlerts::Custom(specs.clone())
                }
            };
        }
    }
    event.availability = draft.availability;
    let shown = before
        .and_then(|(shown, _)| shown.visibility)
        .unwrap_or(Visibility::Default);
    let visibility = draft.visibility.unwrap_or(shown);
    if visibility != shown && !calendar.capabilities.visibility {
        return Err(Error::ReadOnly(format!(
            "calendar {} does not support event visibility",
            calendar.id
        )));
    }
    if visibility != shown || before.is_none() {
        event.visibility = visibility;
    }
    // For calendars without native conferencing, detect links from text fields so video-link
    // alert rules still match. Preserve native conference data so moving to a non-conference
    // calendar can copy the link into the event text.
    if !calendar.capabilities.conference && !has_own_meeting(event) {
        event.conference = detect_conference(
            event.location.as_deref(),
            event.notes.as_deref(),
            event.url.as_deref(),
        );
    }
    Ok(())
}

/// Applies what goes beyond a draft, if the calendar supports it.
fn fill_extras(
    event: &mut Event,
    extras: &EventExtras,
    calendar: &Calendar,
    is_new: bool,
) -> Result<()> {
    let can = calendar.capabilities;
    let supported = |wanted: bool, can: bool, what: &str| {
        if !wanted || can {
            return Ok(());
        }
        Err(Error::ReadOnly(format!(
            "calendar {} does not support {what}",
            calendar.id
        )))
    };
    supported(extras.guests.is_some(), can.guests, "guests")?;
    supported(extras.meeting.is_some(), can.conference, "meeting links")?;
    supported(extras.attachments.is_some(), can.attachments, "attachments")?;
    if let Some(guests) = &extras.guests {
        event.attendees = with_guests(&event.attendees, guests)?;
    }
    match extras.meeting {
        Some(true) if event.conference.is_none() => {
            event.conference = Some(Conference::requested());
        }
        Some(false) => event.conference = None,
        _ => {}
    }
    if let Some(attachments) = &extras.attachments {
        event.attachments = with_attachments(&event.attachments, attachments)?;
    }
    if let Some(details) = &extras.details {
        let kind = match details {
            TypeDetails::FocusTime { .. } => EventType::FocusTime,
            TypeDetails::OutOfOffice { .. } => EventType::OutOfOffice,
            TypeDetails::WorkingLocation(_) => EventType::WorkingLocation,
        };
        if is_new {
            supported(
                true,
                can.event_types,
                "focus time, out of office, or working location",
            )?;
            check_type(kind, &event.time)?;
            event.event_type = kind;
            // Google requires fixed availability/visibility for these special event types.
            let is_place = kind == EventType::WorkingLocation;
            event.availability = if is_place {
                Availability::Free
            } else {
                Availability::Busy
            };
            if is_place {
                event.visibility = Visibility::Public;
            }
        } else if event.event_type != kind {
            return Err(refused(
                DraftField::Details,
                "cannot change an existing event's type",
            ));
        }
        event.type_details = Some(details.clone());
    }
    Ok(())
}

/// Focus time and out-of-office events must be timed; working locations may be timed or a
/// single all-day span.
fn check_type(kind: EventType, time: &EventTime) -> Result<()> {
    let fits = match time {
        EventTime::Timed { .. } => true,
        EventTime::AllDay { start, end } => {
            kind == EventType::WorkingLocation && days_between(*start, *end) == 1
        }
    };
    if fits {
        return Ok(());
    }
    Err(Error::InvalidTime(
        "this event type requires start and end times, or a single day for a working location"
            .to_string(),
    ))
}

/// Replaces user-visible attachments while preserving hidden ones that
/// [`super::view::with_safe_links`] filters out.
fn with_attachments(before: &[Attachment], wanted: &[Attachment]) -> Result<Vec<Attachment>> {
    /// Google Calendar limit: at most 25 attachments per event.
    const MOST: usize = 25;
    let shown = wanted.iter().map(|one| {
        let title = one.title.as_deref().map(str::trim);
        Some(Attachment {
            url: web_url(&one.url)?.to_string(),
            title: title.filter(|title| !title.is_empty()).map(str::to_string),
            mime_type: one.mime_type.clone(),
        })
    });
    let hidden = before.iter().filter(|one| web_url(&one.url).is_none());
    let all: Option<Vec<Attachment>> = shown.chain(hidden.cloned().map(Some)).collect();
    all.filter(|all| all.len() <= MOST).ok_or_else(|| {
        refused(
            DraftField::Attachments,
            "events can have at most 25 attachments, each with an http:// or https:// URL",
        )
    })
}

/// Updates the guest list while preserving existing attendees' RSVP statuses.
fn with_guests(before: &[Attendee], guests: &[Guest]) -> Result<Vec<Attendee>> {
    let same = |one: &Attendee, email: &str| {
        let own = one.person.email.as_deref();
        own.is_some_and(|own| own.eq_ignore_ascii_case(email))
    };
    let mut list: Vec<Attendee> = before
        .iter()
        // Never remove self or the organizer through guest-list edits.
        .filter(|one| one.is_self || one.is_organizer)
        .cloned()
        .collect();
    for guest in guests {
        let email = guest.email.trim();
        let parts = email.split_once('@');
        if email.contains(|c: char| c.is_whitespace() || c.is_control())
            || !parts.is_some_and(|(name, host)| !name.is_empty() && !host.is_empty())
        {
            return Err(refused(DraftField::Guests, "invalid guest email address"));
        }
        if let Some(one) = list.iter_mut().find(|one| same(one, email)) {
            if !one.is_self {
                one.is_optional = guest.is_optional;
            }
            continue;
        }
        let known = before.iter().find(|one| same(one, email)).cloned();
        let mut one = known.unwrap_or(Attendee {
            person: Person {
                name: guest.name.clone(),
                email: Some(email.to_string()),
            },
            rsvp: RsvpStatus::NeedsAction,
            is_self: false,
            is_organizer: false,
            is_optional: false,
            is_resource: false,
            comment: None,
        });
        one.is_optional = guest.is_optional;
        list.push(one);
    }
    Ok(list)
}

fn refused(field: DraftField, why: &str) -> Error {
    Error::InvalidDraft {
        field,
        message: why.to_string(),
    }
}

fn nothing_to_keep() -> Error {
    Error::InvalidRecurrence(
        "cannot keep custom recurrence on an event with no repeat rule".to_string(),
    )
}

fn one_rule(text: String) -> Recurrence {
    Recurrence {
        rules: vec![text],
        ..Recurrence::default()
    }
}

/// Writes a rule for an event whose edited occurrence is at `anchor`, from which "the third
/// Tuesday" takes its meaning. For a series that starts earlier, `first` is the date it
/// starts: the last day may then be before the edited occurrence.
fn rule_text(
    rule: &RepeatRule,
    anchor: &EventTime,
    first: Option<Date>,
    context: &WriteContext<'_>,
) -> Result<String> {
    let write = |rule: &RepeatRule, start: &EventTime| {
        recur::repeat_rule_to_rrule(rule, start, context.device_zone)
    };
    let (RepeatEnd::Until(_), Some(first)) = (rule.end, first) else {
        return write(rule, anchor);
    };
    let endless = RepeatRule {
        end: RepeatEnd::Never,
        ..rule.clone()
    };
    let days = days_between(start_date(anchor), first);
    let from_start = shifted(anchor, days * MINUTES_PER_DAY, days * MINUTES_PER_DAY)?;
    let ending = write(rule, &from_start)?;
    let until = ending
        .split(';')
        .find(|part| part.starts_with("UNTIL="))
        .unwrap_or_default();
    Ok(format!("{};{until}", write(&endless, anchor)?))
}

fn start_date(time: &EventTime) -> Date {
    match time {
        EventTime::AllDay { start, .. } => *start,
        EventTime::Timed { start, .. } => start.date(),
    }
}

fn days_between(from: Date, to: Date) -> i64 {
    from.duration_until(to).as_hours() / 24
}

/// Shifts start and end times by wall-clock minutes.
fn shifted(time: &EventTime, start_minutes: i64, end_minutes: i64) -> Result<EventTime> {
    let out_of_range = || Error::InvalidTime("event date is out of supported range".to_string());
    // `from_mins` panics on overflow; clamp absurdly large deltas before calling it.
    const MOST: i64 = 9_999 * 366 * MINUTES_PER_DAY;
    if start_minutes.unsigned_abs() > MOST as u64 || end_minutes.unsigned_abs() > MOST as u64 {
        return Err(out_of_range());
    }
    match time {
        EventTime::AllDay { start, end } => {
            if start_minutes % MINUTES_PER_DAY != 0 || end_minutes % MINUTES_PER_DAY != 0 {
                return Err(Error::InvalidTime(
                    "all-day events can only be shifted by whole days".to_string(),
                ));
            }
            let add = |date: &Date, minutes: i64| {
                date.checked_add(SignedDuration::from_mins(minutes))
                    .map_err(|_| out_of_range())
            };
            Ok(EventTime::AllDay {
                start: add(start, start_minutes)?,
                end: add(end, end_minutes)?,
            })
        }
        EventTime::Timed {
            start,
            start_zone,
            end,
            end_zone,
        } => {
            let add = |civil: &DateTime, minutes: i64| {
                civil
                    .checked_add(SignedDuration::from_mins(minutes))
                    .map_err(|_| out_of_range())
            };
            Ok(EventTime::Timed {
                start: add(start, start_minutes)?,
                start_zone: start_zone.clone(),
                end: add(end, end_minutes)?,
                end_zone: end_zone.clone(),
            })
        }
    }
}

fn to_the_minute(civil: DateTime) -> DateTime {
    civil.date().at(civil.hour(), civil.minute(), 0, 0)
}

/// The draft's time, with the seconds of `stored` put back on an end the user didn't touch.
/// Editors work in minutes, and a feed's event can start at 09:00:30.
fn keep_seconds(draft: &EventTime, stored: &EventTime) -> EventTime {
    let (
        EventTime::Timed {
            start,
            start_zone,
            end,
            end_zone,
        },
        EventTime::Timed {
            start: old_start,
            start_zone: old_start_zone,
            end: old_end,
            end_zone: old_end_zone,
        },
    ) = (draft, stored)
    else {
        return draft.clone();
    };
    let keep = |new: &DateTime, zone: &Zone, old: &DateTime, old_zone: &Zone| {
        if zone == old_zone && *new == to_the_minute(*old) {
            *old
        } else {
            *new
        }
    };
    EventTime::Timed {
        start: keep(start, start_zone, old_start, old_start_zone),
        start_zone: start_zone.clone(),
        end: keep(end, end_zone, old_end, old_end_zone),
        end_zone: end_zone.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::to_instant;
    use jiff::civil::date;
    use jiff::tz::TimeZone;

    fn timed(start: DateTime, end: DateTime) -> EventTime {
        EventTime::Timed {
            start,
            start_zone: Zone::Floating,
            end,
            end_zone: Zone::Floating,
        }
    }

    #[test]
    fn an_end_the_user_left_alone_keeps_its_seconds() {
        let day = date(2027, 1, 4);
        let stored = timed(day.at(9, 0, 30, 0), day.at(9, 30, 45, 0));
        let same = timed(day.at(9, 0, 0, 0), day.at(9, 30, 0, 0));
        assert_eq!(keep_seconds(&same, &stored), stored);
        let longer = timed(day.at(9, 0, 0, 0), day.at(10, 0, 0, 0));
        assert_eq!(
            keep_seconds(&longer, &stored),
            timed(day.at(9, 0, 30, 0), day.at(10, 0, 0, 0))
        );
    }

    #[test]
    fn a_time_in_a_spring_forward_gap_keeps_its_length() {
        let zone = TimeZone::get("America/New_York").unwrap();
        let context = WriteContext {
            device_zone: &zone,
            now: Timestamp::UNIX_EPOCH,
            notify_guests: true,
        };
        let night = date(2027, 3, 14);
        let time = timed(night.at(2, 30, 0, 0), night.at(3, 0, 0, 0));
        let checked = check_time(&time, &context).unwrap();
        assert_eq!(checked, timed(night.at(3, 30, 0, 0), night.at(4, 0, 0, 0)));
        assert_eq!(
            checked.start_instant(&zone).unwrap(),
            to_instant(night.at(2, 30, 0, 0), &zone).unwrap()
        );
    }
}
