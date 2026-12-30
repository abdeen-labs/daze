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

/// Stable calendar key for the alert set holding snoozed alerts. Snoozed alerts are stored in
/// their own set so provider calendar syncs do not remove them; to the server this set is
/// indistinguishable from a regular calendar.
pub const ONE_OFF_CALENDAR_KEY: &str = "daze:one-off";

/// Root symmetric key shared across all devices in an account, tagged with account ID and
/// generation.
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

/// Seals and opens alert payloads. This is the only key shared with the notification service
/// extension.
///
/// After a rotation, the extension should retain the previous generation's key while in-flight
/// pushes from APNs may still arrive, selecting the key via [`AlertKey::generation_of`].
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

/// Derives opaque server-visible IDs as the first 16 bytes of HMAC-SHA256 over a
/// domain-separated field list. `daze_core::alerts::alert_id` also uses this key with label
/// `daze alert id v1`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IdKey(Secret<32>);

impl IdKey {
    /// Raw key bytes for `daze_core::alerts::alert_id`.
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

    /// Fields: `daze calendar id v1`, `stable_key`.
    ///
    /// Every device must supply the same `stable_key` for the same calendar so they share one
    /// alert set rather than maintaining separate sets. A Google account + calendar ID is
    /// stable; EventKit calendar identifiers are device-local and must not be used.
    pub fn calendar_id(&self, stable_key: &str) -> CalendarId {
        CalendarId::from_bytes(self.id("daze calendar id v1", &[stable_key.as_bytes()]))
    }

    /// Fields: `daze record id v1`, kind byte, `key`.
    pub fn record_id(&self, kind: RecordKind, key: &str) -> RecordId {
        RecordId::from_bytes(self.id("daze record id v1", &[&[kind.0], key.as_bytes()]))
    }

    /// Derives the ID of a snoozed alert. Fields: `daze snoozed alert id v1`, event `uid`,
    /// `occurrence` key text, and `until` (`i64` Unix seconds).
    pub fn snoozed_alert_id(&self, uid: &str, occurrence: &str, until: i64) -> AlertId {
        AlertId::from_bytes(self.id(
            "daze snoozed alert id v1",
            &[uid.as_bytes(), occurrence.as_bytes(), &until.to_be_bytes()],
        ))
    }
}
