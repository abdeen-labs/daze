//! Account key rotation endpoints.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use daze_proto::{
    CommitRotationRequest, CommitRotationResponse, DeviceId, ErrorCode, MAX_ALERTS_PER_SET,
    ROTATION_IDLE_SECONDS, RotationId, StageAlertsRequest, StageRecordsRequest,
    StartRotationRequest, StartRotationResponse,
};

use super::alert_sets::{MAX_SETS, too_many_sets};
use super::{DONE, PathId, accounts};
use crate::App;
use crate::auth::Member;
use crate::error::{ApiError, Result};
use crate::sender;
use crate::store::{self, SyncNews, Write, from_db, to_db};

pub async fn start(State(app): State<App>, member: Member) -> Result<Json<StartRotationResponse>> {
    let request: StartRotationRequest = member.body()?;
    let mut write = Write::begin(&app, &member).await?;
    write.check_generation(request.generation)?;
    // Replace any open rotation owned by this device (e.g. after a crash or lost response).
    sqlx::query(
        "DELETE FROM rotations WHERE account_id = $1 AND (device_id = $2 OR expires_at <= $3)",
    )
    .bind(member.account.0)
    .bind(member.device.0)
    .bind(write.now)
    .execute(&mut *write.tx)
    .await?;
    let mut id = [0; 16];
    getrandom::fill(&mut id)
        .map_err(|_| ApiError::new(ErrorCode::Internal, "internal server error"))?;
    let expires_at = write.now + ROTATION_IDLE_SECONDS;
    let started = sqlx::query(
        "INSERT INTO rotations (account_id, rotation_id, device_id, expires_at)
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
    )
    .bind(member.account.0)
    .bind(id)
    .bind(member.device.0)
    .bind(expires_at)
    .execute(&mut *write.tx)
    .await?;
    if started.rows_affected() == 0 {
        return Err(ApiError::rotation_in_progress());
    }
    write.commit().await?;
    tracing::info!("a rotation was started");
    Ok(Json(StartRotationResponse {
        rotation_id: RotationId(id),
        expires_at,
    }))
}

/// Locks the account, checks that this device has this rotation open, and keeps it open.
async fn resume(app: &App, member: &Member, id: RotationId) -> Result<Write> {
    let mut write = Write::begin(app, member).await?;
    let resumed = sqlx::query(
        "UPDATE rotations SET expires_at = $5
         WHERE account_id = $1 AND rotation_id = $2 AND device_id = $3 AND expires_at > $4",
    )
    .bind(member.account.0)
    .bind(id.0)
    .bind(member.device.0)
    .bind(write.now)
    .bind(write.now + ROTATION_IDLE_SECONDS)
    .execute(&mut *write.tx)
    .await?;
    if resumed.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    Ok(write)
}

pub async fn stage_records(
    State(app): State<App>,
    PathId(id): PathId<RotationId>,
    member: Member,
) -> Result<StatusCode> {
    let request: StageRecordsRequest = member.body()?;
    request.validate()?;
    let mut write = resume(&app, &member, id).await?;
    let (mut ids, mut versions, mut blobs) = (vec![], vec![], vec![]);
    for record in request.records {
        ids.push(record.id.0);
        versions.push(to_db(record.version)?);
        blobs.push(record.sealed.0);
    }
    sqlx::query(
        "INSERT INTO staged_records (account_id, record_id, version, sealed)
         SELECT $1, * FROM unnest($2::bytea[], $3::bigint[], $4::bytea[])
         ON CONFLICT (account_id, record_id) DO UPDATE SET
             version = EXCLUDED.version, sealed = EXCLUDED.sealed",
    )
    .bind(member.account.0)
    .bind(ids)
    .bind(versions)
    .bind(blobs)
    .execute(&mut *write.tx)
    .await?;
    write.commit().await?;
    Ok(DONE)
}

