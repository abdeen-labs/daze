//! Encrypted sync record schemas and granularity boundaries.
//!
//! | Kind | Scope | Key |
//! | --- | --- | --- |
//! | [`RuleRecord`] | alert rule | rule ID |
//! | [`AlertSettings`] | account | `alerts` |
//! | [`AppPreferences`] | account | `app` |
//! | [`LocalCalendar`] | local calendar | calendar ID |
//! | [`LocalEvent`] | event row (single event, series, or override) | event ID |
//! | [`EventAlertsRecord`] | Google event with custom alerts beyond Google's schema | `(calendar, uid, occurrence)` JSON array |
//! | [`LiveEventAlerts`] | iCloud event with custom Daze alerts | `uid` |
//! | [`CalendarPreferences`] | calendar of any source | stable calendar key |
//! | [`MirroringRuleRecord`] | mirroring rule | rule ID |
//!
//! Records are kept fine-grained so independent edits on different devices do not conflict,
//! uploads remain small, and records stay well under the 256 KiB payload limit.
//!
//! Because records arrive independently, a device may briefly see an event before its
//! calendar or an override before its series; defer rather than delete orphan records, and
//! explicitly delete child records when deleting a calendar or series.
//!
//! Every record body is a JSON object with schema version `v`. Additive fields do not
//! require bumping `v` because older clients preserve unknown fields; bump `v` only for
//! breaking changes so older clients reject edits with [`Error::NeedsUpdate`]. Always
//! serialize empty/default fields explicitly so omitted fields are unambiguously unknown.

use daze_core::model::{
    AlertDefaults, AlertRule, AlertSpec, CalendarId, Condition, Event, MirroringOptions,
    MirroringRuleId, OccurrenceKey, RuleAction, RuleId,
};
use daze_crypto::RecordKind;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result, records};

/// Record kind tags beyond those predefined in `daze_crypto`.
pub const CALENDAR_PREFERENCES: RecordKind = RecordKind(7);
pub const LIVE_EVENT_ALERTS: RecordKind = RecordKind(8);
pub const APP_PREFERENCES: RecordKind = RecordKind(9);
pub const MIRRORING_RULE: RecordKind = RecordKind(10);

/// Trait implemented by versioned encrypted sync records.
pub trait SyncRecord: Serialize + DeserializeOwned {
    const KIND: RecordKind;
    const VERSION: u64 = 1;

    fn key(&self) -> String;

    fn encode(&self) -> Result<Value> {
        encode(self)
    }

    fn decode(body: &Value) -> Result<Self> {
        if body["v"].as_u64().unwrap_or_default() > Self::VERSION {
            return Err(Error::NeedsUpdate);
        }
        Self::deserialize(body).map_err(|_| Error::Damaged)
    }
}

fn encode<T: SyncRecord>(record: &T) -> Result<Value> {
    match serde_json::to_value(record) {
        Ok(Value::Object(mut fields)) => {
            fields.insert("v".into(), T::VERSION.into());
            Ok(Value::Object(fields))
        }
        _ => Err(Error::Damaged),
    }
}

/// Synced alert rule referencing calendars by cross-device stable keys.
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
    /// Converts an [`AlertRule`] using `stable_key` to map calendar IDs (dropping any without a key).
    pub fn from_rule(rule: AlertRule, stable_key: impl Fn(&CalendarId) -> Option<String>) -> Self {
        Self {
            id: rule.id,
            name: rule.name,
            enabled: rule.enabled,
            priority: rule.priority,
            calendars: rule.calendars.map(|ids| {
                let mut keys: Vec<String> = ids.iter().filter_map(stable_key).collect();
                // Sort and deduplicate for deterministic serialization across devices.
                keys.sort();
                keys.dedup();
                keys
            }),
            conditions: rule.conditions,
            action: rule.action,
            alerts: rule.alerts,
        }
    }

    /// Resolves stable keys to local calendar IDs. Keys absent on this device (e.g., from
    /// an account only signed in elsewhere) are omitted locally; callers must preserve
    /// [`RuleRecord::calendars`] when re-uploading.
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

/// Account-wide default alerts for events not matched by calendar defaults or rules.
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

/// Synced application preferences.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPreferences {
    /// Default calendar ID (local or Google only, whose IDs are globally stable and unforgeable).
    /// `None` (or an ID absent on a device) falls back to automatic selection without modifying
    /// this record. **Never an iCloud calendar**: iCloud defaults stay local to the device.
    pub default_calendar: Option<String>,
    /// `None` when not explicitly configured.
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

