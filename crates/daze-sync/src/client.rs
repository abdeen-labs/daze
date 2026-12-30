//! The client itself: who this device is, and keeping up with the account key.

use std::sync::Arc;

use daze_core::platform::SecretStore;
use daze_crypto::{
    AcceptedRepair, AccountKey, DeviceId, RecordContent, RecordKind, RosterPin, SealedAccountKey,
    VerifiedRoster,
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

/// How often a change to the roster is tried again when other devices keep changing it.
pub(crate) const ROUNDS: usize = 6;

/// Which kind of device this is.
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

/// How far this device is with joining an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
    None,
    /// Creating the account was interrupted. Call [`SyncClient::finish_setup`].
    Unfinished,
    Member,
}

/// The device side of the alert server. Make one and share it.
///
/// Calls that change something take turns, so that they can be made from anywhere at any time.
pub struct SyncClient {
    pub(crate) device: ThisDevice,
    pub(crate) secrets: Arc<dyn SecretStore>,
    pub(crate) state: Arc<dyn StateStore>,
    pub(crate) transport: Transport,
    pub(crate) runtime: Runtime,
    /// Held while a call that changes something is under way, never while calling the app.
    pub(crate) turn: Mutex<()>,
}

/// Proof that no other call can replace the key or a pin meanwhile.
pub(crate) type Turn<'a> = MutexGuard<'a, ()>;

/// The identity, with the roster it trusts.
pub(crate) struct Session {
    pub identity: Identity,
    pub roster: VerifiedRoster,
    /// Of the roster's record.
    pub roster_version: u64,
}

impl Session {
    pub fn me(&self) -> DeviceId {
        self.identity.device.id()
    }

    pub fn generation(&self) -> u32 {
        self.identity.key.generation()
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

/// The roster names the recovery key's recipient, with a secret that would let someone make a
/// backup copy of an account key of their own. So the database has it only encrypted, as the
/// server does. What it is worth is decided by the pins, which are in the Keychain.
#[derive(Serialize, Deserialize)]
struct StoredRoster {
    version: u64,
    sealed: Blob,
}

/// A device that a repair of the roster left out.
#[derive(Serialize, Deserialize)]
pub(crate) struct Dropped {
    pub id: String,
    pub name: String,
}

/// One for each account key. While the key is being replaced there are two, since a crash can
/// leave this device with either.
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
    // One that doesn't open is as good as none: the database is no authority.
    Ok(open_record(key, &record).ok().map(|it| (it, version)))
}

impl SyncClient {
    /// `wire` is an [`HttpWire`] for the same address, except in tests.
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

    /// The client the app uses. Its calls need a Tokio runtime.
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

    /// Reads only the Keychain. [`Error::SecretsUnavailable`] means that it isn't known yet.
    pub fn membership(&self) -> Result<Membership> {
        if Identity::load(&*self.secrets)?.is_some() {
            return Ok(Membership::Member);
        }
        Ok(match Setup::load(&*self.secrets)? {
            Some(Setup::Create { .. }) => Membership::Unfinished,
            _ => Membership::None,
        })
    }

    /// Computes the IDs of alerts. Ask again after [`crate::SyncReport::key_changed`].
    pub fn alert_ids(&self) -> Result<AlertIds> {
        Ok(AlertIds::new(self.identity()?.key.id_key()))
    }

    pub fn device_id(&self) -> Result<DeviceId> {
        Ok(self.identity()?.device.id())
    }

    /// Erases every trace of the account from this device. The app's own events, rules and
    /// settings stay. Doesn't tell the server or the other devices: see
    /// [`SyncClient::leave`] and [`SyncClient::delete_account`].
    pub async fn forget(&self) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.erase()
    }

