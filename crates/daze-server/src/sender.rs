//! Sends alerts when they are due, and background pushes.
//!
//! # From an alert to a push
//!
//! Every second, each running instance does this:
//!
//! 1. **Come due** ([`come_due`]). An alert whose time has come becomes one row in `due_alerts`
//!    and one *delivery* for each iPhone in the account. This happens under the account's lock
//!    and once for each (alert, time): the primary keys see to it, however often the alert is
//!    uploaded again and whichever instance gets there first. A delivery's primary key is the
//!    device, the alert and the time, so a second one can't exist.
//! 2. **Claim.** One statement marks pending deliveries with a *lease*: a random ID and an end,
//!    [`LEASE_SECONDS`] away. `FOR UPDATE SKIP LOCKED` keeps two instances from claiming the
//!    same one, and neither waits for the other. No transaction stays open while Apple is
//!    asked.
//!    Accounts take turns, and each has at most [`ALERTS_AT_ONCE_PER_ACCOUNT`] requests under
//!    way. This step is also repeated whenever a request has finished.
//! 3. **Begin.** Right before the request, a second statement checks that the lease is still
//!    this instance's, renews it, notes that an attempt has started, and reads the alert as it
//!    is now. An instance that was slow or suspended finds out here that another one has taken
//!    over, and doesn't send. So does one whose alert was dismissed or removed meanwhile.
//! 4. **Send**, with a timeout of 10 seconds, far within the lease.
//! 5. **Finish.** A third statement records the outcome, again only under the same lease.
//!
//! # When the process dies
//!
//! Apple doesn't recognize a push it has seen before, by `apns-id` or otherwise, so no design
//! can make delivery happen exactly once. Where the outcome is unknown there are two choices:
//! send again and risk a duplicate, or don't and risk that nothing was ever shown. For a
//! calendar alert, silence is worse. A missed meeting can't be undone, while a duplicate
//! carries the same `apns-collapse-id`, which iOS uses as the notification's identifier: it
//! **replaces** the first in place and doesn't stack. At worst the phone makes its sound twice.
//!
//! | The process dies… | In the database | What happens next | Duplicate? |
//! | --- | --- | --- | --- |
//! | before a claim | delivery pending, no lease | any instance claims it within a second | No |
//! | after the claim, before *begin* | leased, `attempt_started_at` empty | claimed again when the lease ends | No: nothing was sent |
//! | after *begin*, before the request is written | `attempt_started_at` set | the same | No, though nobody can tell it from the next case |
//! | while the request is on its way | the same | the same | Only if Apple had received it all. It replaces the first |
//! | after Apple accepted, before *finish* | the same | the same | **Yes.** It replaces the first |
//! | after *finish* | `sent` | nothing, ever | No |
//!
//! A timeout or broken connection leaves the process alive but just as ignorant as in the fourth
//! and fifth case. It is retried too, but after a longer wait than a clear refusal, so that a
//! line on which only the answers get lost doesn't ring the phone every few seconds. If the
//! database fails in *finish* after Apple accepted, the process tries for a few seconds to
//! record it, as it is the only one who knows.
//!
//! **At most once wins** wherever the outcome is known or sending again would be wrong:
//!
//! - A delivery that Apple accepted, that was dismissed, or that Apple refuses for good, is
//!   never tried again.
//! - Without a valid lease nothing is sent, even if that leaves a delivery to wait for its
//!   lease to end. A normal overlap of two instances therefore never sends twice.
//! - Nothing is sent once the event is over.
//! - Background pushes are deleted when they are claimed, *before* sending. If the process dies
//!   they are lost, which only means that a device finds out from `GET /v1/changes` instead.
//!   They are tried again only when Apple clearly refused them.
//!
//! What remains: a process that is suspended for over 40 seconds exactly between *begin* and
//! writing the request sends although its lease ran out. The same goes for two instances whose
//! clocks differ by that much. Both are as rare as they sound, and end in a replacement, too.
//!
//! # During a deploy
//!
//! Old and new instances run side by side and share the work. The old one is told to stop with
//! `SIGTERM`: [`Sender::run`] claims nothing more, finishes what is under way, and returns.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use daze_proto::{
    AccountId, AlertId, AlertPush, Blob, CalendarId, DeviceId, Dismissal, MAX_CALENDARS_PER_SYNC,
    MAX_SEND_AHEAD_SECONDS, PHONE_NUDGE_INTERVAL_SECONDS, Push, PushEnvironment, Sensitive,
};
use sqlx::{PgConnection, PgPool};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::App;
use crate::cleanup;
use crate::logging::ShortId;
use crate::push::{OutgoingPush, PushError};

/// How long a delivery belongs to whoever claimed it. Six times what a request may take.
pub const LEASE_SECONDS: i64 = 60;

/// Requests to Apple at once, for alerts and for background pushes. Kept apart, so that a pile
/// of background pushes can't hold up an alert.
const ALERTS_AT_ONCE: usize = 64;
const BACKGROUND_AT_ONCE: usize = 16;
/// Of one account, so that others find room at once even while Apple is slow.
const ALERTS_AT_ONCE_PER_ACCOUNT: i64 = 16;
const BACKGROUND_AT_ONCE_PER_ACCOUNT: i64 = 4;
/// Alerts of one account that come due in one round. The rest follow in the next ones, so that
/// a pile of them doesn't keep the other accounts waiting.
const COME_DUE_AT_ONCE: i64 = 1000;

