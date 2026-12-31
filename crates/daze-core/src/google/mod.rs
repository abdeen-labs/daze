//! Google Calendar provider.
//!
//! - [`arrivals`]: Events that come from another source or account.
//! - [`http`]: HTTP client and error mapping.
//! - [`auth`]: OAuth sign-in and access token management.
//! - [`event`]: Bidirectional conversion between Google event JSON and [`crate::model::Event`].
//! - [`edit`]: Field-level outbox edits and three-way rebase against server state.
//! - [`mirrored`]: Outbox writes and error handling for mirrored copies.
//! - [`queue`]: In-memory outbox queue and edit planning.
//! - [`sync`]: Outbox flushing and incremental/full event sync.
//! - [`calendars`]: Calendar list sync, creation, and ACL sharing.
//! - [`channels`]: Push notification watch channels.
//!
//! # Idempotency on retries
//!
//! A write may succeed on Google even if the connection drops or the app exits before the
//! response is persisted. Re-sending the queued entry must therefore be safe:
//!
//! - **Insert**: uses a pre-generated client event ID stored before the first attempt; HTTP
//!   409 (duplicate) is treated as already created and fetched back.
//! - **Patch**: sends `If-Match` with the expected ETag; HTTP 412 triggers a fetch and
//!   field-level rebase, which completes cleanly if our values are already applied.
//! - **Delete**: HTTP 404/410 is treated as already deleted.
//! - **Move**: on error, checks whether the event already exists in the destination calendar.
//! - **Google Meet**: uses a persisted `requestId`, which Google deduplicates.

mod arrivals;
pub mod auth;
pub mod calendars;
pub mod channels;
pub mod edit;
pub mod event;
pub mod http;
mod mirrored;
mod queue;
mod sync;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::{SignedDuration, Timestamp};
use reqwest::{Method, Url};
use serde_json::Value;
use tokio::task::block_in_place;

use crate::engine::Clock;
use crate::error::{Error, Result};
use crate::model::{
    AccessRole, Account, AccountId, Calendar, Capabilities, EventId, RsvpStatus, SourceKind,
};
use crate::moving::Arrival;
use crate::platform::SecretStore;
use crate::provider::{
    BoxFuture, CalendarProvider, Everything, Located, Refreshed, SaveRequest, WriteContext, stored,
};
use crate::recur::EditScope;
use crate::store::Store;

use auth::Auth;
use event::Palette;
use http::{ApiError, ApiResult, Body, Endpoints, Http};

pub(crate) use arrivals::Delivery;
pub use queue::{Conflict, ConflictField, Problem, ProblemKind};

/// Polling interval for calendar events (chosen for battery life, well below Google's 600 req/min quota).
const POLL_EVERY: SignedDuration = SignedDuration::from_mins(5);
const LIST_EVERY: SignedDuration = SignedDuration::from_mins(30);
/// Incremental calendarList sync misses owner-only metadata changes (like calendar renames),
/// so perform a full list sync periodically.
const FULL_LIST_EVERY: SignedDuration = SignedDuration::from_hours(24);

const PALETTE: &str = "google_event_colors";
/// Incremental sync cursor for a calendar's events.
const SYNC_TOKEN: &str = "google_sync_token";

