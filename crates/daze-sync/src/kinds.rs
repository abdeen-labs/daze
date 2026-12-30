//! What Daze keeps in encrypted records, and how it is divided among them.
//!
//! | Kind | Record for each | Key |
//! | --- | --- | --- |
//! | [`RuleRecord`] | alert rule | the rule's ID |
//! | [`AlertSettings`] | account | `alerts` |
//! | [`AppPreferences`] | account | `app` |
//! | [`LocalCalendar`] | local calendar | the calendar's ID |
//! | [`LocalEvent`] | event row: a single event, a series, or one changed occurrence | the event's ID |
//! | [`EventAlertsRecord`] | event of another source whose alerts were set in Daze | calendar, `uid`, occurrence |
//! | [`LiveEventAlerts`] | iCloud event whose alerts were set in Daze | `uid` |
//! | [`CalendarPreferences`] | calendar of any source | the calendar's stable key |
//!
//! Records are as small as the things a user edits, for three reasons. Two devices that change
//! different things then never conflict. A change uploads only itself. And nothing comes near
//! the limit of 256 KiB: a whole calendar in one record would pass it after a few hundred
//! events, and so would a long series whose changed occurrences were all in one.
//!
//! The price is that records arrive one by one, so a device can briefly see one without the
//! other. Uploads keep the order in which the changes were made. Ignore an event whose calendar
//! isn't there and a changed occurrence whose series isn't there; don't delete them. When
//! deleting a calendar or a series, delete the records of what is in it too.
//!
//! Every body is a JSON object with a version in `v`. A new field doesn't need a new version:
//! an older Daze keeps fields it doesn't know. Raise the version only when an older one must
//! not touch the record; it then refuses with [`Error::NeedsUpdate`]. Fields must always be
//! written, also when they are empty: a field that is missing is taken for one that this
//! version doesn't know.

use daze_core::model::{
    AlertDefaults, AlertRule, AlertSpec, CalendarId, Condition, Event, OccurrenceKey, RuleAction,
    RuleId,
};
use daze_crypto::RecordKind;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result, records};

/// The next free numbers after those `daze_crypto` defines.
pub const CALENDAR_PREFERENCES: RecordKind = RecordKind(7);
pub const LIVE_EVENT_ALERTS: RecordKind = RecordKind(8);
pub const APP_PREFERENCES: RecordKind = RecordKind(9);

/// A type that is stored in a record.
pub trait SyncRecord: Serialize + DeserializeOwned {
    const KIND: RecordKind;
    const VERSION: u64 = 1;

    fn key(&self) -> String;

    fn encode(&self) -> Result<Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(mut fields)) => {
                fields.insert("v".into(), Self::VERSION.into());
                Ok(Value::Object(fields))
            }
            _ => Err(Error::Damaged),
        }
    }

    fn decode(body: &Value) -> Result<Self> {
        if body["v"].as_u64().unwrap_or_default() > Self::VERSION {
            return Err(Error::NeedsUpdate);
        }
        Self::deserialize(body).map_err(|_| Error::Damaged)
    }
}

/// An alert rule. Unlike [`AlertRule`], it names calendars by the stable keys that mean the
/// same on every device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleRecord {
    pub id: RuleId,
    pub name: String,
    pub enabled: bool,
    pub priority: i64,
    pub calendars: Option<Vec<String>>,
    pub conditions: Vec<Condition>,
    pub action: RuleAction,
    pub alerts: Vec<AlertSpec>,
}

impl RuleRecord {
    /// `stable_key` gives a calendar's stable key. A calendar without one is left out.
    pub fn from_rule(rule: AlertRule, stable_key: impl Fn(&CalendarId) -> Option<String>) -> Self {
        Self {
            id: rule.id,
            name: rule.name,
            enabled: rule.enabled,
            priority: rule.priority,
            calendars: rule.calendars.map(|ids| {
                let mut keys: Vec<String> = ids.iter().filter_map(stable_key).collect();
                // The order means nothing, and two devices would list them differently.
                keys.sort();
                keys.dedup();
                keys
            }),
            conditions: rule.conditions,
            action: rule.action,
            alerts: rule.alerts,
        }
    }

    /// `calendars` finds the calendars on this device that have a stable key. One that isn't
    /// here, such as of an account that is only on another device, is left out of the rule and
    /// stays in the record; keep [`RuleRecord::calendars`] to write it back.
    pub fn into_rule(self, calendars: impl Fn(&str) -> Vec<CalendarId>) -> AlertRule {
        AlertRule {
            id: self.id,
            name: self.name,
            enabled: self.enabled,
            priority: self.priority,
            calendars: self
                .calendars
                .map(|keys| keys.iter().flat_map(|key| calendars(key)).collect()),
            conditions: self.conditions,
            action: self.action,
            alerts: self.alerts,
        }
    }
}

impl SyncRecord for RuleRecord {
    const KIND: RecordKind = RecordKind::RULE;

    fn key(&self) -> String {
        self.id.0.clone()
    }
}

