//! Outbox flushing and incremental/full Google Calendar event sync.
//!
//! No database editing lock is held across network calls. Local state is re-read afterward so
//! concurrent user edits are preserved.
//!
//! https://developers.google.com/workspace/calendar/api/guides/sync

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::task::block_in_place;

use super::edit::{Entry, Op};
use super::event::{self, is_cancelled, series_of};
use super::http::{ApiError, ApiResult};
use super::queue::Queue;
use super::{GoogleProvider, SYNC_TOKEN, lock};
use crate::error::{Error, Result};
use crate::model::{AccessRole, AccountId, Calendar, CalendarId, Event, EventId};
use crate::provider::Refreshed;
use crate::store::{EditState, MirrorNote, OutboxId};

/// "The maximum number of events returned on one result page … can never be larger than 2500."
const EVENTS_PER_PAGE: &str = "2500";
/// How often one edit is fitted onto a newer version before it waits like after a failure.
const MOST_ROUNDS: usize = 5;

/// What happened to an edit that was sent.
enum Sent {
    /// It is done, and this is the event now.
    Done(Value),
    /// Google has another version, which the edit has to be fitted onto first.
    Newer(Value),
    /// Google calls the occurrence something else.
    Named(String),
    /// About a calendar rather than an event.
    Calendar,
}

/// Exponential backoff with jitter (1s–64s per Google guidelines, then 15m for persistent errors).
/// https://developers.google.com/workspace/calendar/api/guides/quota
fn backoff(attempts: u32, asked: Option<Duration>) -> SignedDuration {
    let mut random = [0; 2];
    // Without randomness the wait is only less spread out.
    let _ = getrandom::fill(&mut random);
    let jitter = i64::from(u16::from_le_bytes(random)) % 1_001;
    let seconds = match attempts {
        0..=6 => 1 << attempts,
        7..=10 => 64,
        _ => 15 * 60,
    };
    let asked = asked.map_or(0, |wait| wait.as_secs().min(24 * 60 * 60) as i64);
    SignedDuration::from_millis(seconds.max(asked) * 1_000 + jitter)
}

fn remote(calendar: &Calendar) -> &str {
    calendar.remote_id.as_deref().unwrap_or_default()
}

impl GoogleProvider {
    /// Sends everything that can be sent. Returns what changed, and the problem that stopped
    /// it, if one did. The caller holds the account's turn.
    pub(super) async fn push(
        &self,
        account: &AccountId,
        force: bool,
    ) -> (Refreshed, Option<ApiError>) {
        let mut refreshed = Refreshed::default();
        let mut tried: HashSet<OutboxId> = HashSet::new();
        loop {
            let next = block_in_place(|| self.start_next(account, force, &tried));
            let (entry, calendar) = match next {
                Ok(Some(next)) => next,
                Ok(None) => return (refreshed, None),
                Err(error) => return (refreshed, Some(error.into())),
            };
            let id = entry.row.id;
            match self
                .carry_out(account, entry, &calendar, &mut refreshed)
                .await
            {
                Ok(()) => {}
                Err(error) => {
                    tried.insert(id);
                    let stops = !matches!(
                        error,
                        ApiError::Server
                            | ApiError::Unexpected
                            | ApiError::Refused
                            | ApiError::Invalid
                            | ApiError::Missing
                            | ApiError::Duplicate
                            | ApiError::Changed
                    );
                    let noted = block_in_place(|| self.note_failure(id, &error));
                    refreshed.calendar = true;
                    if let Err(error) = noted {
                        return (refreshed, Some(error.into()));
                    }
                    // Without a connection or a login, or over a limit, the others would fail
                    // the same way.
                    if stops {
                        return (refreshed, Some(error));
                    }
                }
            }
        }
    }

