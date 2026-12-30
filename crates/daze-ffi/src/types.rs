//! The view-ready shapes that cross into Swift.
//!
//! Conventions:
//! - An instant is `i64` milliseconds since the Unix epoch, in a field ending in `_ms`.
//! - A calendar date is a [`LocalDate`] and a wall-clock time is a [`LocalDateTime`].
//! - IDs are opaque strings. An occurrence is named by its event ID plus its `key`.
//! - Colors are `#RRGGBB`.
//!
//! Nothing here is a database row or provider JSON.

use crate::sync::SyncServerConfig;

/// A calendar date with no time or zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct LocalDate {
    pub year: i32,
    /// 1 to 12.
    pub month: i32,
    /// 1 to 31.
    pub day: i32,
}

/// A wall-clock time to the minute, with no zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    /// 0 to 23.
    pub hour: i32,
    /// 0 to 59.
    pub minute: i32,
}

// ----- Calendars ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarSource {
    Local,
    Link,
    Google,
    ICloud,
}

/// What a calendar supports. The UI hides anything a calendar can't do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CalendarCapabilities {
    pub edit_events: bool,
    pub edit_calendar: bool,
    pub delete_calendar: bool,
    pub guests: bool,
    pub conference: bool,
    pub attachments: bool,
    pub visibility: bool,
    pub availability: bool,
    pub event_types: bool,
    pub event_colors: bool,
    pub sharing: bool,
}

/// How a link calendar's last refresh went.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinkStatus {
    /// The feed's scheme and host only. The full address can carry a private token, so it
    /// is kept in the Keychain and never shown.
    pub display_url: String,
    pub last_fetched_ms: Option<i64>,
    /// Why the last refresh failed, `None` when it succeeded. It is one of a fixed set of
    /// sentences to show as they are, such as "The calendar's server couldn't be reached."
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarView {
    pub id: String,
    pub source: CalendarSource,
    pub name: String,
    pub color: String,
    pub visible: bool,
    /// The account this calendar belongs to, for grouping in the sidebar (a Google address,
    /// for example). `None` for local and link calendars.
    pub account_name: Option<String>,
    pub capabilities: CalendarCapabilities,
    /// This calendar's own default alerts. `None` means it uses the app default.
    pub default_alerts: Option<AlertDefaultsView>,
    /// Set for link calendars.
    pub link: Option<LinkStatus>,
}

/// The changes a person can make to a calendar. `None` leaves a field as it is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarPatch {
    pub name: Option<String>,
    pub color: Option<String>,
    pub visible: Option<bool>,
}

// ----- Occurrences -------------------------------------------------------------------------

/// The dates an all-day occurrence covers. `end` is exclusive, the day after the last day: a
/// one-day event on the 5th ends on the 6th, and a three-day one on the 8th.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct AllDayDates {
    pub start: LocalDate,
    pub end: LocalDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EventStatusView {
    Confirmed,
    Tentative,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RsvpView {
    NeedsAction,
    Accepted,
    Tentative,
    Declined,
}

/// One block on the calendar: everything the month, week and day views draw.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OccurrenceView {
    /// Unique among occurrences; stable across reloads.
    pub id: String,
    pub event_id: String,
    /// The series this belongs to, when it repeats.
    pub series_id: Option<String>,
    /// Names this occurrence within its series. Pass it back with `event_id`.
    pub key: String,
    pub calendar_id: String,
    pub title: String,
    pub location: Option<String>,
    /// The event's own color when it has one, otherwise its calendar's.
    pub color: String,
    pub start_ms: i64,
    /// Exclusive.
    pub end_ms: i64,
    /// Set for all-day occurrences. `start_ms` and `end_ms` are then local midnights.
    pub all_day: Option<AllDayDates>,
    pub is_recurring: bool,
    /// This occurrence was changed on its own, apart from its series.
    pub is_override: bool,
    pub status: EventStatusView,
    /// Marked "free": it doesn't block time.
    pub is_free: bool,
    /// The user's own reply, when they are a guest.
    pub rsvp: Option<RsvpView>,
    pub has_guests: bool,
    pub has_conference: bool,
    pub has_notes: bool,
    pub can_edit: bool,
}

// ----- Event detail and editing ------------------------------------------------------------

