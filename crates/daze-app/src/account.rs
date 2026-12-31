//! Account membership, device management, and push notification handling.
//!
//! User-facing confirmation requirements are documented on the underlying [`SyncClient`]
//! methods. Async operations execute on the engine's Tokio runtime and can be awaited
//! from any executor.

use std::sync::Arc;

use daze_core::engine::ChangeSet;
use daze_sync::{
    DeviceId, DeviceInfo, Invite, InviteProgress, JoinProgress, Joining, PushEnvironment,
    PushNotice, PushOutcome, ReceivedAlert, RecoveryKeyDraft, ScannedMacCode, SyncClient,
    read_push,
};

use crate::driver::Core;
use crate::error::{Error, Result};
use crate::{App, SyncListener, SyncStatus};

/// Parsed outcome of an incoming push notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushResult {
    Alert {
        alert: ReceivedAlert,
        /// True if already delivered or dismissed on this device.
        already_handled: bool,
    },
    /// Remove delivered notifications matching these identifiers.
    Dismissed(Vec<String>),
    /// Background sync completed; listeners have been notified of changes.
    Synced,
}

impl App {
    fn core(&self) -> Result<&Arc<Core>> {
        self.core.as_ref().ok_or(Error::NoServer)
    }

    fn client(&self) -> Result<&SyncClient> {
        Ok(&self.core()?.client)
    }