    pub(crate) fn erase(&self) -> Result<()> {
        // The account goes first. Whatever is left after a crash means nothing without it.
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

    /// The first thing every call does that needs the server: is this device still a member,
    /// and does it have the current key? Fetches a new one if not.
    pub(crate) async fn refresh(&self, _turn: &Turn<'_>) -> Result<Session> {
        let mut identity = self.identity()?;
        let account: AccountResponse = self.transport.get(&identity.device, "/v1/account").await?;
        if account.account_id != account_out(identity.key.account_id()) {
            return Err(Error::UnexpectedAnswer);
        }
        if account.generation > identity.key.generation() {
            self.catch_up(&identity).await?;
            identity = self.identity()?;
        } else if account.generation < identity.key.generation() {
            // Generations only go up.
            return Err(Error::UnexpectedAnswer);
        }
        self.session(identity).await
    }

    /// With the roster as this device last saw it, or from the server if the database was lost.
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
        self.trust(&mut session, roster, record.version, false)?;
        Ok(session)
    }

    /// Takes over a roster that was verified against the pins, or that this device made.
    /// `shown` says that the user has just agreed to what changed in it. If they had confirmed the
    /// whole list that this session has, they have now confirmed that too, but nothing else.
    pub(crate) fn trust(
        &self,
        session: &mut Session,
        roster: VerifiedRoster,
        version: u64,
        shown: bool,
    ) -> Result<()> {
        let identity = &mut session.identity;
        // By the list itself. The pin can be behind it, if storing was interrupted.
        let before = session.roster.head();
        let all_confirmed = !identity.never_reviewed && identity.reviewed_pin == before;
        let me = identity.device.id();
        let is_mine = (0..)
            .zip(roster.events())
            .all(|(at, entry)| at <= before.sequence() || entry.by == me);
        let confirms = shown && all_confirmed && is_mine;
        let head = roster.head();
        // The database first: a roster ahead of the pin still contains it, but one that is
        // behind would be refused.
        self.state.within(|state| {
            store_roster(state, &identity.key, &roster, version, &self.runtime)?;
            if confirms {
                let confirmed = reviewed(state)?;
                let mut ids = ids_in(&roster);
                // Whoever was there and isn't confirmed stays that way.
                ids.retain(|id| {
                    session.roster.find(*id).is_none() || confirmed.contains(&id.to_string())
                });
                store_reviewed(state, &ids)?;
            }
            Ok(())
        })?;
        if identity.sync_pin != head {
            identity.sync_pin = head;
            if confirms {
                identity.reviewed_pin = head;
            }
            identity.save(&*self.secrets)?;
        }
        session.roster = roster;
        session.roster_version = version;
        if session.roster.find(session.me()).is_none() {
            return Err(Error::RemovedFromRoster);
        }
        Ok(())
    }

    /// Opens and checks a roster from the server. Every one goes through here. If it can't be
    /// read or isn't a continuation of the trusted one, that is an alarm: it is stored before
    /// this returns [`Error::RosterNotTrusted`], and stays until a roster passes again.
    fn read_roster(&self, identity: &Identity, record: &EncryptedRecord) -> Result<VerifiedRoster> {
        let checked = open_record(&identity.key, record)
            .map_err(Error::from)
            .and_then(|content| verify(&content, identity));
        let alarm = checked.is_err();
        self.state
            .within(|state| state.write(space::META, meta::ROSTER_ALARM, &alarm))?;
        checked.map_err(|error| {
            log::error!("the server's list of devices was refused: {error}");
            Error::RosterNotTrusted
        })
    }

    /// Checks a roster from the server and takes it over.
    pub(crate) fn accept_roster(
        &self,
        session: &mut Session,
        record: &EncryptedRecord,
    ) -> Result<()> {
        // Also if the version is the known one: a device can encrypt two contents under it.
        let roster = self.read_roster(&session.identity, record)?;
        let head = roster.head();
        // The pin is behind if Daze was stopped between storing the list and the pin.
        if record.version == session.roster_version
            && head == session.roster.head()
            && head == session.identity.sync_pin
        {
            return Ok(());
        }
        self.trust(session, roster, record.version, false)
    }

    /// Fetches the roster as it is now.
    pub(crate) async fn update_roster(&self, session: &mut Session) -> Result<()> {
        let record: EncryptedRecord = self
            .transport
            .get(&session.identity.device, &session.roster_path())
            .await?;
        self.accept_roster(session, &record)
    }

