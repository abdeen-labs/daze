//! Rate limits: token buckets in memory.
//!
//! They are per instance, so two instances during a deploy allow twice as much for a moment,
//! and a restart forgets them. That is fine for keeping one client from drowning the others;
//! nothing else relies on them.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};

use daze_crypto::DeviceId;

use crate::error::{ApiError, Result};

/// Never more than this many buckets, each of which takes a few dozen bytes.
const MAX_BUCKETS: usize = 50_000;

/// How often a map that is full may be searched for buckets that aren't needed anymore.
const PRUNE_INTERVAL_SECONDS: i64 = 10;

#[derive(Debug, Clone, Copy)]
pub struct Rate {
    /// How many requests may come at once.
    pub burst: u32,
    pub per_second: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct RateLimits {
    /// Every request but Google's and health checks, by address.
    pub per_address: Rate,
    /// Signed requests, by device.
    pub per_device: Rate,
    /// Creating accounts, opening pairing sessions and recovering, by address. These need no
    /// account, or an account's secret could be guessed at.
    pub newcomers: Rate,
    /// Google's notices, by address.
    pub google: Rate,
}

impl Default for RateLimits {
    /// Sized for one user's few devices behind one home address, with room for a rotation
    /// or a first sync, which are the largest bursts there are.
    fn default() -> Self {
        Self {
            per_address: Rate {
                burst: 600,
                per_second: 20.0,
            },
            per_device: Rate {
                burst: 300,
                per_second: 10.0,
            },
            newcomers: Rate {
                burst: 20,
                per_second: 1.0 / 15.0,
            },
            google: Rate {
                burst: 1_000,
                per_second: 50.0,
            },
        }
    }
}

/// Tokens left, and when that was.
#[derive(Clone, Copy)]
struct Level {
    tokens: f64,
    at: i64,
}

struct Buckets<K> {
    rate: Rate,
    capacity: usize,
    state: Mutex<State<K>>,
}

struct State<K> {
    levels: HashMap<K, Level>,
    /// Shared by all keys that there is no room for. Only during an attack from very many
    /// addresses do strangers share a limit, while everyone who was there before keeps theirs.
    overflow: Level,
    pruned_at: i64,
}

impl<K: Hash + Eq> Buckets<K> {
    fn new(rate: Rate, capacity: usize) -> Self {
        Self {
            rate,
            capacity,
            state: Mutex::new(State {
                levels: HashMap::new(),
                overflow: Level {
                    tokens: f64::from(rate.burst),
                    at: 0,
                },
                pruned_at: i64::MIN,
            }),
        }
    }

    fn tokens(&self, level: Level, now: i64) -> f64 {
        let elapsed = now.saturating_sub(level.at).max(0) as f64;
        (level.tokens + elapsed * self.rate.per_second).min(f64::from(self.rate.burst))
    }

    fn take(&self, key: K, now: i64) -> Result<()> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let state = &mut *state;
        if state.levels.len() >= self.capacity
            && !state.levels.contains_key(&key)
            && now.saturating_sub(state.pruned_at) >= PRUNE_INTERVAL_SECONDS
        {
            state.pruned_at = now;
            // A bucket that is full again is the same as none.
            state
                .levels
                .retain(|_, level| self.tokens(*level, now) < f64::from(self.rate.burst));
        }
        let has_room = state.levels.len() < self.capacity;
        let level = match state.levels.entry(key) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) if has_room => entry.insert(Level {
                tokens: f64::from(self.rate.burst),
                at: now,
            }),
            Entry::Vacant(_) => &mut state.overflow,
        };
        let tokens = self.tokens(*level, now);
        level.at = now;
        if tokens < 1.0 {
            level.tokens = tokens;
            let wait = ((1.0 - tokens) / self.rate.per_second).ceil();
            return Err(ApiError::rate_limited((wait as u32).max(1)));
        }
        level.tokens = tokens - 1.0;
        Ok(())
    }
}

/// An IPv4 address, or an IPv6 /56.
///
/// A single IPv6 host can use any address of its /64, and home connections usually get a /56,
/// so anything narrower would let one person have hundreds of limits. A mobile carrier gives
/// each phone its own /64, so here up to 256 phones may share a limit, which the limits have
/// room for. Whoever has a wider network, such as a /48, gets 256 limits and no more.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ClientAddress([u8; 8]);

