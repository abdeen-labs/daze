//! Background sync scheduler and round orchestration.
//!
//! Each round executes a full sync pass. Callers trigger immediate rounds via
//! [`crate::App::sync_now`], while a background loop triggers shortly after local changes
//! and periodically every few minutes. Rounds are serialized; callers arriving during an
//! active round coalesce onto the next one.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use daze_core::Engine;
use daze_core::engine::{ChangeListener, ChangeSet};
use daze_core::model::SourceKind;
use daze_core::store::StoreTransaction;
use daze_sync::{
    AlertIds, AlertPlan, AlertPlanner, BoxFuture, Membership, RecordSink, RemovalOutcome, State,
    SyncClient, SyncReport, alerts,
};
use tokio::sync::Notify;

use crate::alerts::{Fingerprints, Known, differ, fingerprints};
use crate::error::{Error, Result};
use crate::mirror;
use crate::notices::{Checked, ends_round};
use crate::state::{TransactionState, has, key, read, space, write};
use crate::status::{Attention, Phase, SyncStatus, Trouble};

/// Debounce window to coalesce rapid local edits before syncing.
const GATHER: Duration = Duration::from_secs(2);
/// Periodic poll interval for remote record changes (which do not send push notifications).
const EVERY: Duration = Duration::from_secs(5 * 60);
/// Initial retry backoff after a failure; doubles up to [`EVERY`].
const FIRST_RETRY: Duration = Duration::from_secs(15);
/// Initial per-calendar publish retry delay; doubles up to [`LONGEST_WAIT_SECONDS`].
const FIRST_WAIT_SECONDS: i64 = 60;
const LONGEST_WAIT_SECONDS: i64 = 60 * 60;
/// Rate-limits reciprocal alert re-publishing between two devices with diverging calendar
/// views to at most `RECHECKS` times per [`RECHECK_SECONDS`]. Immediate rechecks allow a
/// surviving device to restore alerts dropped when another device removes a calendar.
const RECHECKS: usize = 4;
const RECHECK_SECONDS: i64 = 60 * 60;

/// Poison-recovering mutex for state that cannot be left half-updated on panic.
#[derive(Default)]
pub(crate) struct Lock<T>(Mutex<T>);

impl<T> Lock<T> {
    pub fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Callback invoked on a background thread with no internal locks held.
pub trait SyncListener: Send + Sync {
    fn sync_changed(&self, status: SyncStatus);
    /// Alerts dismissed on another device; remove matching local notifications.
    fn alerts_dismissed(&self, notification_ids: Vec<String>);
}

/// Per-calendar publish backoff state.
#[derive(Default, Clone, Copy)]
struct Wait {
    failures: u32,
    /// Unix seconds.
    until: i64,
    /// True if publishing failed with `TooManyCalendars`.
    is_full: bool,
}

pub(crate) struct Core {
    pub engine: Arc<Engine>,
    pub client: SyncClient,
    /// Cached account alert ID key while this device is a member.
    pub ids: Lock<Option<AlertIds>>,
    pub recent: Lock<HashMap<String, Known>>,
    pub channels_checked: Lock<Checked>,
    pub listener: Lock<Option<Arc<dyn SyncListener>>>,
    /// Host app's engine change listener, forwarded after sync wakeups.
    pub changes: Lock<Option<Arc<dyn ChangeListener>>>,
    status: Lock<SyncStatus>,
    waits: Lock<HashMap<String, Wait>>,
    /// Per-calendar recheck timestamps in Unix seconds.
    rechecked: Lock<HashMap<String, Vec<i64>>>,
    /// Serializes sync rounds.
    round: tokio::sync::Mutex<()>,
    /// Count of started full rounds and the last full round's error (if any).
    /// Lightweight `only_if_needed` rounds do not satisfy waiters for a full round.
    started: AtomicU64,
    last: Lock<Option<Error>>,
    wake: Arc<Notify>,
    is_full_round_due: AtomicBool,
}

impl Core {
    pub fn new(engine: Arc<Engine>, client: SyncClient) -> Arc<Self> {
        Arc::new(Self {
            engine,
            client,
            ids: Lock::default(),
            recent: Lock::default(),
            channels_checked: Lock::default(),
            listener: Lock::default(),
            changes: Lock::default(),
            status: Lock::new(SyncStatus {
                phase: Phase::NoAccount,
                ..SyncStatus::default()
            }),
            waits: Lock::default(),
            rechecked: Lock::default(),
            round: tokio::sync::Mutex::default(),
            started: AtomicU64::default(),
            last: Lock::default(),
            wake: Arc::default(),
            is_full_round_due: AtomicBool::default(),
        })
    }

