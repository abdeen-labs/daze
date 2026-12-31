//! System reminders (Apple Reminders) across all accounts on the device.
//!
//! Daze does not store reminders locally: iCloud handles sync and the OS handles notifications.
//! This module interprets [`SystemReminderStore`] fields and converts edits into minimal field
//! diffs so unsupported or hidden system fields (subtasks, tags, flags, attachments, locations,
//! start dates) are preserved.
//!
//! System behavior:
//!
//! - A repeating reminder exists as a single current instance. Completing it advances that
//!   reminder to the next due date under the same identifier and creates a completed copy with a
//!   new identifier. Future instances are not materialized.
//! - A due time alone does not trigger a notification. Apple Reminders attaches an alarm at the
//!   due time, and Daze mirrors that behavior; see [`edit`].

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};

use crate::engine::{Query, Repeat, shown_repeat, web_url};
use crate::error::{DraftField, Error, Result};
use crate::model::Recurrence;
use crate::platform::{
    SystemAccess, SystemReminder, SystemReminderChange, SystemReminderEdit, SystemReminderList,
    SystemReminderStore,
};
use crate::recur::rrule_from_system;

mod due;
mod edit;

use due::Due;
pub use due::{Device, ReminderDue};

/// Cutoff age for fetching completed reminders to avoid loading years of history.
const COMPLETED_FOR: SignedDuration = SignedDuration::from_hours(366 * 24);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderList {
    pub id: String,
    pub title: String,
    pub color: String,
    /// Reminders can only move between lists within the same account.
    pub account_id: String,
    pub account: String,
    pub can_edit: bool,
    pub is_visible: bool,
    /// Default destination for new reminders.
    pub is_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReminderPriority {
    None,
    Low,
    Medium,
    High,
}

impl ReminderPriority {
    fn read(value: i32) -> Self {
        match value {
            1..=4 => Self::High,
            5 => Self::Medium,
            6..=9 => Self::Low,
            _ => Self::None,
        }
    }

    fn write(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Low => 9,
            Self::Medium => 5,
            Self::High => 1,
        }
    }

    /// Sort rank with highest priority first.
    fn rank(self) -> u8 {
        match self {
            Self::High => 0,
            Self::Medium => 1,
            Self::Low => 2,
            Self::None => 3,
        }
    }
}

/// Reminder summary for display in the calendar UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderItem {
    pub id: String,
    /// Identifies the current instance of a repeating reminder so actions targeting a completed
    /// instance do not apply to the next one.
    pub key: String,
    pub list_id: String,
    pub title: String,
    /// Hex color of the containing list.
    pub color: String,
    pub due: Option<ReminderDue>,
    /// Resolved timestamp for a timed due date.
    pub due_at: Option<Timestamp>,
    /// Timestamp when the reminder becomes overdue, or `None` if completed or undated.
    pub overdue_from: Option<Timestamp>,
    pub is_completed: bool,
    pub repeats: bool,
    pub priority: ReminderPriority,
    pub can_edit: bool,
}

/// Grouped reminders for the overview panel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReminderOverview {
    /// Incomplete reminders due before today, oldest first.
    pub overdue: Vec<ReminderItem>,
    pub today: Vec<ReminderItem>,
    /// Incomplete reminders without a due date.
    pub undated: Vec<ReminderItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderDetail {
    pub item: ReminderItem,
    pub notes: Option<String>,
    /// Validated `http`/`https` URL safe to open.
    pub url: Option<String>,
    pub repeat: Repeat,
    pub completed_at: Option<Timestamp>,
}

/// Editable fields for creating or updating a reminder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderDraft {
    /// `None` for a new reminder.
    pub id: Option<String>,
    /// Target instance key; see [`ReminderItem::key`].
    pub key: String,
    pub list_id: String,
    pub title: String,
    pub notes: Option<String>,
    pub url: Option<String>,
    pub due: Option<ReminderDue>,
    /// [`Repeat::Custom`] preserves the existing recurrence rule unchanged.
    pub repeat: Repeat,
    pub priority: ReminderPriority,
}