pub struct GoogleProvider {
    http: Arc<Http>,
    pub auth: Auth,
    store: Arc<Store>,
    clock: Clock,
    /// Held while stored rows are read, changed and written. The engine holds it around every
    /// edit, so the methods of [`CalendarProvider`] that edit don't take it themselves.
    editing: Arc<Mutex<()>>,
    /// Everything that talks to Google about one account's events takes turns.
    turns: Mutex<HashMap<AccountId, Arc<tokio::sync::Mutex<()>>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Returns true if `every` (with ±25% deterministic jitter) has elapsed since `last`.
/// Jitter avoids synchronized polling spikes per Google quota guidance:
/// https://developers.google.com/workspace/calendar/api/guides/quota
fn passed(last: Option<Timestamp>, every: SignedDuration, id: &str, now: Timestamp) -> bool {
    let Some(last) = last.filter(|last| *last <= now) else {
        return true;
    };
    // Deterministic per (id, last) so repeated checks don't re-roll an early trigger.
    let seed = id.bytes().fold(last.as_second() as u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let percent = 75 + (seed >> 32) % 51;
    let wait = every.as_secs() * percent as i64 / 100;
    last.duration_until(now) >= SignedDuration::from_secs(wait)
}

impl GoogleProvider {
    pub fn new(
        store: Arc<Store>,
        secrets: Arc<dyn SecretStore>,
        clock: Clock,
        endpoints: Endpoints,
        editing: Arc<Mutex<()>>,
    ) -> Self {
        let http = Arc::new(Http::new(endpoints));
        Self {
            auth: Auth::new(http.clone(), store.clone(), secrets, clock.clone()),
            http,
            store,
            clock,
            editing,
            turns: Mutex::default(),
        }
    }

    /// A request to the Calendar API. An access token that Google refuses is replaced once.
    async fn call(
        &self,
        account: &AccountId,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        etag: Option<&str>,
        body: Option<&Value>,
    ) -> ApiResult<Value> {
        let mut url = Url::parse(&self.http.endpoints.api).map_err(|_| ApiError::Unexpected)?;
        url.path_segments_mut()
            .map_err(|()| ApiError::Unexpected)?
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        for attempt in 0..2 {
            let token = self.auth.access_token(account).await?;
            let body = body.map_or(Body::None, Body::Json);
            let answer = self
                .http
                .send(method.clone(), url.clone(), Some(&token), etag, body)
                .await?;
            if answer.status != 401 {
                return answer.into_result();
            }
            self.auth.forget_access_token(account, &token).await;
            if attempt == 1 {
                self.auth.reject(account)?;
            }
        }
        Err(ApiError::SignIn)
    }

    fn turn(&self, account: &AccountId) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.turns)
            .entry(account.clone())
            .or_default()
            .clone()
    }

    pub(crate) fn palette(&self) -> Result<Palette> {
        Ok(self.store.setting(PALETTE)?.unwrap_or_default())
    }

    /// The colors a single event can have. The nearest is used for any other.
    pub fn event_colors(&self) -> Result<Vec<String>> {
        let palette = self.palette()?;
        let mut colors: Vec<(u32, String)> = palette
            .into_iter()
            .map(|(id, color)| (id.parse().unwrap_or(u32::MAX), color))
            .collect();
        colors.sort();
        Ok(colors.into_iter().map(|(_, color)| color).collect())
    }

    fn calendars_of(&self, account: &AccountId) -> Result<Vec<Calendar>> {
        let mut calendars = self.store.calendars()?;
        calendars.retain(|calendar| calendar.account_id.as_ref() == Some(account));
        Ok(calendars)
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        let mut accounts = self.store.accounts()?;
        accounts.retain(|account| account.source == SourceKind::Google);
        Ok(accounts)
    }

    /// Forgets an account and everything stored for it, unsent edits included. With `revoke`,
    /// Google first withdraws all of the account's sign-ins to Daze, on every device; if that
    /// fails, nothing is removed.
    pub async fn sign_out(&self, account: &AccountId, revoke: bool) -> Result<()> {
        if self.store.account(account)?.is_none() {
            return Err(Error::NotFound(format!("account {account}")));
        }
        if revoke {
            self.auth.revoke(account).await?;
        }
        let turn = self.turn(account);
        let _turn = turn.lock().await;
        // The login goes first: if that fails there is still an account to sign out of, and
        // a token is never left behind with nothing pointing at it.
        self.auth.forget(account).await?;
        block_in_place(|| {
            let _editing = lock(&self.editing);
            self.store.delete_account(account).map(|_| ())
        })?;
        lock(&self.turns).remove(account);
        Ok(())
    }

    /// Whether [`GoogleProvider::sync_account`] has something to do.
    pub fn account_is_due(&self, account: &Account, now: Timestamp) -> Result<bool> {
        if account.needs_sign_in {
            return Ok(false);
        }
        Ok(
            passed(account.listed_at, LIST_EVERY, account.id.as_str(), now)
                || self.has_sendable(&account.id, now)?,
        )
    }

