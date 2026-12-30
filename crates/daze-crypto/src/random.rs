//! Randomness abstraction. Functions needing entropy accept a [`CryptoRng`] so tests can pass
//! a deterministic generator and production uses [`os_random`].

use getrandom::SysRng;
use rand_core::UnwrapErr;

/// OS CSPRNG wrapper. Panics if the OS cannot provide entropy, since continuing without
/// secure randomness is unsafe.
pub type OsRandom = UnwrapErr<SysRng>;

pub fn os_random() -> OsRandom {
    UnwrapErr(SysRng)
}
