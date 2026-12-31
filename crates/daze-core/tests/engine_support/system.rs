//! A system calendar store in memory. It repeats events daily or weekly in New York time and
//! follows EventKit's documented behavior for the two spans.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use daze_core::engine::Engine;
use daze_core::platform::*;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan};

use super::{Bench, NEW_YORK, at, civil};

type Result<T> = std::result::Result<T, SystemCalendarError>;

pub fn new_york() -> TimeZone {
    TimeZone::get(NEW_YORK).unwrap()
}

pub fn ny(text: &str) -> Timestamp {
    daze_core::model::to_instant(civil(text), &new_york()).unwrap()
}

pub fn system_calendar(id: &str, title: &str) -> SystemCalendar {
    SystemCalendar {
        id: id.to_string(),
        title: title.to_string(),
        account: "iCloud".to_string(),
        color: "#336699".to_string(),
        allows_changes: true,
        is_immutable: false,
        is_subscribed: false,
        supports_availability: true,
        is_birthdays: false,
    }
}

pub fn weekly_rule() -> SystemRule {
    SystemRule {
        frequency: SystemFrequency::Weekly,
        interval: 1,
        days_of_week: vec![],
        days_of_month: vec![],
        months_of_year: vec![],
        weeks_of_year: vec![],
        days_of_year: vec![],
        set_positions: vec![],
        first_day_of_week: 0,
        end: SystemRuleEnd::Never,
    }
}

/// A timed event in New York, from one local time to another.
pub fn system_event(calendar: &str, id: &str, title: &str, start: &str, end: &str) -> SystemEvent {
    SystemEvent {
        reference: SystemEventRef {
            calendar_id: calendar.to_string(),
            local_id: format!("local-{id}"),
            occurrence_date: ny(start),
            start: ny(start),
            end: ny(end),
        },
        external_id: Some(id.to_string()),
        is_detached: false,
        is_birthday: false,
        title: title.to_string(),
        location: None,
        notes: None,
        url: None,
        all_day: false,
        time_zone: Some(NEW_YORK.to_string()),
        availability: SystemAvailability::Busy,
        is_canceled: false,
        is_tentative: false,
        organizer: None,
        attendees: vec![],
        rules: vec![],
        created_at: None,
        modified_at: None,
    }
}

/// The calendar of contacts' birthdays, as the system describes it.
pub fn birthdays_calendar(id: &str) -> SystemCalendar {
    SystemCalendar {
        account: "Other".to_string(),
        allows_changes: false,
        is_immutable: true,
        supports_availability: false,
        is_birthdays: true,
        ..system_calendar(id, "Birthdays")
    }
}

/// One year's occurrence of a birthday, with an identifier that only this device uses.
pub fn birthday(calendar: &str, id: &str, title: &str, date: &str) -> SystemEvent {
    let (start, end) = (format!("{date}T00:00"), format!("{date}T23:59:59"));
    SystemEvent {
        is_birthday: true,
        all_day: true,
        time_zone: None,
        availability: SystemAvailability::NotSupported,
        ..system_event(calendar, id, title, &start, &end)
    }
}

pub fn repeating(mut event: SystemEvent, rule: SystemRule) -> SystemEvent {
    event.rules = vec![rule];
    event
}

/// One event with its first occurrence, those changed on their own, and those deleted.
#[derive(Clone)]
struct Item {
    first: SystemEvent,
    detached: BTreeMap<Timestamp, SystemEvent>,
    deleted: BTreeSet<Timestamp>,
}

impl Item {
    fn starts(&self, until: Timestamp) -> Vec<Timestamp> {
        let start = self.first.reference.start;
        let Some(rule) = self.first.rules.first() else {
            return vec![start];
        };
        let clock = new_york().to_datetime(start);
        let weekdays: Vec<i8> = rule
            .days_of_week
            .iter()
            .map(|day| day.weekday as i8 - 1)
            .collect();
        let mut starts = vec![];
        for days in 0.. {
            let day: DateTime = clock.checked_add(days.days()).unwrap();
            let instant = new_york().to_timestamp(day).unwrap();
            let is_over = match rule.end {
                SystemRuleEnd::Never => false,
                SystemRuleEnd::Count(count) => starts.len() >= count as usize,
                SystemRuleEnd::Until(last) => instant > last,
            };
            if is_over || instant >= until {
                return starts;
            }
            let weekday = day.weekday().to_sunday_zero_offset();
            let is_on = match rule.frequency {
                SystemFrequency::Daily => true,
                _ if weekdays.is_empty() => days % 7 == 0,
                _ => weekdays.contains(&weekday),
            };
            if is_on {
                starts.push(instant);
            }
        }
        unreachable!()
    }

