//! Alert sets and dismissals.

use std::collections::BTreeSet;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use daze_proto::{
    AlertId, AlertSetChange, AlertSetQuery, AlertSetResponse, AlertSetRevision, AlertSetsResponse,
    AlertUpload, Blob, CalendarId, DismissRequest, EncryptedAlert, ErrorCode, MAX_ALERTS_PER_PAGE,
    MAX_ALERTS_PER_SET, MAX_DISMISSALS_PER_PUSH, MAX_SEND_AHEAD_SECONDS, PublishAlertsRequest,
    PublishAlertsResponse,
};

use super::{DONE, PathId};
use crate::App;
use crate::auth::Member;
use crate::error::{ApiError, Result};
use crate::store::{self, Write, from_db, to_db};

/// How long a dismissal is remembered beyond its time when the alert isn't known, and with it
/// when it would have expired.
const UNKNOWN_ALERT_SECONDS: i64 = 24 * 60 * 60;

/// Removals that are remembered for each set: as many as a set has alerts, so that replacing a
/// full one can still be told as a difference.
const MAX_REMOVALS_PER_SET: i64 = MAX_ALERTS_PER_SET as i64;

/// Sets in one account. There is one for each calendar, and far fewer of those.
pub(super) const MAX_SETS: i64 = 1000;

pub(super) fn too_many_sets() -> ApiError {
    ApiError::new(
        ErrorCode::TooLarge,
        "the account would have too many alert sets",
    )
}

pub async fn list(State(app): State<App>, member: Member) -> Result<Json<AlertSetsResponse>> {
    let mut tx = store::read(&app, &member).await?;
    let generation = store::generation_of(&mut tx, member.account).await?;
    let sets: Vec<([u8; 16], i64)> = sqlx::query_as(
        "SELECT calendar_id, revision FROM alert_sets WHERE account_id = $1 ORDER BY calendar_id",
    )
    .bind(member.account.0)
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(AlertSetsResponse {
        generation,
        sets: sets
            .into_iter()
            .map(|(id, revision)| AlertSetRevision {
                calendar_id: CalendarId(id),
                revision: from_db(revision),
            })
            .collect(),
    }))
}

pub async fn get(
    State(app): State<App>,
    PathId(calendar): PathId<CalendarId>,
    member: Member,
) -> Result<Json<AlertSetResponse>> {
    let query: AlertSetQuery = member.query()?;
    let mut tx = store::read(&app, &member).await?;
    store::check_generation(&mut tx, member.account, query.generation).await?;
    let set: Option<(i64, i64)> = sqlx::query_as(
        "SELECT revision, forgotten_revision FROM alert_sets
         WHERE account_id = $1 AND calendar_id = $2",
    )
    .bind(member.account.0)
    .bind(calendar.0)
    .fetch_optional(&mut *tx)
    .await?;
    let (revision, forgotten) = set.unwrap_or((0, 0));
    let asked = to_db(query.since)?;
    // A copy from the future can't be brought up to date either.
    let full = asked == 0 || asked < forgotten || asked > revision;
    let since = if full { 0 } else { asked };

    let page = i64::from(MAX_ALERTS_PER_PAGE);
    type Row = ([u8; 16], i64, i64, i64, Vec<u8>);
    let mut rows: Vec<Row> = sqlx::query_as(
        "SELECT alert_id, version, send_at, expires_at, sealed FROM alerts
         WHERE account_id = $1 AND calendar_id = $2 AND version > $3 AND expires_at > $4
             AND ($5::bytea IS NULL OR alert_id > $5)
         ORDER BY alert_id LIMIT $6",
    )
    .bind(member.account.0)
    .bind(calendar.0)
    .bind(since)
    .bind(app.now())
    .bind(query.after.map(|id| id.0))
    .bind(page + 1)
    .fetch_all(&mut *tx)
    .await?;
    let more = rows.len() as i64 > page;
    rows.truncate(page as usize);
    let removed: Vec<[u8; 16]> = if full || query.after.is_some() {
        Vec::new()
    } else {
        sqlx::query_scalar(
            "SELECT alert_id FROM alert_removals
             WHERE account_id = $1 AND calendar_id = $2 AND revision > $3 ORDER BY alert_id",
        )
        .bind(member.account.0)
        .bind(calendar.0)
        .bind(since)
        .fetch_all(&mut *tx)
        .await?
    };
    let alerts: Vec<EncryptedAlert> = rows
        .into_iter()
        .map(
            |(id, version, send_at, expires_at, sealed)| EncryptedAlert {
                id: AlertId(id),
                version: from_db(version),
                send_at,
                expires_at,
                sealed: Blob(sealed),
            },
        )
        .collect();
    Ok(Json(AlertSetResponse {
        revision: from_db(revision),
        full,
        next: alerts.last().filter(|_| more).map(|alert| alert.id),
        alerts,
        removed: removed.into_iter().map(AlertId).collect(),
    }))
}