/// Waits after a clear refusal: 2 s, 4 s, 8 s and so on.
const FIRST_RETRY_SECONDS: i64 = 2;
/// Waits when Apple may have delivered it.
const FIRST_UNKNOWN_RETRY_SECONDS: i64 = 30;
/// Waits when the server's own key or settings are at fault.
const FIRST_MISCONFIGURED_RETRY_SECONDS: i64 = 30;
/// Apple suggests 15 minutes after a server error, with shorter waits allowed at first. For an
/// alert ten minutes before a meeting that would be too late.
const LONGEST_RETRY_SECONDS: i64 = 5 * 60;

/// How often a background push that Apple refuses is tried.
const MAX_BACKGROUND_ATTEMPTS: i32 = 5;

const CLEANUP_EVERY: Duration = Duration::from_secs(60);

fn backoff(first: i64, attempt: i32) -> i64 {
    let doublings = attempt.clamp(1, 16) - 1;
    (first << doublings).min(LONGEST_RETRY_SECONDS)
}

/// One instance's sender. Any number of them can share a database.
#[derive(Clone)]
pub struct Sender {
    app: App,
    alerts: Room,
    background: Room,
    finished: Arc<Notify>,
    under_way: TaskTracker,
}

impl Sender {
    pub fn new(app: App) -> Self {
        Self {
            app,
            alerts: Room::new(ALERTS_AT_ONCE),
            background: Room::new(BACKGROUND_AT_ONCE),
            finished: Arc::new(Notify::new()),
            under_way: TaskTracker::new(),
        }
    }

    /// Runs until `stop` is canceled, and then until every request under way has an outcome.
    pub async fn run(self, stop: CancellationToken) {
        let mut second = tokio::time::interval(Duration::from_secs(1));
        second.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut cleanup = tokio::time::interval(CLEANUP_EVERY);
        cleanup.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                _ = second.tick() => {
                    if let Err(error) = self.start_due().await {
                        tracing::error!(%error, "could not look for due alerts");
                    }
                }
                _ = cleanup.tick() => {
                    let app = self.app.clone();
                    // Beside the loop, so that a long cleanup doesn't delay an alert.
                    tokio::spawn(async move {
                        if let Err(error) = cleanup::run(app.pool(), app.now()).await {
                            tracing::error!(%error, "could not clean up");
                        }
                    });
                }
                // There is room again. Under load this is always ready, so it comes last.
                () = self.finished.notified() => {
                    if let Err(error) = self.start_waiting().await {
                        tracing::error!(%error, "could not look for waiting alerts");
                    }
                }
            }
        }
        self.under_way.close();
        self.under_way.wait().await;
        tracing::info!("the sender has stopped");
    }

    /// Sends everything that is due and waits for it, instead of running all the time. For
    /// tests, and only useful with a clock that stands still.
    pub async fn send_due(&self) -> Result<(), sqlx::Error> {
        while self.start_due().await? > 0 {
            self.under_way.close();
            self.under_way.wait().await;
            self.under_way.reopen();
        }
        Ok(())
    }

    /// Starts as many requests as there is room for, and returns how many.
    async fn start_due(&self) -> Result<usize, sqlx::Error> {
        let pool = self.app.pool();
        let now = self.app.now();
        for account in accounts_with_due_alerts(pool, now).await? {
            let mut tx = pool.begin().await?;
            // Busy accounts are left for the next round. Without the lock, an alert could come
            // due from a set that is being replaced at this moment.
            let locked: Option<i32> = sqlx::query_scalar(
                "SELECT 1 FROM accounts WHERE account_id = $1 FOR NO KEY UPDATE SKIP LOCKED",
            )
            .bind(account.0)
            .fetch_optional(&mut *tx)
            .await?;
            if locked.is_some() {
                come_due(&mut tx, account, now, Some(COME_DUE_AT_ONCE)).await?;
                tx.commit().await?;
            }
        }

        self.start_waiting().await
    }

    async fn start_waiting(&self) -> Result<usize, sqlx::Error> {
        let pool = self.app.pool();
        let now = self.app.now();
        let mut started = 0;
        let free = self.alerts.free();
        let claims = claim(pool, now, free.len(), self.alerts.busy()).await?;
        for (claimed, permit) in claims.into_iter().zip(free) {
            started += 1;
            let slot = self.alerts.take(permit, claimed.account);
            let app = self.app.clone();
            self.start(slot, async move { deliver(&app, claimed).await });
        }
        // Syncs first, because there is at most one waiting for each device. Dismissals can
        // pile up.
        let mut free = self.background.free();
        let syncs = claim_syncs(pool, now, free.len(), self.background.busy()).await?;
        started += self.start_background(syncs, &mut free);
        let dismissals = claim_dismissals(pool, now, free.len(), self.background.busy()).await?;
        started += self.start_background(dismissals, &mut free);
        Ok(started)
    }

    fn start_background(
        &self,
        pushes: Vec<BackgroundPush>,
        free: &mut Vec<OwnedSemaphorePermit>,
    ) -> usize {
        let count = pushes.len();
        for (push, permit) in pushes.into_iter().zip(free.drain(..count)) {
            let slot = self.background.take(permit, push.account);
            let app = self.app.clone();
            self.start(slot, async move { send_background(&app, push).await });
        }
        count
    }

    fn start(&self, slot: Slot, request: impl Future<Output = ()> + Send + 'static) {
        let finished = self.finished.clone();
        self.under_way.spawn(async move {
            request.await;
            drop(slot);
            finished.notify_one();
        });
    }
}