    fn occurrence(&self, start: Timestamp) -> SystemEvent {
        if let Some(detached) = self.detached.get(&start) {
            return detached.clone();
        }
        let mut event = self.first.clone();
        let at = &mut event.reference;
        let clock = |instant| new_york().to_datetime(instant);
        let length = clock(at.start).duration_until(clock(at.end));
        let end = clock(start).checked_add(length).unwrap();
        at.end = new_york().to_timestamp(end).unwrap();
        at.start = start;
        at.occurrence_date = start;
        event
    }

    fn occurrences(&self, until: Timestamp) -> Vec<SystemEvent> {
        let mut starts = self.starts(until);
        starts.extend(self.detached.keys());
        starts.sort();
        starts.dedup();
        starts.retain(|start| !self.deleted.contains(start));
        starts.iter().map(|start| self.occurrence(*start)).collect()
    }
}

#[derive(Default)]
pub struct Contents {
    pub calendars: Option<Vec<SystemCalendar>>,
    items: Vec<Item>,
    next: usize,
}

pub struct FakeSystem {
    pub access: Mutex<SystemAccess>,
    contents: Mutex<Contents>,
    /// Every edit asked for, in order.
    pub edits: Mutex<Vec<SystemEdit>>,
    pub removals: Mutex<Vec<SystemRemoval>>,
    /// How often occurrences were asked for.
    pub reads: AtomicUsize,
    /// What the next save answers instead of saving.
    pub refusal: Mutex<Option<SystemCalendarError>>,
    /// Told about events and changed occurrences that are added, as the app is about any change.
    engine: Mutex<Weak<Engine>>,
}

impl FakeSystem {
    pub fn new(calendars: Vec<SystemCalendar>) -> Arc<Self> {
        Arc::new(Self {
            access: Mutex::new(SystemAccess::Full),
            contents: Mutex::new(Contents {
                calendars: Some(calendars),
                ..Contents::default()
            }),
            edits: Mutex::default(),
            removals: Mutex::default(),
            reads: AtomicUsize::new(0),
            refusal: Mutex::default(),
            engine: Mutex::default(),
        })
    }

    /// Gives the engine these calendars, and tells it about changes from then on.
    pub fn connect(self: &Arc<Self>, bench: &Bench) {
        bench.engine.set_system_calendars(self.clone()).unwrap();
        *self.engine.lock().unwrap() = Arc::downgrade(&bench.engine);
    }

    pub fn contents(&self) -> MutexGuard<'_, Contents> {
        self.contents.lock().unwrap()
    }

    pub fn add(&self, event: SystemEvent) {
        self.contents().items.push(Item {
            first: event,
            detached: BTreeMap::new(),
            deleted: BTreeSet::new(),
        });
        self.report();
    }

    fn report(&self) {
        let engine = self.engine.lock().unwrap().upgrade();
        if let Some(engine) = engine {
            engine.system_calendars_changed().unwrap();
        }
    }

    /// Changes one occurrence the way another app would.
    pub fn detach(&self, id: &str, start: &str, change: impl FnOnce(&mut SystemEvent)) {
        let mut contents = self.contents();
        let item = contents.item(id);
        let mut event = item.occurrence(ny(start));
        event.is_detached = true;
        change(&mut event);
        item.detached.insert(ny(start), event);
        drop(contents);
        self.report();
    }

    /// Changes a whole event the way another app would.
    pub fn change(&self, id: &str, change: impl FnOnce(&mut SystemEvent)) {
        change(&mut self.contents().item(id).first);
    }

    pub fn delete(&self, id: &str) {
        let mut contents = self.contents();
        contents
            .items
            .retain(|item| item.first.external_id.as_deref() != Some(id));
    }

    /// Gives an event the identifier it gets when it is synced.
    pub fn identify(&self, local_id: &str, external_id: &str) {
        for item in &mut self.contents().items {
            if item.first.reference.local_id == local_id {
                item.first.external_id = Some(external_id.to_string());
            }
        }
    }

    pub fn take_edits(&self) -> Vec<SystemEdit> {
        std::mem::take(&mut self.edits.lock().unwrap())
    }

    pub fn take_removals(&self) -> Vec<SystemRemoval> {
        std::mem::take(&mut self.removals.lock().unwrap())
    }

    pub fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    fn check(&self) -> Result<()> {
        match *self.access.lock().unwrap() {
            SystemAccess::Full => Ok(()),
            _ => Err(SystemCalendarError::NoAccess),
        }
    }
}