    /// Marks the next entry as being sent. If the app stops now, the mark says that the entry
    /// may have arrived.
    fn start_next(
        &self,
        account: &AccountId,
        force: bool,
        tried: &HashSet<OutboxId>,
    ) -> Result<Option<(Entry, Calendar)>> {
        let _editing = lock(&self.editing);
        let mut queue = Queue::load(self)?;
        // One that failed in this round has a time to retry, which `force` would ignore.
        let force = force && tried.is_empty();
        let Some(id) = queue
            .next(account, (self.clock)(), force)
            .map(|entry| entry.row.id)
            .filter(|id| !tried.contains(id))
        else {
            return Ok(None);
        };
        let Some(entry) = queue.entries.iter_mut().find(|entry| entry.row.id == id) else {
            return Ok(None);
        };
        entry.row.state = EditState::Sending;
        entry.row.attempts += 1;
        let entry = entry.clone();
        let calendar = queue.calendar(&entry.row.calendar_id)?.clone();
        queue.commit(self)?;
        Ok(Some((entry, calendar)))
    }

    fn note_failure(&self, id: OutboxId, error: &ApiError) -> Result<()> {
        let _editing = lock(&self.editing);
        let mut queue = Queue::load(self)?;
        let Some(entry) = queue.entries.iter_mut().find(|entry| entry.row.id == id) else {
            return Ok(());
        };
        let row = &mut entry.row;
        row.last_error = Some(error.sentence().to_string());
        row.state = EditState::Queued;
        if error.is_temporary() {
            let asked = match error {
                ApiError::Busy(asked) => *asked,
                _ => None,
            };
            // A connection can be back at any time, and asking for one costs Google nothing.
            let most = if matches!(error, ApiError::Offline(_)) {
                6
            } else {
                u32::MAX
            };
            let wait = backoff(row.attempts.saturating_sub(1).min(most), asked);
            row.retry_at = (self.clock)().checked_add(wait).ok();
        } else if !matches!(
            error,
            ApiError::SignIn | ApiError::Client | ApiError::Local(_)
        ) {
            if matches!(entry.edit.op, Op::RemoveCalendar) {
                return self.bring_back(queue, id, error);
            }
            if let Some(mark) = entry.edit.mirror.clone() {
                log::warn!("mirrored event rejected: {}", error.sentence());
                return self.give_up_copy(queue, id, mark, error);
            }
            entry.row.state = EditState::Failed;
        } else {
            // Google didn't look at it, so it wasn't an attempt.
            row.attempts = row.attempts.saturating_sub(1);
        }
        log::warn!("unsent edit {} failed: {}", id.0, error.sentence());
        queue.commit(self)
    }

    /// Restores a calendar that Google refused to delete; clears its sync cursor so its
    /// events are re-fetched.
    fn bring_back(&self, mut queue: Queue, id: OutboxId, error: &ApiError) -> Result<()> {
        let entry = queue.entries.iter().position(|entry| entry.row.id == id);
        if let Some(at) = entry {
            let entry = queue.entries.remove(at);
            let mut calendar = queue.calendar(&entry.row.calendar_id)?.clone();
            if let Some(google) = &mut calendar.google {
                google.removing = false;
                google.synced_at = None;
                google.last_error = Some(error.sentence().to_string());
            }
            queue.batch.calendars.push(calendar);
        }
        queue.commit(self)
    }

    /// Sends one entry, as often as it takes to fit it onto what Google has.
    async fn carry_out(
        &self,
        account: &AccountId,
        mut entry: Entry,
        calendar: &Calendar,
        refreshed: &mut Refreshed,
    ) -> ApiResult<()> {
        for _ in 0..MOST_ROUNDS {
            let sent = self.send_entry(account, &entry, calendar).await?;
            let next = block_in_place(|| self.record(&entry, sent, refreshed))?;
            match next {
                Some(next) => entry = next,
                None => return Ok(()),
            }
        }
        Err(ApiError::Server)
    }

