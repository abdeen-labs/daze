//! Who sent a request: the server's half of `daze_crypto::auth`.

use axum::body::{Body, Bytes};
use axum::extract::{FromRequest, Request};
use axum::http::Uri;
use daze_crypto::{DevicePublicKeys, Error, NONCE_RETENTION_SECONDS, RequestToSign};
use daze_proto::{
    AccountId, DeviceId, ErrorCode, MAX_BODY_BYTES, NewDevice, Platform, PublicKey, headers,
};
use serde::Deserialize;
use serde::de::value::StrDeserializer;
use serde::de::{DeserializeOwned, IntoDeserializer};
use sha2::{Digest, Sha256};

use crate::App;
use crate::error::{ApiError, Result};
use crate::limits::ClientAddress;

/// The most a newcomer may send. Its largest request has one record in it, and strangers
/// shouldn't be able to make the server hold more.
const MAX_NEWCOMER_BODY_BYTES: usize = 1024 * 1024;

pub(crate) fn device_id(id: DeviceId) -> daze_crypto::DeviceId {
    daze_crypto::DeviceId::from_bytes(id.0)
}

pub(crate) fn proto_device_id(keys: &DevicePublicKeys) -> DeviceId {
    DeviceId(*keys.id().as_bytes())
}

pub(crate) fn device_keys(keys: &daze_proto::DeviceKeys) -> Result<DevicePublicKeys> {
    DevicePublicKeys::new(keys.signing.0, keys.sealing.0)
        .map_err(|_| ApiError::invalid("the device's keys are not valid"))
}

/// Refuses an Ed25519 key with which signatures could be forged.
pub(crate) fn check_login_key(key: &PublicKey) -> Result<()> {
    DevicePublicKeys::new(key.0, [0; 32])
        .map(drop)
        .map_err(|_| ApiError::invalid("the login key is not valid"))
}

/// The header holds the same text that a JSON body would.
fn decode_signature(text: &str) -> Option<[u8; 64]> {
    let text: StrDeserializer<'_, serde::de::value::Error> = text.into_deserializer();
    daze_proto::Signature::deserialize(text)
        .ok()
        .map(|bytes| bytes.0)
}

/// A request with well-formed signature headers. Nothing in it is to be believed yet.
pub(crate) struct Signed {
    pub device: DeviceId,
    timestamp: i64,
    nonce: [u8; 16],
    signature: [u8; 64],
    method: String,
    pub uri: Uri,
    pub body: Bytes,
    pub address: ClientAddress,
}

struct Unread {
    signed: Signed,
    body: Body,
}

impl Unread {
    fn new(request: Request) -> Result<Self> {
        let (parts, body) = request.into_parts();
        let header = |name: &str| {
            let mut values = parts.headers.get_all(name).iter();
            let value = values.next()?.to_str().ok()?;
            values.next().is_none().then_some(value)
        };
        let signed = || {
            let nonce: daze_proto::RotationId = header(headers::NONCE)?.parse().ok()?;
            Some(Signed {
                device: header(headers::DEVICE)?.parse().ok()?,
                timestamp: header(headers::TIMESTAMP)?.parse().ok()?,
                nonce: nonce.0,
                signature: decode_signature(header(headers::SIGNATURE)?)?,
                method: parts.method.as_str().to_owned(),
                uri: parts.uri.clone(),
                body: Bytes::new(),
                address: parts
                    .extensions
                    .get()
                    .copied()
                    .unwrap_or(ClientAddress::UNKNOWN),
            })
        };
        let signed = signed().ok_or_else(ApiError::bad_signature)?;
        Ok(Self { signed, body })
    }

    async fn read(mut self, limit: usize) -> Result<Signed> {
        self.signed.body = axum::body::to_bytes(self.body, limit)
            .await
            .map_err(|_| ApiError::new(ErrorCode::TooLarge, "the body is too large"))?;
        Ok(self.signed)
    }
}

pub(crate) fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    // serde's own message can quote the request.
    serde_json::from_slice(body)
        .map_err(|_| ApiError::invalid("the body is not what this request takes"))
}

impl Signed {
    pub fn request<'a>(&'a self, app: &'a App) -> RequestToSign<'a> {
        RequestToSign {
            host: &app.config().public_host,
            method: &self.method,
            path_and_query: self.uri.path_and_query().map_or("/", |path| path.as_str()),
            device_id: device_id(self.device),
            timestamp: self.timestamp,
            nonce: self.nonce,
            body: &self.body,
        }
    }

