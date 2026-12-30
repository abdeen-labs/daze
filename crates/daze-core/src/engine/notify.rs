use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use super::{ChangeListener, ChangeSet};
use crate::error::{Error, Result};

/// How long to wait for more changes before telling the listener. Short enough that an edit
/// still seems to show at once.
const GATHER: Duration = Duration::from_millis(30);

#[derive(Default)]
struct State {
    listener: Option<Arc<dyn ChangeListener>>,
    pending: ChangeSet,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self) {
        loop {
            let mut state = self.lock();
            while state.pending.is_empty() && !state.closed {
                state = self
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            drop(state);
            thread::sleep(GATHER);

            let mut state = self.lock();
            if state.closed {
                return;
            }
            let changes = std::mem::take(&mut state.pending);
            let listener = state.listener.clone();
            // The listener is the app's code and may take its time, or call back in.
            drop(state);
            if let Some(listener) = listener.filter(|_| !changes.is_empty()) {
                let call = AssertUnwindSafe(|| listener.engine_changed(changes));
                if catch_unwind(call).is_err() {
                    log::warn!("the change listener panicked");
                }
            }
        }
    }
}

/// Tells the listener about changes from a thread of its own, one call for each burst.
pub(super) struct Notifier {
    shared: Arc<Shared>,
}

impl Notifier {
    pub fn start() -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        thread::Builder::new()
            .name("daze-changes".to_string())
            .spawn(move || worker.run())
            .map_err(|e| Error::Other(format!("couldn't start a thread: {e}")))?;
        Ok(Self { shared })
    }

    pub fn set_listener(&self, listener: Option<Arc<dyn ChangeListener>>) {
        let previous = {
            let mut state = self.shared.lock();
            if listener.is_none() {
                state.pending = ChangeSet::default();
            }
            std::mem::replace(&mut state.listener, listener)
        };
        // Outside the lock, because dropping it can run the app's code.
        drop(previous);
    }

    /// Never blocks for longer than it takes to note the change.
    pub fn notify(&self, changes: ChangeSet) {
        let mut state = self.shared.lock();
        if state.listener.is_some() && !changes.is_empty() {
            state.pending = state.pending | changes;
            self.shared.wake.notify_all();
        }
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        // The thread isn't waited for: the engine can be dropped from inside the listener,
        // and the thread would then be waiting for itself.
        self.shared.lock().closed = true;
        self.shared.wake.notify_all();
    }
}
