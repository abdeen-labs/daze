//! Device pairing via QR code, with the iPhone always acting as the scanner.
//!
//! The QR code is the sole out-of-band channel hidden from the server, so pairing security
//! rests on it. Both flows embed a random 32-byte secret that is never sent to the server.
//!
//! # QR code format
//!
//! `DAZE:` followed by Crockford Base32 (using only characters in QR alphanumeric mode) of:
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 1 | version `1` |
//! | 1 | flow: `1` adds a Mac, `2` adds an iPhone |
//! | 16 | random session ID |
//! | 8 | creation timestamp, `i64` Unix seconds |
//! | 64 | public keys of the displaying device, Ed25519 then X25519 |
//! | 32 | one-time secret |
//! | 16 | account ID (flow 2 only) |
//!
//! The *transcript* is the field list `daze pairing v1`, flow, session ID, timestamp, public
//! keys, and account ID (empty in flow 1). Every message exchanged is bound to this transcript.
//!
//! # Adding a Mac (flow 1)
//!
//! 1. The new Mac calls [`NewMac::start`], opens a server session with its public keys, and
//!    displays the QR code.
//! 2. The iPhone scans the code ([`ScannedMac::scan`]), checks its age, and prompts the user
//!    to confirm. [`ScannedMac::approve`] appends the Mac to the roster, seals the account key
//!    and roster head to the public keys *from the QR code* using a PSK derived from the
//!    secret, and signs the ciphertext.
//! 3. The Mac calls [`NewMac::accept`], verifying code age, the iPhone's signature, the PSK,
//!    and binding to this Mac, session, and account ID. [`crate::ReceivedKey::finish`] then
//!    verifies that the server's roster contains the sealed head and both devices.
//!
//! Including the out-of-band secret closes an attack where a server holding only the public
//! keys seals a server-chosen account key to the new Mac.
//!
//! # Adding an iPhone (flow 2)
//!
//! 1. The Mac calls [`NewIphoneInvite::start`], opens a server session, and displays the QR code.
//! 2. The new iPhone scans the code ([`JoiningIphone::scan`]), checks its age, and posts its
//!    public keys with an HMAC-SHA256 proof (keyed from the secret) over `daze pairing claim v1`,
//!    the transcript, and its 64-byte public keys.
//! 3. The Mac calls [`NewIphoneInvite::verify`] to check code age and the HMAC proof, then
//!    [`GenuineIphone::approve`] to seal the account key and update the roster.
//! 4. The iPhone calls [`JoiningIphone::accept`], verifying that the sender matches the Mac
//!    from the QR code, the account ID matches the QR code, and all checks from flow 1 pass.
//!
//! # Single-use and expiration
//!
//! Although the server limits each session to one claim, one approval, and five minutes,
//! devices enforce these bounds locally. Both the scanner and the displaying device check code
//! age against their own clocks. The displaying device consumes its session state upon handling
//! a response (valid or invalid), requiring a fresh QR code for any retry. Approval may be
//! retried for the same new device if the roster changed concurrently. Waiting for the final
//! message allows [`DELIVERY_GRACE_SECONDS`] beyond code expiration so a last-second approval
//! is not dropped in flight.
//!
//! # Threat model (malicious server)
//!
//! - **Key substitution on the joining device**: flow 1 uses only keys from the QR code; flow
//!   2 authenticates the joining keys with the secret-keyed HMAC.
//! - **Account key substitution**: protected by both the PSK and the approver's signature
//!   (and the server lacks both the secret and, in flow 2, the Mac's private key).
//! - **Approver key substitution**: approver public keys are bound into signed, PSK-bound `info`.
//! - **Cross-account injection**: account ID is bound into `info` (and the QR code in flow 2).
//! - **Roster substitution**: the expected roster head is sealed inside the account key grant.
//! - **Cross-session replay**: every message is bound to the transcript and a fresh secret.
//! - **Cross-flow confusion**: the flow discriminator is included in the transcript.
//! - **Racing the real device**: without the secret, the server can only submit an invalid
//!   proof, which aborts the session (no worse than denial of service).
//! - **Delayed delivery**: local expiration checks bound session lifetime.
//!
//! # Out-of-scope threats
//!
//! Anyone who photographs the QR code obtains the secret. If an attacker claims an `add_iphone`
//! code before the real iPhone, they receive the account key; the real iPhone receives
//! `pairing_already_used`, which the app must treat as a security alert instructing the user
//! to inspect the device list on the Mac and remove any unrecognized device. Hide the QR code
//! as soon as a claim arrives. In flow 1, the user must verify which Mac they are scanning
//! before approving.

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

    /// Parses a scanned code and rejects expired, mismatched-flow, or self-generated codes.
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

/// Output of approving a pairing: submit the grant, register the new device's keys, and store
/// the updated roster in one request. If the roster changed concurrently, verify the current
/// roster and approve again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub session: PairingSessionId,
    pub new_device: DevicePublicKeys,
    pub grant: PairingGrant,
    /// The roster with the new device in it.
    pub roster: VerifiedRoster,
}

/// Flow 1 state on the new Mac. Single-use is enforced by move semantics:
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
