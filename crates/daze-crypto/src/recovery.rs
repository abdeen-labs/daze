//! Recovery key for regaining account access when all devices are lost.
//!
//! # Text representation
//!
//! 20 random bytes (160 bits) plus a 20-bit checksum, encoded as 36 Crockford Base32
//! characters in nine groups of four (`XXXX-XXXX-…-XXXX`). The checksum is the first 20 bits
//! of SHA-256 over the field list `daze recovery checksum v1` and the raw key (~1-in-a-million
//! undetected typo rate). Parsing ignores case, whitespace, and hyphens, and maps `I`/`L` to
//! `1` and `O` to `0`.
//!
//! # Backup copy
//!
//! Key rotations must re-wrap the backup copy without access to the recovery key itself (which
//! is shown once at setup and never stored on devices). Instead, devices store the derived
//! [`RecoveryRecipient`] in the roster and seal backup copies using HPKE (as in pairing):
//!
//! - **X25519 public key**: encrypts the backup copy; a removed device that observed this
//!   public key cannot decrypt future copies.
//! - **PSK**: authenticates the backup copy as device-originated, preventing a server that
//!   learns the public key from substituting an attacker-chosen account key during recovery.
//! - **Ed25519 login key**: lets a recovering device authenticate to the server and locate its
//!   account using only the recovery key. This is the only component sent to the server.
//!
//! The HPKE plaintext is the account key (32 bytes) followed by the roster head (40 bytes), as
//! in [`crate::share`]. `info` is the field list `daze recovery account key v1`, account ID
//! (16), generation (`u32`), login public key (32), and X25519 public key (32).

use ed25519_dalek::{Signer, SigningKey};
use rand_core::CryptoRng;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::device::{SealingPublicKey, sealing_private_key, sealing_public_key, verify};
use crate::encoding::{Reader, base32_decode, base32_encode, base32_value, field_list};
use crate::secret::Secret;
use crate::share::{Psk, hpke_open, hpke_seal};
use crate::{
    AccountId, AccountKey, DeviceKeys, Error, RecordContent, RecordId, RecordKey, RecordKind,
    RequestToSign, Result, RosterPin, VerifiedRoster,
};

use hpke::Deserializable;

const VERSION: u8 = 1;
const KEY_LEN: usize = 20;
const KEY_CHARS: usize = 32;
const GROUP_LEN: usize = 4;
const PSK_ID: &str = "daze recovery psk v1";

/// How many groups of four characters the text form has.
pub const RECOVERY_GROUPS: usize = 9;
const TEXT_CHARS: usize = RECOVERY_GROUPS * GROUP_LEN;

/// Version 1, generation 4, `enc` 32, ciphertext 88.
pub const WRAPPED_ACCOUNT_KEY_LEN: usize = 1 + 4 + 32 + 88;

pub(crate) const RECOVERY_RECIPIENT_LEN: usize = 96;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RecoveryKey(Secret<KEY_LEN>);

impl RecoveryKey {
    pub fn generate(rng: &mut impl CryptoRng) -> Self {
        Self(Secret::random(rng))
    }

    /// The text to show once, at setup.
    pub fn to_text(&self) -> Zeroizing<String> {
        let characters = self.characters();
        let mut text = Zeroizing::new(String::with_capacity(TEXT_CHARS + RECOVERY_GROUPS));
        for (index, character) in characters.chars().enumerate() {
            if index > 0 && index % GROUP_LEN == 0 {
                text.push('-');
            }
            text.push(character);
        }
        text
    }

    fn characters(&self) -> Zeroizing<String> {
        let hash = Sha256::digest(field_list("daze recovery checksum v1", &[self.0.expose()]));
        let mut characters = Zeroizing::new(String::with_capacity(TEXT_CHARS + GROUP_LEN));
        characters.push_str(&Zeroizing::new(base32_encode(self.0.expose())));
        // 20 bits are the first four of the characters that 24 bits encode to.
        characters.push_str(&base32_encode(&hash[..3])[..GROUP_LEN]);
        characters
    }

    pub fn from_text(text: &str) -> Result<Self> {
        let typed = normalize(text)
            .filter(|typed| typed.len() == TEXT_CHARS)
            .ok_or(Error::RecoveryKeyFormat)?;
        let bytes = Zeroizing::new(
            base32_decode(&typed[..KEY_CHARS]).expect("32 valid characters are 20 whole bytes"),
        );
        let key = Self(Secret::from_slice(&bytes).expect("20 bytes"));
        if same_text(&key.characters(), &typed) {
            Ok(key)
        } else {
            Err(Error::RecoveryKeyChecksum)
        }
    }

