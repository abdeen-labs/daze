//! Adding a device, with the iPhone always scanning.
//!
//! The QR code is the one channel the server can't see or touch, so everything rests on it.
//! Both codes carry a random 32-byte secret that is never sent to the server in any form.
//!
//! # The code
//!
//! `DAZE:` followed by Crockford Base32 (only characters from QR's compact alphanumeric
//! mode) of:
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 1 | version `1` |
//! | 1 | flow: `1` adds a Mac, `2` adds an iPhone |
//! | 16 | session ID, random |
//! | 8 | when it was made, `i64` Unix seconds |
//! | 64 | public keys of the device showing it, Ed25519 then X25519 |
//! | 32 | the one-time secret |
//! | 16 | account ID, only in flow 2 |
//!
//! The *transcript* is the field list `daze pairing v1`, flow, session ID, time, public keys,
//! account ID (empty in flow 1). Everything either side sends is bound to it.
//!
//! # Adding a Mac
//!
//! 1. The new Mac calls [`NewMac::start`], opens a session on the server with its public keys,
//!    and shows the code.
//! 2. The iPhone scans it ([`ScannedMac::scan`]), checks the age, and asks the user to
//!    confirm. [`ScannedMac::approve`] signs the Mac into the roster, seals the account key
//!    and that roster's head to the keys *in the code*, with a PSK derived from the secret,
//!    and signs the result.
//! 3. The Mac calls [`NewMac::accept`]. It checks the code's age, the iPhone's signature, that
//!    the sealed key was made with the PSK, and that it names this Mac, this session and the
//!    account ID delivered with it. Then [`crate::ReceivedKey::finish`] checks that the
//!    server's roster contains the head that came with the key, and both devices.
//!
//! The spec's code holds only the public key. The secret is added because public keys are no
//! secret from the server: with them alone it could seal an account key *it* chose to the new
//! Mac, which would then encrypt the user's data under a key the server knows.
//!
//! # Adding an iPhone
//!
//! 1. The Mac calls [`NewIphoneInvite::start`], opens a session, and shows the code.
//! 2. The new iPhone scans it ([`JoiningIphone::scan`]), checks the age, and posts its public
//!    keys with a proof: an HMAC-SHA256, under a key derived from the secret, of the fields
//!    `daze pairing claim v1`, the transcript, its public keys (64).
//! 3. The Mac calls [`NewIphoneInvite::verify`], which checks the code's age and the proof,
//!    then [`GenuineIphone::approve`], which does what the iPhone does in the other flow.
//! 4. The iPhone calls [`JoiningIphone::accept`]. It checks that the sender is the Mac whose
//!    keys were in the code, that the account is the one in the code, and the same things the
//!    Mac checks in the other flow.
//!
//! # Once, and for five minutes
//!
//! The server lets a session be claimed once and approved once, and ends it after five
//! minutes. The devices don't rely on it. The code's age is checked by the device that
//! scans it and, against its own clock, by the one that made it. The device that made a code
//! gives it up to look at an answer, good or bad, and then has to show a new one. Approving
//! can be repeated, for the same new device only, in case the roster changed meanwhile. The wait for the last message gets [`DELIVERY_GRACE_SECONDS`] more, so
//! that an approval in the last second isn't lost on the way.
//!
//! # What a hostile server can try
//!
//! - **Swap the new device's keys.** In flow 1 the iPhone uses only the keys in the code. In
//!   flow 2 the proof covers the keys, and the server lacks the secret to make another.
//! - **Swap the account key.** The PSK and the signature both cover it. The server has neither
//!   the secret nor, in flow 2, the Mac's private key.
//! - **Swap the approving device's keys**, to pose as a device later. They are in the signed
//!   and PSK-bound `info`.
//! - **Name another account.** The account ID is in `info`, and in flow 2 in the code.
//! - **Show the new device a different roster**, such as an old one or one with a device of
//!   its own. The right head comes with the account key.
//! - **Replay a message from an earlier session.** Every message is bound to the transcript
//!   and to a secret that is new each time.
//! - **Mix up the flows.** The flow is in the transcript.
//! - **Race the real device.** Without the secret it can only post a bad proof. That uses up
//!   the code and stops the pairing, which the server could do anyway by not answering.
//! - **Hold a message back.** The clocks above end the attempt.
//!
//! # What this doesn't stop
//!
//! Someone who can photograph the screen has the secret. If they claim an iPhone code before
//! the real iPhone does, they get the account key. The real iPhone is then told the code was
//! already used, and the app must treat that as an alarm: tell the user to look at the device
//! list on the Mac and remove what they don't recognize. Hide the code as soon as the session
//! is claimed. In flow 1 the user must be sure whose Mac they are scanning; ask before
//! approving.