pub async fn stage_alerts(
    State(app): State<App>,
    PathId(id): PathId<RotationId>,
    member: Member,
) -> Result<StatusCode> {
    let request: StageAlertsRequest = member.body()?;
    request.validate()?;
    let mut write = resume(&app, &member, id).await?;
    let account = member.account.0;
    for set in request.sets {
        let revision = to_db(set.revision)?;
        let stored: i64 = sqlx::query_scalar(
            "INSERT INTO staged_alert_sets (account_id, calendar_id, revision)
             VALUES ($1, $2, $3)
             ON CONFLICT (account_id, calendar_id) DO UPDATE SET
                 revision = staged_alert_sets.revision
             RETURNING revision",
        )
        .bind(account)
        .bind(set.calendar_id.0)
        .bind(revision)
        .fetch_one(&mut *write.tx)
        .await?;
        if stored != revision {
            return Err(ApiError::invalid("conflicting revisions for alert set"));
        }
        let (mut ids, mut versions, mut send_ats, mut expires_ats, mut blobs) =
            (vec![], vec![], vec![], vec![], vec![]);
        for alert in set.alerts {
            ids.push(alert.id.0);
            versions.push(to_db(alert.version)?);
            send_ats.push(alert.send_at);
            expires_ats.push(alert.expires_at);
            blobs.push(alert.sealed.0);
        }
        sqlx::query(
            "INSERT INTO staged_alerts
                 (account_id, calendar_id, alert_id, version, send_at, expires_at, sealed)
             SELECT $1, $2, * FROM
                 unnest($3::bytea[], $4::bigint[], $5::bigint[], $6::bigint[], $7::bytea[])
             ON CONFLICT (account_id, calendar_id, alert_id) DO UPDATE SET
                 version = EXCLUDED.version, send_at = EXCLUDED.send_at,
                 expires_at = EXCLUDED.expires_at, sealed = EXCLUDED.sealed",
        )
        .bind(account)
        .bind(set.calendar_id.0)
        .bind(ids)
        .bind(versions)
        .bind(send_ats)
        .bind(expires_ats)
        .bind(blobs)
        .execute(&mut *write.tx)
        .await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM staged_alerts WHERE account_id = $1 AND calendar_id = $2",
        )
        .bind(account)
        .bind(set.calendar_id.0)
        .fetch_one(&mut *write.tx)
        .await?;
        if count > MAX_ALERTS_PER_SET as i64 {
            return Err(ApiError::new(ErrorCode::TooLarge, "too many alerts in set"));
        }
    }
    let sets: i64 =
        sqlx::query_scalar("SELECT count(*) FROM staged_alert_sets WHERE account_id = $1")
            .bind(account)
            .fetch_one(&mut *write.tx)
            .await?;
    if sets > MAX_SETS {
        return Err(too_many_sets());
    }
    write.commit().await?;
    Ok(DONE)
}

pub async fn abandon(
    State(app): State<App>,
    PathId(id): PathId<RotationId>,
    member: Member,
) -> Result<StatusCode> {
    let mut write = resume(&app, &member, id).await?;
    sqlx::query("DELETE FROM rotations WHERE account_id = $1")
        .bind(member.account.0)
        .execute(&mut *write.tx)
        .await?;
    write.commit().await?;
    tracing::info!("a rotation was given up");
    Ok(DONE)
}

