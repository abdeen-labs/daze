//! Publishing scheduled alerts, snoozes, and dismissals.
//!
//! # Multi-device convergence protocol
//!
//! Every device computes and publishes alerts for each calendar it holds. Given identical
//! events and rules, devices derive identical alert IDs, so subsequent publishers are no-ops.
//! To prevent a stale device from deleting an alert another device just published for a new
//! event, publishing strictly follows compare-and-swap order:
//!
//! 1. Fetch the server's current alert set and revision.
//! 2. **Then** sync the calendar source and compute the alert plan.
//! 3. Upload the delta conditioned on that revision.
//!
//! Any alert published before step 1 reflects events visible by step 2; if another device
//! publishes concurrently, the revision check fails and the entire cycle retries (including
//! re-syncing the calendar).
//!
//! Deltas are computed by decrypting and comparing server alert payloads, making uploads
//! idempotent across devices and lost responses. Alerts at or past `send_at` are never
//! removed because the server may already be delivering them.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use daze_core::model::AlertSpec;
use daze_crypto::{AlertPayload, ONE_OFF_CALENDAR_KEY};
use daze_proto::{
    AlertId, AlertSetChange, AlertSetResponse, AlertUpload, Blob, CalendarId, DismissRequest,
    Dismissal, EncryptedAlert, ErrorCode, MAX_ALERTS_PER_REQUEST, MAX_ALERTS_PER_SET,
    MAX_DISMISSALS_PER_REQUEST, MAX_SEND_AHEAD_SECONDS, PublishAlertsRequest,
    PublishAlertsResponse,
};
use serde::{Deserialize, Serialize};

use crate::client::Session;
use crate::content::{AlertContent, AlertTime, AlertTiming, AlertedEvent};
use crate::convert::{alert_in, calendar_in};
use crate::handled;
use crate::runtime::BoxFuture;
use crate::state::{State, space};
use crate::transport::Call;
use crate::{Error, Result, SyncClient};

/// Maximum CAS retry attempts when concurrent publishers race.
const ATTEMPTS: usize = 5;
/// Minimum validity window after `send_at`.
const SHORTEST_USE_SECONDS: i64 = 60;
/// Minimum expiry window for snoozed alerts when the underlying event has already ended.
const SNOOZE_USE_SECONDS: i64 = 60 * 60;

/// Single planned alert ready to publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertToSend {
    pub uid: String,
    /// Serialized occurrence key.
    pub occurrence: String,
    pub spec: AlertSpec,
    pub title: String,
    pub location: Option<String>,
    /// Link to the event's call.
    pub call: Option<String>,
    pub time: AlertTime,
    /// Unix seconds.
    pub send_at: i64,
    /// Event end timestamp in Unix seconds (alert expiration bound).
    pub ends_at: i64,
}

/// Complete planned alert set for one calendar from `now` through `through`.
#[derive(Debug, Clone)]
pub struct AlertPlan {
    /// Horizon in Unix seconds. Server alerts scheduled past `through` are preserved
    /// to accommodate minor clock skew across devices.
    pub through: i64,
    pub alerts: Vec<AlertToSend>,
    /// When true, only remove alerts previously planned by this device.
    ///
    /// Used for asynchronously synced sources (like iCloud/EventKit) where another device
    /// may already have newer events, and for calendars removed from this device that may
    /// still exist on others.
    pub only_own: bool,
}

/// Callback that refreshes a calendar source and computes its upcoming alerts.
pub trait AlertPlanner: Send + Sync {
    /// Must fetch fresh calendar changes **during this call** before computing the plan;
    /// cached state violates the convergence invariant in the [module documentation](self).
    /// Returning an error (e.g., unreachable source) aborts publishing for this calendar.
    fn plan<'a>(&'a self, calendar: &'a str) -> BoxFuture<'a, Result<AlertPlan>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Published {
    pub added: usize,
    pub removed: usize,
}

/// Decrypted upcoming alert from a server alert set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAlert {
    pub id: AlertId,
    pub send_at: i64,
    pub expires_at: i64,
    pub content: AlertContent,
}

