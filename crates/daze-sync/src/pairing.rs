//! Adding a device with a QR code. The iPhone always scans.
//!
//! | | The device showing the code | The iPhone scanning it |
//! | --- | --- | --- |
//! | **A new Mac** | [`SyncClient::show_joining_code`], then [`SyncClient::check_joining`] until it is [`JoinProgress::Joined`] | [`SyncClient::scan_mac_code`]; ask the user whether they are adding this Mac; [`SyncClient::approve_mac`] |
//! | **A new iPhone** | [`SyncClient::show_invite`], then [`SyncClient::check_invite`] until it is [`InviteProgress::Added`] | [`SyncClient::scan_invite`], then [`SyncClient::check_joining`] |
//!
//! Check about once a second while the code is on screen. Take the code off as soon as
//! [`Joining::code`] or [`Invite::code`] is `None`. After a [temporary](Error::is_temporary)
//! error keep checking; any other ends this attempt, and the user needs a new code. Tell the
//! user about [alarms](Error::is_alarm): somebody else may have used the code, and the device
//! list on the device that showed it says who.
//!
//! None of this survives a restart. A code is good for five minutes, and starting over is
//! easier than resuming.

use daze_crypto::pairing::{
    CODE_LIFETIME_SECONDS, DELIVERY_GRACE_SECONDS, GenuineIphone, JoiningIphone, NewIphoneInvite,
    NewMac, PairingClaim, PairingGrant, ScannedMac,
};
use daze_crypto::{
    DeviceId, DeviceKeys, PairingSessionId, ReceivedKey, SealedAccountKey, VerifiedRoster, pairing,
};
use daze_proto::{
    ApprovePairingRequest, Bytes, ClaimPairingRequest, ErrorCode, NewDevice, OpenPairingRequest,
    OpenPairingResponse, PairingFlow, PairingStatus, Platform,
};
use zeroize::Zeroizing;

use crate::client::{ROUNDS, Session, ThisDevice};
use crate::convert::{account_in, fixed, keys_in, keys_out, record_in, session_out};
use crate::custody::Identity;
use crate::transport::Call;
use crate::{Error, Result, SyncClient};

fn path(session: PairingSessionId) -> String {
    format!("/v1/pairing/{}", session_out(session))
}

/// This device on its way into an account.
pub struct Joining {
    device: DeviceKeys,
    name: String,
    session: PairingSessionId,
    by: Option<JoiningBy>,
    /// The server knows that this device wants to join.
    announced: bool,
    /// By this device's clock, for the last message.
    ends_at: i64,
}

enum JoiningBy {
    Showing(NewMac),
    Scanned(JoiningIphone),
}

