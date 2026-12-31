//! Core sync client, device identity, roster trust pinning, and key rotation catch-up.

use std::sync::Arc;

use daze_core::platform::SecretStore;
use daze_crypto::{
    AccountKey, DeviceId, RecordContent, RecordKind, SealedAccountKey, VerifiedRoster,
};
use daze_proto::{
    AccountResponse, Blob, EncryptedRecord, ErrorCode, Platform, PutRecord, PutRecordResult,
    PutRecordsRequest, PutRecordsResponse, RotatedKeyResponse,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard};

use crate::alerts::AlertSet;
use crate::content::AlertIds;
use crate::convert::{account_out, open_record, record_in, record_out, seal_record};
use crate::custody::{
    ACCOUNT_SECRET, ALERT_KEYS_SECRET, AlertKeys, FormerAlertKey, Identity, PendingRemoval,
    REMOVAL_SECRET, SETUP_SECRET, Setup,
};
use crate::runtime::Runtime;
use crate::state::{State, StateStore, meta, space};
use crate::transport::{Call, HttpWire, ServerAddress, Transport, Wire};
use crate::{Error, Result, handled};

/// Maximum CAS retry rounds for concurrent roster mutations.
pub(crate) const ROUNDS: usize = 6;

/// Device platform kind for pairing and registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThisDevice {
    Mac,
    Iphone,
}

impl ThisDevice {
    pub(crate) fn platform(self) -> Platform {
        match self {
            Self::Mac => Platform::Macos,
            Self::Iphone => Platform::Ios,
        }
    }
}

/// Local account membership state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
    None,
    /// Account creation was interrupted; call [`SyncClient::finish_setup`].
    Unfinished,
    Member,
}

/// Shared client for Daze's end-to-end encrypted sync server.
///
/// Mutating operations serialize on an internal mutex so methods are safe to call concurrently.
pub struct SyncClient {
    pub(crate) device: ThisDevice,
    pub(crate) secrets: Arc<dyn SecretStore>,
    pub(crate) state: Arc<dyn StateStore>,
    pub(crate) transport: Transport,
    pub(crate) runtime: Runtime,
    /// Serializes mutating operations; never held across host callbacks.
    pub(crate) turn: Mutex<()>,
}

/// Guard proving exclusive access to key/pin mutations.
pub(crate) type Turn<'a> = MutexGuard<'a, ()>;

/// Active device identity paired with its verified roster snapshot.
pub(crate) struct Session {
    pub identity: Identity,
    pub roster: VerifiedRoster,
    /// Roster record version on the server.
    pub roster_version: u64,
}

impl Session {
    pub fn me(&self) -> DeviceId {
        self.identity.device.id()
    }

    pub fn generation(&self) -> u32 {
        self.identity.key.generation()
    }

    fn check_membership(&self) -> Result<()> {
        match self.roster.find(self.me()) {
            Some(_) => Ok(()),
            None => Err(Error::SignedOut),
        }
    }

    pub fn ids(&self) -> AlertIds {
        AlertIds::new(self.identity.key.id_key())
    }

    pub fn roster_id(&self) -> daze_proto::RecordId {
        roster_id(&self.identity)
    }

    fn roster_path(&self) -> String {
        roster_path(&self.identity)
    }
}

fn roster_path(identity: &Identity) -> String {
    format!("/v1/records/{}", roster_id(identity))
}

fn roster_id(identity: &Identity) -> daze_proto::RecordId {
    record_out(identity.key.id_key().record_id(RecordKind::ROSTER, ""))
}

/// Encrypted cached roster. Stored encrypted in SQLite because the roster contains the
/// recovery key recipient (whose secret would allow forging wrapped account keys); trust
/// is anchored solely by the pin in Keychain.
#[derive(Serialize, Deserialize)]
struct StoredRoster {
    version: u64,
    sealed: Blob,
}

/// Generation-keyed roster cache key so old and new generations coexist safely during rotation.
fn roster_key(generation: u32) -> String {
    format!("{}{generation}", meta::ROSTER)
}

fn load_roster(state: &dyn State, key: &AccountKey) -> Result<Option<(RecordContent, u64)>> {
    let stored: Option<StoredRoster> = state.read(space::META, &roster_key(key.generation()))?;
    let Some(StoredRoster { version, sealed }) = stored else {
        return Ok(None);
    };
    let record = EncryptedRecord {
        id: record_out(key.id_key().record_id(RecordKind::ROSTER, "")),
        version,
        sealed,
    };
    // Treat an unreadable cache entry as absent; SQLite is never a trust anchor.
    Ok(open_record(key, &record).ok().map(|it| (it, version)))
}

