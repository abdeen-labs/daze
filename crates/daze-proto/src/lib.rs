//! The HTTP API between a device and Daze's alert server, version 1.
//!
//! These types and their documentation are the contract: the server and the client are each
//! written from them. `daze-crypto` defines how the encrypted parts are made and how
//! requests are signed. This crate treats them as bytes.
//!
//! # Conventions
//!
//! - Bodies are JSON in UTF-8, both ways, at most [`MAX_BODY_BYTES`] for a request. A request
//!   with nothing to say has an empty body and so does a `204` response.
//! - IDs are 32 lowercase hexadecimal characters. Other binary data is standard Base64 with
//!   padding, the form Swift's `Data(base64Encoded:)` reads.
//! - Times are whole Unix seconds.
//! - **Unknown fields are ignored** by both sides, so fields can be added within version 1. A
//!   new field must be safe to ignore; anything else needs a new path prefix.
//! - Anything but a 2xx carries an [`ErrorResponse`].
//! - The server calls `validate` on every request body that has one, before anything else.
//! - Every row the server stores is keyed by account, and every lookup includes the account
//!   of the device that signed the request. Another account's data is `not_found`.
//!
//! # Signing in
//!
//! There are no sessions or tokens. Every request except Google's carries the four headers
//! in [`headers`] and is signed as `daze_crypto::RequestToSign` describes, which also lists
//! what the server must do to stop replays. The endpoint table says whose key signs:
//!
//! - **member**: a registered device of an account.
//! - **newcomer**: a device in no account. The body carries its public keys, and the server
//!   checks that the signature and the `Daze-Device` header match them. Later requests about
//!   the same pairing session are checked against the keys the session holds.
//!
//! # The roster
//!
//! The server's list of devices decides who may call it. Who may have the account key is
//! decided by the **roster**: a log of signed entries (additions, removals, recovery keys)
//! that `daze_crypto::roster` defines and devices verify. It is stored as one encrypted
//! record, so the server sees neither entries nor signatures. The server knows which record
//! it is, and passes it along wherever a device needs it to check something:
//!
//! - It is written, in the same transaction, by every request that changes who has access:
//!   creating an account, approving a pairing, replacing the recovery key, and committing a
//!   rotation. A device that joins by recovery, or names itself, writes it with
//!   `POST /v1/records`.
//! - The *roster version* is that record's version. A write based on an old one is refused, so
//!   two devices can't extend the log in two directions. The client verifies the current
//!   roster, makes its change again, and retries.
//! - Any roster received goes through `VerifiedRoster::verify` or a `finish` method before
//!   anything in it is believed.
//!
//! # Endpoints
//!
//! | Request | Signed by | Body → response |
//! | --- | --- | --- |
//! | `POST /v1/accounts` | newcomer | [`CreateAccountRequest`] → `204` |
//! | `GET /v1/account` | member | → [`AccountResponse`] |
//! | `DELETE /v1/account` | member | → `204` |
//! | `GET /v1/devices` | member | → [`DevicesResponse`] |
//! | `DELETE /v1/devices/{device_id}` | member | → `204` |
//! | `PUT /v1/devices/me/push-token` | member | [`PushRegistration`] → `204` |
//! | `DELETE /v1/devices/me/push-token` | member | → `204` |
//! | `GET /v1/devices/me/key` | member | → [`RotatedKeyResponse`] |
//! | `POST /v1/pairing` | newcomer or member | [`OpenPairingRequest`] → [`OpenPairingResponse`] |
//! | `GET /v1/pairing/{session_id}` | either party | → [`PairingStatus`] |
//! | `POST /v1/pairing/{session_id}/claim` | newcomer | [`ClaimPairingRequest`] → `204` |
//! | `POST /v1/pairing/{session_id}/approve` | member | [`ApprovePairingRequest`] → `204` |
//! | `DELETE /v1/pairing/{session_id}` | either party | → `204` |
//! | `PUT /v1/recovery` | member | [`ReplaceRecoveryRequest`] → `204` |
//! | `POST /v1/recovery/login` | newcomer | [`RecoveryLoginRequest`] → [`RecoveryLoginResponse`] |
//! | `POST /v1/records` | member | [`PutRecordsRequest`] → [`PutRecordsResponse`] |
//! | `GET /v1/records/{record_id}` | member | → [`EncryptedRecord`] |
//! | `GET /v1/changes?…` | member | [`ChangesQuery`] → [`ChangesResponse`] |
//! | `GET /v1/alert-sets` | member | → [`AlertSetsResponse`] |
//! | `GET /v1/alert-sets/{calendar_id}?…` | member | [`AlertSetQuery`] → [`AlertSetResponse`] |
//! | `POST /v1/alert-sets/{calendar_id}` | member | [`PublishAlertsRequest`] → [`PublishAlertsResponse`] |
//! | `POST /v1/dismissals` | member | [`DismissRequest`] → `204` |
//! | `GET /v1/channels` | member | → [`ChannelsResponse`] |
//! | `PUT /v1/channels/{channel_id}` | member | [`PutChannelRequest`] → `204` |
//! | `DELETE /v1/channels/{channel_id}` | member | → `204` |
//! | `POST /v1/rotations` | member | [`StartRotationRequest`] → [`StartRotationResponse`] |
//! | `POST /v1/rotations/{rotation_id}/records` | member | [`StageRecordsRequest`] → `204` |
//! | `POST /v1/rotations/{rotation_id}/alerts` | member | [`StageAlertsRequest`] → `204` |
//! | `POST /v1/rotations/{rotation_id}/commit` | member | [`CommitRotationRequest`] → [`CommitRotationResponse`] |
//! | `DELETE /v1/rotations/{rotation_id}` | member | → `204` |
//! | `POST /v1/google/notifications` | Google, by channel token | → `204`; see [`PutChannelRequest`] |
//!
//! # What the server can see
//!
//! From the spec's list:
//!
//! - when each alert is sent, and how many there are;
//! - push tokens and IP addresses;
//! - record sizes;
//! - the calendar ID in Google's notices, which it must drop on arrival: never read
//!   `X-Goog-Resource-URI`, and never log the headers of that request.
//!
//! What this API reveals beyond that list. Each follows from something the spec asks for:
//!
//! - **When an event with an alert ends**, because a push expires then and Apple is told so.
//! - **Which alerts belong to one calendar**, and so how many calendars have alerts, because
//!   alert sets and their revisions are kept per calendar. The IDs are opaque.
//! - **That an alert was dismissed, when, and by which device.** Snoozing shows as a dismissal
//!   followed by a new alert in one particular set, which can be guessed to be a snooze.
//! - **Which calendars are Google's**, from the channels, and when each one changes.
//! - **Which of three sizes an alert's text has** ([`SEALED_ALERT_LENS`]).
//! - **The number of records, and when each changes**; the ID of the device list, from pairing.
//! - **Devices**: public keys, whether each is a Mac or an iPhone, the push environment, when
//!   it was added and when it calls. Not its name.
//! - Key generation numbers, and so when devices were removed; which invite code was used; the
//!   public key that recovery signs in with.
//!
//! It never receives event text, rules, settings, calendar names, account addresses, device
//! names, any private key, the recovery key, or the secret in a pairing code.

#![forbid(unsafe_code)]

pub mod account;
pub mod alerts;
pub mod channels;
pub mod data;
pub mod error;
pub mod pairing;
pub mod push;
pub mod records;
pub mod rotation;

pub use account::*;
pub use alerts::*;
pub use channels::*;
pub use data::*;
pub use error::*;
pub use pairing::*;
pub use push::*;
pub use records::*;
pub use rotation::*;

/// The largest request body, in bytes. The largest valid batch of alerts fits.
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// The headers of a signed request.
pub mod headers {
    /// The signing device's ID.
    pub const DEVICE: &str = "Daze-Device";
    /// Unix seconds, in decimal.
    pub const TIMESTAMP: &str = "Daze-Timestamp";
    /// 16 random bytes as 32 lowercase hexadecimal characters, new for every attempt.
    pub const NONCE: &str = "Daze-Nonce";
    /// The 64-byte Ed25519 signature in Base64.
    pub const SIGNATURE: &str = "Daze-Signature";
}