impl ClientAddress {
    /// For requests whose address isn't known. They share one bucket.
    pub const UNKNOWN: Self = Self([0; 8]);
}

impl From<IpAddr> for ClientAddress {
    fn from(address: IpAddr) -> Self {
        Self(match address.to_canonical() {
            IpAddr::V4(v4) => {
                let [a, b, c, d] = v4.octets();
                [a, b, c, d, 0, 0, 0, 4]
            }
            IpAddr::V6(v6) => {
                let [a, b, c, d, e, f, g, ..] = v6.octets();
                [a, b, c, d, e, f, g, 6]
            }
        })
    }
}

pub(crate) struct Limiter {
    addresses: Buckets<ClientAddress>,
    devices: Buckets<[u8; 16]>,
    newcomers: Buckets<ClientAddress>,
    google: Buckets<ClientAddress>,
}

impl Limiter {
    pub fn new(limits: &RateLimits) -> Self {
        Self {
            addresses: Buckets::new(limits.per_address, MAX_BUCKETS),
            devices: Buckets::new(limits.per_device, MAX_BUCKETS),
            newcomers: Buckets::new(limits.newcomers, MAX_BUCKETS),
            google: Buckets::new(limits.google, MAX_BUCKETS),
        }
    }

    pub fn address(&self, address: ClientAddress, now: i64) -> Result<()> {
        self.addresses.take(address, now)
    }

    pub fn device(&self, device: DeviceId, now: i64) -> Result<()> {
        self.devices.take(*device.as_bytes(), now)
    }

    pub fn newcomer(&self, address: ClientAddress, now: i64) -> Result<()> {
        self.newcomers.take(address, now)
    }

    pub fn google(&self, address: ClientAddress, now: i64) -> Result<()> {
        self.google.take(address, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: Rate = Rate {
        burst: 2,
        per_second: 0.5,
    };

    #[test]
    fn a_bucket_empties_and_fills_up_again_for_each_key() {
        let buckets = Buckets::new(RATE, 100);
        assert!(buckets.take(1, 100).is_ok());
        assert!(buckets.take(1, 100).is_ok());
        assert!(buckets.take(1, 100).is_err());
        assert!(buckets.take(2, 100).is_ok());
        assert!(buckets.take(1, 101).is_err());
        assert!(buckets.take(1, 102).is_ok());
        assert!(buckets.take(1, 102).is_err());
    }

    #[test]
    fn cycling_through_addresses_never_grows_the_map_past_its_bound() {
        let buckets = Buckets::new(RATE, 100);
        assert!(buckets.take(0, 1_000).is_ok());
        let mut accepted = 0;
        for key in 1..10_000 {
            accepted += i32::from(buckets.take(key, 1_000).is_ok());
            assert!(buckets.state.lock().unwrap().levels.len() <= 100);
        }
        // The 99 that found room, and what the shared bucket holds.
        assert_eq!(accepted, 99 + 2);
        // Who was there before is not affected.
        assert!(buckets.take(0, 1_000).is_ok());
    }

    #[test]
    fn a_full_map_is_searched_once_per_interval_and_makes_room_again() {
        let buckets = Buckets::new(RATE, 10);
        for key in 0..20 {
            let _ = buckets.take(key, 1_000);
        }
        assert_eq!(buckets.state.lock().unwrap().pruned_at, 1_000);
        // By now all buckets are full again, but it is too early to look.
        let _ = buckets.take(100, 1_009);
        assert_eq!(buckets.state.lock().unwrap().levels.len(), 10);
        let _ = buckets.take(100, 1_010);
        let state = buckets.state.lock().unwrap();
        assert_eq!((state.levels.len(), state.pruned_at), (1, 1_010));
    }

    #[test]
    fn addresses_of_one_ipv6_network_count_as_one() {
        let key = |text: &str| ClientAddress::from(text.parse::<IpAddr>().unwrap());
        assert!(key("2001:db8::1") == key("2001:db8::2"));
        assert!(key("2001:db8::1") == key("2001:db8:0:ff::1"));
        assert!(key("2001:db8::1") != key("2001:db8:0:100::1"));
        assert!(key("::ffff:192.0.2.1") == key("192.0.2.1"));
        assert!(key("192.0.2.1") != key("192.0.2.2"));
    }
}