/// How many requests may be under way at once, and how many of them each account has.
///
/// Counted here and not in the database, where a member can dismiss, cancel or delete what is
/// being sent while Apple still takes its time. A request counts for exactly as long as it
/// occupies this instance, whatever happens to its row.
#[derive(Clone)]
struct Room {
    permits: Arc<Semaphore>,
    by_account: Arc<Mutex<HashMap<AccountId, i64>>>,
}

impl Room {
    fn new(requests: usize) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(requests)),
            by_account: Arc::default(),
        }
    }

    fn free(&self) -> Vec<OwnedSemaphorePermit> {
        std::iter::from_fn(|| Arc::clone(&self.permits).try_acquire_owned().ok()).collect()
    }

    fn busy(&self) -> Busy {
        let by_account = lock(&self.by_account);
        by_account
            .iter()
            .map(|(account, requests)| (account.0, *requests))
            .unzip()
    }

    fn take(&self, permit: OwnedSemaphorePermit, account: AccountId) -> Slot {
        *lock(&self.by_account).entry(account).or_default() += 1;
        Slot {
            by_account: Arc::clone(&self.by_account),
            account,
            _permit: permit,
        }
    }
}

/// Nothing can panic between a change to the counts and the next, so they are right even if some
/// thread did while it held them.
fn lock(counts: &Mutex<HashMap<AccountId, i64>>) -> MutexGuard<'_, HashMap<AccountId, i64>> {
    counts.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Accounts with requests under way, and how many each has.
type Busy = (Vec<[u8; 16]>, Vec<i64>);

/// The room that one request takes up until this is dropped.
struct Slot {
    by_account: Arc<Mutex<HashMap<AccountId, i64>>>,
    account: AccountId,
    _permit: OwnedSemaphorePermit,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Entry::Occupied(mut requests) = lock(&self.by_account).entry(self.account) {
            *requests.get_mut() -= 1;
            if *requests.get() == 0 {
                requests.remove();
            }
        }
    }
}

async fn accounts_with_due_alerts(pool: &PgPool, now: i64) -> Result<Vec<AccountId>, sqlx::Error> {
    let accounts: Vec<[u8; 16]> = sqlx::query_scalar(
        "SELECT DISTINCT a.account_id FROM alerts a
         WHERE a.send_at <= $1 AND a.expires_at > $1 AND NOT EXISTS (
             SELECT FROM due_alerts d WHERE d.account_id = a.account_id
                 AND d.alert_id = a.alert_id AND d.send_at = a.send_at)",
    )
    .bind(now)
    .fetch_all(pool)
    .await?;
    Ok(accounts.into_iter().map(AccountId).collect())
}

/// Turns the alerts of a locked account whose time has come into deliveries. The same alert in
/// two sets is one. iPhones without a push token get a delivery as well, which waits for one.
///
/// With a `limit`, those that were to be sent first come first, and calling it again goes on.
pub(crate) async fn come_due(
    connection: &mut PgConnection,
    account: AccountId,
    now: i64,
    limit: Option<i64>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH due AS (
             INSERT INTO due_alerts (account_id, alert_id, send_at, expires_at)
             SELECT account_id, alert_id, send_at, max(expires_at) FROM alerts a
             WHERE account_id = $1 AND send_at <= $2 AND expires_at > $2 AND NOT EXISTS (
                 SELECT FROM due_alerts d WHERE d.account_id = a.account_id
                     AND d.alert_id = a.alert_id AND d.send_at = a.send_at)
             GROUP BY account_id, alert_id, send_at
             ORDER BY send_at LIMIT $3
             ON CONFLICT DO NOTHING
             RETURNING *)
         INSERT INTO deliveries
             (account_id, device_id, alert_id, send_at, expires_at, next_attempt_at, apns_id)
         SELECT due.account_id, v.device_id, due.alert_id, due.send_at, due.expires_at, $2,
             uuid_send(gen_random_uuid())
         FROM due JOIN devices v ON v.account_id = due.account_id AND v.platform = 'ios'
         WHERE NOT EXISTS (
             SELECT FROM dismissals s WHERE s.account_id = due.account_id
                 AND s.alert_id = due.alert_id AND s.send_at = due.send_at)
         ON CONFLICT DO NOTHING",
    )
    .bind(account.0)
    .bind(now)
    .bind(limit)
    .execute(connection)
    .await?;
    Ok(())
}

/// A delivery that this process may send while its lease lasts.
struct Claimed {
    account: AccountId,
    device: DeviceId,
    alert: AlertId,
    send_at: i64,
    lease: [u8; 16],
}

