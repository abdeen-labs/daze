//! Where this crate keeps what must survive a restart and isn't secret.
//!
//! The app backs this with its own database, in one table with the columns `space`, `key` and
//! `value` and a primary key over the first two. It holds the user's rules and local events in
//! the clear, just as the rest of that database does, but no key or token. The device list is
//! encrypted, because it contains a secret that belongs to the recovery key.
//!
//! The app's transaction is the only lock. This crate has none of its own around state, so the
//! two can't wait for each other, and the app can store a change and queue it for sync in one
//! transaction, by passing a [`State`] over that transaction to functions such as
//! [`crate::records::put`].

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Error, Result};

/// Key-value pairs in named spaces, as seen from within a transaction. Failures are
/// [`Error::State`].
pub trait State {
    fn get(&self, space: &str, key: &str) -> Result<Option<Vec<u8>>>;
    /// Everything in a space, in order of key (by bytes).
    fn list(&self, space: &str) -> Result<Vec<(String, Vec<u8>)>>;
    fn put(&self, space: &str, key: &str, value: &[u8]) -> Result<()>;
    /// Removing a key that isn't there succeeds.
    fn delete(&self, space: &str, key: &str) -> Result<()>;
    /// Removes everything in every space.
    fn clear(&self) -> Result<()>;
}

/// Opens transactions on the app's database.
pub trait StateStore: Send + Sync {
    /// Runs `work` in one transaction: with nobody else's changes in between, and rolled back
    /// if it fails. The changes must be on disk when this returns.
    fn transaction(&self, work: &mut dyn FnMut(&dyn State) -> Result<()>) -> Result<()>;
}

impl dyn StateStore + '_ {
    /// The same for work that returns something.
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

/// State that disappears with the process. For tests and previews.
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

/// The spaces this crate uses.
pub(crate) mod space {
    /// Single values: see [`super::meta`].
    pub const META: &str = "sync.meta";
    pub const RECORDS: &str = "sync.records";
    /// Records with a change to upload. The value is its place in the order they were made.
    pub const OUTBOX: &str = "sync.outbox";
    /// Records with a change that the app hasn't taken over yet.
    pub const INBOX: &str = "sync.inbox";
    /// Everything else to do on the server, in order.
    pub const QUEUE: &str = "sync.queue";
    /// This device's copy of each alert set.
    pub const ALERT_SETS: &str = "sync.alert_sets";
    /// Calendars whose alerts have to be published again.
    pub const UNPUBLISHED: &str = "sync.unpublished";
    /// Alerts that were delivered or dismissed.
    pub const HANDLED: &str = "sync.handled";
    /// Earlier IDs of alerts, from before a rotation.
    pub const OLD_IDS: &str = "sync.old_ids";
}

pub(crate) mod meta {
    /// Followed by the generation of the account key that encrypts it.
    pub const ROSTER: &str = "roster.";
    pub const ROSTER_ALARM: &str = "roster_alarm";
    pub const CURSOR: &str = "cursor";
    /// The number of the last local change.
    pub const COUNTER: &str = "counter";
    /// There if the app hasn't been told yet that the account key was replaced.
    pub const KEY_CHANGED: &str = "key_changed";
    pub const DEVICE_NAME: &str = "device_name";
    /// IDs of the devices the user was shown.
    pub const REVIEWED: &str = "reviewed_devices";
    /// Names of devices that a repair of the device list left out, until the user was told.
    pub const DROPPED: &str = "dropped_devices";
    /// Recovery keys, by their public login keys, that a device outside the list may know.
    pub const EXPOSED: &str = "exposed_recovery_keys";
}

/// Values as JSON.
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

    /// The next of a sequence that only goes up, also if this database was lost: it is never
    /// behind the clock, in milliseconds.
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
