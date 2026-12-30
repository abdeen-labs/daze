//! Accounts, devices and recovery.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use daze_proto::{
    AccountId, AccountResponse, Bytes, CreateAccountRequest, Device, DeviceId, DevicesResponse,
    ErrorCode, MAX_REMOVED_DEVICES, PublicKey, PushEnvironment, PushRegistration,
    RecoveryLoginRequest, RecoveryLoginResponse, ReplaceRecoveryRequest, RotatedKeyResponse,
    WrappedAccountKey,
};

use super::{DONE, PathId};
use crate::App;
use crate::auth::{self, Member, Signed, check_login_key, parse, platform_from};
use crate::error::{ApiError, Result};
use crate::invites;
use crate::logging::ShortId;
use crate::store::{self, Write, generation_from_db};

fn already_exists() -> ApiError {
    ApiError::new(ErrorCode::AlreadyExists, "that is registered already")
}

fn invalid_invite() -> ApiError {
    ApiError::new(ErrorCode::InvalidInvite, "the invite code is not valid")
}

pub async fn create(State(app): State<App>, signed: Signed) -> Result<StatusCode> {
    app.limiter().newcomer(signed.address, app.now())?;
    let request: CreateAccountRequest = parse(&signed.body)?;
    request.validate()?;
    let keys = signed.verify_newcomer(&app, &request.device).await?;
    let account = request.account_id;
    if let Some(known) = auth::find(&app, signed.device).await? {
        // With the same account, the client never got the answer.
        return if known.account == account {
            Ok(DONE)
        } else {
            Err(already_exists())
        };
    }

    let mut tx = app.pool().begin().await?;
    // Before anything that could tell a stranger which accounts exist.
    let invite = if app.config().invites_required {
        let code = request.invite_code.as_ref().ok_or_else(invalid_invite)?;
        if !invites::is_unused(&mut tx, &code.0).await? {
            return Err(invalid_invite());
        }
        Some(code)
    } else {
        None
    };
    check_login_key(&request.recovery.login_key)?;
    if request.recovery.generation != 1 {
        return Err(ApiError::stale_generation(1));
    }
    let now = app.now();
    let created = sqlx::query(
        "INSERT INTO accounts (account_id, generation, change_seq, roster_id, recovery_login_key,
             recovery_wrapped_key, created_at)
         VALUES ($1, 1, 1, $2, $3, $4, $5)
         ON CONFLICT DO NOTHING",
    )
    .bind(account.0)
    .bind(request.roster.id.0)
    .bind(request.recovery.login_key.0)
    .bind(request.recovery.wrapped_key.0)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    if created.rows_affected() == 0 {
        return Err(already_exists());
    }
    if let Some(code) = invite
        && !invites::redeem(&mut tx, &code.0, account.0).await?
    {
        // Someone else used it a moment ago.
        return Err(invalid_invite());
    }
    sqlx::query(
        "INSERT INTO records (account_id, record_id, version, sealed, change_seq)
         VALUES ($1, $2, 1, $3, 1)",
    )
    .bind(account.0)
    .bind(request.roster.id.0)
    .bind(&request.roster.sealed.0)
    .execute(&mut *tx)
    .await?;
    store::insert_device(&mut tx, account, &keys, request.device.platform, now).await?;
    tx.commit().await?;
    tracing::info!(device = %ShortId(signed.device), "an account was created");
    Ok(DONE)
}

pub async fn account(State(app): State<App>, member: Member) -> Result<Json<AccountResponse>> {
    let mut tx = store::read(&app, &member).await?;
    let row: Option<(i64, bool)> =
        sqlx::query_as("SELECT generation, rotation_needed FROM accounts WHERE account_id = $1")
            .bind(member.account.0)
            .fetch_optional(&mut *tx)
            .await?;
    let (generation, rotation_needed) = row.ok_or_else(ApiError::bad_signature)?;
    Ok(Json(AccountResponse {
        account_id: member.account,
        generation: generation_from_db(generation),
        rotation_needed,
    }))
}

pub async fn delete_account(State(app): State<App>, member: Member) -> Result<StatusCode> {
    let mut write = Write::begin(&app, &member).await?;
    // The one thing that can be about an account without naming it: a session that one of its
    // devices opened to be paired once more.
    sqlx::query(
        "DELETE FROM pairing_sessions WHERE new_device_id IN (
             SELECT device_id FROM devices WHERE account_id = $1
             UNION ALL SELECT device_id FROM removed_devices WHERE account_id = $1)",
    )
    .bind(member.account.0)
    .execute(&mut *write.tx)
    .await?;
    // Everything else goes with this row, by foreign key.
    sqlx::query("DELETE FROM accounts WHERE account_id = $1")
        .bind(member.account.0)
        .execute(&mut *write.tx)
        .await?;
    write.tx.commit().await?;
    tracing::info!("an account was deleted");
    Ok(DONE)
}