use hmac::{Hmac, KeyInit, Mac};
use rand_core::CryptoRng;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::encoding::{Reader, base32_decode, base32_encode, field_list};
use crate::secret::Secret;
use crate::share::{Psk, Purpose};
use crate::{
    AccountId, AccountKey, DeviceKeys, DevicePublicKeys, Error, PairingSessionId, ReceivedKey,
    Result, SealedAccountKey, VerifiedRoster,
};

pub const CODE_LIFETIME_SECONDS: i64 = 5 * 60;
/// How much longer the last message may take to arrive.
pub const DELIVERY_GRACE_SECONDS: i64 = 60;
/// How far in the future a code may seem to be made, for clocks that disagree.
const CLOCK_TOLERANCE_SECONDS: i64 = 60;

const PREFIX: &str = "DAZE:";
const VERSION: u8 = 1;
const PSK_ID: &str = "daze pairing grant psk v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Flow {
    /// A new Mac shows the code and an iPhone in the account scans it.
    AddMac = 1,
    /// A Mac in the account shows the code and a new iPhone scans it.
    AddIphone = 2,
}

/// Which flow a scanned code starts, to choose between [`ScannedMac`] and [`JoiningIphone`].
pub fn flow_of(code: &str) -> Result<Flow> {
    Code::parse(code).map(|code| code.flow)
}

#[derive(Debug, Clone)]
struct Code {
    flow: Flow,
    session: PairingSessionId,
    made_at: i64,
    shown_by: DevicePublicKeys,
    secret: Secret<32>,
    account: Option<AccountId>,
}

impl Code {
    fn new(
        flow: Flow,
        shown_by: &DevicePublicKeys,
        account: Option<AccountId>,
        now: i64,
        rng: &mut impl CryptoRng,
    ) -> Self {
        Self {
            flow,
            session: PairingSessionId::random(rng),
            made_at: now,
            shown_by: *shown_by,
            secret: Secret::random(rng),
            account,
        }
    }

