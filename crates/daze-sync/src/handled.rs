//! Which alerts were delivered or dismissed, so that none comes twice.
//!
//! An alert's ID changes when a device is removed, since it is computed under the account key,
//! and once when sync is first set up. This list survives both: it keeps which event each alert
//! was for, and gives it its new ID.
//!
//! The earlier IDs stay known for a while. An alert that was due when the key was replaced is
//! still sent under its old ID, and other devices may dismiss it under that one.
//!
//! An alert that moves to another time may come again, so an entry holds only for its time.

use daze_proto::{AlertId, Dismissal};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::content::{AlertIds, AlertTiming, AlertedEvent, planned_id};
use crate::state::{State, space};

/// An alert isn't asked about again this long after its time.
const KEEP_SECONDS: i64 = 100 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandledAlert {
    /// Unix seconds, like the others.
    pub send_at: i64,
    pub delivered_at: Option<i64>,
    pub dismissed_at: Option<i64>,
    /// Needed to know the alert again after its ID changed.
    pub event: Option<AlertedEvent>,
}

/// An alert that was dismissed on another device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DismissedAlert {
    pub id: AlertId,
    pub send_at: i64,
    /// Remove notifications with any of these identifiers: the present ID and earlier ones.
    pub notification_ids: Vec<AlertId>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct NewId {
    pub id: AlertId,
    /// Unix seconds. Forgotten [`KEEP_SECONDS`] later.
    pub send_at: i64,
}

/// What happened to an alert, or `None` if nothing did. Ask before showing one. `id` may also
/// be an earlier ID.
pub fn get(state: &dyn State, id: AlertId, send_at: i64) -> Result<Option<HandledAlert>> {
    let handled: Option<HandledAlert> =
        state.read(space::HANDLED, &present_id(state, id)?.to_string())?;
    Ok(handled.filter(|alert| alert.send_at == send_at))
}

/// The same whatever its time, for a notification that only has the ID.
pub fn find(state: &dyn State, id: AlertId) -> Result<Option<HandledAlert>> {
    state.read(space::HANDLED, &present_id(state, id)?.to_string())
}

/// Everything known, for the app to keep when this device leaves the account.
pub fn all(state: &dyn State) -> Result<Vec<HandledAlert>> {
    let alerts = state.read_all(space::HANDLED)?;
    Ok(alerts.into_iter().map(|(_, alert)| alert).collect())
}

/// Call this when this device has shown an alert, and when an iPhone finds one that the server
/// sent among its delivered notifications.
pub fn delivered(
    state: &dyn State,
    id: AlertId,
    send_at: i64,
    event: Option<&AlertedEvent>,
    now: i64,
) -> Result<()> {
    note(state, id, send_at, event, |alert| {
        alert.delivered_at.get_or_insert(now);
    })
}

pub(crate) fn dismissed(
    state: &dyn State,
    id: AlertId,
    send_at: i64,
    event: Option<&AlertedEvent>,
    now: i64,
) -> Result<()> {
    note(state, id, send_at, event, |alert| {
        alert.dismissed_at.get_or_insert(now);
    })
}

fn note(
    state: &dyn State,
    id: AlertId,
    send_at: i64,
    event: Option<&AlertedEvent>,
    change: impl FnOnce(&mut HandledAlert),
) -> Result<()> {
    let key = present_id(state, id)?.to_string();
    let known: Option<HandledAlert> = state.read(space::HANDLED, &key)?;
    let mut alert = known
        .filter(|alert| alert.send_at == send_at)
        .unwrap_or(HandledAlert {
            send_at,
            delivered_at: None,
            dismissed_at: None,
            event: None,
        });
    if alert.event.is_none() {
        alert.event = event.cloned();
    }
    change(&mut alert);
    state.write(space::HANDLED, &key, &alert)
}

/// The dismissals in a notice from the server, noted and with every ID they may be shown under.
pub(crate) fn take_dismissals(
    state: &dyn State,
    dismissals: &[Dismissal],
    now: i64,
) -> Result<Vec<DismissedAlert>> {
    dismissals
        .iter()
        .map(|dismissal| {
            dismissed(state, dismissal.alert_id, dismissal.send_at, None, now)?;
            Ok(DismissedAlert {
                id: present_id(state, dismissal.alert_id)?,
                send_at: dismissal.send_at,
                notification_ids: all_ids(state, dismissal.alert_id)?,
            })
        })
        .collect()
}

fn present_id(state: &dyn State, id: AlertId) -> Result<AlertId> {
    let new: Option<NewId> = state.read(space::OLD_IDS, &id.to_string())?;
    Ok(new.map_or(id, |new| new.id))
}

