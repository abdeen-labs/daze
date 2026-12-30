//! Creating an account, recovering one, and leaving it.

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

/// A new recovery key, to show to the user exactly once. It isn't stored anywhere.
///
/// Show [`RecoveryKeyDraft::text`], have the user write it down, hide it, ask for the groups in
/// [`RecoveryKeyDraft::groups_to_confirm`], and pass what they type to
/// [`RecoveryKeyDraft::confirm`].
pub struct RecoveryKeyDraft {
    key: RecoveryKey,
    asked: [usize; 2],
}

/// A recovery key that the user has shown to have written down. Nothing that depends on one
/// takes any other.
pub struct ConfirmedRecoveryKey(pub(crate) RecoveryKey);

impl RecoveryKeyDraft {
    /// Nine groups of four characters. Never log it.
    pub fn text(&self) -> Zeroizing<String> {
        self.key.to_text()
    }

    /// Which two groups to ask for, counted from 0.
    pub fn groups_to_confirm(&self) -> [usize; 2] {
        self.asked
    }

    /// Fails with [`Error::RecoveryKeyMismatch`]; the user can try again or look again.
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

// So that neither can end up in a log.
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
    /// Makes a recovery key: before creating an account, to replace the present one, or for a
    /// removal that needs a new one. It takes effect only with one of those.
    pub fn draft_recovery_key(&self) -> RecoveryKeyDraft {
        let mut rng = self.runtime.rng();
        RecoveryKeyDraft {
            key: RecoveryKey::generate(&mut rng),
            asked: RecoveryKey::groups_to_confirm(&mut rng),
        }
    }

    /// Creates an account with this device in it. `name` is what the other devices will call
    /// this one.
    ///
    /// If it fails with a [temporary](Error::is_temporary) error, the account may exist:
    /// [`SyncClient::membership`] is then [`crate::Membership::Unfinished`], also after a
    /// restart, and [`SyncClient::finish_setup`] goes on.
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

    /// Goes on with creating an account that was interrupted.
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
                // It never will be, so nothing is left to finish.
                self.erase()?;
            }
            return Err(failure.error);
        }
        // The roster is in the request, sealed.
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

    /// Gets back into the account with nothing but the recovery key, on a device that isn't in
    /// it. `name` is what the other devices will call this one.
    ///
    /// If it fails, the user can try again. Afterward, show the list of devices and offer to
    /// remove the lost ones. All others count as new until [`SyncClient::mark_reviewed`], and
    /// removing one before that takes every device with it that it ever brought in. The alerts of the calendars come back once they are published.
    pub async fn recover(&self, recovery_key: &str, name: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.refuse_if_member()?;
        let recovery = RecoveryKey::from_text(recovery_key)?;
        // The same device at every attempt, or the server would have one more after each.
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
                // This device is in the roster already: an earlier attempt broke off after the
                // upload. Its keys can't join twice, so it comes in as another device, and the
                // first one can be removed from the list.
                Err(daze_crypto::Error::InvalidRoster) => {
                    device = self.new_recovering_device()?;
                    continue;
                }
                done => done?,
            };
            let roster = match roster.with_name(&device, name, now) {
                // Getting in matters more than the name.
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
            // A struct of fixed bytes always becomes JSON.
            serde_json::to_vec(&login).unwrap_or_default()
        };
        let answer = self
            .transport
            .send(device, "POST", "/v1/recovery/login", &body)
            .await?;
        parse(&answer)
    }

    /// Takes this device out of the account and erases what it knows of it. Another device then
    /// has to finish: it sees the device as [`crate::DeviceInfo::has_left`].
    pub async fn leave(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        let identity = self.identity()?;
        let path = format!("/v1/devices/{}", identity.device.id());
        self.gone(self.transport.delete(&identity.device, &path).await)?;
        self.erase()
    }

    /// Deletes everything the server has, for all devices, and erases what this device knows of
    /// the account. **There is no way back**; ask the user first. Events, rules and settings
    /// stay in the app on every device.
    pub async fn delete_account(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        let identity = self.identity()?;
        self.gone(self.transport.delete(&identity.device, "/v1/account").await)?;
        self.erase()
    }

    /// If the answer to the first attempt was lost, the next one comes from a device that the
    /// server doesn't know anymore.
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