    /// Runs a sync-state transaction that does not modify user-visible engine data.
    pub fn within<T>(
        &self,
        work: impl FnOnce(&StoreTransaction, &dyn State) -> daze_sync::Result<T>,
    ) -> Result<T> {
        let result: daze_sync::Result<T> = self
            .engine
            .transaction(|tx| Ok((work(tx, &TransactionState(tx))?, ChangeSet::default())));
        Ok(result?)
    }

    /// Returns the account's alert ID key, or `None` when not in an account.
    pub fn alert_ids(&self) -> Result<Option<AlertIds>> {
        if let Some(ids) = &*self.ids.lock() {
            return Ok(Some(ids.clone()));
        }
        if !self.within(|tx, _| Ok(has(tx, key::ON)?))? {
            return Ok(None);
        }
        let ids = match self.client.alert_ids() {
            // Account Keychain item is missing; treat as signed out.
            Err(daze_sync::Error::NotSetUp) => return Ok(None),
            ids => ids?,
        };
        *self.ids.lock() = Some(ids.clone());
        Ok(Some(ids))
    }

    pub fn require_ids(&self) -> Result<AlertIds> {
        Ok(self.alert_ids()?.ok_or(daze_sync::Error::NotSetUp)?)
    }

    // ----- Status -----

    pub fn status(&self) -> SyncStatus {
        self.status.lock().clone()
    }

    /// Loads current sync phase and persisted attention items locally without network I/O.
    pub fn load_status(&self) -> Result<()> {
        let phase = match self.client.membership()? {
            Membership::None => Phase::NoAccount,
            Membership::Unfinished => Phase::SettingUp,
            Membership::Member => {
                let is_ready =
                    self.within(|tx, _| Ok(has(tx, key::ON)? && !has(tx, key::JOINING)?))?;
                if is_ready {
                    Phase::Member
                } else {
                    Phase::SettingUp
                }
            }
        };
        let findings: Option<Vec<Attention>> =
            self.within(|tx, _| Ok(read(tx, space::APP, key::FINDINGS)?))?;
        self.set_status(|status| {
            status.phase = phase;
            status.attention = match phase {
                Phase::Member | Phase::SettingUp => findings.unwrap_or_default(),
                _ => Vec::new(),
            };
        });
        Ok(())
    }

    fn set_status(&self, change: impl FnOnce(&mut SyncStatus)) {
        let status = {
            let mut status = self.status.lock();
            let before = status.clone();
            change(&mut status);
            if *status == before {
                return;
            }
            status.clone()
        };
        let listener = self.listener.lock().clone();
        if let Some(listener) = listener {
            listener.sync_changed(status);
        }
    }

    /// Updates persisted attention items so they survive restarts. Updates in-memory
    /// status even if persisting to SQLite fails.
    fn change_attention(&self, change: impl Fn(&mut Vec<Attention>)) -> Result<()> {
        let change = |attention: &mut Vec<Attention>| {
            change(attention);
            attention.sort();
            attention.dedup();
        };
        let stored = self.within(|tx, _| {
            let mut attention = read(tx, space::APP, key::FINDINGS)?.unwrap_or_default();
            change(&mut attention);
            write(tx, space::APP, key::FINDINGS, &attention)?;
            Ok(attention)
        });
        self.set_status(|status| match &stored {
            Ok(attention) => status.attention.clone_from(attention),
            Err(_) => change(&mut status.attention),
        });
        stored.map(|_| ())
    }