    /// [`SyncClient::accept_roster`], but a refused roster isn't an error: returns the version of
    /// its record, which a repair has to write over. The session then keeps the roster trusted
    /// before.
    pub(crate) fn try_accept_roster(
        &self,
        session: &mut Session,
        record: &EncryptedRecord,
    ) -> Result<Option<u64>> {
        match self.accept_roster(session, record) {
            Err(Error::RosterNotTrusted) => Ok(Some(record.version)),
            done => done.map(|()| None),
        }
    }

    /// Seals a roster as the next version of its record.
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

    /// Uploads one record and says whether it was taken.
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

    /// Gets the key that another device made, or this one, if it didn't hear that its own
    /// rotation went through.
    async fn catch_up(&self, identity: &Identity) -> Result<()> {
        let answer: Call<RotatedKeyResponse> = self
            .transport
            .get(&identity.device, "/v1/devices/me/key")
            .await;
        let rotated = match answer {
            Err(failure) if failure.is(ErrorCode::NotFound) => return Err(Error::PairAgain),
            answer => answer?,
        };
        // The sender has to be a device this one knew before.
        let known = self.known_roster(identity)?;
        let sealed = SealedAccountKey::from_bytes(&rotated.sealed_key.0)?;
        let received = match sealed.open_rotated(&identity.key, &known, &identity.device) {
            Err(daze_crypto::Error::UnknownSender) => return Err(Error::PairAgain),
            received => received?,
        };
        let record = &rotated.roster;
        let opened = received
            .record_key()
            .open(record_in(record.id), record.version, &record.sealed.0)
            .and_then(|content| match received.finish(&content) {
                // The other device may have repaired the list without knowing all of it.
                Err(daze_crypto::Error::RosterNotTrusted) => {
                    received.finish_after_repair(&content, identity.reviewed_pin)
                }
                finished => finished.map(|(key, roster)| AcceptedRepair {
                    key,
                    roster,
                    reviewed: identity.reviewed_pin,
                    dropped: Vec::new(),
                }),
            });
        let AcceptedRepair {
            key,
            roster,
            reviewed,
            dropped,
        } = match opened {
            Ok(opened) => opened,
            Err(error) => {
                log::error!("the list of devices that came with a new key was refused: {error}");
                self.state
                    .within(|state| state.write(space::META, meta::ROSTER_ALARM, &true))?;
                return Err(Error::RosterNotTrusted);
            }
        };
        if key.generation() != rotated.generation {
            return Err(Error::UnexpectedAnswer);
        }

        let pending = PendingRemoval::load(&*self.secrets)?;
        let confirmed = pending.and_then(|pending| {
            let pin = pending.committed.filter(|head| roster.contains(head))?;
            let devices = pending.keep;
            Some(Confirmation { pin, devices })
        });
        let new = Identity {
            sync_pin: roster.head(),
            // The user agreed to the devices that this device's own removal left.
            reviewed_pin: confirmed
                .as_ref()
                .map_or(reviewed, |confirmed| confirmed.pin),
            never_reviewed: identity.never_reviewed && confirmed.is_none(),
            key,
            device: daze_crypto::DeviceKeys::from_bytes(&identity.device.expose_bytes()[..])?,
        };
        if roster.find(new.device.id()).is_none() {
            return Err(Error::RemovedFromRoster);
        }
        if !dropped.is_empty() {
            // First, and more than once if this is interrupted, but never not at all.
            self.state.within(|state| {
                let mut all: Vec<Dropped> =
                    state.read(space::META, meta::DROPPED)?.unwrap_or_default();
                for device in &dropped {
                    let id = device.keys.id().to_string();
                    if all.iter().all(|known| known.id != id) {
                        all.push(Dropped {
                            id,
                            name: device.name.clone(),
                        });
                    }
                }
                state.write(space::META, meta::DROPPED, &all)
            })?;
        }
        self.change_key(identity, &new, &roster, record.version, confirmed)
    }

