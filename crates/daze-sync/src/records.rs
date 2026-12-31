//! Local record storage, outbox/inbox queues, and three-way conflict merging.
//!
//! Each record tracks a *base* (last agreed server state), an optional pending *local*
//! mutation, and an optional unapplied *remote* mutation. When both exist, three-way merging
//! against `base` distinguishes concurrent edits from stale values.
//!
//! # Exactly-once delivery across lost responses
//!
//! Outbox entries persist their exact ciphertext prior to upload so retries send identical
//! bytes that the server deduplicates.
//!
//! If a response is lost and another device writes on top before retry, the server returns
//! `Stale`. Each record envelope embeds a per-device write counter map (`w`), allowing the
//! sender to detect whether its write was incorporated into the newer remote version and
//! avoid re-merging it on top of newer changes.
//!
//! Tombstones carry no envelope; if a remote deletion raced a lost write, the write is
//! treated as unapplied so the edit wins over deletion (avoiding data loss).
//!
//! # Damaged records
//!
//! Any account member can write an authenticated record whose body violates its schema or
//! key invariant. Such records stay stored untouched, fail [`get`] and [`RecordChange::decode`]
//! with [`Error::Damaged`], and are skipped by [`list`]. [`merge_fields`] discards damaged
//! remote bodies and [`put`] replaces them cleanly on the next edit or deletion.
//!
//! # Transactionality
//!
//! All functions accept a transactional [`State`] view so host apps can commit local table
//! writes and [`put`] calls atomically in one transaction.

use std::collections::BTreeMap;

use daze_crypto::RecordKind;
use daze_proto::{Blob, MAX_SEALED_RECORD_LEN, SEAL_OVERHEAD};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::kinds::{self, SyncRecord};
use crate::state::{State, space};
use crate::{Error, Result};

/// Reserved byte overhead for the envelope and per-device write counters (>50 devices).
const ENVELOPE_ROOM: usize = 4096;

/// Incoming or merged record change ready to apply to the host database.
#[derive(Clone, PartialEq)]
pub struct RecordChange {
    pub kind: RecordKind,
    pub key: String,
    /// `None` for a deletion.
    pub body: Option<Value>,
}

impl RecordChange {
    /// Decodes the record body, or returns `Ok(None)` for a deletion. Callers should skip
    /// [`Error::NeedsUpdate`] and [`Error::Damaged`] without aborting other changes.
    pub fn decode<T: SyncRecord>(&self) -> Result<Option<T>> {
        let body = self.body.as_ref();
        body.map(|body| decode(&self.key, body)).transpose()
    }
}

pub(crate) fn decode<T: SyncRecord>(key: &str, body: &Value) -> Result<T> {
    let record = T::decode(body)?;
    if record.key() != key {
        return Err(Error::Damaged);
    }
    Ok(record)
}

/// Redacts `key` and `body` to keep user data out of logs.
impl std::fmt::Debug for RecordChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RecordChange(kind {})", self.kind.0)
    }
}

/// Three-way merge inputs (`None` represents absence/deletion).
pub struct Conflict<'a> {
    pub kind: RecordKind,
    pub key: &'a str,
    /// Common ancestor state.
    pub base: Option<&'a Value>,
    pub local: Option<&'a Value>,
    pub remote: Option<&'a Value>,
}

/// Deterministic merge function for [`Conflict`]s. Must be device-independent so all
/// clients converge.
pub type Merge<'a> = &'a (dyn Fn(&Conflict) -> Option<Value> + Sync);

/// Field-level three-way merge for [`crate::kinds`] records: keeps non-overlapping field
/// edits from both sides, prefers local on same-field collisions (since it uploads later),
/// prefers edits over deletions, and ignores malformed remote bodies.
pub fn merge_fields(conflict: &Conflict) -> Option<Value> {
    let Conflict {
        kind,
        key,
        base,
        local,
        remote,
    } = *conflict;
    if local == base {
        return remote.cloned();
    }
    if remote == base {
        return local.cloned();
    }
    if remote.is_some_and(|body| kinds::is_damaged(kind, key, body)) {
        return local.cloned();
    }
    let (Some(Value::Object(local)), Some(Value::Object(remote))) = (local, remote) else {
        return local.or(remote).cloned();
    };
    let base = base.and_then(Value::as_object);
    let mut merged = Map::new();
    for name in local.keys().chain(remote.keys()) {
        let (ours, theirs) = (local.get(name), remote.get(name));
        let before = base.and_then(|base| base.get(name));
        let value = if ours == before { theirs } else { ours };
        if let Some(value) = value {
            merged.insert(name.clone(), value.clone());
        }
    }
    Some(Value::Object(merged))
}