pub async fn publish(
    State(app): State<App>,
    PathId(calendar): PathId<CalendarId>,
    member: Member,
) -> Result<Json<PublishAlertsResponse>> {
    let request: PublishAlertsRequest = member.body()?;
    request.validate(app.now())?;
    let mut write = Write::begin(&app, &member).await?;
    write.refuse_if_frozen()?;
    write.check_generation(request.generation)?;
    let account = member.account.0;
    let current: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM alert_sets WHERE account_id = $1 AND calendar_id = $2",
    )
    .bind(account)
    .bind(calendar.0)
    .fetch_optional(&mut *write.tx)
    .await?;
    let is_new = current.is_none();
    let current = from_db(current.unwrap_or(0));
    if current != request.base_revision {
        return Err(ApiError::stale_revision(current));
    }
    if is_new {
        let sets: i64 = sqlx::query_scalar("SELECT count(*) FROM alert_sets WHERE account_id = $1")
            .bind(account)
            .fetch_one(&mut *write.tx)
            .await?;
        if sets >= MAX_SETS {
            return Err(too_many_sets());
        }
    }
    let revision = to_db(current + 1)?;
    let change = write.next_change();
    sqlx::query(
        "INSERT INTO alert_sets (account_id, calendar_id, revision, change_seq)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (account_id, calendar_id) DO UPDATE SET
             revision = EXCLUDED.revision, change_seq = EXCLUDED.change_seq",
    )
    .bind(account)
    .bind(calendar.0)
    .bind(revision)
    .bind(change)
    .execute(&mut *write.tx)
    .await?;

    let (alerts, removed) = match request.change {
        AlertSetChange::Replace { alerts } => {
            let kept: Vec<[u8; 16]> = alerts.iter().map(|alert| alert.id.0).collect();
            let removed = sqlx::query_scalar(
                "SELECT alert_id FROM alerts
                 WHERE account_id = $1 AND calendar_id = $2 AND alert_id <> ALL($3)",
            )
            .bind(account)
            .bind(calendar.0)
            .bind(kept)
            .fetch_all(&mut *write.tx)
            .await?;
            (alerts, removed)
        }
        AlertSetChange::Delta { upsert, remove } => {
            (upsert, remove.into_iter().map(|id| id.0).collect())
        }
    };
    if !removed.is_empty() {
        remove_alerts(&mut write, calendar, removed, revision).await?;
    }
    if !alerts.is_empty() {
        put_alerts(&mut write, calendar, alerts, revision).await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM alerts
             WHERE account_id = $1 AND calendar_id = $2 AND expires_at > $3",
        )
        .bind(account)
        .bind(calendar.0)
        .bind(write.now)
        .fetch_one(&mut *write.tx)
        .await?;
        if count > MAX_ALERTS_PER_SET as i64 {
            return Err(ApiError::new(
                ErrorCode::TooLarge,
                "the set would have too many alerts",
            ));
        }
    }
    write.commit().await?;
    Ok(Json(PublishAlertsResponse {
        revision: from_db(revision),
    }))
}