    /// Checks the signature, the time and that the request is new, in the order that
    /// `daze_crypto::auth` gives reasons for.
    pub async fn verify(&self, app: &App, keys: &DevicePublicKeys) -> Result<()> {
        let now = app.now();
        self.request(app)
            .verify(keys, &self.signature, now)
            .map_err(|error| match error {
                Error::ClockSkew => ApiError::clock_skew(now),
                _ => ApiError::bad_signature(),
            })?;
        // Both have 16 bytes, so there is one way to split their concatenation.
        let hash: [u8; 32] = Sha256::new()
            .chain_update(self.device.0)
            .chain_update(self.nonce)
            .finalize()
            .into();
        // Committed on its own before the request is acted on. If that fails, the client signs
        // again; the reverse would leave a gap for a replay.
        let inserted = sqlx::query(
            "INSERT INTO request_nonces (nonce_hash, expires_at) VALUES ($1, $2)
             ON CONFLICT DO NOTHING",
        )
        .bind(hash)
        .bind(now + NONCE_RETENTION_SECONDS)
        .execute(app.pool())
        .await?;
        if inserted.rows_affected() == 0 {
            return Err(ApiError::new(
                ErrorCode::Replayed,
                "the nonce was used before",
            ));
        }
        app.limiter().device(device_id(self.device), now)
    }

    /// For a device that isn't in an account: `device` is what the body says about it.
    pub async fn verify_newcomer(&self, app: &App, device: &NewDevice) -> Result<DevicePublicKeys> {
        let keys = device_keys(&device.keys)?;
        self.verify(app, &keys).await?;
        // Devices that were removed can't come back under the same ID.
        match find(app, self.device).await? {
            Some(known) if known.removed => Err(ApiError::device_removed()),
            _ => Ok(keys),
        }
    }

    /// For a device of an account. Looks it up now, after the whole request has arrived, and
    /// what the handler then does checks once more that the device is still a member, in the
    /// transaction that does it: [`crate::store::Write::begin`] and [`crate::store::read`].
    pub async fn verify_member(self, app: &App) -> Result<Member> {
        let known = find(app, self.device)
            .await?
            .ok_or_else(ApiError::bad_signature)?;
        self.verify(app, &known.keys).await?;
        if known.removed {
            return Err(ApiError::device_removed());
        }
        Ok(Member {
            account: known.account,
            device: self.device,
            keys: known.keys,
            signed: self,
        })
    }
}

/// What is stored about a device, whether it is in its account or was removed.
pub(crate) struct Known {
    pub account: AccountId,
    keys: DevicePublicKeys,
    pub removed: bool,
}

pub(crate) async fn find(app: &App, device: DeviceId) -> Result<Option<Known>> {
    type Row = ([u8; 16], [u8; 32], [u8; 32], bool);
    let row: Option<Row> = sqlx::query_as(
        "SELECT account_id, signing_key, sealing_key, false
         FROM devices WHERE device_id = $1
         UNION ALL
         SELECT account_id, signing_key, sealing_key, true
         FROM removed_devices WHERE device_id = $1
         LIMIT 1",
    )
    .bind(device.0)
    .fetch_optional(app.pool())
    .await?;
    row.map(|(account, signing, sealing, removed)| {
        Ok(Known {
            account: AccountId(account),
            keys: DevicePublicKeys::new(signing, sealing)
                .map_err(|_| ApiError::new(ErrorCode::Internal, "something went wrong"))?,
            removed,
        })
    })
    .transpose()
}

pub(crate) fn platform_from(text: &str) -> Platform {
    match text {
        "macos" => Platform::Macos,
        "ios" => Platform::Ios,
        _ => Platform::Unknown,
    }
}

pub(crate) fn platform_text(platform: Platform) -> &'static str {
    match platform {
        Platform::Macos => "macos",
        Platform::Ios => "ios",
        // `validate` refuses it, and so does the column's constraint.
        Platform::Unknown => "unknown",
    }
}

/// A request signed by a device of an account.
pub(crate) struct Member {
    pub account: AccountId,
    pub device: DeviceId,
    pub keys: DevicePublicKeys,
    pub signed: Signed,
}

impl Member {
    pub fn body<T: DeserializeOwned>(&self) -> Result<T> {
        parse(&self.signed.body)
    }

    pub fn query<T: DeserializeOwned>(&self) -> Result<T> {
        axum::extract::Query::try_from_uri(&self.signed.uri)
            .map(|query| query.0)
            .map_err(|_| ApiError::invalid("the query is not what this request takes"))
    }
}

impl FromRequest<App> for Member {
    type Rejection = ApiError;

    async fn from_request(request: Request, app: &App) -> Result<Self> {
        let unread = Unread::new(request)?;
        // Only decides whether the body is worth reading into memory. A body can take a minute
        // to arrive, so nothing found out here is still true afterward.
        if find(app, unread.signed.device).await?.is_none() {
            return Err(ApiError::bad_signature());
        }
        unread.read(MAX_BODY_BYTES).await?.verify_member(app).await
    }
}

/// A request that may come from a newcomer. The handler finds the keys to verify it with.
impl FromRequest<App> for Signed {
    type Rejection = ApiError;

    async fn from_request(request: Request, _: &App) -> Result<Self> {
        Unread::new(request)?.read(MAX_NEWCOMER_BODY_BYTES).await
    }
}
