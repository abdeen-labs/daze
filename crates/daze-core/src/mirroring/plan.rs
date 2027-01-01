//! Reconciles desired mirrored copies against existing destination events. See [`plan`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::copies::{Copy, anchor, span};
use crate::error::Result;
use crate::model::{Event, EventTime, OccurrenceKey, Recurrence, Window, Zone};
use crate::recur;

/// Maximum number of exponential backoff doublings before reverting external changes.
const MOST_DOUBLINGS: u32 = 7;
/// Consecutive quick retries before applying backoff to a copy that fails to appear.
const MOST_QUICK_TRIES: u32 = 8;

/// Sentinel fingerprint representing the absence of a copy.
const NOTHING: &str = "none";

/// An existing mirrored copy in the destination calendar.
#[derive(Debug, Clone, PartialEq)]
pub struct Existing {
    pub event: Event,
    /// Single-occurrence overrides on the copy. Mirroring rules never create these.
    pub overrides: Vec<Event>,
    /// True when an edit to this copy is still pending in the outbox.
    pub is_unsent: bool,
}

/// Per-copy reconciliation state persisted between runs on this device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    /// Fingerprint of the last desired state written by this device.
    pub wanted: Option<String>,
    /// Fingerprint of the state observed back from the destination (which may normalize fields).
    pub seen: Option<String>,
    /// Provider rejection reason for `wanted`; suppresses repeated retries for the same state.
    pub problem: Option<String>,
    /// Timestamp when divergence from the destination was first observed without a local change.
    pub since: Option<Timestamp>,
    /// Number of times this device has corrected external divergence.
    pub tries: u32,
    /// `uid` of a twin copy created by another rule that this rule defers to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub twin: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Destination assigns event IDs.
    Create(Event),
    /// `after` preserves the IDs from `before`.
    Update {
        before: Box<Existing>,
        after: Event,
    },
    Delete(Existing),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub action: Action,
    /// Start time used to prioritize soonest events first.
    at: Timestamp,
    /// Memory state to persist once applied, keyed by the source hash of the marker.
    memory: Option<(String, Memory)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Memory updates that require no write step. `None` deletes the stored memory.
    pub memories: BTreeMap<String, Option<Memory>>,
    /// Earliest timestamp when a deferred step becomes eligible to run.
    pub again_at: Option<Timestamp>,
    /// Provider rejections ordered soonest first.
    pub problems: Vec<String>,
}

pub struct Settings<'a> {
    pub now: Timestamp,
    /// Window in which copies are created. Copies ending at or before its start are treated as
    /// history and left unchanged.
    pub due: Window,
    pub zone: &'a TimeZone,
    /// Fallback time zone for destinations that do not support floating times.
    pub anchor: Option<&'a str>,
    /// Grace period before reverting a destination change that another device may have made.
    pub patience: SignedDuration,
    /// True when the source returned no events and may still be loading; deletions wait for
    /// `patience`.
    pub is_doubtful: bool,
}

impl Plan {
    /// Keeps at most `most` steps, ordered soonest first. Returns whether any steps were truncated.
    pub fn limit(&mut self, most: usize) -> bool {
        self.steps.sort_by_key(|step| step.at);
        let is_over = self.steps.len() > most;
        self.steps.truncate(most);
        is_over
    }

    /// Returns all memory updates to persist once the planned steps succeed.
    pub fn memories(&self) -> impl Iterator<Item = (&String, Option<&Memory>)> {
        let quiet = self.memories.iter().map(|(tag, one)| (tag, one.as_ref()));
        let steps = self.steps.iter().filter_map(|step| step.memory.as_ref());
        quiet.chain(steps.map(|(tag, memory)| (tag, Some(memory))))
    }
}

/// Canonical subset of event fields compared when fingerprinting copies.
#[derive(Serialize)]
struct Shape<'a> {
    title: &'a str,
    notes: Option<&'a str>,
    location: Option<&'a str>,
    url: Option<&'a str>,
    time: &'a EventTime,
    recurrence: Option<Recurrence>,
    status: crate::model::EventStatus,
    availability: crate::model::Availability,
    visibility: crate::model::Visibility,
    event_type: crate::model::EventType,
    color: Option<&'a str>,
    guests: BTreeSet<&'a str>,
    attachments: BTreeSet<&'a str>,
    alerts: &'a crate::model::EventAlerts,
    mirror: Option<&'a crate::model::Mirror>,
    changed: Vec<(&'a OccurrenceKey, &'a EventTime, &'a str, bool)>,
}

