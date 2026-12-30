//! The HTTP API between a device and Daze's alert server, version 1.
//!
//! These types and their documentation are the contract: the server and the client are each
//! written from them. `daze-crypto` defines how the encrypted parts are made and how
//! requests are signed. This crate treats them as bytes.
//!
//! # Conventions
//!
//! - Bodies are UTF-8 JSON, up to [`MAX_BODY_BYTES`] for requests. Requests with no payload
//!   and `204` responses have empty bodies.
//! - IDs are 32 lowercase hexadecimal characters. Other binary data is standard Base64 with
//!   padding (the format Swift's `Data(base64Encoded:)` accepts).
//! - Timestamps are whole Unix seconds.
//! - **Unknown fields are ignored** by both sides, allowing additive changes within version 1.
//!   New fields must be safe to ignore; breaking changes require a new path prefix.
//! - Every non-2xx response carries an [`ErrorResponse`].
//! - The server calls `validate` on every request body that defines it before any further
//!   processing.
//! - Every stored row is scoped to an account, and every lookup filters by the signing device's
//!   account. Data belonging to another account returns `not_found`.
//!
//! # Authentication
//!
//! There are no sessions or bearer tokens. Every request except Google notifications carries
//! the four headers in [`headers`] and is signed as specified by `daze_crypto::RequestToSign`,
//! which also defines the server's replay protection requirements. The endpoint table lists
//! which key signs each request:
//!
//! - **member**: a device registered in an account.
//! - **newcomer**: a device not yet registered in any account. The request body carries its
//!   public keys, and the server verifies that the signature and `Daze-Device` header match
//!   them. Subsequent requests for the same pairing session are verified against the keys
//!   stored on that session.
//!
//! # The roster
//!
//! The server's device table controls API access. Account key access is controlled by the
//! **roster**: an append-only log of signed entries (additions, removals, and recovery key
//! updates) defined by `daze_crypto::roster` and verified by devices. It is stored as a single
//! encrypted record so the server cannot read its entries or signatures. The server tracks
//! which record ID holds the roster and returns it wherever a device needs to verify it:
//!
//! - It is updated atomically in the same transaction by every request that changes access:
//!   creating an account, approving a pairing, replacing the recovery key, and committing a
//!   rotation. A device that joins via recovery or renames itself updates it via
//!   `POST /v1/records`.
//! - The *roster version* is that record's version. Writes based on a stale version are
//!   rejected, preventing two devices from forking the log. On conflict, the client verifies
//!   the current roster, reapplies its change, and retries.
//! - Every received roster must pass `VerifiedRoster::verify` or a `finish` method before its
//!   contents are trusted.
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
//! # Server visibility
//!
//! Per the privacy specification, the server observes:
//!
//! - when each alert is sent and how many alerts exist;
//! - push tokens and IP addresses;
//! - record sizes;
//! - the calendar ID in Google webhook headers, which must be dropped on arrival: never read
//!   `X-Goog-Resource-URI` and never log the headers of that request.
//!
//! Additional metadata exposed by this API as a consequence of protocol requirements:
//!
//! - **When an event with an alert ends**, because `apns-expiration` is set to the event end time.
//! - **Which alerts belong to the same calendar** (and thus how many calendars have alerts),
//!   because alert sets and revisions are stored per calendar. Calendar IDs are opaque.
//! - **That an alert was dismissed, when, and by which device.** Snoozing appears as a
//!   dismissal followed by a new alert in a dedicated alert set, making snoozes identifiable.
//! - **Which calendars are Google calendars** (from registered channels) and when each changes.
//! - **Which of three size buckets an alert's ciphertext falls into** ([`SEALED_ALERT_LENS`]).
//!   Whether the alert carries a call link never changes the bucket.
//! - **The number of records, when each changes**, and which record ID holds the roster (known
//!   from pairing and account creation).
//! - **Device metadata**: public keys, platform (macOS or iOS), push environment, registration
//!   time, and request timestamps—never device names.
//! - Key generation numbers (revealing when devices were removed), which invite code was
//!   redeemed, and the recovery login public key.
//!
//! The server never receives event text, rules, settings, calendar names, account email
//! addresses, device names, private keys, the recovery key, or pairing code secrets.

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

/// Maximum request body size in bytes (fits a maximum-size batch of alerts).
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// HTTP headers required on signed requests.
pub mod headers {
    /// Signing device ID.
    pub const DEVICE: &str = "Daze-Device";
    /// Unix timestamp in decimal seconds.
    pub const TIMESTAMP: &str = "Daze-Timestamp";
    /// 16 random bytes encoded as 32 lowercase hex characters; fresh for every attempt.
    pub const NONCE: &str = "Daze-Nonce";
    /// 64-byte Ed25519 signature encoded as Base64.
    pub const SIGNATURE: &str = "Daze-Signature";
}
