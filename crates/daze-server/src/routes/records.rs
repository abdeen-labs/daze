//! Encrypted record storage and incremental change feed.

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use daze_proto::{
    AlertId, AlertSetRevision, CalendarId, ChangesQuery, ChangesResponse, Dismissal,
    EncryptedRecord, ErrorCode, MAX_CHANGES_PER_PAGE, PutRecordResult, PutRecordsRequest,
    PutRecordsResponse, RecordId,
};

use super::PathId;
use crate::App;
use crate::auth::Member;
use crate::error::{ApiError, Result};
use crate::store::{self, Write, from_db, record_from_row, to_db};

/// Approximate byte budget for record payloads in a single response (500 max-size records
/// would exceed 100 MB, which exceeds iOS background memory limits).
const MAX_PAGE_BYTES: i64 = 4 * 1024 * 1024;

pub async fn put(State(app): State<App>, member: Member) -> Result<Json<PutRecordsResponse>> {
    let request: PutRecordsRequest = member.body()?;
    request.validate()?;
    let mut write = Write::begin(&app, &member).await?;
    write.refuse_if_frozen()?;
    write.check_generation(request.generation)?;

    // Fetch only metadata first; loading full sealed blobs upfront could pull up to 128 MB.
    type Row = ([u8; 16], i64, bool, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT record_id, r.version, r.sealed = new.sealed, octet_length(r.sealed)::bigint
         FROM unnest($2::bytea[], $3::bytea[]) AS new (record_id, sealed)
         JOIN records r USING (record_id)
         WHERE r.account_id = $1",
    )
    .bind(member.account.0)
    .bind(
        request
            .records
            .iter()
            .map(|record| record.id.0)
            .collect::<Vec<_>>(),
    )
    .bind(
        request
            .records
            .iter()
            .map(|record| record.sealed.0.as_slice())
            .collect::<Vec<_>>(),
    )
    .fetch_all(&mut *write.tx)
    .await?;
    let current: HashMap<RecordId, (u64, bool, i64)> = rows
        .into_iter()
        .map(|(id, version, same, bytes)| (RecordId(id), (from_db(version), same, bytes)))
        .collect();

    let mut results = Vec::with_capacity(request.records.len());
    // Where in `results` the current contents are still missing.
    let mut stale: HashMap<RecordId, usize> = HashMap::new();
    let mut stale_bytes = 0;
    let (mut ids, mut versions, mut blobs, mut changes) = (vec![], vec![], vec![], vec![]);
    for record in request.records {
        let version = record.base_version + 1;
        let stored = PutRecordResult::Stored { version };
        match current.get(&record.id) {
            Some((current, true, _)) if *current == version => {
                results.push(stored);
                continue;
            }
            None if record.base_version == 0 => {}
            Some((current, ..)) if *current == record.base_version => {}
            current => {
                if let Some((_, _, bytes)) = current {
                    stale.insert(record.id, results.len());
                    stale_bytes += bytes;
                }
                results.push(PutRecordResult::Stale { current: None });
                continue;
            }
        }
        ids.push(record.id.0);
        versions.push(to_db(version)?);
        blobs.push(record.sealed.0);
        changes.push(write.next_change());
        results.push(stored);
    }
    if stale_bytes > MAX_PAGE_BYTES {
        return Err(ApiError::new(
            ErrorCode::TooLarge,
            "stale record response exceeds size limit; send fewer records",
        ));
    }
    if !stale.is_empty() {
        let rows: Vec<([u8; 16], i64, Vec<u8>)> = sqlx::query_as(
            "SELECT record_id, version, sealed FROM records
             WHERE account_id = $1 AND record_id = ANY($2)",
        )
        .bind(member.account.0)
        .bind(stale.keys().map(|id| id.0).collect::<Vec<_>>())
        .fetch_all(&mut *write.tx)
        .await?;
        for record in rows.into_iter().map(record_from_row) {
            let position = stale[&record.id];
            results[position] = PutRecordResult::Stale {
                current: Some(record),
            };
        }
    }
    if !ids.is_empty() {
        sqlx::query(
            "INSERT INTO records (account_id, record_id, version, sealed, change_seq)
             SELECT $1, * FROM unnest($2::bytea[], $3::bigint[], $4::bytea[], $5::bigint[])
             ON CONFLICT (account_id, record_id) DO UPDATE SET
                 version = EXCLUDED.version, sealed = EXCLUDED.sealed,
                 change_seq = EXCLUDED.change_seq",
        )
        .bind(member.account.0)
        .bind(ids)
        .bind(versions)
        .bind(blobs)
        .bind(changes)
        .execute(&mut *write.tx)
        .await?;
    }
    write.commit().await?;
    Ok(Json(PutRecordsResponse { results }))
}

