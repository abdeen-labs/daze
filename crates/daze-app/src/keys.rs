//! Cross-device stable calendar keys.
//!
//! | Source | Stable key |
//! | --- | --- |
//! | Local, Google | calendar ID (identical across all devices) |
//! | Link | hash of the feed URL |
//! | Birthdays | `birthdays` (at most one per device; title is localized) |
//! | iCloud | `icloud:<title>` |
//! | iCloud (duplicate title) | `icloud+color:<#RRGGBB>:<title>` |
//!
//! # iCloud calendars
//!
//! EventKit assigns device-local calendar identifiers. Only title and color are synced
//! consistently across devices by iCloud; account names are opaque ("iCloud") and event
//! sets can be empty or shared from external calendars.
//!
//! Therefore, iCloud calendars are keyed by title, escalating permanently to
//! `icloud+color:` once any device observes duplicate titles (propagated via uploaded
//! preference keys). Escalation is sticky because one device cannot know what duplicates
//! exist on other devices.
//!
//! **Two iCloud calendars with the same title and color share a key.** Their alerts are
//! published together and their per-calendar preferences are not synced due to ambiguity.
//! Because settings only apply when a calendar is the sole holder of its key, a shared
//! lookalike calendar cannot hijack an existing calendar's preferences. Changing either
//! calendar's title or color resolves the collision.
//!
//! # Security boundary for title/color keys
//!
//! An external user sharing an iCloud calendar controls its title and color. Only display
//! and notification settings (alerts, visibility, alert rule membership) are keyed this
//! way—they affect local presentation only and never write event data to the calendar.
//! Mirroring rules also resolve their source calendar by title/color on initial sync: rules only
//! read from the source, and once bound to a calendar on this device, the rule retains that binding.
//!
//! **The synced default calendar must never use a title/color key**, since writing new
//! events to a lookalike shared calendar would leak them. Only calendars with a stable,
//! unforgeable ID ([`has_identity`]) sync as default; iCloud default selections remain
//! device-local (see `daze_core::engine::Engine::set_default_calendar`).
//!
//! Title or color renames migrate records to the new key; see `Mirror::note_keys`.

use std::collections::{BTreeMap, BTreeSet};

use daze_core::engine::Engine;
use daze_core::model::{Calendar, CalendarId, SourceKind};
use daze_core::store::StoreTransaction;

use crate::state::{read, space, write};

pub(crate) struct Keys {
    pub calendars: Vec<Calendar>,
    by_id: BTreeMap<CalendarId, String>,
    by_key: BTreeMap<String, Vec<CalendarId>>,
}

impl Keys {
    pub fn load(engine: &Engine, tx: &StoreTransaction) -> daze_core::Result<Self> {
        let mut keys = Self {
            calendars: tx.calendars()?,
            by_id: BTreeMap::new(),
            by_key: BTreeMap::new(),
        };
        // Exclude Google calendars pending remote deletion.
        keys.calendars.retain(|calendar| {
            let google = calendar.google.as_ref();
            !google.is_some_and(|google| google.removing)
        });
        let mut titles = BTreeSet::new();
        for calendar in &keys.calendars {
            if calendar.source == SourceKind::ICloud && !titles.insert(&calendar.name) {
                note_shared_title(tx, &calendar.name)?;
            }
        }
        for calendar in &keys.calendars {
            let Some(key) = stable_key(engine, tx, calendar)? else {
                continue;
            };
            keys.by_id.insert(calendar.id.clone(), key.clone());
            keys.by_key
                .entry(key)
                .or_default()
                .push(calendar.id.clone());
        }
        Ok(keys)
    }

    pub fn of(&self, id: &CalendarId) -> Option<&String> {
        self.by_id.get(id)
    }

    pub fn calendar(&self, id: &CalendarId) -> Option<&Calendar> {
        self.calendars.iter().find(|calendar| calendar.id == *id)
    }

    /// Returns all local calendar IDs mapped to `key`.
    pub fn ids(&self, key: &str) -> &[CalendarId] {
        self.by_key.get(key).map_or(&[], Vec::as_slice)
    }