    /// Selects two distinct 0-based group indices in ascending order for the user to confirm.
    /// Randomized so users cannot memorize or transcribe only fixed positions.
    pub fn groups_to_confirm(rng: &mut impl CryptoRng) -> [usize; 2] {
        let mut pick = |count: u64| {
            // Modulo bias over u64 mod 9 is negligible (< 2^-60).
            (rng.next_u64() % count) as usize
        };
        let first = pick(RECOVERY_GROUPS as u64);
        let step = 1 + pick(RECOVERY_GROUPS as u64 - 1);
        let second = (first + step) % RECOVERY_GROUPS;
        [first.min(second), first.max(second)]
    }

    /// Returns whether `typed` matches `group`, using the same normalization as
    /// [`RecoveryKey::from_text`].
    pub fn confirms(&self, group: usize, typed: &str) -> bool {
        let characters = self.characters();
        let Some(expected) = characters.get(group * GROUP_LEN..(group + 1) * GROUP_LEN) else {
            return false;
        };
        normalize(typed).is_some_and(|typed| same_text(expected, &typed))
    }

    fn sealing(&self) -> Secret<32> {
        self.0.derive(&[], "daze recovery sealing key v1")
    }

    fn login(&self) -> SigningKey {
        SigningKey::from_bytes(self.0.derive(&[], "daze recovery login key v1").expose())
    }

    /// What devices keep so that they can renew the backup copy later.
    pub fn recipient(&self) -> RecoveryRecipient {
        RecoveryRecipient {
            login: self.login().verifying_key().to_bytes(),
            sealing: sealing_public_key(&self.sealing()),
            psk: self.0.derive(&[], "daze recovery psk v1"),
        }
    }

    /// Signs a recovery request with the login key, on top of the new device's own signature.
    ///
    /// The message is the field list `daze recovery login v1`, host, device ID, timestamp,
    /// nonce, taken from `request`. It is tied to the new device and shares the request's
    /// replay protection. It leaves out the body, which has to contain it.
    pub fn sign_login(&self, request: &RequestToSign) -> [u8; 64] {
        self.login().sign(&login_message(request)).to_bytes()
    }

    /// Opens the backup copy. The account ID comes from the server, but a wrong one fails.
    pub fn unwrap(&self, account: AccountId, wrapped: &WrappedAccountKey) -> Result<RecoveredKey> {
        let recipient = self.recipient();
        let (key, head) = hpke_open(
            &sealing_private_key(&self.sealing()),
            Some(&recipient.psk()),
            &recipient.info(account, wrapped.generation),
            &wrapped.enc,
            &wrapped.ciphertext,
            account,
            wrapped.generation,
        )?;
        Ok(RecoveredKey { key, head })
    }

    pub(crate) fn sign_roster_entry(&self, message: &[u8]) -> [u8; 64] {
        self.login().sign(message).to_bytes()
    }
}

/// An account key from the backup copy, before it may be used; see [`crate::ReceivedKey`].
#[derive(Debug, PartialEq, Eq)]
pub struct RecoveredKey {
    key: AccountKey,
    head: RosterPin,
}

impl RecoveredKey {
    pub fn record_key(&self) -> RecordKey {
        self.key.record_key()
    }

    /// The ID the roster's record has under this key.
    pub fn roster_id(&self) -> RecordId {
        self.key.id_key().record_id(RecordKind::ROSTER, "")
    }

    /// Verifies the roster, appends this device signed by the recovery key, and releases the
    /// account key. Upload the updated roster before performing other writes; if another device
    /// updated it concurrently, refetch and call this again.
    ///
    /// The roster must contain the head sealed with the key, and `recovery` must match the
    /// roster's current recovery key.
    pub fn finish(
        &self,
        roster: &RecordContent,
        recovery: &RecoveryKey,
        device: &DeviceKeys,
        now: i64,
    ) -> Result<(AccountKey, VerifiedRoster)> {
        let roster = VerifiedRoster::verify(roster, self.key.account_id(), &[self.head])?;
        if *roster.recovery() != recovery.recipient() {
            return Err(Error::RosterNotTrusted);
        }
        let roster = roster.with_recovered_device(recovery, *device.public(), now)?;
        Ok((self.key.clone(), roster))
    }
}