    /// Runs `work` with the sync layer; see [`App::spawn`].
    async fn run<T, F>(&self, work: impl FnOnce(Arc<Core>) -> F) -> Result<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        self.spawn(work(self.core()?.clone())).await
    }

    pub fn sync_status(&self) -> SyncStatus {
        self.core
            .as_ref()
            .map_or_else(SyncStatus::default, |core| core.status())
    }

    /// Replaces the listener for sync.
    pub fn set_sync_listener(&self, listener: Option<Arc<dyn SyncListener>>) {
        if let Some(core) = &self.core {
            *core.listener.lock() = listener;
        }
    }

    /// Runs a full sync round immediately. Call on app foreground and network reconnect.
    /// No-op when not in an account.
    pub async fn sync_now(&self) -> Result<()> {
        self.run(|core| async move { core.run_round(false).await })
            .await
    }

    // ----- Joining -----

    pub fn draft_recovery_key(&self) -> Result<RecoveryKeyDraft> {
        Ok(self.client()?.draft_recovery_key())
    }

    /// See [`SyncClient::create_account`]. After a transient error, sync retries automatically.
    pub async fn create_account(
        &self,
        invite_code: Option<String>,
        name: String,
        recovery: Arc<RecoveryKeyDraft>,
    ) -> Result<()> {
        self.run(|core| async move {
            let created = core
                .client
                .create_account(invite_code.as_deref(), &name, &recovery)
                .await;
            core.settle(created)
        })
        .await
    }

    /// See [`SyncClient::recover`].
    pub async fn recover(&self, recovery_key: String, name: String) -> Result<()> {
        self.run(|core| async move {
            let recovered = core.client.recover(&recovery_key, &name).await;
            core.settle(recovered)
        })
        .await
    }

    /// See [`SyncClient::show_joining_code`].
    pub async fn show_joining_code(&self, name: String) -> Result<Joining> {
        self.run(|core| async move { Ok(core.client.show_joining_code(&name).await?) })
            .await
    }

    /// See [`SyncClient::scan_invite`].
    pub fn scan_invite(&self, code: &str, name: &str) -> Result<Joining> {
        Ok(self.client()?.scan_invite(code, name)?)
    }

    /// See [`SyncClient::check_joining`].
    pub async fn check_joining(
        &self,
        joining: Arc<tokio::sync::Mutex<Joining>>,
    ) -> Result<JoinProgress> {
        self.run(|core| async move {
            let progress = core
                .client
                .check_joining(&mut *joining.lock().await)
                .await?;
            if progress == JoinProgress::Joined {
                core.settle(Ok(()))?;
            }
            Ok(progress)
        })
        .await
    }

    /// See [`SyncClient::cancel_joining`].
    pub async fn cancel_joining(&self, joining: Arc<tokio::sync::Mutex<Joining>>) -> Result<()> {
        self.run(
            |core| async move { Ok(core.client.cancel_joining(&*joining.lock().await).await?) },
        )
        .await
    }

    // ----- Approving devices -----

    /// See [`SyncClient::scan_mac_code`].
    pub fn scan_mac_code(&self, code: &str) -> Result<ScannedMacCode> {
        Ok(self.client()?.scan_mac_code(code)?)
    }

    /// See [`SyncClient::approve_mac`].
    pub async fn approve_mac(
        &self,
        code: Arc<tokio::sync::Mutex<ScannedMacCode>>,
    ) -> Result<DeviceId> {
        self.run(|core| async move { Ok(core.client.approve_mac(&mut *code.lock().await).await?) })
            .await
    }

    /// See [`SyncClient::show_invite`].
    pub async fn show_invite(&self) -> Result<Invite> {
        self.run(|core| async move { Ok(core.client.show_invite().await?) })
            .await
    }

    /// See [`SyncClient::check_invite`].
    pub async fn check_invite(
        &self,
        invite: Arc<tokio::sync::Mutex<Invite>>,
    ) -> Result<InviteProgress> {
        self.run(
            |core| async move { Ok(core.client.check_invite(&mut *invite.lock().await).await?) },
        )
        .await
    }

    /// See [`SyncClient::cancel_invite`].
    pub async fn cancel_invite(&self, invite: Arc<tokio::sync::Mutex<Invite>>) -> Result<()> {
        self.run(|core| async move { Ok(core.client.cancel_invite(&*invite.lock().await).await?) })
            .await
    }

    // ----- Devices -----

    /// See [`SyncClient::devices`].
    pub async fn devices(&self) -> Result<Vec<DeviceInfo>> {
        self.run(|core| async move { Ok(core.client.devices().await?) })
            .await
    }

    /// See [`SyncClient::acknowledge_devices`].
    pub async fn acknowledge_devices(&self, devices: Vec<DeviceId>) -> Result<()> {
        self.run(|core| async move {
            core.client.acknowledge_devices(&devices).await?;
            core.check_new_devices()
        })
        .await
    }

    /// See [`SyncClient::rename_this_device`].
    pub async fn rename_this_device(&self, name: String) -> Result<()> {
        self.run(|core| async move { Ok(core.client.rename_this_device(&name).await?) })
            .await
    }

    /// See [`SyncClient::removal_needs_recovery_key`].
    pub async fn removal_needs_recovery_key(&self, device: DeviceId) -> Result<bool> {
        self.run(|core| async move { Ok(core.client.removal_needs_recovery_key(device).await?) })
            .await
    }

    /// See [`SyncClient::remove_device`].
    pub async fn remove_device(
        &self,
        device: DeviceId,
        new_recovery_key: Option<Arc<RecoveryKeyDraft>>,
    ) -> Result<()> {
        self.run(|core| async move {
            let key = new_recovery_key.as_deref();
            let removed = core.client.remove_device(device, key).await;
            // Wake even on error so the next round resumes any interrupted rotation and reconciles
            // state.
            core.wake_fully();
            Ok(removed?)
        })
        .await
    }

    /// See [`SyncClient::replace_recovery_key`].
    pub async fn replace_recovery_key(&self, new: Arc<RecoveryKeyDraft>) -> Result<()> {
        self.run(|core| async move {
            let replaced = core.client.replace_recovery_key(&new).await;
            core.wake_fully();
            Ok(replaced?)
        })
        .await
    }

    // ----- Leaving -----

    /// Signs this device out while retaining local calendars, rules, and settings. See
    /// [`SyncClient::sign_out`].
    pub async fn sign_out(&self) -> Result<()> {
        self.run(|core| async move {
            let _round = core.pause_rounds().await;
            if let Err(error) = core.hand_back_alerts() {
                // Best-effort when already signed out; must not block clearing local sync state.
                if !core.client.is_signed_out()? {
                    return Err(error);
                }
                log::warn!("failed to persist alert state");
            }
            let signed_out = core.client.sign_out().await;
            core.settle(signed_out)
        })
        .await
    }

    /// Permanently deletes the account for all devices. **Irreversible.**
    pub async fn delete_account(&self) -> Result<()> {
        self.run(|core| async move {
            let _round = core.pause_rounds().await;
            core.hand_back_alerts()?;
            let deleted = core.client.delete_account().await;
            core.settle(deleted)
        })
        .await
    }

    // ----- Push notifications -----

    /// See [`SyncClient::set_push_token`].
    pub async fn set_push_token(&self, token: Vec<u8>, environment: PushEnvironment) -> Result<()> {
        self.run(|core| async move { Ok(core.client.set_push_token(&token, environment).await?) })
            .await
    }

    /// See [`SyncClient::remove_push_token`].
    pub async fn remove_push_token(&self) -> Result<()> {
        self.run(|core| async move { Ok(core.client.remove_push_token().await?) })
            .await
    }

    /// Processes a push notification JSON payload and completes any triggered fetches.
    pub async fn handle_push(&self, payload: Vec<u8>) -> Result<PushResult> {
        self.run(|core| async move {
            let notice = read_push(&payload)?;
            match core.client.handle_push(&notice).await? {
                PushOutcome::Alert {
                    alert,
                    already_handled,
                } => Ok(PushResult::Alert {
                    alert,
                    already_handled,
                }),
                PushOutcome::Dismissed(alerts) => {
                    core.engine.report(ChangeSet::ALERTS);
                    let ids = alerts.iter().flat_map(|alert| &alert.notification_ids);
                    Ok(PushResult::Dismissed(
                        ids.map(|id| id.to_string()).collect(),
                    ))
                }
                PushOutcome::Sync => {
                    if matches!(notice, PushNotice::Sync { google: true, .. }) {
                        let calendars = core.keys()?.google();
                        let named = core.client.calendars_in(&notice, &calendars)?;
                        core.refresh_named(&named).await;
                    }
                    core.run_round(false).await?;
                    Ok(PushResult::Synced)
                }
            }
        })
        .await
    }
}
