//! The account key and the keys derived from it.

use hmac::{Hmac, KeyInit, Mac};
use rand_core::CryptoRng;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::encoding::field_list;
use crate::seal::{SealingKey, blob_generation};
use crate::secret::Secret;
use crate::{AccountId, AlertId, CalendarId, Error, RecordId, RecordKind, Result};

pub const ACCOUNT_KEY_LEN: usize = 32;

/// The stable key of the alert set that holds snoozed alerts. They belong to no calendar's
/// set, because the next sync of that calendar would remove them. To the server the set
/// looks like any other calendar.
pub const ONE_OFF_CALENDAR_KEY: &str = "daze:one-off";

/// The parent of every key the account shares, with the account and generation it belongs to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AccountKey {
    account_id: AccountId,
    generation: u32,
    secret: Secret<ACCOUNT_KEY_LEN>,
}

impl AccountKey {
    /// A new account's first key, generation 1.
    pub fn generate(account_id: AccountId, rng: &mut impl CryptoRng) -> Self {
        Self {
            account_id,
            generation: 1,
            secret: Secret::random(rng),
        }
    }

    pub(crate) fn next_generation(&self, rng: &mut impl CryptoRng) -> Result<Self> {
        Ok(Self {
            account_id: self.account_id,
            generation: self
                .generation
                .checked_add(1)
                .ok_or(Error::GenerationExhausted)?,
            secret: Secret::random(rng),
        })
    }

    /// Rebuilds a key from what the Keychain holds. Generations start at 1.
    pub fn from_parts(account_id: AccountId, generation: u32, bytes: &[u8]) -> Result<Self> {
        if generation == 0 {
            return Err(Error::Malformed);
        }
        Ok(Self {
            account_id,
            generation,
            secret: Secret::from_slice(bytes).ok_or(Error::Malformed)?,
        })
    }

    /// The raw key, only for the Keychain.
    pub fn expose_bytes(&self) -> &[u8; ACCOUNT_KEY_LEN] {
        self.secret.expose()
    }

    pub fn account_id(&self) -> AccountId {
        self.account_id
    }

    pub fn generation(&self) -> u32 {
        self.generation
    }

    fn sealing_key(&self, label: &str) -> SealingKey {
        SealingKey {
            key: self.secret.derive(&[], label),
            generation: self.generation,
        }
    }

    pub fn alert_key(&self) -> AlertKey {
        AlertKey {
            account_id: self.account_id,
            sealing: self.sealing_key("daze alert key v1"),
        }
    }

    pub fn record_key(&self) -> RecordKey {
        RecordKey {
            account_id: self.account_id,
            sealing: self.sealing_key("daze record key v1"),
        }
    }

    pub fn id_key(&self) -> IdKey {
        IdKey(self.secret.derive(&[], "daze id key v1"))
    }
}

/// Seals and opens alert text. The only key the notification extension gets.
///
/// After a rotation the extension should keep the previous generation's key for as long as
/// pushes already handed to Apple may still arrive, and pick by [`AlertKey::generation_of`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AlertKey {
    pub(crate) account_id: AccountId,
    pub(crate) sealing: SealingKey,
}

impl AlertKey {
    /// Rebuilds a key from what the shared Keychain group holds.
    pub fn from_parts(account_id: AccountId, generation: u32, bytes: &[u8]) -> Result<Self> {
        Ok(Self {
            account_id,
            sealing: SealingKey {
                key: Secret::from_slice(bytes).ok_or(Error::Malformed)?,
                generation,
            },
        })
    }

    /// The raw key, only for the Keychain.
    pub fn expose_bytes(&self) -> &[u8; 32] {
        self.sealing.key.expose()
    }

    pub fn account_id(&self) -> AccountId {
        self.account_id
    }

    pub fn generation(&self) -> u32 {
        self.sealing.generation
    }

    /// Which generation a sealed alert needs. Not authenticated until the alert is opened.
    pub fn generation_of(blob: &[u8]) -> Result<u32> {
        blob_generation(blob)
    }

    fn aad(&self, calendar: CalendarId, alert: AlertId, version: u64) -> Vec<u8> {
        field_list(
            "daze alert v1",
            &[
                self.account_id.as_bytes(),
                calendar.as_bytes(),
                alert.as_bytes(),
                &version.to_be_bytes(),
                &self.sealing.generation.to_be_bytes(),
            ],
        )
    }

    pub(crate) fn seal_padded(
        &self,
        calendar: CalendarId,
        alert: AlertId,
        version: u64,
        padded: &[u8],
        rng: &mut impl CryptoRng,
    ) -> Vec<u8> {
        self.sealing
            .seal(&self.aad(calendar, alert, version), padded, rng)
    }

    pub(crate) fn open_padded(
        &self,
        calendar: CalendarId,
        alert: AlertId,
        version: u64,
        blob: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>> {
        self.sealing.open(&self.aad(calendar, alert, version), blob)
    }
}

/// Seals and opens records: rules, settings, local calendars and the roster.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RecordKey {
    pub(crate) account_id: AccountId,
    pub(crate) sealing: SealingKey,
}

/// Makes the IDs the server sees. All are the first 16 bytes of an HMAC-SHA256 of a field
/// list whose first field is a label. `daze_core::alerts::alert_id` takes this key too, with
/// the label `daze alert id v1`, which nothing here uses.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IdKey(Secret<32>);

impl IdKey {
    /// The key to pass to `daze_core::alerts::alert_id`.
    pub fn expose_bytes(&self) -> &[u8; 32] {
        self.0.expose()
    }

    fn id(&self, label: &str, fields: &[&[u8]]) -> [u8; 16] {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.0.expose())
            .expect("HMAC accepts a key of any length");
        mac.update(&field_list(label, fields));
        let full = mac.finalize().into_bytes();
        std::array::from_fn(|i| full[i])
    }

    /// Fields: `daze calendar id v1`, the stable key.
    ///
    /// Every device must pass the same `stable_key` for the same calendar, or the calendar
    /// gets two alert sets that overwrite nothing of each other. A Google calendar's account
    /// and calendar ID will do. EventKit's calendar identifiers won't: they differ between
    /// the user's devices.
    pub fn calendar_id(&self, stable_key: &str) -> CalendarId {
        CalendarId::from_bytes(self.id("daze calendar id v1", &[stable_key.as_bytes()]))
    }

    /// Fields: `daze record id v1`, the kind as one byte, the key.
    pub fn record_id(&self, kind: RecordKind, key: &str) -> RecordId {
        RecordId::from_bytes(self.id("daze record id v1", &[&[kind.0], key.as_bytes()]))
    }

    /// The ID of a snoozed alert. Fields: `daze snoozed alert id v1`, the event's `uid`, the
    /// occurrence key's text, and the new time as `i64` Unix seconds.
    pub fn snoozed_alert_id(&self, uid: &str, occurrence: &str, until: i64) -> AlertId {
        AlertId::from_bytes(self.id(
            "daze snoozed alert id v1",
            &[uid.as_bytes(), occurrence.as_bytes(), &until.to_be_bytes()],
        ))
    }
}
