use std::collections::{HashMap, HashSet};

use jiff::{SignedDuration, Timestamp};
use rusqlite::params;

use super::{Store, from_micros};
use crate::error::Result;
use crate::model::CalendarId;

/// A span that grew by less than this isn't worth a write.
const STEP: SignedDuration = SignedDuration::from_hours(24);

/// The alerts that Daze worked out before their time came.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KnownAlerts {
    /// When each is due, by calendar and then by the alert's ID without the key.
    pub alerts: HashMap<CalendarId, HashMap<String, HashSet<Timestamp>>>,
    pub spans: HashMap<CalendarId, KnownSpan>,
}

/// How far ahead a calendar's alerts were worked out, and in which zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownSpan {
    pub until: Timestamp,
    pub zone: String,
}

impl Store {
    pub fn known_alerts(&self) -> Result<KnownAlerts> {
        self.read(|tx| {
            let mut known = KnownAlerts::default();
            let mut statement =
                tx.prepare_cached("SELECT calendar_id, alert, fire_at FROM known_alerts")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let alert: String = row.get(1)?;
                let fire_at = from_micros(row.get(2)?, "known alert", &alert)?;
                let calendar = known.alerts.entry(CalendarId(row.get(0)?)).or_default();
                calendar.entry(alert).or_default().insert(fire_at);
            }
            let mut statement =
                tx.prepare_cached("SELECT calendar_id, until, zone FROM known_alert_spans")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let until = from_micros(row.get(1)?, "span of known alerts", &id)?;
                let zone = row.get(2)?;
                known
                    .spans
                    .insert(CalendarId(id), KnownSpan { until, zone });
            }
            Ok(known)
        })
    }

    /// Replaces the known alerts of these calendars, all or nothing. A calendar that no longer
    /// exists is skipped.
    pub fn set_known_alerts(
        &self,
        calendars: &HashMap<CalendarId, HashSet<(String, Timestamp)>>,
        span: &KnownSpan,
    ) -> Result<()> {
        self.write(|tx| {
            for (id, alerts) in calendars {
                let exists = tx
                    .prepare_cached("SELECT 1 FROM calendars WHERE id = ?1")?
                    .exists([id.as_str()])?;
                if !exists {
                    continue;
                }
                let mut missing: HashSet<(&str, i64)> = alerts
                    .iter()
                    .map(|(alert, fire_at)| (alert.as_str(), fire_at.as_microsecond()))
                    .collect();
                let stored = tx
                    .prepare_cached(
                        "SELECT alert, fire_at FROM known_alerts WHERE calendar_id = ?1",
                    )?
                    .query_map([id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
                for (alert, fire_at) in &stored {
                    if !missing.remove(&(alert.as_str(), *fire_at)) {
                        tx.prepare_cached(
                            "DELETE FROM known_alerts
                             WHERE calendar_id = ?1 AND alert = ?2 AND fire_at = ?3",
                        )?
                        .execute(params![id.as_str(), alert, fire_at])?;
                    }
                }
                for (alert, fire_at) in missing {
                    tx.prepare_cached(
                        "INSERT INTO known_alerts (calendar_id, alert, fire_at)
                         VALUES (?1, ?2, ?3)",
                    )?
                    .execute(params![id.as_str(), alert, fire_at])?;
                }
                tx.prepare_cached(
                    "INSERT INTO known_alert_spans (calendar_id, until, zone) VALUES (?1, ?2, ?3)
                     ON CONFLICT (calendar_id) DO UPDATE
                     SET until = excluded.until, zone = excluded.zone
                     WHERE zone <> excluded.zone OR abs(excluded.until - until) >= ?4",
                )?
                .execute(params![
                    id.as_str(),
                    span.until.as_microsecond(),
                    span.zone,
                    STEP.as_micros() as i64
                ])?;
            }
            Ok(())
        })
    }
}