impl Joining {
    /// The text for the QR code, on a Mac. `None` on an iPhone, and once the code is used up.
    /// Never log it or send it anywhere.
    pub fn code(&self) -> Option<Zeroizing<String>> {
        match &self.by {
            Some(JoiningBy::Showing(mac)) => Some(mac.code()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinProgress {
    Waiting,
    /// This device is a member now. Sync, then publish the alerts of every calendar.
    Joined,
}

/// A Mac's code on an iPhone that is in the account.
pub struct ScannedMacCode {
    mac: ScannedMac,
    sent: Option<Approving>,
}

/// A code with which a Mac lets an iPhone into its account.
pub struct Invite {
    session: PairingSessionId,
    generation: u32,
    waiting: Option<NewIphoneInvite>,
    genuine: Option<GenuineIphone>,
    sent: Option<Approving>,
    ends_at: i64,
}

impl Invite {
    /// The text for the QR code, or `None` once an iPhone has used it. Never log it or send it
    /// anywhere.
    pub fn code(&self) -> Option<Zeroizing<String>> {
        self.waiting.as_ref().map(NewIphoneInvite::code)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InviteProgress {
    Waiting,
    Added(DeviceId),
}

/// An approval that may have reached the server. It has to be sent again as it is: another one
/// would look like somebody else's.
struct Approving {
    session: PairingSessionId,
    request: ApprovePairingRequest,
    roster: VerifiedRoster,
}

impl SyncClient {
    /// On a new Mac: opens a session and makes the code for an iPhone to scan. `name` is what
    /// the other devices will call this one.
    pub async fn show_joining_code(&self, name: &str) -> Result<Joining> {
        self.refuse_if_member()?;
        self.expect(ThisDevice::Mac)?;
        let mut rng = self.runtime.rng();
        let device = DeviceKeys::generate(&mut rng);
        let now = self.runtime.now();
        let mac = NewMac::start(&device, now, &mut rng);
        let session = mac.session();
        let new = self.as_new(&device);
        self.open_session(&device, session, PairingFlow::AddMac, Some(new))
            .await?;
        Ok(Joining {
            device,
            name: name.to_owned(),
            session,
            by: Some(JoiningBy::Showing(mac)),
            announced: true,
            ends_at: now + CODE_LIFETIME_SECONDS + DELIVERY_GRACE_SECONDS,
        })
    }

    /// On a new iPhone: reads the code on a Mac's screen. Sends nothing yet; the first
    /// [`SyncClient::check_joining`] does.
    pub fn scan_invite(&self, code: &str, name: &str) -> Result<Joining> {
        self.refuse_if_member()?;
        self.expect(ThisDevice::Iphone)?;
        let device = DeviceKeys::generate(&mut self.runtime.rng());
        let now = self.runtime.now();
        let iphone = JoiningIphone::scan(code, &device, now).map_err(scanning)?;
        Ok(Joining {
            device,
            name: name.to_owned(),
            session: iphone.session(),
            by: Some(JoiningBy::Scanned(iphone)),
            announced: false,
            ends_at: now + CODE_LIFETIME_SECONDS + DELIVERY_GRACE_SECONDS,
        })
    }

    /// On the new device: whether it was let in.
    pub async fn check_joining(&self, joining: &mut Joining) -> Result<JoinProgress> {
        let _turn = self.turn.lock().await;
        self.refuse_if_member()?;
        let Some(by) = &joining.by else {
            return Err(Error::PairingOver);
        };
        let now = self.runtime.now();
        if now > joining.ends_at {
            joining.by = None;
            return Err(Error::PairingExpired);
        }
        if let JoiningBy::Scanned(iphone) = by
            && !joining.announced
        {
            let claim = iphone.claim(&joining.device);
            let claimed = self.claim(&joining.device, joining.session, &claim).await;
            if let Err(error) = &claimed
                && !error.is_temporary()
            {
                joining.by = None;
            }
            claimed?;
            joining.announced = true;
        }
        let status = self.status(&joining.device, joining.session).await;
        let (grant, roster) = match status {
            Ok(PairingStatus::Approved {
                account_id,
                approver,
                sealed_key,
                roster,
            }) => {
                let grant = PairingGrant {
                    account: account_in(account_id),
                    approver: keys_in(&approver)?,
                    sealed_key: SealedAccountKey::from_bytes(&sealed_key.0)?,
                };
                (grant, roster)
            }
            Ok(_) => return Ok(JoinProgress::Waiting),
            Err(error) => {
                if !error.is_temporary() {
                    joining.by = None;
                }
                return Err(error);
            }
        };
        // From here on the code is used up, whatever comes of it.
        let received = match joining.by.take() {
            Some(JoiningBy::Showing(mac)) => mac.accept(&grant, &joining.device, now),
            Some(JoiningBy::Scanned(iphone)) => iphone.accept(&grant, &joining.device, now),
            None => return Err(Error::PairingOver),
        };
        let received = received.map_err(answering)?;
        let (key, trusted) = finish(&received, &roster).map_err(answering)?;
        let identity = Identity {
            key,
            device: DeviceKeys::from_bytes(&joining.device.expose_bytes()[..])?,
            sync_pin: trusted.head(),
            // The device that let this one in is trusted for what the list is, but who the devices
            // in it are is for the user to say here.
            reviewed_pin: trusted.head(),
            never_reviewed: true,
        };
        self.join(&identity, &trusted, roster.version, &joining.name)?;
        Ok(JoinProgress::Joined)
    }

    /// Gives up. Not needed, but the server then forgets the session at once.
    pub async fn cancel_joining(&self, joining: &Joining) -> Result<()> {
        let path = path(joining.session);
        Ok(self
            .transport
            .delete_if_there(&joining.device, &path)
            .await?)
    }

    /// On an iPhone in the account: reads the code on a new Mac's screen. **Ask the user** if
    /// they want to add this Mac before [`SyncClient::approve_mac`]: it gets to see everything.
    pub fn scan_mac_code(&self, code: &str) -> Result<ScannedMacCode> {
        self.expect(ThisDevice::Iphone)?;
        let identity = self.identity()?;
        let now = self.runtime.now();
        Ok(ScannedMacCode {
            mac: ScannedMac::scan(code, &identity.device, now).map_err(scanning)?,
            sent: None,
        })
    }

    /// Lets the Mac in. Call it again after a temporary error. Returns the new device's ID.
    pub async fn approve_mac(&self, code: &mut ScannedMacCode) -> Result<DeviceId> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        let mac = &code.mac;
        let approval = |session: &Session| {
            let identity = &session.identity;
            mac.approve(
                &identity.key,
                &session.roster,
                &identity.device,
                self.runtime.now(),
                &mut self.runtime.rng(),
            )
        };
        self.approve(&mut session, Platform::Macos, &mut code.sent, approval)
            .await
    }

    /// On a Mac in the account: opens a session and makes the code for a new iPhone to scan.
    pub async fn show_invite(&self) -> Result<Invite> {
        self.expect(ThisDevice::Mac)?;
        let turn = self.turn.lock().await;
        let session = self.refresh(&turn).await?;
        let identity = &session.identity;
        let now = self.runtime.now();
        let invite = NewIphoneInvite::start(
            &identity.key,
            &identity.device,
            now,
            &mut self.runtime.rng(),
        );
        let id = invite.session();
        self.open_session(&identity.device, id, PairingFlow::AddIphone, None)
            .await?;
        Ok(Invite {
            session: id,
            generation: session.generation(),
            waiting: Some(invite),
            genuine: None,
            sent: None,
            ends_at: now + CODE_LIFETIME_SECONDS + DELIVERY_GRACE_SECONDS,
        })
    }

    /// On the Mac that shows the code: whether an iPhone has used it. If one has and it proves
    /// that it saw the code, this lets it in.
    pub async fn check_invite(&self, invite: &mut Invite) -> Result<InviteProgress> {
        let turn = self.turn.lock().await;
        let mut session = self.refresh(&turn).await?;
        let now = self.runtime.now();
        if invite.genuine.is_none() {
            if invite.waiting.is_none() {
                return Err(Error::PairingOver);
            }
            if now > invite.ends_at || invite.generation != session.generation() {
                invite.waiting = None;
                return Err(Error::PairingExpired);
            }
            let status = self.status(&session.identity.device, invite.session).await;
            let (device, proof) = match status {
                Ok(PairingStatus::Claimed { device, proof }) => (device, proof),
                Ok(PairingStatus::Open) => return Ok(InviteProgress::Waiting),
                // This device hasn't approved anything.
                Ok(_) => {
                    invite.waiting = None;
                    return Err(Error::PairingCodeUsed);
                }
                Err(error) => {
                    if !error.is_temporary() {
                        invite.waiting = None;
                    }
                    return Err(error);
                }
            };
            let Some(waiting) = invite.waiting.take() else {
                return Err(Error::PairingOver);
            };
            let claim = keys_in(&device.keys).map(|device| PairingClaim {
                device,
                proof: proof.0,
            });
            let genuine = match claim {
                Ok(claim) => waiting.verify(&claim, now).map_err(answering),
                Err(_) => Err(Error::PairingNotGenuine),
            };
            match genuine {
                Ok(genuine) => invite.genuine = Some(genuine),
                Err(error) => {
                    // So that whoever it was isn't kept waiting. Nothing depends on it.
                    let path = path(invite.session);
                    let _ = self.transport.delete(&session.identity.device, &path).await;
                    return Err(error);
                }
            }
        }
        let Some(genuine) = &invite.genuine else {
            return Err(Error::PairingOver);
        };
        if invite.generation != session.generation() {
            invite.genuine = None;
            return Err(Error::PairingExpired);
        }
        let approval = |session: &Session| {
            let identity = &session.identity;
            genuine.approve(
                &identity.key,
                &session.roster,
                &identity.device,
                self.runtime.now(),
                &mut self.runtime.rng(),
            )
        };
        let added = self
            .approve(&mut session, Platform::Ios, &mut invite.sent, approval)
            .await;
        if added.as_ref().is_err_and(|error| !error.is_temporary()) {
            invite.genuine = None;
        }
        added.map(InviteProgress::Added)
    }

    /// Takes the code back.
    pub async fn cancel_invite(&self, invite: &Invite) -> Result<()> {
        let identity = self.identity()?;
        let path = path(invite.session);
        Ok(self
            .transport
            .delete_if_there(&identity.device, &path)
            .await?)
    }

    async fn approve(
        &self,
        session: &mut Session,
        platform: Platform,
        sent: &mut Option<Approving>,
        approval: impl Fn(&Session) -> daze_crypto::Result<pairing::Approval>,
    ) -> Result<DeviceId> {
        for _ in 0..ROUNDS {
            let approving = match sent {
                Some(approving) if approving.request.generation == session.generation() => {
                    approving
                }
                _ => {
                    let approval = approval(session).map_err(scanning)?;
                    sent.insert(Approving {
                        session: approval.session,
                        request: ApprovePairingRequest {
                            device: NewDevice {
                                keys: keys_out(&approval.new_device),
                                platform,
                            },
                            generation: session.generation(),
                            approver: keys_out(&approval.grant.approver),
                            sealed_key: fixed(&approval.grant.sealed_key.to_bytes())?,
                            roster: self.seal_roster(session, &approval.roster)?,
                        },
                        roster: approval.roster,
                    })
                }
            };
            let new = keys_in(&approving.request.device.keys)?.id();
            let path = format!("{}/approve", path(approving.session));
            let answer = self
                .transport
                .tell(&session.identity.device, "POST", &path, &approving.request)
                .await;
            match answer {
                Ok(()) => {
                    let version = approving.request.roster.base_version + 1;
                    let roster = approving.roster.clone();
                    // Another device may have added to it since, if this is a repetition.
                    if version > session.roster_version {
                        self.trust(session, roster, version, true)?;
                    }
                    *sent = None;
                    return Ok(new);
                }
                Err(failure) if failure.is(ErrorCode::StaleVersion) => {
                    // Refused, so there is nothing to repeat.
                    *sent = None;
                    self.update_roster(session).await?;
                }
                Err(failure) if failure.is(ErrorCode::PairingAlreadyUsed) => {
                    return Err(Error::PairingCodeUsed);
                }
                Err(failure) if failure.is(ErrorCode::NotFound) => {
                    return Err(Error::PairingExpired);
                }
                Err(failure) => return Err(failure.error),
            }
        }
        Err(Error::Busy { retry_after: None })
    }

    async fn open_session(
        &self,
        device: &DeviceKeys,
        session: PairingSessionId,
        flow: PairingFlow,
        new: Option<NewDevice>,
    ) -> Result<()> {
        let request = OpenPairingRequest {
            session_id: session_out(session),
            flow,
            device: new,
        };
        let answer: Call<OpenPairingResponse> =
            self.transport.ask(device, "/v1/pairing", &request).await;
        match answer {
            // The ID is random, so the session is the one that the lost attempt opened.
            Err(failure) if failure.uncertain && failure.is(ErrorCode::AlreadyExists) => Ok(()),
            answer => answer.map(drop).map_err(Error::from),
        }
    }

    async fn claim(
        &self,
        device: &DeviceKeys,
        session: PairingSessionId,
        claim: &PairingClaim,
    ) -> Result<()> {
        let request = ClaimPairingRequest {
            device: self.as_new(device),
            proof: Bytes(claim.proof),
        };
        let path = format!("{}/claim", path(session));
        match self.transport.tell(device, "POST", &path, &request).await {
            Err(failure) if failure.is(ErrorCode::PairingAlreadyUsed) => {
                Err(Error::PairingCodeUsed)
            }
            Err(failure) if failure.is(ErrorCode::NotFound) => Err(Error::PairingExpired),
            answer => Ok(answer?),
        }
    }

    async fn status(
        &self,
        device: &DeviceKeys,
        session: PairingSessionId,
    ) -> Result<PairingStatus> {
        match self.transport.get(device, &path(session)).await {
            Err(failure) if failure.is(ErrorCode::NotFound) => Err(Error::PairingExpired),
            answer => Ok(answer?),
        }
    }

    fn expect(&self, device: ThisDevice) -> Result<()> {
        if self.device == device {
            Ok(())
        } else {
            Err(Error::WrongCode)
        }
    }
}

fn finish(
    received: &ReceivedKey,
    record: &daze_proto::EncryptedRecord,
) -> daze_crypto::Result<(daze_crypto::AccountKey, VerifiedRoster)> {
    let content =
        received
            .record_key()
            .open(record_in(record.id), record.version, &record.sealed.0)?;
    received.finish(&content)
}

/// What is wrong with a code that was scanned: the user picked the wrong one or was too late.
fn scanning(error: daze_crypto::Error) -> Error {
    match error {
        daze_crypto::Error::Malformed
        | daze_crypto::Error::UnsupportedVersion(_)
        | daze_crypto::Error::InvalidPublicKey => Error::WrongCode,
        other => other.into(),
    }
}

/// What is wrong with an answer to a code. Unless time ran out, somebody made it up.
fn answering(error: daze_crypto::Error) -> Error {
    match error {
        daze_crypto::Error::CodeExpired | daze_crypto::Error::ClockSkew => error.into(),
        _ => Error::PairingNotGenuine,
    }
}