async fn remove_alerts(
    write: &mut Write,
    calendar: CalendarId,
    removed: Vec<[u8; 16]>,
    revision: i64,
) -> Result<()> {
    sqlx::query(
        "WITH gone AS (
             DELETE FROM alerts
             WHERE account_id = $1 AND calendar_id = $2 AND alert_id = ANY($3)
             RETURNING alert_id)
         INSERT INTO alert_removals (account_id, calendar_id, alert_id, revision, removed_at)
         SELECT $1, $2, alert_id, $4, $5 FROM gone
         ON CONFLICT (account_id, calendar_id, alert_id) DO UPDATE SET
             revision = EXCLUDED.revision, removed_at = EXCLUDED.removed_at",
    )
    .bind(write.account.0)
    .bind(calendar.0)
    .bind(removed)
    .bind(revision)
    .bind(write.now)
    .execute(&mut *write.tx)
    .await?;
    // Whole revisions are forgotten, starting with the oldest. Whoever has a copy from before
    // one of them is sent the whole set.
    sqlx::query(
        "WITH newest_forgotten AS (
             SELECT revision FROM alert_removals WHERE account_id = $1 AND calendar_id = $2
             ORDER BY revision DESC OFFSET $3 LIMIT 1),
         gone AS (
             DELETE FROM alert_removals r USING newest_forgotten n
             WHERE r.account_id = $1 AND r.calendar_id = $2 AND r.revision <= n.revision)
         UPDATE alert_sets s SET forgotten_revision = n.revision FROM newest_forgotten n
         WHERE s.account_id = $1 AND s.calendar_id = $2",
    )
    .bind(write.account.0)
    .bind(calendar.0)
    .bind(MAX_REMOVALS_PER_SET)
    .execute(&mut *write.tx)
    .await?;
    Ok(())
}

/// Also takes alerts that have expired. They are never shown to anyone and soon cleaned up,
/// but one that replaces an older version must replace it.
async fn put_alerts(
    write: &mut Write,
    calendar: CalendarId,
    alerts: Vec<AlertUpload>,
    revision: i64,
) -> Result<()> {
    let account = write.account.0;
    let ids: Vec<[u8; 16]> = alerts.iter().map(|alert| alert.id.0).collect();
    let send_ats: Vec<i64> = alerts.iter().map(|alert| alert.send_at).collect();
    let expires_ats: Vec<i64> = alerts.iter().map(|alert| alert.expires_at).collect();
    let blobs: Vec<Vec<u8>> = alerts.into_iter().map(|alert| alert.sealed.0).collect();
    sqlx::query(
        "INSERT INTO alerts
             (account_id, calendar_id, alert_id, version, send_at, expires_at, sealed)
         SELECT $1, $2, id, $3, send_at, expires_at, sealed
         FROM unnest($4::bytea[], $5::bigint[], $6::bigint[], $7::bytea[])
             AS new (id, send_at, expires_at, sealed)
         ON CONFLICT (account_id, calendar_id, alert_id) DO UPDATE SET
             version = EXCLUDED.version, send_at = EXCLUDED.send_at,
             expires_at = EXCLUDED.expires_at, sealed = EXCLUDED.sealed",
    )
    .bind(account)
    .bind(calendar.0)
    .bind(revision)
    .bind(&ids)
    .bind(&send_ats)
    .bind(&expires_ats)
    .bind(blobs)
    .execute(&mut *write.tx)
    .await?;
    sqlx::query(
        "DELETE FROM alert_removals
         WHERE account_id = $1 AND calendar_id = $2 AND alert_id = ANY($3)",
    )
    .bind(account)
    .bind(calendar.0)
    .bind(&ids)
    .execute(&mut *write.tx)
    .await?;
    // What is being sent takes the new end of the event, and an alert that was gone for a
    // moment, because it went from one calendar's set to another's, is sent after all.
    sqlx::query(
        "UPDATE deliveries d SET expires_at = new.expires_at, state = 'pending'
         FROM unnest($2::bytea[], $3::bigint[], $4::bigint[]) AS new (id, send_at, expires_at)
         WHERE d.account_id = $1 AND d.alert_id = new.id AND d.send_at = new.send_at
             AND d.state IN ('pending', 'canceled')",
    )
    .bind(account)
    .bind(&ids)
    .bind(&send_ats)
    .bind(&expires_ats)
    .execute(&mut *write.tx)
    .await?;
    Ok(())
}

