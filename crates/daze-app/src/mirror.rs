//! Keeping the engine's rows and sync's records the same.
//!
//! # Out
//!
//! Every change to a row leaves a mark in the same transaction, made by a trigger (see
//! `daze_core::store::StoreTransaction::marks`). [`Mirror::drain`] turns marks into changed
//! records. So a change can't be lost, whichever part of the engine made it, and nothing in the
//! engine has to think of sync. Every transaction here begins with a drain, so that a change from
//! another device always meets the latest of this one, and the two are merged.
//!
//! # In
//!
//! [`Mirror::apply`] writes changed records into rows. The marks that leaves are cleared before
//! the transaction ends: those rows already say what the records say.
//!
//! Records that mean nothing on this device are kept and left alone: preferences for a calendar
//! that only another device has, or an event whose calendar hasn't arrived. When the calendar
//! turns up, they are looked at again. Signing out of Google on one device therefore changes
//! nothing on the others.
//!
//! A record that is damaged is left alone too, and logged: the row stays as it was, the other
//! records go on, and nothing uploads it again. Changing or deleting the thing on any device
//! replaces it.
//!
//! # What isn't synced
//!
//! Of what the engine stores, only what is about this one device: whether it was set up, how far
//! each source was fetched, Google's channels and palette, edits on their way to Google, and what
//! is known about alerts beyond those that were dismissed or snoozed. Google accounts and the
//! addresses of feeds are secrets in this device's Keychain, so each device signs in and subscribes
//! by itself; what the user set for those calendars is synced and waits for them.

use std::collections::{BTreeMap, BTreeSet};

use daze_core::engine::{ChangeSet, Engine};
use daze_core::google::event::{alerts_at_google, has_alerts_beyond_google};
use daze_core::model::{
    Calendar, CalendarId, Capabilities, Event, EventAlerts, EventId, RuleId, SourceKind,
};
use daze_core::provider::ICloudProvider;
use daze_core::store::{
    DEFAULT_CALENDAR, DEFAULT_EVENT_MINUTES, LiveAlerts, MarkKind, StoreTransaction,
};
use daze_sync::kinds::{
    AlertSettings, AppPreferences, CalendarPreferences, EventAlertsRecord, LiveEventAlerts,
    LocalCalendar, LocalEvent, RuleRecord, SyncRecord,
};
use daze_sync::{Error, RecordChange, Result, merge_fields, records};

use crate::keys::{self, Keys};
use crate::state::{TransactionState, has, key, read, space, write};

/// What the engine gives the calendar that it makes on the first run.
const FIRST_CALENDAR: (&str, &str) = ("Personal", "#2F80ED");
const FALLBACK_COLOR: &str = FIRST_CALENDAR.1;

pub(crate) struct Mirror<'a> {
    tx: &'a StoreTransaction<'a>,
    state: TransactionState<'a>,
    pub keys: Keys,
    pub changes: ChangeSet,
    /// What was on this device when it joined isn't uploaded yet.
    joining: bool,
}

/// Brings the records up to date with the rows.
pub(crate) fn drain(engine: &Engine) -> Result<()> {
    engine.transaction(|tx| {
        if !has(tx, key::ON)? || has(tx, key::JOINING)? {
            return Ok(((), ChangeSet::default()));
        }
        let mut mirror = Mirror::open(engine, tx)?;
        mirror.drain()?;
        Ok(((), mirror.changes))
    })
}

/// Takes over what other devices changed.
pub(crate) fn receive(engine: &Engine) -> Result<()> {
    engine.transaction(|tx| {
        let joining = has(tx, key::JOINING)?;
        let mut mirror = Mirror::open(engine, tx)?;
        if !joining {
            mirror.drain()?;
        }
        let mut changes: Vec<RecordChange> = Vec::new();
        records::receive(&mirror.state, &merge_fields, &mut |change| {
            changes.push(change.clone());
            Ok(())
        })?;
        for change in &changes {
            // One bad record mustn't keep all others away.
            skip("take over a record", mirror.apply(change))?;
        }
        mirror.settle(&changes, joining)?;
        if !joining {
            tx.clear_marks()?;
        }
        Ok(((), mirror.changes))
    })
}

