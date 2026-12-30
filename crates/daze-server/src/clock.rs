//! The time, behind a trait so that tests can move it instead of sleeping.

use std::time::{SystemTime, UNIX_EPOCH};

use daze_proto::UnixSeconds;

pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> UnixSeconds;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> UnixSeconds {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as i64)
    }
}
