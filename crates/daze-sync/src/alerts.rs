//! Publishing alerts, snoozing and dismissing.
//!
//! # How two devices agree on a calendar's alerts
//!
//! Every device computes the alerts of every calendar it has, and all of them publish. Given
//! the same events and rules they compute the same alerts under the same IDs, so whoever comes
//! second finds nothing left to do. The danger is a device that knows less: it would take away
//! an alert that another has just added for a new event. So the order matters:
//!
//! 1. Get the server's set, and with it its revision.
//! 2. **Then** sync the calendar and plan its alerts.
//! 3. Upload the difference between the two, on the condition that the set still has that
//!    revision.
//!
//! What another device published before step 1 is therefore based on events that this device
//! has seen by step 2. If another published since, the condition fails and everything starts
//! over, the sync included. [`SyncClient::publish_alerts`] does all this, given a way to plan.
//!
//! The difference is found by decrypting the server's set and comparing what the alerts say, so
//! it doesn't matter which device wrote them or whether an answer was lost: an upload that did
//! arrive is simply found there.
//!
//! An alert whose time has come is never taken away. A plan has only alerts still to come, and
//! the server may be sending this one right now.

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

/// How often publishing starts over when other devices keep getting there first.
const ATTEMPTS: usize = 5;
/// The least time an alert must be of use after it is sent.
const SHORTEST_USE_SECONDS: i64 = 60;
/// How long a snoozed alert is of use, if the event is over by then. As long as the engine's.
const SNOOZE_USE_SECONDS: i64 = 60 * 60;

/// An alert to publish: one that the engine planned, with what it is to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertToSend {
    pub uid: String,
    /// The occurrence key's text.
    pub occurrence: String,
    pub spec: AlertSpec,
    pub title: String,
    pub location: Option<String>,
    pub time: AlertTime,
    /// Unix seconds.
    pub send_at: i64,
    /// When the event is over, and with it the use of the alert. Unix seconds.
    pub ends_at: i64,
}

/// All the alerts of one calendar from now on.
#[derive(Debug, Clone)]
pub struct AlertPlan {
    /// The plan covers alerts up to here, in Unix seconds. Later ones that are on the server
    /// stay: a device whose clock is a little ahead may have put them there.
    pub through: i64,
    pub alerts: Vec<AlertToSend>,
    /// Take away only alerts that this device had planned itself before.
    ///
    /// For a source that can't be fetched on demand, such as iCloud through the system, which
    /// syncs when it likes: this device can't know whether an alert of another one is old, or
    /// for an event that hasn't arrived here yet. And for a calendar that is gone from this
    /// device, but perhaps not from the others.
    pub only_own: bool,
}

/// Syncs a calendar and plans its alerts.
pub trait AlertPlanner: Send + Sync {
    /// Must fetch the calendar's latest changes **during this call**, and then plan. The result
    /// may not come from earlier knowledge; see the [module documentation](self). An error
    /// ends the publishing. Not being able to reach the calendar is one.
    fn plan<'a>(&'a self, calendar: &'a str) -> BoxFuture<'a, Result<AlertPlan>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Published {
    pub added: usize,
    pub removed: usize,
}

/// An alert to come, from a set on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAlert {
    pub id: AlertId,
    pub send_at: i64,
    pub expires_at: i64,
    pub content: AlertContent,
}

/// This device's copy of an alert set.
#[derive(Serialize, Deserialize, Default, Clone)]
pub(crate) struct AlertSet {
    /// Of the account key.
    pub generation: u32,
    pub revision: u64,
    alerts: BTreeMap<String, StoredAlert>,
    /// Those that were in this device's last plan, whoever uploaded them.
    #[serde(default)]
    planned: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct StoredAlert {
    send_at: i64,
    expires_at: i64,
    /// `None` if it couldn't be read. It then differs from any plan and is replaced.
    content: Option<AlertContent>,
}

impl AlertSet {
    /// The alerts whose event is known, with ID and time.
    pub fn known_alerts(&self) -> impl Iterator<Item = (AlertId, i64, AlertedEvent)> {
        self.alerts.iter().filter_map(|(id, alert)| {
            let event = alert.content.as_ref()?.event.clone()?;
            Some((id.parse().ok()?, alert.send_at, event))
        })
    }
}

/// Something to do on the server, in the order in which it was asked for.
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

/// Dismisses an alert on every device. Works offline. `id` may also be an earlier ID, such as
/// that of a notification from before a rotation.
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

/// Notes that a calendar's alerts have to be published: after its events, its rules or its
/// defaults changed, and at least once a day, since plans reach only so far ahead.
pub fn request_publishing(state: &dyn State, calendar: &str) -> Result<()> {
    state.write(space::UNPUBLISHED, calendar, &())
}

/// The calendars, by stable key, to call [`SyncClient::publish_alerts`] for.
pub fn unpublished(state: &dyn State) -> Result<Vec<String>> {
    Ok(state
        .list(space::UNPUBLISHED)?
        .into_iter()
        .map(|(calendar, _)| calendar)
        .collect())
}

/// Whether something this device did has yet to reach the server, such as a dismissal or a
/// changed record.
pub fn anything_waiting(state: &dyn State) -> Result<bool> {
    Ok(!state.list(space::QUEUE)?.is_empty()
        || !state.list(space::OUTBOX)?.is_empty()
        || !state.list(space::UNPUBLISHED)?.is_empty())
}

/// The snoozed alerts to come, from all devices. A Mac shows these itself, like planned ones.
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
    /// Publishes the alerts of one calendar, given by its stable key. The [module
    /// documentation](self) says how. A calendar that is gone has an empty plan that covers
    /// everything (`through: i64::MAX`).
    ///
    /// Safe to call as often as needed: without a difference nothing is uploaded. Fails with
    /// [`Error::Busy`] if other devices keep publishing the same calendar meanwhile; the
    /// calendar then stays in [`unpublished`].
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
            // Without the turn: this can take a while, and may need the client.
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

