//! Account creation, recovery, sign-out, and deletion.

use daze_crypto::{
    AccountId, AccountKey, DeviceKeys, RECOVERY_GROUPS, RecoveryKey, VerifiedRoster,
    WrappedAccountKey,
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

/// Newly generated recovery key shown to the user once and never persisted.
///
/// Display [`RecoveryKeyDraft::text`], have the user record it offline, hide it, prompt
/// for the group indices in [`RecoveryKeyDraft::groups_to_confirm`], and verify them via
/// [`RecoveryKeyDraft::confirm`].
pub struct RecoveryKeyDraft {
    key: RecoveryKey,
    asked: [usize; 2],
}

/// Confirmed recovery key proving the user verified the required groups. Required by
/// all operations that establish or replace a recovery key.
pub struct ConfirmedRecoveryKey(pub(crate) RecoveryKey);

impl RecoveryKeyDraft {
    /// Nine four-character groups. Never log this value.
    pub fn text(&self) -> Zeroizing<String> {
        self.key.to_text()
    }

    /// Zero-based indices of the two groups to confirm.
    pub fn groups_to_confirm(&self) -> [usize; 2] {
        self.asked
    }

    /// Fails with [`Error::RecoveryKeyMismatch`] if either group does not match.
    pub fn confirm(&self, typed: [&str; 2]) -> Result<ConfirmedRecoveryKey> {
        let matches = |at: usize| self.key.confirms(self.asked[at], typed[at]);
        if matches(0) && matches(1) {
            Ok(ConfirmedRecoveryKey(RecoveryKey::from_text(
                &self.key.to_text(),
            )?))
        } else {
            Err(Error::RecoveryKeyMismatch)
        }
    }
}

// Redact Debug output so key material cannot leak into logs.
impl std::fmt::Debug for RecoveryKeyDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RecoveryKeyDraft({RECOVERY_GROUPS} groups)")
    }
}

impl std::fmt::Debug for ConfirmedRecoveryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConfirmedRecoveryKey(..)")
    }
}

impl SyncClient {
    /// Generates a draft recovery key for account creation, replacement, or key rotation.
    /// Has no effect until passed to one of those operations.
    pub fn draft_recovery_key(&self) -> RecoveryKeyDraft {
        let mut rng = self.runtime.rng();
        RecoveryKeyDraft {
            key: RecoveryKey::generate(&mut rng),
            asked: RecoveryKey::groups_to_confirm(&mut rng),
        }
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
        recovery: &ConfirmedRecoveryKey,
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
        let head = roster.head();
        Setup::Create {
            request: Zeroizing::new(to_json(&request)?),
            name: name.to_owned(),
            identity: Identity {
                key,
                device,
                sync_pin: head,
                reviewed_pin: head,
                never_reviewed: false,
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
            VerifiedRoster::verify(&content, identity.key.account_id(), &[identity.sync_pin])?;
        self.join(&identity, &roster, 1, &name)
    }

    /// Joins an existing account using only the recovery key (`name` is shown to other devices).
    ///
    /// Safe to retry on failure. Afterward, display the device list so the user can remove
    /// lost devices. All other devices appear as new until [`SyncClient::mark_reviewed`], and
    /// removing one beforehand cascades to every device it admitted. Calendar alerts are
    /// restored as calendars re-publish.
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
                    reviewed_pin: roster.head(),
                    never_reviewed: true,
                },
                roster_version: record.version,
                roster,
            };
            let sealed = self.seal_roster(&session, &session.roster)?;
            if self.put_roster(&session, sealed).await? {
                let version = record.version + 1;
                return self.join(&session.identity, &session.roster, version, name);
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

    /// Removes this device from the server and erases local sync state. Another device must
    /// still complete key rotation (this device will show [`crate::DeviceInfo::has_left`]).
    pub async fn leave(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        let identity = self.identity()?;
        let path = format!("/v1/devices/{}", identity.device.id());
        self.gone(self.transport.delete(&identity.device, &path).await)?;
        self.erase()
    }

    /// Permanently deletes the account and all server data for every device, and erases local
    /// sync state. **Irreversible; confirm with the user first.** Local events, rules, and
    /// settings remain intact on every device.
    pub async fn delete_account(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        let identity = self.identity()?;
        self.gone(self.transport.delete(&identity.device, "/v1/account").await)?;
        self.erase()
    }

    /// Treats `BadSignature`/`DeviceRemoved` after an uncertain retry as already completed.
    fn gone(&self, answer: Call<()>) -> Result<()> {
        match answer {
            Err(failure)
                if failure.uncertain
                    && (failure.is(ErrorCode::BadSignature)
                        || failure.is(ErrorCode::DeviceRemoved)) =>
            {
                Ok(())
            }
            answer => Ok(answer?),
        }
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
