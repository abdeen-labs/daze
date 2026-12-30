use std::collections::HashMap;

use jiff::Timestamp;
use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};

use super::{Store, damaged, from_json, from_micros, settings, skip_damaged, to_json};
use crate::error::Result;
use crate::model::{AlertDefaults, AlertRule, AlertSpec, EventId, OccurrenceKey, RuleId, Window};

const DEFAULTS_KEY: &str = "alert_defaults";

/// What has happened to an alert on this device. Times are kept to the microsecond.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AlertState {
    pub fired_at: Option<Timestamp>,
    pub dismissed_at: Option<Timestamp>,
}

/// An alert at a time of its own, not derived from a rule. Snoozing creates one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OneOffAlert {
    pub id: String,
    pub event_id: EventId,
    pub key: OccurrenceKey,
    /// Kept to the microsecond.
    pub fire_at: Timestamp,
}

/// 10 minutes before a timed event, and 9:00 the day before an all-day one.
fn built_in_defaults() -> AlertDefaults {
    AlertDefaults {
        timed: vec![AlertSpec::Before { minutes: 10 }],
        all_day: vec![AlertSpec::OnDay {
            days_before: 1,
            minute_of_day: 9 * 60,
        }],
    }
}

fn read_one_off(row: &Row) -> Result<OneOffAlert> {
    let id: String = row.get(0)?;
    let key: String = row.get(2)?;
    Ok(OneOffAlert {
        event_id: EventId(row.get(1)?),
        key: key
            .parse()
            .map_err(|_| damaged("one-off alert", &id, "its occurrence key can't be read"))?,
        fire_at: from_micros(row.get(3)?, "one-off alert", &id)?,
        id,
    })
}

pub(super) fn rules(conn: &Connection) -> Result<Vec<AlertRule>> {
    let mut statement =
        conn.prepare_cached("SELECT id, json FROM alert_rules ORDER BY priority DESC, id")?;
    let mut rows = statement.query([])?;
    let mut rules = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        rules.extend(skip_damaged(from_json(row, 1, "alert rule", &id)));
    }
    Ok(rules)
}

pub(super) fn upsert_rule(conn: &Connection, rule: &AlertRule) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO alert_rules (id, priority, json) VALUES (?1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE
         SET priority = excluded.priority, json = excluded.json",
    )?
    .execute(params![rule.id.as_str(), rule.priority, to_json(rule)?])?;
    Ok(())
}

pub(super) fn delete_rule(conn: &Connection, id: &RuleId) -> Result<bool> {
    Ok(conn.execute("DELETE FROM alert_rules WHERE id = ?1", [id.as_str()])? > 0)
}

pub(super) fn defaults(conn: &Connection) -> Result<AlertDefaults> {
    let mut statement = conn.prepare_cached("SELECT json FROM settings WHERE key = ?1")?;
    let mut rows = statement.query([DEFAULTS_KEY])?;
    let stored = match rows.next()? {
        Some(row) => skip_damaged(from_json(row, 0, "setting", DEFAULTS_KEY)),
        None => None,
    };
    Ok(stored.unwrap_or_else(built_in_defaults))
}

pub(super) fn set_defaults(conn: &Connection, defaults: &AlertDefaults) -> Result<()> {
    settings::set(conn, DEFAULTS_KEY, &to_json(defaults)?)
}

fn record_fired(conn: &Connection, alert_id: &str, at: Timestamp) -> Result<bool> {
    Ok(conn.execute(
        "INSERT INTO alert_states (alert_id, fired_at, updated_at) VALUES (?1, ?2, ?2)
         ON CONFLICT (alert_id) DO UPDATE
         SET fired_at = excluded.fired_at,
             updated_at = max(updated_at, excluded.updated_at)
         WHERE fired_at IS NULL",
        params![alert_id, at.as_microsecond()],
    )? > 0)
}

fn record_dismissed(conn: &Connection, alert_id: &str, at: Timestamp) -> Result<bool> {
    Ok(conn.execute(
        "INSERT INTO alert_states (alert_id, dismissed_at, updated_at)
         VALUES (?1, ?2, ?2)
         ON CONFLICT (alert_id) DO UPDATE
         SET dismissed_at = excluded.dismissed_at,
             updated_at = max(updated_at, excluded.updated_at)
         WHERE dismissed_at IS NULL",
        params![alert_id, at.as_microsecond()],
    )? > 0)
}

/// Adds to what is known about an alert. What was known already stays.
pub(super) fn add_state(conn: &Connection, alert_id: &str, state: AlertState) -> Result<()> {
    if let Some(at) = state.fired_at {
        record_fired(conn, alert_id, at)?;
    }
    if let Some(at) = state.dismissed_at {
        record_dismissed(conn, alert_id, at)?;
    }
    Ok(())
}

/// Every alert that has a state, and that state.
pub(super) fn all_states(conn: &Connection) -> Result<Vec<(String, AlertState)>> {
    let mut statement =
        conn.prepare("SELECT alert_id, fired_at, dismissed_at FROM alert_states")?;
    let mut rows = statement.query([])?;
    let mut states = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let state = read_state(row, &id)?;
        states.push((id, state));
    }
    Ok(states)
}

/// Expects the times as the second and third columns.
fn read_state(row: &Row, id: &str) -> Result<AlertState> {
    let time = |column| -> Result<Option<Timestamp>> {
        row.get::<_, Option<i64>>(column)?
            .map(|micros| from_micros(micros, "alert state", id))
            .transpose()
    };
    Ok(AlertState {
        fired_at: time(1)?,
        dismissed_at: time(2)?,
    })
}

