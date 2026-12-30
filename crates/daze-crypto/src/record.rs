//! Encrypted records: rules, settings, local calendars and their events, and the roster.

use rand_core::CryptoRng;
use zeroize::Zeroizing;

use crate::encoding::{Reader, field_list, utf8};
use crate::{Error, RecordId, RecordKey, Result};

const VERSION: u8 = 1;
const DELETED: u8 = 0;
const LIVE: u8 = 1;

/// What a record holds. The server never sees it. Kinds a build doesn't know still open, so
/// an older app can carry them through a rotation; it should otherwise leave them alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RecordKind(pub u8);

impl RecordKind {
    /// One conditional alert rule.
    pub const RULE: Self = Self(1);
    /// The account's settings, including alert defaults.
    pub const SETTINGS: Self = Self(2);
    pub const LOCAL_CALENDAR: Self = Self(3);
    pub const LOCAL_EVENT: Self = Self(4);
    /// The [`crate::VerifiedRoster`]. There is one, with an empty key.
    pub const ROSTER: Self = Self(5);
    /// Alerts set on a provider's event that the provider can't store, which every device
    /// needs to compute the same alerts.
    pub const EVENT_ALERTS: Self = Self(6);
}

/// A record's plaintext. Layout: version `1`, kind, `1` if live or `0` if deleted, the key's
/// length as `u16`, the key, the body.
///
/// The kind and key travel inside so that a device receiving a record it has never seen
/// knows what it is, and so that a rotation can compute the record's new ID.
#[derive(Clone, PartialEq, Eq)]
pub struct RecordContent {
    pub kind: RecordKind,
    /// The record's identity within its kind, such as a rule's ID.
    pub key: String,
    /// `None` marks a deleted record. A deletion is sealed like any other version, so the
    /// server can neither forge one nor tell that it is one.
    pub body: Option<Vec<u8>>,
}

/// Leaves out the key and the body, which are the user's data and would end up in logs.
impl std::fmt::Debug for RecordContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordContent")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl RecordKey {
    fn aad(&self, id: RecordId, version: u64) -> Vec<u8> {
        field_list(
            "daze record v1",
            &[
                self.account_id.as_bytes(),
                id.as_bytes(),
                &version.to_be_bytes(),
                &self.sealing.generation.to_be_bytes(),
            ],
        )
    }

    /// Seals `content` as `version` of the record `id`, which must be the ID
    /// [`crate::IdKey::record_id`] gives its kind and key.
    pub fn seal(
        &self,
        id: RecordId,
        version: u64,
        content: &RecordContent,
        rng: &mut impl CryptoRng,
    ) -> Result<Vec<u8>> {
        let key_len = u16::try_from(content.key.len()).map_err(|_| Error::TooLong)?;
        let body = content.body.as_deref();
        let size = 5 + content.key.len() + body.map_or(0, <[u8]>::len);
        let mut plaintext = Zeroizing::new(Vec::with_capacity(size));
        let state = if body.is_some() { LIVE } else { DELETED };
        plaintext.extend([VERSION, content.kind.0, state]);
        plaintext.extend(key_len.to_be_bytes());
        plaintext.extend(content.key.as_bytes());
        plaintext.extend(body.unwrap_or_default());
        Ok(self.sealing.seal(&self.aad(id, version), &plaintext, rng))
    }

    /// Whether a device with this account key sealed the blob for this place and version, even if
    /// what is inside makes no sense. An error of [`Self::open`] doesn't tell: whatever comes
    /// before the encrypted part is checked first, and anybody can have written that.
    pub fn is_authentic(&self, id: RecordId, version: u64, blob: &[u8]) -> bool {
        self.sealing.open(&self.aad(id, version), blob).is_ok()
    }

    pub fn open(&self, id: RecordId, version: u64, blob: &[u8]) -> Result<RecordContent> {
        let plaintext = self.sealing.open(&self.aad(id, version), blob)?;
        let mut reader = Reader::new(&plaintext);
        reader.version(VERSION)?;
        let kind = RecordKind(reader.u8()?);
        let state = reader.u8()?;
        let key_len = reader.u16()?;
        let key = utf8(reader.take(usize::from(key_len))?)?;
        let body = match state {
            LIVE => Some(reader.rest().to_vec()),
            DELETED if reader.is_empty() => None,
            _ => return Err(Error::Malformed),
        };
        Ok(RecordContent { kind, key, body })
    }
}
