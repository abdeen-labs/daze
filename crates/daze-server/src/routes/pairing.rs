//! Pairing sessions: a mailbox with a clock.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use daze_proto::{
    AccountId, ApprovePairingRequest, Bytes, ClaimPairingRequest, DeviceId, DeviceKeys, ErrorCode,
    NewDevice, OpenPairingRequest, OpenPairingResponse, PAIRING_DELIVERY_GRACE_SECONDS,
    PAIRING_LIFETIME_SECONDS, PairingFlow, PairingSessionId, PairingStatus,
};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, PgConnection, Row};

use super::{DONE, PathId};
use crate::App;
use crate::auth::{self, Member, Signed, device_keys, parse, platform_from, platform_text};
use crate::error::{ApiError, Result};
use crate::logging::ShortId;
use crate::store::{self, Tx, Write};

/// How long after it was opened a session is deleted.
pub(crate) const RETENTION_SECONDS: i64 = PAIRING_LIFETIME_SECONDS + PAIRING_DELIVERY_GRACE_SECONDS;

struct Session {
    account: Option<AccountId>,
    flow: PairingFlow,
    opened_at: i64,
    opened_by: DeviceId,
    /// Known from the start when a Mac is added, and from the claim for an iPhone.
    new: Option<NewDevice>,
    new_id: Option<DeviceId>,
    proof: Option<[u8; 32]>,
    approval: Option<Approval>,
}

struct Approval {
    by: DeviceId,
    keys: DeviceKeys,
    sealed_key: [u8; 205],
}

impl FromRow<'_, PgRow> for Session {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        let id = |column| -> Result<_, sqlx::Error> {
            Ok(row.try_get::<Option<[u8; 16]>, _>(column)?.map(DeviceId))
        };
        let keys = |signing, sealing| -> Result<_, sqlx::Error> {
            let signing: Option<[u8; 32]> = row.try_get(signing)?;
            let sealing: Option<[u8; 32]> = row.try_get(sealing)?;
            Ok(signing.zip(sealing).map(|(signing, sealing)| DeviceKeys {
                signing: Bytes(signing),
                sealing: Bytes(sealing),
            }))
        };
        let platform: Option<String> = row.try_get("new_platform")?;
        let sealed_key: Option<[u8; 205]> = row.try_get("sealed_key")?;
        let account: Option<[u8; 16]> = row.try_get("account_id")?;
        let flow: String = row.try_get("flow")?;
        Ok(Self {
            account: account.map(AccountId),
            flow: if flow == "add_mac" {
                PairingFlow::AddMac
            } else {
                PairingFlow::AddIphone
            },
            opened_at: row.try_get("opened_at")?,
            opened_by: DeviceId(row.try_get("opened_by")?),
            new: keys("new_signing_key", "new_sealing_key")?
                .zip(platform)
                .map(|(keys, platform)| NewDevice {
                    keys,
                    platform: platform_from(&platform),
                }),
            new_id: id("new_device_id")?,
            proof: row.try_get("proof")?,
            approval: id("approver_id")?
                .zip(keys("approver_signing_key", "approver_sealing_key")?)
                .zip(sealed_key)
                .map(|((by, keys), sealed_key)| Approval {
                    by,
                    keys,
                    sealed_key,
                }),
        })
    }
}

impl Session {
    fn refuse_if_expired(&self, now: i64) -> Result<()> {
        if now - self.opened_at > PAIRING_LIFETIME_SECONDS {
            Err(ApiError::new(
                ErrorCode::PairingExpired,
                "the pairing code has expired",
            ))
        } else {
            Ok(())
        }
    }
}

fn already_used() -> ApiError {
    ApiError::new(
        ErrorCode::PairingAlreadyUsed,
        "the pairing code was used already",
    )
}

/// `lock` keeps others from changing the session until the transaction ends. An overdue session
/// doesn't exist, even if nobody has cleaned it up yet.
async fn load(
    connection: &mut PgConnection,
    id: PairingSessionId,
    now: i64,
    lock: bool,
) -> Result<Option<Session>, sqlx::Error> {
    let query = if lock {
        "SELECT * FROM pairing_sessions WHERE session_id = $1 AND opened_at >= $2 FOR UPDATE"
    } else {
        "SELECT * FROM pairing_sessions WHERE session_id = $1 AND opened_at >= $2"
    };
    sqlx::query_as(query)
        .bind(id.0)
        .bind(now - RETENTION_SECONDS)
        .fetch_optional(connection)
        .await
}

