//! Account creation, recovery, sign-out, and deletion.

use daze_crypto::{
    AccountId, AccountKey, DeviceKeys, RecoveryKey, VerifiedRoster, WrappedAccountKey,
};
use daze_proto::{
    Bytes, CreateAccountRequest, ErrorCode, NewDevice, RecoveryLoginRequest, RecoveryLoginResponse,
    RecoverySetup, Sensitive,
};
use zeroize::Zeroizing;

use crate::client::{ROUNDS, Session};
use crate::convert::{account_in, fixed, keys_out, record_in, seal_record};
use crate::custody::{Identity, Setup};
use crate::transport::{Call, parse, to_json};
use crate::{Error, Result, SyncClient};

/// Newly generated recovery key required by operations that establish or replace a recovery
/// key. Has no effect until passed to one of those operations.
///
/// Display [`RecoveryKeyDraft::text`] for the user to save offline. Never persisted, so it
/// cannot be retrieved again later.
pub struct RecoveryKeyDraft(pub(crate) RecoveryKey);

impl RecoveryKeyDraft {
    /// Nine four-character groups. Never log this value.
    pub fn text(&self) -> Zeroizing<String> {
        self.0.to_text()
    }
}

// Redact Debug output so key material cannot leak into logs.
impl std::fmt::Debug for RecoveryKeyDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryKeyDraft(..)")
    }
}

impl SyncClient {
    /// Generates a draft recovery key for account creation, replacement, or key rotation.
    /// Has no effect until passed to one of those operations.
    pub fn draft_recovery_key(&self) -> RecoveryKeyDraft {
        RecoveryKeyDraft(RecoveryKey::generate(&mut self.runtime.rng()))
    }

