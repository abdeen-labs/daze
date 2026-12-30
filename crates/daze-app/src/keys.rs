//! Stable keys: what the user's devices call a calendar among themselves.
//!
//! | Source | Stable key |
//! | --- | --- |
//! | Daze's own, Google | the calendar's ID, which is the same on every device |
//! | link | a hash of the feed's address |
//! | iCloud | `icloud:` and the calendar's title |
//! | iCloud, if several have the title | `icloud+color:`, the color, `:` and the title |
//!
//! # iCloud calendars
//!
//! The system gives an iCloud calendar an identifier that only this device knows. Its title and
//! color are what iCloud keeps the same on the user's devices. The account doesn't help: Daze sees
//! only the one the system calls "iCloud". Nor do the events, although their identifiers are the
//! same everywhere: which ones a device has changes all the time, a calendar can be empty, and
//! whoever shares one with the user can copy them from another.
//!
//! So the title names a calendar, and the color too where the title isn't enough. That is so on
//! every device as soon as one of them has seen two calendars with that title, which the others
//! learn from the key of the preferences it uploads. It then stays so, even if one of the two goes
//! away, because a device can't know what the others see.
//!
//! **Two with the same title and color have the same key.** Their alerts are published together,
//! and what the user set for one of them isn't synced, because it isn't known which one it is on
//! another device. Someone who shares a calendar that looks like one of the user's gets no
//! further than that: it never takes the other's place, since settings are taken over only by a
//! calendar that is alone with its key. Giving one another color or title settles it.
//!
//! # What may go by title and color
//!
//! Anyone who shares a calendar with the user chooses its title and color, and can wait for one of
//! the user's to go away. So under these keys only go alerts, visibility and the calendars of a
//! rule. They change how the user's own devices show and announce events, and write nothing
//! anywhere. A look-alike that inherits them learns nothing.
//!
//! **Where new events go must never go by it**, because whoever shares the calendar would read
//! them. The synced choice names only a calendar with an ID ([`has_identity`]). The choice of an
//! iCloud calendar stays on the device where it was made: see
//! `daze_core::engine::Engine::set_default_calendar`.
//!
//! When the title or the color changes, everything under the old key moves to the new one: see
//! `Mirror::note_keys`.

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
        // One that the user deleted at Google, and that is only waiting for Google to hear it.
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

    /// The calendars on this device with this key, by ID.
    pub fn ids(&self, key: &str) -> &[CalendarId] {
        self.by_key.get(key).map_or(&[], Vec::as_slice)
    }

    /// The calendar with this key, if there is just one.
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

    /// Adds one of Daze's own calendars, or replaces it.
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

    /// The keys of the Google calendars.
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

/// Whether a calendar's ID is the same on every device, and nobody else can choose it.
pub(crate) fn has_identity(calendar: &Calendar) -> bool {
    matches!(calendar.source, SourceKind::Local | SourceKind::Google)
}

const WITH_COLOR: &str = "icloud+color:";

fn note_shared_title(tx: &StoreTransaction, title: &str) -> daze_core::Result<()> {
    tx.put_state(space::TITLES, title, b"")
}

/// Learns from a key that another device uses whether a title isn't enough to go by.
pub(crate) fn learn_from(tx: &StoreTransaction, key: &str) -> daze_core::Result<()> {
    let rest = key.strip_prefix(WITH_COLOR);
    match rest.and_then(|rest| rest.split_once(':')) {
        Some((_, title)) => note_shared_title(tx, title),
        None => Ok(()),
    }
}

/// `None` for a feed whose address is lost.
fn stable_key(
    engine: &Engine,
    tx: &StoreTransaction,
    calendar: &Calendar,
) -> daze_core::Result<Option<String>> {
    let id = &calendar.id;
    Ok(match calendar.source {
        SourceKind::Local | SourceKind::Google => Some(id.0.clone()),
        SourceKind::ICloud => Some(match tx.state(space::TITLES, &calendar.name)? {
            None => format!("icloud:{}", calendar.name),
            // The title comes last, so whatever is in it can't make it look like another key.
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
