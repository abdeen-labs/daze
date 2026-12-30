//! What goes into the platform's secret storage, and nowhere else.
//!
//! | Item | Holds | Who reads it | Keychain accessibility |
//! | --- | --- | --- | --- |
//! | [`ACCOUNT_SECRET`] | account key, this device's private keys, both roster pins | the app | after first unlock, this device only |
//! | [`ALERT_KEYS_SECRET`] | the alert key, and for a day after a rotation the one before, with the time it was replaced | the app **and the iPhone's notification extension** | after first unlock, this device only, in a Keychain group both share |
//! | [`SETUP_SECRET`] | an account being created, or the keys of a device being recovered | the app | after first unlock, this device only |
//! | [`REMOVAL_SECRET`] | a removal under way, with the new recovery key if it needs one | the app | after first unlock, this device only |
//!
//! All of them have to be readable after the first unlock, because the app works in the
//! background and the extension on a locked phone. None may sync through iCloud or be restored
//! to another device: a copy of the device keys would be a second device that nobody approved.
//!
//! The account item is one value on purpose. The key and the pins only make sense together, and
//! one Keychain item is replaced whole or not at all.

use daze_core::platform::SecretStore;
use daze_crypto::{AccountId, AccountKey, AlertKey, DeviceId, DeviceKeys, RosterPin};
use zeroize::Zeroizing;

use crate::{Error, Result};

pub const ACCOUNT_SECRET: &str = "sync-account";
pub const ALERT_KEYS_SECRET: &str = "sync-alert-keys";
pub const SETUP_SECRET: &str = "sync-setup";
pub const REMOVAL_SECRET: &str = "sync-removal";

const VERSION: u8 = 1;

/// A version byte, then fields that are each preceded by their length.
struct Writer(Zeroizing<Vec<u8>>);

impl Writer {
    fn new() -> Self {
        // Large enough for every item, so that growing doesn't leave copies behind.
        let mut out = Zeroizing::new(Vec::with_capacity(16 * 1024));
        out.push(VERSION);
        Self(out)
    }

    fn field(mut self, value: &[u8]) -> Self {
        self.0.extend((value.len() as u32).to_be_bytes());
        self.0.extend(value);
        self
    }

    fn save(self, store: &dyn SecretStore, name: &str) -> Result<()> {
        Ok(store.set(name, &self.0)?)
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self> {
        match bytes.split_first() {
            Some((&VERSION, rest)) => Ok(Self(rest)),
            Some(_) => Err(Error::NeedsUpdate),
            None => Err(Error::Damaged),
        }
    }

    fn field(&mut self) -> Result<&'a [u8]> {
        let (len, rest) = self.0.split_first_chunk().ok_or(Error::Damaged)?;
        let len = u32::from_be_bytes(*len) as usize;
        let (value, rest) = rest.split_at_checked(len).ok_or(Error::Damaged)?;
        self.0 = rest;
        Ok(value)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.field()?.try_into().map_err(|_| Error::Damaged)
    }

    fn generation(&mut self) -> Result<u32> {
        self.array().map(u32::from_be_bytes)
    }

    fn pin(&mut self) -> Result<RosterPin> {
        RosterPin::from_bytes(self.field()?).map_err(|_| Error::Damaged)
    }

