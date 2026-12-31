//! Persistent assistant state stored in device-local settings (not synced across Macs).
//! Tokens themselves are stored separately in the platform secret store.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use daze_core::Engine;
use daze_core::model::{Calendar, CalendarId, SourceKind};
use daze_core::platform::SecretStore;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::wire::{ClientId, DEFAULT_PORT, Token};
use crate::{Error, Result};

const SETTINGS: &str = "assistants";
const ACTIVITY: &str = "assistant_activity";

const MOST_CLIENTS: usize = 32;
const MOST_ACTIVITY: usize = 50;
const LONGEST_NAME: usize = 60;

fn token_key(id: &str) -> String {
    format!("assistant-token/{id}")
}

/// Permission level granted to an assistant client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    View,
    Edit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub access: Access,
    pub added_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
}

/// Single recorded tool invocation (contains no event data).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub at: Timestamp,
    pub client: String,
    pub tool: String,
    /// True when a mutating tool call succeeded.
    pub changed: bool,
    pub failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Settings {
    pub enabled: bool,
    pub port: u16,
    pub clients: Vec<Client>,
    pub hidden: Vec<Hidden>,
    /// Calendars known to be visible the last time all hidden calendars were present.
    /// Retained only while at least one calendar is hidden.
    pub known: Vec<Known>,
    /// Reminder list IDs explicitly shared with assistants. Stored as an allowlist so recreated
    /// lists under new IDs remain private until re-enabled.
    pub reminder_lists: Vec<String>,
}

/// A calendar hidden from assistants. Persists even if the calendar temporarily disappears so
/// iCloud calendars that return under a new system ID can still be recognized.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Hidden {
    id: CalendarId,
    source: SourceKind,
    /// Provider-assigned identifier, if any.
    remote_id: Option<String>,
    name: String,
    /// Whether a newly appeared calendar already matched this hidden entry.
    found: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Known {
    id: CalendarId,
    remote_id: Option<String>,
}

impl Hidden {
    fn new(calendar: &Calendar) -> Self {
        Self {
            id: calendar.id.clone(),
            source: calendar.source,
            remote_id: calendar.remote_id.clone(),
            name: calendar.name.clone(),
            found: false,
        }
    }

    /// Checks whether a newly appeared calendar matches this hidden calendar under a new ID.
    fn may_be(&self, calendar: &Calendar) -> bool {
        self.source == calendar.source
            && (self.source == SourceKind::Birthdays
                || self.name == calendar.name
                || (self.remote_id.is_some() && self.remote_id == calendar.remote_id))
    }
}

impl Known {
    fn new(calendar: &Calendar) -> Self {
        Self {
            id: calendar.id.clone(),
            remote_id: calendar.remote_id.clone(),
        }
    }
}

/// Effective assistant visibility for the current set of calendars.
pub(crate) struct Sharing {
    pub shared: Vec<Calendar>,
    /// Calendars explicitly hidden by the user.
    pub hidden: Vec<CalendarId>,
    /// Calendars held back pending user confirmation because they may be a missing hidden iCloud
    /// calendar under a new ID.
    pub undecided: Vec<CalendarId>,
}

impl Settings {
    fn is_hidden(&self, calendar: &Calendar) -> bool {
        self.hidden.iter().any(|hidden| hidden.id == calendar.id)
    }

