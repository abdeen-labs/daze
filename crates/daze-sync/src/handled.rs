//! Tracks delivered and dismissed alerts to prevent duplicate notifications.
//!
//! Alert IDs change on initial sync setup and on every account key rotation. This table
//! preserves event metadata so entries re-key cleanly across rotations, while mapping
//! previous IDs to current IDs for in-flight pushes and remote dismissals.
//!
//! Entries are scoped to their exact `send_at` timestamp so rescheduled events can alert again.

use daze_proto::{AlertId, Dismissal};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::content::{AlertIds, AlertTiming, AlertedEvent, planned_id};
use crate::state::{State, space};

/// Retention window after `send_at` before pruning handled entries and old ID mappings.
const KEEP_SECONDS: i64 = 100 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandledAlert {
    /// Unix seconds (as are `delivered_at` and `dismissed_at`).
    pub send_at: i64,
    pub delivered_at: Option<i64>,
    pub dismissed_at: Option<i64>,
    /// Event metadata needed to re-derive alert IDs across key rotations.
    pub event: Option<AlertedEvent>,
}

/// Alert dismissed on another device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DismissedAlert {
    pub id: AlertId,
    pub send_at: i64,
    /// Current and pre-rotation notification identifiers to withdraw.
    pub notification_ids: Vec<AlertId>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct NewId {
    pub id: AlertId,
    /// Unix seconds; pruned after [`KEEP_SECONDS`].
    pub send_at: i64,
}

/// Returns handled state for `(id, send_at)`, or `None` if unhandled. Accepts pre-rotation IDs.
pub fn get(state: &dyn State, id: AlertId, send_at: i64) -> Result<Option<HandledAlert>> {
    let handled: Option<HandledAlert> =
        state.read(space::HANDLED, &present_id(state, id)?.to_string())?;
    Ok(handled.filter(|alert| alert.send_at == send_at))
}

/// Looks up handled state by `id` regardless of `send_at` (for notification callbacks that
/// carry only the alert ID).
pub fn find(state: &dyn State, id: AlertId) -> Result<Option<HandledAlert>> {
    state.read(space::HANDLED, &present_id(state, id)?.to_string())
}

/// Returns all tracked handled alerts for exporting back to the engine on leave.
pub fn all(state: &dyn State) -> Result<Vec<HandledAlert>> {
    let alerts = state.read_all(space::HANDLED)?;
    Ok(alerts.into_iter().map(|(_, alert)| alert).collect())
}

/// Marks an alert as delivered (either displayed locally or discovered in delivered pushes).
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

/// Records server dismissals and returns every notification ID (current and pre-rotation)
/// under which each dismissed alert may be displayed.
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

/// Returns the current ID followed by all known pre-rotation aliases.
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

/// Re-keys handled entries and aliases for a new account key using `sets` from the prior generation.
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
    // Collapse chained aliases from earlier rotations directly to the latest ID.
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

/// Pre-sync alert state exported from `daze-core`.
#[derive(Debug, Clone)]
pub struct FormerAlert {
    /// Alert ID as stored in the engine's table.
    pub id: String,
    pub send_at: i64,
    pub delivered_at: Option<i64>,
    pub dismissed_at: Option<i64>,
}

/// Migrates handled alert state from a pre-sync local ID key by hashing `candidates`
/// (currently planned alerts) under `former_key` to recover event metadata. Returns the
/// number of matched alerts.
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
        // Preserve old-ID alias for any notification already displayed on screen.
        let new = NewId {
            id,
            send_at: alert.send_at,
        };
        state.write(space::OLD_IDS, &old.to_string(), &new)?;
        count += 1;
    }
    Ok(count)
}
