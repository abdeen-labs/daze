//! Conversions between `daze_proto` wire types and `daze_crypto` types.

use daze_crypto as crypto;
use daze_proto::{
    AccountId, AlertId, Blob, Bytes, CalendarId, DeviceId, DeviceKeys, EncryptedRecord,
    PairingSessionId, PutRecord, RecordId,
};

use crate::{Error, Result};

macro_rules! ids {
    ($($to_proto:ident $to_crypto:ident $name:ident),* $(,)?) => {$(
        pub fn $to_proto(id: crypto::$name) -> $name {
            $name(*id.as_bytes())
        }

        #[allow(dead_code, reason = "not every ID goes both ways")]
        pub fn $to_crypto(id: $name) -> crypto::$name {
            crypto::$name::from_bytes(id.0)
        }
    )*};
}

ids! {
    account_out account_in AccountId,
    alert_out alert_in AlertId,
    calendar_out calendar_in CalendarId,
    device_out device_in DeviceId,
    record_out record_in RecordId,
    session_out session_in PairingSessionId,
}

pub fn keys_out(keys: &crypto::DevicePublicKeys) -> DeviceKeys {
    DeviceKeys {
        signing: Bytes(*keys.signing()),
        sealing: Bytes(*keys.sealing()),
    }
}

pub fn keys_in(keys: &DeviceKeys) -> Result<crypto::DevicePublicKeys> {
    Ok(crypto::DevicePublicKeys::new(
        keys.signing.0,
        keys.sealing.0,
    )?)
}

/// Converts a fixed-length slice into `Bytes<N>`, failing with `Error::Damaged` on length mismatch.
pub fn fixed<const N: usize>(bytes: &[u8]) -> Result<Bytes<N>> {
    bytes.try_into().map(Bytes).map_err(|_| Error::Damaged)
}

/// Encrypts `content` as version `base_version + 1`.
pub fn seal_record(
    key: &crypto::AccountKey,
    content: &crypto::RecordContent,
    base_version: u64,
    rng: &mut impl crypto::CryptoRng,
) -> Result<PutRecord> {
    let id = key.id_key().record_id(content.kind, &content.key);
    let sealed = key.record_key().seal(id, base_version + 1, content, rng)?;
    Ok(PutRecord {
        id: record_out(id),
        base_version,
        sealed: Blob(sealed),
    })
}

/// Decrypts a record and verifies that its derived `(kind, key)` ID matches `record.id`.
pub fn open_record(
    key: &crypto::AccountKey,
    record: &EncryptedRecord,
) -> std::result::Result<crypto::RecordContent, crypto::Error> {
    let id = record_in(record.id);
    let content = key
        .record_key()
        .open(id, record.version, &record.sealed.0)?;
    if key.id_key().record_id(content.kind, &content.key) != id {
        return Err(crypto::Error::Malformed);
    }
    Ok(content)
}