    /// Classifies calendars into shared, hidden, and undecided sets and updates tracking metadata.
    ///
    /// While a hidden iCloud calendar is missing, unrecognized iCloud calendars are automatically
    /// re-hidden if they match by name or `remote_id`, and otherwise marked undecided until the
    /// user chooses. Other sources preserve stable IDs, except feeds and local calendars which
    /// match by name if deleted and recreated.
    fn sort(&mut self, calendars: Vec<Calendar>) -> Sharing {
        for calendar in &calendars {
            for hidden in self.hidden.iter_mut().filter(|it| it.id == calendar.id) {
                *hidden = Hidden::new(calendar);
            }
        }
        let missing: Vec<usize> = (0..self.hidden.len())
            .filter(|at| {
                let hidden = &self.hidden[*at];
                !hidden.found && !calendars.iter().any(|calendar| calendar.id == hidden.id)
            })
            .collect();
        for calendar in &calendars {
            if self.is_hidden(calendar) || self.known.contains(&Known::new(calendar)) {
                continue;
            }
            let mut is_found = false;
            for at in &missing {
                if self.hidden[*at].may_be(calendar) {
                    self.hidden[*at].found = true;
                    is_found = true;
                }
            }
            if is_found {
                self.hidden.push(Hidden::new(calendar));
            }
        }
        let is_missing = |at: &usize| {
            let hidden = &self.hidden[*at];
            !hidden.found && hidden.source == SourceKind::ICloud
        };
        let is_wary = missing.iter().any(is_missing);

        let mut sharing = Sharing {
            shared: Vec::new(),
            hidden: Vec::new(),
            undecided: Vec::new(),
        };
        for calendar in calendars {
            if self.is_hidden(&calendar) {
                sharing.hidden.push(calendar.id);
            } else if is_wary
                && calendar.source == SourceKind::ICloud
                && !self.known.contains(&Known::new(&calendar))
            {
                sharing.undecided.push(calendar.id);
            } else {
                sharing.shared.push(calendar);
            }
        }
        if self.hidden.is_empty() {
            self.known.clear();
        } else if !is_wary {
            self.known = sharing.shared.iter().map(Known::new).collect();
        }
        sharing
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            clients: Vec::new(),
            hidden: Vec::new(),
            known: Vec::new(),
            reminder_lists: Vec::new(),
        }
    }
}

