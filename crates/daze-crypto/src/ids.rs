//! Distinct 16-byte identifier newtypes preventing cross-type mix-ups.

use std::fmt;
use std::str::FromStr;

use rand_core::CryptoRng;

use crate::{Error, Result};

macro_rules! id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        ///
        /// The text form is 32 lowercase hexadecimal characters.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name([u8; 16]);

        impl $name {
            pub const fn from_bytes(bytes: [u8; 16]) -> Self {
                Self(bytes)
            }

            pub const fn as_bytes(&self) -> &[u8; 16] {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({self})", stringify!($name))
            }
        }

        impl FromStr for $name {
            type Err = Error;

            fn from_str(text: &str) -> Result<Self> {
                parse_hex(text).map(Self)
            }
        }
    };
}

id! {
    /// Account identifier. Generated randomly by the creating device before contacting the
    /// server so everything sealed during setup is bound to it.
    AccountId
}
id! {
    /// Device identifier: first 16 bytes of SHA-256 over the device's two public keys,
    /// preventing the server from substituting different keys under the same ID.
    DeviceId
}
id! {
    /// Encrypted record identifier (HMAC of kind and key). See [`crate::IdKey::record_id`].
    RecordId
}
id! {
    /// Opaque calendar identifier. See [`crate::IdKey::calendar_id`].
    CalendarId
}
id! {
    /// Opaque alert identifier. Produced by `daze_core::alerts::alert_id`, or
    /// [`crate::IdKey::snoozed_alert_id`] for snoozed alerts.
    AlertId
}
id! {
    /// Random identifier for a single pairing session.
    PairingSessionId
}

impl AccountId {
    pub fn random(rng: &mut impl CryptoRng) -> Self {
        Self(random_16(rng))
    }
}

impl PairingSessionId {
    pub(crate) fn random(rng: &mut impl CryptoRng) -> Self {
        Self(random_16(rng))
    }
}

fn random_16(rng: &mut impl CryptoRng) -> [u8; 16] {
    let mut bytes = [0; 16];
    rng.fill_bytes(&mut bytes);
    bytes
}

/// Accepts only canonical lowercase hex so every ID has a single text form.
fn parse_hex(text: &str) -> Result<[u8; 16]> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err(Error::Malformed),
    };
    let text = text.as_bytes();
    if text.len() != 32 {
        return Err(Error::Malformed);
    }
    let mut out = [0; 16];
    for (byte, pair) in out.iter_mut().zip(text.as_chunks::<2>().0) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Ok(out)
}