impl SyncClient {
    /// Creates a client with an injected [`Wire`] (typically [`HttpWire`] outside tests).
    pub fn new(
        address: &ServerAddress,
        device: ThisDevice,
        secrets: Arc<dyn SecretStore>,
        state: Arc<dyn StateStore>,
        wire: Arc<dyn Wire>,
        runtime: Runtime,
    ) -> Self {
        Self {
            device,
            secrets,
            state,
            transport: Transport::new(address, wire, runtime.clone()),
            runtime,
            turn: Mutex::new(()),
        }
    }

    /// Creates a production client backed by [`HttpWire`] and the system Tokio runtime.
    pub fn connect(
        address: &ServerAddress,
        device: ThisDevice,
        secrets: Arc<dyn SecretStore>,
        state: Arc<dyn StateStore>,
    ) -> Result<Self> {
        let wire = Arc::new(HttpWire::new(address.clone())?);
        let runtime = Runtime::system();
        Ok(Self::new(address, device, secrets, state, wire, runtime))
    }

    /// Reads membership status from Keychain only. Fails with [`Error::SecretsUnavailable`]
    /// if Keychain is locked.
    pub fn membership(&self) -> Result<Membership> {
        if Identity::load(&*self.secrets)?.is_some() {
            return Ok(Membership::Member);
        }
        Ok(match Setup::load(&*self.secrets)? {
            Some(Setup::Create { .. }) => Membership::Unfinished,
            _ => Membership::None,
        })
    }

    /// Derives the current alert ID key. Re-fetch after [`crate::SyncReport::key_changed`].
    pub fn alert_ids(&self) -> Result<AlertIds> {
        Ok(AlertIds::new(self.identity()?.key.id_key()))
    }

    pub fn device_id(&self) -> Result<DeviceId> {
        Ok(self.identity()?.device.id())
    }

    /// Erases all local sync secrets and state while preserving local calendar data.
    pub(crate) fn erase(&self) -> Result<()> {
        // Delete account identity first so any crash leaves no active membership.
        for name in [
            ACCOUNT_SECRET,
            ALERT_KEYS_SECRET,
            REMOVAL_SECRET,
            SETUP_SECRET,
        ] {
            self.secrets.delete(name)?;
        }
        self.state.within(|state| state.clear())
    }

    pub(crate) fn identity(&self) -> Result<Identity> {
        Identity::load(&*self.secrets)?.ok_or(Error::NotSetUp)
    }

    /// Checks server account generation and catches up on any rotated account key before
    /// returning an active [`Session`].
    pub(crate) async fn refresh(&self, turn: &Turn<'_>) -> Result<Session> {
        let was_out = self.is_signed_out()?;
        let refreshed = self.try_refresh(turn, was_out).await;
        match &refreshed {
            Ok(_) if was_out => self
                .state
                .within(|state| state.delete(space::META, meta::SIGNED_OUT))?,
            Err(Error::SignedOut) => self.note_signed_out()?,
            _ => {}
        }
        refreshed
    }

    async fn try_refresh(&self, _turn: &Turn<'_>, was_out: bool) -> Result<Session> {
        let mut identity = self.identity()?;
        let account: AccountResponse = self.transport.get(&identity.device, "/v1/account").await?;
        if account.account_id != account_out(identity.key.account_id()) {
            return Err(Error::UnexpectedAnswer);
        }
        if account.generation > identity.key.generation() {
            self.catch_up(&identity).await?;
            identity = self.identity()?;
        } else if account.generation < identity.key.generation() {
            // Generations are strictly monotonic.
            return Err(Error::UnexpectedAnswer);
        }
        let mut session = self.session(identity).await?;
        if was_out {
            // Re-verify the server's roster even though the local cache is valid, since a server
            // roster mismatch may have caused the signed-out state.
            self.update_roster(&mut session).await?;
        }
        session.check_membership()?;
        Ok(session)
    }

    /// Returns true if the last sync attempt determined this device can no longer sync with the
    /// account.
    pub fn is_signed_out(&self) -> Result<bool> {
        self.state
            .within(|state| Ok(state.get(space::META, meta::SIGNED_OUT)?.is_some()))
    }

    fn note_signed_out(&self) -> Result<()> {
        self.state
            .within(|state| state.write(space::META, meta::SIGNED_OUT, &()))
    }

    /// Loads the cached verified roster, or fetches it from the server if the cache is missing.
    async fn session(&self, identity: Identity) -> Result<Session> {
        let stored = self
            .state
            .within(|state| load_roster(state, &identity.key))?;
        if let Some((content, roster_version)) = stored
            && let Ok(roster) = verify(&content, &identity)
        {
            return Ok(Session {
                identity,
                roster,
                roster_version,
            });
        }
        let record: EncryptedRecord = self
            .transport
            .get(&identity.device, &roster_path(&identity))
            .await?;
        let roster = self.read_roster(&identity, &record)?;
        let mut session = Session {
            identity,
            roster,
            roster_version: record.version,
        };
        let roster = session.roster.clone();
        self.trust(&mut session, roster, record.version)?;
        Ok(session)
    }