/// The alerts of events that no rule and no calendar says anything about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertSettings {
    pub defaults: AlertDefaults,
}

impl SyncRecord for AlertSettings {
    const KIND: RecordKind = RecordKind::SETTINGS;

    fn key(&self) -> String {
        "alerts".into()
    }
}

/// The app's other settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPreferences {
    /// The ID of the calendar where new events go: one of Daze's own or a Google calendar, whose ID
    /// is the same everywhere. `None` lets each device choose by itself. So does a device that
    /// doesn't have this one, without changing it here. **Never an iCloud calendar**, which could
    /// only be named by what it looks like: that choice stays on the device where it is made.
    pub default_calendar: Option<String>,
    /// `None` if the user never set it.
    pub default_event_minutes: Option<u32>,
}

impl AppPreferences {
    pub const KEY: &str = "app";
}

impl SyncRecord for AppPreferences {
    const KIND: RecordKind = APP_PREFERENCES;

    fn key(&self) -> String {
        Self::KEY.into()
    }
}

/// A calendar that exists only in Daze. Its ID is the same on every device and is also its
/// stable key. How it looks is in its [`CalendarPreferences`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalCalendar {
    pub id: CalendarId,
    pub name: String,
}

impl SyncRecord for LocalCalendar {
    const KIND: RecordKind = RecordKind::LOCAL_CALENDAR;

    fn key(&self) -> String {
        self.id.0.clone()
    }
}

/// An event in a [`LocalCalendar`]. Its fields are separate fields of the record, so that two
/// devices that change its title and its time at once both get their way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocalEvent(pub Event);

impl SyncRecord for LocalEvent {
    const KIND: RecordKind = RecordKind::LOCAL_EVENT;

    fn key(&self) -> String {
        self.0.id.0.clone()
    }
}

/// Alerts the user set on an event of Google that Google can't store as they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventAlertsRecord {
    /// The calendar's stable key.
    pub calendar: String,
    pub uid: String,
    /// The occurrence key's text, if they are for one occurrence of a series.
    pub occurrence: Option<String>,
    pub alerts: Vec<AlertSpec>,
}

impl SyncRecord for EventAlertsRecord {
    const KIND: RecordKind = RecordKind::EVENT_ALERTS;

    fn key(&self) -> String {
        let occurrence = self.occurrence.as_deref().unwrap_or_default();
        // As JSON, so that two different events can't end up with the same key.
        serde_json::json!([self.calendar, self.uid, occurrence]).to_string()
    }
}

/// Alerts the user set in Daze on an event that Daze reads from iCloud while it is running and
/// never stores. In one record for the event, because what applies to an occurrence depends on
/// all three parts. Events have the same `uid` on every device, but calendars don't have the
/// same ID, so it doesn't name one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveEventAlerts {
    pub uid: String,
    pub all: Option<Vec<AlertSpec>>,
    /// Occurrence keys, with the alerts from there on. `None` goes back to the rules.
    pub from: Vec<(OccurrenceKey, Option<Vec<AlertSpec>>)>,
    pub one: Vec<(OccurrenceKey, Vec<AlertSpec>)>,
}

impl SyncRecord for LiveEventAlerts {
    const KIND: RecordKind = LIVE_EVENT_ALERTS;

    fn key(&self) -> String {
        self.uid.clone()
    }
}

/// How the user has set up a calendar in Daze, whatever its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarPreferences {
    /// The calendar's stable key.
    pub calendar: String,
    /// Of a subscribed calendar, which has no other place for the name the user gave it. `None`
    /// follows the source.
    pub name: Option<String>,
    /// `#RRGGBB`. `None` follows the source.
    pub color: Option<String>,
    pub visible: bool,
    pub sort_order: i64,
    /// `None` uses the app's.
    pub default_alerts: Option<AlertDefaults>,
}

impl SyncRecord for CalendarPreferences {
    const KIND: RecordKind = CALENDAR_PREFERENCES;

    fn key(&self) -> String {
        self.calendar.clone()
    }
}

/// Whether a record's body isn't what its kind says. One that a newer version of Daze wrote is
/// none of this one's business.
pub(crate) fn is_damaged(kind: RecordKind, key: &str, body: &Value) -> bool {
    fn check<T: SyncRecord>(key: &str, body: &Value) -> bool {
        matches!(records::decode::<T>(key, body), Err(Error::Damaged))
    }
    let check = match kind {
        RuleRecord::KIND => check::<RuleRecord>,
        AlertSettings::KIND => check::<AlertSettings>,
        AppPreferences::KIND => check::<AppPreferences>,
        LocalCalendar::KIND => check::<LocalCalendar>,
        LocalEvent::KIND => check::<LocalEvent>,
        EventAlertsRecord::KIND => check::<EventAlertsRecord>,
        LiveEventAlerts::KIND => check::<LiveEventAlerts>,
        CalendarPreferences::KIND => check::<CalendarPreferences>,
        _ => return false,
    };
    check(key, body)
}
