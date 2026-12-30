//! Sealing and delivering the account key to another device.
//!
//! Uses HPKE (RFC 9180) with DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, and ChaCha20-Poly1305
//! to encrypt the account key (32 bytes) and the roster head ([`RosterPin`], 40 bytes) to the
//! recipient's X25519 key. Because HPKE base mode does not identify the sender, the sender also
//! signs the envelope with its Ed25519 key.
//!
//! Including the roster head lets the recipient verify that the server served the roster
//! intended by the sender; [`ReceivedKey`] withholds the account key until roster verification
//! succeeds.
//!
//! `info` is the field list `daze account key v1`, purpose byte, context, account ID (16),
//! generation (`u32`), sender public keys (64, Ed25519 then X25519), and recipient public keys
//! (64). HPKE AAD is empty because `info` binds all parameters. The signature covers the field
//! list `daze account key signature v1`, `info`, `enc` (32), and ciphertext (88).
//!
//! | Purpose | Context | HPKE mode |
//! | --- | --- | --- |
//! | `1` pairing | pairing transcript | PSK (derived from QR secret) |
//! | `2` rotation | empty | Base |
//!
//! During pairing, devices have no prior trust, so the QR-derived PSK authenticates the sender.
//! During rotation, the Ed25519 signature verified against the trusted roster authenticates it.

use hpke::aead::ChaCha20Poly1305;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{
    Deserializable, Kem, OpModeR, OpModeS, PskBundle, Serializable, single_shot_open,
    single_shot_seal_with_rng,
};
use rand_core::CryptoRng;
use zeroize::Zeroizing;

use crate::device::{SealingPrivateKey, SealingPublicKey};
use crate::encoding::{Reader, field_list};
use crate::secret::Secret;
use crate::{
    ACCOUNT_KEY_LEN, AcceptedRepair, AccountId, AccountKey, DeviceId, DeviceKeys, DevicePublicKeys,
    Error, ROSTER_PIN_LEN, RecordContent, RecordId, RecordKey, RecordKind, Result, RosterPin,
    VerifiedRoster,
};

const VERSION: u8 = 1;
const ENC_LEN: usize = 32;
/// The account key and the roster's head.
const PLAINTEXT_LEN: usize = ACCOUNT_KEY_LEN + ROSTER_PIN_LEN;
const CIPHERTEXT_LEN: usize = PLAINTEXT_LEN + 16;

/// The size of a [`SealedAccountKey`]: version 1, generation 4, sender 16, `enc` 32,
/// ciphertext 88, signature 64.
pub const SEALED_ACCOUNT_KEY_LEN: usize = 1 + 4 + 16 + ENC_LEN + CIPHERTEXT_LEN + 64;

/// A pre-shared key and its public name.
pub(crate) struct Psk<'a> {
    pub key: &'a Secret<32>,
    pub id: &'a str,
}

impl Psk<'_> {
    fn bundle(&self) -> PskBundle<'_> {
        PskBundle::new(self.key.expose(), self.id.as_bytes()).expect("neither part is empty")
    }
}

pub(crate) fn hpke_seal(
    recipient: &SealingPublicKey,
    psk: Option<&Psk>,
    info: &[u8],
    key: &AccountKey,
    roster: &VerifiedRoster,
    rng: &mut impl CryptoRng,
) -> Result<([u8; ENC_LEN], [u8; CIPHERTEXT_LEN])> {
    if roster.account_id() != key.account_id() {
        return Err(Error::InvalidRoster);
    }
    let mut plaintext = Zeroizing::new([0; PLAINTEXT_LEN]);
    plaintext[..ACCOUNT_KEY_LEN].copy_from_slice(key.expose_bytes());
    plaintext[ACCOUNT_KEY_LEN..].copy_from_slice(&roster.head().to_bytes());
    let mode = psk.map_or(OpModeS::Base, |psk| OpModeS::Psk(psk.bundle()));
    let (enc, ciphertext) = single_shot_seal_with_rng::<
        ChaCha20Poly1305,
        HkdfSha256,
        X25519HkdfSha256,
    >(&mode, recipient, info, plaintext.as_slice(), &[], rng)
    // The only way to fail is a small-order public key.
    .map_err(|_| Error::InvalidPublicKey)?;
    Ok((
        enc.to_bytes().into(),
        ciphertext.try_into().expect("72 bytes and a 16-byte tag"),
    ))
}