/// Per-device list visibility and default preferences.
#[derive(Debug, Clone, Default)]
pub struct ListChoices {
    pub hidden: Vec<String>,
    pub default: Option<String>,
    pub shows_completed: bool,
}

/// Cached reminder state to avoid querying EventKit on every calendar read.
#[derive(Default)]
struct Snapshot {
    lists: Vec<SystemReminderList>,
    default_list: Option<String>,
    open: Vec<SystemReminder>,
    /// Loaded lazily only when completed reminders are shown.
    completed: Option<Vec<SystemReminder>>,
}

#[derive(Default)]
pub struct Reminders {
    system: Mutex<Option<Arc<dyn SystemReminderStore>>>,
    snapshot: Mutex<Option<Snapshot>>,
    /// Serializes read-modify-write reminder mutations.
    changing: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Reminders {
    pub fn set_system(&self, system: Arc<dyn SystemReminderStore>) {
        *lock(&self.system) = Some(system);
        self.forget();
    }

    /// Invalidates the cached snapshot after external reminder changes.
    pub fn forget(&self) {
        *lock(&self.snapshot) = None;
    }

    /// Returns the system store if full reminder access is granted.
    fn system(&self) -> Option<Arc<dyn SystemReminderStore>> {
        let system = lock(&self.system).clone();
        system.filter(|system| system.access() == SystemAccess::Full)
    }

    fn writable(&self) -> Result<Arc<dyn SystemReminderStore>> {
        self.system()
            .ok_or_else(|| Error::ReadOnly("no access to reminders".to_string()))
    }

    /// Runs `work` against the cached snapshot, loading it if needed. Returns empty state without
    /// access.
    fn with_snapshot<T>(
        &self,
        shows_completed: bool,
        now: Timestamp,
        work: impl FnOnce(&Snapshot) -> T,
    ) -> Result<T> {
        let Some(system) = self.system() else {
            self.forget();
            return Ok(work(&Snapshot::default()));
        };
        let mut slot = lock(&self.snapshot);
        let mut snapshot = match slot.take() {
            Some(snapshot) => snapshot,
            None => Snapshot {
                lists: system.lists()?,
                default_list: system.default_list()?,
                open: system.open_reminders()?,
                completed: None,
            },
        };
        if shows_completed && snapshot.completed.is_none() {
            let since = now.checked_sub(COMPLETED_FOR).unwrap_or(Timestamp::MIN);
            snapshot.completed = Some(system.completed_reminders(since)?);
        }
        Ok(work(slot.insert(snapshot)))
    }

    pub fn lists(&self, choices: &ListChoices, now: Timestamp) -> Result<Vec<ReminderList>> {
        self.with_snapshot(false, now, |snapshot| shown_lists(snapshot, choices))
    }

    /// Returns visible reminders matching `includes`, sorted for display.
    fn items(
        &self,
        choices: &ListChoices,
        device: &Device,
        now: Timestamp,
        includes: impl Fn(&SystemReminder) -> bool,
    ) -> Result<Vec<ReminderItem>> {
        let mut items = self.with_snapshot(choices.shows_completed, now, |snapshot| {
            let completed = snapshot
                .completed
                .iter()
                .flatten()
                .filter(|_| choices.shows_completed);
            let all = snapshot.open.iter().chain(completed);
            all.filter(|one| !choices.hidden.contains(&one.list_id))
                .filter(|one| includes(one))
                .filter_map(|one| {
                    let list = snapshot.lists.iter().find(|list| list.id == one.list_id)?;
                    Some(item(one, list, device))
                })
                .collect::<Vec<_>>()
        })?;
        items.sort_by_cached_key(order);
        Ok(items)
    }

    /// Returns reminders due within `[first, end)` in the device's time zone.
    pub fn due_between(
        &self,
        first: Date,
        end: Date,
        choices: &ListChoices,
        device: &Device,
        now: Timestamp,
    ) -> Result<Vec<ReminderItem>> {
        let mut items = self.items(choices, device, now, |one| one.due.is_some())?;
        items.retain(|item| {
            item.due
                .is_some_and(|due| (first..end).contains(&due.date()))
        });
        Ok(items)
    }

    pub fn overview(
        &self,
        choices: &ListChoices,
        device: &Device,
        now: Timestamp,
    ) -> Result<ReminderOverview> {
        let today = crate::model::to_civil(now, &device.zone).date();
        let mut overview = ReminderOverview::default();
        for item in self.items(choices, device, now, |_| true)? {
            let group = match item.due.map(ReminderDue::date) {
                Some(date) if date == today => &mut overview.today,
                Some(date) if date < today && !item.is_completed => &mut overview.overdue,
                None if !item.is_completed => &mut overview.undated,
                _ => continue,
            };
            group.push(item);
        }
        Ok(overview)
    }

    /// Matches reminders containing all query words in title or notes, with open reminders first.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
        choices: &ListChoices,
        device: &Device,
        now: Timestamp,
    ) -> Result<Vec<ReminderItem>> {
        let query = Query::new(query);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let mut found = self.items(choices, device, now, |one| {
            query.matches(&one.title, None, one.notes.as_deref(), &[])
        })?;
        found.sort_by_key(|item| item.is_completed);
        found.truncate(limit);
        Ok(found)
    }

