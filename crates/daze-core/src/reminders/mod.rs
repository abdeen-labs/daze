//! Reminders from the system (Apple Reminders), of every account on the device.
//!
//! Daze keeps none of them: iCloud already syncs them between devices, and the system shows
//! their notifications. This module gives [`SystemReminderStore`]'s raw fields a meaning and
//! turns an edit into the fewest field changes, so whatever the system doesn't show to apps
//! (subtasks, tags, flags, pictures) and what Daze doesn't show (places, a start date) stays.
//!
//! What the system does by itself:
//!
//! - A repeating reminder exists once, as its current instance. Completing it moves that same
//!   reminder to its next date and leaves a completed copy with another identifier. There are no
//!   future instances to show.
//! - A due time alone notifies nobody. The Reminders app gives a reminder an alarm at its due
//!   time, and so does Daze; see [`edit`].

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

/// Completed reminders older than this aren't shown, because there can be years of them.
const COMPLETED_FOR: SignedDuration = SignedDuration::from_hours(366 * 24);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderList {
    pub id: String,
    pub title: String,
    pub color: String,
    /// Lists of one account can exchange reminders.
    pub account_id: String,
    pub account: String,
    pub can_edit: bool,
    pub is_visible: bool,
    /// New reminders go here.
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

    /// High first.
    fn rank(self) -> u8 {
        match self {
            Self::High => 0,
            Self::Medium => 1,
            Self::Low => 2,
            Self::None => 3,
        }
    }
}

/// A reminder as the calendar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderItem {
    pub id: String,
    /// Which instance of a repeating reminder this is. Actions take it along, so that one
    /// meant for an instance that is over doesn't hit the next.
    pub key: String,
    pub list_id: String,
    pub title: String,
    /// The color of its list.
    pub color: String,
    pub due: Option<ReminderDue>,
    /// The instant of a due time.
    pub due_at: Option<Timestamp>,
    /// It is late from here on. `None` when it is completed or has no due date.
    pub overdue_from: Option<Timestamp>,
    pub is_completed: bool,
    pub repeats: bool,
    pub priority: ReminderPriority,
    pub can_edit: bool,
}

/// What the calendar shows about today and beyond dates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReminderOverview {
    /// Open ones from before today, the oldest first.
    pub overdue: Vec<ReminderItem>,
    pub today: Vec<ReminderItem>,
    /// Open ones without a due date.
    pub undated: Vec<ReminderItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderDetail {
    pub item: ReminderItem,
    pub notes: Option<String>,
    /// Only a web address, which is safe to open.
    pub url: Option<String>,
    pub repeat: Repeat,
    pub completed_at: Option<Timestamp>,
}

/// The fields the editor offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderDraft {
    /// `None` for a new reminder.
    pub id: Option<String>,
    /// The instance this is about; see [`ReminderItem::key`].
    pub key: String,
    pub list_id: String,
    pub title: String,
    pub notes: Option<String>,
    pub url: Option<String>,
    pub due: Option<ReminderDue>,
    /// [`Repeat::Custom`] keeps the rule there is.
    pub repeat: Repeat,
    pub priority: ReminderPriority,
}

/// The user's choices about lists on this device.
#[derive(Debug, Clone, Default)]
pub struct ListChoices {
    pub hidden: Vec<String>,
    pub default: Option<String>,
    pub shows_completed: bool,
}

/// What was last read. Reading the calendar must not wait for the system each time.
#[derive(Default)]
struct Snapshot {
    lists: Vec<SystemReminderList>,
    default_list: Option<String>,
    open: Vec<SystemReminder>,
    /// Only read when they are shown.
    completed: Option<Vec<SystemReminder>>,
}

#[derive(Default)]
pub struct Reminders {
    system: Mutex<Option<Arc<dyn SystemReminderStore>>>,
    snapshot: Mutex<Option<Snapshot>>,
    /// Held from reading a reminder until its change is saved.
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

    /// Call when the system's reminders may have changed.
    pub fn forget(&self) {
        *lock(&self.snapshot) = None;
    }

    /// The store, if the user lets Daze use it.
    fn system(&self) -> Option<Arc<dyn SystemReminderStore>> {
        let system = lock(&self.system).clone();
        system.filter(|system| system.access() == SystemAccess::Full)
    }

    fn writable(&self) -> Result<Arc<dyn SystemReminderStore>> {
        self.system()
            .ok_or_else(|| Error::ReadOnly("no access to reminders".to_string()))
    }

    /// Works on the last snapshot, or on a new one if there is none. Without access there are
    /// no lists and no reminders.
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

    /// Every reminder the user wants to see, as the calendar shows it.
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

    /// Those that are due from `first` until before `end`, on this device's calendar.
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

    /// Finds every word in the title or the notes. Open reminders come first.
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

    // ----- One reminder -----

    /// Reads it from the system, not from the snapshot.
    fn find(&self, id: &str) -> Result<(SystemReminder, SystemReminderList)> {
        let missing = || Error::NotFound(format!("reminder {id}"));
        let system = self.system().ok_or_else(missing)?;
        let reminder = system.find_reminder(id)?.ok_or_else(missing)?;
        let mut lists = system.lists()?.into_iter();
        let list = lists.find(|list| list.id == reminder.list_id);
        Ok((reminder, list.ok_or_else(missing)?))
    }

    /// The same for changing it. A repeating reminder that has moved on since it was shown
    /// under `key` counts as gone.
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
                .ok_or_else(|| Error::NotFound("no list accepts reminders".to_string()))?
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

    /// Saves what differs between `original`, the draft the editor started from, and `draft`.
    /// A field that was changed elsewhere in the meantime and not in the editor keeps that
    /// change. Returns the reminder's identifier.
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
                return Err(Error::InvalidData("a draft without its original".into()));
            }
        };
        let lists = system.lists()?;
        let changes = edit::changes(draft, current.as_ref(), &lists, device)?;
        if let (Some(id), true) = (&id, changes.is_empty()) {
            return Ok(id.clone());
        }
        self.apply(&*system, id, changes)
    }

    /// Moves a reminder to another date or time, and with it the alarm at its due time.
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

    /// Checks a reminder off, or takes that back. Completing an instance of a repeating
    /// reminder that is completed already, on another device perhaps, does nothing: the
    /// reminder with this identifier is the next instance by then.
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

    /// Deletes a reminder, with all that would follow if it repeats.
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
    // Unless the user chose a hidden list, a new reminder should be there to see.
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

/// The system only ever uses the first rule.
fn repeat_of(reminder: &SystemReminder, device: &Device) -> Repeat {
    let (Some(rule), Some(due)) = (reminder.rules.first(), due_of(reminder)) else {
        return Repeat::None;
    };
    let Ok(start) = due.as_event_time() else {
        return Repeat::None;
    };
    let rules = match rrule_from_system(rule, &start, &device.zone) {
        Ok(rule) => vec![rule],
        // Still shown as repeating, without words for the rule.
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

/// By date, with those that have no time before the others, then the most important first.
/// Reminders without a date come last.
fn order(item: &ReminderItem) -> impl Ord + use<> {
    (
        item.due.is_none(),
        item.due.map(|due| (due.date(), due)),
        item.priority.rank(),
        item.title.to_lowercase(),
        item.id.clone(),
    )
}

/// An error about one field of the editor.
fn refused(field: DraftField, message: &str) -> Error {
    Error::InvalidDraft {
        field,
        message: message.to_string(),
    }
}