    fn devices(&mut self) -> Result<Vec<DeviceId>> {
        let (ids, rest) = self.field()?.as_chunks::<16>();
        if !rest.is_empty() {
            return Err(Error::Damaged);
        }
        Ok(ids.iter().map(|id| DeviceId::from_bytes(*id)).collect())
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn load(store: &dyn SecretStore, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
    Ok(store.get(name)?.map(Zeroizing::new))
}

/// Who this device is, and what it trusts.
pub(crate) struct Identity {
    pub key: AccountKey,
    pub device: DeviceKeys,
    /// The last roster this device accepted. Moves with every longer one that verifies.
    pub sync_pin: RosterPin,
    /// The last roster whose devices the user confirmed on this device: see [`crate::suspects`].
    pub reviewed_pin: RosterPin,
    /// They never did. `reviewed_pin` then only says where this device's own knowledge begins.
    pub never_reviewed: bool,
}

impl Identity {
    pub fn load(store: &dyn SecretStore) -> Result<Option<Self>> {
        let Some(bytes) = load(store, ACCOUNT_SECRET)? else {
            return Ok(None);
        };
        let mut reader = Reader::new(&bytes)?;
        let account = AccountId::from_bytes(reader.array()?);
        let generation = reader.generation()?;
        let key = AccountKey::from_parts(account, generation, reader.field()?);
        Ok(Some(Self {
            key: key.map_err(|_| Error::Damaged)?,
            device: DeviceKeys::from_bytes(reader.field()?).map_err(|_| Error::Damaged)?,
            sync_pin: reader.pin()?,
            reviewed_pin: reader.pin()?,
            never_reviewed: reader.array()? != [0],
        }))
    }

    pub fn save(&self, store: &dyn SecretStore) -> Result<()> {
        Writer::new()
            .field(self.key.account_id().as_bytes())
            .field(&self.key.generation().to_be_bytes())
            .field(self.key.expose_bytes())
            .field(&self.device.expose_bytes()[..])
            .field(&self.sync_pin.to_bytes())
            .field(&self.reviewed_pin.to_bytes())
            .field(&[u8::from(self.never_reviewed)])
            .save(store, ACCOUNT_SECRET)
    }
}

/// How long after a rotation the former alert key still opens anything. An iPhone that was off
/// gets its alerts when it comes back; past this, such an old one reads “Upcoming event”.
const FORMER_KEY_SECONDS: i64 = 24 * 60 * 60;
/// How far this device's clock may be behind the server's.
const CLOCK_TOLERANCE_SECONDS: i64 = 5 * 60;

/// The alert key from before a rotation. The server still sends the old form of an alert that
/// was due when the key was replaced. But the device that was removed knows this key too, so it
/// is good for nothing else, and not for long.
pub(crate) struct FormerAlertKey {
    key: AlertKey,
    /// Unix seconds, as this device heard of it, which is never before it happened.
    replaced_at: i64,
}

impl FormerAlertKey {
    pub fn replaced(key: AlertKey, now: i64) -> Self {
        Self {
            key,
            replaced_at: now,
        }
    }

    fn is_over(&self, now: i64) -> bool {
        now > self.replaced_at + FORMER_KEY_SECONDS
    }
}

/// What the notification extension has. It must be able to tell from this item alone whether
/// the former key still counts.
pub(crate) struct AlertKeys {
    current: AlertKey,
    former: Option<FormerAlertKey>,
}

impl AlertKeys {
    pub fn load(store: &dyn SecretStore) -> Result<Option<Self>> {
        let Some(bytes) = load(store, ALERT_KEYS_SECRET)? else {
            return Ok(None);
        };
        let mut reader = Reader::new(&bytes)?;
        let account = AccountId::from_bytes(reader.array()?);
        let key = |reader: &mut Reader| {
            let generation = reader.generation()?;
            AlertKey::from_parts(account, generation, reader.field()?).map_err(|_| Error::Damaged)
        };
        let current = key(&mut reader)?;
        let former = if reader.is_empty() {
            None
        } else {
            Some(FormerAlertKey {
                key: key(&mut reader)?,
                replaced_at: i64::from_be_bytes(reader.array()?),
            })
        };
        Ok(Some(Self { current, former }))
    }

    pub fn save(
        store: &dyn SecretStore,
        key: &AccountKey,
        former: Option<&FormerAlertKey>,
    ) -> Result<()> {
        let current = key.alert_key();
        let mut out = Writer::new()
            .field(key.account_id().as_bytes())
            .field(&current.generation().to_be_bytes())
            .field(current.expose_bytes());
        if let Some(FormerAlertKey { key, replaced_at }) = former {
            out = out
                .field(&key.generation().to_be_bytes())
                .field(key.expose_bytes())
                .field(&replaced_at.to_be_bytes());
        }
        out.save(store, ALERT_KEYS_SECRET)
    }

    /// The key for an alert that was encrypted under `generation` and due at `send_at`.
    pub fn find(&self, generation: u32, send_at: i64, now: i64) -> Option<&AlertKey> {
        if self.current.generation() == generation {
            return Some(&self.current);
        }
        let former = self.former.as_ref()?;
        // Everything due later was published again under the new key.
        let was_due = send_at <= former.replaced_at + CLOCK_TOLERANCE_SECONDS;
        (former.key.generation() == generation && was_due && !former.is_over(now))
            .then_some(&former.key)
    }

    /// Deletes the former key once its time is over.
    pub fn forget_former(store: &dyn SecretStore, key: &AccountKey, now: i64) -> Result<()> {
        let keys = Self::load(store)?;
        if keys
            .and_then(|keys| keys.former)
            .is_some_and(|former| former.is_over(now))
        {
            Self::save(store, key, None)?;
        }
        Ok(())
    }
}

/// What was begun and has to be finished or given up, before there is an [`Identity`].
pub(crate) enum Setup {
    /// The request may have reached the server.
    Create {
        identity: Identity,
        /// `POST /v1/accounts`, with the invite code.
        request: Zeroizing<Vec<u8>>,
        name: String,
    },
    /// The server may know this device already, so another attempt must be the same device.
    Recover { device: DeviceKeys },
}

const CREATE: &[u8] = b"create";
const RECOVER: &[u8] = b"recover";

impl Setup {
    pub fn load(store: &dyn SecretStore) -> Result<Option<Self>> {
        let Some(bytes) = load(store, SETUP_SECRET)? else {
            return Ok(None);
        };
        let mut reader = Reader::new(&bytes)?;
        let kind = reader.field()?;
        let device = DeviceKeys::from_bytes(reader.field()?).map_err(|_| Error::Damaged)?;
        if kind == RECOVER {
            return Ok(Some(Self::Recover { device }));
        }
        let account = AccountId::from_bytes(reader.array()?);
        let generation = reader.generation()?;
        let key = AccountKey::from_parts(account, generation, reader.field()?);
        let pin = reader.pin()?;
        Ok(Some(Self::Create {
            identity: Identity {
                key: key.map_err(|_| Error::Damaged)?,
                device,
                sync_pin: pin,
                reviewed_pin: pin,
                never_reviewed: false,
            },
            request: Zeroizing::new(reader.field()?.to_vec()),
            name: String::from_utf8(reader.field()?.to_vec()).map_err(|_| Error::Damaged)?,
        }))
    }

    pub fn save(&self, store: &dyn SecretStore) -> Result<()> {
        match self {
            Self::Create {
                identity,
                request,
                name,
            } => Writer::new()
                .field(CREATE)
                .field(&identity.device.expose_bytes()[..])
                .field(identity.key.account_id().as_bytes())
                .field(&identity.key.generation().to_be_bytes())
                .field(identity.key.expose_bytes())
                .field(&identity.sync_pin.to_bytes())
                .field(request)
                .field(name.as_bytes()),
            Self::Recover { device } => Writer::new()
                .field(RECOVER)
                .field(&device.expose_bytes()[..]),
        }
        .save(store, SETUP_SECRET)
    }
}

/// A removal the user confirmed, until it is done.
pub(crate) struct PendingRemoval {
    pub remove: Vec<DeviceId>,
    /// The devices the user agreed to keep. If the list turns out to be another one, they have
    /// to be asked again.
    pub keep: Vec<DeviceId>,
    /// The login key of the recovery key that was in force when they agreed. It is public.
    pub recovery_shown: [u8; 32],
    /// In text form. It is also here so that another attempt uses the key the user wrote down.
    pub recovery_key: Option<Zeroizing<String>>,
    /// The roster in the last commit that was sent, to recognize it if the answer was lost.
    pub committed: Option<RosterPin>,
    /// The user agreed to write over a device list that this device can't trust.
    pub repair: bool,
    /// The devices that only the server listed, which the user knows will be locked out.
    pub unlisted: Vec<DeviceId>,
    /// The generation of the account key when they agreed. A removal of nobody is about that key,
    /// and can't be done before there is another.
    pub generation: u32,
}

impl PendingRemoval {
    pub fn load(store: &dyn SecretStore) -> Result<Option<Self>> {
        let Some(bytes) = load(store, REMOVAL_SECRET)? else {
            return Ok(None);
        };
        let mut reader = Reader::new(&bytes)?;
        let remove = reader.devices()?;
        let keep = reader.devices()?;
        let recovery_shown = reader.array()?;
        let recovery_key = std::str::from_utf8(reader.field()?).map_err(|_| Error::Damaged)?;
        let committed = reader.field()?;
        let repair = reader.array()? != [0];
        let unlisted = reader.devices()?;
        let generation = reader.generation()?;
        Ok(Some(Self {
            remove,
            keep,
            recovery_shown,
            recovery_key: (!recovery_key.is_empty())
                .then(|| Zeroizing::new(recovery_key.to_owned())),
            committed: if committed.is_empty() {
                None
            } else {
                Some(RosterPin::from_bytes(committed).map_err(|_| Error::Damaged)?)
            },
            repair,
            unlisted,
            generation,
        }))
    }

    pub fn save(&self, store: &dyn SecretStore) -> Result<()> {
        let ids = |devices: &[DeviceId]| -> Vec<u8> {
            devices.iter().flat_map(|id| *id.as_bytes()).collect()
        };
        let committed = self.committed.map(RosterPin::to_bytes);
        Writer::new()
            .field(&ids(&self.remove))
            .field(&ids(&self.keep))
            .field(&self.recovery_shown)
            .field(self.recovery_key.as_ref().map_or(&[], |key| key.as_bytes()))
            .field(committed.as_ref().map_or(&[], |pin| &pin[..]))
            .field(&[u8::from(self.repair)])
            .field(&ids(&self.unlisted))
            .field(&self.generation.to_be_bytes())
            .save(store, REMOVAL_SECRET)
    }
}