    async fn send_entry(
        &self,
        account: &AccountId,
        entry: &Entry,
        calendar: &Calendar,
    ) -> ApiResult<Sent> {
        let edit = &entry.edit;
        let id = edit.google_id.as_str();
        let at = remote(calendar);
        let updates = if edit.notify { "all" } else { "none" };
        let query = [
            ("conferenceDataVersion", "1"),
            ("supportsAttachments", "true"),
            ("sendUpdates", updates),
        ];
        let events = ["calendars", at, "events"];
        let event = ["calendars", at, "events", id];
        match &edit.op {
            Op::Insert { body } => {
                let inserted = self
                    .call(account, Method::POST, &events, &query, None, Some(body))
                    .await;
                match inserted {
                    Ok(resource) => Ok(Sent::Done(resource)),
                    // Another device created the same copy, or an event with this ID was previously deleted.
                    Err(ApiError::Duplicate) if edit.mirror.is_some() => {
                        match self.fetch(account, at, id).await {
                            Ok(resource) => Ok(Sent::Newer(resource)),
                            Err(ApiError::Missing) => Ok(Sent::Newer(cancelled(id))),
                            Err(error) => Err(error),
                        }
                    }
                    // The ID is random and was stored first, so this is the same event,
                    // from an attempt whose answer was lost.
                    Err(ApiError::Duplicate) => self.fetch(account, at, id).await.map(Sent::Done),
                    Err(error) => Err(error),
                }
            }
            Op::Patch { changes, .. } => {
                let Some(etag) = &edit.etag else {
                    return self.look_up(account, at, entry).await;
                };
                let server = edit.server.clone().unwrap_or(Value::Null);
                let body = super::edit::body(changes, &server);
                let patched = self
                    .call(
                        account,
                        Method::PATCH,
                        &event,
                        &query,
                        Some(etag),
                        Some(&body),
                    )
                    .await;
                match patched {
                    Ok(resource) => Ok(Sent::Done(resource)),
                    Err(ApiError::Changed | ApiError::Missing) => {
                        self.look_up(account, at, entry).await
                    }
                    Err(error) => Err(error),
                }
            }
            Op::Delete => {
                let query = [("sendUpdates", updates)];
                let deleted = self
                    .call(account, Method::DELETE, &event, &query, None, None)
                    .await;
                match deleted {
                    Ok(_) | Err(ApiError::Missing) => Ok(Sent::Done(cancelled(id))),
                    Err(error) => Err(error),
                }
            }
            Op::Move { from } => {
                let from = self
                    .store
                    .calendar(from)?
                    .map(|from| remote(&from).to_string());
                let Some(from) = from else {
                    return self.fetch(account, at, id).await.map(Sent::Done);
                };
                let path = ["calendars", &from, "events", id, "move"];
                let query = [("destination", at), ("sendUpdates", updates)];
                let moved = self
                    .call(account, Method::POST, &path, &query, None, None)
                    .await;
                match moved {
                    Ok(resource) => Ok(Sent::Done(resource)),
                    Err(error) if error.is_temporary() || matches!(error, ApiError::SignIn) => {
                        Err(error)
                    }
                    // Perhaps it arrived before. Then the event is there already.
                    Err(error) => match self.fetch(account, at, id).await {
                        Ok(resource) if !is_cancelled(&resource) => Ok(Sent::Done(resource)),
                        _ => Err(error),
                    },
                }
            }
            Op::Calendar { .. } | Op::RemoveCalendar => {
                self.send_calendar(account, &edit.op, calendar).await?;
                Ok(Sent::Calendar)
            }
        }
    }

    async fn fetch(&self, account: &AccountId, calendar: &str, id: &str) -> ApiResult<Value> {
        let path = ["calendars", calendar, "events", id];
        self.call(account, Method::GET, &path, &[], None, None)
            .await
    }

    /// Reads the event an edit is for, and says so if it is gone.
    async fn look_up(&self, account: &AccountId, calendar: &str, entry: &Entry) -> ApiResult<Sent> {
        let id = &entry.edit.google_id;
        match self.fetch(account, calendar, id).await {
            Ok(resource) => return Ok(Sent::Newer(resource)),
            Err(ApiError::Missing) => {}
            Err(error) => return Err(error),
        }
        // Daze guesses the ID of an occurrence. The documented way to it is its time.
        // https://developers.google.com/workspace/calendar/api/v3/reference/events/instances
        if let (Some(series), Some(server)) = (&entry.edit.series, &entry.edit.server)
            && let Some(key) = event::read_key(&server["originalStartTime"])
            && let Some(found) = self.find_instance(account, calendar, series, &key).await?
        {
            return Ok(Sent::Named(found));
        }
        Ok(Sent::Newer(cancelled(id)))
    }

