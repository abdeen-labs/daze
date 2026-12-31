//! Moving an event to a calendar that its own can't hand it to: one of another source, or of
//! another account.
//!
//! No service can move an event out to another one, so it is created again there, and the
//! original is deleted once the new event is safe. This module turns the original into what the
//! other calendar can hold, and says what is lost on the way. [`crate::engine`] carries it out.
//!
//! What another calendar can't hold is kept as text where that makes sense: a meeting link goes
//! in the URL field or the notes, and so do links to attachments.
//!
//! # Guests
//!
//! A service only lets the organizer invite people. Guests of an event the user organizes are
//! invited again when the other calendar supports guests. An event that someone else organizes
//! becomes the user's own private copy, without guests: inviting other people's guests to it
//! would be wrong, and deleting the original declines the invitation.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::calls::detect_conference;
use crate::engine::web_url;
use crate::error::Result;
use crate::google::event::portable;
use crate::mirroring::copies::{anchor, anchor_key};
use crate::model::{
    Calendar, Conference, Event, EventId, EventType, OverrideOf, RsvpStatus, SourceKind,
    Visibility, Zone,
};
use crate::store::{Departure, WholeEvent};

/// Something that changes when an event is created again in another calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MoveEffect {
    /// Guests are invited to the new event, and told that the old one is canceled.
    InvitesAgain,
    /// The new event has no guests. They are told that the event is canceled.
    CancelsForGuests,
    /// Someone else organizes the event. They see that the user declined, and the user keeps a
    /// copy that no longer follows theirs.
    LeavesInvitation,
    /// Focus time, out of office and the like become ordinary events.
    BecomesOrdinary,
    LosesColor,
    LosesVisibility,
    /// Links to the attachments go in the notes.
    AttachmentsInNotes,
}

/// Who an event is between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Company {
    Nobody,
    /// The user's own guests.
    Guests,
    /// The user is a guest of someone else.
    Organizer,
}

/// An event made ready for another calendar.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrival {
    pub whole: WholeEvent,
    /// What it replaces.
    pub from: Departure,
    /// Rows of the original and those that replace them, so snoozed alerts can follow.
    pub renamed: Vec<(EventId, EventId)>,
}

/// Whether moving between these calendars means creating the event again.
pub fn is_recreated(from: &Calendar, to: &Calendar) -> bool {
    from.source != to.source || from.account_id != to.account_id
}

impl WholeEvent {
    fn rows(&self) -> impl Iterator<Item = &Event> {
        let kept = self.overrides.iter().filter(|row| !row.is_cancelled());
        std::iter::once(&self.event).chain(kept)
    }

    pub(crate) fn company(&self) -> Company {
        self.rows().map(company).max().unwrap_or(Company::Nobody)
    }
}

fn company(event: &Event) -> Company {
    let raw = event.raw.as_deref();
    let raw = raw.and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
    let is_own = event.organizer.is_none()
        || raw.is_some_and(|raw| raw["organizer"]["self"] == true)
        || (event.attendees.iter()).any(|one| one.is_self && one.is_organizer);
    match (is_own, event.has_guests()) {
        (false, _) => Company::Organizer,
        (true, true) => Company::Guests,
        (true, false) => Company::Nobody,
    }
}

/// What moving changes besides the calendar, in a fixed order.
pub(crate) fn effects(whole: &WholeEvent, from: &Calendar, to: &Calendar) -> Vec<MoveEffect> {
    if !is_recreated(from, to) {
        return Vec::new();
    }
    let can = to.capabilities;
    let any = |test: fn(&Event) -> bool| whole.rows().any(test);
    let company = whole.company();
    let keeps_guests = company == Company::Guests && can.guests;
    let effects = [
        (keeps_guests, MoveEffect::InvitesAgain),
        (
            company == Company::Guests && !keeps_guests,
            MoveEffect::CancelsForGuests,
        ),
        (company == Company::Organizer, MoveEffect::LeavesInvitation),
        (
            whole.rows().any(|row| !keeps_type(row, to)),
            MoveEffect::BecomesOrdinary,
        ),
        (
            !can.event_colors && any(|row| row.color.is_some()),
            MoveEffect::LosesColor,
        ),
        (
            !can.visibility && any(|row| row.visibility != Visibility::Default),
            MoveEffect::LosesVisibility,
        ),
        (
            !can.attachments && any(|row| !row.attachments.is_empty()),
            MoveEffect::AttachmentsInNotes,
        ),
    ];
    let applies = effects.into_iter().filter(|(applies, _)| *applies);
    applies.map(|(_, effect)| effect).collect()
}

fn keeps_type(event: &Event, to: &Calendar) -> bool {
    match event.event_type {
        EventType::Default => true,
        // Google makes these itself, and an event from Gmail is an ordinary one to its reader.
        EventType::FromGmail => true,
        EventType::Birthday => false,
        _ => to.capabilities.event_types,
    }
}

