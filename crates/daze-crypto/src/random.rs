//! The one source of randomness. Every function that needs random bytes takes a
//! [`CryptoRng`], so tests can pass a repeatable one and production passes [`os_random`].

use getrandom::SysRng;
use rand_core::UnwrapErr;

/// The operating system's generator. It panics if the system can't supply random bytes:
/// there is no safe way to carry on without them.
pub type OsRandom = UnwrapErr<SysRng>;

pub fn os_random() -> OsRandom {
    UnwrapErr(SysRng)
}