    // ----- Single reminder -----

    /// Fetches a single reminder directly from the system store rather than the cached snapshot.
    fn find(&self, id: &str) -> Result<(SystemReminder, SystemReminderList)> {
        let missing = || Error::NotFound(format!("reminder {id}"));
        let system = self.system().ok_or_else(missing)?;
        let reminder = system.find_reminder(id)?.ok_or_else(missing)?;
        let mut lists = system.lists()?.into_iter();
        let list = lists.find(|list| list.id == reminder.list_id);
        Ok((reminder, list.ok_or_else(missing)?))
    }

    /// Fetches a reminder for mutation, failing if a repeating reminder has already advanced past
    /// `key`.
    fn find_instance(&self, id: &str, key: &str) -> Result<(SystemReminder, SystemReminderList)> {
        let (reminder, list) = self.find(id)?;
        if !reminder.rules.is_empty() && key_of(&reminder) != key {
            return Err(Error::NotFound(format!("instance {key} of reminder {id}")));
        }
        check_editable(&list)?;
        Ok((reminder, list))
    }

    pub fn detail(&self, id: &str, device: &Device) -> Result<ReminderDetail> {
        let (reminder, list) = self.find(id)?;
        Ok(ReminderDetail {
            item: item(&reminder, &list, device),
            notes: reminder.notes.clone(),
            url: safe_url(&reminder),
            repeat: repeat_of(&reminder, device),
            completed_at: reminder.completed_at,
        })
    }

    pub fn new_draft(
        &self,
        due: Option<ReminderDue>,
        choices: &ListChoices,
        now: Timestamp,
    ) -> Result<ReminderDraft> {
        let lists = self.lists(choices, now)?;
        let list = lists.into_iter().find(|list| list.is_default);
        Ok(ReminderDraft {
            id: None,
            key: String::new(),
            list_id: list
                .ok_or_else(|| Error::NotFound("no writable reminder list available".to_string()))?
                .id,
            title: String::new(),
            notes: None,
            url: None,
            due,
            repeat: Repeat::None,
            priority: ReminderPriority::None,
        })
    }

