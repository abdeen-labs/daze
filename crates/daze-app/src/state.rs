//! Sync's state, kept in the engine's database.

use std::sync::Arc;

use daze_core::engine::{ChangeSet, Engine};
use daze_core::store::StoreTransaction;
use daze_sync::{State, StateStore};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// The spaces of this crate. `daze-sync` has its own, which all start with `sync.`.
pub(crate) mod space {
    /// Single values: see [`super::key`].
    pub const APP: &str = "app";
    /// The stable key that each calendar on this device last had, by its ID.
    pub const KEYS: &str = "app.keys";
    /// The stable keys of link calendars, by ID.
    pub const FEEDS: &str = "app.feeds";
    /// The titles that more than one iCloud calendar has, here or on another device.
    pub const TITLES: &str = "app.titles";
    /// What was last published for each calendar, by stable key.
    pub const PLANS: &str = "app.plans";
    /// Calendars whose alerts another device changed, by stable key.
    pub const RECHECK: &str = "app.recheck";
}

pub(crate) mod key {
    /// There while this device is in an account. The database's triggers look for it.
    pub const ON: &str = "on";
    /// There until everything that was on this device when it joined has been uploaded.
    pub const JOINING: &str = "joining";
    /// What the last sync found that the user has to know.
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

/// One transaction on the engine's database, as `daze-sync` sees it.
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

/// `None` also if the value makes no sense: everything this crate stores can be found out again.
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
        .map_err(|_| daze_core::Error::Other("a value can't be stored".to_string()))?;
    tx.put_state(space, key, &bytes)
}

pub(crate) fn has(tx: &StoreTransaction, name: &str) -> daze_core::Result<bool> {
    Ok(tx.state(space::APP, name)?.is_some())
}
