//! Calendars and what each kind of source can do.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::alert::AlertDefaults;
use super::ids::{AccountId, CalendarId};

/// Where a calendar's events come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceKind {
    /// Stored only in Daze's own database.
    Local,
    /// A read-only ICS feed fetched over HTTPS.
    Link,
    Google,
    ICloud,
    /// Read-only device calendar of contacts' birthdays, read alongside iCloud calendars.
    Birthdays,
}

impl SourceKind {
    /// Returns whether events for this source are read live from the device's calendar store.
    pub fn is_live(self) -> bool {
        matches!(self, SourceKind::ICloud | SourceKind::Birthdays)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calendar {
    pub id: CalendarId,
    pub source: SourceKind,
    pub account_id: Option<AccountId>,
    /// The provider's ID for this calendar.
    pub remote_id: Option<String>,
    pub name: String,
    /// `#RRGGBB`.
    pub color: String,
    /// Whether its events are shown.
    pub visible: bool,
    /// Position in the sidebar, lowest first.
    pub sort_order: i64,
    /// This calendar's default alerts. `None` falls through to the app default.
    pub default_alerts: Option<AlertDefaults>,
    /// When true, Daze suppresses all alerts for this calendar, including calendar defaults,
    /// alert rules, and per-event custom alerts.
    #[serde(default)]
    pub muted: bool,
    /// Set for [`SourceKind::Link`] calendars.
    pub link: Option<LinkState>,
    /// Set for [`SourceKind::Google`] calendars.
    pub google: Option<GoogleState>,
    pub capabilities: Capabilities,
}

/// What the user may do with a Google calendar, least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum AccessRole {
    /// See when something is on, but not what.
    FreeBusy,
    Reader,
    /// Change events, except that private ones show only their time.
    WriterWithoutPrivate,
    Writer,
    /// Also share it.
    Owner,
}

/// What Google says about a calendar beyond its name and color, and how syncing it goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleState {
    pub role: AccessRole,
    /// The account's main calendar, which can't be deleted.
    pub primary: bool,
    /// Kept out of the calendar list on Google's site.
    pub hidden: bool,
    /// Google can add Meet links to its events.
    pub meet: bool,
    /// The name shown is the user's own for it, not the calendar's.
    pub renamed: bool,
    pub time_zone: Option<String>,
    /// Google's default reminders, as last seen, to tell when they change there.
    pub reminders: serde_json::Value,
    pub synced_at: Option<Timestamp>,
    /// Why the last sync failed, as a sentence to show. Cleared on success.
    pub last_error: Option<String>,
    /// Deleted locally and queued for deletion on Google. Hidden from the UI.
    pub removing: bool,
}

/// A signed-in account. Its name and tokens are in the platform's secret store, never here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    pub source: SourceKind,
    /// The provider no longer accepts the stored login. Everything stays as it is, unsent
    /// edits included, until the user signs in again.
    pub needs_sign_in: bool,
    /// What the user allowed, in the provider's own terms. They can allow less than was asked.
    pub granted: Vec<String>,
    /// Where the next sync of the calendar list goes on from.
    pub list_token: Option<String>,
    pub listed_at: Option<Timestamp>,
    /// The last time the whole list was read, not only what changed.
    pub listed_fully_at: Option<Timestamp>,
    /// Why the last sync of the calendar list failed, as a sentence to show.
    pub last_error: Option<String>,
}

impl Account {
    pub fn new(id: AccountId, source: SourceKind) -> Self {
        Self {
            id,
            source,
            needs_sign_in: false,
            granted: Vec::new(),
            list_token: None,
            listed_at: None,
            listed_fully_at: None,
            last_error: None,
        }
    }
}

/// A link calendar's feed and how the last fetch went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkState {
    /// Which site the feed comes from, as [`LinkState::redact`] gives it. Safe to store and
    /// show. The real URL can be a secret in itself (Google's private address holds a token),
    /// so it stays in the platform's secret store.
    pub display_url: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub last_fetched_at: Option<Timestamp>,
    /// Why the last fetch failed, if it did. Cleared on success.
    pub last_error: Option<String>,
}

impl LinkState {
    /// Shown for text that isn't a URL with a host.
    const UNKNOWN_ADDRESS: &str = "(unknown address)";