fn text(text: &Option<String>) -> Option<&str> {
    text.as_deref().map(str::trim).filter(|it| !it.is_empty())
}

/// Computes a content fingerprint for a copy and its relevant `overrides` (see
/// [`Existing::strays`]).
fn fingerprint(event: &Event, overrides: &[&Event]) -> String {
    let recurrence = event.recurrence.clone().map(|mut recurrence| {
        for rules in [&mut recurrence.rules, &mut recurrence.exclusion_rules] {
            for rule in rules.iter_mut() {
                let upper = rule.to_ascii_uppercase();
                let mut parts: Vec<&str> = upper.split(';').map(str::trim).collect();
                parts.retain(|part| !part.is_empty() && *part != "INTERVAL=1");
                parts.sort_unstable();
                *rule = parts.join(";");
            }
            rules.sort();
        }
        for keys in [&mut recurrence.extra_dates, &mut recurrence.excluded_dates] {
            keys.sort();
            keys.dedup();
        }
        recurrence
    });
    let guests = event.attendees.iter().filter(|one| !one.is_self);
    let shape = Shape {
        title: event.title.trim(),
        notes: text(&event.notes),
        location: text(&event.location),
        url: text(&event.url),
        time: &event.time,
        recurrence,
        status: event.status,
        availability: event.availability,
        visibility: event.visibility,
        event_type: event.event_type,
        color: event.color.as_deref(),
        guests: guests
            .filter_map(|one| one.person.email.as_deref())
            .collect(),
        attachments: event
            .attachments
            .iter()
            .map(|one| one.url.as_str())
            .collect(),
        alerts: &event.alerts,
        mirror: event.mirror.as_ref(),
        changed: overrides
            .iter()
            .filter_map(|row| {
                let key = &row.override_of.as_ref()?.key;
                Some((key, &row.time, row.title.as_str(), row.is_cancelled()))
            })
            .collect(),
    };
    // Shape contains only JSON-serializable fields with string keys.
    let json = serde_json::to_vec(&shape).unwrap_or_default();
    let hash = Sha256::digest(json);
    hash[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Existing {
    /// Sorts lower generations first.
    fn order(&self) -> (usize, &String) {
        (self.event.uid.len(), &self.event.uid)
    }

    /// Returns non-redundant overrides. Google retains canceled overrides even when the series
    /// excludes them.
    fn strays(&self, excluded: &[OccurrenceKey]) -> Vec<&Event> {
        let mut strays: Vec<&Event> = self
            .overrides
            .iter()
            .filter(|row| {
                let key = row.override_of.as_ref().map(|of| &of.key);
                !(row.is_cancelled() && key.is_some_and(|key| excluded.contains(key)))
            })
            .collect();
        strays.sort_by_key(|row| row.override_of.as_ref().map(|of| &of.key));
        strays
    }

    pub fn has_strays(&self, after: &Event) -> bool {
        let excluded = after.recurrence.as_ref().map(|it| &it.excluded_dates[..]);
        !self.strays(excluded.unwrap_or_default()).is_empty()
    }

    fn is_over(&self, before: Timestamp, zone: &TimeZone) -> bool {
        if self.event.is_series() {
            // An unexpandable recurrence rule has no computable end, so do not treat it as historical.
            return recur::series_bounds(&self.event, &[], zone)
                .is_ok_and(|bounds| bounds.end.is_some_and(|end| end <= before));
        }
        span(&self.event.time, zone).is_ok_and(|(_, end)| end <= before)
    }

    fn start(&self, zone: &TimeZone) -> Timestamp {
        self.event
            .time
            .start_instant(zone)
            .unwrap_or(Timestamp::MIN)
    }

    fn series_key(&self) -> Option<&String> {
        self.event.mirror.as_ref().map(|mark| &mark.source)
    }
}

/// Returns active existing series copies with no matching desired copy. Their source series may
/// have ended before the mirroring window and should be truncated rather than deleted.
pub fn series_without_source<'a>(
    copies: &[Copy],
    existing: &'a [Existing],
    settings: &Settings<'_>,
) -> Vec<&'a Existing> {
    let wanted: HashSet<&String> = copies.iter().map(|copy| &copy.mark.source).collect();
    existing
        .iter()
        .filter(|one| {
            one.event.is_series()
                && one.series_key().is_some_and(|tag| !wanted.contains(tag))
                && !one.is_over(settings.due.start, settings.zone)
        })
        .collect()
}

