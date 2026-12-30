//! Keychain-only secret items and binary framing.
//!
//! | Item | Contents | Readers | Keychain accessibility |
//! | --- | --- | --- | --- |
//! | [`ACCOUNT_SECRET`] | account key, device private keys, both roster pins | main app | after first unlock, this device only |
//! | [`ALERT_KEYS_SECRET`] | current alert key, plus previous alert key and replacement timestamp for 24h post-rotation | main app **and iOS notification extension** | after first unlock, this device only, shared Keychain access group |
//! | [`SETUP_SECRET`] | in-flight account creation request or recovery device keys | main app | after first unlock, this device only |
//! | [`REMOVAL_SECRET`] | confirmed in-flight removal state and optional new recovery key | main app | after first unlock, this device only |
//!
//! All items require `AfterFirstUnlockThisDeviceOnly` so background sync and the locked-screen
//! notification extension can read them while preventing iCloud Keychain sync or backup restores
//! (cloning device private keys would create an unauthorized duplicate device).
//!
//! [`ACCOUNT_SECRET`] bundles the account key and roster pins into one atomic item so they
//! can never be updated out of sync.

use daze_core::platform::SecretStore;
use daze_crypto::{AccountId, AccountKey, AlertKey, DeviceId, DeviceKeys, RosterPin};
use zeroize::Zeroizing;

use crate::{Error, Result};

pub const ACCOUNT_SECRET: &str = "sync-account";
pub const ALERT_KEYS_SECRET: &str = "sync-alert-keys";
pub const SETUP_SECRET: &str = "sync-setup";
pub const REMOVAL_SECRET: &str = "sync-removal";

const VERSION: u8 = 1;

/// Length-prefixed binary encoder preceded by a version byte.
struct Writer(Zeroizing<Vec<u8>>);

impl Writer {
    fn new() -> Self {
        // Pre-allocate above max item size so reallocation never leaves unzeroized copies.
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

/// Device identity, account key, and trusted roster pins.
pub(crate) struct Identity {
    pub key: AccountKey,
    pub device: DeviceKeys,
    /// Head of the latest verified roster; advances monotonically on valid updates.
    pub sync_pin: RosterPin,
    /// Head of the latest roster explicitly confirmed by the user on this device; see [`crate::suspects`].
    pub reviewed_pin: RosterPin,
    /// True if the user has never explicitly confirmed the device list on this device;
    /// `reviewed_pin` then marks only where this device's local history starts.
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

/// Grace window during which a rotated-out alert key can still decrypt in-flight pushes
/// (e.g., for an offline iPhone); afterward, older pushes fall back to "Upcoming event".
const FORMER_KEY_SECONDS: i64 = 24 * 60 * 60;
/// Clock skew allowance relative to the server for pre-rotation alert due times.
const CLOCK_TOLERANCE_SECONDS: i64 = 5 * 60;

/// Previous generation's alert key retained briefly so already-due pushes decrypt during
/// rotation. Because the removed device also knows this key, it is strictly time-bounded
/// and accepted only for alerts due before rotation.
pub(crate) struct FormerAlertKey {
    key: AlertKey,
    /// Unix seconds when this device observed the rotation (never earlier than actual rotation).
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

/// Self-contained alert key bundle shared with the notification extension.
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

    /// Selects the valid alert key for an alert of `generation` due at `send_at`.
    pub fn find(&self, generation: u32, send_at: i64, now: i64) -> Option<&AlertKey> {
        if self.current.generation() == generation {
            return Some(&self.current);
        }
        let former = self.former.as_ref()?;
        // Alerts due after rotation are re-published under the new key.
        let was_due = send_at <= former.replaced_at + CLOCK_TOLERANCE_SECONDS;
        (former.key.generation() == generation && was_due && !former.is_over(now))
            .then_some(&former.key)
    }

    /// Purges the previous key once its grace window expires.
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

/// Persisted in-flight onboarding state prior to establishing an [`Identity`].
pub(crate) enum Setup {
    /// Account creation request that may already have reached the server.
    Create {
        identity: Identity,
        /// Serialized `POST /v1/accounts` request body (including optional invite code).
        request: Zeroizing<Vec<u8>>,
        name: String,
    },
    /// Device keypair reused across recovery retries to avoid duplicate server registrations.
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

/// Confirmed removal persisted until rotation commits or is abandoned.
pub(crate) struct PendingRemoval {
    pub remove: Vec<DeviceId>,
    /// Devices the user confirmed to keep; any change requires re-confirmation.
    pub keep: Vec<DeviceId>,
    /// Public login key of the recovery key active at confirmation time.
    pub recovery_shown: [u8; 32],
    /// Formatted new recovery key retained across retries so the user's written key stays valid.
    pub recovery_key: Option<Zeroizing<String>>,
    /// Roster pin from the last commit attempt, used to recognize success after a lost response.
    pub committed: Option<RosterPin>,
    /// True if the user confirmed overwriting an untrusted server roster.
    pub repair: bool,
    /// Unlisted server devices the user confirmed will be locked out.
    pub unlisted: Vec<DeviceId>,
    /// Account key generation when confirmed (key-rotation-only removals require advancing past it).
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