    fn to_text(&self) -> Zeroizing<String> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(138));
        bytes.extend([VERSION, self.flow as u8]);
        bytes.extend(self.session.as_bytes());
        bytes.extend(self.made_at.to_be_bytes());
        bytes.extend(self.shown_by.to_bytes());
        bytes.extend(self.secret.expose());
        if let Some(account) = &self.account {
            bytes.extend(account.as_bytes());
        }
        let encoded = Zeroizing::new(base32_encode(&bytes));
        Zeroizing::new([PREFIX, &encoded].concat())
    }

    fn parse(text: &str) -> Result<Self> {
        let encoded = text.trim().strip_prefix(PREFIX).ok_or(Error::Malformed)?;
        let bytes = Zeroizing::new(base32_decode(encoded).ok_or(Error::Malformed)?);
        let mut reader = Reader::new(&bytes);
        reader.version(VERSION)?;
        let flow = match reader.u8()? {
            1 => Flow::AddMac,
            2 => Flow::AddIphone,
            _ => return Err(Error::Malformed),
        };
        let code = Self {
            flow,
            session: PairingSessionId::from_bytes(reader.array()?),
            made_at: reader.i64()?,
            shown_by: DevicePublicKeys::from_slice(&reader.array()?)?,
            secret: Secret::from_slice(reader.take(32)?).ok_or(Error::Malformed)?,
            account: match flow {
                Flow::AddMac => None,
                Flow::AddIphone => Some(AccountId::from_bytes(reader.array()?)),
            },
        };
        reader.finish()?;
        Ok(code)
    }

    /// Reads a code this device scanned and refuses one that is old, for the other flow, or
    /// its own.
    fn scan(text: &str, flow: Flow, scanner: &DeviceKeys, now: i64) -> Result<Self> {
        let code = Self::parse(text)?;
        if code.flow != flow || code.shown_by == *scanner.public() {
            return Err(Error::WrongCode);
        }
        code.check_age(now, 0)?;
        Ok(code)
    }

    fn check_age(&self, now: i64, grace: i64) -> Result<()> {
        let age = now.saturating_sub(self.made_at);
        if age < -CLOCK_TOLERANCE_SECONDS {
            Err(Error::ClockSkew)
        } else if age >= CODE_LIFETIME_SECONDS + grace {
            Err(Error::CodeExpired)
        } else {
            Ok(())
        }
    }

    fn transcript(&self) -> Vec<u8> {
        field_list(
            "daze pairing v1",
            &[
                &[self.flow as u8],
                self.session.as_bytes(),
                &self.made_at.to_be_bytes(),
                &self.shown_by.to_bytes(),
                self.account.as_ref().map_or(&[], |id| id.as_bytes()),
            ],
        )
    }

    fn claim_mac(&self, claimant: &DevicePublicKeys) -> Hmac<Sha256> {
        let key = self
            .secret
            .derive(self.session.as_bytes(), "daze pairing claim key v1");
        let mut mac =
            Hmac::<Sha256>::new_from_slice(key.expose()).expect("HMAC accepts a key of any length");
        mac.update(&field_list(
            "daze pairing claim v1",
            &[&self.transcript(), &claimant.to_bytes()],
        ));
        mac
    }

    fn with_purpose<T>(&self, use_it: impl FnOnce(&Purpose) -> T) -> T {
        let key = self
            .secret
            .derive(self.session.as_bytes(), "daze pairing grant psk v1");
        use_it(&Purpose::Pairing {
            transcript: &self.transcript(),
            psk: Psk {
                key: &key,
                id: PSK_ID,
            },
        })
    }

    fn grant(
        &self,
        key: &AccountKey,
        roster: &VerifiedRoster,
        approver: &DeviceKeys,
        new_device: DevicePublicKeys,
        now: i64,
        rng: &mut impl CryptoRng,
    ) -> Result<Approval> {
        self.check_age(now, 0)?;
        let roster = roster.with_device(approver, new_device, now)?;
        let sealed_key = self.with_purpose(|purpose| {
            SealedAccountKey::seal(key, &roster, approver, &new_device, purpose, rng)
        })?;
        Ok(Approval {
            session: self.session,
            new_device,
            grant: PairingGrant {
                account: key.account_id(),
                approver: *approver.public(),
                sealed_key,
            },
            roster,
        })
    }

    fn accept(&self, grant: &PairingGrant, new_device: &DeviceKeys) -> Result<ReceivedKey> {
        self.with_purpose(|purpose| {
            grant
                .sealed_key
                .open(grant.account, &grant.approver, new_device, purpose)
        })
    }
}

/// What the new iPhone posts in flow 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingClaim {
    pub device: DevicePublicKeys,
    pub proof: [u8; 32],
}

/// What the approving device sends for the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingGrant {
    pub account: AccountId,
    pub approver: DevicePublicKeys,
    pub sealed_key: SealedAccountKey,
}

/// What the approving device does next: post the grant, register the new device's keys, and
/// store the roster, in one request. If the roster was changed by another device meanwhile,
/// verify the current one and approve again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub session: PairingSessionId,
    pub new_device: DevicePublicKeys,
    pub grant: PairingGrant,
    /// The roster with the new device in it.
    pub roster: VerifiedRoster,
}

/// Flow 1, on the new Mac.
///
/// A code works once. The compiler sees to it:
///
/// ```compile_fail,E0382
/// # use daze_crypto::{DeviceKeys, pairing::{NewMac, PairingGrant}};
/// fn twice(mac: NewMac, grant: &PairingGrant, keys: &DeviceKeys, now: i64) {
///     let _ = mac.accept(grant, keys, now);
///     let _ = mac.accept(grant, keys, now);
/// }
/// ```
#[derive(Debug)]
pub struct NewMac(Code);

impl NewMac {
    pub fn start(keys: &DeviceKeys, now: i64, rng: &mut impl CryptoRng) -> Self {
        Self(Code::new(Flow::AddMac, keys.public(), None, now, rng))
    }

    pub fn session(&self) -> PairingSessionId {
        self.0.session
    }