pub async fn devices(State(app): State<App>, member: Member) -> Result<Json<DevicesResponse>> {
    let mut tx = store::read(&app, &member).await?;
    let rows: Vec<([u8; 16], String, i64, bool)> = sqlx::query_as(
        "SELECT device_id, platform, added_at, push_token IS NOT NULL FROM devices
         WHERE account_id = $1 ORDER BY added_at, device_id",
    )
    .bind(member.account.0)
    .fetch_all(&mut *tx)
    .await?;
    let rotation_needed =
        sqlx::query_scalar("SELECT rotation_needed FROM accounts WHERE account_id = $1")
            .bind(member.account.0)
            .fetch_one(&mut *tx)
            .await?;
    let removed: Vec<[u8; 16]> = sqlx::query_scalar(
        "SELECT device_id FROM removed_devices
         JOIN accounts USING (account_id, recovery_login_key)
         WHERE account_id = $1 ORDER BY removed_at, device_id LIMIT $2",
    )
    .bind(member.account.0)
    .bind(MAX_REMOVED_DEVICES as i64)
    .fetch_all(&mut *tx)
    .await?;
    let removed = removed.into_iter().map(DeviceId).collect();
    let roster = store::roster(&mut tx, member.account).await?;
    let devices = rows
        .into_iter()
        .map(|(id, platform, added_at, has_push_token)| Device {
            id: DeviceId(id),
            platform: platform_from(&platform),
            added_at,
            has_push_token,
        })
        .collect();
    Ok(Json(DevicesResponse {
        devices,
        rotation_needed,
        removed,
        roster,
    }))
}

pub async fn remove_device(
    State(app): State<App>,
    PathId(device): PathId<DeviceId>,
    member: Member,
) -> Result<StatusCode> {
    let mut write = Write::begin(&app, &member).await?;
    // Its push token, encrypted key, rotation and waiting pushes go with the row.
    let removed = sqlx::query(
        "WITH gone AS (
             DELETE FROM devices WHERE account_id = $1 AND device_id = $2 RETURNING *)
         INSERT INTO removed_devices
             (account_id, device_id, signing_key, sealing_key, platform, removed_at,
              recovery_login_key)
         SELECT account_id, device_id, signing_key, sealing_key, platform, $3,
             recovery_login_key
         FROM gone JOIN accounts USING (account_id)",
    )
    .bind(member.account.0)
    .bind(device.0)
    .bind(write.now)
    .execute(&mut *write.tx)
    .await?;
    if removed.rows_affected() == 0 {
        let was_removed: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT FROM removed_devices WHERE account_id = $1 AND device_id = $2)",
        )
        .bind(member.account.0)
        .bind(device.0)
        .fetch_one(&mut *write.tx)
        .await?;
        return if was_removed {
            Ok(DONE)
        } else {
            Err(ApiError::not_found())
        };
    }
    sqlx::query("DELETE FROM pairing_sessions WHERE $1 IN (opened_by, new_device_id, approver_id)")
        .bind(device.0)
        .execute(&mut *write.tx)
        .await?;
    // It knows their tokens, and could go on posing as Google.
    sqlx::query("DELETE FROM channels WHERE account_id = $1 AND created_by = $2")
        .bind(member.account.0)
        .bind(device.0)
        .execute(&mut *write.tx)
        .await?;
    sqlx::query("UPDATE accounts SET rotation_needed = true WHERE account_id = $1")
        .bind(member.account.0)
        .execute(&mut *write.tx)
        .await?;
    write.commit().await?;
    tracing::info!(device = %ShortId(device), "a device was removed");
    Ok(DONE)
}

pub async fn register_push(State(app): State<App>, member: Member) -> Result<StatusCode> {
    let request: PushRegistration = member.body()?;
    request.validate()?;
    let environment = match request.environment {
        PushEnvironment::Development => "development",
        PushEnvironment::Production => "production",
    };
    let mut tx = app.pool().begin().await?;
    // In any account: the app was installed again and made a new device.
    sqlx::query(
        "UPDATE devices SET push_token = NULL, push_environment = NULL, push_registered_at = NULL
         WHERE push_token = $1 AND push_environment = $2 AND device_id <> $3",
    )
    .bind(&request.token.0)
    .bind(environment)
    .bind(member.device.0)
    .execute(&mut *tx)
    .await?;
    let registered = sqlx::query(
        "UPDATE devices SET push_token = $3, push_environment = $4, push_registered_at = $5
         WHERE account_id = $1 AND device_id = $2",
    )
    .bind(member.account.0)
    .bind(member.device.0)
    .bind(&request.token.0)
    .bind(environment)
    .bind(app.now())
    .execute(&mut *tx)
    .await?;
    if registered.rows_affected() == 0 {
        return Err(ApiError::device_removed());
    }
    tx.commit().await?;
    Ok(DONE)
}