pub(crate) struct Book {
    engine: Arc<Engine>,
    secrets: Arc<dyn SecretStore>,
    settings: Mutex<Settings>,
    activity: Mutex<VecDeque<Activity>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Guarded state cannot be left partially updated after a panic.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Book {
    /// Loads assistant settings. Fails if settings cannot be read so hidden-calendar rules are
    /// never silently dropped.
    pub fn open(engine: Arc<Engine>, secrets: Arc<dyn SecretStore>) -> Result<Self> {
        let settings = engine.device_setting(SETTINGS)?.unwrap_or_default();
        let activity = engine.device_setting(ACTIVITY).ok().flatten();
        Ok(Self {
            engine,
            secrets,
            settings: Mutex::new(settings),
            activity: Mutex::new(activity.unwrap_or_default()),
        })
    }

    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn activity(&self) -> Vec<Activity> {
        lock(&self.activity).iter().cloned().collect()
    }

    /// Persists settings changes to storage before updating in-memory state.
    pub fn change<T>(&self, change: impl FnOnce(&mut Settings) -> Result<T>) -> Result<T> {
        let mut settings = lock(&self.settings);
        let mut next = settings.clone();
        let value = change(&mut next)?;
        if next != *settings {
            self.engine.set_device_setting(SETTINGS, &next)?;
            *settings = next;
        }
        Ok(value)
    }

    /// Resolves the calendars visible to assistants. Fails closed rather than exposing unverified
    /// calendars.
    pub fn sharing(&self) -> Result<Sharing> {
        let calendars = self.engine.calendars()?;
        self.change(|settings| Ok(settings.sort(calendars)))
    }

    /// Updates a calendar's hidden state, also resolving undecided calendars.
    pub fn set_hidden(&self, id: &CalendarId, hidden: bool) -> Result<()> {
        let calendars = self.engine.calendars()?;
        let calendar = calendars
            .iter()
            .find(|calendar| calendar.id == *id)
            .cloned();
        self.change(|settings| {
            settings.sort(calendars.clone());
            settings.hidden.retain(|other| other.id != *id);
            settings.known.retain(|other| other.id != *id);
            match calendar {
                Some(calendar) if hidden => settings.hidden.push(Hidden::new(&calendar)),
                Some(calendar) => settings.known.push(Known::new(&calendar)),
                None if hidden => {
                    return Err(daze_core::Error::NotFound(format!("calendar {id}")).into());
                }
                None => {}
            }
            // Snapshot visible calendars now in case the hidden calendar disappears later.
            settings.sort(calendars);
            Ok(())
        })
    }

    /// Shares or unshares a reminder list. Sharing requires the list to exist; unsharing always
    /// succeeds.
    pub fn set_reminder_list_shared(&self, id: &str, shared: bool) -> Result<()> {
        if shared {
            let lists = self.engine.reminder_settings()?.lists;
            if !lists.iter().any(|list| list.id == id) {
                return Err(daze_core::Error::NotFound(format!("reminder list {id}")).into());
            }
        }
        self.change(|settings| {
            settings.reminder_lists.retain(|other| other != id);
            if shared {
                settings.reminder_lists.push(id.to_string());
            }
            Ok(())
        })
    }

    pub fn add_client(&self, name: &str, access: Access) -> Result<(Client, Token)> {
        let name: String = name.trim().chars().take(LONGEST_NAME).collect();
        if name.is_empty() {
            return Err(Error::NoName);
        }
        let token = Token::generate()?;
        let client = Client {
            id: token.id.as_str().to_string(),
            name,
            access,
            added_at: self.engine.now(),
            last_used_at: None,
        };
        let key = token_key(&client.id);
        self.secrets.set(&key, token.text().as_bytes())?;
        let added = self.change(|settings| {
            if settings.clients.len() >= MOST_CLIENTS {
                return Err(Error::TooManyClients);
            }
            settings.clients.push(client.clone());
            Ok(())
        });
        if let Err(error) = added {
            let _ = self.secrets.delete(&key);
            return Err(error);
        }
        Ok((client, token))
    }

    /// Removes a client immediately, even if deleting its stored token fails.
    pub fn remove_client(&self, id: &str) -> Result<()> {
        self.change(|settings| {
            let before = settings.clients.len();
            settings.clients.retain(|client| client.id != id);
            if settings.clients.len() == before {
                return Err(Error::UnknownClient);
            }
            Ok(())
        })?;
        if self.secrets.delete(&token_key(id)).is_err() {
            log::warn!("failed to delete token for removed assistant");
        }
        Ok(())
    }

    /// Loads the token for an active client from the secret store (may block).
    pub fn token(&self, id: &ClientId) -> Option<Token> {
        self.access(id.as_str())?;
        let stored = match self.secrets.get(&token_key(id.as_str())) {
            Ok(stored) => stored?,
            Err(_) => {
                log::warn!("failed to read assistant token");
                return None;
            }
        };
        Token::parse(std::str::from_utf8(&stored).ok()?).filter(|token| token.id == *id)
    }

    /// Returns `None` if the client has been removed.
    pub fn access(&self, id: &str) -> Option<Access> {
        let settings = lock(&self.settings);
        let client = settings.clients.iter().find(|client| client.id == id)?;
        Some(client.access)
    }

    /// Records a tool invocation. Storage errors are logged without failing the tool call.
    pub fn note(&self, id: &str, tool: &str, changed: bool, failed: bool) {
        let at = self.engine.now();
        let mut name = None;
        let noted = self.change(|settings| {
            if let Some(client) = settings.clients.iter_mut().find(|client| client.id == id) {
                client.last_used_at = Some(at);
                name = Some(client.name.clone());
            }
            Ok(())
        });
        let Some(client) = name else { return };
        let mut activity = lock(&self.activity);
        activity.push_front(Activity {
            at,
            client,
            tool: tool.to_string(),
            changed,
            failed,
        });
        activity.truncate(MOST_ACTIVITY);
        let stored = self.engine.set_device_setting(ACTIVITY, &*activity);
        if noted.is_err() || stored.is_err() {
            log::warn!("failed to store assistant activity");
        }
    }

    pub fn clear_activity(&self) -> Result<()> {
        let mut activity = lock(&self.activity);
        self.engine
            .set_device_setting(ACTIVITY, &VecDeque::<Activity>::new())?;
        activity.clear();
        Ok(())
    }
}