async fn claim(
    pool: &PgPool,
    now: i64,
    room: usize,
    (busy, requests): Busy,
) -> Result<Vec<Claimed>, sqlx::Error> {
    if room == 0 {
        return Ok(Vec::new());
    }
    let lease = *uuid::Uuid::new_v4().as_bytes();
    type Row = ([u8; 16], [u8; 16], [u8; 16], i64, bool);
    let rows: Vec<Row> = sqlx::query_as(
        // Everyone's first alert comes before anyone's second, counting what is being sent.
        //
        // A CTE that locks rows is run once. As a subquery it could be run again for each row it
        // is joined with, and claim more than there is room for. It checks the conditions again,
        // because they may have changed since `waiting` was read.
        "WITH waiting AS (
             SELECT n.*, coalesce(b.requests, 0) + row_number() OVER (
                 PARTITION BY n.account_id ORDER BY n.next_attempt_at, n.send_at, n.alert_id
             ) AS turn
             FROM devices v CROSS JOIN LATERAL (
                 SELECT p.account_id, p.device_id, p.alert_id, p.send_at, p.next_attempt_at
                 FROM deliveries p
                 WHERE p.account_id = v.account_id AND p.device_id = v.device_id
                     AND p.state = 'pending' AND p.next_attempt_at <= $2 AND p.expires_at > $2
                     AND (p.lease_until IS NULL OR p.lease_until <= $2)
                 ORDER BY p.next_attempt_at LIMIT $5) n
             LEFT JOIN unnest($6::bytea[], $7::bigint[]) AS b (account_id, requests)
                 ON b.account_id = v.account_id
             WHERE v.push_token IS NOT NULL),
         c AS (
             SELECT p.account_id, p.device_id, p.alert_id, p.send_at,
                 p.attempt_started_at IS NOT NULL AS unknown
             FROM waiting w JOIN deliveries p USING (account_id, device_id, alert_id, send_at)
             WHERE w.turn <= $5 AND p.state = 'pending' AND p.next_attempt_at <= $2
                 AND (p.lease_until IS NULL OR p.lease_until <= $2)
             ORDER BY w.turn, w.next_attempt_at LIMIT $4
             FOR UPDATE OF p SKIP LOCKED)
         UPDATE deliveries d SET lease_id = $1, lease_until = $2 + $3 FROM c
         WHERE d.account_id = c.account_id AND d.device_id = c.device_id
             AND d.alert_id = c.alert_id AND d.send_at = c.send_at
         RETURNING d.account_id, d.device_id, d.alert_id, d.send_at, c.unknown",
    )
    .bind(lease)
    .bind(now)
    .bind(LEASE_SECONDS)
    .bind(room as i64)
    .bind(ALERTS_AT_ONCE_PER_ACCOUNT)
    .bind(busy)
    .bind(requests)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(account, device, alert, send_at, unknown)| {
            let device = DeviceId(device);
            if unknown {
                tracing::warn!(
                    device = %ShortId(device),
                    "taking over an alert that may have been sent"
                );
            }
            Claimed {
                account: AccountId(account),
                device,
                alert: AlertId(alert),
                send_at,
                lease,
            }
        })
        .collect())
}

/// What a claimed delivery looks like right before it is sent.
struct Attempt {
    number: i32,
    apns_id: [u8; 16],
    token: Sensitive,
    environment: PushEnvironment,
    expires_at: i64,
    push: Push,
}

fn environment(text: &str) -> PushEnvironment {
    if text == "development" {
        PushEnvironment::Development
    } else {
        PushEnvironment::Production
    }
}

/// `None` if this process may not send it anymore, or there is nothing to send.
async fn begin(pool: &PgPool, claimed: &Claimed, now: i64) -> Result<Option<Attempt>, sqlx::Error> {
    type Row = (
        i32,
        [u8; 16],
        Option<String>,
        Option<String>,
        Option<[u8; 16]>,
        Option<i64>,
        Option<i64>,
        Option<Vec<u8>>,
    );
    // One statement, so that the alert is read from the same moment as the lease. A rotation
    // can't move it out from under this.
    let row: Option<Row> = sqlx::query_as(
        "WITH begun AS (
             UPDATE deliveries SET attempts = attempts + 1, attempt_started_at = $6,
                 lease_until = $6 + $7
             WHERE account_id = $1 AND device_id = $2 AND alert_id = $3 AND send_at = $4
                 AND lease_id = $5 AND lease_until > $6 AND state = 'pending'
             RETURNING *)
         SELECT b.attempts, b.apns_id, v.push_token, v.push_environment,
             c.calendar_id, c.version, c.expires_at, c.sealed
         FROM begun b
         JOIN devices v USING (account_id, device_id)
         LEFT JOIN LATERAL (
             SELECT calendar_id, version, expires_at, sealed FROM alerts a
             WHERE a.account_id = b.account_id AND a.alert_id = b.alert_id
                 AND a.send_at = b.send_at
             UNION ALL
             SELECT calendar_id, version, expires_at, sealed FROM kept_alerts k
             WHERE k.account_id = b.account_id AND k.alert_id = b.alert_id
                 AND k.send_at = b.send_at
             ORDER BY expires_at DESC LIMIT 1) c ON true",
    )
    .bind(claimed.account.0)
    .bind(claimed.device.0)
    .bind(claimed.alert.0)
    .bind(claimed.send_at)
    .bind(claimed.lease)
    .bind(now)
    .bind(LEASE_SECONDS)
    .fetch_optional(pool)
    .await?;
    let Some((number, apns_id, token, push_environment, calendar, version, expires_at, sealed)) =
        row
    else {
        return Ok(None);
    };
    let (Some(calendar), Some(version), Some(expires_at), Some(sealed)) =
        (calendar, version, expires_at, sealed)
    else {
        // Taken out of its set. Uploading it again revives this delivery.
        finish(pool, claimed, Outcome::Stop("canceled")).await?;
        return Ok(None);
    };
    let (Some(token), Some(push_environment)) = (token, push_environment) else {
        // The token went away since the claim. Without one it isn't claimed again.
        finish(pool, claimed, Outcome::RetryAt(now)).await?;
        return Ok(None);
    };
    if expires_at <= now {
        finish(pool, claimed, Outcome::Stop("canceled")).await?;
        return Ok(None);
    }
    Ok(Some(Attempt {
        number,
        apns_id,
        token: Sensitive(token),
        environment: environment(&push_environment),
        expires_at,
        push: Push::alert(AlertPush {
            account_id: claimed.account,
            calendar_id: CalendarId(calendar),
            alert_id: claimed.alert,
            version: version.unsigned_abs(),
            send_at: claimed.send_at,
            sealed: Blob(sealed),
        }),
    }))
}