/// Uploads what was on this device before it joined, once it has what the account had. Where
/// both had the same thing, the account's was taken, except for events changed here later.
pub(crate) fn bootstrap(engine: &Engine) -> Result<()> {
    engine.transaction(|tx| {
        let mut mirror = Mirror::open(engine, tx)?;
        mirror.drop_untouched_calendar()?;
        mirror.drain()?;
        mirror.put_everything()?;
        tx.clear_marks()?;
        tx.delete_state(space::APP, key::JOINING)?;
        Ok(((), mirror.changes))
    })
}

/// Logs what can't be synced and goes on. Anything else is a failure.
fn skip(what: &str, result: Result<()>) -> Result<()> {
    match result {
        Err(error @ (Error::TooLarge | Error::NeedsUpdate | Error::Damaged)) => {
            log::warn!("couldn't {what}: {error}");
            Ok(())
        }
        result => result,
    }
}

fn is_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl<'a> Mirror<'a> {
    fn open(engine: &Engine, tx: &'a StoreTransaction<'a>) -> Result<Self> {
        Ok(Self {
            tx,
            state: TransactionState(tx),
            keys: Keys::load(engine, tx)?,
            changes: ChangeSet::default(),
            joining: has(tx, key::JOINING)?,
        })
    }

    fn put<T: SyncRecord>(&self, record: &T) -> Result<()> {
        skip("upload a change", records::put(&self.state, record))
    }

    fn delete<T: SyncRecord>(&self, key: &str) -> Result<()> {
        let deleted = records::delete::<T>(&self.state, key);
        skip("upload a deletion", deleted)
    }

    /// The record, if there is one that this version can read.
    fn get<T: SyncRecord>(&self, key: &str) -> Result<Option<T>> {
        match records::get(&self.state, key) {
            Err(Error::NeedsUpdate | Error::Damaged) => Ok(None),
            result => result,
        }
    }

    /// Whether there is a record, even a damaged one.
    fn exists<T: SyncRecord>(&self, key: &str) -> Result<bool> {
        match records::get::<T>(&self.state, key) {
            Err(Error::NeedsUpdate | Error::Damaged) => Ok(true),
            result => Ok(result?.is_some()),
        }
    }

    // ----- Out -----

    fn drain(&mut self) -> Result<()> {
        self.note_keys()?;
        let marks = self.tx.marks()?;
        if marks.is_empty() {
            return Ok(());
        }
        let mut google_alerts = None;
        for mark in &marks {
            match mark.kind {
                MarkKind::Calendar => self.calendar_changed(&mark.key)?,
                MarkKind::Rule => self.rule_changed(&mark.key)?,
                MarkKind::AlertDefaults => self.defaults_changed()?,
                MarkKind::Setting => self.setting_changed(&mark.key)?,
                MarkKind::LiveAlerts => self.live_alerts_changed(&mark.key)?,
                MarkKind::Event => {
                    self.event_changed(&mark.key, mark.fresh, &mut google_alerts)?;
                }
            }
        }
        Ok(self.tx.clear_marks()?)
    }

    /// Looks for calendars that are new here or are called something else now, and lets them
    /// have what the account knows about them.
    fn note_keys(&mut self) -> Result<()> {
        let mut before: BTreeMap<CalendarId, String> = BTreeMap::new();
        for (id, _) in self.tx.states(space::KEYS)? {
            if let Some(key) = read(self.tx, space::KEYS, &id)? {
                before.insert(CalendarId(id), key);
            }
        }
        if before == *self.keys.all() {
            return Ok(());
        }
        let mut holders: BTreeMap<String, usize> = BTreeMap::new();
        for key in before.values() {
            *holders.entry(key.clone()).or_default() += 1;
        }
        // Also those that had to share their key until now.
        let mut arrived: BTreeSet<String> = holders
            .into_iter()
            .filter(|(key, count)| *count > 1 && self.keys.only(key).is_some())
            .map(|(key, _)| key)
            .collect();
        let mut moved: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (id, key) in self.keys.all().clone() {
            let old = before.remove(&id);
            if old.as_ref() == Some(&key) {
                continue;
            }
            write(self.tx, space::KEYS, id.as_str(), &key)?;
            if let Some(old) = old {
                self.move_choices(&id, &old, &key)?;
                if self.keys.ids(&old).is_empty() {
                    moved.entry(old).or_default().insert(key.clone());
                }
            }
            arrived.insert(key);
        }
        for id in before.keys() {
            self.tx.delete_state(space::KEYS, id.as_str())?;
            self.tx.delete_state(space::FEEDS, id.as_str())?;
        }
        for (old, new) in &moved {
            self.rename_key(old, new)?;
        }
        for key in &arrived {
            // What was set while it shared its key was never uploaded. If nothing was set, another
            // device may know better.
            if let Some(calendar) = self.keys.only(key)
                && calendar.source == SourceKind::ICloud
                && (calendar.default_alerts.is_some() || !calendar.visible)
                && !self.exists::<CalendarPreferences>(key)?
            {
                self.put_calendar(calendar)?;
            }
        }
        for key in &arrived {
            if let Some(preferences) = self.get::<CalendarPreferences>(key)? {
                self.apply_preferences(&preferences)?;
            }
        }
        for rule in records::list::<RuleRecord>(&self.state)? {
            let names = rule.calendars.iter().flatten();
            if names.into_iter().any(|name| arrived.contains(name)) {
                self.apply_rule(rule)?;
            }
        }
        if let Some(preferences) = self.get::<AppPreferences>(AppPreferences::KEY)?
            && let Some(key) = preferences.default_calendar
            && arrived.contains(&key)
            // Unless the user has just chosen another here. While this device joins, a mark can
            // come from what it took over.
            && (self.joining || !self.tx.marks()?.iter().any(|mark| {
                mark.kind == MarkKind::Setting && mark.key == DEFAULT_CALENDAR
            }))
        {
            self.apply_default_calendar(Some(&key))?;
        }
        Ok(())
    }

    /// A calendar's key changed. If others here still have the old one, only this device can tell
    /// which of them its rules are about.
    fn move_choices(&self, id: &CalendarId, old: &str, new: &str) -> Result<()> {
        if self.keys.ids(old).is_empty() {
            return Ok(());
        }
        for rule in self.tx.alert_rules()? {
            if !rule.calendars.iter().flatten().any(|one| one == id) {
                continue;
            }
            let stored = self.get::<RuleRecord>(rule.id.as_str())?;
            let mut names = stored
                .iter()
                .flat_map(|rule| rule.calendars.iter().flatten());
            if !names.any(|name| name == new) {
                self.put_rule(rule)?;
            }
        }
        Ok(())
    }

    /// An iCloud calendar got another title or color, or its title isn't enough to go by anymore,
    /// and then the key may have been that of several. Every device does this when it notices, with
    /// the same result.
    fn rename_key(&mut self, old: &str, new: &BTreeSet<String>) -> Result<()> {
        for mut rule in records::list::<RuleRecord>(&self.state)? {
            if let Some(names) = &mut rule.calendars
                && let Some(at) = names.iter().position(|name| name == old)
            {
                names.remove(at);
                names.extend(new.iter().cloned());
                names.sort();
                names.dedup();
                self.put(&rule)?;
            }
        }
        if let Some(mut preferences) = self.get::<CalendarPreferences>(old)? {
            self.delete::<CalendarPreferences>(old)?;
            // Also over what a device uploaded that came with two such calendars and knew nothing.
            if let Some(new) = only(new) {
                preferences.calendar = new.clone();
                self.put(&preferences)?;
            }
        }
        Ok(())
    }

    fn calendar_changed(&mut self, id: &str) -> Result<()> {
        let id = CalendarId(id.to_owned());
        if let Some(calendar) = self.keys.calendar(&id).cloned() {
            return self.put_calendar(&calendar);
        }
        // Only Daze's own calendars are deleted for every device with this.
        if self.exists::<LocalCalendar>(id.as_str())? {
            self.delete::<LocalCalendar>(id.as_str())?;
            self.delete::<CalendarPreferences>(id.as_str())?;
            for LocalEvent(event) in records::list::<LocalEvent>(&self.state)? {
                if event.calendar_id == id {
                    self.delete::<LocalEvent>(event.id.as_str())?;
                }
            }
        }
        Ok(())
    }

    fn put_calendar(&self, calendar: &Calendar) -> Result<()> {
        if calendar.source == SourceKind::Local {
            self.put(&LocalCalendar {
                id: calendar.id.clone(),
                name: calendar.name.clone(),
            })?;
        }
        let Some(key) = self.keys.of(&calendar.id) else {
            return Ok(());
        };
        if self.keys.only(key).is_none() {
            return Ok(());
        }
        let is_colored_here = matches!(calendar.source, SourceKind::Local | SourceKind::Link);
        self.put(&CalendarPreferences {
            calendar: key.clone(),
            name: (calendar.source == SourceKind::Link).then(|| calendar.name.clone()),
            color: is_colored_here.then(|| calendar.color.clone()),
            visible: calendar.visible,
            sort_order: calendar.sort_order,
            default_alerts: calendar.default_alerts.clone(),
        })
    }

    fn rule_changed(&self, id: &str) -> Result<()> {
        let rules = self.tx.alert_rules()?;
        let Some(rule) = rules.into_iter().find(|rule| rule.id.as_str() == id) else {
            return self.delete::<RuleRecord>(id);
        };
        self.put_rule(rule)
    }

    fn put_rule(&self, rule: daze_core::model::AlertRule) -> Result<()> {
        let stored = self.get::<RuleRecord>(rule.id.as_str())?;
        let mut record = RuleRecord::from_rule(rule, |id| self.keys.of(id).cloned());
        if let Some(names) = &mut record.calendars {
            // Calendars that only another device has. The user didn't see them here, and so
            // can't have taken them out.
            let others = stored.and_then(|stored| stored.calendars).into_iter();
            names.extend(
                others
                    .flatten()
                    .filter(|name| self.keys.ids(name).is_empty()),
            );
            names.sort();
            names.dedup();
        }
        self.put(&record)
    }

    fn defaults_changed(&self) -> Result<()> {
        self.put(&AlertSettings {
            defaults: self.tx.alert_defaults()?,
        })
    }

    fn setting_changed(&self, name: &str) -> Result<()> {
        let stored = self.get::<AppPreferences>(AppPreferences::KEY)?;
        if self.joining && stored.is_some() {
            // What the account has was taken over as far as it could be.
            return Ok(());
        }
        // Only this one if there is a record: this device may not have the calendar that the other
        // is about.
        let names: &[&str] = match stored {
            Some(_) => &[name],
            None => &[DEFAULT_CALENDAR, DEFAULT_EVENT_MINUTES],
        };
        self.put_app_preferences(stored.unwrap_or_default(), names)
    }

    fn put_app_preferences(&self, mut preferences: AppPreferences, names: &[&str]) -> Result<()> {
        for name in names {
            self.fill_in(&mut preferences, name)?;
        }
        self.put(&preferences)
    }

    fn fill_in(&self, preferences: &mut AppPreferences, name: &str) -> Result<()> {
        match name {
            DEFAULT_CALENDAR => match self.tx.setting::<CalendarId>(DEFAULT_CALENDAR)? {
                None => preferences.default_calendar = None,
                Some(id) => {
                    if self.keys.calendar(&id).is_some_and(keys::has_identity) {
                        preferences.default_calendar = Some(id.0);
                    }
                }
            },
            DEFAULT_EVENT_MINUTES => {
                preferences.default_event_minutes = self.tx.setting(DEFAULT_EVENT_MINUTES)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn live_alerts_changed(&self, uid: &str) -> Result<()> {
        match self.tx.live_alerts()?.remove(uid) {
            Some(alerts) => self.put_live_alerts(uid, alerts),
            None => self.delete::<LiveEventAlerts>(uid),
        }
    }

    fn put_live_alerts(&self, uid: &str, alerts: LiveAlerts) -> Result<()> {
        // Until iCloud has given the event an ID, no other device would know which one it is.
        // Then it gets another `uid`, and that is a change too.
        if ICloudProvider::is_only_here(uid) {
            return Ok(());
        }
        self.put(&LiveEventAlerts {
            uid: uid.to_owned(),
            all: alerts.all,
            from: alerts.from,
            one: alerts.one,
        })
    }

    fn event_changed(
        &mut self,
        id: &str,
        fresh: bool,
        google_alerts: &mut Option<BTreeMap<String, EventAlertsRecord>>,
    ) -> Result<()> {
        let event = self.tx.event(&EventId(id.to_owned()))?;
        let calendar = event
            .as_ref()
            .and_then(|event| self.keys.calendar(&event.calendar_id));
        let source = calendar.map(|calendar| calendar.source);
        if source != Some(SourceKind::Local) {
            // Deleted, or moved to a calendar that has its own way of syncing.
            self.delete::<LocalEvent>(id)?;
        }
        let Some(event) = event else { return Ok(()) };
        match source {
            Some(SourceKind::Local) => self.put(&LocalEvent(event)),
            Some(SourceKind::Google) => {
                let known = match google_alerts {
                    Some(known) => known,
                    // Read once for all, because a first sync brings thousands of events.
                    None => google_alerts.insert(
                        records::list::<EventAlertsRecord>(&self.state)?
                            .into_iter()
                            .map(|record| (record.key(), record))
                            .collect(),
                    ),
                };
                self.google_event_changed(event, fresh, known)
            }
            _ => Ok(()),
        }
    }

    /// Google carries most alerts itself. Only what it has no room for needs a record.
    fn google_event_changed(
        &mut self,
        mut event: Event,
        fresh: bool,
        known: &BTreeMap<String, EventAlertsRecord>,
    ) -> Result<()> {
        let Some(record) = self.google_alerts(&event) else {
            return Ok(());
        };
        let key = record.key();
        match known.get(&key) {
            Some(known) if fresh => {
                event.alerts = EventAlerts::Custom(known.alerts.clone());
                self.write_event(&event)
            }
            _ if has_alerts_beyond_google(&event) => self.put(&record),
            Some(_) => self.delete::<EventAlertsRecord>(&key),
            None => Ok(()),
        }
    }

    /// The record that would hold the event's own alerts. Without any, it is only good for its
    /// key.
    fn google_alerts(&self, event: &Event) -> Option<EventAlertsRecord> {
        Some(EventAlertsRecord {
            calendar: self.keys.of(&event.calendar_id)?.clone(),
            uid: event.uid.clone(),
            occurrence: event.override_of.as_ref().map(|of| of.key.to_string()),
            alerts: match &event.alerts {
                EventAlerts::Custom(alerts) => alerts.clone(),
                _ => Vec::new(),
            },
        })
    }

    fn put_everything(&mut self) -> Result<()> {
        for calendar in self.keys.calendars.clone() {
            self.put_calendar(&calendar)?;
            match calendar.source {
                SourceKind::Local => {
                    for event in self.tx.events_in(&calendar.id)? {
                        self.put(&LocalEvent(event))?;
                    }
                }
                SourceKind::Google => {
                    for event in self.tx.events_in(&calendar.id)? {
                        if has_alerts_beyond_google(&event)
                            && let Some(record) = self.google_alerts(&event)
                        {
                            self.put(&record)?;
                        }
                    }
                }
                SourceKind::Link | SourceKind::ICloud => {}
            }
        }
        for rule in self.tx.alert_rules()? {
            self.put_rule(rule)?;
        }
        for (uid, alerts) in self.tx.live_alerts()? {
            self.put_live_alerts(&uid, alerts)?;
        }
        self.defaults_changed()?;
        // If the account has them, this device took them over as far as it could.
        if !self.exists::<AppPreferences>(AppPreferences::KEY)? {
            let names = [DEFAULT_CALENDAR, DEFAULT_EVENT_MINUTES];
            self.put_app_preferences(AppPreferences::default(), &names)?;
        }
        Ok(())
    }

    /// The calendar that the engine makes on the first run would otherwise be there once for
    /// every device.
    fn drop_untouched_calendar(&mut self) -> Result<()> {
        let theirs: BTreeSet<CalendarId> = records::list::<LocalCalendar>(&self.state)?
            .into_iter()
            .map(|calendar| calendar.id)
            .collect();
        if theirs.is_empty() {
            return Ok(());
        }
        let mut dropped = false;
        for calendar in &self.keys.calendars {
            if calendar.source == SourceKind::Local
                && !theirs.contains(&calendar.id)
                && (calendar.name.as_str(), calendar.color.as_str()) == FIRST_CALENDAR
                && calendar.default_alerts.is_none()
                && self.tx.events_in(&calendar.id)?.is_empty()
            {
                self.tx.delete_calendar(&calendar.id)?;
                dropped = true;
            }
        }
        if dropped {
            self.changes = self.changes | EVERYTHING;
            let left = self.tx.calendars()?;
            self.keys.retain(|id| left.iter().any(|one| one.id == *id));
        }
        Ok(())
    }

    // ----- In -----

    fn apply(&mut self, change: &RecordChange) -> Result<()> {
        let key = change.key.as_str();
        match change.kind {
            RuleRecord::KIND => match change.decode::<RuleRecord>()? {
                Some(rule) if rule.id.as_str() == key => self.apply_rule(rule),
                Some(_) => Err(Error::Damaged),
                None => {
                    self.tx.delete_alert_rule(&RuleId(key.to_owned()))?;
                    self.changes = self.changes | ChangeSet::ALERTS;
                    Ok(())
                }
            },
            AlertSettings::KIND => {
                if let Some(settings) = change.decode::<AlertSettings>()? {
                    self.tx.set_alert_defaults(&settings.defaults)?;
                    self.changes = self.changes | ChangeSet::ALERTS;
                }
                Ok(())
            }
            AppPreferences::KIND => match change.decode::<AppPreferences>()? {
                Some(preferences) => self.apply_app_preferences(&preferences),
                None => Ok(()),
            },
            LocalCalendar::KIND => self.apply_calendar(key, change.decode()?),
            CalendarPreferences::KIND => match change.decode::<CalendarPreferences>()? {
                Some(preferences) => self.apply_preferences(&preferences),
                None => Ok(()),
            },
            EventAlertsRecord::KIND => self.apply_google_alerts(key, change.decode()?),
            LiveEventAlerts::KIND => {
                let alerts = change.decode::<LiveEventAlerts>()?;
                let alerts = alerts.map_or_else(LiveAlerts::default, |record| LiveAlerts {
                    all: record.all,
                    from: record.from,
                    one: record.one,
                    missing_since: None,
                });
                self.tx.set_live_alerts(key, &alerts)?;
                self.changes = self.changes | ChangeSet::EVENTS;
                Ok(())
            }
            LocalEvent::KIND if change.body.is_none() => {
                let id = EventId(key.to_owned());
                if let Some(event) = self.tx.event(&id)?
                    && self.is_local(&event.calendar_id)
                {
                    self.tx.delete_event(&id)?;
                    self.changes = self.changes | ChangeSet::EVENTS;
                }
                Ok(())
            }
            // The rest of the events wait for `settle`. Anything else is from a later version.
            _ => Ok(()),
        }
    }

    fn is_local(&self, id: &CalendarId) -> bool {
        self.keys
            .calendar(id)
            .is_some_and(|calendar| calendar.source == SourceKind::Local)
    }

    fn apply_rule(&mut self, record: RuleRecord) -> Result<()> {
        let rule = record.into_rule(|key| self.keys.ids(key).to_vec());
        self.tx.upsert_alert_rule(&rule)?;
        self.changes = self.changes | ChangeSet::ALERTS;
        Ok(())
    }

    fn apply_calendar(&mut self, key: &str, record: Option<LocalCalendar>) -> Result<()> {
        let id = CalendarId(key.to_owned());
        let present = self.keys.calendar(&id).cloned();
        if present
            .as_ref()
            .is_some_and(|calendar| calendar.source != SourceKind::Local)
        {
            return Err(Error::Damaged);
        }
        let Some(record) = record else {
            self.tx.delete_calendar(&id)?;
            self.changes = self.changes | EVERYTHING;
            self.keys.retain(|other| *other != id);
            self.tx.delete_state(space::KEYS, key)?;
            return Ok(());
        };
        if record.id != id {
            return Err(Error::Damaged);
        }
        let is_new = present.is_none();
        let last = self.keys.calendars.iter().map(|one| one.sort_order).max();
        let mut calendar = present.unwrap_or_else(|| Calendar {
            id: id.clone(),
            source: SourceKind::Local,
            account_id: None,
            remote_id: None,
            name: String::new(),
            color: FALLBACK_COLOR.to_owned(),
            visible: true,
            sort_order: last.map_or(0, |last| last.saturating_add(1)),
            default_alerts: None,
            link: None,
            google: None,
            capabilities: Capabilities::for_source(SourceKind::Local),
        });
        calendar.name = record.name;
        self.tx.upsert_calendar(&calendar)?;
        self.keys.add_local(calendar);
        write(self.tx, space::KEYS, key, &key)?;
        self.changes = self.changes | EVERYTHING;
        if is_new {
            // They can have come first.
            if let Some(preferences) = self.get::<CalendarPreferences>(key)? {
                self.apply_preferences(&preferences)?;
            }
            for rule in records::list::<RuleRecord>(&self.state)? {
                let mut names = rule.calendars.iter().flatten();
                if names.any(|name| name == key) {
                    self.apply_rule(rule)?;
                }
            }
            let preferences = self.get::<AppPreferences>(AppPreferences::KEY)?;
            if preferences.is_some_and(|all| all.default_calendar.as_deref() == Some(key)) {
                self.apply_default_calendar(Some(key))?;
            }
        }
        Ok(())
    }

    fn apply_app_preferences(&mut self, preferences: &AppPreferences) -> Result<()> {
        let minutes = preferences.default_event_minutes;
        if !minutes.is_none_or(Engine::is_event_length) {
            return Err(Error::Damaged);
        }
        self.tx
            .set_setting(DEFAULT_EVENT_MINUTES, minutes.as_ref())?;
        self.changes.settings = true;
        self.apply_default_calendar(preferences.default_calendar.as_deref())
    }

    /// Without the calendar, this device goes back to choosing one by itself. The record isn't
    /// touched, and is looked at again when the calendar turns up.
    fn apply_default_calendar(&mut self, id: Option<&str>) -> Result<()> {
        let id = id.map(|id| CalendarId(id.to_owned()));
        // By its ID, and never by what it looks like: see `keys.rs`.
        let chosen = id.filter(|id| self.keys.calendar(id).is_some_and(keys::has_identity));
        self.tx.set_setting(DEFAULT_CALENDAR, chosen.as_ref())?;
        self.changes.settings = true;
        Ok(())
    }

    fn apply_preferences(&mut self, preferences: &CalendarPreferences) -> Result<()> {
        // If that gives a calendar another key, the next round finds these preferences for it.
        keys::learn_from(self.tx, &preferences.calendar)?;
        let Some(mut calendar) = self.keys.only(&preferences.calendar).cloned() else {
            return Ok(());
        };
        calendar.visible = preferences.visible;
        calendar.sort_order = preferences.sort_order;
        calendar.default_alerts = preferences.default_alerts.clone();
        if let Some(color) = &preferences.color
            && matches!(calendar.source, SourceKind::Local | SourceKind::Link)
            && is_color(color)
        {
            calendar.color = color.clone();
        }
        if let Some(name) = &preferences.name
            && calendar.source == SourceKind::Link
            && !name.trim().is_empty()
        {
            calendar.name = name.clone();
        }
        if self.keys.calendar(&calendar.id) != Some(&calendar) {
            self.tx.upsert_calendar(&calendar)?;
            self.changes = self.changes | EVERYTHING;
            self.keys.replace(calendar);
        }
        Ok(())
    }

    fn apply_google_alerts(&mut self, key: &str, record: Option<EventAlertsRecord>) -> Result<()> {
        // The key says which event it is, also when the record is gone.
        let (calendar, uid, occurrence): (String, String, String) =
            serde_json::from_str(key).map_err(|_| Error::Damaged)?;
        for id in self.keys.ids(&calendar) {
            for mut event in self.tx.events_by_uid(id, &uid)? {
                let of = event.override_of.as_ref();
                if of.map(|of| of.key.to_string()).unwrap_or_default() != occurrence {
                    continue;
                }
                event.alerts = match &record {
                    Some(record) => EventAlerts::Custom(record.alerts.clone()),
                    None => alerts_at_google(&event),
                };
                self.tx.upsert_event(&event)?;
                self.changes = self.changes | ChangeSet::EVENTS;
            }
        }
        Ok(())
    }

    fn write_event(&mut self, event: &Event) -> Result<()> {
        self.tx.upsert_event(event)?;
        self.changes = self.changes | ChangeSet::EVENTS;
        Ok(())
    }

    /// Writes the events in Daze's own calendars that changed, and those that had been waiting
    /// for their calendar or their series.
    fn settle(&mut self, changes: &[RecordChange], joining: bool) -> Result<()> {
        let kinds = [LocalEvent::KIND, LocalCalendar::KIND];
        if !changes.iter().any(|change| kinds.contains(&change.kind)) {
            return Ok(());
        }
        let changed: BTreeSet<&str> = changes
            .iter()
            .filter(|change| change.kind == LocalEvent::KIND)
            .map(|change| change.key.as_str())
            .collect();
        let mut events: Vec<Event> = records::list::<LocalEvent>(&self.state)?
            .into_iter()
            .map(|LocalEvent(event)| event)
            .collect();
        // A changed occurrence can't be stored without its series.
        events.sort_by_key(Event::is_override);
        for event in events {
            let present = self.tx.event(&event.id)?;
            let is_wanted = match &present {
                None => true,
                // A row that differs all the same is one that was too large to upload.
                Some(_) if !changed.contains(event.id.as_str()) => false,
                Some(present) => {
                    // An ID from another device mustn't reach into another source's calendar.
                    self.is_local(&present.calendar_id)
                        && *present != event
                        && !(joining && present.updated_at > event.updated_at)
                }
            };
            if !is_wanted || !self.is_local(&event.calendar_id) {
                continue;
            }
            match self.tx.upsert_event(&event) {
                Ok(()) => self.changes = self.changes | ChangeSet::EVENTS,
                Err(error @ daze_core::Error::Database(_)) => return Err(error.into()),
                // Its series isn't here, or not in this calendar yet. Or it makes no sense, and
                // then it mustn't keep the others away.
                Err(_) => log::debug!("an event has to wait"),
            }
        }
        Ok(())
    }
}

fn only(keys: &BTreeSet<String>) -> Option<&String> {
    keys.first().filter(|_| keys.len() == 1)
}

/// For a calendar that comes, goes, or looks different: events are drawn in its color, alerts
/// show its name, and another one may be the default now.
const EVERYTHING: ChangeSet = ChangeSet {
    calendars: true,
    events: true,
    alerts: true,
    settings: true,
};