    async fn find_instance(
        &self,
        account: &AccountId,
        calendar: &str,
        series: &str,
        key: &crate::model::OccurrenceKey,
    ) -> ApiResult<Option<String>> {
        let path = ["calendars", calendar, "events", series, "instances"];
        let mut page: Option<String> = None;
        loop {
            let mut query = vec![("showDeleted", "true"), ("maxResults", EVENTS_PER_PAGE)];
            if let Some(page) = &page {
                query.push(("pageToken", page));
            }
            let answer = self
                .call(account, Method::GET, &path, &query, None, None)
                .await;
            let answer = match answer {
                Err(ApiError::Missing) => return Ok(None),
                answer => answer?,
            };
            let items = answer["items"].as_array().into_iter().flatten();
            for item in items {
                if event::read_key(&item["originalStartTime"]).as_ref() == Some(key) {
                    return Ok(event::text(&item["id"]));
                }
            }
            page = event::text(&answer["nextPageToken"]);
            if page.is_none() {
                return Ok(None);
            }
        }
    }

    /// Stores what came of sending an entry. Returns the entry if it has to be sent again.
    fn record(
        &self,
        entry: &Entry,
        sent: Sent,
        refreshed: &mut Refreshed,
    ) -> Result<Option<Entry>> {
        let _editing = lock(&self.editing);
        let mut queue = Queue::load(self)?;
        let id = entry.row.id;
        let Some(at) = queue.entries.iter().position(|one| one.row.id == id) else {
            // The calendar or the account was removed in the meantime.
            return Ok(None);
        };
        let key = entry.row.event_key.clone();
        let google_id = entry.edit.google_id.clone();
        let (server, is_done) = match sent {
            Sent::Calendar => {
                queue.entries.remove(at);
                if matches!(entry.edit.op, Op::RemoveCalendar) {
                    let calendar = entry.row.calendar_id.clone();
                    queue.batch.remove_calendars.push(calendar);
                }
                refreshed.calendar = true;
                queue.commit(self)?;
                return Ok(None);
            }
            Sent::Named(name) => {
                self.rename(&mut queue, entry, &name)?;
                let renamed = queue.entries.iter().find(|one| one.row.id == id).cloned();
                queue.commit(self)?;
                return Ok(renamed);
            }
            Sent::Done(server) => (server, true),
            Sent::Newer(server) => (server, false),
        };
        if let (Op::Insert { .. }, Some(mark), false) =
            (&entry.edit.op, &entry.edit.mirror, is_done)
        {
            let note = MirrorNote::Adopted(mark.clone());
            queue.batch.mirrored.push(note);
        }
        let mut chain = queue.take_chain(&key, &google_id);
        if is_done {
            chain.entries.retain(|one| one.row.id != id);
        }
        let calendar = entry.row.calendar_id.clone();
        chain.rebase(&server, &queue.reader(&calendar)?);
        let again = chain
            .entries
            .iter()
            .find(|one| one.row.id == id && one.row.state != EditState::Conflict)
            .cloned();
        let resource = if chain.entries.is_empty() {
            Some(server.clone())
        } else if is_cancelled(&server) && is_done {
            None
        } else {
            chain.outcome()
        };
        // An edit whose event is gone shows the user's version until they decide.
        let keeps_row = is_cancelled(&server) && !chain.entries.is_empty() && !is_done;
        queue.put_chain(chain);
        let home = queue.home(&key, entry.edit.series_id(), &calendar);
        if !keeps_row {
            queue.write_row(self, &home, resource.as_ref(), &google_id)?;
        }
        refreshed.events = true;
        refreshed.calendar = true;
        queue.commit(self)?;
        Ok(again)
    }

