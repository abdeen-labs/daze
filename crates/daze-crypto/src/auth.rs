//! Per-request Ed25519 device authentication.
//!
//! The signed message is the field list `daze request v1`, host, method, path and query,
//! device ID (16), timestamp (`i64` Unix seconds), nonce (16), and SHA-256 of the body (32).
//!
//! # Rationale over bearer session tokens
//!
//! A session token is a bearer secret: leaking it to a log, proxy, or database dump grants full
//! access until expiration. Per-request signatures authorize only a single request and body,
//! leave no reusable secrets on the server, and avoid an extra handshake round trip during
//! time-constrained iOS background refreshes.
//!
//! # Replay protection
//!
//! The server must perform these steps in order:
//!
//! 1. Look up the device's public keys by ID and call [`RequestToSign::verify`], which also
//!    rejects timestamps more than [`MAX_CLOCK_SKEW_SECONDS`] from server time.
//! 2. Insert `(device_id, nonce)` into a table with a unique constraint shared across all
//!    server instances, rejecting duplicates. This must run after signature verification so
//!    unauthenticated callers cannot fill the table or exhaust a device's nonces.
//! 3. Retain nonces for at least [`NONCE_RETENTION_SECONDS`], after which the timestamp check
//!    rejects replays on its own.
//!
//! Signing the method, path, and body hash prevents a captured signature from authorizing a
//! different request. Signing the host prevents a staging or test server from replaying
//! requests to production; the server must compare against its configured hostname rather than
//! the untrusted `Host` header. The path is signed verbatim before URL decoding.
//!
//! A device with clock skew receives the server timestamp and re-signs with the offset applied.
//! Accepting this offset from the server is safe because the resulting signatures remain valid
//! only for that server.

use rand_core::CryptoRng;
use sha2::{Digest, Sha256};

use crate::device::verify;
use crate::encoding::field_list;
use crate::{DeviceId, DeviceKeys, DevicePublicKeys, Error, Result};

/// How far a request's timestamp may be from the server's clock, in either direction.
pub const MAX_CLOCK_SKEW_SECONDS: i64 = 120;

/// How long the server remembers a nonce: a timestamp can be accepted from the start of the
/// window to its end, and one second covers rounding.
pub const NONCE_RETENTION_SECONDS: i64 = 2 * MAX_CLOCK_SKEW_SECONDS + 1;

/// The parts of a request that are signed.
#[derive(Clone, Copy, Debug)]
pub struct RequestToSign<'a> {
    /// The server's public host name, lowercase, with `:port` only if it isn't 443.
    pub host: &'a str,
    /// Uppercase, such as `POST`.
    pub method: &'a str,
    /// Exactly as sent, starting with `/` and including any `?query`.
    pub path_and_query: &'a str,
    pub device_id: DeviceId,
    /// Unix seconds.
    pub timestamp: i64,
    /// Random for every request, including a retry of the same one.
    pub nonce: [u8; 16],
    /// Exactly as sent; empty if there is none.
    pub body: &'a [u8],
}

impl RequestToSign<'_> {
    pub fn random_nonce(rng: &mut impl CryptoRng) -> [u8; 16] {
        let mut nonce = [0; 16];
        rng.fill_bytes(&mut nonce);
        nonce
    }

    fn message(&self) -> Vec<u8> {
        field_list(
            "daze request v1",
            &[
                self.host.as_bytes(),
                self.method.as_bytes(),
                self.path_and_query.as_bytes(),
                self.device_id.as_bytes(),
                &self.timestamp.to_be_bytes(),
                &self.nonce,
                &Sha256::digest(self.body),
            ],
        )
    }

    pub fn sign(&self, keys: &DeviceKeys) -> [u8; 64] {
        keys.sign(&self.message())
    }

    /// Verifies device ID, signature, and clock skew. Nonce uniqueness must be checked
    /// separately against the database.
    pub fn verify(&self, keys: &DevicePublicKeys, signature: &[u8; 64], now: i64) -> Result<()> {
        if self.device_id != keys.id() {
            return Err(Error::BadSignature);
        }
        verify(keys.signing(), &self.message(), signature)?;
        // Check clock skew after signature verification so unauthenticated callers do not learn
        // whether a device exists or trigger clock-skew responses.
        if self.timestamp.abs_diff(now) > MAX_CLOCK_SKEW_SECONDS.unsigned_abs() {
            return Err(Error::ClockSkew);
        }
        Ok(())
    }
}