    fn add_attention(&self, one: Attention) -> Result<()> {
        self.change_attention(|attention| attention.push(one.clone()))
    }

    /// Returns true if an unacknowledged device list tampering alarm is persisted.
    pub fn has_alarm(&self) -> Result<bool> {
        let findings: Option<Vec<Attention>> =
            self.within(|tx, _| Ok(read(tx, space::APP, key::FINDINGS)?))?;
        Ok(findings.is_some_and(|all| all.contains(&Attention::DeviceListAlarm)))
    }

    /// Clears `DeviceListAlarm` after explicit user review or removal, provided the current
    /// roster is no longer alarming. Never cleared automatically so a transiently valid
    /// roster cannot mask earlier tampering.
    pub fn end_alarm(&self) -> Result<()> {
        if self.client.known_devices()?.is_alarming {
            return Ok(());
        }
        self.change_attention(|all| all.retain(|one| *one != Attention::DeviceListAlarm))
    }

    // ----- Rounds -----

    /// Runs a sync round (or skips if `only_if_needed` and nothing is queued locally).
    /// Concurrent callers wait and share the outcome of the next completed full round.
    pub async fn run_round(self: &Arc<Self>, only_if_needed: bool) -> Result<()> {
        let asked = self.started.load(Ordering::SeqCst);
        let _round = self.round.lock().await;
        if self.started.load(Ordering::SeqCst) > asked {
            // A full round started and finished while we waited.
            return match &*self.last.lock() {
                Some(error) => Err(error.clone()),
                None => Ok(()),
            };
        }
        if !only_if_needed {
            self.started.fetch_add(1, Ordering::SeqCst);
        }
        let result = self.round(only_if_needed).await;
        if !only_if_needed {
            *self.last.lock() = result.as_ref().err().cloned();
        }
        self.set_status(|status| status.is_syncing = false);
        if let Err(error) = &result {
            self.note_failure(error)?;
        }
        result
    }

    fn note_failure(&self, error: &Error) -> Result<()> {
        use daze_sync::Error as E;
        let mut trouble = Some(Trouble::Failed);
        if let Error::Sync(error) = error {
            log::warn!("sync failed: {error}");
            let attention = match error {
                E::RemovedFromRoster => Some(Attention::RemovedFromAccount),
                E::DeviceRemoved => Some(Attention::ServerSaysRemoved),
                E::NotRecognized => Some(Attention::NotRecognized),
                E::PairAgain => Some(Attention::PairAgain),
                E::RosterNotTrusted => Some(Attention::DeviceListAlarm),
                _ => None,
            };
            if let Some(attention) = attention {
                self.add_attention(attention)?;
                trouble = None;
            }
            match error {
                E::Offline => trouble = Some(Trouble::Offline),
                E::Busy { .. } | E::Frozen { .. } => trouble = Some(Trouble::ServerBusy),
                E::SecretsUnavailable => trouble = Some(Trouble::SecretsUnavailable),
                _ => {}
            }
        } else {
            log::warn!("sync failed due to engine error");
        }
        // Surface any roster alarm that was recorded before the round failed.
        let list = self.client.known_devices();
        if list.is_ok_and(|list| list.is_alarming) {
            self.add_attention(Attention::DeviceListAlarm)?;
        }
        self.set_status(|status| status.trouble = trouble);
        Ok(())
    }