/// Local cache of a server alert set.
#[derive(Serialize, Deserialize, Default, Clone)]
pub(crate) struct AlertSet {
    /// Account key generation.
    pub generation: u32,
    pub revision: u64,
    alerts: BTreeMap<String, StoredAlert>,
    /// Alert IDs present in this device's last plan (regardless of who uploaded them).
    #[serde(default)]
    planned: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct StoredAlert {
    send_at: i64,
    expires_at: i64,
    /// `None` if decryption/parsing failed, ensuring it compares unequal and gets replaced.
    content: Option<AlertContent>,
}

impl AlertSet {
    /// Iterates over cached alerts with known event metadata.
    pub fn known_alerts(&self) -> impl Iterator<Item = (AlertId, i64, AlertedEvent)> {
        self.alerts.iter().filter_map(|(id, alert)| {
            let event = alert.content.as_ref()?.event.clone()?;
            Some((id.parse().ok()?, alert.send_at, event))
        })
    }
}

/// Queued outbound alert mutation executed in FIFO order.
#[derive(Serialize, Deserialize)]
pub(crate) enum Intent {
    Dismiss {
        id: AlertId,
        send_at: i64,
    },
    AddOneOff {
        send_at: i64,
        expires_at: i64,
        content: AlertContent,
    },
    RemoveOneOff {
        event: AlertedEvent,
    },
}

fn queue(state: &dyn State, intent: &Intent) -> Result<()> {
    let number = state.next_number(0)?;
    state.write(space::QUEUE, &format!("{number:020}"), intent)
}

/// Queues a cross-device alert dismissal (works offline). Accepts pre-rotation IDs.
pub fn dismiss(
    state: &dyn State,
    id: AlertId,
    send_at: i64,
    event: Option<&AlertedEvent>,
    now: i64,
) -> Result<()> {
    handled::dismissed(state, id, send_at, event, now)?;
    queue(state, &Intent::Dismiss { id, send_at })
}

/// Marks a calendar's alert set as needing re-publication (after event/rule/default edits
/// or daily horizon rollover).
pub fn request_publishing(state: &dyn State, calendar: &str) -> Result<()> {
    state.write(space::UNPUBLISHED, calendar, &())
}

/// Returns stable keys of calendars queued for [`SyncClient::publish_alerts`].
pub fn unpublished(state: &dyn State) -> Result<Vec<String>> {
    Ok(state
        .list(space::UNPUBLISHED)?
        .into_iter()
        .map(|(calendar, _)| calendar)
        .collect())
}

/// Returns true if any local dismissals, snoozes, record edits, or alert sets await upload.
pub fn anything_waiting(state: &dyn State) -> Result<bool> {
    Ok(!state.list(space::QUEUE)?.is_empty()
        || !state.list(space::OUTBOX)?.is_empty()
        || !state.list(space::UNPUBLISHED)?.is_empty())
}

/// Returns active snoozed alerts from all devices.
pub fn one_offs(state: &dyn State, now: i64) -> Result<Vec<ScheduledAlert>> {
    let set: Option<AlertSet> = state.read(space::ALERT_SETS, ONE_OFF_CALENDAR_KEY)?;
    Ok(set
        .unwrap_or_default()
        .alerts
        .into_iter()
        .filter(|(_, alert)| alert.expires_at > now)
        .filter_map(|(id, alert)| {
            Some(ScheduledAlert {
                id: id.parse().ok()?,
                send_at: alert.send_at,
                expires_at: alert.expires_at,
                content: alert.content?,
            })
        })
        .collect())
}

impl SyncClient {
    /// Publishes the alert set for `calendar` (stable key); see [module docs](self).
    /// Pass an empty plan with `through: i64::MAX` for a removed calendar.
    ///
    /// Idempotent and no-ops when unchanged. Fails with [`Error::Busy`] if CAS retries are
    /// exhausted, leaving the calendar queued in [`unpublished`].
    pub async fn publish_alerts(
        &self,
        calendar: &str,
        planner: &dyn AlertPlanner,
    ) -> Result<Published> {
        let mut total = Published::default();
        self.state
            .within(|state| request_publishing(state, calendar))?;
        for _ in 0..ATTEMPTS {
            let base = {
                let turn = self.turn.lock().await;
                let session = self.refresh(&turn).await?;
                self.fetch_alert_set(&session, calendar).await?
            };
            // Release turn lock while planning because `planner` may re-enter sync or fetch network data.
            let plan = planner.plan(calendar).await?;
            let turn = self.turn.lock().await;
            let session = self.refresh(&turn).await?;
            if session.generation() != base.generation {
                continue;
            }
            if self
                .upload_plan(&session, calendar, base, plan, &mut total)
                .await?
            {
                self.state
                    .within(|state| state.delete(space::UNPUBLISHED, calendar))?;
                return Ok(total);
            }
        }
        Err(Error::Busy { retry_after: None })
    }