pub(crate) fn hpke_open(
    recipient: &SealingPrivateKey,
    psk: Option<&Psk>,
    info: &[u8],
    enc: &[u8; ENC_LEN],
    ciphertext: &[u8; CIPHERTEXT_LEN],
    account: AccountId,
    generation: u32,
) -> Result<(AccountKey, RosterPin)> {
    let mode = psk.map_or(OpModeR::Base, |psk| OpModeR::Psk(psk.bundle()));
    let enc =
        <X25519HkdfSha256 as Kem>::EncappedKey::from_bytes(enc).map_err(|_| Error::CannotOpen)?;
    let plaintext = single_shot_open::<ChaCha20Poly1305, HkdfSha256, X25519HkdfSha256>(
        &mode,
        recipient,
        &enc,
        info,
        ciphertext,
        &[],
    )
    .map(Zeroizing::new)
    .map_err(|_| Error::CannotOpen)?;
    let (key, pin) = plaintext
        .split_at_checked(ACCOUNT_KEY_LEN)
        .ok_or(Error::Malformed)?;
    Ok((
        AccountKey::from_parts(account, generation, key)?,
        RosterPin::from_bytes(pin)?,
    ))
}

/// Why an account key is being sent, which decides how its sender is authenticated.
pub(crate) enum Purpose<'a> {
    Pairing { transcript: &'a [u8], psk: Psk<'a> },
    Rotation,
}

impl Purpose<'_> {
    fn parts(&self) -> (u8, &[u8], Option<&Psk<'_>>) {
        match self {
            Self::Pairing { transcript, psk } => (1, transcript, Some(psk)),
            Self::Rotation => (2, &[], None),
        }
    }

    fn info(
        &self,
        account: AccountId,
        generation: u32,
        sender: &DevicePublicKeys,
        recipient: &DevicePublicKeys,
    ) -> Vec<u8> {
        let (purpose, context, _) = self.parts();
        field_list(
            "daze account key v1",
            &[
                &[purpose],
                context,
                account.as_bytes(),
                &generation.to_be_bytes(),
                &sender.to_bytes(),
                &recipient.to_bytes(),
            ],
        )
    }
}

fn signed_message(info: &[u8], enc: &[u8], ciphertext: &[u8]) -> Vec<u8> {
    field_list("daze account key signature v1", &[info, enc, ciphertext])
}

/// An account key encrypted to one device and signed by another. The server stores it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SealedAccountKey {
    generation: u32,
    sender: DeviceId,
    enc: [u8; ENC_LEN],
    ciphertext: [u8; CIPHERTEXT_LEN],
    signature: [u8; 64],
}

impl SealedAccountKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes);
        reader.version(VERSION)?;
        let sealed = Self {
            generation: reader.u32()?,
            sender: DeviceId::from_bytes(reader.array()?),
            enc: reader.array()?,
            ciphertext: reader.array()?,
            signature: reader.array()?,
        };
        reader.finish()?;
        Ok(sealed)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(SEALED_ACCOUNT_KEY_LEN);
        out.push(VERSION);
        out.extend(self.generation.to_be_bytes());
        out.extend(self.sender.as_bytes());
        out.extend(self.enc);
        out.extend(self.ciphertext);
        out.extend(self.signature);
        out
    }

    /// Not authenticated until the key is opened.
    pub fn generation(&self) -> u32 {
        self.generation
    }

    pub(crate) fn seal(
        key: &AccountKey,
        roster: &VerifiedRoster,
        sender: &DeviceKeys,
        recipient: &DevicePublicKeys,
        purpose: &Purpose,
        rng: &mut impl CryptoRng,
    ) -> Result<Self> {
        let info = purpose.info(
            key.account_id(),
            key.generation(),
            sender.public(),
            recipient,
        );
        let (_, _, psk) = purpose.parts();
        let recipient = recipient.sealing_key()?;
        let (enc, ciphertext) = hpke_seal(&recipient, psk, &info, key, roster, rng)?;
        Ok(Self {
            generation: key.generation(),
            sender: sender.id(),
            enc,
            ciphertext,
            signature: sender.sign(&signed_message(&info, &enc, &ciphertext)),
        })
    }

    pub(crate) fn open(
        &self,
        account: AccountId,
        sender: &DevicePublicKeys,
        recipient: &DeviceKeys,
        purpose: &Purpose,
    ) -> Result<ReceivedKey> {
        if sender.id() != self.sender {
            return Err(Error::UnknownSender);
        }
        let info = purpose.info(account, self.generation, sender, recipient.public());
        sender.verify(
            &signed_message(&info, &self.enc, &self.ciphertext),
            &self.signature,
        )?;
        let (_, _, psk) = purpose.parts();
        let (key, head) = hpke_open(
            &recipient.sealing_key(),
            psk,
            &info,
            &self.enc,
            &self.ciphertext,
            account,
            self.generation,
        )?;
        Ok(ReceivedKey {
            key,
            sender: *sender,
            recipient: recipient.id(),
            head,
            known: None,
        })
    }

    /// Opens a rotated account key sealed by another device. `roster` is this device's last
    /// verified roster; only a member in `roster` is accepted as sender and only a strictly
    /// newer generation is accepted, preventing the server from forging or rolling back keys.
    ///
    /// A device that missed an intervening rotation may receive a key from a sender absent from
    /// its cached roster, returning [`Error::UnknownSender`]; recovery requires re-pairing.
    pub fn open_rotated(
        &self,
        current: &AccountKey,
        roster: &VerifiedRoster,
        recipient: &DeviceKeys,
    ) -> Result<ReceivedKey> {
        if self.generation <= current.generation() {
            return Err(Error::WrongGeneration {
                expected: current.generation().saturating_add(1),
                found: self.generation,
            });
        }
        let sender = roster.find(self.sender).ok_or(Error::UnknownSender)?;
        let mut received = self.open(
            current.account_id(),
            &sender.keys,
            recipient,
            &Purpose::Rotation,
        )?;
        received.known = Some(roster.clone());
        Ok(received)
    }
}