    async fn round(self: &Arc<Self>, only_if_needed: bool) -> Result<()> {
        match self.client.membership()? {
            Membership::None => return self.load_status(),
            Membership::Unfinished => {
                self.set_status(|status| {
                    status.phase = Phase::SettingUp;
                    status.is_syncing = true;
                });
                self.client.finish_setup().await?;
            }
            Membership::Member => {}
        }
        let (is_on, is_joining) =
            self.within(|tx, _| Ok((has(tx, key::ON)?, has(tx, key::JOINING)?)))?;
        if !is_on {
            self.begin_membership()?;
        }
        let is_joining = is_joining || !is_on;
        if !is_joining {
            mirror::drain(&self.engine)?;
            self.compare_plans()?;
            if only_if_needed && !self.within(|_, state| alerts::anything_waiting(state))? {
                return Ok(());
            }
        }
        self.set_status(|status| {
            status.is_syncing = true;
            status.phase = if is_joining {
                Phase::SettingUp
            } else {
                Phase::Member
            };
        });
        self.exchange().await?;
        if is_joining {
            mirror::bootstrap(&self.engine)?;
            self.set_status(|status| status.phase = Phase::Member);
            self.exchange().await?;
        }
        self.compare_plans()?;
        self.publish().await?;
        self.check_channels().await?;
        let now = self.engine.now().as_second();
        self.set_status(|status| {
            status.trouble = None;
            status.synced_at = Some(now);
        });
        Ok(())
    }

    /// Exchanges records with the server and processes the resulting sync report.
    async fn exchange(&self) -> Result<()> {
        let report = self.client.sync(&Sink(self)).await?;
        let mut incomplete = report.incomplete.clone();
        let (is_unfinished, is_repair) = (report.removal_unfinished, report.repair_unfinished);
        let needs_update = report.needs_update;
        // Record warnings first so subsequent failures cannot suppress them.
        self.absorb(report)?;
        if is_unfinished {
            // User already confirmed this removal; resume automatically.
            if self.client.resume_removal().await? == Some(RemovalOutcome::ConfirmAgain) {
                self.add_attention(Attention::RemovalUnfinished)?;
            } else {
                if is_repair {
                    self.end_alarm()?;
                }
                let mut report = self.client.sync(&Sink(self)).await?;
                incomplete = report.incomplete.clone();
                // Preserve `needs_update` since only the sync that fetched the record saw it.
                report.needs_update |= needs_update;
                self.absorb(report)?;
            }
        }
        incomplete.map_or(Ok(()), |error| Err(error.into()))
    }

    /// Applies a sync report, persisting user-facing attention items before fallible work.
    fn absorb(&self, report: SyncReport) -> Result<()> {
        if report.key_changed {
            *self.ids.lock() = None;
            self.recent.lock().clear();
            self.channels_checked.lock().forget();
        }
        let mut attention = Vec::new();
        let mut note = |is_so: bool, what: Attention| {
            if is_so {
                attention.push(what);
            }
        };
        note(report.roster_alarm, Attention::DeviceListAlarm);
        note(report.unlisted_devices, Attention::UnlistedDevices);
        note(report.recovery_key_exposed, Attention::RecoveryKeyExposed);
        note(report.removal_needed, Attention::RemovalNeeded);
        note(report.needs_update, Attention::UpdateNeeded);
        note(
            !report.dropped_devices.is_empty(),
            Attention::DevicesLeftOut(report.dropped_devices),
        );
        note(
            !report.new_devices.is_empty(),
            Attention::NewDevices(report.new_devices),
        );
        let is_unfinished = report.removal_unfinished;
        let shown = self.change_attention(|all| {
            // All other items represent live state and are re-emitted on every report.
            all.retain(|one| match one {
                // Persists until acknowledged via review or removal.
                Attention::DeviceListAlarm => true,
                // Updated during alert publishing rather than record exchange.
                Attention::TooManyCalendars => true,
                // Re-evaluated when resumption is attempted.
                Attention::RemovalUnfinished => is_unfinished,
                _ => false,
            });
            all.extend(attention.iter().cloned());
        });
        if report.key_changed || report.one_offs_changed || !report.dismissed.is_empty() {
            self.engine.report(ChangeSet::ALERTS);
        }
        let dismissed: Vec<String> = report
            .dismissed
            .iter()
            .flat_map(|alert| &alert.notification_ids)
            .map(|id| id.to_string())
            .collect();
        self.withdraw(dismissed);
        shown?;
        let ids = self.require_ids()?;
        let keys = self.keys()?;
        self.within(|tx, _| {
            for (key, _) in keys.iter() {
                if report.alert_sets_changed.contains(&ids.calendar(key)) {
                    tx.put_state(space::RECHECK, key, b"")?;
                }
            }
            Ok(())
        })
    }

