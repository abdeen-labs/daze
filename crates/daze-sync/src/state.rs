//! Persistent non-secret sync state storage abstraction.
//!
//! Backed by a single host database table `(space, key, value)` with primary key `(space, key)`.
//! Stores rules and local events in plaintext alongside the host database, but never stores
//! keys or tokens; the cached device roster is stored encrypted because it embeds recovery
//! recipient metadata.
//!
//! Synchronization relies exclusively on the host's database transaction (this crate holds no
//! separate state lock), preventing lock-order deadlocks and allowing host apps to commit local
//! mutations and [`crate::records::put`] atomically in one transaction.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Error, Result};

/// Transactional key-value store partitioned by namespace; errors map to [`Error::State`].
pub trait State {
    fn get(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>>;
    /// Returns all entries in `space`, ordered lexicographically by key bytes.
    fn list(&self, space: &str) -> Result<Vec<(String, Vec<u8>)>>;
    fn put(&self, space: &str, key: &str, value: &[u8]) -> Result<()>;
    /// Deletes `key`; succeeds if absent.
    fn delete(&self, space: &str, key: &str) -> Result<()>;
    /// Deletes all entries across all namespaces.
    fn clear(&self) -> Result<()>;
}

/// Host database transaction factory.
pub trait StateStore: Send + Sync {
    /// Executes `work` inside a durable atomic transaction, rolling back on error.
    fn transaction(&self, work: &mut dyn FnMut(&dyn State) -> Result<()>) -> Result<()>;
}

impl dyn StateStore + '_ {
    /// Runs `work` inside a transaction and returns its value.
    pub(crate) fn within<T>(&self, work: impl FnOnce(&dyn State) -> Result<T>) -> Result<T> {
        let mut work = Some(work);
        let mut out = None;
        self.transaction(&mut |state| {
            let work = work.take().ok_or(Error::Damaged)?;
            out = Some(work(state)?);
            Ok(())
        })?;
        out.ok_or(Error::Damaged)
    }
}

type Values = BTreeMap<(String, String), Vec<u8>>;

/// In-memory [`StateStore`] for tests and previews.
#[derive(Default)]
pub struct MemoryStateStore(Mutex<Values>);

struct MemoryState(RefCell<Values>);

impl StateStore for MemoryStateStore {
    fn transaction(&self, work: &mut dyn FnMut(&dyn State) -> Result<()>) -> Result<()> {
        let mut values = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let state = MemoryState(RefCell::new(values.clone()));
        work(&state)?;
        *values = state.0.into_inner();
        Ok(())
    }
}

impl State for MemoryState {
    fn get(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>> {
        let id = (space.to_owned(), key.to_owned());
        Ok(self.0.borrow().get(&id).cloned())
    }

    fn list(&self, space: &str) -> Result<Vec<(String, Vec<u8>)>> {
        let first = (space.to_owned(), String::new());
        Ok(self
            .0
            .borrow()
            .range(first..)
            .take_while(|((in_space, _), _)| in_space == space)
            .map(|((_, key), value)| (key.clone(), value.clone()))
            .collect())
    }

    fn put(&self, space: &str, key: &str, value: &[u8]) -> Result<()> {
        let id = (space.to_owned(), key.to_owned());
        self.0.borrow_mut().insert(id, value.to_vec());
        Ok(())
    }

    fn delete(&self, space: &str, key: &str) -> Result<()> {
        let id = (space.to_owned(), key.to_owned());
        self.0.borrow_mut().remove(&id);
        Ok(())
    }

    fn clear(&self) -> Result<()> {
        self.0.borrow_mut().clear();
        Ok(())
    }
}

/// Key-value namespaces owned by `daze-sync`.
pub(crate) mod space {
    /// Singleton metadata keys: see [`super::meta`].
    pub const META: &str = "sync.meta";
    pub const RECORDS: &str = "sync.records";
    /// Pending local edits ordered by monotonic sequence number.
    pub const OUTBOX: &str = "sync.outbox";
    /// Pending remote edits awaiting host ingestion.
    pub const INBOX: &str = "sync.inbox";
    /// FIFO queue of pending server mutations (dismissals and snoozes).
    pub const QUEUE: &str = "sync.queue";
    /// Cached server alert sets per stable calendar key.
    pub const ALERT_SETS: &str = "sync.alert_sets";
    /// Stable keys of calendars needing alert re-publication.
    pub const UNPUBLISHED: &str = "sync.unpublished";
    /// Delivered and dismissed alert tracking entries.
    pub const HANDLED: &str = "sync.handled";
    /// Pre-rotation alert ID aliases mapped to current IDs.
    pub const OLD_IDS: &str = "sync.old_ids";
}

pub(crate) mod meta {
    /// Prefix followed by account key generation for cached encrypted rosters.
    pub const ROSTER: &str = "roster.";
    pub const ROSTER_ALARM: &str = "roster_alarm";
    pub const CURSOR: &str = "cursor";
    /// Monotonic local sequence counter.
    pub const COUNTER: &str = "counter";
    /// Flag set when the account key rotated until reported to the host.
    pub const KEY_CHANGED: &str = "key_changed";
    pub const DEVICE_NAME: &str = "device_name";
    /// Device IDs present in the last user-reviewed device list.
    pub const REVIEWED: &str = "reviewed_devices";
    /// Names of devices dropped by a roster repair, cleared once reviewed.
    pub const DROPPED: &str = "dropped_devices";
    /// Exposed `(device_id, recovery_login_key)` pairs from unlisted server devices.
    pub const EXPOSED: &str = "exposed_recovery_keys";
}

/// JSON-serialized state helpers.
impl dyn State + '_ {
    pub(crate) fn read<T: DeserializeOwned>(&self, space: &str, key: &str) -> Result<Option<T>> {
        self.get(space, key)?.map(|bytes| parse(&bytes)).transpose()
    }

    pub(crate) fn read_all<T: DeserializeOwned>(&self, space: &str) -> Result<Vec<(String, T)>> {
        self.list(space)?
            .into_iter()
            .map(|(key, bytes)| Ok((key, parse(&bytes)?)))
            .collect()
    }

    pub(crate) fn write<T: Serialize + ?Sized>(
        &self,
        space: &str,
        key: &str,
        value: &T,
    ) -> Result<()> {
        let bytes = serde_json::to_vec(value).map_err(|_| Error::Damaged)?;
        self.put(space, key, &bytes)
    }

    /// Returns a strictly increasing counter floored at `now * 1000` (milliseconds) so
    /// sequence numbers remain monotonic even if the local database is recreated.
    pub(crate) fn next_number(&self, now: i64) -> Result<u64> {
        let last: u64 = self.read(space::META, meta::COUNTER)?.unwrap_or_default();
        let floor = u64::try_from(now).unwrap_or_default().saturating_mul(1000);
        let next = last.saturating_add(1).max(floor);
        self.write(space::META, meta::COUNTER, &next)?;
        Ok(next)
    }
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|_| Error::Damaged)
}