/// An account key that arrived, before it may be used. Fetch the roster's record, open it with
/// [`ReceivedKey::record_key`], and pass it to [`ReceivedKey::finish`].
#[derive(Debug, PartialEq, Eq)]
pub struct ReceivedKey {
    key: AccountKey,
    sender: DevicePublicKeys,
    recipient: DeviceId,
    /// The roster's head, as the sender sealed it.
    head: RosterPin,
    /// After a rotation, the roster this device had.
    known: Option<VerifiedRoster>,
}

impl ReceivedKey {
    pub fn record_key(&self) -> RecordKey {
        self.key.record_key()
    }

    /// The ID the roster's record has under this key.
    pub fn roster_id(&self) -> RecordId {
        self.key.id_key().record_id(RecordKind::ROSTER, "")
    }

    /// The device that sent the key.
    pub fn sender(&self) -> &DevicePublicKeys {
        &self.sender
    }

    /// Checks the roster, then releases the key. The roster must contain the head that was
    /// sealed with the key and, after a rotation, the one this device had pinned. Both the
    /// sender and this device must be in it.
    ///
    /// Save the key and pin the roster's head together.
    pub fn finish(&self, roster: &RecordContent) -> Result<(AccountKey, VerifiedRoster)> {
        let roster = self.verify(roster)?;
        match &self.known {
            Some(known) if !roster.contains(&known.head()) => Err(Error::RosterNotTrusted),
            _ => Ok((self.key.clone(), roster)),
        }
    }

    /// Accepts a repaired roster that does not contain this device's pin, provided the repair
    /// rules in [`crate::roster`] are satisfied. Call after [`ReceivedKey::finish`] returns
    /// [`Error::RosterNotTrusted`]; if this also returns [`Error::RosterNotTrusted`], treat it
    /// as a security alarm.
    ///
    /// `reviewed` is this device's reviewed pin.
    pub fn finish_after_repair(
        &self,
        roster: &RecordContent,
        reviewed: RosterPin,
    ) -> Result<AcceptedRepair> {
        let known = self.known.as_ref().ok_or(Error::RosterNotTrusted)?;
        let roster = self.verify(roster)?;
        let (reviewed, dropped) = roster.replaces(known, reviewed)?;
        Ok(AcceptedRepair {
            key: self.key.clone(),
            roster,
            reviewed,
            dropped,
        })
    }

    fn verify(&self, roster: &RecordContent) -> Result<VerifiedRoster> {
        let roster = VerifiedRoster::verify(roster, self.key.account_id(), &[self.head])?;
        if roster.find(self.sender.id()).is_none() {
            return Err(Error::UnknownSender);
        }
        if roster.find(self.recipient).is_none() {
            return Err(Error::NotInRoster);
        }
        Ok(roster)
    }
}
