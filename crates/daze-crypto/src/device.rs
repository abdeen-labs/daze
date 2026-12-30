//! Device identity keys. Private keys are generated on-device and never leave it.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, Kem, Serializable};
use rand_core::CryptoRng;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::encoding::field_list;
use crate::secret::Secret;
use crate::{DeviceId, Error, Result};

pub(crate) type SealingPrivateKey = <X25519HkdfSha256 as Kem>::PrivateKey;
pub(crate) type SealingPublicKey = <X25519HkdfSha256 as Kem>::PublicKey;

/// Both of a device's private keys.
pub struct DeviceKeys {
    signing: SigningKey,
    sealing: Secret<32>,
    public: DevicePublicKeys,
}

impl DeviceKeys {
    pub fn generate(rng: &mut impl CryptoRng) -> Self {
        Self::from_secret(&Secret::random(rng))
    }

    /// Rebuilds the keys from what the Keychain holds.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Secret::from_slice(bytes)
            .map(|secret| Self::from_secret(&secret))
            .ok_or(Error::Malformed)
    }

    fn from_secret(secret: &Secret<64>) -> Self {
        let (seed, sealing) = secret.expose().split_at(32);
        let signing = SigningKey::from_bytes(seed.try_into().expect("half of 64 bytes"));
        let sealing = Secret::from_slice(sealing).expect("half of 64 bytes");
        let public = DevicePublicKeys {
            signing: signing.verifying_key().to_bytes(),
            sealing: sealing_public_key(&sealing),
        };
        Self {
            signing,
            sealing,
            public,
        }
    }

    /// Serializes the Ed25519 seed followed by the X25519 private key for Keychain storage.
    /// Store with non-syncing / device-only accessibility so keys never migrate to another
    /// device.
    pub fn expose_bytes(&self) -> Zeroizing<[u8; 64]> {
        let mut out = Zeroizing::new([0; 64]);
        out[..32].copy_from_slice(self.signing.as_bytes());
        out[32..].copy_from_slice(self.sealing.expose());
        out
    }

    pub fn public(&self) -> &DevicePublicKeys {
        &self.public
    }

    pub fn id(&self) -> DeviceId {
        self.public.id()
    }

    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }

    pub(crate) fn sealing_key(&self) -> SealingPrivateKey {
        sealing_private_key(&self.sealing)
    }
}

impl std::fmt::Debug for DeviceKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DeviceKeys({})", self.id())
    }
}

pub(crate) fn sealing_private_key(secret: &Secret<32>) -> SealingPrivateKey {
    SealingPrivateKey::from_bytes(secret.expose()).expect("any 32 bytes are an X25519 key")
}

pub(crate) fn sealing_public_key(secret: &Secret<32>) -> [u8; 32] {
    X25519HkdfSha256::sk_to_pk(&sealing_private_key(secret))
        .to_bytes()
        .into()
}

/// A device's public keys. They always travel together, and [`DevicePublicKeys::id`]
/// commits to both.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct DevicePublicKeys {
    signing: [u8; 32],
    sealing: [u8; 32],
}

impl DevicePublicKeys {
    /// Rejects signing keys that are invalid curve points or weak (small-order) keys.
    pub fn new(signing: [u8; 32], sealing: [u8; 32]) -> Result<Self> {
        verifying_key(&signing)?;
        Ok(Self { signing, sealing })
    }

    pub(crate) fn from_slice(bytes: &[u8; 64]) -> Result<Self> {
        Self::new(
            std::array::from_fn(|i| bytes[i]),
            std::array::from_fn(|i| bytes[32 + i]),
        )
    }

    /// The Ed25519 key.
    pub fn signing(&self) -> &[u8; 32] {
        &self.signing
    }

    /// The X25519 key.
    pub fn sealing(&self) -> &[u8; 32] {
        &self.sealing
    }

    pub(crate) fn to_bytes(self) -> [u8; 64] {
        std::array::from_fn(|i| {
            if i < 32 {
                self.signing[i]
            } else {
                self.sealing[i - 32]
            }
        })
    }

    /// The first 16 bytes of the SHA-256 of the fields `daze device id v1`, the Ed25519 key
    /// and the X25519 key.
    pub fn id(&self) -> DeviceId {
        let hash = Sha256::digest(field_list(
            "daze device id v1",
            &[&self.signing, &self.sealing],
        ));
        DeviceId::from_bytes(std::array::from_fn(|i| hash[i]))
    }

    pub(crate) fn verify(&self, message: &[u8], signature: &[u8; 64]) -> Result<()> {
        verify(&self.signing, message, signature)
    }

    pub(crate) fn sealing_key(&self) -> Result<SealingPublicKey> {
        SealingPublicKey::from_bytes(&self.sealing).map_err(|_| Error::InvalidPublicKey)
    }
}

fn verifying_key(bytes: &[u8; 32]) -> Result<VerifyingKey> {
    VerifyingKey::from_bytes(bytes)
        .ok()
        .filter(|key| !key.is_weak())
        .ok_or(Error::InvalidPublicKey)
}

/// Strict verification: no malleable signatures and no small-order keys.
pub(crate) fn verify(key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<()> {
    verifying_key(key)?
        .verify_strict(message, &Signature::from_bytes(signature))
        .map_err(|_| Error::BadSignature)
}
