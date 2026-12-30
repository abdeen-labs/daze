//! The system's reminders in memory, with EventKit's way of completing one that repeats.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use daze_core::platform::*;
use jiff::civil::Date;
use jiff::{Timestamp, ToSpan};

use super::{Bench, at};

type Result<T> = std::result::Result<T, SystemCalendarError>;

pub fn list(id: &str, title: &str) -> SystemReminderList {
    SystemReminderList {
        id: id.to_string(),
        title: title.to_string(),
        color: "#336699".to_string(),
        account_id: "icloud".to_string(),
        account: "iCloud".to_string(),
        allows_changes: true,
    }
}

pub fn due_on(date: &str) -> SystemDue {
    let date: Date = date.parse().unwrap();
    SystemDue {
        year: date.year().into(),
        month: date.month().into(),
        day: date.day().into(),
        time: None,
        time_zone: None,
    }
}

pub fn due_at(date: &str, hour: i32, minute: i32, zone: Option<&str>) -> SystemDue {
    SystemDue {
        time: Some((hour, minute, 0)),
        time_zone: zone.map(str::to_string),
        ..due_on(date)
    }
}

/// A reminder in the list "home", with an alarm at its due time as the Reminders app sets it.
pub fn reminder(id: &str, due: Option<SystemDue>, alarm: Option<&str>) -> SystemReminder {
    SystemReminder {
        id: id.to_string(),
        list_id: "home".to_string(),
        title: id.to_string(),
        notes: None,
        url: None,
        due,
        priority: 0,
        is_completed: false,
        completed_at: None,
        rules: vec![],
        alarms: alarm.map(at).into_iter().collect(),
    }
}

pub struct FakeReminders {
    pub access: Mutex<SystemAccess>,
    pub lists: Mutex<Vec<SystemReminderList>>,
    pub default_list: Mutex<Option<String>>,
    all: Mutex<Vec<SystemReminder>>,
    pub edits: Mutex<Vec<SystemReminderEdit>>,
    /// How often all reminders were read.
    pub reads: AtomicUsize,
    pub refusal: Mutex<Option<SystemCalendarError>>,
}

impl FakeReminders {
    pub fn all(&self) -> MutexGuard<'_, Vec<SystemReminder>> {
        self.all.lock().unwrap()
    }

    pub fn add(&self, reminder: SystemReminder) {
        self.all().push(reminder);
    }

    pub fn get(&self, id: &str) -> SystemReminder {
        self.all().iter().find(|one| one.id == id).unwrap().clone()
    }

    /// The changes of every edit since the last call.
    pub fn take_changes(&self) -> Vec<Vec<SystemReminderChange>> {
        let edits = std::mem::take(&mut *self.edits.lock().unwrap());
        edits.into_iter().map(|edit| edit.changes).collect()
    }

    fn check(&self) -> Result<()> {
        match *self.access.lock().unwrap() {
            SystemAccess::Full => Ok(()),
            _ => Err(SystemCalendarError::NoAccess),
        }
    }
}

/// Moves a daily or weekly reminder on, and leaves a completed copy.
fn complete(all: &mut Vec<SystemReminder>, index: usize) {
    let copy_id = format!("{}-done-{}", all[index].id, all.len());
    let one = &mut all[index];
    let now = Some(at("2027-01-05T12:00:00Z"));
    let Some(rule) = one.rules.first() else {
        one.is_completed = true;
        one.completed_at = now;
        return;
    };
    let mut copy = one.clone();
    copy.id = copy_id;
    copy.rules = vec![];
    copy.is_completed = true;
    copy.completed_at = now;
    let days = match rule.frequency {
        SystemFrequency::Daily => 1,
        _ => 7,
    };
    let due = one.due.clone().unwrap();
    let date = Date::new(due.year as i16, due.month as i8, due.day as i8).unwrap();
    let next = date.checked_add((days * i64::from(rule.interval)).days());
    one.due = Some(SystemDue {
        time: due.time,
        time_zone: due.time_zone,
        ..due_on(&next.unwrap().to_string())
    });
    all.push(copy);
}