    /// Returns `false` if another device updated the alert set concurrently.
    async fn upload_plan(
        &self,
        session: &Session,
        calendar: &str,
        mut set: AlertSet,
        plan: AlertPlan,
        total: &mut Published,
    ) -> Result<bool> {
        let now = self.runtime.now();
        let mut through = plan.through;
        let mut wanted: Vec<(AlertId, StoredAlert)> = Vec::new();
        for alert in plan.alerts {
            if let Some(alert) = self.prepare(session, calendar, alert, now)? {
                wanted.push(alert);
            }
        }
        wanted.sort_by_key(|(id, alert)| (alert.send_at, *id));
        // Deterministic deduplication across devices.
        let mut seen = HashSet::new();
        wanted.retain(|(id, _)| seen.insert(*id));
        if let Some((_, first_left_out)) = wanted.get(MAX_ALERTS_PER_SET) {
            // Deterministically truncate furthest-out alerts across devices.
            through = through.min(first_left_out.send_at.saturating_sub(1));
            wanted.truncate(MAX_ALERTS_PER_SET);
        }

        let keep: BTreeSet<String> = wanted.iter().map(|(id, _)| id.to_string()).collect();
        let remove: Vec<AlertId> = set
            .alerts
            .iter()
            .filter(|(id, alert)| {
                alert.send_at > now
                    && alert.send_at <= through
                    && !keep.contains(*id)
                    && (!plan.only_own || set.planned.contains(*id))
            })
            .filter_map(|(id, _)| id.parse().ok())
            .collect();
        let add: Vec<(AlertId, StoredAlert)> = wanted
            .into_iter()
            .filter(|(id, alert)| set.alerts.get(&id.to_string()) != Some(alert))
            .collect();
        let (added, removed) = (add.len(), remove.len());

        // Persist ownership before uploading so a partial upload never leaves untracked alerts;
        // pending removals remain marked until deleted.
        set.planned.extend(keep.iter().cloned());
        self.store_alert_set(calendar, &set)?;

        // Upload additions before removals so an interrupted run errs toward extra rather than missed alerts.
        for part in add.chunks(MAX_ALERTS_PER_REQUEST) {
            if !self
                .upload_change(session, calendar, &mut set, part, &[])
                .await?
            {
                return Ok(false);
            }
        }
        if !remove.is_empty()
            && !self
                .upload_change(session, calendar, &mut set, &[], &remove)
                .await?
        {
            return Ok(false);
        }
        set.planned = keep;
        self.store_alert_set(calendar, &set)?;
        total.added += added;
        total.removed += removed;
        Ok(true)
    }

    /// Normalizes a planned alert for comparison/upload; returns `None` if already expired
    /// or beyond the server's max send-ahead window.
    fn prepare(
        &self,
        session: &Session,
        calendar: &str,
        alert: AlertToSend,
        now: i64,
    ) -> Result<Option<(AlertId, StoredAlert)>> {
        let event = AlertedEvent {
            calendar: calendar.to_owned(),
            uid: alert.uid,
            occurrence: alert.occurrence,
            timing: AlertTiming::Planned(alert.spec),
        };
        let content = AlertContent {
            title: alert.title,
            location: alert.location,
            time: alert.time,
            event: Some(event),
            call: alert.call,
        };
        let expires_at = alert.ends_at.max(alert.send_at + SHORTEST_USE_SECONDS);
        if expires_at <= now || alert.send_at > now + MAX_SEND_AHEAD_SECONDS {
            return Ok(None);
        }
        let event = content.event.as_ref();
        let Some(id) = event.and_then(|event| session.ids().id(event)) else {
            // Skip alerts with unparseable occurrence keys rather than aborting the whole calendar.
            log::error!("skipped alert with invalid occurrence key");
            return Ok(None);
        };
        let stored = StoredAlert {
            send_at: alert.send_at,
            expires_at,
            content: Some(self.shortened(session, content)?),
        };
        Ok(Some((id, stored)))
    }