    fn rename(&self, queue: &mut Queue, entry: &Entry, name: &str) -> Result<()> {
        let (key, old) = (&entry.row.event_key, &entry.edit.google_id);
        let calendar = &entry.row.calendar_id;
        let home = queue.home(key, entry.edit.series_id(), calendar);
        let mut chain = queue.take_chain(key, old);
        for one in &mut chain.entries {
            one.edit.google_id = name.to_string();
            if let Some(server) = &mut one.edit.server {
                server["id"] = json!(name);
            }
        }
        queue.put_chain(chain);
        let id = EventId::for_provider(&home, old);
        if let Some(mut row) = self.store.event(&id)? {
            queue.delete(&home, id.clone());
            row.id = EventId::for_provider(&home, name);
            row.remote_id = Some(name.to_string());
            queue.batch.renamed.push((id, row.id.clone()));
            queue.upsert(row);
        }
        Ok(())
    }

    // ----- Reading ---------------------------------------------------------------------------

    pub(super) async fn refresh_calendar(
        &self,
        calendar: &Calendar,
        now: Timestamp,
    ) -> Result<Refreshed> {
        let account = calendar
            .account_id
            .clone()
            .ok_or_else(|| Error::InvalidData("this calendar has no account".to_string()))?;
        let turn = self.turn(&account);
        let _turn = turn.lock().await;
        let (mut refreshed, stopped) = self.push(&account, false).await;
        // The entries that were sent may have removed it.
        let Some(calendar) = self.store.calendar(&calendar.id)? else {
            return Ok(refreshed);
        };
        let result = match stopped {
            Some(error) => Err(error),
            None => self.pull(&account, &calendar).await,
        };
        let problem = result
            .as_ref()
            .err()
            .map(|error| error.sentence().to_string());
        let noted = self.store.update_calendar(&calendar.id, |calendar| {
            if let Some(google) = &mut calendar.google {
                if problem.is_none() {
                    google.synced_at = Some(now);
                }
                google.last_error = problem;
            }
        });
        let pulled = result.map_err(Error::from)?;
        noted?;
        refreshed.calendar = true;
        refreshed.events |= pulled.events;
        refreshed.moved.extend(pulled.moved);
        Ok(refreshed)
    }

    async fn pull(&self, account: &AccountId, calendar: &Calendar) -> ApiResult<Refreshed> {
        let token: Option<String> = self.store.calendar_setting(&calendar.id, SYNC_TOKEN)?;
        let read = self.read_events(account, calendar, token.as_deref()).await;
        let (resources, next, full) = match read {
            Ok((resources, next)) => (resources, next, token.is_none()),
            // "The client should clear its storage and perform a full synchronization."
            Err(ApiError::FullSyncRequired) => {
                let (resources, next) = self.read_events(account, calendar, None).await?;
                (resources, next, true)
            }
            Err(error) => return Err(error),
        };
        Ok(block_in_place(|| {
            self.take_in(&calendar.id, &resources, next, full)
        })?)
    }

    /// Every page. What came before a failure is dropped, since only the last page has the
    /// token that says it is all there.
    async fn read_events(
        &self,
        account: &AccountId,
        calendar: &Calendar,
        token: Option<&str>,
    ) -> ApiResult<(Vec<Value>, Option<String>)> {
        let path = ["calendars", remote(calendar), "events"];
        let mut resources = Vec::new();
        let mut page: Option<String> = None;
        loop {
            // The parameters have to be the same each time, apart from the two tokens.
            let mut query = vec![("maxResults", EVENTS_PER_PAGE)];
            query.extend(token.map(|token| ("syncToken", token)));
            query.extend(page.as_deref().map(|page| ("pageToken", page)));
            let mut answer = self
                .call(account, Method::GET, &path, &query, None, None)
                .await?;
            if let Value::Array(items) = answer["items"].take() {
                resources.extend(items);
            }
            page = event::text(&answer["nextPageToken"]);
            if page.is_none() {
                return Ok((resources, event::text(&answer["nextSyncToken"])));
            }
        }
    }