impl Contents {
    fn item(&mut self, id: &str) -> &mut Item {
        let mut items = self.items.iter_mut();
        items
            .find(|item| item.first.external_id.as_deref() == Some(id))
            .unwrap()
    }

    fn position(&self, target: &SystemEventRef) -> Result<usize> {
        self.items
            .iter()
            .position(|item| {
                item.first.reference.local_id == target.local_id
                    && item.first.reference.calendar_id == target.calendar_id
            })
            .ok_or(SystemCalendarError::NotFound)
    }

    /// Cuts the series before an occurrence and returns the rest as a series of its own.
    fn split(&mut self, position: usize, start: Timestamp) -> usize {
        self.next += 1;
        let id = self.next;
        let item = &mut self.items[position];
        let before = item.starts(start).len() as u32;
        let mut rest = item.clone();
        rest.first = Item {
            detached: BTreeMap::new(),
            ..item.clone()
        }
        .occurrence(start);
        rest.first.external_id = Some(format!("split-{id}"));
        rest.first.reference.local_id = format!("local-split-{id}");
        rest.detached = item.detached.split_off(&start);
        for detached in rest.detached.values_mut() {
            detached.external_id = rest.first.external_id.clone();
            detached.reference.local_id = rest.first.reference.local_id.clone();
        }
        if let SystemRuleEnd::Count(count) = &mut rest.first.rules[0].end {
            *count -= before;
        }
        let last = start.checked_sub(SignedDuration::from_secs(1)).unwrap();
        item.first.rules[0].end = SystemRuleEnd::Until(last);
        self.items.push(rest);
        self.items.len() - 1
    }
}

fn apply(event: &mut SystemEvent, changes: &[SystemChange]) {
    for change in changes.iter().cloned() {
        match change {
            SystemChange::Calendar(id) => event.reference.calendar_id = id,
            SystemChange::Title(title) => event.title = title,
            SystemChange::Location(location) => event.location = location,
            SystemChange::Notes(notes) => event.notes = notes,
            SystemChange::Url(url) => event.url = url,
            SystemChange::Time {
                start,
                end,
                all_day,
                time_zone,
            } => {
                event.reference.start = start;
                event.reference.end = end;
                event.all_day = all_day;
                event.time_zone = time_zone;
            }
            SystemChange::IsFree(is_free) => {
                event.availability = if is_free {
                    SystemAvailability::Free
                } else {
                    SystemAvailability::Busy
                };
            }
            SystemChange::Rule(rule) => event.rules = rule.into_iter().collect(),
        }
    }
}

impl SystemCalendarStore for FakeSystem {
    fn access(&self) -> SystemAccess {
        *self.access.lock().unwrap()
    }

    fn calendars(&self) -> Result<Option<Vec<SystemCalendar>>> {
        self.check()?;
        Ok(self.contents().calendars.clone())
    }

    fn occurrences(
        &self,
        calendar_ids: &[String],
        start: Timestamp,
        end: Timestamp,
    ) -> Result<Vec<SystemEvent>> {
        self.check()?;
        self.reads.fetch_add(1, Ordering::SeqCst);
        let contents = self.contents();
        let items = contents.items.iter();
        let mut found: Vec<SystemEvent> = items
            .filter(|item| calendar_ids.contains(&item.first.reference.calendar_id))
            .flat_map(|item| item.occurrences(end))
            .filter(|event| event.reference.start < end && event.reference.end > start)
            .collect();
        // The real one promises no order.
        found.reverse();
        Ok(found)
    }

    fn find_by_external_id(&self, external_id: &str) -> Result<Vec<SystemEvent>> {
        self.check()?;
        let contents = self.contents();
        let items = contents.items.iter();
        Ok(items
            .filter(|item| item.first.external_id.as_deref() == Some(external_id))
            .filter_map(|item| {
                item.occurrences(at("2028-01-01T00:00:00Z"))
                    .into_iter()
                    .next()
            })
            .collect())
    }