/// Combines the desired copy content with existing IDs and preserved destination metadata.
fn dressed(copy: &Copy, existing: Option<&Existing>, settings: &Settings<'_>) -> Result<Event> {
    let mut event = copy.event.clone();
    let old = existing.map(|existing| &existing.event);
    if let Some(name) = settings.anchor {
        // Preserve the existing named time zone so devices in different zones do not oscillate.
        let name = match old.map(|old| old.time.start_zone()) {
            Some(Zone::Named(old)) => old,
            _ => name,
        };
        anchor(&mut event, name)?;
    }
    if let (Some(known), Some(recurrence)) = (copy.known, &mut event.recurrence)
        && let Some(old) = old.and_then(|old| old.recurrence.as_ref())
    {
        // Retain exclusions outside the source's known read window.
        let is_outside = |key: &&OccurrenceKey| {
            let at = match key {
                OccurrenceKey::Instant(at) => Ok(*at),
                OccurrenceKey::Date(date) => {
                    crate::model::to_instant(date.at(0, 0, 0, 0), settings.zone)
                }
                OccurrenceKey::Floating(civil) => crate::model::to_instant(*civil, settings.zone),
            };
            at.is_ok_and(|at| at < known.start || at >= known.end)
        };
        let excluded = old.excluded_dates.iter().filter(is_outside).cloned();
        recurrence.excluded_dates.extend(excluded);
        recurrence.excluded_dates.sort();
        recurrence.excluded_dates.dedup();
    }
    if let Some(old) = old {
        event = Event {
            id: old.id.clone(),
            uid: old.uid.clone(),
            remote_id: old.remote_id.clone(),
            etag: old.etag.clone(),
            sequence: old.sequence,
            raw: old.raw.clone(),
            organizer: old.organizer.clone(),
            conference: old.conference.clone(),
            created_at: old.created_at,
            updated_at: old.updated_at,
            // Preserve the user's self-attendee entry, which Google adds automatically.
            attendees: old
                .attendees
                .iter()
                .filter(|one| one.is_self)
                .cloned()
                .collect(),
            ..event
        };
    }
    Ok(event)
}

/// Computes the writes needed so the destination matches `copies` for this rule.
///
/// `others` holds candidate twin copies from other rules ([`super::may_be_twin`]). `unread` holds
/// source hashes of source events that could not be read; their copies are left untouched.
/// Re-running on the resulting state with the updated memories produces an empty plan.
pub fn plan(
    copies: Vec<Copy>,
    unread: &HashSet<String>,
    existing: Vec<Existing>,
    others: Vec<Existing>,
    memories: &HashMap<String, Memory>,
    settings: &Settings<'_>,
) -> Plan {
    let mut wanted: BTreeMap<String, Copy> = BTreeMap::new();
    for copy in copies {
        let tag = copy.mark.source.clone();
        // Duplicate source UIDs cannot be distinguished across devices; prefer the due entry.
        match wanted.get(&tag) {
            Some(other) if other.is_due || !copy.is_due => {}
            _ => {
                wanted.insert(tag, copy);
            }
        }
    }
    let mut there = by_source(existing);
    let mut others = by_source(others);
    let tags: BTreeSet<String> = wanted
        .keys()
        .chain(there.keys())
        .chain(memories.keys())
        .cloned()
        .collect();

    let mut plan = Plan::default();
    for tag in tags {
        let mut found = there.remove(&tag).unwrap_or_default().into_iter();
        let twins = others.remove(&tag).unwrap_or_default();
        let current = found.next();
        for extra in found.filter(|extra| !extra.is_unsent) {
            plan.steps.push(Step {
                at: extra.start(settings.zone),
                action: Action::Delete(extra),
                memory: None,
            });
        }
        if unread.contains(&tag) {
            continue;
        }
        let one = One {
            before: memories.get(&tag).cloned(),
            settings,
            tag,
        };
        let copy = wanted.remove(&one.tag);
        let decided = match one.defer(copy.as_ref(), current.as_ref(), twins, &mut plan) {
            Ok(false) => one.decide(copy, current, &mut plan),
            deferred => deferred.map(|_| ()),
        };
        match decided {
            Ok(()) => {}
            // Treat events that fail planning as unread.
            Err(error) => log::warn!("skipped mirrored event: {error}"),
        }
    }
    plan
}

