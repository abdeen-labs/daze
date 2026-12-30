//! Encrypted records on this device: what is stored, what is waiting, and how changes meet.
//!
//! For every record this device keeps the *base*, the last content that both the server and the
//! app had. A local change waits beside it until it is uploaded, and a remote one until the app
//! has taken it over. When both are there, they are merged against the base, which tells an
//! edit from something merely older.
//!
//! # Not lost, and not twice
//!
//! A change leaves the outbox only when the server has it. Before it is sent, the encrypted
//! bytes are stored, and every attempt sends the same ones, which the server recognizes.
//!
//! If the answer is lost and another device writes on top before the next attempt, the server
//! can only say that the version is stale. Whether the lost write was carried out matters:
//! merging it again could undo what the other device made of it. So a record's content says
//! which write of each device was the last to go into it. A device that finds its own number
//! there knows that its write is in.
//!
//! A deleted record has no room for that. If someone deleted the record on top of a write whose
//! answer was lost, the write counts as not carried out, and the edit wins over the deletion:
//! bringing something back is the smaller harm.
//!
//! # A record that makes no sense
//!
//! Any device in the account can write one that opens but isn't what its kind says, or that names
//! another key than its own. It is kept as it came and shown to nobody: [`get`] and
//! [`RecordChange::decode`] fail with [`Error::Damaged`], and [`list`] leaves it out. The app
//! keeps what it had. It is never uploaded again as if it were good: [`merge_fields`] takes nothing
//! from it, and [`put`] replaces it whole, which is how an edit or a deletion repairs it.
//!
//! # Within the app's transaction
//!
//! The functions here take a [`State`], a view of the app's database within a transaction. Store
//! a change and call [`put`] in the same one.

use std::collections::BTreeMap;

use daze_crypto::RecordKind;
use daze_proto::{Blob, MAX_SEALED_RECORD_LEN, SEAL_OVERHEAD};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::kinds::{self, SyncRecord};
use crate::state::{State, space};
use crate::{Error, Result};

/// The format of what surrounds a record's body.
const ENVELOPE: u64 = 1;
/// Room for the envelope, with the write numbers of over fifty devices.
const ENVELOPE_ROOM: usize = 4096;

/// A record's content changed on another device, or was merged with a change of this one.
#[derive(Clone, PartialEq)]
pub struct RecordChange {
    pub kind: RecordKind,
    pub key: String,
    /// `None` if it was deleted.
    pub body: Option<Value>,
}

impl RecordChange {
    /// `None` if it was deleted. Skip the change on [`Error::NeedsUpdate`]: it stays stored
    /// here, and this version can't overwrite it. Also on [`Error::Damaged`].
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

/// Leaves out the key and body, which are the user's data.
impl std::fmt::Debug for RecordChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RecordChange(kind {})", self.kind.0)
    }
}

/// Two changes to the same record. `None` stands for a record that doesn't exist.
pub struct Conflict<'a> {
    pub kind: RecordKind,
    pub key: &'a str,
    /// What both sides started from.
    pub base: Option<&'a Value>,
    pub local: Option<&'a Value>,
    pub remote: Option<&'a Value>,
}

/// Decides what becomes of a [`Conflict`]. It has to give the same result for the same input
/// and may not depend on which device it runs on, or two devices may never agree.
pub type Merge<'a> = &'a (dyn Fn(&Conflict) -> Option<Value> + Sync);

/// The merge that suits every kind in [`crate::kinds`]: field by field, each side keeps what
/// only it changed. Where both changed the same field, the local change wins, since it reaches
/// the server later. An edit wins over a deletion. Of a remote change that makes no sense nothing
/// is taken.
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

