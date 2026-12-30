use jiff::Timestamp;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::{Store, from_json, skip_damaged, to_json};
use crate::error::Result;
use crate::model::{AlertSpec, EventId, OccurrenceKey};

/// The alerts set in Daze on one event that has no row in the database.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LiveAlerts {
    /// For the event, or every occurrence of the series.
    pub all: Option<Vec<AlertSpec>>,
    /// From an occurrence on, in order. `None` goes back to the alert rules.
    pub from: Vec<(OccurrenceKey, Option<Vec<AlertSpec>>)>,
    /// For single occurrences.
    pub one: Vec<(OccurrenceKey, Vec<AlertSpec>)>,
    /// When the event was first found to be gone. It may only be missing during a sync.
    pub missing_since: Option<Timestamp>,
}

impl LiveAlerts {
    pub fn is_empty(&self) -> bool {
        self.all.is_none() && self.from.is_empty() && self.one.is_empty()
    }

    /// What applies to an occurrence apart from alerts of its own.
    pub fn of_series(&self, key: &OccurrenceKey) -> Option<&Vec<AlertSpec>> {
        let same_kind = |start: &OccurrenceKey| {
            std::mem::discriminant(start) == std::mem::discriminant(key) && start <= key
        };
        match self.from.iter().rev().find(|(start, _)| same_kind(start)) {
            Some((_, alerts)) => alerts.as_ref(),
            None => self.all.as_ref(),
        }
    }

    pub fn of_occurrence(&self, key: &OccurrenceKey) -> Option<&Vec<AlertSpec>> {
        self.one
            .iter()
            .find_map(|(at, alerts)| (at == key).then_some(alerts))
    }
}

pub(super) fn all(conn: &Connection) -> Result<HashMap<String, LiveAlerts>> {
    let mut statement = conn.prepare_cached("SELECT uid, json FROM live_event_alerts")?;
    let mut rows = statement.query([])?;
    let mut alerts = HashMap::new();
    while let Some(row) = rows.next()? {
        let uid: String = row.get(0)?;
        if let Some(value) = skip_damaged(from_json(row, 1, "event's alerts", &uid)) {
            alerts.insert(uid, value);
        }
    }
    Ok(alerts)
}

pub(super) fn set(conn: &Connection, uid: &str, alerts: &LiveAlerts) -> Result<()> {
    if alerts.is_empty() {
        conn.execute("DELETE FROM live_event_alerts WHERE uid = ?1", [uid])?;
    } else {
        conn.execute(
            "INSERT INTO live_event_alerts (uid, json) VALUES (?1, ?2)
             ON CONFLICT (uid) DO UPDATE SET json = excluded.json
             WHERE json <> excluded.json",
            [uid, &to_json(alerts)?],
        )?;
    }
    Ok(())
}

impl Store {
    /// Every event's alerts, by the event's `uid`.
    pub fn live_alerts(&self) -> Result<HashMap<String, LiveAlerts>> {
        self.read(|tx| all(tx))
    }

    /// Replaces one event's alerts, or removes them when there are none.
    pub fn set_live_alerts(&self, uid: &str, alerts: &LiveAlerts) -> Result<()> {
        self.write(|tx| set(tx, uid, alerts))
    }

    /// Removes custom alerts for a live event that no longer exists on this device without
    /// recording a sync mark (other devices may still have the event).
    pub fn forget_live_alerts(&self, uid: &str) -> Result<()> {
        self.write(|tx| {
            set(tx, uid, &LiveAlerts::default())?;
            tx.execute(
                "DELETE FROM sync_marks WHERE kind = 'live_alerts' AND key = ?1",
                [uid],
            )?;
            Ok(())
        })
    }

    /// Follows an event whose ID changed. Events with a row keep theirs, so this is only
    /// needed for ones without.
    pub fn rename_one_off_alerts(&self, from: &EventId, to: &EventId) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE one_off_alerts SET event_id = ?2 WHERE event_id = ?1",
                [from.as_str(), to.as_str()],
            )?;
            Ok(())
        })
    }

    /// Every event that has one-off alerts.
    pub fn one_off_alert_events(&self) -> Result<Vec<EventId>> {
        self.read(|tx| {
            let mut statement = tx.prepare("SELECT DISTINCT event_id FROM one_off_alerts")?;
            let ids = statement.query_map([], |row| Ok(EventId(row.get(0)?)))?;
            Ok(ids.collect::<std::result::Result<_, _>>()?)
        })
    }

    /// Deletes the one-off alerts of exactly this event.
    pub fn delete_one_off_alerts_of(&self, id: &EventId) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "DELETE FROM one_off_alerts WHERE event_id = ?1",
                [id.as_str()],
            )?;
            Ok(())
        })
    }

    /// Deletes the one-off alerts that were due before `cutoff` of every event whose ID starts
    /// like this. Only for a prefix that ends in a separator, such as a calendar's: an event's
    /// own ID can be the start of another one's.
    pub fn delete_one_off_alerts_under(&self, id_prefix: &str, cutoff: Timestamp) -> Result<usize> {
        self.write(|tx| {
            Ok(tx.execute(
                "DELETE FROM one_off_alerts
                 WHERE substr(event_id, 1, length(?1)) = ?1 AND fire_at < ?2",
                rusqlite::params![id_prefix, cutoff.as_microsecond()],
            )?)
        })
    }
}
