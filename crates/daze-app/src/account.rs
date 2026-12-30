//! Joining and leaving an account, its devices, and pushes.
//!
//! What the user has to be shown and asked is said at the methods of [`SyncClient`] that these
//! call. All of the asynchronous ones do their work on the engine's runtime, so they can be
//! awaited from any executor.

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

/// What a push was about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushResult {
    Alert {
        alert: ReceivedAlert,
        /// It was shown or dismissed on this device before, so it needn't be shown.
        already_handled: bool,
    },
    /// Remove the notifications with these identifiers.
    Dismissed(Vec<String>),
    /// Something was fetched. The listeners have heard what changed.
    Synced,
}

impl App {
    fn core(&self) -> Result<&Arc<Core>> {
        self.core.as_ref().ok_or(Error::NoServer)
    }

    fn client(&self) -> Result<&SyncClient> {
        Ok(&self.core()?.client)
    }

    /// Runs `work` on the engine's runtime, and carries on if the caller stops waiting.
    async fn run<T, F>(&self, work: impl FnOnce(Arc<Core>) -> F) -> Result<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let task = work(self.core()?.clone());
        match self.engine.runtime()?.spawn(task).await {
            Ok(result) => result,
            Err(_) => {
                let message = "background work was interrupted".to_string();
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

    /// Syncs now and returns when that is done. Call it when the app comes to the front and when
    /// the network is back. Without an account it does nothing.
    pub async fn sync_now(&self) -> Result<()> {
        self.run(|core| async move { core.run_round(false).await })
            .await
    }

    // ----- Joining -----

    pub fn draft_recovery_key(&self) -> Result<RecoveryKeyDraft> {
        Ok(self.client()?.draft_recovery_key())
    }

    /// See [`SyncClient::create_account`]. After a temporary error, sync goes on by itself.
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

    // ----- Letting another device in -----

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

    /// See [`SyncClient::devices`]. The alarm is in here until the user was told, also if the
    /// list has been in order since.
    pub async fn devices(&self) -> Result<DeviceList> {
        self.run(|core| async move {
            let mut list = core.client.devices().await?;
            list.is_alarming |= core.has_alarm()?;
            Ok(list)
        })
        .await
    }

    /// See [`SyncClient::mark_reviewed`]. If `list` has the alarm, the user has seen that too, and
    /// it ends unless the list still isn't in order.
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
            // Also after an error: what was begun is finished by the next round.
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

    /// Takes this device out of the account. Calendars, rules and settings stay on it.
    pub async fn leave_account(&self) -> Result<()> {
        self.run(|core| async move {
            let _round = core.pause_rounds().await;
            core.hand_back_alerts()?;
            let left = core.client.leave().await;
            core.settle(left)
        })
        .await
    }

    /// Deletes the account for all devices. **There is no way back.**
    pub async fn delete_account(&self) -> Result<()> {
        self.run(|core| async move {
            let _round = core.pause_rounds().await;
            core.hand_back_alerts()?;
            let deleted = core.client.delete_account().await;
            core.settle(deleted)
        })
        .await
    }

    /// For a device that is out already: forgets the account, so that it can be paired again.
    pub async fn forget_account(&self) -> Result<()> {
        self.run(|core| async move {
            let _round = core.pause_rounds().await;
            if core.hand_back_alerts().is_err() {
                // It is a courtesy, and mustn't keep the user from getting out of this state.
                log::warn!("what is known about alerts couldn't be kept");
            }
            let forgotten = core.client.forget().await;
            core.settle(forgotten)
        })
        .await
    }

    // ----- Pushes -----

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

    /// Acts on the JSON of a push that reached the app. When this returns, everything it was
    /// about has been fetched.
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
