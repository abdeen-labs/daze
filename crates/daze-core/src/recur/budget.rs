//! A limit on the work one query may do.

use std::cell::Cell;

use crate::error::{Error, Result};

/// The most dates, times and rule periods one query may look at, however many rules and
/// overrides the series has. It bounds the time a hostile feed can take. A counted daily
/// rule, which has to be walked from its beginning, can still be more than 600 years old.
pub(super) const MAX_WORK: u32 = 250_000;

pub(super) fn too_much() -> Error {
    Error::InvalidRecurrence("the event repeats too often to expand".to_string())
}

/// Counts the work of one query. Loops charge it before they do the work.
#[derive(Debug, Default)]
pub(super) struct Budget(Cell<u32>);

impl Budget {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spend(&self, work: usize) -> Result<()> {
        let work = u32::try_from(work).unwrap_or(u32::MAX);
        self.0.set(self.0.get().saturating_add(work));
        if self.0.get() > MAX_WORK {
            return Err(too_much());
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn spent(&self) -> u32 {
        self.0.get()
    }
}
