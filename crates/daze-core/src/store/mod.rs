//! The device database: one SQLite file. Tokens and keys never go in it.
//!
//! [`Store`] takes and returns the types in [`crate::model`]; SQL stays inside this module.
//!
//! **Writes.** Each method that writes is one transaction: it happens completely or not at
//! all. Each that changes something raises [`Store::change_count`].
//!
//! **Threads.** Every method takes `&self`. Writes share one connection and wait for each
//! other. Reads use a second connection, so drawing the calendar doesn't wait for a large
//! sync to finish writing; a read sees everything committed before it began, and never part
//! of a write. In-memory databases have one connection for both.
//!
//! **Damaged rows.** If one row's JSON can't be read, a method that returns many rows skips
//! it and logs a warning, so one bad event can't blank the calendar. A method that asks for
//! that row by itself returns [`Error::Database`] naming it. The row is left in place.
//! Neither the warning nor the error quotes what the row holds.
//!
//! **Untrusted input.** Feeds and providers choose their own event IDs, so the store itself
//! keeps calendars apart: an ordinary write can't replace or delete another calendar's event
//! or attach an override to its series. Only [`Store::move_event`] and
//! [`Store::apply_changes_and_move`] change an event's calendar.

use std::io;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::{Connection, OpenFlags, Row, Transaction, TransactionBehavior};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result};

mod accounts;
mod alerts;
mod bounds;
mod calendars;
mod events;
mod known_alerts;
mod live_alerts;
mod migrations;
mod mirroring;
mod moves;
mod queue;
mod settings;
mod shared;

pub use alerts::{AlertState, OneOffAlert};
pub use events::{EventText, EventsInRange, StoredSeries, TextFilter};
pub use known_alerts::{KnownAlerts, KnownSpan};
pub use live_alerts::LiveAlerts;
pub use mirroring::{EndedRule, MirrorNote};
pub use moves::{
    CalendarMerge, Departure, EventMove, MergeState, PendingMove, StuckEvents, WholeEvent,
};
pub use queue::{Batch, EditState, NewEdit, OutboxId, QueuedEdit};
pub use settings::{
    DEFAULT_CALENDAR, DEFAULT_CALENDAR_HERE, DEFAULT_EVENT_MINUTES, SHOW_MIRRORED_COPIES,
};
pub use shared::{Mark, MarkKind, StoreTransaction};

/// How long to wait for another process (or a second `Store`) that holds the write lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The path SQLite takes to mean a database without a file.
const IN_MEMORY: &str = ":memory:";

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::Database(error.to_string())
    }
}

/// The device database. Share one between threads.
#[derive(Debug)]
pub struct Store {
    writer: Mutex<Connection>,
    /// `None` when the database lives in memory, where a second connection would open a
    /// different, empty database.
    reader: Option<Mutex<Connection>>,
}

impl Store {
    /// Opens the database at `path`, creating it if needed (its folder must exist), and
    /// brings its schema up to date. Fails if a newer version of Daze has already upgraded
    /// it, without changing its contents. On Unix only the file's owner can read it; an
    /// existing file that allows more is tightened.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path.as_ref(), migrations::MIGRATIONS)
    }

    /// An empty database that disappears when dropped. For tests.
    pub fn open_in_memory() -> Result<Self> {
        Self::open(IN_MEMORY)
    }

    fn open_with(path: &Path, migrations: &[&str]) -> Result<Self> {
        if path != Path::new(IN_MEMORY) {
            restrict_to_owner(path)
                .map_err(|e| Error::Database(format!("can't secure the database file: {e}")))?;
        }
        let mut writer = connect(path)?;
        // Before anything that writes, so a file from a newer version is left untouched.
        migrations::migrate(&mut writer, migrations)?;
        writer.pragma_update(None, "foreign_keys", true)?;
        let mode: String =
            writer.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;

        // SQLite answers with another mode for a database that isn't a file.
        let reader = if mode.eq_ignore_ascii_case("wal") {
            let reader = connect(path)?;
            reader.pragma_update(None, "query_only", true)?;
            Some(Mutex::new(reader))
        } else {
            None
        };
        Ok(Self {
            writer: Mutex::new(writer),
            reader,
        })
    }

    /// A number that goes up with every committed write that changed something, by this
    /// `Store` or any other on the same file, and is kept across launches. Compare it with
    /// an earlier value to learn whether anything needs recomputing. A write that turns out
    /// to change nothing (the same feed again, pruning when nothing is old) leaves it alone.
    pub fn change_count(&self) -> Result<u64> {
        self.read(|tx| {
            Ok(tx
                .prepare_cached("SELECT value FROM change_counter")?
                .query_row([], |row| row.get(0))?)
        })
    }

    /// Runs `body` against one consistent snapshot.
    fn read<T>(&self, body: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut conn = lock(self.reader.as_ref().unwrap_or(&self.writer));
        let tx = conn.transaction()?;
        body(&tx)
    }

    /// Runs `body` in a transaction that is committed only if it succeeds.
    fn write<T>(&self, body: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut conn = lock(&self.writer);
        // Taking the write lock up front means `busy_timeout` applies. A transaction that
        // starts by reading and then writes can fail at once instead of waiting.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = tx.total_changes();
        let value = body(&tx)?;
        if tx.total_changes() != before {
            tx.execute("UPDATE change_counter SET value = value + 1", [])?;
        }
        tx.commit()?;
        Ok(value)
    }
}