    /// Reduces a feed URL to its scheme and host, dropping everything that could hold a
    /// secret: credentials, port, path, query and fragment. Text that isn't a URL with a host
    /// becomes a fixed placeholder, so none of it gets through.
    pub fn redact(url: &str) -> String {
        match url::Url::parse(url) {
            Ok(url) => match url.host_str() {
                Some(host) if !host.is_empty() => format!("{}://{host}", url.scheme()),
                _ => Self::UNKNOWN_ADDRESS.to_string(),
            },
            Err(_) => Self::UNKNOWN_ADDRESS.to_string(),
        }
    }
}

/// What a calendar supports. The UI hides anything a calendar can't do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub edit_events: bool,
    /// Rename and recolor.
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

impl Capabilities {
    /// What each kind of source supports before a provider narrows it for one calendar
    /// (a Google calendar shared read-only, for instance).
    pub fn for_source(source: SourceKind) -> Self {
        let none = Capabilities {
            edit_events: false,
            edit_calendar: false,
            delete_calendar: false,
            guests: false,
            conference: false,
            attachments: false,
            visibility: false,
            availability: false,
            event_types: false,
            event_colors: false,
            sharing: false,
        };
        match source {
            SourceKind::Local => Capabilities {
                edit_events: true,
                edit_calendar: true,
                delete_calendar: true,
                availability: true,
                event_colors: true,
                ..none
            },
            // A feed is read-only, but its name and color in Daze are the user's to change,
            // and deleting it just unsubscribes.
            SourceKind::Link => Capabilities {
                edit_calendar: true,
                delete_calendar: true,
                ..none
            },
            SourceKind::Google => Capabilities {
                edit_events: true,
                edit_calendar: true,
                delete_calendar: true,
                guests: true,
                conference: true,
                attachments: true,
                visibility: true,
                availability: true,
                event_types: true,
                event_colors: true,
                sharing: true,
            },
            SourceKind::ICloud => Capabilities {
                edit_events: true,
                edit_calendar: true,
                delete_calendar: true,
                availability: true,
                ..none
            },
            SourceKind::Birthdays => none,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_redacted_feed_url_keeps_only_its_scheme_and_host() {
        for (url, expected) in [
            (
                "https://calendar.google.com/calendar/ical/me%40example.com/private-SECRET/basic.ics",
                "https://calendar.google.com",
            ),
            ("https://example.com", "https://example.com"),
            ("https://SECRET@example.com/", "https://example.com"),
            ("https://me:SECRET@example.com/a.ics", "https://example.com"),
            (
                "https://me:SEC@RET@example.com/a.ics",
                "https://example.com",
            ),
            ("https://example.com:8443/SECRET", "https://example.com"),
            ("https://example.com?key=SECRET", "https://example.com"),
            ("https://example.com#SECRET", "https://example.com"),
            (
                "https://example.com/a?b=SECRET#SECRET",
                "https://example.com",
            ),
            ("http://[2001:db8::1]:8080/SECRET", "http://[2001:db8::1]"),
            ("https://me:SECRET@[::1]/a", "https://[::1]"),
            (
                "webcal://me:SECRET@example.com:80/SECRET.ics?k=SECRET#SECRET",
                "webcal://example.com",
            ),
            ("webcal://[2001:db8::1]:80/SECRET", "webcal://[2001:db8::1]"),
            ("  HTTPS://Example.COM/SECRET\n", "https://example.com"),
        ] {
            assert_eq!(LinkState::redact(url), expected, "{url}");
        }
    }

    #[test]
    fn redacting_text_that_is_not_a_url_with_a_host_reveals_none_of_it() {
        for text in [
            "",
            "SECRET",
            "example.com/SECRET",
            "localhost:8080/SECRET",
            "//example.com/SECRET",
            "https://",
            "https://me:SEC/RET@example.com/",
            "https://exa mple.com/SECRET",
            "https://[::1/SECRET",
            "webcal:///SECRET",
            "file:///SECRET.ics",
            "mailto:SECRET@example.com",
            "data:text/calendar,SECRET",
        ] {
            assert_eq!(LinkState::redact(text), "(unknown address)", "{text}");
        }
    }
}