pub async fn dismiss(State(app): State<App>, member: Member) -> Result<StatusCode> {
    let request: DismissRequest = member.body()?;
    request.validate()?;
    // Sorted and without repeats, so that each gets one change number.
    let dismissals: BTreeSet<([u8; 16], i64)> = request
        .dismissals
        .iter()
        .map(|dismissal| (dismissal.alert_id.0, dismissal.send_at))
        .collect();
    let (ids, send_ats): (Vec<_>, Vec<_>) = dismissals.into_iter().unzip();
    let mut write = Write::begin(&app, &member).await?;
    let account = member.account.0;
    let now = write.now;
    let changes: Vec<i64> = ids.iter().map(|_| write.next_change()).collect();
    // Only what is new, so that a repeated request tells nobody anything again.
    let new: Vec<([u8; 16], i64)> = sqlx::query_as(
        "INSERT INTO dismissals (account_id, alert_id, send_at, expires_at, change_seq)
         SELECT $1, new.id, new.send_at,
             coalesce(
                 (SELECT max(a.expires_at) FROM alerts a WHERE a.account_id = $1
                      AND a.alert_id = new.id AND a.send_at = new.send_at),
                 (SELECT d.expires_at FROM due_alerts d WHERE d.account_id = $1
                      AND d.alert_id = new.id AND d.send_at = new.send_at),
                 greatest($5, least(new.send_at, $5 + $6)) + $7),
             new.change
         FROM unnest($2::bytea[], $3::bigint[], $4::bigint[]) AS new (id, send_at, change)
         ON CONFLICT DO NOTHING
         RETURNING alert_id, send_at",
    )
    .bind(account)
    .bind(&ids)
    .bind(&send_ats)
    .bind(changes)
    .bind(now)
    .bind(MAX_SEND_AHEAD_SECONDS)
    .bind(UNKNOWN_ALERT_SECONDS)
    .fetch_all(&mut *write.tx)
    .await?;
    sqlx::query(
        "UPDATE deliveries d SET state = 'dismissed'
         FROM unnest($2::bytea[], $3::bigint[]) AS new (id, send_at)
         WHERE d.account_id = $1 AND d.alert_id = new.id AND d.send_at = new.send_at
             AND d.state IN ('pending', 'canceled')",
    )
    .bind(account)
    .bind(&ids)
    .bind(&send_ats)
    .execute(&mut *write.tx)
    .await?;
    for part in new.chunks(MAX_DISMISSALS_PER_PUSH) {
        let (ids, send_ats): (Vec<_>, Vec<_>) = part.iter().copied().unzip();
        sqlx::query(
            "INSERT INTO dismiss_pushes (account_id, device_id, alert_ids, send_ats, retry_at)
             SELECT account_id, device_id, $3, $4, $5 FROM devices
             WHERE account_id = $1 AND device_id <> $2 AND push_token IS NOT NULL",
        )
        .bind(account)
        .bind(member.device.0)
        .bind(ids)
        .bind(send_ats)
        .bind(now)
        .execute(&mut *write.tx)
        .await?;
    }
    write.commit().await?;
    Ok(DONE)
}