enum Outcome {
    /// `sent`, `failed` or `canceled`: never tried again.
    Stop(&'static str),
    RetryAt(i64),
}

/// Does nothing if the lease went to someone else, or the alert was dismissed meanwhile.
async fn finish(pool: &PgPool, claimed: &Claimed, outcome: Outcome) -> Result<(), sqlx::Error> {
    let (state, next_attempt_at) = match outcome {
        Outcome::Stop(state) => (state, None),
        Outcome::RetryAt(at) => ("pending", Some(at)),
    };
    sqlx::query(
        "UPDATE deliveries SET state = $6, next_attempt_at = coalesce($7, next_attempt_at),
             lease_id = NULL, lease_until = NULL, attempt_started_at = NULL
         WHERE account_id = $1 AND device_id = $2 AND alert_id = $3 AND send_at = $4
             AND lease_id = $5 AND state = 'pending'",
    )
    .bind(claimed.account.0)
    .bind(claimed.device.0)
    .bind(claimed.alert.0)
    .bind(claimed.send_at)
    .bind(claimed.lease)
    .bind(state)
    .bind(next_attempt_at)
    .execute(pool)
    .await?;
    Ok(())
}

async fn deliver(app: &App, claimed: Claimed) {
    let pool = app.pool();
    let device = ShortId(claimed.device);
    let attempt = match begin(pool, &claimed, app.now()).await {
        Ok(Some(attempt)) => attempt,
        Ok(None) => return,
        // The lease ends by itself.
        Err(error) => {
            tracing::error!(%error, "could not begin a delivery");
            return;
        }
    };
    let number = attempt.number;
    let outcome = match OutgoingPush::alert(
        attempt.token.clone(),
        attempt.environment,
        attempt.apns_id,
        claimed.alert,
        attempt.expires_at,
        &attempt.push,
    ) {
        Err(_) => {
            tracing::error!(%device, "an alert is too large to push");
            Outcome::Stop("failed")
        }
        Ok(push) => match app.pusher().push(push).await {
            Ok(()) => {
                let late = app.now() - claimed.send_at;
                tracing::info!(%device, attempt = number, late, "an alert was sent");
                Outcome::Stop("sent")
            }
            Err(error) => refused(app, &claimed, &attempt, error).await,
        },
    };
    // If Apple has the alert and this isn't recorded, it is sent again.
    for wait in [0, 1, 2, 4] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        let outcome = match &outcome {
            Outcome::Stop(state) => Outcome::Stop(state),
            Outcome::RetryAt(at) => Outcome::RetryAt(*at),
        };
        match finish(pool, &claimed, outcome).await {
            Ok(()) => return,
            Err(error) => tracing::error!(%error, "could not record a delivery's outcome"),
        }
    }
}

async fn refused(app: &App, claimed: &Claimed, attempt: &Attempt, error: PushError) -> Outcome {
    let now = app.now();
    let device = ShortId(claimed.device);
    let number = attempt.number;
    match error {
        PushError::Unregistered { .. } | PushError::BadToken => {
            drop_token(
                app.pool(),
                claimed.device,
                &attempt.token,
                attempt.environment,
                &error,
            )
            .await;
            // If the app registers again before the event is over, it still gets the alert. The
            // wait matters if the token stays because it was registered again just now.
            Outcome::RetryAt(now + backoff(FIRST_RETRY_SECONDS, number))
        }
        PushError::Rejected { reason } => {
            tracing::error!(%device, %reason, "Apple refuses an alert for good");
            Outcome::Stop("failed")
        }
        PushError::Temporary {
            reason,
            retry_after,
        } => {
            tracing::warn!(%device, attempt = number, %reason, "an alert will be tried again");
            let wait = retry_after.map_or(0, i64::from).min(MAX_SEND_AHEAD_SECONDS);
            Outcome::RetryAt(now + backoff(FIRST_RETRY_SECONDS, number).max(wait))
        }
        PushError::Misconfigured { reason } => {
            tracing::error!(%reason, "Apple refuses the server's push key or its settings");
            Outcome::RetryAt(now + backoff(FIRST_MISCONFIGURED_RETRY_SECONDS, number))
        }
        PushError::Unknown { reason } => {
            tracing::warn!(
                %device, attempt = number, %reason,
                "an alert may have been sent and will be tried again"
            );
            Outcome::RetryAt(now + backoff(FIRST_UNKNOWN_RETRY_SECONDS, number))
        }
    }
}

