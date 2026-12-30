//! The part of the database that the sync client works with: its own state, notes about which
//! rows changed, and those rows themselves, all within one transaction.
//!
//! The database doesn't know what sync does. It only makes sure that a change and the note
//! about it are stored together, with triggers (migrations 5 to 7), so that no part of the engine has
//! to think of it.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{
    AlertState, LiveAlerts, OneOffAlert, Store, alerts, calendars, damaged, events, live_alerts,
    mirroring, settings, to_json,
};
use crate::error::{Error, Result};
use crate::model::{
    AlertDefaults, AlertRule, Calendar, CalendarId, Event, EventId, MirroringRule, MirroringRuleId,
    RuleId,
};

/// What a [`Mark`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Rule,
    AlertDefaults,
    Calendar,
    /// An event with a row, in any calendar.
    Event,
    /// Alerts of an event without a row. The key is its `uid`.
    LiveAlerts,
    /// One of the settings that sync. The key is its name, such as [`super::DEFAULT_CALENDAR`].
    Setting,
    MirroringRule,
}

impl MarkKind {
    fn from_column(text: &str) -> Option<Self> {
        Some(match text {
            "rule" => Self::Rule,
            "alert_defaults" => Self::AlertDefaults,
            "calendar" => Self::Calendar,
            "event" => Self::Event,
            "live_alerts" => Self::LiveAlerts,
            "setting" => Self::Setting,
            "mirroring_rule" => Self::MirroringRule,
            _ => return None,
        })
    }
}

/// A row that was stored, changed or deleted since the marks were last cleared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub kind: MarkKind,
    pub key: String,
    /// It was created since then, and may have been deleted again.
    pub fresh: bool,
}

/// One transaction on the database. See [`Store::transaction`].
pub struct StoreTransaction<'a>(&'a Transaction<'a>);

impl Store {
    /// Runs `body` in one transaction, which is committed only if it succeeds. Nothing else is
    /// written meanwhile, so don't wait for anything in it, and don't call the store: writing
    /// would never return, and reading would show the state from before.
    pub fn transaction<T, E: From<Error>>(
        &self,
        body: impl FnOnce(&StoreTransaction) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let mut failure = None;
        let result = self.write(|tx| {
            body(&StoreTransaction(tx)).map_err(|error| {
                failure = Some(error);
                Error::Other("the transaction was given up".to_string())
            })
        });
        result.map_err(|error| failure.unwrap_or_else(|| error.into()))
    }
}