    /// The roster stored here, for checking who sent a new key. The server can't be asked: it
    /// has only the new one, which this device can't read yet.
    pub(crate) fn known_roster(&self, identity: &Identity) -> Result<VerifiedRoster> {
        let stored = self
            .state
            .within(|state| load_roster(state, &identity.key))?;
        // Without it nobody can be recognized as a sender.
        let (content, _) = stored.ok_or(Error::PairAgain)?;
        verify(&content, identity)
    }

    /// Moves everything on this device to a new account key. Can be repeated if interrupted: it
    /// starts over from the old key, which is replaced last.
    pub(crate) fn change_key(
        &self,
        old: &Identity,
        new: &Identity,
        roster: &VerifiedRoster,
        roster_version: u64,
        confirmed: Option<Confirmation>,
    ) -> Result<()> {
        let ids = AlertIds::new(new.key.id_key());
        // Of the alerts to come, only the next can already be on some screen.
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
                    // An alert that couldn't be carried over comes back this way.
                    state.write(space::UNPUBLISHED, calendar, &())?;
                }
            }
            state.delete(space::META, meta::CURSOR)?;
            state.write(space::META, meta::KEY_CHANGED, &())?;
            state.write(space::META, meta::ROSTER_ALARM, &false)?;
            if let Some(confirmed) = &confirmed {
                store_reviewed(state, &confirmed.devices)?;
            }
            store_roster(state, &new.key, roster, roster_version, &self.runtime)
        })?;
        // The extension first. An alert under the new key may arrive at any moment.
        let now = self.runtime.now();
        let former = FormerAlertKey::replaced(old.key.alert_key(), now);
        AlertKeys::save(&*self.secrets, &new.key, Some(&former))?;
        new.save(&*self.secrets)?;
        if confirmed.is_some() {
            self.secrets.delete(REMOVAL_SECRET)?;
        }
        self.state
            .within(|state| state.delete(space::META, &roster_key(old.key.generation())))
    }

    /// Stores what a device needs that has just become a member. All other devices are pointed out
    /// to the user until they confirm them here.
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
            store_reviewed(state, &[identity.device.id()])?;
            state.write(space::META, meta::DEVICE_NAME, name)
        })?;
        AlertKeys::save(&*self.secrets, &identity.key, None)?;
        identity.save(&*self.secrets)?;
        self.secrets.delete(SETUP_SECRET)?;
        Ok(())
    }
}

fn verify(content: &RecordContent, identity: &Identity) -> Result<VerifiedRoster> {
    let pins = [identity.sync_pin, identity.reviewed_pin];
    Ok(VerifiedRoster::verify(
        content,
        identity.key.account_id(),
        &pins,
    )?)
}

fn store_roster(
    state: &dyn State,
    key: &AccountKey,
    roster: &VerifiedRoster,
    version: u64,
    runtime: &Runtime,
) -> Result<()> {
    // The server's record has the same content under the same version, or this one is about to
    // be it.
    let base = version.checked_sub(1).ok_or(Error::Damaged)?;
    let sealed = seal_record(key, &roster.to_record()?, base, &mut runtime.rng())?.sealed;
    state.write(
        space::META,
        &roster_key(key.generation()),
        &StoredRoster { version, sealed },
    )
}

/// What the user agreed to in a removal: these devices, in the roster up to this entry. It can
/// have grown since.
pub(crate) struct Confirmation {
    pub pin: RosterPin,
    pub devices: Vec<DeviceId>,
}

fn ids_in(roster: &VerifiedRoster) -> Vec<DeviceId> {
    let devices = roster.devices().iter();
    devices.map(|device| device.keys.id()).collect()
}

/// The IDs of the devices that were in the list when the user last reviewed it.
pub(crate) fn reviewed(state: &dyn State) -> Result<Vec<String>> {
    Ok(state.read(space::META, meta::REVIEWED)?.unwrap_or_default())
}

pub(crate) fn store_reviewed(state: &dyn State, devices: &[DeviceId]) -> Result<()> {
    let ids: Vec<String> = devices.iter().map(DeviceId::to_string).collect();
    state.write(space::META, meta::REVIEWED, &ids)
}