/// When an event happens, as the editor shows it: wall-clock time in the event's own zone.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EventTimeView {
    /// The dates themselves, in no zone. `end` is exclusive, the day after the last day: a
    /// one-day event on the 5th ends on the 6th, and a three-day one on the 8th.
    AllDay { start: LocalDate, end: LocalDate },
    /// A zone of `None` is a floating time: the same wall-clock time wherever the device is.
    Timed {
        start: LocalDateTime,
        start_zone: Option<String>,
        end: LocalDateTime,
        end_zone: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FrequencyView {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WeekdayView {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MonthlyModeView {
    /// The same date each month.
    DayOfMonth,
    /// The same weekday position each month (the third Tuesday, the last Friday), taken
    /// from the start date.
    WeekdayOfMonth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RepeatEndView {
    Never,
    Count {
        occurrences: u32,
    },
    /// The last day an occurrence may start on.
    Until {
        date: LocalDate,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RepeatRuleView {
    pub frequency: FrequencyView,
    /// Every `interval` days, weeks, months or years. At least 1.
    pub interval: u32,
    /// For weekly rules. Empty means the start's own weekday.
    pub weekdays: Vec<WeekdayView>,
    /// For monthly rules.
    pub monthly: MonthlyModeView,
    pub end: RepeatEndView,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RepeatView {
    None,
    Rule {
        rule: RepeatRuleView,
    },
    /// A rule the editor can't represent. Saving a draft that still holds `Custom` keeps
    /// the existing rule untouched. `rule_text` is the raw rule, and `summary` says it in
    /// words without a period: "Every 2 weeks on Monday and Thursday, 10 times". It is
    /// "Custom" for the rare rule that can't be worded, and saving ignores it.
    Custom {
        rule_text: String,
        summary: String,
    },
}

/// When a series begins, on the clock and in its own zone. A zone of `None` means the event
/// floats: it is at this time wherever the user is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SeriesStartView {
    AllDay {
        date: LocalDate,
    },
    Timed {
        start: LocalDateTime,
        zone: Option<String>,
    },
}

/// When one alert fires, relative to its event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AlertSpecView {
    /// Minutes before the start; 0 is at the start.
    Before { minutes: u32 },
    /// At a time of day (minutes after midnight) some days before the start date; 0 days
    /// is the day itself.
    OnDay {
        days_before: u32,
        minute_of_day: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AlertDefaultsView {
    pub timed: Vec<AlertSpecView>,
    pub all_day: Vec<AlertSpecView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AvailabilityView {
    Busy,
    Free,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VisibilityView {
    Default,
    Public,
    Private,
    Confidential,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EventTypeView {
    Default,
    FocusTime,
    OutOfOffice,
    WorkingLocation,
    Birthday,
    FromGmail,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttendeeView {
    pub name: Option<String>,
    pub email: Option<String>,
    pub rsvp: RsvpView,
    pub is_self: bool,
    pub is_organizer: bool,
    pub is_optional: bool,
    pub is_resource: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConferenceView {
    pub url: String,
    /// The service's name, such as "Google Meet", when known.
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentView {
    pub url: String,
    pub title: Option<String>,
}

/// Everything about one occurrence, for the detail popover.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventDetail {
    pub event_id: String,
    pub series_id: Option<String>,
    pub key: String,
    pub calendar_id: String,
    pub title: String,
    pub notes: Option<String>,
    pub location: Option<String>,
    pub url: Option<String>,
    /// This occurrence's time, in the event's own zone.
    pub time: EventTimeView,
    pub start_ms: i64,
    pub end_ms: i64,
    pub repeat: RepeatView,
    /// The alerts set on the event itself. `None` means it follows the rules and defaults.
    pub custom_alerts: Option<Vec<AlertSpecView>>,
    /// The alerts this occurrence actually gets, after rules and defaults.
    pub effective_alerts: Vec<AlertSpecView>,
    pub status: EventStatusView,
    pub availability: AvailabilityView,
    pub visibility: VisibilityView,
    pub event_type: EventTypeView,
    /// The event's own color. `None` means it uses the calendar's.
    pub color: Option<String>,
    pub organizer: Option<AttendeeView>,
    pub attendees: Vec<AttendeeView>,
    pub conference: Option<ConferenceView>,
    pub attachments: Vec<AttachmentView>,
    pub is_recurring: bool,
    pub is_override: bool,
    pub can_edit: bool,
    /// When the series begins, whichever occurrence this is. `None` for an event that
    /// doesn't repeat.
    #[uniffi(default = None)]
    pub series_start: Option<SeriesStartView>,
}

/// What the event editor edits and saves.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventDraft {
    /// `None` for a new event.
    pub event_id: Option<String>,
    /// The occurrence being edited, when the event repeats.
    pub key: Option<String>,
    pub calendar_id: String,
    pub title: String,
    pub notes: Option<String>,
    pub location: Option<String>,
    pub url: Option<String>,
    pub time: EventTimeView,
    pub repeat: RepeatView,
    /// `None` follows the rules and defaults. An empty list means no alerts.
    pub alerts: Option<Vec<AlertSpecView>>,
    pub availability: AvailabilityView,
    pub color: Option<String>,
    /// `None` leaves it as it is, or as the calendar's default for a new event. Only where
    /// the calendar's capabilities have `visibility`.
    #[uniffi(default = None)]
    pub visibility: Option<VisibilityView>,
    /// When the series begins, whichever occurrence is edited. `None` for an event that
    /// doesn't repeat. Saving ignores it.
    #[uniffi(default = None)]
    pub series_start: Option<SeriesStartView>,
}

/// Which occurrences of a repeating event a change applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EditScope {
    ThisEvent,
    ThisAndFollowing,
    AllEvents,
}

// ----- Alert rules -------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RuleActionView {
    /// Use this rule's alerts instead of the calendar default.
    Replace,
    /// Add this rule's alerts to the default.
    Add,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ComparisonView {
    AtLeast,
    AtMost,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ConditionView {
    AllDay {
        value: bool,
    },
    HasGuests {
        value: bool,
    },
    HasLocation {
        value: bool,
    },
    HasVideoLink {
        value: bool,
    },
    /// The user's own reply is one of these.
    Rsvp {
        statuses: Vec<RsvpView>,
    },
    EventType {
        types: Vec<EventTypeView>,
    },
    /// The title contains this text, ignoring case.
    TitleContains {
        text: String,
    },
    Duration {
        comparison: ComparisonView,
        minutes: u32,
    },
    /// The event starts within this span of the day, in minutes after midnight. `from`
    /// greater than `to` wraps past midnight.
    TimeOfDay {
        from_minute: u32,
        to_minute: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AlertRuleView {
    /// Empty for a rule that hasn't been saved yet.
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// The calendars this rule covers. `None` is every calendar.
    pub calendar_ids: Option<Vec<String>>,
    /// All of these must hold.
    pub conditions: Vec<ConditionView>,
    pub action: RuleActionView,
    pub alerts: Vec<AlertSpecView>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AlertSettings {
    pub app_defaults: AlertDefaultsView,
    /// Highest priority first. The order is the priority.
    pub rules: Vec<AlertRuleView>,
}

// ----- Alerts to deliver -------------------------------------------------------------------

/// One alert the app should show at `fire_at_ms`. The app writes the wording.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AlertView {
    /// Stable for this alert on every device. Use it as the notification's identifier.
    pub id: String,
    pub fire_at_ms: i64,
    pub event_id: String,
    pub key: String,
    pub calendar_id: String,
    pub calendar_name: String,
    pub calendar_color: String,
    pub title: String,
    pub location: Option<String>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub all_day: Option<AllDayDates>,
    pub conference_url: Option<String>,
    /// This alert exists because the user snoozed an earlier one.
    pub is_snooze: bool,
}

// ----- Engine ------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineConfig {
    /// Where the SQLite file lives. Its folder must already exist.
    pub database_path: String,
    /// The device's current zone as an IANA name, such as `America/New_York`.
    pub device_zone: String,
    /// The alert server, which keeps the user's devices in step and sends alerts to the iPhone.
    /// Without one nothing is synced.
    #[uniffi(default = None)]
    pub sync_server: Option<SyncServerConfig>,
}

/// What changed, so the app reloads only what it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ChangeSet {
    /// The list of calendars, or a calendar's name, color, visibility or status.
    pub calendars: bool,
    /// Events: reload visible occurrences.
    pub events: bool,
    /// Anything that affects which alerts are pending: events, rules, defaults, snoozes
    /// and dismissals. Reschedule notifications.
    pub alerts: bool,
    /// What `app_settings` returns: the default calendar or the default event length. The
    /// default calendar also changes when the calendar that was the default is deleted.
    pub settings: bool,
}

/// Preferences the engine needs to know about. Presentation choices (which view opens,
/// the first day of the week) stay in the app.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppSettings {
    /// Where new events go. `None` until there is a calendar that accepts events and is one of
    /// Daze's own or an account's main one at Google, or the user has chosen another. Ask them to:
    /// an iCloud calendar may be someone else's, and the system doesn't say.
    pub default_calendar_id: Option<String>,
    /// Whether the user chose that calendar with `set_default_calendar`. Otherwise it is the
    /// first of those that are surely theirs, also when the one they chose can't be used at the moment.
    pub default_calendar_is_chosen: bool,
    /// The length of a new timed event, in minutes.
    pub default_event_minutes: u32,
}