    pub fn withdraw(&self, notification_ids: Vec<String>) {
        let listener = self.listener.lock().clone();
        if let Some(listener) = listener.filter(|_| !notification_ids.is_empty()) {
            listener.alerts_dismissed(notification_ids);
        }
    }

    // ----- Alerts -----

    /// Queues calendars whose planned alerts differ from the last published snapshot.
    fn compare_plans(&self) -> Result<()> {
        let planned = self.plan_all()?;
        let now = self.engine.now().as_second();
        self.within(|tx, state| {
            for (key, alerts) in &planned.by_key {
                let published: Fingerprints = read(tx, space::PLANS, key)?.unwrap_or_default();
                if differ(&published, &fingerprints(alerts), now) {
                    alerts::request_publishing(state, key)?;
                }
            }
            for (key, _) in tx.states(space::PLANS)? {
                if planned.keys.ids(&key).is_empty() {
                    alerts::request_publishing(state, &key)?;
                }
            }
            for (key, _) in tx.states(space::RECHECK)? {
                let mut rechecked = self.rechecked.lock();
                let times = rechecked.entry(key.clone()).or_default();
                times.retain(|at| now < at + RECHECK_SECONDS);
                if times.len() < RECHECKS {
                    times.push(now);
                    tx.delete_state(space::RECHECK, &key)?;
                    alerts::request_publishing(state, &key)?;
                }
            }
            Ok(())
        })
    }

    /// Publishes queued calendars. An unreachable calendar backs off without blocking others.
    async fn publish(self: &Arc<Self>) -> Result<()> {
        let now = self.engine.now().as_second();
        for key in self.within(|_, state| alerts::unpublished(state))? {
            let wait = self.waits.lock().get(&key).copied().unwrap_or_default();
            if now < wait.until {
                continue;
            }
            let planner = Planner {
                core: self,
                planned: Lock::default(),
            };
            match self.client.publish_alerts(&key, &planner).await {
                Ok(_) => {
                    self.waits.lock().remove(&key);
                    let is_gone = self.keys()?.ids(&key).is_empty();
                    let published = std::mem::take(&mut *planner.planned.lock());
                    self.within(|tx, _| {
                        if is_gone {
                            tx.delete_state(space::PLANS, &key)?;
                        } else {
                            write(tx, space::PLANS, &key, &published)?;
                        }
                        Ok(())
                    })?;
                    if is_gone {
                        self.drop_channels(&key).await?;
                    }
                }
                Err(error) if ends_round(&error) => return Err(error.into()),
                Err(error) => {
                    log::warn!("failed to publish calendar alerts: {error}");
                    let seconds = FIRST_WAIT_SECONDS << wait.failures.min(6);
                    let wait = Wait {
                        failures: wait.failures + 1,
                        until: now + seconds.min(LONGEST_WAIT_SECONDS),
                        is_full: error == daze_sync::Error::TooManyCalendars,
                    };
                    self.waits.lock().insert(key, wait);
                }
            }
        }
        let is_full = self.waits.lock().values().any(|wait| wait.is_full);
        self.change_attention(|attention| {
            attention.retain(|one| *one != Attention::TooManyCalendars);
            if is_full {
                attention.push(Attention::TooManyCalendars);
            }
        })
    }

    /// Refreshes Google calendars named in a server push notification.
    pub async fn refresh_named(&self, keys: &[String]) {
        for key in keys {
            // Failures are non-fatal; calendars are also polled and surface errors in the sidebar.
            if self
                .engine
                .refresh_calendar(&key.as_str().into())
                .await
                .is_err()
            {
                log::warn!("failed to refresh calendar after push notification");
            }
        }
    }