/// Forgets a token that doesn't work, unless the device has registered another one meanwhile, or
/// the same one again after it stopped working.
async fn drop_token(
    pool: &PgPool,
    device: DeviceId,
    token: &Sensitive,
    environment: PushEnvironment,
    error: &PushError,
) {
    let environment = match environment {
        PushEnvironment::Development => "development",
        PushEnvironment::Production => "production",
    };
    let since = match error {
        PushError::Unregistered { since } => {
            tracing::info!(device = %ShortId(device), "a push token is no longer registered");
            *since
        }
        _ => {
            tracing::error!(
                device = %ShortId(device), environment,
                "a push token is not valid in the environment it was registered for"
            );
            None
        }
    };
    let dropped = sqlx::query(
        "UPDATE devices SET push_token = NULL, push_environment = NULL, push_registered_at = NULL
         WHERE device_id = $1 AND push_token = $2 AND push_environment = $3
             AND ($4::bigint IS NULL OR push_registered_at <= $4)",
    )
    .bind(device.0)
    .bind(&token.0)
    .bind(environment)
    .bind(since)
    .execute(pool)
    .await;
    if let Err(error) = dropped {
        tracing::error!(%error, "could not drop a push token");
    }
}

/// A background push that has been taken out of the database and exists only here.
struct BackgroundPush {
    account: AccountId,
    device: DeviceId,
    token: Sensitive,
    environment: PushEnvironment,
    attempts: i32,
    body: Background,
}

enum Background {
    Dismiss {
        alert_ids: Vec<[u8; 16]>,
        send_ats: Vec<i64>,
    },
    Sync {
        calendars: Vec<[u8; 16]>,
        google: bool,
    },
}

async fn claim_syncs(
    pool: &PgPool,
    now: i64,
    room: usize,
    (busy, requests): Busy,
) -> Result<Vec<BackgroundPush>, sqlx::Error> {
    if room == 0 {
        return Ok(Vec::new());
    }
    // The wait between an iPhone's pushes is checked here and not when the news comes in, so
    // that it holds whatever happens in between.
    type News = ([u8; 16], [u8; 16], String, String, i32, Vec<[u8; 16]>, bool);
    let news: Vec<News> = sqlx::query_as(
        "WITH waiting AS (
             SELECT p.account_id, p.device_id, p.retry_at,
                 coalesce(b.requests, 0) + row_number() OVER (
                     PARTITION BY p.account_id ORDER BY p.retry_at, p.device_id) AS turn
             FROM sync_pushes p JOIN devices v USING (account_id, device_id)
             LEFT JOIN unnest($4::bytea[], $5::bigint[]) AS b (account_id, requests)
                 ON b.account_id = p.account_id
             WHERE p.retry_at <= $1 AND v.push_token IS NOT NULL
                 AND (p.urgent OR v.platform = 'macos' OR v.last_sync_push_at IS NULL
                     OR v.last_sync_push_at <= $1 - $2)),
         ready AS (
             SELECT p.account_id, p.device_id
             FROM waiting w JOIN sync_pushes p USING (account_id, device_id)
             WHERE w.turn <= $6 ORDER BY w.turn, w.retry_at LIMIT $3
             FOR UPDATE OF p SKIP LOCKED),
         taken AS (
             DELETE FROM sync_pushes p USING ready r
             WHERE p.account_id = r.account_id AND p.device_id = r.device_id
             RETURNING p.*)
         UPDATE devices v SET last_sync_push_at = $1 FROM taken t
         WHERE v.account_id = t.account_id AND v.device_id = t.device_id
         RETURNING t.account_id, t.device_id, v.push_token, v.push_environment, t.attempts,
             t.calendar_ids, t.google",
    )
    .bind(now)
    .bind(PHONE_NUDGE_INTERVAL_SECONDS)
    .bind(room as i64)
    .bind(busy)
    .bind(requests)
    .bind(BACKGROUND_AT_ONCE_PER_ACCOUNT)
    .fetch_all(pool)
    .await?;
    Ok(news
        .into_iter()
        .map(
            |(account, device, token, push_environment, attempts, calendars, google)| {
                BackgroundPush {
                    account: AccountId(account),
                    device: DeviceId(device),
                    token: Sensitive(token),
                    environment: environment(&push_environment),
                    attempts,
                    body: Background::Sync { calendars, google },
                }
            },
        )
        .collect())
}