    /// The text to show as a QR code. Never log it or send it anywhere.
    pub fn code(&self) -> Zeroizing<String> {
        self.0.to_text()
    }

    pub fn accept(self, grant: &PairingGrant, keys: &DeviceKeys, now: i64) -> Result<ReceivedKey> {
        self.0.check_age(now, DELIVERY_GRACE_SECONDS)?;
        self.0.accept(grant, keys)
    }
}

/// Flow 1, on an iPhone in the account.
#[derive(Debug)]
pub struct ScannedMac(Code);

impl ScannedMac {
    pub fn scan(code: &str, keys: &DeviceKeys, now: i64) -> Result<Self> {
        Code::scan(code, Flow::AddMac, keys, now).map(Self)
    }

    pub fn session(&self) -> PairingSessionId {
        self.0.session
    }

    /// Call once the user has confirmed that they want to add this Mac.
    pub fn approve(
        &self,
        account_key: &AccountKey,
        roster: &VerifiedRoster,
        keys: &DeviceKeys,
        now: i64,
        rng: &mut impl CryptoRng,
    ) -> Result<Approval> {
        let new_mac = self.0.shown_by;
        self.0.grant(account_key, roster, keys, new_mac, now, rng)
    }
}

/// Flow 2, on a Mac in the account.
#[derive(Debug)]
pub struct NewIphoneInvite(Code);

impl NewIphoneInvite {
    pub fn start(
        account_key: &AccountKey,
        keys: &DeviceKeys,
        now: i64,
        rng: &mut impl CryptoRng,
    ) -> Self {
        let account = Some(account_key.account_id());
        Self(Code::new(Flow::AddIphone, keys.public(), account, now, rng))
    }

    pub fn session(&self) -> PairingSessionId {
        self.0.session
    }

    /// The text to show as a QR code. Never log it or send it anywhere.
    pub fn code(&self) -> Zeroizing<String> {
        self.0.to_text()
    }

    /// Checks that the claim comes from a device that saw the code.
    pub fn verify(self, claim: &PairingClaim, now: i64) -> Result<GenuineIphone> {
        self.0.check_age(now, 0)?;
        self.0
            .claim_mac(&claim.device)
            .verify_slice(&claim.proof)
            .map_err(|_| Error::BadSignature)?;
        Ok(GenuineIphone {
            code: self.0,
            iphone: claim.device,
        })
    }
}

/// Flow 2, on the Mac, once the iPhone has proved itself.
#[derive(Debug)]
pub struct GenuineIphone {
    code: Code,
    iphone: DevicePublicKeys,
}

impl GenuineIphone {
    /// `account_key` and `keys` must be the ones the invite was started with.
    pub fn approve(
        &self,
        account_key: &AccountKey,
        roster: &VerifiedRoster,
        keys: &DeviceKeys,
        now: i64,
        rng: &mut impl CryptoRng,
    ) -> Result<Approval> {
        // Anything else would send the iPhone a grant it can't accept.
        if self.code.account != Some(account_key.account_id())
            || self.code.shown_by != *keys.public()
        {
            return Err(Error::WrongCode);
        }
        self.code
            .grant(account_key, roster, keys, self.iphone, now, rng)
    }
}

/// Flow 2, on the new iPhone.
#[derive(Debug)]
pub struct JoiningIphone(Code);

impl JoiningIphone {
    pub fn scan(code: &str, keys: &DeviceKeys, now: i64) -> Result<Self> {
        Code::scan(code, Flow::AddIphone, keys, now).map(Self)
    }

    pub fn session(&self) -> PairingSessionId {
        self.0.session
    }

    pub fn claim(&self, keys: &DeviceKeys) -> PairingClaim {
        PairingClaim {
            device: *keys.public(),
            proof: self
                .0
                .claim_mac(keys.public())
                .finalize()
                .into_bytes()
                .into(),
        }
    }

    pub fn accept(self, grant: &PairingGrant, keys: &DeviceKeys, now: i64) -> Result<ReceivedKey> {
        self.0.check_age(now, DELIVERY_GRACE_SECONDS)?;
        if grant.approver != self.0.shown_by {
            return Err(Error::UnknownSender);
        }
        if Some(grant.account) != self.0.account {
            return Err(Error::WrongCode);
        }
        self.0.accept(grant, keys)
    }
}