pub(super) fn upsert_one_off(conn: &Connection, alert: &OneOffAlert) -> Result<()> {
    conn.execute(
        "INSERT INTO one_off_alerts (id, event_id, occurrence_key, fire_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE
         SET event_id = excluded.event_id, occurrence_key = excluded.occurrence_key,
             fire_at = excluded.fire_at",
        params![
            alert.id,
            alert.event_id.as_str(),
            alert.key.to_string(),
            alert.fire_at.as_microsecond()
        ],
    )?;
    Ok(())
}

impl Store {
    /// Every alert rule, highest priority first. Ties are ordered by ID, so that two devices
    /// with the same rules agree.
    pub fn alert_rules(&self) -> Result<Vec<AlertRule>> {
        self.read(|tx| rules(tx))
    }

    pub fn upsert_alert_rule(&self, rule: &AlertRule) -> Result<()> {
        self.upsert_alert_rules(std::slice::from_ref(rule))
    }

    /// Like [`Store::upsert_alert_rule`] for several rules, all or nothing, so changing the
    /// order of the rules can't stop halfway.
    pub fn upsert_alert_rules(&self, rules: &[AlertRule]) -> Result<()> {
        self.write(|tx| rules.iter().try_for_each(|rule| upsert_rule(tx, rule)))
    }

    /// Returns whether the rule existed.
    pub fn delete_alert_rule(&self, id: &RuleId) -> Result<bool> {
        self.write(|tx| delete_rule(tx, id))
    }

    /// The app-wide default alerts. Until they are set: 10 minutes before a timed event, and
    /// 9:00 the day before an all-day one. The same if the stored value is damaged, because
    /// a likely alert is better than none.
    pub fn alert_defaults(&self) -> Result<AlertDefaults> {
        self.read(|tx| defaults(tx))
    }

    pub fn set_alert_defaults(&self, defaults: &AlertDefaults) -> Result<()> {
        self.write(|tx| set_defaults(tx, defaults))
    }

    /// Records that an alert ([`PlannedAlert::id`](crate::model::PlannedAlert::id) or [`OneOffAlert::id`]) fired. Returns
    /// `true` only the first time for an ID. Calling this just before showing an alert and
    /// showing it only on `true` keeps it from appearing twice, even with two threads racing.
    pub fn record_alert_fired(&self, alert_id: &str, at: Timestamp) -> Result<bool> {
        self.write(|tx| record_fired(tx, alert_id, at))
    }

    /// Records that an alert was dismissed, here or on another device, whether or not it has
    /// fired here. Returns `true` only the first time for an ID.
    pub fn record_alert_dismissed(&self, alert_id: &str, at: Timestamp) -> Result<bool> {
        self.write(|tx| record_dismissed(tx, alert_id, at))
    }

    /// The state of each of these alerts that has any. An ID that is missing from the result
    /// has neither fired nor been dismissed.
    pub fn alert_states(&self, alert_ids: &[&str]) -> Result<HashMap<String, AlertState>> {
        // One JSON parameter instead of one per ID, which SQLite limits.
        let ids = to_json(&alert_ids)?;
        self.read(|tx| {
            let mut statement = tx.prepare_cached(
                "SELECT alert_id, fired_at, dismissed_at FROM alert_states
                 WHERE alert_id IN (SELECT value FROM json_each(?1))",
            )?;
            let mut rows = statement.query([ids])?;
            let mut states = HashMap::new();
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let state = read_state(row, &id)?;
                states.insert(id, state);
            }
            Ok(states)
        })
    }

    /// Forgets what happened to these alerts, so they can fire again. An alert keeps its ID
    /// when its occurrence is moved, and without this an occurrence moved to later in the
    /// day after its alert fired would stay silent.
    pub fn forget_alert_states(&self, alert_ids: &[&str]) -> Result<usize> {
        let ids = to_json(&alert_ids)?;
        self.write(|tx| {
            Ok(tx.execute(
                "DELETE FROM alert_states WHERE alert_id IN (SELECT value FROM json_each(?1))",
                [ids],
            )?)
        })
    }

    /// Forgets alerts whose last change was before `cutoff`, and returns how many. A forgotten
    /// alert would fire again if it were planned again, so keep the cutoff well before the
    /// earliest alert still being planned.
    pub fn prune_alert_states(&self, cutoff: Timestamp) -> Result<usize> {
        self.write(|tx| {
            Ok(tx.execute(
                "DELETE FROM alert_states WHERE updated_at < ?1",
                [cutoff.as_microsecond()],
            )?)
        })
    }

    /// Stores a one-off alert, replacing any with the same ID. Its event needn't be in the
    /// database (iCloud events aren't); if it is, the alert is deleted along with it.
    pub fn upsert_one_off_alert(&self, alert: &OneOffAlert) -> Result<()> {
        self.write(|tx| upsert_one_off(tx, alert))
    }

    /// One-off alerts that fire within the window (its end excluded), earliest first.
    pub fn one_off_alerts(&self, window: Window) -> Result<Vec<OneOffAlert>> {
        self.read(|tx| {
            let mut statement = tx.prepare_cached(
                "SELECT id, event_id, occurrence_key, fire_at FROM one_off_alerts
                 WHERE fire_at >= ?1 AND fire_at < ?2 ORDER BY fire_at, id",
            )?;
            let mut rows =
                statement.query([window.start.as_microsecond(), window.end.as_microsecond()])?;
            let mut alerts = Vec::new();
            while let Some(row) = rows.next()? {
                alerts.extend(skip_damaged(read_one_off(row)));
            }
            Ok(alerts)
        })
    }

    /// Returns whether the alert existed.
    pub fn delete_one_off_alert(&self, id: &str) -> Result<bool> {
        self.write(|tx| Ok(tx.execute("DELETE FROM one_off_alerts WHERE id = ?1", [id])? > 0))
    }
}