    /// Returns the sole calendar mapped to `key`, or `None` if zero or multiple match.
    pub fn only(&self, key: &str) -> Option<&Calendar> {
        match self.ids(key) {
            [id] => self.calendar(id),
            _ => None,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Vec<CalendarId>)> {
        self.by_key.iter()
    }

    pub fn all(&self) -> &BTreeMap<CalendarId, String> {
        &self.by_id
    }

    /// Inserts or replaces a local calendar entry.
    pub fn add_local(&mut self, calendar: Calendar) {
        let id = calendar.id.clone();
        if self.by_id.insert(id.clone(), id.0.clone()).is_none() {
            self.by_key
                .entry(id.0.clone())
                .or_default()
                .push(id.clone());
        }
        self.calendars.retain(|other| other.id != id);
        self.calendars.push(calendar);
    }

    /// Replaces a calendar whose key stays the same.
    pub fn replace(&mut self, calendar: Calendar) {
        for other in &mut self.calendars {
            if other.id == calendar.id {
                *other = calendar;
                return;
            }
        }
    }

    pub fn retain(&mut self, keep: impl Fn(&CalendarId) -> bool) {
        self.calendars.retain(|calendar| keep(&calendar.id));
        self.by_id.retain(|id, _| keep(id));
        self.by_key.retain(|_, ids| {
            ids.retain(&keep);
            !ids.is_empty()
        });
    }

    /// Returns stable keys for all visible Google calendars.
    pub fn google(&self) -> Vec<String> {
        self.calendars
            .iter()
            .filter(|calendar| {
                let google = calendar.google.as_ref();
                google.is_some_and(|google| !google.hidden)
            })
            .filter_map(|calendar| self.of(&calendar.id).cloned())
            .collect()
    }
}

/// Returns true if the calendar has a globally stable, unforgeable identifier.
pub(crate) fn has_identity(calendar: &Calendar) -> bool {
    matches!(calendar.source, SourceKind::Local | SourceKind::Google)
}

const BIRTHDAYS: &str = "birthdays";
const WITH_COLOR: &str = "icloud+color:";

fn note_shared_title(tx: &StoreTransaction, title: &str) -> daze_core::Result<()> {
    tx.put_state(space::TITLES, title, b"")
}

/// Records title disambiguation learned from another device's `icloud+color:` key.
pub(crate) fn learn_from(tx: &StoreTransaction, key: &str) -> daze_core::Result<()> {
    let rest = key.strip_prefix(WITH_COLOR);
    match rest.and_then(|rest| rest.split_once(':')) {
        Some((_, title)) => note_shared_title(tx, title),
        None => Ok(()),
    }
}

/// Computes a calendar's stable key, or `None` for a link calendar whose feed URL is missing.
fn stable_key(
    engine: &Engine,
    tx: &StoreTransaction,
    calendar: &Calendar,
) -> daze_core::Result<Option<String>> {
    let id = &calendar.id;
    Ok(match calendar.source {
        SourceKind::Local | SourceKind::Google => Some(id.0.clone()),
        SourceKind::Birthdays => Some(BIRTHDAYS.to_string()),
        SourceKind::ICloud => Some(match tx.state(space::TITLES, &calendar.name)? {
            None => format!("icloud:{}", calendar.name),
            // Place title last so arbitrary characters in the title cannot spoof key prefixes.
            Some(_) => {
                let color = calendar.color.to_ascii_uppercase();
                format!("{WITH_COLOR}{color}:{}", calendar.name)
            }
        }),
        SourceKind::Link => match read(tx, space::FEEDS, id.as_str())? {
            Some(key) => Some(key),
            None => match engine.feed_name(id) {
                Ok(name) => {
                    let key = format!("link:{name}");
                    write(tx, space::FEEDS, id.as_str(), &key)?;
                    Some(key)
                }
                Err(daze_core::Error::InvalidData(_)) => None,
                Err(error) => return Err(error),
            },
        },
    })
}