pub async fn get(
    State(app): State<App>,
    PathId(id): PathId<RecordId>,
    member: Member,
) -> Result<Json<EncryptedRecord>> {
    let mut tx = store::read(&app, &member).await?;
    let row: Option<([u8; 16], i64, Vec<u8>)> = sqlx::query_as(
        "SELECT record_id, version, sealed FROM records WHERE account_id = $1 AND record_id = $2",
    )
    .bind(member.account.0)
    .bind(id.0)
    .fetch_optional(&mut *tx)
    .await?;
    row.map(record_from_row)
        .map(Json)
        .ok_or_else(ApiError::not_found)
}

pub async fn changes(State(app): State<App>, member: Member) -> Result<Json<ChangesResponse>> {
    let query: ChangesQuery = member.query()?;
    query.validate()?;
    let limit = i64::from(query.limit.unwrap_or(MAX_CHANGES_PER_PAGE));
    let since = to_db(query.since)?;
    let mut tx = store::read(&app, &member).await?;
    store::check_generation(&mut tx, member.account, query.generation).await?;

    // Where the page ends: after `limit` changes, or at the one that makes it too big.
    let page: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT change_seq, coalesce(sum(bytes) OVER (
             ORDER BY change_seq ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING), 0)::bigint
         FROM (
             SELECT change_seq, octet_length(sealed) AS bytes FROM records
             WHERE account_id = $1 AND change_seq > $2
             UNION ALL
             SELECT change_seq, 0 FROM alert_sets WHERE account_id = $1 AND change_seq > $2
             UNION ALL
             SELECT change_seq, 0 FROM dismissals WHERE account_id = $1 AND change_seq > $2
             ORDER BY change_seq LIMIT $3
         ) changes ORDER BY change_seq",
    )
    .bind(member.account.0)
    .bind(since)
    .bind(limit + 1)
    .fetch_all(&mut *tx)
    .await?;
    let on_page = page
        .iter()
        .take(limit as usize)
        .take_while(|(_, bytes_before)| *bytes_before < MAX_PAGE_BYTES)
        .count();
    let more = on_page < page.len();
    let cursor = page[..on_page].last().map_or(since, |(change, _)| *change);

    let records: Vec<([u8; 16], i64, Vec<u8>)> = sqlx::query_as(
        "SELECT record_id, version, sealed FROM records
         WHERE account_id = $1 AND change_seq > $2 AND change_seq <= $3 ORDER BY change_seq",
    )
    .bind(member.account.0)
    .bind(since)
    .bind(cursor)
    .fetch_all(&mut *tx)
    .await?;
    let alert_sets: Vec<([u8; 16], i64)> = sqlx::query_as(
        "SELECT calendar_id, revision FROM alert_sets
         WHERE account_id = $1 AND change_seq > $2 AND change_seq <= $3 ORDER BY change_seq",
    )
    .bind(member.account.0)
    .bind(since)
    .bind(cursor)
    .fetch_all(&mut *tx)
    .await?;
    let dismissals: Vec<([u8; 16], i64)> = sqlx::query_as(
        "SELECT alert_id, send_at FROM dismissals
         WHERE account_id = $1 AND change_seq > $2 AND change_seq <= $3 ORDER BY change_seq",
    )
    .bind(member.account.0)
    .bind(since)
    .bind(cursor)
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(ChangesResponse {
        records: records.into_iter().map(record_from_row).collect(),
        alert_sets: alert_sets
            .into_iter()
            .map(|(id, revision)| AlertSetRevision {
                calendar_id: CalendarId(id),
                revision: from_db(revision),
            })
            .collect(),
        dismissals: dismissals
            .into_iter()
            .map(|(id, send_at)| Dismissal {
                alert_id: AlertId(id),
                send_at,
            })
            .collect(),
        cursor: from_db(cursor),
        more,
    }))
}