impl SystemReminderStore for FakeReminders {
    fn access(&self) -> SystemAccess {
        *self.access.lock().unwrap()
    }

    fn lists(&self) -> Result<Vec<SystemReminderList>> {
        self.check()?;
        Ok(self.lists.lock().unwrap().clone())
    }

    fn default_list(&self) -> Result<Option<String>> {
        self.check()?;
        Ok(self.default_list.lock().unwrap().clone())
    }

    fn open_reminders(&self) -> Result<Vec<SystemReminder>> {
        self.check()?;
        self.reads.fetch_add(1, Ordering::SeqCst);
        let mut open = self.all().clone();
        open.retain(|one| !one.is_completed);
        // The real one promises no order.
        open.reverse();
        Ok(open)
    }

    fn completed_reminders(&self, since: Timestamp) -> Result<Vec<SystemReminder>> {
        self.check()?;
        let mut completed = self.all().clone();
        completed.retain(|one| one.completed_at.is_some_and(|done| done >= since));
        Ok(completed)
    }

    fn find_reminder(&self, id: &str) -> Result<Option<SystemReminder>> {
        self.check()?;
        Ok(self.all().iter().find(|one| one.id == id).cloned())
    }

    fn save_reminder(&self, edit: &SystemReminderEdit) -> Result<SystemReminder> {
        self.check()?;
        if let Some(refusal) = self.refusal.lock().unwrap().take() {
            return Err(refusal);
        }
        self.edits.lock().unwrap().push(edit.clone());
        let mut all = self.all();
        let index = match &edit.id {
            Some(id) => all.iter().position(|one| one.id == *id),
            None => {
                let id = format!("new-{}", all.len());
                all.push(reminder(&id, None, None));
                Some(all.len() - 1)
            }
        };
        let index = index.ok_or(SystemCalendarError::NotFound)?;
        for change in edit.changes.iter().cloned() {
            let one = &mut all[index];
            match change {
                SystemReminderChange::List(id) => one.list_id = id,
                SystemReminderChange::Title(title) => one.title = title,
                SystemReminderChange::Notes(notes) => one.notes = notes,
                SystemReminderChange::Url(url) => one.url = url,
                SystemReminderChange::Due(due) => one.due = due,
                SystemReminderChange::Priority(priority) => one.priority = priority,
                SystemReminderChange::Completed(true) => complete(&mut all, index),
                SystemReminderChange::Completed(false) => {
                    one.is_completed = false;
                    one.completed_at = None;
                }
                SystemReminderChange::Rule(rule) => one.rules = rule.into_iter().collect(),
                SystemReminderChange::AddAlarm(at) => one.alarms.push(at),
                SystemReminderChange::RemoveAlarm(at) => {
                    let found = one.alarms.iter().position(|alarm| *alarm == at);
                    one.alarms.remove(found.expect("no such alarm"));
                }
            }
        }
        if !all[index].rules.is_empty() && all[index].due.is_none() {
            return Err(SystemCalendarError::Refused("no due date".to_string()));
        }
        Ok(all[index].clone())
    }

    fn remove_reminder(&self, id: &str) -> Result<()> {
        self.check()?;
        let mut all = self.all();
        let before = all.len();
        all.retain(|one| one.id != id);
        if all.len() == before {
            return Err(SystemCalendarError::NotFound);
        }
        Ok(())
    }
}

/// An engine on Tuesday, January 5, 2027 at noon in New York, with the lists "Home" and "Work".
pub fn reminder_bench() -> (Bench, Arc<FakeReminders>) {
    let bench = Bench::new();
    bench.set_now("2027-01-05T17:00:00Z");
    let system = Arc::new(FakeReminders {
        access: Mutex::new(SystemAccess::Full),
        lists: Mutex::new(vec![list("work", "Work"), list("home", "Home")]),
        default_list: Mutex::new(Some("work".to_string())),
        all: Mutex::default(),
        edits: Mutex::default(),
        reads: AtomicUsize::new(0),
        refusal: Mutex::default(),
    });
    bench.engine.set_system_reminders(system.clone());
    (bench, system)
}