/// Daze-owned local calendar (ID is identical across devices and serves as its stable key).
/// Display preferences live in [`CalendarPreferences`].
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

/// Event in a [`LocalCalendar`]. Serialized transparently as top-level fields so concurrent
/// edits to distinct fields merge cleanly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocalEvent(pub Event);

impl SyncRecord for LocalEvent {
    const KIND: RecordKind = RecordKind::LOCAL_EVENT;

    fn key(&self) -> String {
        self.0.id.0.clone()
    }

    fn encode(&self) -> Result<Value> {
        let mut body = encode(self)?;
        // `Event` leaves it out when there is none. Left out here, a copy that its rule let go of
        // would get the mark back from the record before.
        body["mirror"] = serde_json::to_value(&self.0.mirror).map_err(|_| Error::Damaged)?;
        Ok(body)
    }
}

/// Custom Daze alerts on a Google event that cannot be stored natively in Google Calendar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventAlertsRecord {
    /// Stable calendar key.
    pub calendar: String,
    pub uid: String,
    /// Serialized occurrence key if scoped to a single recurring override.
    pub occurrence: Option<String>,
    pub alerts: Vec<AlertSpec>,
}

impl SyncRecord for EventAlertsRecord {
    const KIND: RecordKind = RecordKind::EVENT_ALERTS;

    fn key(&self) -> String {
        let occurrence = self.occurrence.as_deref().unwrap_or_default();
        // JSON array encoding prevents delimiter collisions across components.
        serde_json::json!([self.calendar, self.uid, occurrence]).to_string()
    }
}

/// Custom Daze alerts on a live-read iCloud event. Stored as one record per event `uid`
/// because effective occurrence alerts depend on all three tiers (`all`, `from`, `one`),
/// and iCloud calendar IDs are device-local.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveEventAlerts {
    pub uid: String,
    pub all: Option<Vec<AlertSpec>>,
    /// Occurrence keys with alerts applying from that occurrence forward (`None` reverts to rules).
    pub from: Vec<(OccurrenceKey, Option<Vec<AlertSpec>>)>,
    pub one: Vec<(OccurrenceKey, Vec<AlertSpec>)>,
}

impl SyncRecord for LiveEventAlerts {
    const KIND: RecordKind = LIVE_EVENT_ALERTS;

    fn key(&self) -> String {
        self.uid.clone()
    }
}

/// Per-calendar user preferences across all calendar sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarPreferences {
    /// Stable calendar key.
    pub calendar: String,
    /// User-assigned display name for subscribed link calendars (`None` uses source name).
    pub name: Option<String>,
    /// `#RRGGBB` color override (`None` uses source color).
    pub color: Option<String>,
    pub visible: bool,
    pub sort_order: i64,
    /// Per-calendar default alerts (`None` inherits app defaults).
    pub default_alerts: Option<AlertDefaults>,
}

impl SyncRecord for CalendarPreferences {
    const KIND: RecordKind = CALENDAR_PREFERENCES;

    fn key(&self) -> String {
        self.calendar.clone()
    }
}

/// Rule that copies events from one calendar to another. The copies are never synced as such: each
/// device makes the same ones, and those in a [`LocalCalendar`] are [`LocalEvent`]s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirroringRuleRecord {
    pub id: MirroringRuleId,
    /// `None` is derived from the calendars.
    pub name: Option<String>,
    pub enabled: bool,
    /// Stable calendar key. An iCloud calendar's can be forged by whoever shares one, so a device
    /// waits for proof before it reads events from it (see `daze_core::engine::MirroringWait`).
    pub source: String,
    /// Stable calendar key of a local or Google calendar.
    pub destination: String,
    /// To name a calendar on devices that don't have it.
    pub source_name: String,
    pub destination_name: String,
    #[serde(flatten)]
    pub options: MirroringOptions,
}

impl SyncRecord for MirroringRuleRecord {
    const KIND: RecordKind = MIRRORING_RULE;

    fn key(&self) -> String {
        self.id.0.clone()
    }
}

/// Returns true if `body` fails schema validation for a known `kind`. Records from newer
/// versions (`Error::NeedsUpdate`) or unknown kinds return false.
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
        MirroringRuleRecord::KIND => check::<MirroringRuleRecord>,
        _ => return false,
    };
    check(key, body)
}