    /// Creates a new sync account with this device (`name` is shown to other devices).
    ///
    /// On a [temporary](Error::is_temporary) error, the account may already exist on the
    /// server: [`SyncClient::membership`] reports [`crate::Membership::Unfinished`] across
    /// restarts, and [`SyncClient::finish_setup`] completes registration.
    pub async fn create_account(
        &self,
        invite_code: Option<&str>,
        name: &str,
        recovery: &RecoveryKeyDraft,
    ) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.refuse_if_member()?;
        let mut rng = self.runtime.rng();
        let device = DeviceKeys::generate(&mut rng);
        let key = AccountKey::generate(AccountId::random(&mut rng), &mut rng);
        let recipient = recovery.0.recipient();
        let now = self.runtime.now();
        let roster = VerifiedRoster::create(key.account_id(), &device, recipient, now)
            .with_name(&device, name, now)?;
        let request = CreateAccountRequest {
            account_id: crate::convert::account_out(key.account_id()),
            invite_code: invite_code.map(|code| Sensitive(code.trim().to_owned())),
            device: self.as_new(&device),
            recovery: self.recovery_setup(&key, &roster)?,
            roster: seal_record(&key, &roster.to_record()?, 0, &mut rng)?,
        };
        Setup::Create {
            request: Zeroizing::new(to_json(&request)?),
            name: name.to_owned(),
            identity: Identity {
                key,
                device,
                sync_pin: roster.head(),
            },
        }
        .save(&*self.secrets)?;
        self.complete_setup().await
    }

    /// Resumes an interrupted [`SyncClient::create_account`] call.
    pub async fn finish_setup(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        if Identity::load(&*self.secrets)?.is_some() {
            return Ok(());
        }
        self.complete_setup().await
    }

    async fn complete_setup(&self) -> Result<()> {
        let Some(Setup::Create {
            identity,
            request,
            name,
        }) = Setup::load(&*self.secrets)?
        else {
            return Err(Error::NotSetUp);
        };
        let sent = self
            .transport
            .send(&identity.device, "POST", "/v1/accounts", &|_| {
                request.to_vec()
            })
            .await;
        if let Err(failure) = sent {
            if !failure.error.is_temporary() {
                // Non-retryable failure; clear persisted setup state.
                self.erase()?;
            }
            return Err(failure.error);
        }
        // Open the sealed initial roster embedded in the creation request.
        let request: CreateAccountRequest = parse(&request)?;
        let content = identity.key.record_key().open(
            record_in(request.roster.id),
            1,
            &request.roster.sealed.0,
        )?;
        let roster =
            VerifiedRoster::verify(&content, identity.key.account_id(), &identity.sync_pin)?;
        self.join(&identity, &roster, 1, &name)
    }

    /// Joins an existing account using only the recovery key (`name` is shown to other devices).
    ///
    /// Safe to retry on failure. Afterward, display the device list so the user can remove
    /// lost devices. Calendar alerts are restored as calendars re-publish.
    pub async fn recover(&self, recovery_key: &str, name: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.refuse_if_member()?;
        let recovery = RecoveryKey::from_text(recovery_key)?;
        // Reuse the same device keypair across retries to avoid registering duplicate server devices.
        let mut device = match Setup::load(&*self.secrets)? {
            Some(Setup::Recover { device }) => device,
            _ => self.new_recovering_device()?,
        };
        for _ in 0..ROUNDS {
            let login = match self.recovery_login(&device, &recovery).await {
                Err(failure) if failure.is(ErrorCode::BadSignature) => {
                    return Err(Error::RecoveryKeyUnknown);
                }
                Err(failure) if failure.is(ErrorCode::DeviceRemoved) => {
                    device = self.new_recovering_device()?;
                    continue;
                }
                answer => answer?,
            };
            let wrapped = WrappedAccountKey::from_bytes(&login.wrapped_key.0)?;
            let recovered = recovery.unwrap(account_in(login.account_id), &wrapped)?;
            let record = &login.roster;
            let content = recovered.record_key().open(
                record_in(record.id),
                record.version,
                &record.sealed.0,
            )?;
            let now = self.runtime.now();
            let (key, roster) = match recovered.finish(&content, &recovery, &device, now) {
                // Previous attempt uploaded this device before crashing; rotate to a fresh
                // device keypair so recovery can proceed (the orphaned entry can be removed later).
                Err(daze_crypto::Error::InvalidRoster) => {
                    device = self.new_recovering_device()?;
                    continue;
                }
                done => done?,
            };
            let roster = match roster.with_name(&device, name, now) {
                // Proceed unnamed if the roster has no space left for a rename entry.
                Err(daze_crypto::Error::RosterFull) => roster,
                named => named?,
            };
            let session = Session {
                identity: Identity {
                    key,
                    device: DeviceKeys::from_bytes(&device.expose_bytes()[..])?,
                    sync_pin: roster.head(),
                },
                roster_version: record.version,
                roster,
            };
            let sealed = self.seal_roster(&session, &session.roster)?;
            match self.put_roster(&session, sealed).await {
                Ok(true) => {
                    let version = record.version + 1;
                    return self.join(&session.identity, &session.roster, version, name);
                }
                // Another device updated the roster or revoked this device before it was listed;
                // retry recovery login to observe the current state.
                Ok(false) | Err(Error::SignedOut) => {}
                Err(error) => return Err(error),
            }
        }
        Err(Error::Busy { retry_after: None })
    }

    fn new_recovering_device(&self) -> Result<DeviceKeys> {
        let device = DeviceKeys::generate(&mut self.runtime.rng());
        let bytes = device.expose_bytes();
        Setup::Recover { device }.save(&*self.secrets)?;
        Ok(DeviceKeys::from_bytes(&bytes[..])?)
    }

    async fn recovery_login(
        &self,
        device: &DeviceKeys,
        recovery: &RecoveryKey,
    ) -> Call<RecoveryLoginResponse> {
        let new = self.as_new(device);
        let login_key = Bytes(*recovery.recipient().login_key());
        let body = |request: &daze_crypto::RequestToSign<'_>| {
            let login = RecoveryLoginRequest {
                login_key,
                login_signature: Bytes(recovery.sign_login(request)),
                device: new,
            };
            // Fixed-size byte struct serialization is infallible.
            serde_json::to_vec(&login).unwrap_or_default()
        };
        let answer = self
            .transport
            .send(device, "POST", "/v1/recovery/login", &body)
            .await?;
        parse(&answer)
    }

    /// Removes this device from the account and erases local sync state. Remaining devices
    /// rotate the account key automatically. Local events, rules, and settings remain intact.
    ///
    /// If this device is already signed out, only local state is cleared (which works offline).
    /// For an active member, [`Error::Offline`] means no changes were made.
    pub async fn sign_out(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        let Some(identity) = Identity::load(&*self.secrets)? else {
            return match Setup::load(&*self.secrets)? {
                Some(Setup::Create { .. }) => self.erase(),
                _ => Err(Error::NotSetUp),
            };
        };
        let path = format!("/v1/devices/{}", identity.device.id());
        match self
            .transport
            .delete_if_there(&identity.device, &path)
            .await
        {
            Err(failure) if failure.error != Error::SignedOut && !self.is_signed_out()? => {
                Err(failure.error)
            }
            _ => self.erase(),
        }
    }

    /// Permanently deletes the account and all server data for every device, and erases local
    /// sync state. **Irreversible; confirm with the user first.** Local events, rules, and
    /// settings remain intact on every device.
    pub async fn delete_account(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        let identity = self.identity()?;
        match self.transport.delete(&identity.device, "/v1/account").await {
            // Account was already deleted before retrying after a lost response.
            Err(failure) if failure.uncertain && failure.error == Error::SignedOut => {}
            answer => answer?,
        }
        self.erase()
    }

    pub(crate) fn refuse_if_member(&self) -> Result<()> {
        if Identity::load(&*self.secrets)?.is_some()
            || matches!(Setup::load(&*self.secrets)?, Some(Setup::Create { .. }))
        {
            return Err(Error::AlreadySetUp);
        }
        Ok(())
    }

    pub(crate) fn as_new(&self, device: &DeviceKeys) -> NewDevice {
        NewDevice {
            keys: keys_out(device.public()),
            platform: self.device.platform(),
        }
    }

    pub(crate) fn recovery_setup(
        &self,
        key: &AccountKey,
        roster: &VerifiedRoster,
    ) -> Result<RecoverySetup> {
        let wrapped = roster.wrap_for_recovery(key, &mut self.runtime.rng())?;
        Ok(RecoverySetup {
            login_key: Bytes(*roster.recovery().login_key()),
            wrapped_key: fixed(&wrapped.to_bytes())?,
            generation: key.generation(),
        })
    }
}