/// Groups copies by source hash with deterministic ordering so all devices retain the same copy
/// when duplicates exist.
fn by_source(copies: Vec<Existing>) -> BTreeMap<String, Vec<Existing>> {
    let mut groups: BTreeMap<String, Vec<Existing>> = BTreeMap::new();
    for one in copies {
        // Marker metadata can be stripped, but the deterministic UID cannot.
        if let Some(mark) = super::mark_in(&one.event.uid) {
            groups.entry(mark.source).or_default().push(one);
        }
    }
    for group in groups.values_mut() {
        group.sort_by(|a, b| a.order().cmp(&b.order()));
    }
    groups
}

/// Reconciliation context for a single copy.
struct One<'a> {
    tag: String,
    before: Option<Memory>,
    settings: &'a Settings<'a>,
}

impl One<'_> {
    /// Defers to an existing twin copy created by another rule when applicable. Returns `true` if
    /// this source event is fully handled (including backoff or takeover). See "Twins" in
    /// [`super`].
    fn defer(
        &self,
        copy: Option<&Copy>,
        current: Option<&Existing>,
        twins: Vec<Existing>,
        plan: &mut Plan,
    ) -> Result<bool> {
        let memory = self.before.clone().unwrap_or_default();
        let settings = self.settings;
        let history_before = settings.due.start;
        let Some(copy) = copy else {
            // Retain a historical twin in memory after its source leaves the active window.
            return Ok(current.is_none()
                && twins.iter().any(|twin| {
                    memory.twin.as_ref() == Some(&twin.event.uid)
                        && twin.is_over(history_before, settings.zone)
                }));
        };
        let held = |twin: &Existing| Memory {
            twin: Some(twin.event.uid.clone()),
            tries: memory.tries,
            ..Memory::default()
        };
        let mut same = Vec::new();
        let mut outdated = Vec::new();
        for twin in twins {
            let wanted = dressed(copy, Some(&twin), settings)?;
            let times = |event| -> Result<Vec<_>> {
                let found = recur::expand(event, &[], settings.due, settings.zone)?;
                Ok(found.iter().map(|one| (one.start, one.end)).collect())
            };
            let is_same = if copy.event.is_series() || twin.event.is_series() {
                times(&wanted)? == times(&twin.event)?
            } else {
                span(&wanted.time, settings.zone)? == span(&twin.event.time, settings.zone)?
            };
            if is_same {
                same.push(twin);
            } else if twin.event.mirror.is_some() {
                outdated.push(twin);
            }
        }

        if let Some(current) = current {
            let first = same
                .iter()
                .find(|twin| twin.event.mirror.is_some() && twin.order() < current.order());
            let Some(first) = first.filter(|_| !current.is_over(history_before, settings.zone))
            else {
                return Ok(false);
            };
            if !current.is_unsent {
                plan.steps.push(Step {
                    at: current.start(settings.zone),
                    action: Action::Delete(current.clone()),
                    memory: Some((self.tag.clone(), held(first))),
                });
            }
            return Ok(true);
        }
        if let Some(twin) = same.first() {
            self.remember(Some(held(twin)), plan);
            return Ok(true);
        }
        if outdated.is_empty() && memory.twin.is_none() {
            return Ok(false);
        }
        if !copy.is_due {
            return Ok(memory.twin.is_some());
        }

        // Wait for the owning rule to update its twin before taking over.
        let since = memory.since.unwrap_or(settings.now).min(settings.now);
        let wait = settings.patience * (1 << memory.tries.min(MOST_DOUBLINGS));
        let due = since.checked_add(wait).unwrap_or(Timestamp::MAX);
        if due > settings.now {
            plan.again_at = Some(plan.again_at.map_or(due, |other| other.min(due)));
            let twin = outdated.first().map(|twin| twin.event.uid.clone());
            let waiting = Memory {
                since: Some(since),
                twin: twin.or_else(|| memory.twin.clone()),
                tries: memory.tries,
                ..Memory::default()
            };
            self.remember(Some(waiting), plan);
            return Ok(true);
        }
        let event = dressed(copy, None, settings)?;
        let at = event.time.start_instant(settings.zone)?;
        // Emit deletions before creation so a truncated batch does not leave duplicate copies.
        let deletions = outdated.into_iter().map(|twin| Step {
            action: Action::Delete(twin),
            at,
            memory: None,
        });
        plan.steps.extend(deletions);
        let written = Memory {
            wanted: Some(fingerprint(&event, &[])),
            tries: memory.tries.saturating_add(1),
            ..Memory::default()
        };
        plan.steps.push(Step {
            action: Action::Create(event),
            at,
            memory: Some((self.tag.clone(), written)),
        });
        Ok(true)
    }

    fn decide(&self, copy: Option<Copy>, current: Option<Existing>, plan: &mut Plan) -> Result<()> {
        let memory = self.before.clone().unwrap_or_default();
        let settings = self.settings;
        let wanted = copy
            .as_ref()
            .map(|copy| dressed(copy, current.as_ref(), settings))
            .transpose()?;
        let print = wanted
            .as_ref()
            .map_or_else(|| NOTHING.to_string(), |event| fingerprint(event, &[]));
        let is_new = memory.wanted.as_ref() != Some(&print);
        let written = Memory {
            wanted: Some(print.clone()),
            ..Memory::default()
        };

        let (action, at) = match (wanted, current) {
            (None, None) => {
                self.remember(None, plan);
                return Ok(());
            }
            (Some(event), None) => {
                if !copy.is_some_and(|copy| copy.is_due) {
                    self.remember(None, plan);
                    return Ok(());
                }
                let at = event.time.start_instant(settings.zone)?;
                (Action::Create(event), at)
            }
            (Some(after), Some(before)) => {
                let excluded = after.recurrence.as_ref().map(|it| &it.excluded_dates[..]);
                let strays = before.strays(excluded.unwrap_or_default());
                let seen = fingerprint(&before.event, &strays);
                let settled = Memory {
                    seen: Some(seen.clone()),
                    tries: if is_new { 0 } else { memory.tries },
                    ..written.clone()
                };
                if seen == print {
                    if !before.is_unsent {
                        self.remember(Some(settled), plan);
                    }
                    return Ok(());
                }
                if !is_new && memory.problem.is_none() {
                    if before.is_unsent {
                        return Ok(());
                    }
                    // Destination normalized the written event into a stable representation.
                    if memory.seen.is_none() || memory.seen.as_ref() == Some(&seen) {
                        self.remember(Some(settled), plan);
                        return Ok(());
                    }
                }
                let at = before.start(settings.zone);
                (
                    Action::Update {
                        before: Box::new(before),
                        after,
                    },
                    at,
                )
            }
            (None, Some(before)) => {
                if before.is_over(settings.due.start, settings.zone) {
                    self.remember(None, plan);
                    return Ok(());
                }
                if before.is_unsent && !is_new {
                    return Ok(());
                }
                let at = before.start(settings.zone);
                (Action::Delete(before), at)
            }
        };

        if !is_new && let Some(problem) = &memory.problem {
            plan.problems.push(problem.clone());
            return Ok(());
        }
        // Local desired state did not change, so another device or user modified the destination.
        // Missing newly created copies are retried immediately because Google may have rejected a
        // spent ID.
        let is_retry = matches!(action, Action::Create(_))
            && memory.seen.is_none()
            && memory.tries < MOST_QUICK_TRIES;
        let is_unknown =
            matches!(action, Action::Delete(_)) && (self.before.is_none() || settings.is_doubtful);
        let tries = if is_new { 0 } else { memory.tries };
        if is_unknown || (!is_new && !is_retry) {
            let since = memory.since.filter(|_| !is_new);
            let since = since.unwrap_or(settings.now).min(settings.now);
            let wait = settings.patience * (1 << tries.min(MOST_DOUBLINGS));
            let due = since.checked_add(wait).unwrap_or(Timestamp::MAX);
            if due > settings.now {
                plan.again_at = Some(plan.again_at.map_or(due, |other| other.min(due)));
                let waiting = Memory {
                    since: Some(since),
                    wanted: Some(print),
                    problem: None,
                    tries,
                    ..memory
                };
                self.remember(Some(waiting), plan);
                return Ok(());
            }
        }
        let tries = if is_new { 0 } else { tries.saturating_add(1) };
        plan.steps.push(Step {
            action,
            at,
            memory: Some((self.tag.clone(), Memory { tries, ..written })),
        });
        Ok(())
    }

    fn remember(&self, memory: Option<Memory>, plan: &mut Plan) {
        if memory != self.before {
            plan.memories.insert(self.tag.clone(), memory);
        }
    }
}

/// Produces actions for all copies of a deleted rule: delete them or clear their mirror markers
/// so they become regular events.
pub fn ending(existing: Vec<Existing>, keep: bool) -> Vec<Action> {
    let actions = existing.into_iter().map(|before| {
        if keep {
            let after = Event {
                mirror: None,
                ..before.event.clone()
            };
            Action::Update {
                before: Box::new(before),
                after,
            }
        } else {
            Action::Delete(before)
        }
    });
    actions.collect()
}