    /// Sends unsent edits, and reads the calendar list if it is time to or `force` is set. What
    /// changed is returned even if a part of it failed.
    pub async fn sync_account(&self, id: &AccountId, force: bool) -> (Refreshed, Result<()>) {
        let turn = self.turn(id);
        let _turn = turn.lock().await;
        let (mut refreshed, error) = self.push(id, force).await;
        if let Some(error) = error {
            return (refreshed, Err(error.into()));
        }
        let account = match self.store.account(id) {
            Ok(Some(account)) => account,
            Ok(None) => {
                let error = Error::NotFound(format!("account {id}"));
                return (refreshed, Err(error));
            }
            Err(error) => return (refreshed, Err(error)),
        };
        let now = (self.clock)();
        if force || passed(account.listed_at, LIST_EVERY, id.as_str(), now) {
            match self.sync_list(&account).await {
                Ok(changed) => refreshed.calendar |= changed,
                Err(error) => return (refreshed, Err(error)),
            }
        }
        (refreshed, Ok(()))
    }

    /// Sends unsent edits only, for right after one was made.
    pub async fn send(&self, id: &AccountId) -> (Refreshed, Result<()>) {
        let turn = self.turn(id);
        let _turn = turn.lock().await;
        let (refreshed, error) = self.push(id, false).await;
        (refreshed, error.map_or(Ok(()), |error| Err(error.into())))
    }

    /// Replies to an invitation. With [`EditScope::AllEvents`], also updates detached
    /// occurrences of the series.
    pub fn reply(
        &self,
        calendar: &Calendar,
        located: &Located,
        scope: EditScope,
        rsvp: RsvpStatus,
        comment: Option<&str>,
        context: WriteContext<'_>,
    ) -> Result<EventId> {
        queue::reply(self, calendar, located, scope, rsvp, comment, context)
    }
}

/// What the user may do with a calendar.
fn capabilities(calendar: &Calendar) -> Capabilities {
    let all = Capabilities::for_source(SourceKind::Google);
    let Some(google) = &calendar.google else {
        return all;
    };
    let writes = google.role >= AccessRole::WriterWithoutPrivate;
    Capabilities {
        edit_events: writes,
        // Everyone can choose what a calendar is called and which color it has for them.
        edit_calendar: true,
        delete_calendar: !google.primary,
        guests: writes,
        conference: writes && google.meet,
        attachments: writes,
        visibility: writes,
        availability: writes,
        // "Focus time, out of office and working location events can only be created on
        // primary calendars."
        event_types: writes && google.primary,
        event_colors: writes,
        sharing: google.role == AccessRole::Owner,
    }
}

impl CalendarProvider for GoogleProvider {
    fn source(&self) -> SourceKind {
        SourceKind::Google
    }

    fn capabilities(&self, calendar: &Calendar) -> Capabilities {
        capabilities(calendar)
    }

    fn save(&self, request: &SaveRequest<'_>) -> Result<EventId> {
        queue::save(self, request)
    }

    fn delete(
        &self,
        calendar: &Calendar,
        target: &Located,
        scope: EditScope,
        context: &WriteContext<'_>,
    ) -> Result<()> {
        queue::delete(self, calendar, target, scope, context)
    }

    fn everything(
        &self,
        calendar: &Calendar,
        _fully: bool,
        context: &WriteContext<'_>,
    ) -> Result<Everything> {
        stored::everything(&self.store, &calendar.id, context.device_zone)
    }

    fn adopt(
        &self,
        calendar: &Calendar,
        arrival: &Arrival,
        context: &WriteContext<'_>,
    ) -> Result<EventId> {
        arrivals::adopt(self, calendar, arrival, context)
    }

    fn remove_calendar(&self, calendar: &Calendar) -> Result<()> {
        queue::remove_calendar(self, calendar)
    }

    fn is_due(&self, calendar: &Calendar, now: Timestamp) -> bool {
        let Some(google) = &calendar.google else {
            return false;
        };
        if google.hidden || google.removing {
            return false;
        }
        let account = calendar.account_id.as_ref();
        let signed_in = account
            .and_then(|id| self.store.account(id).ok().flatten())
            .is_some_and(|account| !account.needs_sign_in);
        signed_in && passed(google.synced_at, POLL_EVERY, calendar.id.as_str(), now)
    }

    fn refresh<'a>(
        &'a self,
        calendar: &'a Calendar,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Refreshed>> {
        Box::pin(self.refresh_calendar(calendar, now))
    }
}