/// The present ID first.
pub(crate) fn all_ids(state: &dyn State, id: AlertId) -> Result<Vec<AlertId>> {
    let id = present_id(state, id)?;
    let mut ids = vec![id];
    for (old, new) in state.read_all::<NewId>(space::OLD_IDS)? {
        if new.id == id
            && let Ok(old) = old.parse()
        {
            ids.push(old);
        }
    }
    Ok(ids)
}

/// Gives everything its ID under a new account key. `sets` are the alerts this device knew
/// under the old one.
pub(crate) fn rename(
    state: &dyn State,
    ids: &AlertIds,
    sets: impl Iterator<Item = (AlertId, i64, AlertedEvent)>,
) -> Result<()> {
    let mut renamed: Vec<(AlertId, NewId)> = Vec::new();
    for (old, send_at, event) in sets {
        if let Some(id) = ids.id(&event) {
            renamed.push((old, NewId { id, send_at }));
        }
    }
    let handled = state.read_all::<HandledAlert>(space::HANDLED)?;
    for (old, alert) in &handled {
        if let Some(id) = alert.event.as_ref().and_then(|event| ids.id(event))
            && let Ok(old) = old.parse()
        {
            let send_at = alert.send_at;
            renamed.push((old, NewId { id, send_at }));
        }
    }
    let renamed: std::collections::HashMap<AlertId, NewId> = renamed
        .into_iter()
        .filter(|(old, new)| *old != new.id)
        .collect();
    // An ID from before the last rotation now leads to the newest one.
    for (older, new) in state.read_all::<NewId>(space::OLD_IDS)? {
        if let Some(newer) = renamed.get(&new.id) {
            state.write(space::OLD_IDS, &older, newer)?;
        }
    }
    for (old, new) in &renamed {
        state.write(space::OLD_IDS, &old.to_string(), new)?;
    }
    for (key, alert) in handled {
        if let Ok(old) = key.parse::<AlertId>()
            && let Some(new) = renamed.get(&old)
        {
            state.delete(space::HANDLED, &key)?;
            state.write(space::HANDLED, &new.id.to_string(), &alert)?;
        }
    }
    Ok(())
}

pub(crate) fn forget_old(state: &dyn State, now: i64) -> Result<()> {
    for (key, alert) in state.read_all::<HandledAlert>(space::HANDLED)? {
        if alert.send_at < now - KEEP_SECONDS {
            state.delete(space::HANDLED, &key)?;
        }
    }
    for (key, new) in state.read_all::<NewId>(space::OLD_IDS)? {
        if new.send_at < now - KEEP_SECONDS {
            state.delete(space::OLD_IDS, &key)?;
        }
    }
    Ok(())
}

/// An alert the engine knew before sync was set up.
#[derive(Debug, Clone)]
pub struct FormerAlert {
    /// As in the engine's table.
    pub id: String,
    pub send_at: i64,
    pub delivered_at: Option<i64>,
    pub dismissed_at: Option<i64>,
}

/// Carries over what was delivered and dismissed under the ID key this device made for itself.
///
/// An ID can't be turned back into the event it was made from. So `candidates` are the events
/// whose alerts might be among them: every planned alert around now, which are the only ones
/// that could come again. Returns how many were recognized.
pub(crate) fn import(
    state: &dyn State,
    ids: &AlertIds,
    former_key: &[u8],
    former: &[FormerAlert],
    candidates: impl IntoIterator<Item = AlertedEvent>,
) -> Result<usize> {
    let mut events = std::collections::HashMap::new();
    for event in candidates {
        if let AlertTiming::Planned(spec) = event.timing
            && let Some(id) = planned_id(former_key, &event.uid, &event.occurrence, spec)
        {
            events.insert(id.to_string(), event);
        }
    }
    let mut count = 0;
    for alert in former {
        let Some(event) = events.get(&alert.id) else {
            continue;
        };
        let (Some(id), Ok(old)) = (ids.id(event), alert.id.parse::<AlertId>()) else {
            continue;
        };
        let handled = HandledAlert {
            send_at: alert.send_at,
            delivered_at: alert.delivered_at,
            dismissed_at: alert.dismissed_at,
            event: Some(event.clone()),
        };
        state.write(space::HANDLED, &id.to_string(), &handled)?;
        // A notification on screen still has the former ID.
        let new = NewId {
            id,
            send_at: alert.send_at,
        };
        state.write(space::OLD_IDS, &old.to_string(), &new)?;
        count += 1;
    }
    Ok(count)
}
