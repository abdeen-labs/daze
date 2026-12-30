//! Google Calendar notification channel registration.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use daze_proto::{
    CalendarId, Channel, ChannelId, ChannelsResponse, DeviceId, ErrorCode, PutChannelRequest,
};
use sha2::{Digest, Sha256};

use super::{DONE, PathId};
use crate::App;
use crate::auth::Member;
use crate::error::{ApiError, Result};
use crate::store::{self, Write};

/// Maximum channel lifetime accepted by the server (Google defaults to 1 week and does not
/// auto-renew; capping lifetime limits exposure of compromised channel tokens).
const MAX_LIFETIME_SECONDS: i64 = 31 * 24 * 60 * 60;

/// Only the SHA-256 hash is stored so a database leak cannot spoof Google notifications.
/// Plain SHA-256 is sufficient because tokens are high-entropy random strings.
pub(super) fn token_hash(token: &[u8]) -> [u8; 32] {
    Sha256::digest(token).into()
}

pub async fn list(State(app): State<App>, member: Member) -> Result<Json<ChannelsResponse>> {
    let mut tx = store::read(&app, &member).await?;
    type Row = ([u8; 16], [u8; 16], [u8; 16], i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT channel_id, calendar_id, created_by, expires_at FROM channels
         WHERE account_id = $1 AND expires_at > $2 ORDER BY expires_at, channel_id",
    )
    .bind(member.account.0)
    .bind(app.now())
    .fetch_all(&mut *tx)
    .await?;
    let channels = rows
        .into_iter()
        .map(|(id, calendar, created_by, expires_at)| Channel {
            id: ChannelId(id),
            calendar_id: CalendarId(calendar),
            created_by: DeviceId(created_by),
            expires_at,
        })
        .collect();
    Ok(Json(ChannelsResponse { channels }))
}

pub async fn put(
    State(app): State<App>,
    PathId(channel): PathId<ChannelId>,
    member: Member,
) -> Result<StatusCode> {
    let request: PutChannelRequest = member.body()?;
    request.validate()?;
    let mut write = Write::begin(&app, &member).await?;
    write.refuse_if_frozen()?;
    // Restrict updates to the creating device so `created_by` remains the sole token holder
    // (required for safe cleanup when that device is removed).
    let stored = sqlx::query(
        "INSERT INTO channels
             (account_id, channel_id, calendar_id, token_hash, created_by, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (channel_id) DO UPDATE SET calendar_id = EXCLUDED.calendar_id,
             token_hash = EXCLUDED.token_hash, expires_at = EXCLUDED.expires_at
         WHERE channels.account_id = EXCLUDED.account_id
             AND channels.created_by = EXCLUDED.created_by",
    )
    .bind(member.account.0)
    .bind(channel.0)
    .bind(request.calendar_id.0)
    .bind(token_hash(request.token.0.as_bytes()))
    .bind(member.device.0)
    .bind(request.expires_at.min(write.now + MAX_LIFETIME_SECONDS))
    .execute(&mut *write.tx)
    .await?;
    if stored.rows_affected() == 0 {
        return Err(ApiError::new(
            ErrorCode::AlreadyExists,
            "channel ID already in use",
        ));
    }
    write.commit().await?;
    Ok(DONE)
}

pub async fn delete(
    State(app): State<App>,
    PathId(channel): PathId<ChannelId>,
    member: Member,
) -> Result<StatusCode> {
    let mut write = Write::begin(&app, &member).await?;
    write.refuse_if_frozen()?;
    let deleted = sqlx::query("DELETE FROM channels WHERE account_id = $1 AND channel_id = $2")
        .bind(member.account.0)
        .bind(channel.0)
        .execute(&mut *write.tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    write.commit().await?;
    Ok(DONE)
}