    pub fn draft(&self, id: &str, device: &Device) -> Result<ReminderDraft> {
        let (reminder, _) = self.find(id)?;
        Ok(ReminderDraft {
            id: Some(reminder.id.clone()),
            key: key_of(&reminder),
            list_id: reminder.list_id.clone(),
            title: reminder.title.clone(),
            notes: reminder.notes.clone(),
            url: safe_url(&reminder),
            due: due_of(&reminder).map(|due| due.here(&device.zone)),
            repeat: repeat_of(&reminder, device),
            priority: ReminderPriority::read(reminder.priority),
        })
    }

    /// Persists only fields that changed between `original` and `draft`, preserving concurrent
    /// external edits to untouched fields. Returns the saved reminder ID.
    pub fn save(
        &self,
        draft: &ReminderDraft,
        original: Option<&ReminderDraft>,
        device: &Device,
    ) -> Result<String> {
        let _changing = lock(&self.changing);
        let system = self.writable()?;
        let (id, current) = match (&draft.id, original) {
            (None, _) => (None, None),
            (Some(id), Some(original)) => {
                let (current, list) =
                    if draft.due != original.due || !draft.repeat.is_same(&original.repeat) {
                        self.find_instance(id, &draft.key)?
                    } else {
                        self.find(id)?
                    };
                check_editable(&list)?;
                (Some(id.clone()), Some((current, list, original)))
            }
            (Some(_), None) => {
                return Err(Error::InvalidData(
                    "reminder draft is missing its original".into(),
                ));
            }
        };
        let lists = system.lists()?;
        let changes = edit::changes(draft, current.as_ref(), &lists, device)?;
        if let (Some(id), true) = (&id, changes.is_empty()) {
            return Ok(id.clone());
        }
        self.apply(&*system, id, changes)
    }

    /// Moves a reminder to a new due date or time along with its due-time alarm.
    pub fn reschedule(&self, id: &str, key: &str, due: ReminderDue, device: &Device) -> Result<()> {
        let _changing = lock(&self.changing);
        let system = self.writable()?;
        let (reminder, _) = self.find_instance(id, key)?;
        let before = due_of(&reminder);
        let changes = edit::due_changes(before.as_ref(), Some(due), &reminder.alarms, device)?;
        if changes.is_empty() {
            return Ok(());
        }
        self.apply(&*system, Some(id.to_string()), changes)
            .map(|_| ())
    }

    /// Marks a reminder complete or incomplete. No-op if a repeating reminder has already advanced
    /// past `key` (for example, completed on another device).
    pub fn set_completed(&self, id: &str, key: &str, is_completed: bool) -> Result<()> {
        let _changing = lock(&self.changing);
        let system = self.writable()?;
        let (reminder, list) = self.find(id)?;
        check_editable(&list)?;
        let has_moved_on = !reminder.rules.is_empty() && key_of(&reminder) != key;
        if reminder.is_completed == is_completed || has_moved_on {
            return Ok(());
        }
        let changes = vec![SystemReminderChange::Completed(is_completed)];
        self.apply(&*system, Some(id.to_string()), changes)
            .map(|_| ())
    }

    /// Deletes a reminder and any future occurrences if it repeats.
    pub fn delete(&self, id: &str) -> Result<()> {
        let _changing = lock(&self.changing);
        let system = self.writable()?;
        let (_, list) = self.find(id)?;
        check_editable(&list)?;
        let removed = system.remove_reminder(id);
        self.forget();
        Ok(removed?)
    }

    fn apply(
        &self,
        system: &dyn SystemReminderStore,
        id: Option<String>,
        changes: Vec<SystemReminderChange>,
    ) -> Result<String> {
        let saved = system.save_reminder(&SystemReminderEdit { id, changes });
        self.forget();
        Ok(saved?.id)
    }
}

fn check_editable(list: &SystemReminderList) -> Result<()> {
    if list.allows_changes {
        return Ok(());
    }
    Err(Error::ReadOnly(format!("reminder list {}", list.id)))
}