    fn find_by_local_id(&self, local_id: &str) -> Result<Option<SystemEvent>> {
        self.check()?;
        let contents = self.contents();
        let mut items = contents.items.iter();
        Ok(items
            .find(|item| item.first.reference.local_id == local_id)
            .map(|item| item.first.clone()))
    }

    fn save(&self, edits: &[SystemEdit]) -> Result<Vec<SystemEvent>> {
        self.check()?;
        if let Some(refusal) = self.refusal.lock().unwrap().take() {
            return Err(refusal);
        }
        self.edits.lock().unwrap().extend(edits.iter().cloned());
        let mut contents = self.contents();
        let mut saved = vec![];
        for edit in edits {
            let Some(target) = &edit.target else {
                contents.next += 1;
                let id = format!("new-{}", contents.next);
                let mut event = system_event("", &id, "", "2027-01-01T00:00", "2027-01-01T00:00");
                apply(&mut event, &edit.changes);
                event.reference.occurrence_date = event.reference.start;
                contents.items.push(Item {
                    first: event.clone(),
                    detached: BTreeMap::new(),
                    deleted: BTreeSet::new(),
                });
                saved.push(event);
                continue;
            };
            let mut position = contents.position(target)?;
            let start = target.occurrence_date;
            let repeats = !contents.items[position].first.rules.is_empty();
            if repeats && edit.span == SystemSpan::ThisEvent {
                let item = &mut contents.items[position];
                let mut event = item.occurrence(start);
                event.is_detached = true;
                apply(&mut event, &edit.changes);
                item.detached.insert(start, event.clone());
                saved.push(event);
                continue;
            }
            if repeats && start != contents.items[position].first.reference.start {
                position = contents.split(position, start);
            }
            let item = &mut contents.items[position];
            apply(&mut item.first, &edit.changes);
            item.first.reference.occurrence_date = item.first.reference.start;
            for detached in item.detached.values_mut() {
                detached.reference.calendar_id = item.first.reference.calendar_id.clone();
            }
            saved.push(item.first.clone());
        }
        Ok(saved)
    }

    fn remove(&self, removals: &[SystemRemoval]) -> Result<()> {
        self.check()?;
        self.removals
            .lock()
            .unwrap()
            .extend(removals.iter().cloned());
        let mut contents = self.contents();
        for removal in removals {
            let position = contents.position(&removal.target)?;
            let start = removal.target.occurrence_date;
            let item = &mut contents.items[position];
            let is_first = start == item.first.reference.start;
            if item.first.rules.is_empty() || (removal.span == SystemSpan::FutureEvents && is_first)
            {
                contents.items.remove(position);
            } else if removal.span == SystemSpan::FutureEvents {
                let rest = contents.split(position, start);
                contents.items.remove(rest);
            } else {
                item.detached.remove(&start);
                item.deleted.insert(start);
            }
        }
        Ok(())
    }

    fn create_calendar(&self, title: &str, color: &str) -> Result<SystemCalendar> {
        self.check()?;
        let mut calendar = system_calendar(&format!("created-{title}"), title);
        calendar.color = color.to_string();
        let mut contents = self.contents();
        contents
            .calendars
            .get_or_insert_default()
            .push(calendar.clone());
        Ok(calendar)
    }

    fn update_calendar(&self, id: &str, title: Option<&str>, color: Option<&str>) -> Result<()> {
        self.check()?;
        let mut contents = self.contents();
        let mut calendars = contents.calendars.iter_mut().flatten();
        let calendar = calendars
            .find(|calendar| calendar.id == id)
            .ok_or(SystemCalendarError::NotFound)?;
        if let Some(title) = title {
            calendar.title = title.to_string();
        }
        if let Some(color) = color {
            calendar.color = color.to_string();
        }
        Ok(())
    }

    fn remove_calendar(&self, id: &str) -> Result<()> {
        self.check()?;
        let mut contents = self.contents();
        let calendars = contents.calendars.get_or_insert_default();
        calendars.retain(|calendar| calendar.id != id);
        contents
            .items
            .retain(|item| item.first.reference.calendar_id != id);
        Ok(())
    }
}

/// An engine with the iCloud calendars "Home" and "Work".
pub fn icloud_bench() -> (Bench, Arc<FakeSystem>) {
    let bench = Bench::new();
    let system = FakeSystem::new(vec![
        system_calendar("home", "Home"),
        system_calendar("work", "Work"),
    ]);
    system.connect(&bench);
    (bench, system)
}