/// Makes sure nobody but the owner can read the database, before SQLite puts anything in it.
#[cfg(unix)]
fn restrict_to_owner(path: &Path) -> io::Result<()> {
    use std::fs::{self, OpenOptions, Permissions};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    // SQLite would create the file readable by everyone. It accepts an empty one as new.
    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path);
    match created {
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }

    // By path, never by opening the file: closing any handle to it would drop the locks that
    // other connections in this process hold.
    let tighten = |path: &Path| -> io::Result<()> {
        if fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
            fs::set_permissions(path, Permissions::from_mode(0o600))?;
        }
        Ok(())
    };
    tighten(path)?;
    // SQLite copies the main file's mode only when it creates these, so ones left by a crash
    // or in use by another connection keep the old mode.
    for suffix in ["-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match tighten(Path::new(&name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) -> io::Result<()> {
    Ok(())
}

fn connect(path: &Path) -> Result<Connection> {
    // Without `SQLITE_OPEN_URI`, so a path is only ever a path.
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.set_prepared_statement_cache_capacity(64);
    Ok(conn)
}

/// A panic while the lock was held rolled its transaction back, so the connection is still
/// good and other threads can carry on.
fn lock(conn: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    conn.lock().unwrap_or_else(PoisonError::into_inner)
}

fn to_json(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|e| Error::InvalidData(e.to_string()))
}

/// Reads a JSON column. Works from bytes so that text which isn't valid UTF-8 counts as a
/// damaged row, not a failed query.
fn from_json<T: DeserializeOwned>(row: &Row, column: usize, what: &str, id: &str) -> Result<T> {
    let bytes = row
        .get_ref(column)?
        .as_bytes()
        .map_err(|_| damaged(what, id, "it isn't text"))?;
    serde_json::from_slice(bytes).map_err(|e| {
        // Not the error's own message, which can quote the value it stopped at.
        let (kind, line, column) = (e.classify(), e.line(), e.column());
        let why = format!("{kind:?} error in its JSON at line {line}, column {column}");
        damaged(what, id, &why)
    })
}

/// `why` ends up in logs and error messages, so it must never contain stored content.
fn damaged(what: &str, id: &str, why: &str) -> Error {
    Error::Database(format!("the stored {what} {id} is damaged: {why}"))
}

/// For methods that return many rows: drops a damaged one with a warning.
fn skip_damaged<T>(row: Result<T>) -> Option<T> {
    row.inspect_err(|e| log::warn!("skipped a row: {e}")).ok()
}

/// Stored times are whole microseconds, which fit SQLite's integers over jiff's whole range.
fn from_micros(micros: i64, what: &str, id: &str) -> Result<Timestamp> {
    Timestamp::from_microsecond(micros).map_err(|_| damaged(what, id, "a time is out of range"))
}

#[cfg(test)]
mod tests;
