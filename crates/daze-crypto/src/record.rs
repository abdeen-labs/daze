//! Encrypted records: rules, settings, local calendars and their events, and the roster.

use rand_core::CryptoRng;
use zeroize::Zeroizing;

use crate::encoding::{Reader, field_list, utf8};
use crate::{Error, RecordId, RecordKey, Result};

const VERSION: u8 = 1;
const DELETED: u8 = 0;
const LIVE: u8 = 1;

/// Record payload category (opaque to the server). Unrecognized kinds still decrypt so older
/// builds can preserve them across a key rotation while otherwise ignoring them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RecordKind(pub u8);

impl RecordKind {
    /// Conditional alert rule.
    pub const RULE: Self = Self(1);
    /// Account settings, including alert defaults.
    pub const SETTINGS: Self = Self(2);
    pub const LOCAL_CALENDAR: Self = Self(3);
    pub const LOCAL_EVENT: Self = Self(4);
    /// Signed device roster ([`crate::VerifiedRoster`]); singleton with an empty key.
    pub const ROSTER: Self = Self(5);
    /// Custom alerts attached to a provider event that the provider cannot store natively,
    /// synced so all devices compute identical alerts.
    pub const EVENT_ALERTS: Self = Self(6);
}

/// Decrypted record payload. Wire layout: version `1`, kind byte, state (`1` = live,
/// `0` = deleted), big-endian `u16` key length, UTF-8 key, body bytes.
///
/// Embedding kind and key inside the ciphertext lets a device identify previously unseen
/// records and recompute record IDs during key rotation.
#[derive(Clone, PartialEq, Eq)]
pub struct RecordContent {
    pub kind: RecordKind,
    /// Identifier within `kind` (e.g. a rule ID).
    pub key: String,
    /// `None` represents a tombstone deletion, sealed identically to live writes so the server
    /// cannot forge or distinguish deletions.
    pub body: Option<Vec<u8>>,
}

/// Redacts `key` and `body` to prevent user data from entering logs.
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

    /// Returns whether `blob` authenticates under this account key for `(id, version)`,
    /// regardless of whether the inner plaintext parses. Unlike [`Self::open`], which rejects
    /// invalid unauthenticated headers first, this isolates AEAD authentication.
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
