//! Deletes what isn't needed anymore. Nothing depends on it running on time: every query that
//! reads something with an end checks the end itself.

use sqlx::PgPool;

use crate::routes::pairing::RETENTION_SECONDS as PAIRING_RETENTION_SECONDS;

/// How long the server remembers that an alert was sent once its event is over. If the event is
/// then made longer, its alerts are uploaded again with the same ID and time.
const DELIVERY_RETENTION_SECONDS: i64 = 7 * 24 * 60 * 60;

/// How long removals from alert sets are remembered; the contract asks for 30 days.
const REMOVAL_RETENTION_SECONDS: i64 = 31 * 24 * 60 * 60;

/// A dismissal that couldn't be pushed for this long, for want of a push token.
const DISMISS_PUSH_RETENTION_SECONDS: i64 = 60 * 60;

pub async fn run(pool: &PgPool, now: i64) -> Result<(), sqlx::Error> {
    // Each deletes what ended by its parameter. Rows that someone is working with are skipped
    // until next time, so that this never waits for a request, or a request for it.
    for (query, ended_by) in [
        (
            "DELETE FROM request_nonces WHERE nonce_hash IN (
                 SELECT nonce_hash FROM request_nonces WHERE expires_at < $1
                 FOR UPDATE SKIP LOCKED)",
            now,
        ),
        (
            "DELETE FROM pairing_sessions WHERE session_id IN (
                 SELECT session_id FROM pairing_sessions WHERE opened_at < $1
                 FOR UPDATE SKIP LOCKED)",
            now - PAIRING_RETENTION_SECONDS,
        ),
        (
            "DELETE FROM rotations WHERE account_id IN (
                 SELECT account_id FROM rotations WHERE expires_at <= $1
                 FOR UPDATE SKIP LOCKED)",
            now,
        ),
        (
            "DELETE FROM alerts WHERE ctid = ANY(ARRAY(
                 SELECT ctid FROM alerts WHERE expires_at <= $1 FOR UPDATE SKIP LOCKED))",
            now,
        ),
        (
            "DELETE FROM kept_alerts WHERE ctid = ANY(ARRAY(
                 SELECT ctid FROM kept_alerts WHERE expires_at <= $1 FOR UPDATE SKIP LOCKED))",
            now,
        ),
        (
            "DELETE FROM dismissals WHERE ctid = ANY(ARRAY(
                 SELECT ctid FROM dismissals WHERE expires_at <= $1 FOR UPDATE SKIP LOCKED))",
            now,
        ),
        (
            "DELETE FROM channels WHERE ctid = ANY(ARRAY(
                 SELECT ctid FROM channels WHERE expires_at <= $1 FOR UPDATE SKIP LOCKED))",
            now,
        ),
        (
            "DELETE FROM deliveries WHERE ctid = ANY(ARRAY(
                 SELECT ctid FROM deliveries WHERE expires_at <= $1 FOR UPDATE SKIP LOCKED))",
            now - DELIVERY_RETENTION_SECONDS,
        ),
        (
            "DELETE FROM due_alerts WHERE ctid = ANY(ARRAY(
                 SELECT ctid FROM due_alerts WHERE expires_at <= $1 FOR UPDATE SKIP LOCKED))",
            now - DELIVERY_RETENTION_SECONDS,
        ),
        (
            "DELETE FROM dismiss_pushes WHERE push_id IN (
                 SELECT push_id FROM dismiss_pushes WHERE retry_at <= $1
                 FOR UPDATE SKIP LOCKED)",
            now - DISMISS_PUSH_RETENTION_SECONDS,
        ),
        // Whoever has a copy older than what is forgotten here is sent the whole set.
        (
            "WITH gone AS (
                 DELETE FROM alert_removals WHERE ctid = ANY(ARRAY(
                     SELECT ctid FROM alert_removals WHERE removed_at <= $1
                     FOR UPDATE SKIP LOCKED))
                 RETURNING account_id, calendar_id, revision),
             latest AS (
                 SELECT account_id, calendar_id, max(revision) AS revision FROM gone
                 GROUP BY account_id, calendar_id)
             UPDATE alert_sets s
             SET forgotten_revision = greatest(s.forgotten_revision, l.revision)
             FROM latest l
             WHERE s.account_id = l.account_id AND s.calendar_id = l.calendar_id",
            now - REMOVAL_RETENTION_SECONDS,
        ),
    ] {
        sqlx::query(query).bind(ended_by).execute(pool).await?;
    }
    Ok(())
}