pub async fn open(State(app): State<App>, signed: Signed) -> Result<Json<OpenPairingResponse>> {
    app.limiter().newcomer(signed.address, app.now())?;
    let request: OpenPairingRequest = parse(&signed.body)?;
    request.validate()?;
    let opener = signed.device;
    let (mut tx, account, flow) = match &request.device {
        Some(device) => {
            signed.verify_newcomer(&app, device).await?;
            (app.pool().begin().await?, None, "add_mac")
        }
        None => {
            let member = signed.verify_member(&app).await?;
            let write = Write::begin(&app, &member).await?;
            write.refuse_if_frozen()?;
            (write.tx, Some(member.account.0), "add_iphone")
        }
    };
    let now = app.now();
    sqlx::query("DELETE FROM pairing_sessions WHERE session_id = $1 AND opened_at < $2")
        .bind(request.session_id.0)
        .bind(now - RETENTION_SECONDS)
        .execute(&mut *tx)
        .await?;
    let device = request.device.as_ref();
    let opened = sqlx::query(
        "INSERT INTO pairing_sessions (session_id, account_id, flow, opened_at, opened_by,
             new_device_id, new_signing_key, new_sealing_key, new_platform)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT DO NOTHING",
    )
    .bind(request.session_id.0)
    .bind(account)
    .bind(flow)
    .bind(now)
    .bind(opener.0)
    .bind(device.map(|_| opener.0))
    .bind(device.map(|device| device.keys.signing.0))
    .bind(device.map(|device| device.keys.sealing.0))
    .bind(device.map(|device| platform_text(device.platform)))
    .execute(&mut *tx)
    .await?;
    if opened.rows_affected() == 0 {
        return Err(ApiError::new(
            ErrorCode::AlreadyExists,
            "the session ID is in use",
        ));
    }
    tx.commit().await?;
    Ok(Json(OpenPairingResponse {
        expires_at: now + PAIRING_LIFETIME_SECONDS,
    }))
}

pub async fn claim(
    State(app): State<App>,
    PathId(id): PathId<PairingSessionId>,
    signed: Signed,
) -> Result<StatusCode> {
    let request: ClaimPairingRequest = parse(&signed.body)?;
    request.validate()?;
    signed.verify_newcomer(&app, &request.device).await?;
    let now = app.now();
    let mut tx = app.pool().begin().await?;
    let session = load(&mut tx, id, now, true)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if session.flow != PairingFlow::AddIphone {
        return Err(ApiError::invalid("that session doesn't take claims"));
    }
    if session.new.is_some() {
        // The code was used, and saying so matters more than that it may also have expired.
        let repeated =
            session.new == Some(request.device) && session.proof == Some(request.proof.0);
        return if repeated {
            Ok(DONE)
        } else {
            Err(already_used())
        };
    }
    session.refuse_if_expired(now)?;
    let frozen: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM rotations WHERE account_id = $1 AND expires_at > $2)",
    )
    .bind(session.account.map(|account| account.0))
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    if frozen {
        return Err(ApiError::rotation_in_progress());
    }
    sqlx::query(
        "UPDATE pairing_sessions SET new_device_id = $2, new_signing_key = $3,
             new_sealing_key = $4, new_platform = $5, proof = $6
         WHERE session_id = $1",
    )
    .bind(id.0)
    .bind(signed.device.0)
    .bind(request.device.keys.signing.0)
    .bind(request.device.keys.sealing.0)
    .bind(platform_text(request.device.platform))
    .bind(request.proof.0)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(DONE)
}

