//! Comparing the copies a rule wants with those that are there. See [`plan`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::copies::{Copy, anchor, span};
use crate::error::Result;
use crate::model::{Event, EventTime, OccurrenceKey, Recurrence, Zone};
use crate::recur;

/// How often the wait before undoing someone else's change can double.
const MOST_DOUBLINGS: u32 = 7;
/// After this many tries in a row, a copy that never arrives is given time too.
const MOST_QUICK_TRIES: u32 = 8;

/// Stands for "no copy" where a copy's fingerprint would be.
const NOTHING: &str = "none";

/// A copy in the destination calendar.
#[derive(Debug, Clone, PartialEq)]
pub struct Existing {
    pub event: Event,
    /// Changes to single occurrences. A rule never makes any.
    pub overrides: Vec<Event>,
    /// A change to it is still on its way to the provider.
    pub is_unsent: bool,
}

/// What this device remembers about a copy between runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    /// The fingerprint of what this device last wanted and wrote.
    pub wanted: Option<String>,
    /// The fingerprint of what the destination made of it, which can be slightly different.
    pub seen: Option<String>,
    /// Why the provider refused `wanted`. It isn't asked again for the same thing.
    pub problem: Option<String>,
    /// Since when the destination differs although this device wants nothing new.
    pub since: Option<Timestamp>,
    /// How often this device has put that right.
    pub tries: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// The IDs are the destination's to choose.
    Create(Event),
    /// `after` has the IDs of `before`.
    Update {
        before: Box<Existing>,
        after: Event,
    },
    Delete(Existing),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub action: Action,
    /// When it starts, to do the soonest first.
    at: Timestamp,
    /// What to remember once this is done, by the source part of the mark.
    memory: Option<(String, Memory)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Memories that changed without a step. `None` forgets.
    pub memories: BTreeMap<String, Option<Memory>>,
    /// When something that waits will be due.
    pub again_at: Option<Timestamp>,
    /// What the provider refused, soonest first: the copy's title and the reason.
    pub problems: Vec<String>,
}

pub struct Settings<'a> {
    pub now: Timestamp,
    /// Copies that were over before this are history, and stay as they are.
    pub history_before: Timestamp,
    pub zone: &'a TimeZone,
    /// Set for a destination that can't hold a time without a zone: the zone to use instead.
    pub anchor: Option<&'a str>,
    /// How long to wait before undoing a change that another device may have made with good
    /// reason.
    pub patience: SignedDuration,
    /// The source shows no events at all, which can also mean that it is being read in again.
    /// Copies are then only deleted after `patience`.
    pub is_doubtful: bool,
}

impl Plan {
    /// Leaves only the first `most` steps, soonest first. Returns whether that left any out.
    pub fn limit(&mut self, most: usize) -> bool {
        self.steps.sort_by_key(|step| step.at);
        let is_over = self.steps.len() > most;
        self.steps.truncate(most);
        is_over
    }

    /// Everything to remember once the steps are done.
    pub fn memories(&self) -> impl Iterator<Item = (&String, Option<&Memory>)> {
        let quiet = self.memories.iter().map(|(tag, one)| (tag, one.as_ref()));
        let steps = self.steps.iter().filter_map(|step| step.memory.as_ref());
        quiet.chain(steps.map(|(tag, memory)| (tag, Some(memory))))
    }
}

/// What two copies have to agree on to count as the same.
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

/// A fingerprint of a copy. `overrides` are those that count; see [`Existing::strays`].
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
    // It has no maps with keys that JSON can't write.
    let json = serde_json::to_vec(&shape).unwrap_or_default();
    let hash = Sha256::digest(json);
    hash[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Existing {
    /// The changed occurrences that make a difference. Google keeps a deleted one around even
    /// when the series leaves it out anyway.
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
            // An error means a rule nobody can expand, which has no end that could be past.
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

/// The copies that nothing wants although they are series that aren't over. Their source may just
/// have ended before the window, which should end the copy rather than delete it.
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
                && !one.is_over(settings.history_before, settings.zone)
        })
        .collect()
}

/// The event as it should be: a copy with the IDs, and whatever else it doesn't decide, of the
/// one that is there.
fn dressed(copy: &Copy, existing: Option<&Existing>, settings: &Settings<'_>) -> Result<Event> {
    let mut event = copy.event.clone();
    let old = existing.map(|existing| &existing.event);
    if let Some(name) = settings.anchor {
        // Without this, two devices in different zones would move it back and forth.
        let name = match old.map(|old| old.time.start_zone()) {
            Some(Zone::Named(old)) => old,
            _ => name,
        };
        anchor(&mut event, name)?;
    }
    if let (Some(known), Some(recurrence)) = (copy.known, &mut event.recurrence)
        && let Some(old) = old.and_then(|old| old.recurrence.as_ref())
    {
        // What the source doesn't say stays as it was found out before.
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
            // The user's own entry isn't a guest, and Google adds it by itself.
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

/// Decides what to write so that the destination has `copies` and no others of this rule.
///
/// `unread` are the source tags of events that are there but couldn't be read. Their copies are
/// left alone. Running this again on the result, with the memories it asks for, does nothing.
pub fn plan(
    copies: Vec<Copy>,
    unread: &HashSet<String>,
    existing: Vec<Existing>,
    memories: &HashMap<String, Memory>,
    settings: &Settings<'_>,
) -> Plan {
    let mut wanted: BTreeMap<String, Copy> = BTreeMap::new();
    for copy in copies {
        let tag = copy.mark.source.clone();
        // Two events that share an identifier can't be told apart on other devices either.
        match wanted.get(&tag) {
            Some(other) if other.is_due || !copy.is_due => {}
            _ => {
                wanted.insert(tag, copy);
            }
        }
    }
    let mut there: BTreeMap<String, Vec<Existing>> = BTreeMap::new();
    for one in existing {
        // The mark can be lost, but the ID can't.
        if let Some(mark) = super::mark_in(&one.event.uid) {
            there.entry(mark.source).or_default().push(one);
        }
    }
    let tags: BTreeSet<String> = wanted
        .keys()
        .chain(there.keys())
        .chain(memories.keys())
        .cloned()
        .collect();

    let mut plan = Plan::default();
    for tag in tags {
        let mut found = there.remove(&tag).unwrap_or_default();
        // Every device keeps the same one.
        found.sort_by(|a, b| {
            (a.event.uid.len(), &a.event.uid).cmp(&(b.event.uid.len(), &b.event.uid))
        });
        let mut found = found.into_iter();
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
        match one.decide(wanted.remove(&one.tag), current, &mut plan) {
            Ok(()) => {}
            // What can't be worked out is as good as unread.
            Err(error) => log::warn!("a mirrored event was left out: {error}"),
        }
    }
    plan
}

/// The decision about a single copy.
struct One<'a> {
    tag: String,
    before: Option<Memory>,
    settings: &'a Settings<'a>,
}

impl One<'_> {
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
                    // The provider's own way of putting what it was given.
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
                if before.is_over(settings.history_before, settings.zone) {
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
        // Nothing new here, so someone else changed the destination. A copy that never arrived is
        // different: Google didn't take its ID, and the next one may work.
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

/// What to do with the copies of a rule that was deleted: remove them, or let go of them.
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