fn login_message(request: &RequestToSign) -> Vec<u8> {
    field_list(
        "daze recovery login v1",
        &[
            request.host.as_bytes(),
            request.device_id.as_bytes(),
            &request.timestamp.to_be_bytes(),
            &request.nonce,
        ],
    )
}

/// The server's check of [`RecoveryKey::sign_login`]. It must also verify the request itself
/// ([`RequestToSign::verify`]), which is what checks the time and the nonce.
pub fn verify_recovery_login(
    login_key: &[u8; 32],
    request: &RequestToSign,
    signature: &[u8; 64],
) -> Result<()> {
    verify(login_key, &login_message(request), signature)
}

/// Uppercase characters of the alphabet only, or `None` if something else was typed.
fn normalize(text: &str) -> Option<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::with_capacity(TEXT_CHARS));
    for character in text.chars() {
        if character.is_whitespace() || matches!(character, '-' | '‐' | '‑' | '–' | '—') {
            continue;
        }
        // Cutting off here keeps the buffer from growing and leaving a copy behind.
        if out.len() == TEXT_CHARS {
            return None;
        }
        let value = base32_value(character)?;
        out.push_str(&base32_encode(&[value << 3])[..1]);
    }
    Some(out)
}

fn same_text(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// The parts of the recovery key that every device keeps. Secret from the server, apart from
/// [`RecoveryRecipient::login_key`].
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryRecipient {
    login: [u8; 32],
    sealing: [u8; 32],
    psk: Secret<32>,
}

impl std::fmt::Debug for RecoveryRecipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryRecipient")
    }
}

impl RecoveryRecipient {
    /// The Ed25519 public key the server stores and finds the account by.
    pub fn login_key(&self) -> &[u8; 32] {
        &self.login
    }

    fn psk(&self) -> Psk<'_> {
        Psk {
            key: &self.psk,
            id: PSK_ID,
        }
    }

    fn info(&self, account: AccountId, generation: u32) -> Vec<u8> {
        field_list(
            "daze recovery account key v1",
            &[
                account.as_bytes(),
                &generation.to_be_bytes(),
                &self.login,
                &self.sealing,
            ],
        )
    }

    /// Only reachable through a verified roster, which vouches for `self`.
    pub(crate) fn wrap(
        &self,
        key: &AccountKey,
        roster: &VerifiedRoster,
        rng: &mut impl CryptoRng,
    ) -> Result<WrappedAccountKey> {
        let recipient =
            SealingPublicKey::from_bytes(&self.sealing).map_err(|_| Error::InvalidPublicKey)?;
        let (enc, ciphertext) = hpke_seal(
            &recipient,
            Some(&self.psk()),
            &self.info(key.account_id(), key.generation()),
            key,
            roster,
            rng,
        )?;
        Ok(WrappedAccountKey {
            generation: key.generation(),
            enc,
            ciphertext,
        })
    }

    /// Login key, X25519 key, PSK.
    pub(crate) fn expose_bytes(&self) -> Zeroizing<[u8; RECOVERY_RECIPIENT_LEN]> {
        let mut out = Zeroizing::new([0; RECOVERY_RECIPIENT_LEN]);
        out[..32].copy_from_slice(&self.login);
        out[32..64].copy_from_slice(&self.sealing);
        out[64..].copy_from_slice(self.psk.expose());
        out
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes);
        let recipient = Self {
            login: reader.array()?,
            sealing: reader.array()?,
            psk: Secret::from_slice(reader.take(32)?).ok_or(Error::Malformed)?,
        };
        reader.finish()?;
        Ok(recipient)
    }
}

/// The backup copy of the account key. The server stores it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WrappedAccountKey {
    generation: u32,
    enc: [u8; 32],
    ciphertext: [u8; 88],
}

impl WrappedAccountKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes);
        reader.version(VERSION)?;
        let wrapped = Self {
            generation: reader.u32()?,
            enc: reader.array()?,
            ciphertext: reader.array()?,
        };
        reader.finish()?;
        Ok(wrapped)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(WRAPPED_ACCOUNT_KEY_LEN);
        out.push(VERSION);
        out.extend(self.generation.to_be_bytes());
        out.extend(self.enc);
        out.extend(self.ciphertext);
        out
    }
}