/// Values of the sync client, by space and key.
impl StoreTransaction<'_> {
    fn conn(&self) -> &Connection {
        self.0
    }

    pub fn state(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT value FROM sync_state WHERE space = ?1 AND key = ?2")?
            .query_row([space, key], |row| row.get(0))
            .optional()?)
    }

    /// Everything in a space, ordered by the bytes of the key.
    pub fn states(&self, space: &str) -> Result<Vec<(String, Vec<u8>)>> {
        let mut statement = self
            .conn()
            .prepare_cached("SELECT key, value FROM sync_state WHERE space = ?1 ORDER BY key")?;
        let rows = statement.query_map([space], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn put_state(&self, space: &str, key: &str, value: &[u8]) -> Result<()> {
        self.conn()
            .prepare_cached(
                "INSERT INTO sync_state (space, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT (space, key) DO UPDATE SET value = excluded.value
                 WHERE value <> excluded.value",
            )?
            .execute(params![space, key, value])?;
        Ok(())
    }

    pub fn delete_state(&self, space: &str, key: &str) -> Result<()> {
        self.conn()
            .prepare_cached("DELETE FROM sync_state WHERE space = ?1 AND key = ?2")?
            .execute([space, key])?;
        Ok(())
    }

    /// Removes every value in every space. From then on no changes are noted either.
    pub fn clear_state(&self) -> Result<()> {
        self.conn().execute("DELETE FROM sync_state", [])?;
        self.clear_marks()
    }

    // ----- Marks -----

    pub fn marks(&self) -> Result<Vec<Mark>> {
        let mut statement = self
            .conn()
            .prepare_cached("SELECT kind, key, fresh FROM sync_marks")?;
        let mut rows = statement.query([])?;
        let mut marks = Vec::new();
        while let Some(row) = rows.next()? {
            let (kind, key): (String, String) = (row.get(0)?, row.get(1)?);
            let kind = MarkKind::from_column(&kind)
                .ok_or_else(|| damaged("sync mark", &kind, "there is no such kind"))?;
            marks.push(Mark {
                kind,
                key,
                fresh: row.get(2)?,
            });
        }
        Ok(marks)
    }

    pub fn clear_marks(&self) -> Result<()> {
        self.conn().execute("DELETE FROM sync_marks", [])?;
        Ok(())
    }
}

/// The rows themselves. What each method does is what the one of [`Store`] with the same name
/// does, unless it says otherwise.
impl StoreTransaction<'_> {
    pub fn calendars(&self) -> Result<Vec<Calendar>> {
        calendars::all(self.conn())
    }

    pub fn upsert_calendar(&self, calendar: &Calendar) -> Result<()> {
        calendars::upsert(self.conn(), calendar)
    }

    pub fn delete_calendar(&self, id: &CalendarId) -> Result<bool> {
        calendars::delete(self.conn(), id)
    }

    pub fn alert_rules(&self) -> Result<Vec<AlertRule>> {
        alerts::rules(self.conn())
    }

    pub fn upsert_alert_rule(&self, rule: &AlertRule) -> Result<()> {
        alerts::upsert_rule(self.conn(), rule)
    }

    pub fn delete_alert_rule(&self, id: &RuleId) -> Result<bool> {
        alerts::delete_rule(self.conn(), id)
    }

    pub fn mirroring_rules(&self) -> Result<Vec<MirroringRule>> {
        mirroring::rules(self.conn())
    }

    pub fn upsert_mirroring_rule(&self, rule: &MirroringRule) -> Result<()> {
        mirroring::upsert_rule(self.conn(), rule)
    }

    pub fn delete_mirroring_rule(&self, id: &MirroringRuleId) -> Result<bool> {
        mirroring::delete_rule(self.conn(), id)
    }

    /// The source calendar that the user chose or confirmed for a rule on this device.
    pub fn confirmed_mirroring_source(&self, rule: &MirroringRuleId) -> Result<Option<CalendarId>> {
        mirroring::confirmed_source(self.conn(), &crate::mirroring::rule_tag(rule))
    }

    pub fn alert_defaults(&self) -> Result<AlertDefaults> {
        alerts::defaults(self.conn())
    }

    pub fn set_alert_defaults(&self, defaults: &AlertDefaults) -> Result<()> {
        alerts::set_defaults(self.conn(), defaults)
    }

    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        settings::get(self.conn(), key)
    }

    /// `None` removes it.
    pub fn set_setting<T: Serialize>(&self, key: &str, value: Option<&T>) -> Result<()> {
        match value {
            Some(value) => settings::set(self.conn(), key, &to_json(value)?),
            None => settings::delete(self.conn(), key).map(|_| ()),
        }
    }

    pub fn event(&self, id: &EventId) -> Result<Option<Event>> {
        events::one(self.conn(), id)
    }

    /// Every event row in a calendar: single events and series first.
    pub fn events_in(&self, calendar: &CalendarId) -> Result<Vec<Event>> {
        events::all_in(self.conn(), calendar)
    }

    /// Every row with this `uid` in a calendar, the event or series first.
    pub fn events_by_uid(&self, calendar: &CalendarId, uid: &str) -> Result<Vec<Event>> {
        events::by_uid(self.conn(), calendar, uid)
    }

    /// Stores an event, and moves it first if it is in another calendar. A series takes its
    /// overrides along; an override can't move without its series, which is
    /// [`crate::Error::InvalidData`]. So is an override of a series in another calendar.
    /// The transaction can go on after such an error, without a trace of the event.
    pub fn upsert_event(&self, event: &Event) -> Result<()> {
        let conn = self.conn();
        conn.execute_batch("SAVEPOINT one_event")?;
        let stored = events::store(conn, event);
        if stored.is_err() {
            conn.execute_batch("ROLLBACK TO one_event")?;
        }
        conn.execute_batch("RELEASE one_event")?;
        stored
    }

    /// Deletes an event with its overrides, wherever it is.
    pub fn delete_event(&self, id: &EventId) -> Result<()> {
        self.conn()
            .execute("DELETE FROM events WHERE id = ?1", [id.as_str()])?;
        Ok(())
    }

    pub fn live_alerts(&self) -> Result<HashMap<String, LiveAlerts>> {
        live_alerts::all(self.conn())
    }

    pub fn set_live_alerts(&self, uid: &str, alerts: &LiveAlerts) -> Result<()> {
        live_alerts::set(self.conn(), uid, alerts)
    }

    pub fn upsert_one_off_alert(&self, alert: &OneOffAlert) -> Result<()> {
        alerts::upsert_one_off(self.conn(), alert)
    }

    /// Makes these the only ones.
    pub fn replace_one_off_alerts(&self, all: &[OneOffAlert]) -> Result<()> {
        self.conn().execute("DELETE FROM one_off_alerts", [])?;
        all.iter()
            .try_for_each(|alert| self.upsert_one_off_alert(alert))
    }

    /// Every alert that was delivered or dismissed, by ID.
    pub fn alert_states(&self) -> Result<Vec<(String, AlertState)>> {
        alerts::all_states(self.conn())
    }

    /// Notes that an alert was delivered or dismissed, unless that is known already.
    pub fn add_alert_state(&self, id: &str, state: AlertState) -> Result<()> {
        alerts::add_state(self.conn(), id, state)
    }
}