    // ----- Background loop -----

    /// Signals the background loop after a local change.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Signals the background loop to execute a full sync round.
    pub fn wake_fully(&self) {
        self.is_full_round_due.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    /// Acquires the round lock so no sync round executes while held.
    pub async fn pause_rounds(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.round.lock().await
    }

    /// Resets cached sync state and refreshes status after membership transitions.
    pub fn settle(&self, result: daze_sync::Result<()>) -> Result<()> {
        *self.ids.lock() = None;
        self.recent.lock().clear();
        self.channels_checked.lock().forget();
        self.waits.lock().clear();
        self.rechecked.lock().clear();
        self.load_status()?;
        self.set_status(|status| {
            status.trouble = None;
            if status.phase == Phase::NoAccount {
                status.synced_at = None;
            }
        });
        self.engine.report(ChangeSet::ALERTS);
        self.wake_fully();
        Ok(result?)
    }

    /// Spawns the background sync loop; exits automatically when `Core` is dropped.
    pub fn start(self: &Arc<Self>) -> Result<()> {
        let core = Arc::downgrade(self);
        let wake = self.wake.clone();
        self.engine.runtime()?.spawn(run(core, wake));
        Ok(())
    }
}

async fn run(core: Weak<Core>, wake: Arc<Notify>) {
    let mut pause = Duration::ZERO;
    let mut failures = 0;
    loop {
        let is_change = tokio::select! {
            () = wake.notified() => true,
            () = tokio::time::sleep(pause) => false,
        };
        if is_change {
            tokio::time::sleep(GATHER).await;
        }
        let Some(core) = core.upgrade() else { return };
        let is_due = core.is_full_round_due.swap(false, Ordering::SeqCst);
        let result = core.run_round(is_change && !is_due).await;
        failures = if result.is_ok() { 0 } else { failures + 1 };
        pause = match failures {
            0 => EVERY,
            failures => (FIRST_RETRY * (1 << (failures - 1).min(5))).min(EVERY),
        };
    }
}

struct Sink<'a>(&'a Core);

impl RecordSink for Sink<'_> {
    fn receive(&self) -> daze_sync::Result<()> {
        mirror::receive(&self.0.engine)
    }
}

/// Fetches fresh calendar data and plans alerts for `AlertPlanner`.
struct Planner<'a> {
    core: &'a Core,
    /// Snapshot of planned alerts persisted on successful publish.
    planned: Lock<Fingerprints>,
}

impl AlertPlanner for Planner<'_> {
    fn plan<'a>(&'a self, key: &'a str) -> BoxFuture<'a, daze_sync::Result<AlertPlan>> {
        Box::pin(async move { Ok(self.fetch_and_plan(key).await?) })
    }
}

impl Planner<'_> {
    async fn fetch_and_plan(&self, key: &str) -> Result<AlertPlan> {
        let core = self.core;
        // Sync records first so alert rules and local events are up to date before planning.
        core.exchange().await?;
        let keys = core.keys()?;
        let mut only_own = false;
        for id in keys.ids(key) {
            match keys.calendar(id).map(|calendar| calendar.source) {
                Some(SourceKind::Google | SourceKind::Link) => {
                    core.engine.refresh_calendar(id).await?;
                }
                Some(SourceKind::ICloud | SourceKind::Birthdays) => only_own = true,
                _ => {}
            }
        }
        let mut planned = core.plan_all()?;
        if planned.keys.ids(key).is_empty() {
            return Ok(AlertPlan {
                through: i64::MAX,
                alerts: Vec::new(),
                only_own: true,
            });
        }
        let Some(alerts) = planned.by_key.remove(key) else {
            // Calendar exists locally but is currently unreadable; retry later without altering server state.
            return Err(daze_sync::Error::Busy { retry_after: None }.into());
        };
        *self.planned.lock() = fingerprints(&alerts);
        Ok(AlertPlan {
            through: planned.through,
            alerts,
            only_own,
        })
    }
}