/// Queues a record upsert for upload, preserving unknown fields from any valid prior record.
pub fn put<T: SyncRecord>(state: &dyn State, record: &T) -> Result<()> {
    let mut body = record.encode()?;
    let key = record.key();
    let entry = Entry::load(state, T::KIND, &key)?;
    if let Some(Value::Object(stored)) = entry.present() {
        if stored["v"].as_u64().unwrap_or_default() > T::VERSION {
            return Err(Error::NeedsUpdate);
        }
        // Only carry forward unknown fields when the existing record itself is well-formed.
        let is_sound = decode::<T>(&key, entry.present().unwrap_or(&Value::Null)).is_ok();
        if let Value::Object(fields) = &mut body
            && is_sound
        {
            for (name, value) in stored {
                fields.entry(name.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    entry.change(state, Some(body))
}

/// Queues a record deletion across devices.
pub fn delete<T: SyncRecord>(state: &dyn State, key: &str) -> Result<()> {
    Entry::load(state, T::KIND, key)?.change(state, None)
}

/// Reads the current local view of a record (including unuploaded local edits).
pub fn get<T: SyncRecord>(state: &dyn State, key: &str) -> Result<Option<T>> {
    let entry = Entry::load(state, T::KIND, key)?;
    let body = entry.present();
    body.map(|body| decode(key, body)).transpose()
}

/// Lists all readable records of kind `T`, skipping newer-version and damaged records
/// so one bad entry cannot hide the rest.
pub fn list<T: SyncRecord>(state: &dyn State) -> Result<Vec<T>> {
    let mut records = Vec::new();
    for (_, entry) in state.read_all::<Entry>(space::RECORDS)? {
        if entry.kind == T::KIND.0
            && let Some(body) = entry.present()
        {
            match decode::<T>(&entry.key, body) {
                Err(Error::NeedsUpdate) => {}
                Err(Error::Damaged) => log::warn!("skipping damaged record of kind {}", entry.kind),
                record => records.push(record?),
            }
        }
    }
    Ok(records)
}

/// Merges all pending inbox records with local state and passes net changes to `write`.
/// Invoke inside the same database transaction as `write` for atomicity. Returns the
/// number of emitted changes.
pub fn receive(
    state: &dyn State,
    merge: Merge,
    write: &mut dyn FnMut(&RecordChange) -> Result<()>,
) -> Result<usize> {
    let mut count = 0;
    for (id, _) in state.read_all::<u64>(space::INBOX)? {
        let mut entry: Entry = state.read(space::RECORDS, &id)?.ok_or(Error::Damaged)?;
        let Some(remote) = entry.remote.take() else {
            state.delete(space::INBOX, &id)?;
            continue;
        };
        let kind = RecordKind(entry.kind);
        let before = entry.present().cloned();
        let after = match &entry.local {
            None => remote.body.clone(),
            Some(local) => merge(&Conflict {
                kind,
                key: &entry.key,
                base: entry.base.as_ref(),
                local: local.body.as_ref(),
                remote: remote.body.as_ref(),
            }),
        };
        let local = match entry.local.take() {
            Some(local) if after != remote.body => Some(Local {
                body: after.clone(),
                ..local
            }),
            _ => None,
        };
        entry.base = remote.body;
        entry.version = remote.version;
        entry.writes = remote.writes;
        entry.local = local;
        entry.save(state)?;
        if before != after {
            count += 1;
            write(&RecordChange {
                kind,
                key: entry.key,
                body: after,
            })?;
        }
    }
    Ok(count)
}

/// Per-device last write sequence number, keyed by the first 16 hex chars of the device ID.
pub(crate) type Writes = BTreeMap<String, u64>;

/// Encrypted envelope wrapping the record body and per-device write counters. Its format is
/// covered by the version byte that `daze_crypto` seals into every record.
#[derive(Serialize, Deserialize)]
struct Envelope {
    /// Per-device write sequence numbers incorporated into `d`.
    w: Writes,
    d: Value,
}

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Entry {
    pub kind: u8,
    pub key: String,
    /// Account key generation under which the server version was last observed.
    pub generation: u32,
    /// Server version of `base` (0 if absent on the server).
    pub version: u64,
    pub base: Option<Value>,
    writes: Writes,
    remote: Option<Remote>,
    local: Option<Local>,
    sending: Option<Sending>,
    /// True if the server holds this record in a format newer than this version of Daze reads.
    newer: bool,
}

#[derive(Serialize, Deserialize)]
struct Remote {
    version: u64,
    body: Option<Value>,
    writes: Writes,
}

#[derive(Serialize, Deserialize)]
struct Local {
    /// Monotonic local edit number used to order the outbox and detect superseded edits.
    number: u64,
    body: Option<Value>,
}

/// In-flight upload state retained until acknowledged or superseded.
#[derive(Serialize, Deserialize)]
struct Sending {
    /// Write sequence number embedded in the envelope.
    write: u64,
    /// [`Local::number`] captured by this upload.
    change: u64,
    body: Option<Value>,
    writes: Writes,
    generation: u32,
    base_version: u64,
    sealed: Blob,
}

/// Decrypted record received from the server.
pub(crate) struct Incoming {
    pub generation: u32,
    pub version: u64,
    pub body: Option<Vec<u8>>,
}

/// Short device identifier used as a key in [`Envelope::w`].
pub(crate) fn writer_name(device: daze_crypto::DeviceId) -> String {
    let mut name = device.to_string();
    name.truncate(16);
    name
}

fn entry_id(kind: u8, key: &str) -> String {
    format!("{kind:03}/{key}")
}

impl Entry {
    pub fn load(state: &dyn State, kind: RecordKind, key: &str) -> Result<Self> {
        let entry = state.read(space::RECORDS, &entry_id(kind.0, key))?;
        Ok(entry.unwrap_or_else(|| Self {
            kind: kind.0,
            key: key.to_owned(),
            ..Self::default()
        }))
    }

    pub fn id(&self) -> String {
        entry_id(self.kind, &self.key)
    }

    /// What the app has.
    fn present(&self) -> Option<&Value> {
        match &self.local {
            Some(local) => local.body.as_ref(),
            None => self.base.as_ref(),
        }
    }

    pub fn save(&self, state: &dyn State) -> Result<()> {
        let id = self.id();
        state.write(space::RECORDS, &id, self)?;
        match &self.local {
            Some(local) => state.write(space::OUTBOX, &id, &local.number)?,
            None => state.delete(space::OUTBOX, &id)?,
        }
        match &self.remote {
            Some(remote) => state.write(space::INBOX, &id, &remote.version)?,
            None => state.delete(space::INBOX, &id)?,
        }
        Ok(())
    }

    fn change(mut self, state: &dyn State, body: Option<Value>) -> Result<()> {
        if self.newer {
            return Err(Error::NeedsUpdate);
        }
        if self.present() == body.as_ref() {
            return Ok(());
        }
        let size = body.as_ref().map_or(0, |body| body.to_string().len());
        if size + self.key.len() + ENVELOPE_ROOM + SEAL_OVERHEAD > MAX_SEALED_RECORD_LEN {
            return Err(Error::TooLarge);
        }
        // Clear pending edit if reverted to base and no upload is already in flight.
        self.local = if body == self.base && self.sending.is_none() {
            None
        } else {
            Some(Local {
                number: state.next_number(0)?,
                body,
            })
        };
        self.save(state)
    }

    pub fn can_be_sent(&self) -> bool {
        self.local.is_some() && self.remote.is_none() && !self.newer
    }

    /// Marks this entry as blocked by a newer record format on the server.
    pub fn needs_update(&mut self) {
        self.newer = true;
    }

    pub fn is_newer(&self) -> bool {
        self.newer
    }

    /// Returns true for a local deletion of a record that never existed on the server.
    pub fn is_nothing(&self) -> bool {
        self.sending.is_none() && self.version == 0 && self.present().is_none()
    }

    pub fn drop_change(&mut self) {
        self.local = None;
    }

    /// Returns the cached ciphertext for retrying an in-flight upload under `generation`.
    pub fn prepared(&self, generation: u32) -> Option<(u64, &Blob)> {
        let sending = self.sending.as_ref()?;
        (sending.generation == generation).then_some((sending.base_version, &sending.sealed))
    }

    /// Encodes the pending local edit into an envelope with sequence number `write`,
    /// pruning write counters for devices no longer in `members`.
    pub fn content(
        &self,
        me: &str,
        write: u64,
        members: &[String],
    ) -> Result<(Option<Vec<u8>>, Writes)> {
        let Some(body) = self.local.as_ref().and_then(|local| local.body.as_ref()) else {
            return Ok((None, Writes::new()));
        };
        let mut writes = self.writes.clone();
        writes.retain(|name, _| members.contains(name));
        writes.insert(me.to_owned(), write);
        let envelope = Envelope {
            w: writes.clone(),
            d: body.clone(),
        };
        let bytes = serde_json::to_vec(&envelope).map_err(|_| Error::Damaged)?;
        Ok((Some(bytes), writes))
    }

    pub fn begin(&mut self, write: u64, writes: Writes, generation: u32, sealed: Blob) {
        let Some(local) = &self.local else { return };
        self.sending = Some(Sending {
            write,
            change: local.number,
            body: local.body.clone(),
            writes,
            generation,
            base_version: self.version,
            sealed,
        });
    }

    /// Commits the in-flight upload as the new `base` after server acknowledgment.
    pub fn stored(&mut self) {
        let Some(sent) = self.sending.take() else {
            return;
        };
        if self
            .local
            .as_ref()
            .is_some_and(|local| local.number == sent.change)
        {
            self.local = None;
        }
        self.generation = sent.generation;
        self.version = sent.base_version.saturating_add(1);
        self.base = sent.body;
        self.writes = sent.writes;
    }

    /// Advances `version` past a malformed but authenticated remote record so the next
    /// local upload can overwrite it. **Must only be called for authenticated records** so
    /// the server cannot spoof `version`.
    pub fn senseless(&mut self, version: u64) {
        self.sending = None;
        self.version = version;
        self.writes.clear();
    }

    /// Resets version tracking when the server has no record (not even a tombstone).
    pub fn missing(&mut self) {
        self.sending = None;
        self.version = 0;
        self.writes.clear();
    }

    /// Records an incoming server version. `me` is this device's short writer name.
    pub fn arrived(&mut self, incoming: Incoming, me: &str) {
        let Incoming {
            generation,
            version,
            body,
        } = incoming;
        let highest = self
            .remote
            .as_ref()
            .map_or(self.version, |remote| remote.version.max(self.version));
        // Version regressions are only valid across key rotations (which drop tombstones).
        if generation == self.generation && version <= highest {
            if version < highest {
                log::warn!("ignored stale record version from server");
            }
            return;
        }
        let (body, writes) = match body {
            None => (None, Writes::new()),
            Some(bytes) => match serde_json::from_slice::<Envelope>(&bytes) {
                Ok(envelope) => (Some(envelope.d), envelope.w),
                Err(error) => {
                    log::error!("ignoring record with a malformed envelope: {error}");
                    self.generation = generation;
                    self.newer = false;
                    self.senseless(version);
                    return;
                }
            },
        };
        self.newer = false;
        if let Some(sending) = &self.sending {
            let arrived = writes.get(me).copied().unwrap_or_default();
            if arrived >= sending.write && sending.body.is_some() {
                self.stored();
            } else {
                // In-flight upload is stale against the newer remote version and must be rebuilt.
                self.sending = None;
            }
        }
        self.generation = generation;
        if body == self.base {
            self.version = version;
            self.writes = writes;
            self.remote = None;
        } else {
            self.remote = Some(Remote {
                version,
                body,
                writes,
            });
        }
    }

    /// Marks records absent from a full post-rotation scan as deleted.
    pub fn left_behind(&mut self, generation: u32) {
        if self.generation == generation {
            return;
        }
        self.generation = generation;
        self.newer = false;
        self.missing();
        self.remote = self.base.is_some().then(|| Remote {
            version: 0,
            body: None,
            writes: Writes::new(),
        });
    }
}
