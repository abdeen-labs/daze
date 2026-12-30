//! Sync state persistence backed by `daze-core`'s SQLite key-value table.

use std::sync::Arc;

use daze_core::engine::{ChangeSet, Engine};
use daze_core::store::StoreTransaction;
use daze_sync::{State, StateStore};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Key-value namespaces owned by `daze-app` (`daze-sync` uses `sync.*`).
pub(crate) mod space {
    /// Singleton app sync flags: see [`super::key`].
    pub const APP: &str = "app";
    /// Last known stable key per calendar ID.
    pub const KEYS: &str = "app.keys";
    /// Cached stable keys for link calendars, keyed by calendar ID.
    pub const FEEDS: &str = "app.feeds";
    /// iCloud calendar titles observed with duplicates on any device.
    pub const TITLES: &str = "app.titles";
    /// Last published alert fingerprints per stable calendar key.
    pub const PLANS: &str = "app.plans";
    /// Stable keys of calendars whose alerts were modified by another device.
    pub const RECHECK: &str = "app.recheck";
}

pub(crate) mod key {
    /// Present while this device is a sync account member; checked by SQLite triggers.
    pub const ON: &str = "on";
    /// Present during initial join until pre-existing local records have been uploaded.
    pub const JOINING: &str = "joining";
    /// Persisted user-facing sync attention items.
    pub const FINDINGS: &str = "findings";
}

pub(crate) struct EngineState(pub Arc<Engine>);

impl StateStore for EngineState {
    fn transaction(
        &self,
        work: &mut dyn FnMut(&dyn State) -> daze_sync::Result<()>,
    ) -> daze_sync::Result<()> {
        self.0.transaction(|tx| {
            work(&TransactionState(tx))?;
            Ok(((), ChangeSet::default()))
        })
    }
}

/// Adapts a `StoreTransaction` to `daze_sync::State`.
pub(crate) struct TransactionState<'a>(pub &'a StoreTransaction<'a>);

impl State for TransactionState<'_> {
    fn get(&self, space: &str, key: &str) -> daze_sync::Result<Option<Vec<u8>>> {
        Ok(self.0.state(space, key)?)
    }

    fn list(&self, space: &str) -> daze_sync::Result<Vec<(String, Vec<u8>)>> {
        Ok(self.0.states(space)?)
    }

    fn put(&self, space: &str, key: &str, value: &[u8]) -> daze_sync::Result<()> {
        Ok(self.0.put_state(space, key, value)?)
    }

    fn delete(&self, space: &str, key: &str) -> daze_sync::Result<()> {
        Ok(self.0.delete_state(space, key)?)
    }

    fn clear(&self) -> daze_sync::Result<()> {
        Ok(self.0.clear_state()?)
    }
}

/// Reads and deserializes a JSON state entry, returning `None` if missing or malformed
/// (all `daze-app` state can be reconstructed).
pub(crate) fn read<T: DeserializeOwned>(
    tx: &StoreTransaction,
    space: &str,
    key: &str,
) -> daze_core::Result<Option<T>> {
    let bytes = tx.state(space, key)?;
    Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

pub(crate) fn write<T: Serialize>(
    tx: &StoreTransaction,
    space: &str,
    key: &str,
    value: &T,
) -> daze_core::Result<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| daze_core::Error::Other("failed to serialize sync state value".to_string()))?;
    tx.put_state(space, key, &bytes)
}

pub(crate) fn has(tx: &StoreTransaction, name: &str) -> daze_core::Result<bool> {
    Ok(tx.state(space::APP, name)?.is_some())
}