    /// Round-trips through `AlertPayload` sealing so long truncated fields compare equal to
    /// decrypted server alerts instead of triggering endless re-uploads.
    fn shortened(&self, session: &Session, content: AlertContent) -> Result<AlertContent> {
        let key = session.identity.key.alert_key();
        let (calendar, alert) = (
            daze_crypto::CalendarId::from_bytes([0; 16]),
            daze_crypto::AlertId::from_bytes([0; 16]),
        );
        let payload = AlertPayload::from(&content);
        let sealed = key.seal(calendar, alert, 0, &payload, &mut self.runtime.rng());
        let payload = key.open(calendar, alert, 0, &sealed)?;
        AlertContent::from_payload(payload).ok_or(Error::Damaged)
    }

    /// Uploads a single delta batch and updates the local cache. Returns `false` on `StaleRevision`.
    async fn upload_change(
        &self,
        session: &Session,
        calendar: &str,
        set: &mut AlertSet,
        add: &[(AlertId, StoredAlert)],
        remove: &[AlertId],
    ) -> Result<bool> {
        let id = session.ids().calendar(calendar);
        let key = session.identity.key.alert_key();
        let version = set.revision + 1;
        let mut upsert = Vec::with_capacity(add.len());
        for (alert_id, alert) in add {
            let content = alert.content.as_ref().ok_or(Error::Damaged)?;
            let sealed = key.seal(
                calendar_in(id),
                alert_in(*alert_id),
                version,
                &AlertPayload::from(content),
                &mut self.runtime.rng(),
            );
            upsert.push(AlertUpload {
                id: *alert_id,
                send_at: alert.send_at,
                expires_at: alert.expires_at,
                sealed: Blob(sealed),
            });
        }
        let request = PublishAlertsRequest {
            generation: session.generation(),
            base_revision: set.revision,
            change: AlertSetChange::Delta {
                upsert,
                remove: remove.to_vec(),
            },
        };
        let answer: Call<PublishAlertsResponse> = self
            .transport
            .ask(
                &session.identity.device,
                &format!("/v1/alert-sets/{id}"),
                &request,
            )
            .await;
        match answer {
            Ok(answer) if answer.revision == version => {}
            Ok(_) => return Err(Error::UnexpectedAnswer),
            Err(failure) if failure.is(ErrorCode::StaleRevision) => return Ok(false),
            // `TooLarge` on revision 0 indicates the account hit the server's calendar set cap.
            Err(failure) if failure.is(ErrorCode::TooLarge) && set.revision == 0 => {
                return Err(Error::TooManyCalendars);
            }
            Err(failure) => return Err(failure.error),
        }
        set.revision = version;
        for id in remove {
            set.alerts.remove(&id.to_string());
        }
        for (id, alert) in add {
            set.alerts.insert(id.to_string(), alert.clone());
        }
        self.store_alert_set(calendar, set)?;
        Ok(true)
    }

    fn store_alert_set(&self, calendar: &str, set: &AlertSet) -> Result<()> {
        self.state
            .within(|state| state.write(space::ALERT_SETS, calendar, set))
    }

