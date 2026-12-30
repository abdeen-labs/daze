//! Account membership, device management, and push notification handling.
//!
//! User-facing confirmation requirements are documented on the underlying [`SyncClient`]
//! methods. Async operations execute on the engine's Tokio runtime and can be awaited
//! from any executor.

use std::sync::Arc;

use daze_core::engine::ChangeSet;
use daze_sync::{
    ConfirmedRecoveryKey, DeviceId, DeviceList, Invite, InviteProgress, JoinProgress, Joining,
    PushEnvironment, PushNotice, PushOutcome, ReceivedAlert, RecoveryKeyDraft, Removal,
    RemovalOutcome, ScannedMacCode, SyncClient, read_push,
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

    /// Spawns `work` on the engine's runtime so it finishes even if the caller drops the future.
    async fn run<T, F>(&self, work: impl FnOnce(Arc<Core>) -> F) -> Result<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let task = work(self.core()?.clone());
        match self.engine.runtime()?.spawn(task).await {
            Ok(result) => result,
            Err(_) => {
                let message = "background task interrupted".to_string();
                Err(daze_core::Error::Other(message).into())
            }
        }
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
        recovery: Arc<ConfirmedRecoveryKey>,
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

    /// See [`SyncClient::devices`]. Retains `is_alarming` until explicitly cleared by
    /// review or removal, even if a subsequent server roster verifies cleanly.
    pub async fn devices(&self) -> Result<DeviceList> {
        self.run(|core| async move {
            let mut list = core.client.devices().await?;
            list.is_alarming |= core.has_alarm()?;
            Ok(list)
        })
        .await
    }

    /// See [`SyncClient::mark_reviewed`]. Clears the device list alarm if `list.is_alarming`
    /// was set and the current roster is no longer untrusted.
    pub async fn mark_reviewed(&self, list: DeviceList) -> Result<()> {
        self.run(|core| async move {
            core.client.mark_reviewed(&list).await?;
            if list.is_alarming {
                core.end_alarm()?;
            }
            core.wake_fully();
            Ok(())
        })
        .await
    }

    /// See [`SyncClient::remove_unlisted`].
    pub async fn remove_unlisted(&self, id: DeviceId) -> Result<()> {
        self.run(|core| async move {
            core.client.remove_unlisted(id).await?;
            core.wake_fully();
            Ok(())
        })
        .await
    }

    /// See [`SyncClient::rename_this_device`].
    pub async fn rename_this_device(&self, name: String) -> Result<()> {
        self.run(|core| async move { Ok(core.client.rename_this_device(&name).await?) })
            .await
    }

    /// See [`SyncClient::plan_removal`].
    pub async fn plan_removal(&self, devices: Vec<DeviceId>) -> Result<Removal> {
        self.run(|core| async move { Ok(core.client.plan_removal(&devices).await?) })
            .await
    }

    /// See [`SyncClient::remove_devices`].
    pub async fn remove_devices(
        &self,
        removal: Arc<Removal>,
        confirmed: Vec<DeviceId>,
        new_recovery_key: Option<Arc<ConfirmedRecoveryKey>>,
    ) -> Result<RemovalOutcome> {
        self.run(|core| async move {
            let had_alarm = core.has_alarm()?;
            let outcome = core
                .client
                .remove_devices(&removal, &confirmed, new_recovery_key.as_deref())
                .await;
            // Wake even on error so the next round resumes any started rotation.
            core.wake_fully();
            if had_alarm && outcome == Ok(RemovalOutcome::Done) {
                core.end_alarm()?;
            }
            Ok(outcome?)
        })
        .await
    }

    /// See [`SyncClient::abandon_removal`].
    pub async fn abandon_removal(&self) -> Result<()> {
        self.run(|core| async move {
            core.client.abandon_removal().await?;
            core.wake_fully();
            Ok(())
        })
        .await
    }

    /// See [`SyncClient::replace_recovery_key`].
    pub async fn replace_recovery_key(&self, new: Arc<ConfirmedRecoveryKey>) -> Result<()> {
        self.run(|core| async move {
            core.client.replace_recovery_key(&new).await?;
            core.wake_fully();
            Ok(())
        })
        .await
    }

    // ----- Leaving -----

    /// Signs this device out of the account while retaining local calendars, rules, and settings.
    pub async fn leave_account(&self) -> Result<()> {
        self.run(|core| async move {
            let _round = core.pause_rounds().await;
            core.hand_back_alerts()?;
            let left = core.client.leave().await;
            core.settle(left)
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

    /// Clears local sync state for a device already out of the account so it can pair again.
    pub async fn forget_account(&self) -> Result<()> {
        self.run(|core| async move {
            let _round = core.pause_rounds().await;
            if core.hand_back_alerts().is_err() {
                // Best-effort handoff; must not block recovery from an out-of-account state.
                log::warn!("failed to persist alert state");
            }
            let forgotten = core.client.forget().await;
            core.settle(forgotten)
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