async fn claim_dismissals(
    pool: &PgPool,
    now: i64,
    room: usize,
    (busy, requests): Busy,
) -> Result<Vec<BackgroundPush>, sqlx::Error> {
    if room == 0 {
        return Ok(Vec::new());
    }
    type Dismissals = (
        [u8; 16],
        [u8; 16],
        String,
        String,
        i32,
        Vec<[u8; 16]>,
        Vec<i64>,
    );
    let dismissals: Vec<Dismissals> = sqlx::query_as(
        "WITH waiting AS (
             SELECT p.push_id, coalesce(b.requests, 0) + row_number() OVER (
                 PARTITION BY p.account_id ORDER BY p.push_id) AS turn
             FROM dismiss_pushes p JOIN devices v USING (account_id, device_id)
             LEFT JOIN unnest($3::bytea[], $4::bigint[]) AS b (account_id, requests)
                 ON b.account_id = p.account_id
             WHERE p.retry_at <= $1 AND v.push_token IS NOT NULL),
         ready AS (
             SELECT p.push_id FROM waiting w JOIN dismiss_pushes p USING (push_id)
             WHERE w.turn <= $5
             ORDER BY w.turn, p.push_id LIMIT $2 FOR UPDATE OF p SKIP LOCKED)
         DELETE FROM dismiss_pushes p USING ready r, devices v
         WHERE p.push_id = r.push_id
             AND v.account_id = p.account_id AND v.device_id = p.device_id
             AND v.push_token IS NOT NULL
         RETURNING p.account_id, p.device_id, v.push_token, v.push_environment, p.attempts,
             p.alert_ids, p.send_ats",
    )
    .bind(now)
    .bind(room as i64)
    .bind(busy)
    .bind(requests)
    .bind(BACKGROUND_AT_ONCE_PER_ACCOUNT)
    .fetch_all(pool)
    .await?;
    Ok(dismissals
        .into_iter()
        .map(
            |(account, device, token, push_environment, attempts, alert_ids, send_ats)| {
                BackgroundPush {
                    account: AccountId(account),
                    device: DeviceId(device),
                    token: Sensitive(token),
                    environment: environment(&push_environment),
                    attempts,
                    body: Background::Dismiss {
                        alert_ids,
                        send_ats,
                    },
                }
            },
        )
        .collect())
}

async fn send_background(app: &App, background: BackgroundPush) {
    let device = ShortId(background.device);
    let (push, collapse_id, kind) = match &background.body {
        Background::Dismiss {
            alert_ids,
            send_ats,
        } => {
            let alerts = alert_ids
                .iter()
                .zip(send_ats)
                .map(|(id, send_at)| Dismissal {
                    alert_id: AlertId(*id),
                    send_at: *send_at,
                })
                .collect();
            (Push::dismiss(alerts), None, "dismiss")
        }
        Background::Sync { calendars, google } => {
            // Too many to list are sent as none, which means all of them.
            let listed = if calendars.len() > MAX_CALENDARS_PER_SYNC {
                Vec::new()
            } else {
                calendars.iter().map(|id| CalendarId(*id)).collect()
            };
            (Push::sync(listed, *google), Some("sync"), "sync")
        }
    };
    let now = app.now();
    let Ok(outgoing) = OutgoingPush::background(
        background.token.clone(),
        background.environment,
        collapse_id,
        now,
        &push,
    ) else {
        tracing::error!(%device, kind, "a background push is too large");
        return;
    };
    let wait = match app.pusher().push(outgoing).await {
        Ok(()) => {
            tracing::info!(%device, kind, "a background push was sent");
            return;
        }
        Err(error @ (PushError::Unregistered { .. } | PushError::BadToken)) => {
            drop_token(
                app.pool(),
                background.device,
                &background.token,
                background.environment,
                &error,
            )
            .await;
            return;
        }
        Err(PushError::Rejected { reason }) => {
            tracing::error!(%device, kind, %reason, "Apple refuses a background push for good");
            return;
        }
        Err(PushError::Unknown { reason }) => {
            tracing::warn!(%device, kind, %reason, "a background push may be lost");
            return;
        }
        Err(PushError::Misconfigured { reason }) => {
            tracing::error!(%reason, "Apple refuses the server's push key or its settings");
            backoff(FIRST_MISCONFIGURED_RETRY_SECONDS, background.attempts + 1)
        }
        Err(PushError::Temporary {
            reason,
            retry_after,
        }) => {
            tracing::warn!(%device, kind, %reason, "a background push will be tried again");
            backoff(FIRST_RETRY_SECONDS, background.attempts + 1)
                .max(retry_after.map_or(0, i64::from).min(60 * 60))
        }
    };
    if background.attempts + 1 < MAX_BACKGROUND_ATTEMPTS
        && let Err(error) = put_back(app.pool(), &background, now + wait).await
    {
        tracing::warn!(%error, "a background push is lost");
    }
}

