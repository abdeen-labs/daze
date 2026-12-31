//! Engine view and input types, mapped to Swift by `daze-ffi`.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};

use crate::model::{
    AlertDefaults, AlertRule, AlertSpec, AllDaySpan, Attachment, Availability, CalendarId, Event,
    EventId, EventStatus, EventTime, OccurrenceKey, RepeatRule, RsvpStatus, TypeDetails,
    Visibility, Zone,
};

/// What changed, so the app reloads only what it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChangeSet {
    /// The list of calendars, or a calendar's name, color, visibility or status.
    pub calendars: bool,
    pub events: bool,
    /// Anything that affects which alerts are pending or what they say.
    pub alerts: bool,
    /// What [`AppSettings`] holds, also when it follows from something else: without the
    /// calendar that was the default, another one is.
    pub settings: bool,
    /// Reminders, reminder lists, or reminder settings.
    pub reminders: bool,
}

impl ChangeSet {
    pub const CALENDARS: Self = Self {
        calendars: true,
        events: false,
        alerts: false,
        settings: false,
        reminders: false,
    };
    pub const ALERTS: Self = Self {
        calendars: false,
        events: false,
        alerts: true,
        settings: false,
        reminders: false,
    };
    /// Events, and with them the alerts they have.
    pub const EVENTS: Self = Self {
        calendars: false,
        events: true,
        alerts: true,
        settings: false,
        reminders: false,
    };
    pub const REMINDERS: Self = Self {
        calendars: false,
        events: false,
        alerts: false,
        settings: false,
        reminders: true,
    };
    /// Everything about calendars and events, for when one comes or goes.
    pub const ALL: Self = Self {
        calendars: true,
        events: true,
        alerts: true,
        settings: false,
        reminders: false,
    };

    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

impl std::ops::BitOr for ChangeSet {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self {
            calendars: self.calendars | other.calendars,
            events: self.events | other.events,
            alerts: self.alerts | other.alerts,
            settings: self.settings | other.settings,
            reminders: self.reminders | other.reminders,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettings {
    /// Target calendar for new events, or `None` when no writable personal calendar is available
    /// and none was explicitly selected.
    pub default_calendar: Option<CalendarId>,
    /// True if `default_calendar` was explicitly chosen by the user; false if inferred.
    pub default_calendar_is_chosen: bool,
    /// Default duration for new timed events, in minutes.
    pub default_event_minutes: u32,
}

/// `None` leaves a field as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalendarPatch {
    pub name: Option<String>,
    pub color: Option<String>,
    pub visible: Option<bool>,
    pub muted: Option<bool>,
}

/// One block on the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OccurrenceItem {
    /// Unique among occurrences. It stays the same when the occurrence is moved or edited.
    pub id: String,
    pub event_id: EventId,
    pub series_id: Option<EventId>,
    pub key: OccurrenceKey,
    pub calendar_id: CalendarId,
    pub title: String,
    pub location: Option<String>,
    /// The event's own color, otherwise its calendar's.
    pub color: String,
    pub start: Timestamp,
    /// Exclusive.
    pub end: Timestamp,
    pub all_day: Option<AllDaySpan>,
    pub is_override: bool,
    pub status: EventStatus,
    pub is_free: bool,
    pub rsvp: Option<RsvpStatus>,
    pub has_guests: bool,
    pub has_conference: bool,
    pub has_notes: bool,
    /// Someone's birthday, from Contacts or Google. False for the anniversaries and other
    /// dates that Google gives the same type.
    pub is_birthday: bool,
    pub can_edit: bool,
}

/// How an event repeats, as the editor shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repeat {
    None,
    Rule(RepeatRule),
    /// A rule the editor can't show. In a draft it means "leave the rule as it is".
    Custom {
        rule_text: String,
        /// The rule in words, as [`describe_recurrence`](crate::recur::describe_recurrence)
        /// puts it. Ignored in a draft.
        summary: String,
    },
}

impl Repeat {
    /// Whether both stand for the same rule.
    pub(crate) fn is_same(&self, other: &Repeat) -> bool {
        match (self, other) {
            (Repeat::Custom { rule_text: a, .. }, Repeat::Custom { rule_text: b, .. }) => a == b,
            _ => self == other,
        }
    }
}

/// When a series begins, on the clock and in its own zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeriesStart {
    AllDay(Date),
    /// To the minute, as in a draft.
    Timed(DateTime, Zone),
}