/// Stores a record for upload. Fields of an existing one that this version doesn't know are
/// kept.
pub fn put<T: SyncRecord>(state: &dyn State, record: &T) -> Result<()> {
    let mut body = record.encode()?;
    let key = record.key();
    let entry = Entry::load(state, T::KIND, &key)?;
    if let Some(Value::Object(stored)) = entry.present() {
        if stored["v"].as_u64().unwrap_or_default() > T::VERSION {
            return Err(Error::NeedsUpdate);
        }
        // Of one that makes no sense, no part can be trusted to.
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

/// Deletes a record, here and on the other devices.
pub fn delete<T: SyncRecord>(state: &dyn State, key: &str) -> Result<()> {
    Entry::load(state, T::KIND, key)?.change(state, None)
}

/// The record as this device has it, with changes that aren't uploaded yet.
pub fn get<T: SyncRecord>(state: &dyn State, key: &str) -> Result<Option<T>> {
    let entry = Entry::load(state, T::KIND, key)?;
    let body = entry.present();
    body.map(|body| decode(key, body)).transpose()
}

/// All records of a kind, except those that only a newer version of Daze can read and those that
/// make no sense. One bad record mustn't hide the others.
pub fn list<T: SyncRecord>(state: &dyn State) -> Result<Vec<T>> {
    let mut records = Vec::new();
    for (_, entry) in state.read_all::<Entry>(space::RECORDS)? {
        if entry.kind == T::KIND.0
            && let Some(body) = entry.present()
        {
            match decode::<T>(&entry.key, body) {
                Err(Error::NeedsUpdate) => {}
                Err(Error::Damaged) => log::warn!("a record of kind {} is damaged", entry.kind),
                record => records.push(record?),
            }
        }
    }
    Ok(records)
}

/// Hands the app every waiting change from other devices, already merged with its own. Call it
/// within the transaction in which `write` stores them: then either both happen or neither.
/// Returns how many there were.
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

/// The number of each device's last write. Devices are named by the first half of their ID.
pub(crate) type Writes = BTreeMap<String, u64>;

/// What is inside a record's encryption, around the body.
#[derive(Serialize, Deserialize)]
struct Envelope {
    v: u64,
    /// The writes that went into this.
    w: Writes,
    d: Value,
}

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Entry {
    pub kind: u8,
    pub key: String,
    /// Of the account key under which the server's version was last seen.
    pub generation: u32,
    /// Of the base. 0 if the server has none.
    pub version: u64,
    pub base: Option<Value>,
    writes: Writes,
    remote: Option<Remote>,
    local: Option<Local>,
    sending: Option<Sending>,
    /// The server has something that only a newer version of Daze can read.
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
    /// Tells this change from a later one, and orders the outbox.
    number: u64,
    body: Option<Value>,
}

/// An upload that was begun and may have arrived.
#[derive(Serialize, Deserialize)]
struct Sending {
    /// Under which the write appears in the content.
    write: u64,
    /// The [`Local::number`] it uploads.
    change: u64,
    body: Option<Value>,
    writes: Writes,
    generation: u32,
    base_version: u64,
    sealed: Blob,
}

/// A record as it comes from the server, opened.
pub(crate) struct Incoming {
    pub generation: u32,
    pub version: u64,
    pub body: Option<Vec<u8>>,
}

/// What this device calls itself in [`Envelope::w`].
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
        // Back to what the server has, unless something else is already on its way there.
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

    /// A newer version of Daze wrote what the server has.
    pub fn needs_update(&mut self) {
        self.newer = true;
    }

    pub fn is_newer(&self) -> bool {
        self.newer
    }

    /// A deletion of something the server never had.
    pub fn is_nothing(&self) -> bool {
        self.sending.is_none() && self.version == 0 && self.present().is_none()
    }

    pub fn drop_change(&mut self) {
        self.local = None;
    }

    /// The upload to repeat, or `None` if a new one has to be made.
    pub fn prepared(&self, generation: u32) -> Option<(u64, &Blob)> {
        let sending = self.sending.as_ref()?;
        (sending.generation == generation).then_some((sending.base_version, &sending.sealed))
    }

    /// The content to seal for the present change, with `write` as its number. `members` are the
    /// devices still in the account; the others' numbers are dropped.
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
            v: ENVELOPE,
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

    /// The upload that was begun is on the server.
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

    /// A device of this account wrote something under this version that makes no sense, so there is
    /// nothing to merge with. The present change goes on top of it. **Only for what is authentic**:
    /// the version is then as the writer sealed it, and not whatever the server says.
    pub fn senseless(&mut self, version: u64) {
        self.sending = None;
        self.version = version;
        self.writes.clear();
    }

    /// The server has no such record, not even a deleted one.
    pub fn missing(&mut self) {
        self.sending = None;
        self.version = 0;
        self.writes.clear();
    }

    /// Takes note of what the server has. `me` is this device's name.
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
        // Going back is only possible across a rotation, which forgets deleted records.
        if generation == self.generation && version <= highest {
            if version < highest {
                log::warn!("the server sent an old version of a record");
            }
            return;
        }
        let (body, writes) = match body {
            None => (None, Writes::new()),
            Some(bytes) => match serde_json::from_slice::<Envelope>(&bytes) {
                Ok(envelope) if envelope.v <= ENVELOPE => (Some(envelope.d), envelope.w),
                _ => {
                    // The version isn't noted, so that a newer Daze that reads everything
                    // again accepts it.
                    self.newer = true;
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
                // It can't be carried out anymore, since its base isn't the latest.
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

    /// After a rotation, everything that still exists was seen under the new key. What wasn't is
    /// deleted.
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
