//! Application layer combining `daze-core` (local calendar engine) with `daze-sync`
//! (end-to-end encrypted multi-device sync).
//!
//! `daze-core` has no knowledge of sync servers, and `daze-sync` has no knowledge of
//! calendars. [`App`] bridges them across:
//!
//! - `keys`: cross-device stable calendar keys;
//! - `mirror`: bidirectional mirroring between SQLite rows and encrypted sync records;
//! - `alerts`: synced alert IDs, delivery/dismissal tracking, and alert publishing;
//! - `notices`: Google Calendar push watch channels via the sync server;
//! - `driver`: background sync scheduler and round execution;
//! - `account`: account lifecycle, device management, and push handling.
//!
//! Without a configured sync server, [`App`] delegates directly to [`Engine`] with zero
//! sync overhead or storage.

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

/// Configuration and dependencies for enabling sync.
pub struct SyncParts {
    pub address: ServerAddress,
    pub device: ThisDevice,
    pub secrets: Arc<dyn SecretStore>,
    pub wire: Arc<dyn Wire>,
    pub runtime: Runtime,
    /// When true, spawns the background sync loop; otherwise syncs only on explicit calls.
    pub in_background: bool,
}

/// Calendar engine with optional sync support.
pub struct App {
    engine: Arc<Engine>,
    core: Option<Arc<Core>>,
}

impl App {
    /// Opens the engine and optionally configures sync for `server` (`host` or `host:port`).
    pub fn open(
        path: impl AsRef<Path>,
        device_zone: &str,
        secrets: Arc<dyn SecretStore>,
        server: Option<(&str, ThisDevice)>,
    ) -> Result<Self> {
        // Validate server hostname before opening the database.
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
        let app = Self::with_parts(Arc::new(engine), sync)?;
        app.engine.start_mirroring()?;
        Ok(app)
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
            // Keychain may be locked at launch; the first sync round retries initialization.
            log::warn!("sync account status not yet initialized");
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

    /// Returns the underlying calendar engine for non-alert, non-sync operations.
    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    /// Replaces the engine change listener (use this rather than `engine().set_listener`).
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

    // ----- Refreshing -----

    /// Re-reads system calendars, refreshes all due calendars, and publishes any updated alerts.
    /// Waits for all work to finish before returning because iOS suspends the app shortly after.
    /// Still refreshes calendars when no sync server or account is configured.
    ///
    /// Execution continues even if the caller drops the future. Mid-run suspension loses no
    /// alerts: calendars with unpublished alerts remain queued for the next round.
    pub async fn refresh_everything(&self) -> Result<()> {
        let (engine, core) = (self.engine.clone(), self.core.clone());
        let work = async move {
            // EventKit queries are synchronous.
            let read = tokio::task::block_in_place(|| engine.system_calendars_changed());
            // Publish iCloud alerts without waiting for network sources, which may exhaust
            // the iOS background budget.
            let first = async {
                match &core {
                    Some(core) => core.run_round(false).await,
                    None => Ok(()),
                }
            };
            let (refreshed, first) = tokio::join!(engine.refresh_due_calendars(), first);
            first?;
            if let Some(core) = &core {
                // The first round may have planned a calendar before its refresh completed.
                core.run_round(true).await?;
            }
            read?;
            refreshed?;
            Ok(())
        };
        self.spawn(work).await
    }

    /// Spawns `work` on the engine's runtime so it finishes even if the caller drops the future.
    async fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T>> + Send + 'static,
    ) -> Result<T> {
        self.engine
            .runtime()?
            .spawn(work)
            .await
            .unwrap_or_else(|_| {
                let message = "background task interrupted".to_string();
                Err(daze_core::Error::Other(message).into())
            })
    }

    // ----- Alerts -----

    /// See [`Engine::pending_alerts`]. When in an account, filters out alerts delivered or
    /// dismissed locally or dismissed remotely, and includes snoozes from other devices.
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

    /// Dismisses an alert locally and across all synced devices.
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

    /// Resolves the local occurrence for an alert ID, or `None` when not in an account or
    /// when the alert/event is unknown locally. For pushed alerts, call [`App::handle_push`] first.
    pub fn alerted_event(&self, id: &str) -> Result<Option<(EventId, OccurrenceKey)>> {
        if let Some(core) = &self.core
            && let Some(ids) = core.alert_ids()?
        {
            return core.alerted_event(&ids, id);
        }
        Ok(None)
    }

    /// Snoozes an alert locally and across all synced devices.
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

/// Forwards engine change notifications to the host listener and wakes background sync.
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
