use rusqlite::{Connection, OptionalExtension, Params, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::events::missing_calendar;
use super::{Store, from_json, to_json};
use crate::error::Result;
use crate::model::CalendarId;

/// Settings that sync, so the triggers in `migrations/001_initial.sql` know their names too. The user's choice of a
/// [`CalendarId`], whether or not that calendar is here. It is one of Daze's own or a Google
/// calendar, whose ID is the same on every device.
pub const DEFAULT_CALENDAR: &str = "default_calendar";
pub const DEFAULT_EVENT_MINUTES: &str = "default_event_minutes";

/// The iCloud calendar that the user chose for new events on this device, by the identifier that
/// the system has for it here. It comes before [`DEFAULT_CALENDAR`] and never syncs.
pub const DEFAULT_CALENDAR_HERE: &str = "default_calendar_here";

/// Whether copies made by a mirroring rule are shown while their source calendar is. It never
/// syncs.
pub const SHOW_MIRRORED_COPIES: &str = "show_mirrored_copies";

fn read_value<T: DeserializeOwned>(
    conn: &Connection,
    sql: &str,
    params: impl Params,
    key: &str,
) -> Result<Option<T>> {
    conn.prepare_cached(sql)?
        .query_row(params, |row| Ok(from_json(row, 0, "setting", key)))
        .optional()?
        .transpose()
}

pub(super) fn get<T: DeserializeOwned>(conn: &Connection, key: &str) -> Result<Option<T>> {
    let sql = "SELECT json FROM settings WHERE key = ?1";
    read_value(conn, sql, [key], key)
}

pub(super) fn delete(conn: &Connection, key: &str) -> Result<bool> {
    Ok(conn.execute("DELETE FROM settings WHERE key = ?1", [key])? > 0)
}

pub(super) fn set(conn: &Connection, key: &str, json: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, json) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET json = excluded.json
         WHERE json <> excluded.json",
        [key, json],
    )?;
    Ok(())
}

/// Preferences and sync cursors, as JSON under a string key. Never put a token or key here.
impl Store {
    /// `None` if it was never set. An error if the stored value isn't a `T`.
    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.read(|tx| get(tx, key))
    }

    /// `alert_defaults` is taken; use [`Store::set_alert_defaults`] for that.
    pub fn set_setting<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<()> {
        let json = to_json(&value)?;
        self.write(|tx| set(tx, key, &json))
    }

    /// Returns whether it was set.
    pub fn delete_setting(&self, key: &str) -> Result<bool> {
        self.write(|tx| delete(tx, key))
    }

    /// Like [`Store::setting`], for a value that belongs to one calendar and is deleted with
    /// it. Sync cursors go here: one that outlived its calendar would make a calendar added
    /// back later skip everything before it.
    pub fn calendar_setting<T: DeserializeOwned>(
        &self,
        calendar_id: &CalendarId,
        key: &str,
    ) -> Result<Option<T>> {
        self.read(|tx| {
            read_value(
                tx,
                "SELECT json FROM calendar_settings WHERE calendar_id = ?1 AND key = ?2",
                [calendar_id.as_str(), key],
                key,
            )
        })
    }

    pub fn set_calendar_setting<T: Serialize + ?Sized>(
        &self,
        calendar_id: &CalendarId,
        key: &str,
        value: &T,
    ) -> Result<()> {
        let json = to_json(&value)?;
        self.write(|tx| {
            tx.execute(
                "INSERT INTO calendar_settings (calendar_id, key, json) VALUES (?1, ?2, ?3)
                 ON CONFLICT (calendar_id, key) DO UPDATE SET json = excluded.json
                 WHERE json <> excluded.json",
                params![calendar_id.as_str(), key, json],
            )
            .map_err(|e| missing_calendar(e, calendar_id))?;
            Ok(())
        })
    }

    /// Returns whether it was set.
    pub fn delete_calendar_setting(&self, calendar_id: &CalendarId, key: &str) -> Result<bool> {
        self.write(|tx| {
            Ok(tx.execute(
                "DELETE FROM calendar_settings WHERE calendar_id = ?1 AND key = ?2",
                [calendar_id.as_str(), key],
            )? > 0)
        })
    }
}