    /// Syncs the local alert set cache up to the server's current revision.
    async fn fetch_alert_set(&self, session: &Session, calendar: &str) -> Result<AlertSet> {
        let copy: Option<AlertSet> = self
            .state
            .within(|state| state.read(space::ALERT_SETS, calendar))?;
        let mut set = copy
            .filter(|set| set.generation == session.generation())
            .unwrap_or(AlertSet {
                generation: session.generation(),
                ..AlertSet::default()
            });
        let id = session.ids().calendar(calendar);
        for _ in 0..ATTEMPTS {
            let Some((revision, full, alerts, removed)) =
                self.fetch_alerts(session, id, set.revision).await?
            else {
                continue;
            };
            if full {
                set.alerts.clear();
            }
            for id in removed {
                set.alerts.remove(&id.to_string());
            }
            for alert in alerts {
                let stored = StoredAlert {
                    send_at: alert.send_at,
                    expires_at: alert.expires_at,
                    content: open(session, id, &alert),
                };
                set.alerts.insert(alert.id.to_string(), stored);
            }
            let now = self.runtime.now();
            set.alerts.retain(|_, alert| alert.expires_at > now);
            set.revision = revision;
            self.store_alert_set(calendar, &set)?;
            return Ok(set);
        }
        Err(Error::Busy { retry_after: None })
    }

    /// Fetches all pages of an alert set; returns `None` if revision changed mid-pagination.
    pub(crate) async fn fetch_alerts(
        &self,
        session: &Session,
        id: CalendarId,
        since: u64,
    ) -> Result<Option<(u64, bool, Vec<EncryptedAlert>, Vec<AlertId>)>> {
        let mut first: Option<(u64, bool, Vec<AlertId>)> = None;
        let mut alerts = Vec::new();
        let mut after: Option<AlertId> = None;
        loop {
            let mut path = format!(
                "/v1/alert-sets/{id}?generation={}&since={since}",
                session.generation()
            );
            if let Some(after) = after {
                path.push_str(&format!("&after={after}"));
            }
            let page: AlertSetResponse =
                self.transport.get(&session.identity.device, &path).await?;
            let (revision, full, _) = first.get_or_insert((page.revision, page.full, page.removed));
            if (*revision, *full) != (page.revision, page.full) {
                return Ok(None);
            }
            alerts.extend(page.alerts);
            match page.next {
                // Enforce strict monotonic pagination to prevent infinite loops from a faulty server.
                Some(next) if after.is_none_or(|after| next > after) => after = Some(next),
                Some(_) => return Err(Error::UnexpectedAnswer),
                None => break,
            }
        }
        Ok(first.map(|(revision, full, removed)| (revision, full, alerts, removed)))
    }

    /// Snoozes an alert across all devices (works offline) and dismisses `shown` if given.
    /// Returns the new snoozed alert ID. `ends_at` is the event end timestamp in Unix seconds.
    pub fn snooze(
        &self,
        state: &dyn State,
        shown: Option<(AlertId, i64)>,
        content: &AlertContent,
        until: i64,
        ends_at: i64,
    ) -> Result<AlertId> {
        let mut content = content.clone();
        let event = content.event.as_mut().ok_or(Error::TooLarge)?;
        if let Some((id, send_at)) = shown {
            dismiss(state, id, send_at, Some(event), self.runtime.now())?;
        }
        event.timing = AlertTiming::Snoozed { until };
        let id = self.alert_ids()?.id(event).ok_or(Error::Damaged)?;
        queue(
            state,
            &Intent::AddOneOff {
                send_at: until,
                expires_at: ends_at.max(until + SNOOZE_USE_SECONDS),
                content,
            },
        )?;
        Ok(id)
    }

    /// Queues cancellation of a snoozed alert before it fires.
    pub fn cancel_snooze(&self, state: &dyn State, event: &AlertedEvent) -> Result<()> {
        let event = event.clone();
        queue(state, &Intent::RemoveOneOff { event })
    }