    /// Persists a verified or locally constructed roster and advances the pin.
    pub(crate) fn trust(
        &self,
        session: &mut Session,
        roster: VerifiedRoster,
        version: u64,
    ) -> Result<()> {
        let identity = &mut session.identity;
        let head = roster.head();
        // Write SQLite before Keychain: a roster ahead of sync_pin still verifies, whereas
        // advancing sync_pin before persisting the roster would reject the cached roster on crash.
        self.state
            .within(|state| store_roster(state, &identity.key, &roster, version, &self.runtime))?;
        if identity.sync_pin != head {
            identity.sync_pin = head;
            identity.save(&*self.secrets)?;
        }
        session.roster = roster;
        session.roster_version = version;
        session.check_membership()
    }

    /// Decrypts and verifies a server roster against the pinned head. Invalid or untrusted
    /// rosters are rejected and block syncing until the server returns a valid one.
    fn read_roster(&self, identity: &Identity, record: &EncryptedRecord) -> Result<VerifiedRoster> {
        let content = open_record(&identity.key, record);
        content
            .and_then(|content| verify(&content, identity))
            .or_else(|error| {
                log::error!("rejected untrusted device list from server: {error}");
                self.note_signed_out()?;
                Err(Error::SignedOut)
            })
    }

    /// Verifies and adopts a server roster record.
    pub(crate) fn accept_roster(
        &self,
        session: &mut Session,
        record: &EncryptedRecord,
    ) -> Result<()> {
        // Always verify even if version matches: a malicious device can encrypt different content at the same version.
        let roster = self.read_roster(&session.identity, record)?;
        let head = roster.head();
        // Still advance sync_pin if a prior crash occurred between SQLite and Keychain writes.
        if record.version == session.roster_version
            && head == session.roster.head()
            && head == session.identity.sync_pin
        {
            return Ok(());
        }
        self.trust(session, roster, record.version)
    }

    /// Fetches and verifies the latest roster from the server.
    pub(crate) async fn update_roster(&self, session: &mut Session) -> Result<()> {
        let record: EncryptedRecord = self
            .transport
            .get(&session.identity.device, &session.roster_path())
            .await?;
        self.accept_roster(session, &record)
    }

    /// Encrypts `roster` as the next version on top of `session.roster_version`.
    pub(crate) fn seal_roster(
        &self,
        session: &Session,
        roster: &VerifiedRoster,
    ) -> Result<PutRecord> {
        seal_record(
            &session.identity.key,
            &roster.to_record()?,
            session.roster_version,
            &mut self.runtime.rng(),
        )
    }

    /// Uploads a single roster record; returns `false` on `Stale`.
    pub(crate) async fn put_roster(&self, session: &Session, record: PutRecord) -> Result<bool> {
        let request = PutRecordsRequest {
            generation: session.generation(),
            records: vec![record],
        };
        let response: PutRecordsResponse = self
            .transport
            .ask(&session.identity.device, "/v1/records", &request)
            .await?;
        match response.results.as_slice() {
            [PutRecordResult::Stored { .. }] => Ok(true),
            [PutRecordResult::Stale { .. }] => Ok(false),
            _ => Err(Error::UnexpectedAnswer),
        }
    }

    /// Fetches and adopts a rotated account key sealed to this device (including recovering
    /// from a lost response to this device's own rotation commit).
    async fn catch_up(&self, identity: &Identity) -> Result<()> {
        let answer: Call<RotatedKeyResponse> = self
            .transport
            .get(&identity.device, "/v1/devices/me/key")
            .await;
        let rotated = match answer {
            // Account key was rotated without sealing a copy to this device.
            Err(failure) if failure.is(ErrorCode::NotFound) => return Err(Error::SignedOut),
            answer => answer?,
        };
        // Require the sender to be present in the previously verified roster; if absent, this
        // device missed the removal of all devices it previously trusted.
        let known = self.known_roster(identity)?;
        let sealed = SealedAccountKey::from_bytes(&rotated.sealed_key.0)?;
        let record = &rotated.roster;
        let opened = sealed
            .open_rotated(&identity.key, &known, &identity.device)
            .and_then(|received| {
                let content = received.record_key().open(
                    record_in(record.id),
                    record.version,
                    &record.sealed.0,
                )?;
                received.finish(&content)
            });
        let (key, roster) = opened.map_err(|error| {
            log::error!("rejected rotated account key: {error}");
            Error::SignedOut
        })?;
        if key.generation() != rotated.generation {
            return Err(Error::UnexpectedAnswer);
        }
        let new = Identity {
            sync_pin: roster.head(),
            key,
            device: daze_crypto::DeviceKeys::from_bytes(&identity.device.expose_bytes()[..])?,
        };
        self.change_key(identity, &new, &roster, record.version)
    }