pub async fn unregister_push(State(app): State<App>, member: Member) -> Result<StatusCode> {
    let updated = sqlx::query(
        "UPDATE devices SET push_token = NULL, push_environment = NULL, push_registered_at = NULL
         WHERE account_id = $1 AND device_id = $2",
    )
    .bind(member.account.0)
    .bind(member.device.0)
    .execute(app.pool())
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::device_removed());
    }
    Ok(DONE)
}

pub async fn rotated_key(
    State(app): State<App>,
    member: Member,
) -> Result<Json<RotatedKeyResponse>> {
    let mut tx = store::read(&app, &member).await?;
    let generation = store::generation_of(&mut tx, member.account).await?;
    let sealed_key: Option<[u8; 205]> = sqlx::query_scalar(
        "SELECT sealed_key FROM device_keys WHERE account_id = $1 AND device_id = $2",
    )
    .bind(member.account.0)
    .bind(member.device.0)
    .fetch_optional(&mut *tx)
    .await?;
    Ok(Json(RotatedKeyResponse {
        generation,
        sealed_key: Bytes(sealed_key.ok_or_else(ApiError::not_found)?),
        roster: store::roster(&mut tx, member.account).await?,
    }))
}

pub async fn replace_recovery(State(app): State<App>, member: Member) -> Result<StatusCode> {
    let request: ReplaceRecoveryRequest = member.body()?;
    request.validate()?;
    let mut write = Write::begin(&app, &member).await?;
    write.refuse_if_frozen()?;
    write.check_generation(request.recovery.generation)?;
    write.put_roster(&request.roster).await?;
    set_recovery(
        &mut write,
        request.recovery.login_key,
        request.recovery.wrapped_key,
    )
    .await?;
    write.commit().await?;
    Ok(DONE)
}

pub(super) async fn set_recovery(
    write: &mut Write,
    login_key: PublicKey,
    wrapped_key: WrappedAccountKey,
) -> Result<()> {
    check_login_key(&login_key)?;
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM accounts WHERE recovery_login_key = $2 AND account_id <> $1)",
    )
    .bind(write.account.0)
    .bind(login_key.0)
    .fetch_one(&mut *write.tx)
    .await?;
    if taken {
        return Err(already_exists());
    }
    sqlx::query(
        "UPDATE accounts SET recovery_login_key = $2, recovery_wrapped_key = $3
         WHERE account_id = $1",
    )
    .bind(write.account.0)
    .bind(login_key.0)
    .bind(wrapped_key.0)
    .execute(&mut *write.tx)
    .await?;
    Ok(())
}

pub async fn recovery_login(
    State(app): State<App>,
    signed: Signed,
) -> Result<Json<RecoveryLoginResponse>> {
    app.limiter().newcomer(signed.address, app.now())?;
    let request: RecoveryLoginRequest = parse(&signed.body)?;
    request.validate()?;
    let keys = signed.verify_newcomer(&app, &request.device).await?;
    daze_crypto::verify_recovery_login(
        &request.login_key.0,
        &signed.request(&app),
        &request.login_signature.0,
    )
    .map_err(|_| ApiError::bad_signature())?;

    let account: Option<[u8; 16]> =
        sqlx::query_scalar("SELECT account_id FROM accounts WHERE recovery_login_key = $1")
            .bind(request.login_key.0)
            .fetch_optional(app.pool())
            .await?;
    let account = AccountId(account.ok_or_else(ApiError::bad_signature)?);
    let mut write = Write::lock(&app, account)
        .await?
        .ok_or_else(ApiError::bad_signature)?;
    // Again under the lock: the key may have been replaced just now, to shut out its holder.
    let wrapped_key: Option<[u8; 125]> = sqlx::query_scalar(
        "SELECT recovery_wrapped_key FROM accounts
         WHERE account_id = $1 AND recovery_login_key = $2",
    )
    .bind(account.0)
    .bind(request.login_key.0)
    .fetch_optional(&mut *write.tx)
    .await?;
    let wrapped_key = wrapped_key.ok_or_else(ApiError::bad_signature)?;
    store::add_device(&mut write, &keys, request.device.platform).await?;
    let response = RecoveryLoginResponse {
        account_id: account,
        generation: write.generation,
        wrapped_key: Bytes(wrapped_key),
        roster: store::roster(&mut write.tx, account).await?,
    };
    write.commit().await?;
    tracing::info!(device = %ShortId(signed.device), "a device joined by recovery");
    Ok(Json(response))
}