pub async fn commit(
    State(app): State<App>,
    PathId(id): PathId<RotationId>,
    member: Member,
) -> Result<Json<CommitRotationResponse>> {
    let request: CommitRotationRequest = member.body()?;
    request.validate()?;
    let mut write = resume(&app, &member, id).await?;
    check(&mut write, &request).await?;
    let account = member.account.0;

    // Materialize old alerts already due and preserve their payloads in `kept_alerts` before
    // replacing alert sets. Because the account row is locked, the sender cannot materialize
    // additional old alerts concurrently.
    sender::come_due(&mut write.tx, member.account, write.now, None).await?;
    sqlx::query(
        "INSERT INTO kept_alerts
             (account_id, alert_id, send_at, calendar_id, version, expires_at, sealed)
         SELECT DISTINCT ON (a.alert_id, a.send_at)
             a.account_id, a.alert_id, a.send_at, a.calendar_id, a.version, a.expires_at, a.sealed
         FROM alerts a
         WHERE a.account_id = $1 AND EXISTS (
             SELECT FROM deliveries d WHERE d.account_id = a.account_id
                 AND d.alert_id = a.alert_id AND d.send_at = a.send_at AND d.state = 'pending')
         ORDER BY a.alert_id, a.send_at, a.expires_at DESC
         ON CONFLICT DO NOTHING",
    )
    .bind(account)
    .execute(&mut *write.tx)
    .await?;

    // The alerts and what is known of removed ones go with their sets.
    for query in [
        "DELETE FROM alert_sets WHERE account_id = $1",
        "DELETE FROM records WHERE account_id = $1",
        "DELETE FROM device_keys WHERE account_id = $1",
        // The key that an approval delivers is the old one, which doesn't open the new roster.
        "DELETE FROM pairing_sessions WHERE account_id = $1 AND sealed_key IS NOT NULL",
    ] {
        sqlx::query(query)
            .bind(account)
            .execute(&mut *write.tx)
            .await?;
    }

    // Renumber change sequences from 1 so a cursor of 0 fetches everything.
    write.reset_changes();
    let roster_change = write.next_change();
    let mut change = roster_change;
    sqlx::query(
        "INSERT INTO records (account_id, record_id, version, sealed, change_seq)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(account)
    .bind(request.roster.id.0)
    .bind(to_db(request.roster.version)?)
    .bind(&request.roster.sealed.0)
    .bind(roster_change)
    .execute(&mut *write.tx)
    .await?;
    for query in [
        "INSERT INTO records (account_id, record_id, version, sealed, change_seq)
         SELECT account_id, record_id, version, sealed,
             $2 + row_number() OVER (ORDER BY record_id)
         FROM staged_records WHERE account_id = $1",
        "INSERT INTO alert_sets (account_id, calendar_id, revision, change_seq)
         SELECT account_id, calendar_id, revision,
             $2 + row_number() OVER (ORDER BY calendar_id)
         FROM staged_alert_sets WHERE account_id = $1",
        // Their IDs are the old ones, under which devices may still show what was dismissed.
        "UPDATE dismissals d SET change_seq = $2 + n.number
         FROM (SELECT alert_id, send_at, row_number() OVER (ORDER BY change_seq) AS number
               FROM dismissals WHERE account_id = $1) n
         WHERE d.account_id = $1 AND d.alert_id = n.alert_id AND d.send_at = n.send_at",
    ] {
        let done = sqlx::query(query)
            .bind(account)
            .bind(change)
            .execute(&mut *write.tx)
            .await?;
        change += done.rows_affected() as i64;
    }
    write.skip_changes_to(change);
    sqlx::query(
        "INSERT INTO alerts
             (account_id, calendar_id, alert_id, version, send_at, expires_at, sealed)
         SELECT account_id, calendar_id, alert_id, version, send_at, expires_at, sealed
         FROM staged_alerts WHERE account_id = $1",
    )
    .bind(account)
    .execute(&mut *write.tx)
    .await?;
    // New alerts that are due by now count as done: the old ones are being sent instead.
    sqlx::query(
        "INSERT INTO due_alerts (account_id, alert_id, send_at, expires_at)
         SELECT account_id, alert_id, send_at, max(expires_at)
         FROM staged_alerts WHERE account_id = $1 AND send_at <= $2
         GROUP BY account_id, alert_id, send_at
         ON CONFLICT DO NOTHING",
    )
    .bind(account)
    .bind(write.now)
    .execute(&mut *write.tx)
    .await?;

    let (devices, keys): (Vec<_>, Vec<_>) = request
        .keys
        .iter()
        .map(|key| (key.device_id.0, key.sealed_key.0))
        .unzip();
    sqlx::query(
        "INSERT INTO device_keys (account_id, device_id, sealed_key)
         SELECT $1, * FROM unnest($2::bytea[], $3::bytea[])",
    )
    .bind(account)
    .bind(devices)
    .bind(keys)
    .execute(&mut *write.tx)
    .await?;
    // The old recovery key, if this replaces it, stops working with this transaction.
    accounts::set_recovery(&mut write, request.recovery_login_key, request.wrapped_key).await?;
    let generation = write
        .generation
        .checked_add(1)
        .ok_or_else(|| ApiError::invalid("key generation limit reached"))?;
    sqlx::query(
        "UPDATE accounts SET generation = $2, rotation_needed = false, roster_id = $3
         WHERE account_id = $1",
    )
    .bind(account)
    .bind(to_db(generation)?)
    .bind(request.roster.id.0)
    .execute(&mut *write.tx)
    .await?;
    sqlx::query("DELETE FROM rotations WHERE account_id = $1")
        .bind(account)
        .execute(&mut *write.tx)
        .await?;
    let now = write.now;
    store::queue_sync(
        &mut write.tx,
        member.account,
        SyncNews {
            calendars: &[],
            google: false,
            urgent: true,
            except: Some(member.device),
        },
        now,
    )
    .await?;
    write.commit().await?;
    tracing::info!(generation, "a rotation was committed");
    Ok(Json(CommitRotationResponse { generation }))
}

/// Everything that can stop a commit, before anything is changed.
async fn check(write: &mut Write, request: &CommitRotationRequest) -> Result<()> {
    let account = write.account;
    let mut devices: Vec<DeviceId> =
        sqlx::query_scalar("SELECT device_id FROM devices WHERE account_id = $1")
            .bind(account.0)
            .fetch_all(&mut *write.tx)
            .await?
            .into_iter()
            .map(DeviceId)
            .collect();
    let mut given: Vec<DeviceId> = request.keys.iter().map(|key| key.device_id).collect();
    devices.sort_unstable();
    given.sort_unstable();
    if devices != given {
        return Err(ApiError::new(
            ErrorCode::DeviceSetMismatch,
            "device key set does not match roster",
        ));
    }
    let current = store::roster(&mut write.tx, account).await?.version;
    if request.roster.version != current + 1 {
        return Err(ApiError::stale_version(current));
    }
    let (records, alerts, has_roster): (i64, i64, bool) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM staged_records WHERE account_id = $1),
             (SELECT count(*) FROM staged_alerts WHERE account_id = $1),
             EXISTS (SELECT FROM staged_records WHERE account_id = $1 AND record_id = $2)",
    )
    .bind(account.0)
    .bind(request.roster.id.0)
    .fetch_one(&mut *write.tx)
    .await?;
    if from_db(records) != request.record_count || from_db(alerts) != request.alert_count {
        return Err(ApiError::invalid("incomplete rotation upload"));
    }
    if has_roster {
        return Err(ApiError::invalid(
            "roster must not be included in staged records",
        ));
    }
    Ok(())
}