/// Apple clearly refused it, so it can wait in the database again.
async fn put_back(
    pool: &PgPool,
    background: &BackgroundPush,
    retry_at: i64,
) -> Result<(), sqlx::Error> {
    let attempts = background.attempts + 1;
    let query = match &background.body {
        Background::Dismiss {
            alert_ids,
            send_ats,
        } => sqlx::query(
            "INSERT INTO dismiss_pushes
                 (account_id, device_id, retry_at, attempts, alert_ids, send_ats)
             SELECT account_id, device_id, $3, $4, $5, $6 FROM devices
             WHERE account_id = $1 AND device_id = $2",
        )
        .bind(background.account.0)
        .bind(background.device.0)
        .bind(retry_at)
        .bind(attempts)
        .bind(alert_ids)
        .bind(send_ats),
        // Urgent, because this push has waited its turn already. If newer news has come in, it
        // is merged with that.
        Background::Sync { calendars, google } => sqlx::query(
            "INSERT INTO sync_pushes
                 (account_id, device_id, retry_at, attempts, calendar_ids, google, urgent)
             SELECT account_id, device_id, $3, $4, $5, $6, true FROM devices
             WHERE account_id = $1 AND device_id = $2
             ON CONFLICT (account_id, device_id) DO UPDATE SET
                 calendar_ids = ARRAY(
                     SELECT DISTINCT unnest(sync_pushes.calendar_ids || EXCLUDED.calendar_ids)),
                 google = sync_pushes.google OR EXCLUDED.google,
                 urgent = true, attempts = EXCLUDED.attempts, retry_at = EXCLUDED.retry_at",
        )
        .bind(background.account.0)
        .bind(background.device.0)
        .bind(retry_at)
        .bind(attempts)
        .bind(calendars)
        .bind(google),
    };
    query.execute(pool).await?;
    Ok(())
}

#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::*;
    use crate::testing::TestDatabase;

    /// One account with an iPhone, and as many due alerts as asked for.
    async fn database(alerts: i32) -> TestDatabase {
        let database = TestDatabase::create().await;
        sqlx::raw_sql(
            "INSERT INTO accounts VALUES (decode(repeat('01', 16), 'hex'), 1, false, 1, '', '',
                 '', 0);
             INSERT INTO devices SELECT account_id, account_id, '', '', 'ios', 0, 'token',
                 'production', 0 FROM accounts;
             INSERT INTO alert_sets SELECT account_id, account_id, 1, 1 FROM accounts;",
        )
        .execute(&database.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO alerts
             SELECT account_id, calendar_id, decode(lpad(to_hex(n), 32, '0'), 'hex'), 1, 0,
                 10000, '' FROM alert_sets, generate_series(1, $1) n",
        )
        .bind(alerts)
        .execute(&database.pool)
        .await
        .unwrap();
        let mut connection = database.pool.acquire().await.unwrap();
        come_due(&mut connection, AccountId([1; 16]), 0, None)
            .await
            .unwrap();
        database
    }

    /// The gap that no test from outside can reach: claimed, but the request not yet begun.
    #[tokio::test]
    async fn whoever_stalls_after_claiming_does_not_send_what_is_no_longer_its_own() {
        let database = database(1).await;
        let pool = &database.pool;
        let mut slow = claim(pool, 0, 10, Busy::default()).await.unwrap();
        let slow = slow.pop().unwrap();
        assert!(
            claim(pool, LEASE_SECONDS - 1, 10, Busy::default())
                .await
                .unwrap()
                .is_empty()
        );
        // Its lease has run out, even though nobody has taken over.
        assert!(begin(pool, &slow, LEASE_SECONDS).await.unwrap().is_none());

        let mut next = claim(pool, LEASE_SECONDS, 10, Busy::default())
            .await
            .unwrap();
        let next = next.pop().unwrap();
        assert!(begin(pool, &slow, 1).await.unwrap().is_none());
        assert!(begin(pool, &next, LEASE_SECONDS).await.unwrap().is_some());

        sqlx::query("UPDATE deliveries SET state = 'dismissed'")
            .execute(pool)
            .await
            .unwrap();
        assert!(begin(pool, &next, LEASE_SECONDS).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn no_more_is_claimed_than_there_is_room_for() {
        let database = database(1000).await;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..3 {
            let claims = claim(&database.pool, 0, 5, Busy::default()).await.unwrap();
            assert_eq!(claims.len(), 5);
            seen.extend(claims.into_iter().map(|claimed| claimed.alert));
        }
        assert_eq!(seen.len(), 3 * 5);
    }

    #[tokio::test]
    async fn a_pile_of_alerts_comes_due_in_parts_until_none_is_left() {
        let database = database(0).await;
        sqlx::raw_sql(
            "INSERT INTO alerts
             SELECT account_id, calendar_id, decode(lpad(to_hex(n), 32, '0'), 'hex'), 1, 0,
                 10000, '' FROM alert_sets, generate_series(1, 5) n",
        )
        .execute(&database.pool)
        .await
        .unwrap();
        let mut connection = database.pool.acquire().await.unwrap();
        for expected in [2, 4, 5, 5] {
            come_due(&mut connection, AccountId([1; 16]), 0, Some(2))
                .await
                .unwrap();
            let due: i64 = sqlx::query_scalar("SELECT count(*) FROM deliveries")
                .fetch_one(&mut *connection)
                .await
                .unwrap();
            assert_eq!(due, expected);
        }
    }
}