/// Everything about one occurrence.
#[derive(Debug, Clone, PartialEq)]
pub struct EventDetail {
    /// The event whose content the occurrence shows. Its links are safe to open: any that
    /// weren't web links are gone.
    pub event: Event,
    pub series_id: Option<EventId>,
    pub key: OccurrenceKey,
    /// This occurrence's time, in the event's own zone.
    pub time: EventTime,
    pub start: Timestamp,
    pub end: Timestamp,
    pub repeat: Repeat,
    /// When the series begins, whichever occurrence this is. `None` for an event that
    /// doesn't repeat.
    pub series_start: Option<SeriesStart>,
    /// The alerts set on the event itself. `None` means it follows the rules and defaults.
    pub custom_alerts: Option<Vec<AlertSpec>>,
    /// The alerts it actually gets.
    pub effective_alerts: Vec<AlertSpec>,
    pub is_override: bool,
    pub can_edit: bool,
    /// Source calendar name if this event is a recognized mirrored copy.
    pub mirrored_from: Option<String>,
}

/// What the event editor edits and saves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventDraft {
    /// `None` for a new event.
    pub event_id: Option<EventId>,
    /// The occurrence being edited, when the event repeats.
    pub key: Option<OccurrenceKey>,
    pub calendar_id: CalendarId,
    pub title: String,
    pub notes: Option<String>,
    pub location: Option<String>,
    pub url: Option<String>,
    /// To the minute. An unchanged start or end keeps the stored event's seconds.
    pub time: EventTime,
    pub repeat: Repeat,
    /// When the series begins, whichever occurrence is edited. `None` for an event that
    /// doesn't repeat. For the editor to read: saving ignores it.
    pub series_start: Option<SeriesStart>,
    /// `None` follows the rules and defaults. An empty list means no alerts.
    pub alerts: Option<Vec<AlertSpec>>,
    pub availability: Availability,
    /// `None` leaves it as it is.
    pub visibility: Option<Visibility>,
    pub color: Option<String>,
}

/// Additional event fields beyond [`EventDraft`] for calendars that support them. `None`
/// leaves a field unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventExtras {
    /// Guests excluding the signed-in user. Omitted guests are removed.
    pub guests: Option<Vec<Guest>>,
    /// `true` requests a new conference link if none exists; `false` removes it.
    pub meeting: Option<bool>,
    pub attachments: Option<Vec<Attachment>>,
    /// Configures focus time, out of office, or working location details.
    pub details: Option<TypeDetails>,
    /// Whether to send invitation/update emails to guests.
    pub notify_guests: bool,
}

impl Default for EventExtras {
    fn default() -> Self {
        Self {
            guests: None,
            meeting: None,
            attachments: None,
            details: None,
            notify_guests: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    pub email: String,
    pub name: Option<String>,
    pub is_optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertSettings {
    pub app_defaults: AlertDefaults,
    /// Highest priority first.
    pub rules: Vec<AlertRule>,
}

/// One alert to show at `fire_at`, or now if that has passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertItem {
    pub id: String,
    pub fire_at: Timestamp,
    pub event_id: EventId,
    pub key: OccurrenceKey,
    pub calendar_id: CalendarId,
    pub calendar_name: String,
    pub calendar_color: String,
    pub title: String,
    pub location: Option<String>,
    pub start: Timestamp,
    pub end: Timestamp,
    pub all_day: Option<AllDaySpan>,
    pub conference_url: Option<String>,
    pub is_snooze: bool,
}

/// The address, if it is one the app can safely open: `http` or `https`, with a host.
/// Everything a provider sends is untrusted, and a click on a `file:` or `javascript:` link,
/// or one that starts another app, must not get through whichever provider it came from.
pub(crate) fn web_url(address: &str) -> Option<&str> {
    let address = address.trim();
    // The parser drops line breaks and tabs, so without this check it could approve
    // something other than the text that is passed on.
    if address.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let url = url::Url::parse(address).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then_some(address)
}

pub(super) fn conference_url(event: &Event) -> Option<&str> {
    event
        .conference
        .as_ref()
        .and_then(|conference| web_url(&conference.url))
}

/// The event with only links that [`web_url`] accepts.
pub(super) fn with_safe_links(mut event: Event) -> Event {
    let safe = |address: String| web_url(&address).map(str::to_string);
    event.url = event.url.and_then(safe);
    event.conference = event.conference.and_then(|conference| {
        Some(crate::model::Conference {
            url: safe(conference.url)?,
            label: conference.label,
        })
    });
    event.attachments = event
        .attachments
        .into_iter()
        .filter_map(|attachment| {
            Some(Attachment {
                url: safe(attachment.url)?,
                ..attachment
            })
        })
        .collect();
    event
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_reach_the_app() {
        for good in ["https://example.com/a?b=c#d", "HTTP://example.com"] {
            assert_eq!(web_url(good), Some(good));
        }
        for bad in [
            "",
            "example.com",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "tel:911",
            "java\nscript:alert(1)",
            "ht\ntps://example.com",
            "https://",
        ] {
            assert_eq!(web_url(bad), None, "{bad:?}");
        }
    }
}