pub async fn approve(
    State(app): State<App>,
    PathId(id): PathId<PairingSessionId>,
    member: Member,
) -> Result<StatusCode> {
    let request: ApprovePairingRequest = member.body()?;
    request.validate()?;
    if device_keys(&request.approver)? != member.keys {
        return Err(ApiError::invalid("the approver is not the sender"));
    }
    let mut write = Write::begin(&app, &member).await?;
    let session = load(&mut write.tx, id, write.now, true)
        .await?
        .filter(|session| session.flow == PairingFlow::AddMac || session.opened_by == member.device)
        .ok_or_else(ApiError::not_found)?;
    if let Some(approval) = &session.approval {
        let repeated = approval.by == member.device && approval.sealed_key == request.sealed_key.0;
        return if repeated {
            Ok(DONE)
        } else {
            Err(already_used())
        };
    }
    session.refuse_if_expired(write.now)?;
    if session.new != Some(request.device) {
        return Err(ApiError::invalid("that is not the session's device"));
    }
    write.refuse_if_frozen()?;
    write.check_generation(request.generation)?;
    let new_device = device_keys(&request.device.keys)?;
    store::add_device(&mut write, &new_device, request.device.platform).await?;
    write.put_roster(&request.roster).await?;
    sqlx::query(
        "UPDATE pairing_sessions SET account_id = $2, approver_id = $3,
             approver_signing_key = $4, approver_sealing_key = $5, sealed_key = $6
         WHERE session_id = $1",
    )
    .bind(id.0)
    .bind(member.account.0)
    .bind(member.device.0)
    .bind(request.approver.signing.0)
    .bind(request.approver.sealing.0)
    .bind(request.sealed_key.0)
    .execute(&mut *write.tx)
    .await?;
    write.commit().await?;
    tracing::info!(device = %ShortId(auth::proto_device_id(&new_device)), "a device was paired");
    Ok(DONE)
}

/// Loads a session for one of its two parties, whether that is a member or a newcomer, with the
/// snapshot it was read in. For everyone else there is no session: a stranger can't even learn
/// that the ID was right.
async fn load_for_party(app: &App, id: PairingSessionId, signed: Signed) -> Result<(Tx, Session)> {
    let device = signed.device;
    let is_member = auth::find(app, device).await?.is_some();
    let mut tx = if is_member {
        let member = signed.verify_member(app).await?;
        store::read(app, &member).await?
    } else {
        // A newcomer whose session is gone can't be verified, but there is nothing to tell it
        // that it couldn't have guessed.
        let new = load(&mut *app.pool().acquire().await?, id, app.now(), false)
            .await?
            .filter(|session| session.new_id == Some(device))
            .and_then(|session| session.new)
            .ok_or_else(ApiError::not_found)?;
        signed.verify(app, &device_keys(&new.keys)?).await?;
        store::snapshot(app).await?
    };
    // Loaded only now. Removing a device deletes its sessions, so a newcomer that was approved
    // and removed while its request was on the way finds none.
    let session = load(&mut tx, id, app.now(), false)
        .await?
        .filter(|session| {
            session.new_id == Some(device)
                || session.opened_by == device
                || session.approval.as_ref().is_some_and(|by| by.by == device)
        })
        .ok_or_else(ApiError::not_found)?;
    Ok((tx, session))
}

pub async fn status(
    State(app): State<App>,
    PathId(id): PathId<PairingSessionId>,
    signed: Signed,
) -> Result<Json<PairingStatus>> {
    let device = signed.device;
    let (mut tx, session) = load_for_party(&app, id, signed).await?;
    if let (Some(approval), Some(account)) = (&session.approval, session.account) {
        if session.new_id != Some(device) {
            return Ok(Json(PairingStatus::Completed));
        }
        return Ok(Json(PairingStatus::Approved {
            account_id: account,
            approver: approval.keys,
            sealed_key: Bytes(approval.sealed_key),
            roster: store::roster(&mut tx, account).await?,
        }));
    }
    session.refuse_if_expired(app.now())?;
    Ok(Json(match (session.new, session.proof) {
        (Some(device), Some(proof)) => PairingStatus::Claimed {
            device,
            proof: Bytes(proof),
        },
        _ => PairingStatus::Open,
    }))
}

pub async fn cancel(
    State(app): State<App>,
    PathId(id): PathId<PairingSessionId>,
    signed: Signed,
) -> Result<StatusCode> {
    load_for_party(&app, id, signed).await?;
    sqlx::query("DELETE FROM pairing_sessions WHERE session_id = $1")
        .bind(id.0)
        .execute(app.pool())
        .await?;
    Ok(DONE)
}
