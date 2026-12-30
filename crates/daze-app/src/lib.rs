//! Daze as the app sees it: the calendar engine, kept in step with the user's other devices.
//!
//! `daze-core` knows nothing of the alert server, and `daze-sync` nothing of calendars. This
//! crate connects the two. [`App`] holds the engine and adds to it:
//!
//! - `keys`: what calendars are called on every device alike;
//! - `mirror`: the user's rules, settings, own calendars and events as encrypted records;
//! - `alerts`: alerts under the account's IDs, what became of them, and what is published;
//! - `notices`: Google's change notices through the server;
//! - `driver`: when all that happens;
//! - `account`: joining and leaving an account, and its devices.
//!
//! Opened without a server, it is just the engine. Nothing then runs, is stored or is sent that
//! wouldn't be without this crate.

#![forbid(unsafe_code)]

mod account;
mod alerts;
mod driver;
mod error;
mod keys;
mod mirror;
mod notices;
mod state;
mod status;

use std::path::Path;
use std::sync::Arc;

use daze_core::Engine;
use daze_core::engine::{AlertItem, ChangeListener, ChangeSet};
use daze_core::model::{EventId, OccurrenceKey};
use daze_core::platform::SecretStore;
use daze_sync::{HttpWire, Runtime, ServerAddress, SyncClient, ThisDevice, Wire};
use jiff::Timestamp;

pub use account::PushResult;
pub use daze_sync::open_alert;
pub use driver::SyncListener;
pub use error::{Error, Result};
pub use status::{Attention, Phase, SyncStatus, Trouble};

use driver::Core;
use state::EngineState;

/// Which alert server to use, and as what.
pub struct SyncParts {
    pub address: ServerAddress,
    pub device: ThisDevice,
    pub secrets: Arc<dyn SecretStore>,
    pub wire: Arc<dyn Wire>,
    pub runtime: Runtime,
    /// Sync after changes and every few minutes. Without it, only when asked.
    pub in_background: bool,
}

/// The engine, and sync if there is a server.
pub struct App {
    engine: Arc<Engine>,
    core: Option<Arc<Core>>,
}

impl App {
    /// `server` is a host name, or `None` for no sync.
    pub fn open(
        path: impl AsRef<Path>,
        device_zone: &str,
        secrets: Arc<dyn SecretStore>,
        server: Option<(&str, ThisDevice)>,
    ) -> Result<Self> {
        // First, so that a wrong address is found before anything is opened.
        let server = server
            .map(|(host, device)| Ok::<_, Error>((ServerAddress::new(host)?, device)))
            .transpose()?;
        let engine = Engine::open(path, device_zone, secrets.clone())?;
        let sync = match server {
            Some((address, device)) => Some(SyncParts {
                wire: Arc::new(HttpWire::new(address.clone())?),
                address,
                device,
                secrets,
                runtime: Runtime::system(),
                in_background: true,
            }),
            None => None,
        };
        Self::with_parts(Arc::new(engine), sync)
    }

    pub fn with_parts(engine: Arc<Engine>, sync: Option<SyncParts>) -> Result<Self> {
        let Some(parts) = sync else {
            return Ok(Self { engine, core: None });
        };
        let client = SyncClient::new(
            &parts.address,
            parts.device,
            parts.secrets,
            Arc::new(EngineState(engine.clone())),
            parts.wire,
            parts.runtime,
        );
        let core = Core::new(engine.clone(), client);
        if core.load_status().is_err() {
            // The Keychain can be locked at launch. The first round finds out.
            log::warn!("it isn't known yet whether this device is in an account");
        }
        engine.set_listener(Arc::new(Changes(Arc::downgrade(&core))));
        if parts.in_background {
            core.start()?;
        }
        Ok(Self {
            engine,
            core: Some(core),
        })
    }

    /// For everything that isn't about alerts or sync.
    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    /// Replaces the listener for changes. Use this and not the engine's own.
    pub fn set_listener(&self, listener: Arc<dyn ChangeListener>) {
        match &self.core {
            Some(core) => *core.changes.lock() = Some(listener),
            None => self.engine.set_listener(listener),
        }
    }

    pub fn clear_listener(&self) {
        match &self.core {
            Some(core) => *core.changes.lock() = None,
            None => self.engine.clear_listener(),
        }
    }

    // ----- Alerts -----

    /// See [`Engine::pending_alerts`]. In an account, alerts that were delivered or dismissed on
    /// this device or dismissed on another are left out, and those snoozed on another are in.
    pub fn pending_alerts(
        &self,
        from: Timestamp,
        to: Timestamp,
        limit: usize,
    ) -> Result<Vec<AlertItem>> {
        if let Some(core) = &self.core
            && let Some(ids) = core.alert_ids()?
        {
            return core.pending_alerts(&ids, from, to, limit);
        }
        Ok(self.engine.pending_alerts(from, to, limit)?)
    }

    /// See [`Engine::mark_alert_delivered`].
    pub fn mark_alert_delivered(&self, id: &str) -> Result<bool> {
        if let Some(core) = &self.core
            && let Some(ids) = core.alert_ids()?
        {
            return core.mark_alert_delivered(&ids, id);
        }
        Ok(self.engine.mark_alert_delivered(id)?)
    }

    /// Dismisses an alert, in an account on every device.
    pub fn dismiss_alert(&self, id: &str) -> Result<()> {
        if let Some(core) = &self.core
            && let Some(ids) = core.alert_ids()?
        {
            core.dismiss_alert(&ids, id)?;
            core.wake();
            return Ok(());
        }
        Ok(self.engine.dismiss_alert(id)?)
    }

    /// The occurrence that an alert is for, as this device has it. `None` without an account, or
    /// if this device doesn't know the alert or no longer has the event. For the notification of
    /// a push, [`App::handle_push`] has to have come first.
    pub fn alerted_event(&self, id: &str) -> Result<Option<(EventId, OccurrenceKey)>> {
        if let Some(core) = &self.core
            && let Some(ids) = core.alert_ids()?
        {
            return core.alerted_event(&ids, id);
        }
        Ok(None)
    }

    /// Snoozes an alert, in an account on every device.
    pub fn snooze_alert(
        &self,
        id: &str,
        event_id: &EventId,
        key: &OccurrenceKey,
        until: Timestamp,
    ) -> Result<()> {
        if let Some(core) = &self.core
            && let Some(ids) = core.alert_ids()?
        {
            core.snooze_alert(&ids, id, event_id, key, until)?;
            core.wake();
            return Ok(());
        }
        Ok(self.engine.snooze_alert(id, event_id, key, until)?)
    }
}

/// Passes changes on to the app, and wakes sync.
struct Changes(std::sync::Weak<Core>);

impl ChangeListener for Changes {
    fn engine_changed(&self, changes: ChangeSet) {
        let Some(core) = self.0.upgrade() else { return };
        let listener = core.changes.lock().clone();
        if let Some(listener) = listener {
            listener.engine_changed(changes);
        }
        core.wake();
    }
}