    /// Stores what a sync brought, together with where the next one goes on from.
    fn take_in(
        &self,
        id: &CalendarId,
        resources: &[Value],
        token: Option<String>,
        full: bool,
    ) -> Result<Refreshed> {
        let _editing = lock(&self.editing);
        let mut queue = Queue::load(self)?;
        let mut latest: HashMap<&str, &Value> = HashMap::new();
        let mut order: Vec<&str> = Vec::new();
        for resource in resources {
            if let Some(google_id) = resource["id"].as_str()
                && latest.insert(google_id, resource).is_none()
            {
                order.push(google_id);
            }
        }
        let mut moved = Vec::new();
        for google_id in &order {
            let resource = latest[google_id];
            self.take_in_event(&mut queue, id, google_id, resource, &mut moved)?;
        }
        if full {
            self.keep_unsent(&mut queue, id, &latest)?;
        }
        let setting = token.map(|token| json!(token));
        let setting = (id.clone(), SYNC_TOKEN.to_string(), setting);
        queue.batch.settings.push(setting);
        let before = self.store.change_count()?;
        queue.commit(self)?;
        Ok(Refreshed {
            calendar: true,
            // The token is new each time, so a sync without events doesn't count.
            events: !order.is_empty() || (full && self.store.change_count()? != before),
            moved,
        })
    }

    fn take_in_event(
        &self,
        queue: &mut Queue,
        id: &CalendarId,
        google_id: &str,
        resource: &Value,
        moved: &mut Vec<EventId>,
    ) -> Result<()> {
        let series = series_of(resource).unwrap_or(google_id);
        let key = queue.key_of(id, google_id);
        let (home, outcome) = match &key {
            // Its series can be on its way to another calendar.
            None => match queue.key_of(id, series) {
                Some(key) => (queue.home(&key, series, id), Some(resource.clone())),
                None => (id.clone(), Some(resource.clone())),
            },
            Some(key) => {
                let mut chain = queue.take_chain(key, google_id);
                if let Some(Op::Move { from }) = chain.entries.first().map(|one| &one.edit.op) {
                    if from != id {
                        // It is in the calendar it was to move to: the move arrived.
                        chain.entries.remove(0);
                    } else if is_cancelled(resource) {
                        // Either the move arrived or the event was deleted. Sending the move
                        // again will tell.
                        queue.put_chain(chain);
                        return Ok(());
                    }
                }
                chain.rebase(resource, &queue.reader(id)?);
                let waits = is_cancelled(resource)
                    && chain
                        .entries
                        .first()
                        .is_some_and(|one| one.row.state == EditState::Conflict);
                let outcome = if chain.entries.is_empty() {
                    Some(resource.clone())
                } else {
                    chain.outcome()
                };
                queue.put_chain(chain);
                if waits {
                    // The user's version stays until they decide.
                    return Ok(());
                }
                (queue.home(key, series, id), outcome)
            }
        };
        let row_id = EventId::for_provider(&home, google_id);
        let previous = self.store.event(&row_id)?;
        let row = queue.write_row(self, &home, outcome.as_ref(), google_id)?;
        let Some(row) = row else {
            return Ok(());
        };
        if row.is_override() && previous.is_some_and(|old| old.time != row.time) {
            moved.push(row.id.clone());
        }
        // An event that stopped repeating has no occurrences to be different.
        if !row.is_override() && !row.is_series() {
            for left in self.store.overrides(&home, &row.id)? {
                queue.delete(&home, left.id);
            }
        }
        Ok(())
    }