fn shown_lists(snapshot: &Snapshot, choices: &ListChoices) -> Vec<ReminderList> {
    let editable = || snapshot.lists.iter().filter(|list| list.allows_changes);
    let visible = || editable().filter(|list| !choices.hidden.contains(&list.id));
    let is = |id: &Option<String>, list: &SystemReminderList| id.as_ref() == Some(&list.id);
    // Prefer a visible writable list as default unless the user explicitly selected a hidden one.
    let default = editable()
        .find(|list| is(&choices.default, list))
        .or_else(|| visible().find(|list| is(&snapshot.default_list, list)))
        .or_else(|| visible().next())
        .or_else(|| editable().next())
        .map(|list| list.id.clone());
    let mut lists: Vec<_> = snapshot
        .lists
        .iter()
        .map(|list| ReminderList {
            id: list.id.clone(),
            title: list.title.clone(),
            color: list.color.clone(),
            account_id: list.account_id.clone(),
            account: list.account.clone(),
            can_edit: list.allows_changes,
            is_visible: !choices.hidden.contains(&list.id),
            is_default: Some(&list.id) == default.as_ref(),
        })
        .collect();
    lists.sort_by_cached_key(|list| {
        let lower = |text: &str| text.to_lowercase();
        (
            lower(&list.account),
            list.account_id.clone(),
            lower(&list.title),
            list.id.clone(),
        )
    });
    lists
}

fn due_of(reminder: &SystemReminder) -> Option<Due> {
    reminder.due.as_ref().and_then(Due::read)
}

fn key_of(reminder: &SystemReminder) -> String {
    due_of(reminder).map(|due| due.key()).unwrap_or_default()
}

fn safe_url(reminder: &SystemReminder) -> Option<String> {
    reminder
        .url
        .as_deref()
        .and_then(web_url)
        .map(str::to_string)
}

/// EventKit evaluates only the first recurrence rule.
fn repeat_of(reminder: &SystemReminder, device: &Device) -> Repeat {
    let (Some(rule), Some(due)) = (reminder.rules.first(), due_of(reminder)) else {
        return Repeat::None;
    };
    let Ok(start) = due.as_event_time() else {
        return Repeat::None;
    };
    let rules = match rrule_from_system(rule, &start, &device.zone) {
        Ok(rule) => vec![rule],
        // Keep showing as repeating with a custom rule if conversion fails.
        Err(_) => vec![],
    };
    let recurrence = Recurrence {
        rules,
        exclusion_rules: vec![],
        extra_dates: vec![],
        excluded_dates: vec![],
    };
    shown_repeat(Some(&recurrence), &start)
}

fn item(reminder: &SystemReminder, list: &SystemReminderList, device: &Device) -> ReminderItem {
    let due = due_of(reminder);
    let due = due.as_ref();
    ReminderItem {
        id: reminder.id.clone(),
        key: key_of(reminder),
        list_id: reminder.list_id.clone(),
        title: reminder.title.clone(),
        color: list.color.clone(),
        due: due.map(|due| due.here(&device.zone)),
        due_at: due.and_then(|due| due.instant(&device.zone)),
        overdue_from: due
            .filter(|_| !reminder.is_completed)
            .and_then(|due| due.overdue_from(&device.zone)),
        is_completed: reminder.is_completed,
        repeats: !reminder.rules.is_empty(),
        priority: ReminderPriority::read(reminder.priority),
        can_edit: list.allows_changes,
    }
}

/// Sorts by due date (date-only before timed), then highest priority, title, and ID; undated last.
fn order(item: &ReminderItem) -> impl Ord + use<> {
    (
        item.due.is_none(),
        item.due.map(|due| (due.date(), due)),
        item.priority.rank(),
        item.title.to_lowercase(),
        item.id.clone(),
    )
}

/// Builds a field-specific validation error.
fn refused(field: DraftField, message: &str) -> Error {
    Error::InvalidDraft {
        field,
        message: message.to_string(),
    }
}
