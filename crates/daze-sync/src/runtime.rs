//! Injectable clock, CSPRNG, and sleep primitives for deterministic testing.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rand_core::{Rng, TryCryptoRng, TryRng};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

type FillRandom = Arc<dyn Fn(&mut [u8]) + Send + Sync>;

#[derive(Clone)]
pub struct Runtime {
    /// Returns current Unix seconds.
    pub clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    /// Cryptographically secure RNG used for all keys and nonces.
    pub random: FillRandom,
    /// Sleeps between request retries.
    pub pause: Arc<dyn Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync>,
}

impl Runtime {
    /// Production runtime backed by system clock, OS CSPRNG, and `tokio::time::sleep`.
    pub fn system() -> Self {
        Self {
            clock: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs() as i64)
            }),
            random: Arc::new(|buffer| daze_crypto::os_random().fill_bytes(buffer)),
            pause: Arc::new(|duration| Box::pin(tokio::time::sleep(duration))),
        }
    }

    pub(crate) fn now(&self) -> i64 {
        (self.clock)()
    }

    pub(crate) fn rng(&self) -> Random {
        Random(self.random.clone())
    }

    pub(crate) fn random_bytes<const N: usize>(&self) -> [u8; N] {
        let mut bytes = [0; N];
        (self.random)(&mut bytes);
        bytes
    }
}

/// Adapts `FillRandom` to `rand_core::TryCryptoRng` for `daze_crypto`.
pub(crate) struct Random(FillRandom);

impl TryRng for Random {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut bytes = [0; 4];
        (self.0)(&mut bytes);
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut bytes = [0; 8];
        (self.0)(&mut bytes);
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, buffer: &mut [u8]) -> Result<(), Infallible> {
        (self.0)(buffer);
        Ok(())
    }
}

impl TryCryptoRng for Random {}