    /// Makes the rows of a full sync the calendar's whole contents, apart from what is only
    /// here because it wasn't sent yet.
    fn keep_unsent(
        &self,
        queue: &mut Queue,
        id: &CalendarId,
        listed: &HashMap<&str, &Value>,
    ) -> Result<()> {
        let mut rows: HashMap<EventId, Event> = HashMap::new();
        if let Some(at) = queue.batch.changes.iter().position(|(one, _)| one == id) {
            let (_, changes) = queue.batch.changes.remove(at);
            rows.extend(changes.upsert.into_iter().map(|row| (row.id.clone(), row)));
        }
        let mut waiting: Vec<(String, String)> = Vec::new();
        for entry in &queue.entries {
            let pair = (entry.row.event_key.clone(), entry.edit.google_id.clone());
            if !entry.edit.is_calendar() && !waiting.contains(&pair) {
                waiting.push(pair);
            }
        }
        for (key, google_id) in waiting {
            let mut chain = queue.take_chain(&key, &google_id);
            let first = &chain.entries[0];
            let series = first.edit.series_id().to_string();
            let is_event = first.edit.series.is_none();
            let (at, arrives) = match &first.edit.op {
                Op::Move { from } => (from.clone(), first.row.calendar_id == *id),
                _ => (first.row.calendar_id.clone(), false),
            };
            let was_there = !matches!(first.edit.op, Op::Insert { .. } | Op::Move { .. });
            if at == *id && is_event && was_there && !listed.contains_key(google_id.as_str()) {
                chain.rebase(&cancelled(&google_id), &queue.reader(id)?);
            }
            let outcome = chain.outcome();
            queue.put_chain(chain);
            if queue.home(&key, &series, &at) != *id {
                continue;
            }
            let row_id = EventId::for_provider(id, &google_id);
            if arrives {
                for row in self.store.overrides(id, &row_id)? {
                    rows.entry(row.id.clone()).or_insert(row);
                }
            }
            if outcome.is_some()
                && !rows.contains_key(&row_id)
                && let Some(row) = self.store.event(&row_id)?
            {
                rows.insert(row_id, row);
            }
        }
        queue.batch.replace = Some((id.clone(), rows.into_values().collect()));
        Ok(())
    }

    // ----- Calendars -------------------------------------------------------------------------

    async fn send_calendar(
        &self,
        account: &AccountId,
        op: &Op,
        calendar: &Calendar,
    ) -> ApiResult<()> {
        let id = remote(calendar);
        let google = calendar.google.as_ref();
        let owns = google.is_some_and(|google| google.role == AccessRole::Owner);
        let own_calendar = ["calendars", id];
        let listed = ["users", "me", "calendarList", id];
        let Op::Calendar {
            name,
            color,
            visible,
            reminders,
        } = op
        else {
            // An owner deletes it for everyone. Anyone else only takes it off their list.
            let path = if owns { &own_calendar[..] } else { &listed[..] };
            let removed = self
                .call(account, Method::DELETE, path, &[], None, None)
                .await;
            return match removed {
                Ok(_) | Err(ApiError::Missing) => Ok(()),
                Err(error) => Err(error),
            };
        };
        let mut entry = json!({});
        if let Some(name) = name {
            if owns && !google.is_some_and(|google| google.renamed) {
                let body = json!({ "summary": name });
                self.call(
                    account,
                    Method::PATCH,
                    &own_calendar,
                    &[],
                    None,
                    Some(&body),
                )
                .await?;
            } else {
                entry["summaryOverride"] = json!(name);
            }
        }
        if let Some(color) = color {
            entry["backgroundColor"] = json!(color);
            entry["foregroundColor"] = json!(super::calendars::readable_on(color));
        }
        if let Some(visible) = visible {
            entry["selected"] = json!(visible);
            if *visible {
                entry["hidden"] = json!(false);
            }
        }
        if let Some(reminders) = reminders {
            entry["defaultReminders"] = reminders.clone();
        }
        if entry != json!({}) {
            let query = [("colorRgbFormat", "true")];
            self.call(account, Method::PATCH, &listed, &query, None, Some(&entry))
                .await?;
        }
        Ok(())
    }
}

/// Minimal JSON representation of a canceled/deleted Google event.
fn cancelled(id: &str) -> Value {
    json!({ "id": id, "status": "cancelled" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_double_up_to_a_cap_with_some_chance_added() {
        for (attempts, seconds) in [(0, 1), (1, 2), (5, 32), (6, 64), (9, 64), (50, 900)] {
            let wait = backoff(attempts, None).as_millis();
            assert!(
                (seconds * 1_000..=seconds * 1_000 + 1_000).contains(&wait),
                "{wait}"
            );
        }
        assert!(backoff(0, Some(Duration::from_secs(120))).as_secs() >= 120);
    }
}
