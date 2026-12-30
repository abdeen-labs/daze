//! XChaCha20-Poly1305 with a random nonce and the blob layout around it.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand_core::CryptoRng;
use zeroize::Zeroizing;

use crate::encoding::Reader;
use crate::secret::Secret;
use crate::{Error, Result};

const VERSION: u8 = 1;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;

/// Byte overhead added by sealing: version (1), generation (4), nonce (24), tag (16).
pub const SEAL_OVERHEAD: usize = 1 + 4 + NONCE_LEN + TAG_LEN;

/// Symmetric sealing key paired with its source account key generation.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct SealingKey {
    pub key: Secret<32>,
    pub generation: u32,
}

impl SealingKey {
    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(self.key.expose().into())
    }

    pub fn seal(&self, aad: &[u8], plaintext: &[u8], rng: &mut impl CryptoRng) -> Vec<u8> {
        let mut nonce = [0; NONCE_LEN];
        rng.fill_bytes(&mut nonce);
        let ciphertext = self
            .cipher()
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .expect("a buffer that fits in memory is within the cipher's limit");
        let mut blob = Vec::with_capacity(plaintext.len() + SEAL_OVERHEAD);
        blob.push(VERSION);
        blob.extend(self.generation.to_be_bytes());
        blob.extend(nonce);
        blob.extend(ciphertext);
        blob
    }

    pub fn open(&self, aad: &[u8], blob: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let mut reader = Reader::new(blob);
        reader.version(VERSION)?;
        let found = reader.u32()?;
        if found != self.generation {
            return Err(Error::WrongGeneration {
                expected: self.generation,
                found,
            });
        }
        let nonce: [u8; NONCE_LEN] = reader.array()?;
        self.cipher()
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: reader.rest(),
                    aad,
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| Error::CannotOpen)
    }
}

/// Reads the unauthenticated generation header from a sealed record or alert to select the
/// decryption key. Generation is authenticated only upon AEAD decryption.
pub(crate) fn blob_generation(blob: &[u8]) -> Result<u32> {
    let mut reader = Reader::new(blob);
    reader.version(VERSION)?;
    reader.u32()
}