    /// `false` if another device published meanwhile.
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
        // Which of the same alerts counts must not depend on the device either.
        let mut seen = HashSet::new();
        wanted.retain(|(id, _)| seen.insert(*id));
        if let Some((_, first_left_out)) = wanted.get(MAX_ALERTS_PER_SET) {
            // Every device leaves out the same ones: those furthest ahead.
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

        // Before the upload, so that an alert is never there without this device knowing that
        // it was its own. What is to be removed stays noted until it is.
        set.planned.extend(keep.iter().cloned());
        self.store_alert_set(calendar, &set)?;

        // The new ones first: if this breaks off halfway, there is an alert too many for a
        // while and not one too few.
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

    /// An alert as it will read when it comes back from the server. `None` if it isn't worth
    /// sending: over already, or further ahead than the server takes.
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
        };
        let expires_at = alert.ends_at.max(alert.send_at + SHORTEST_USE_SECONDS);
        if expires_at <= now || alert.send_at > now + MAX_SEND_AHEAD_SECONDS {
            return Ok(None);
        }
        let event = content.event.as_ref();
        let Some(id) = event.and_then(|event| session.ids().id(event)) else {
            // One that nobody could tell apart from others. The rest are still worth sending.
            log::error!("an alert was planned for an impossible occurrence");
            return Ok(None);
        };
        let stored = StoredAlert {
            send_at: alert.send_at,
            expires_at,
            content: Some(self.shortened(session, content)?),
        };
        Ok(Some((id, stored)))
    }

    /// Long text is cut when it is sealed. Compared with the uncut one, the alert would look
    /// changed every time.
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

    /// Uploads one part of a difference and brings the copy up to date with it. `false` if the
    /// set isn't at the copy's revision.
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
            // Only a new set can be one too many.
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

    /// Brings this device's copy of a set up to the server's revision.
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

    /// Every page of a set, or `None` if it changed on the way.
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
                // The next page has to begin after this one, or it would never end.
                Some(next) if after.is_none_or(|after| next > after) => after = Some(next),
                Some(_) => return Err(Error::UnexpectedAnswer),
                None => break,
            }
        }
        Ok(first.map(|(revision, full, removed)| (revision, full, alerts, removed)))
    }

    /// Brings an alert back at another time, on every device, and dismisses the one that is
    /// showing. Works offline. Returns the ID of the new alert, which a Mac shows itself.
    ///
    /// `shown` is the ID and time of the notification the user snoozed. `ends_at` is when the
    /// event is over.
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

    /// Takes back a snoozed alert before its time.
    pub fn cancel_snooze(&self, state: &dyn State, event: &AlertedEvent) -> Result<()> {
        let event = event.clone();
        queue(state, &Intent::RemoveOneOff { event })
    }

    /// Carries out everything in the queue, in order. What fails for now stays, with all after
    /// it. What the server will never take is dropped, so that it doesn't hold up the rest.
    pub(crate) async fn work_off_queue(&self, session: &Session) -> Result<()> {
        loop {
            let waiting = self
                .state
                .within(|state| state.read_all::<Intent>(space::QUEUE))?;
            let Some((first_key, first)) = waiting.first() else {
                return Ok(());
            };
            // Dismissals go as many at once as come in a row.
            let mut done = vec![first_key];
            let result = match first {
                Intent::Dismiss { .. } => {
                    let mut dismissals: Vec<Dismissal> = Vec::new();
                    done.clear();
                    for (key, intent) in &waiting {
                        let Intent::Dismiss { id, send_at } = intent else {
                            break;
                        };
                        // Also under its earlier IDs: another device may show it under one.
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
                    log::error!("something queued can't be done: {error}");
                }
                result => result?,
            }
            self.state.within(|state| {
                done.iter()
                    .try_for_each(|key| state.delete(space::QUEUE, key))
            })?;
        }
    }

    /// Unlike a calendar's, this set is only ever added to and taken from: a device doesn't know
    /// what others have snoozed.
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

    /// Fetches what other devices have snoozed.
    pub(crate) async fn fetch_one_offs(&self, session: &Session) -> Result<bool> {
        let before: Option<AlertSet> = self
            .state
            .within(|state| state.read(space::ALERT_SETS, ONE_OFF_CALENDAR_KEY))?;
        let after = self.fetch_alert_set(session, ONE_OFF_CALENDAR_KEY).await?;
        Ok(before.unwrap_or_default().alerts != after.alerts)
    }

    /// Carries over which alerts were delivered or dismissed before sync was set up, when the
    /// engine still made their IDs with a key of its own (`former_key`, the secret
    /// `daze_core::platform::ALERT_ID_KEY`). `candidates` are the events of all alerts the
    /// engine plans around now. Returns how many alerts were recognized.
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
