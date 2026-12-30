//! How a device proves itself to the server: it signs every request with its Ed25519 key.
//!
//! The signed message is the field list `daze request v1`, host, method, path and query,
//! device ID (16), timestamp (`i64` Unix seconds), nonce (16), SHA-256 of the body (32).
//!
//! # Why signatures and not a challenge that yields a session token
//!
//! A session token is a bearer secret: whoever reads one from a log, a proxy or a database
//! dump can act as the device until it expires. A signature is good for one request with one
//! body, there is nothing on the server worth stealing, and a background refresh with a few
//! seconds to run needs no extra round trip.
//!
//! # Replay
//!
//! The server must do all of this:
//!
//! 1. Look up the device's public keys by ID and call [`RequestToSign::verify`], which also
//!    refuses a timestamp more than [`MAX_CLOCK_SKEW_SECONDS`] from the server's clock.
//! 2. Then insert (device ID, nonce) into a table with a unique constraint, shared by all
//!    server instances, and refuse the request if it was there. Do this after verifying, so
//!    that strangers can't fill the table or burn a device's nonces.
//! 3. Keep each nonce for at least [`NONCE_RETENTION_SECONDS`]. By then the timestamp check
//!    refuses the request by itself.
//!
//! Signing the method, path and body hash stops a captured signature from authorizing
//! anything else. Signing the host stops a test server from replaying requests to the real
//! one; the server must compare against its configured name and not the `Host` header, which
//! the sender controls. The path is signed exactly as sent, before any decoding.
//!
//! A device whose clock is wrong is told the server's time and signs again with the
//! difference applied. Trusting the server with that is harmless: the signatures it could
//! provoke this way are only ever valid at that same server.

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

    /// The server's check of everything but the nonce's novelty, which needs its database.
    pub fn verify(&self, keys: &DevicePublicKeys, signature: &[u8; 64], now: i64) -> Result<()> {
        if self.device_id != keys.id() {
            return Err(Error::BadSignature);
        }
        verify(keys.signing(), &self.message(), signature)?;
        // Checked second so that only a real device learns the server thinks its clock is off.
        if self.timestamp.abs_diff(now) > MAX_CLOCK_SKEW_SECONDS.unsigned_abs() {
            return Err(Error::ClockSkew);
        }
        Ok(())
    }
}