/// Makes the event ready for `to`. `zone` is the device's, for calendars in which every event
/// needs one.
pub(crate) fn prepare(
    whole: &WholeEvent,
    from: Departure,
    to: &Calendar,
    zone: &str,
    now: Timestamp,
) -> Result<Arrival> {
    let company = whole.company();
    let needs_zone = to.source == SourceKind::Google;
    let keeps_guests = company != Company::Organizer && to.capabilities.guests;
    let fit = |row: &Event| fitted(row, to, keeps_guests, now);

    let mut event = fit(&whole.event);
    event.id = EventId::generate();
    event.uid = event.id.0.clone();
    if event.override_of.take().is_some() {
        // Its series is somewhere Daze can't see, and a stray rule on it means nothing.
        event.recurrence = None;
    }
    // An occurrence deleted at Google is a row, which other calendars have no use for.
    let (deleted, changed): (Vec<_>, Vec<_>) =
        whole.overrides.iter().partition(|row| row.is_cancelled());
    if let Some(recurrence) = &mut event.recurrence {
        for of in deleted.iter().filter_map(|row| row.override_of.as_ref()) {
            if !recurrence.excluded_dates.contains(&of.key) {
                recurrence.excluded_dates.push(of.key.clone());
            }
        }
    }
    let before = event.time.clone();
    if needs_zone {
        anchor(&mut event, zone)?;
    }
    let mut renamed = vec![(whole.event.id.clone(), event.id.clone())];
    let mut overrides = Vec::new();
    for row in changed {
        let Some(of) = row.override_of.as_ref().filter(|_| event.is_series()) else {
            continue;
        };
        let mut own = fit(row);
        own.id = EventId::generate();
        own.uid = event.uid.clone();
        own.recurrence = None;
        let mut key = of.key.clone();
        if needs_zone {
            anchor(&mut own, zone)?;
            if *before.start_zone() == Zone::Floating && !before.is_all_day() {
                key = anchor_key(&key, &event.time)?;
            }
        }
        own.override_of = Some(OverrideOf {
            series_id: event.id.clone(),
            key,
        });
        renamed.push((row.id.clone(), own.id.clone()));
        overrides.push(own);
    }
    Ok(Arrival {
        whole: WholeEvent { event, overrides },
        from,
        renamed,
    })
}

/// The row without what `to` can't hold, or what belongs to the original alone.
fn fitted(row: &Event, to: &Calendar, keeps_guests: bool, now: Timestamp) -> Event {
    let can = to.capabilities;
    let mut row = row.clone();
    row.calendar_id = to.id.clone();
    row.remote_id = None;
    row.etag = None;
    row.sequence = 0;
    row.mirror = None;
    row.organizer = None;
    row.updated_at = Some(now);
    row.created_at.get_or_insert(now);

    let has_meeting = has_own_meeting(&row);
    let keeps_type = keeps_type(&row, to);
    let raw = row.raw.take().filter(|_| keeps_type);
    // Only a Google event has one. In another calendar it would be of no use.
    row.raw = raw
        .filter(|_| to.source == SourceKind::Google)
        .and_then(|raw| portable(&raw, can.conference));
    if !keeps_type || row.event_type == EventType::FromGmail {
        row.event_type = EventType::Default;
        row.type_details = None;
    }

    row.attendees
        .retain(|one| keeps_guests && !one.is_self && !one.is_organizer);
    for guest in &mut row.attendees {
        guest.rsvp = RsvpStatus::NeedsAction;
        guest.comment = None;
    }
    if !can.event_colors {
        row.color = None;
    }
    if !can.visibility {
        row.visibility = Visibility::Default;
    }
    if !can.attachments {
        let links = std::mem::take(&mut row.attachments);
        for file in links.iter().filter(|file| web_url(&file.url).is_some()) {
            let line = match &file.title {
                Some(title) => format!("{title}: {}", file.url),
                None => file.url.clone(),
            };
            add_note(&mut row, &line);
        }
    }
    if !can.conference || row.raw.is_none() {
        if has_meeting {
            keep_meeting_link(&mut row);
        }
        row.conference = conference_in_text(&row);
    }
    row
}

/// Makes sure the text of an event has the link to its meeting, because that is all there is of
/// a meeting where calendars don't have them.
fn keep_meeting_link(row: &mut Event) {
    let link = row.conference.take().filter(|one| !one.is_requested());
    let link = link.and_then(|one| web_url(&one.url).map(str::to_string));
    if let Some(link) = link
        && conference_in_text(row).is_none_or(|found| found.url != link)
    {
        if row.url.is_none() {
            row.url = Some(link);
        } else {
            add_note(row, &link);
        }
    }
}

fn conference_in_text(row: &Event) -> Option<Conference> {
    detect_conference(
        row.location.as_deref(),
        row.notes.as_deref(),
        row.url.as_deref(),
    )
}

/// Whether the event has a meeting besides links in its text.
pub(crate) fn has_own_meeting(event: &Event) -> bool {
    let raw = event.raw.as_deref();
    let raw = raw.and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
    raw.is_some_and(|raw| !raw["conferenceData"].is_null() || !raw["hangoutLink"].is_null())
}

fn add_note(row: &mut Event, line: &str) {
    let notes = row.notes.get_or_insert_default();
    if !notes.is_empty() {
        notes.push('\n');
    }
    notes.push_str(line);
}

/// The whole event after an edit of it, reduced to the part that has the saved content.
pub(crate) fn edited(
    whole: &WholeEvent,
    plan: crate::provider::stored::SavePlan,
) -> Result<WholeEvent> {
    let mut rows: Vec<Event> = plan.changes.upsert;
    let before = std::iter::once(&whole.event).chain(&whole.overrides);
    for row in before {
        let is_gone = plan.changes.delete.contains(&row.id);
        if !is_gone && !rows.iter().any(|one| one.id == row.id) {
            rows.push(row.clone());
        }
    }
    let at = rows.iter().position(|row| row.id == plan.saved);
    let at = at.ok_or_else(|| crate::Error::Other("an edit changed nothing".to_string()))?;
    let event = rows.swap_remove(at);
    let is_its = |row: &Event| {
        let of = row.override_of.as_ref();
        of.is_some_and(|of| of.series_id == event.id)
    };
    rows.retain(is_its);
    rows.sort_by_key(|row| row.override_of.as_ref().map(|of| of.key.clone()));
    Ok(WholeEvent {
        event,
        overrides: rows,
    })
}

/// The zone's name, for calendars in which every event needs one.
pub(crate) fn zone_name(zone: &TimeZone) -> &str {
    zone.iana_name().unwrap_or("UTC")
}