    /// Loads the locally cached roster for verifying key-rotation senders (the server only
    /// holds the new generation's roster, which this device cannot decrypt yet).
    pub(crate) fn known_roster(&self, identity: &Identity) -> Result<VerifiedRoster> {
        let stored = self
            .state
            .within(|state| load_roster(state, &identity.key))?;
        // Cannot authenticate a key-rotation sender without a cached trusted roster.
        let (content, _) = stored.ok_or(Error::SignedOut)?;
        verify(&content, identity).map_err(|_| Error::SignedOut)
    }

    /// Transitions local state and Keychain items to a new account key. Idempotent on
    /// crash recovery because `ACCOUNT_SECRET` is overwritten last.
    pub(crate) fn change_key(
        &self,
        old: &Identity,
        new: &Identity,
        roster: &VerifiedRoster,
        roster_version: u64,
    ) -> Result<()> {
        let ids = AlertIds::new(new.key.id_key());
        // Only near-term upcoming alerts could already be displayed on screen under old IDs.
        let soon = self.runtime.now() + 2 * 24 * 60 * 60;
        self.state.within(|state| {
            let sets = state.read_all::<AlertSet>(space::ALERT_SETS)?;
            let known = sets
                .iter()
                .filter(|(_, set)| set.generation == old.key.generation())
                .flat_map(|(_, set)| set.known_alerts())
                .filter(|(_, send_at, _)| *send_at <= soon);
            handled::rename(state, &ids, known)?;
            for (calendar, _) in &sets {
                state.delete(space::ALERT_SETS, calendar)?;
                if calendar != daze_crypto::ONE_OFF_CALENDAR_KEY {
                    // Schedule re-publication to restore any alerts that could not migrate.
                    state.write(space::UNPUBLISHED, calendar, &())?;
                }
            }
            state.delete(space::META, meta::CURSOR)?;
            state.write(space::META, meta::KEY_CHANGED, &())?;
            store_roster(state, &new.key, roster, roster_version, &self.runtime)
        })?;
        // Update shared notification extension keys first since new-generation pushes can arrive immediately.
        let now = self.runtime.now();
        let former = FormerAlertKey::replaced(old.key.alert_key(), now);
        AlertKeys::save(&*self.secrets, &new.key, Some(&former))?;
        new.save(&*self.secrets)?;
        let pending = PendingRemoval::load(&*self.secrets)?;
        let committed = pending.and_then(|pending| pending.committed);
        if committed.is_some_and(|head| roster.contains(&head)) {
            // The committed rotation matches the pending removal requested on this device.
            self.secrets.delete(REMOVAL_SECRET)?;
        }
        self.state
            .within(|state| state.delete(space::META, &roster_key(old.key.generation())))
    }

    /// Initializes local state and Keychain items upon joining an account. Existing roster
    /// members are recorded as already known so the user is not prompted about them.
    pub(crate) fn join(
        &self,
        identity: &Identity,
        roster: &VerifiedRoster,
        roster_version: u64,
        name: &str,
    ) -> Result<()> {
        self.state.within(|state| {
            state.clear()?;
            store_roster(state, &identity.key, roster, roster_version, &self.runtime)?;
            let known: Vec<String> = roster
                .devices()
                .iter()
                .map(|device| device.keys.id().to_string())
                .collect();
            state.write(space::META, meta::KNOWN_DEVICES, &known)?;
            state.write(space::META, meta::DEVICE_NAME, name)
        })?;
        AlertKeys::save(&*self.secrets, &identity.key, None)?;
        identity.save(&*self.secrets)?;
        self.secrets.delete(SETUP_SECRET)?;
        Ok(())
    }
}

fn verify(content: &RecordContent, identity: &Identity) -> daze_crypto::Result<VerifiedRoster> {
    VerifiedRoster::verify(content, identity.key.account_id(), &identity.sync_pin)
}

fn store_roster(
    state: &dyn State,
    key: &AccountKey,
    roster: &VerifiedRoster,
    version: u64,
    runtime: &Runtime,
) -> Result<()> {
    // Seal under `version` matching the server record's version.
    let base = version.checked_sub(1).ok_or(Error::Damaged)?;
    let sealed = seal_record(key, &roster.to_record()?, base, &mut runtime.rng())?.sealed;
    state.write(
        space::META,
        &roster_key(key.generation()),
        &StoredRoster { version, sealed },
    )
}