    /// Drains queued alert operations in FIFO order. Stops on transient errors; drops
    /// permanently rejected entries so they cannot wedge the queue.
    pub(crate) async fn work_off_queue(&self, session: &Session) -> Result<()> {
        loop {
            let waiting = self
                .state
                .within(|state| state.read_all::<Intent>(space::QUEUE))?;
            let Some((first_key, first)) = waiting.first() else {
                return Ok(());
            };
            // Coalesce consecutive dismissals into a single batch request.
            let mut done = vec![first_key];
            let result = match first {
                Intent::Dismiss { .. } => {
                    let mut dismissals: Vec<Dismissal> = Vec::new();
                    done.clear();
                    for (key, intent) in &waiting {
                        let Intent::Dismiss { id, send_at } = intent else {
                            break;
                        };
                        // Include pre-rotation alert IDs in case another device displayed an older ID.
                        let ids = self.state.within(|state| handled::all_ids(state, *id))?;
                        if dismissals.len() + ids.len() > MAX_DISMISSALS_PER_REQUEST {
                            break;
                        }
                        dismissals.extend(ids.into_iter().map(|alert_id| Dismissal {
                            alert_id,
                            send_at: *send_at,
                        }));
                        done.push(key);
                    }
                    let request = DismissRequest { dismissals };
                    let device = &session.identity.device;
                    self.transport
                        .tell(device, "POST", "/v1/dismissals", &request)
                        .await
                        .map_err(Error::from)
                }
                Intent::AddOneOff {
                    send_at,
                    expires_at,
                    content,
                } => {
                    let alert = StoredAlert {
                        send_at: *send_at,
                        expires_at: *expires_at,
                        content: Some(self.shortened(session, content.clone())?),
                    };
                    let event = content.event.as_ref();
                    match event.and_then(|event| session.ids().id(event)) {
                        Some(id) => self.change_one_offs(session, &[(id, alert)], &[]).await,
                        None => Ok(()),
                    }
                }
                Intent::RemoveOneOff { event } => match session.ids().id(event) {
                    Some(id) => self.change_one_offs(session, &[], &[id]).await,
                    None => Ok(()),
                },
            };
            match result {
                Err(error @ (Error::Refused(_) | Error::TooLarge | Error::TooManyCalendars)) => {
                    log::error!("dropping unprocessable queued sync operation: {error}");
                }
                result => result?,
            }
            self.state.within(|state| {
                done.iter()
                    .try_for_each(|key| state.delete(space::QUEUE, key))
            })?;
        }
    }

    /// Applies incremental add/remove deltas to the shared one-off (snooze) alert set
    /// without replacing snoozes created by other devices.
    async fn change_one_offs(
        &self,
        session: &Session,
        add: &[(AlertId, StoredAlert)],
        remove: &[AlertId],
    ) -> Result<()> {
        let now = self.runtime.now();
        for _ in 0..ATTEMPTS {
            let mut set = self.fetch_alert_set(session, ONE_OFF_CALENDAR_KEY).await?;
            let add: Vec<_> = add
                .iter()
                .filter(|(id, alert)| {
                    alert.expires_at > now && set.alerts.get(&id.to_string()) != Some(alert)
                })
                .cloned()
                .collect();
            let remove: Vec<_> = remove
                .iter()
                .filter(|id| set.alerts.contains_key(&id.to_string()))
                .copied()
                .collect();
            if add.is_empty() && remove.is_empty()
                || self
                    .upload_change(session, ONE_OFF_CALENDAR_KEY, &mut set, &add, &remove)
                    .await?
            {
                return Ok(());
            }
        }
        Err(Error::Busy { retry_after: None })
    }

    /// Fetches remote snoozed alerts and returns whether the set changed.
    pub(crate) async fn fetch_one_offs(&self, session: &Session) -> Result<bool> {
        let before: Option<AlertSet> = self
            .state
            .within(|state| state.read(space::ALERT_SETS, ONE_OFF_CALENDAR_KEY))?;
        let after = self.fetch_alert_set(session, ONE_OFF_CALENDAR_KEY).await?;
        Ok(before.unwrap_or_default().alerts != after.alerts)
    }

    /// Imports pre-sync handled alert state generated under the local `former_key`
    /// (`daze_core::platform::ALERT_ID_KEY`) by matching against current `candidates`.
    /// Returns the number of matched alerts.
    pub fn import_handled(
        &self,
        state: &dyn State,
        former_key: &[u8],
        former: &[handled::FormerAlert],
        candidates: impl IntoIterator<Item = AlertedEvent>,
    ) -> Result<usize> {
        handled::import(state, &self.alert_ids()?, former_key, former, candidates)
    }
}

fn open(session: &Session, calendar: CalendarId, alert: &EncryptedAlert) -> Option<AlertContent> {
    session
        .identity
        .key
        .alert_key()
        .open(
            calendar_in(calendar),
            alert_in(alert.id),
            alert.version,
            &alert.sealed.0,
        )
        .ok()
        .and_then(AlertContent::from_payload)
}
