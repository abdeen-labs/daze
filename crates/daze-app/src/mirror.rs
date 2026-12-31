//! Bidirectional mirroring between `daze-core` SQLite tables and `daze-sync` records.
//!
//! Distinct from `daze_core::mirroring`, which copies events between calendars; mirroring rules
//! are synced here alongside other SQLite rows.
//!
//! # Outbound
//!
//! SQLite triggers record a dirty mark in the same transaction whenever a synced row changes
//! (see `daze_core::store::StoreTransaction::marks`). [`Mirror::drain`] converts marks into
//! outbound sync records without coupling `daze-core` to sync. Every mirror transaction drains
//! first so incoming remote records always merge against the latest local state.
//!
//! # Inbound
//!
//! [`Mirror::apply`] writes incoming records into SQLite rows and clears the resulting trigger
//! marks before committing.
//!
//! Records referencing calendars not present on this device (or events whose calendar has not
//! arrived yet) are preserved untouched and applied once the calendar appears. Signing out of
//! Google on one device therefore does not affect other devices.
//!
//! Damaged records are logged and skipped without blocking other records or being re-uploaded;
//! a subsequent edit or deletion on any device replaces them.
//!
//! # Non-synced local state
//!
//! Device-local state stays local: onboarding flags, provider fetch cursors, Google watch
//! channels and color palette, outbound Google edit queues, and local-only alert metadata.
//! Google OAuth tokens and private ICS feed URLs live in Keychain and are not synced; each
//! device signs in or subscribes independently while calendar preferences sync and apply once
//! the calendar exists.

use std::collections::{BTreeMap, BTreeSet};

use daze_core::engine::{ChangeSet, Engine};
use daze_core::google::event::{alerts_at_google, has_alerts_beyond_google};
use daze_core::mirroring::is_certain_source;
use daze_core::model::{
    Calendar, CalendarId, Capabilities, Event, EventAlerts, EventId, MirroredCalendar,
    MirroringRule, MirroringRuleId, RuleId, SourceKind,
};
use daze_core::provider::ICloudProvider;
use daze_core::store::{
    DEFAULT_CALENDAR, DEFAULT_EVENT_MINUTES, LiveAlerts, MarkKind, StoreTransaction,
};
use daze_sync::kinds::{
    AlertSettings, AppPreferences, CalendarPreferences, EventAlertsRecord, LiveEventAlerts,
    LocalCalendar, LocalEvent, MirroringRuleRecord, RuleRecord, SyncRecord,
};
use daze_sync::{Error, RecordChange, Result, merge_fields, records};

use crate::keys::{self, Keys};
use crate::state::{TransactionState, has, key, read, space, write};

/// Default name and color of the initial local calendar created on first launch.
const FIRST_CALENDAR: (&str, &str) = ("Personal", "#2F80ED");
const FALLBACK_COLOR: &str = FIRST_CALENDAR.1;

pub(crate) struct Mirror<'a> {
    tx: &'a StoreTransaction<'a>,
    state: TransactionState<'a>,
    pub keys: Keys,
    pub changes: ChangeSet,
    /// True during initial join before pre-existing local data has been uploaded.
    joining: bool,
}

/// Converts pending SQLite change marks into outbound sync records.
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

/// Applies incoming remote record changes to the local database.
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
            // Isolate individual bad records so the rest still apply.
            skip("apply record", mirror.apply(change))?;
        }
        mirror.settle(&changes, joining)?;
        if !joining {
            tx.clear_marks()?;
        }
        Ok(((), mirror.changes))
    })
}

/// Uploads pre-existing local data after initial sync completes. Existing account records
/// take precedence except for local events with a newer `updated_at` timestamp.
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

/// Logs non-fatal per-record errors (`TooLarge`, `NeedsUpdate`, `Damaged`) and continues.
fn skip(what: &str, result: Result<()>) -> Result<()> {
    match result {
        Err(error @ (Error::TooLarge | Error::NeedsUpdate | Error::Damaged)) => {
            log::warn!("failed to {what}: {error}");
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
        skip("upload change", records::put(&self.state, record))
    }

    fn delete<T: SyncRecord>(&self, key: &str) -> Result<()> {
        let deleted = records::delete::<T>(&self.state, key);
        skip("upload deletion", deleted)
    }

    /// Returns the record if present and readable by this app version.
    fn get<T: SyncRecord>(&self, key: &str) -> Result<Option<T>> {
        match records::get(&self.state, key) {
            Err(Error::NeedsUpdate | Error::Damaged) => Ok(None),
            result => result,
        }
    }

    /// Returns true if a record exists, even if damaged or from a newer version.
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
                MarkKind::MirroringRule => self.mirroring_rule_changed(&mark.key)?,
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

    /// Detects newly appeared or re-keyed calendars, migrates records across renames,
    /// and applies any waiting account preferences or rules.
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
        // Include keys that were previously ambiguous and now resolve to a single calendar.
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
        self.rename_mirroring_sources()?;
        for key in &arrived {
            // Upload custom live-calendar settings accumulated while the key was ambiguous if no
            // remote preference record exists yet.
            if let Some(calendar) = self.keys.only(key)
                && calendar.source.is_live()
                && (calendar.default_alerts.is_some() || calendar.muted || !calendar.visible)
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
        self.apply_mirroring_rules_with(|key| arrived.contains(key))?;
        if let Some(preferences) = self.get::<AppPreferences>(AppPreferences::KEY)?
            && let Some(key) = preferences.default_calendar
            && arrived.contains(&key)
            // Skip if the user just changed the default calendar locally (during initial join,
            // marks may reflect already-applied account settings).
            && (self.joining || !self.tx.marks()?.iter().any(|mark| {
                mark.kind == MarkKind::Setting && mark.key == DEFAULT_CALENDAR
            }))
        {
            self.apply_default_calendar(Some(&key))?;
        }
        Ok(())
    }

    /// Updates alert rules when one calendar's key changes while other local calendars
    /// still hold the old key.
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

    /// Migrates alert rules and preferences after an iCloud calendar rename or
    /// title-collision key split. Deterministic so every device converges identically.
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
            // Overwrites any preference record uploaded by a device that saw the split earlier.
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
        // Only local calendar deletions propagate to other devices.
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
            muted: calendar.muted,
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
            // Preserve calendar keys belonging to accounts only configured on other devices.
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

    fn mirroring_rule_changed(&self, id: &str) -> Result<()> {
        let rules = self.tx.mirroring_rules()?;
        match rules.into_iter().find(|rule| rule.id.as_str() == id) {
            Some(rule) => self.put_mirroring_rule(rule),
            None => self.delete::<MirroringRuleRecord>(id),
        }
    }

    fn put_mirroring_rule(&self, rule: MirroringRule) -> Result<()> {
        let stored = self.get::<MirroringRuleRecord>(rule.id.as_str())?;
        let name = |id: &Option<CalendarId>| {
            let calendar = id.as_ref().and_then(|id| self.keys.calendar(id));
            calendar.map(|calendar| calendar.name.clone())
        };
        let key = |id: &Option<CalendarId>| id.as_ref().and_then(|id| self.keys.of(id).cloned());
        let mut rule = rule;
        // Do not publish an unconfirmed iCloud calendar's ID or local title as the rule's source.
        if self.is_unconfirmed(&rule)? {
            rule.source.id = None;
            if let Some(stored) = &stored {
                rule.source.name.clone_from(&stored.source_name);
            }
        }
        let known = stored.map(|stored| (stored.source, stored.destination));
        let (known_source, known_destination) = known.unzip();
        // Rule endpoints are immutable, so fall back to the synced record's keys if a calendar
        // is not present locally.
        let source = key(&rule.source.id).or(known_source);
        let destination = key(&rule.destination.id).or(known_destination);
        let (Some(source), Some(destination)) = (source, destination) else {
            log::warn!("skipping mirroring rule sync: source or destination calendar is missing");
            return Ok(());
        };
        self.put(&MirroringRuleRecord {
            id: rule.id,
            name: rule.name,
            enabled: rule.enabled,
            source,
            destination,
            source_name: name(&rule.source.id).unwrap_or(rule.source.name),
            destination_name: name(&rule.destination.id).unwrap_or(rule.destination.name),
            options: rule.options,
        })
    }

    /// Returns true if the rule's source is an iCloud calendar matched only by key and not yet
    /// confirmed by the user.
    fn is_unconfirmed(&self, rule: &MirroringRule) -> Result<bool> {
        let source = rule.source.id.as_ref();
        let source = source.and_then(|id| self.keys.calendar(id));
        let Some(source) = source else {
            return Ok(false);
        };
        let confirmed = self.tx.confirmed_mirroring_source(&rule.id)?;
        Ok(!is_certain_source(source, confirmed.as_ref()))
    }

    /// Propagates updated sync keys for renamed iCloud source calendars. Only runs on devices
    /// where the source was created or explicitly confirmed, since calendar names are not unique.
    fn rename_mirroring_sources(&self) -> Result<()> {
        for rule in self.tx.mirroring_rules()? {
            let Some(id) = &rule.source.id else { continue };
            let is_live = self
                .keys
                .calendar(id)
                .is_some_and(|calendar| calendar.source == SourceKind::ICloud);
            if !is_live || self.is_unconfirmed(&rule)? {
                continue;
            }
            let stored = self.get::<MirroringRuleRecord>(rule.id.as_str())?;
            if stored.is_some_and(|stored| Some(&stored.source) != self.keys.of(id)) {
                self.put_mirroring_rule(rule)?;
            }
        }
        Ok(())
    }

    fn defaults_changed(&self) -> Result<()> {
        self.put(&AlertSettings {
            defaults: self.tx.alert_defaults()?,
        })
    }

    fn setting_changed(&self, name: &str) -> Result<()> {
        let stored = self.get::<AppPreferences>(AppPreferences::KEY)?;
        if self.joining && stored.is_some() {
            // Account preferences were already applied during initial join.
            return Ok(());
        }
        // Patch only the changed field when a record exists so we do not clobber a
        // default calendar configured on another device that this device lacks.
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
        // Skip local-only iCloud events until EventKit assigns a cross-device UID
        // (which triggers another change mark).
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
            // Deleted, or moved to an externally synced calendar.
            self.delete::<LocalEvent>(id)?;
        }
        let Some(event) = event else { return Ok(()) };
        match source {
            Some(SourceKind::Local) => self.put(&LocalEvent(event)),
            Some(SourceKind::Google) => {
                let known = match google_alerts {
                    Some(known) => known,
                    // Load once per drain; initial Google sync can touch thousands of events.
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

    /// Syncs custom alerts on Google events that exceed Google's native alert representation.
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

    /// Builds an `EventAlertsRecord` for `event` (used for both upserts and key derivation).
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
                SourceKind::Link | SourceKind::ICloud | SourceKind::Birthdays => {}
            }
        }
        for rule in self.tx.alert_rules()? {
            self.put_rule(rule)?;
        }
        for rule in self.tx.mirroring_rules()? {
            self.put_mirroring_rule(rule)?;
        }
        for (uid, alerts) in self.tx.live_alerts()? {
            self.put_live_alerts(&uid, alerts)?;
        }
        self.defaults_changed()?;
        // Preserve existing account preferences if already present.
        if !self.exists::<AppPreferences>(AppPreferences::KEY)? {
            let names = [DEFAULT_CALENDAR, DEFAULT_EVENT_MINUTES];
            self.put_app_preferences(AppPreferences::default(), &names)?;
        }
        Ok(())
    }

    /// Deletes an untouched default "Personal" calendar on join so each device does not
    /// create a duplicate.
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
                && !calendar.muted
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
            MirroringRuleRecord::KIND => match change.decode::<MirroringRuleRecord>()? {
                Some(rule) if rule.id.as_str() == key => self.apply_mirroring_rule(rule),
                Some(_) => Err(Error::Damaged),
                // The device that initiated deletion handles removing or detaching copies.
                None => {
                    let id = MirroringRuleId(key.to_owned());
                    self.tx.delete_mirroring_rule(&id)?;
                    self.changes = self.changes | MIRRORING;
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
            // Local event upserts run in `settle`; unknown kinds are ignored for forward compatibility.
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

    /// Applies a synced mirroring rule locally, leaving endpoint IDs as `None` if absent on this
    /// device while preserving their keys in the sync record.
    fn apply_mirroring_rule(&mut self, record: MirroringRuleRecord) -> Result<()> {
        let rules = self.tx.mirroring_rules()?;
        let present = rules.into_iter().find(|rule| rule.id == record.id);
        // Prefer the locally confirmed source calendar regardless of current key collisions.
        let confirmed = self.tx.confirmed_mirroring_source(&record.id)?;
        let source = confirmed
            .filter(|id| self.keys.calendar(id).is_some())
            .or_else(|| self.keys.only(&record.source).map(|one| one.id.clone()));
        // Preserve the previously bound source ID when multiple calendars share the same key.
        let source = source.or_else(|| {
            let id = present.and_then(|rule| rule.source.id)?;
            (self.keys.of(&id) == Some(&record.source)).then_some(id)
        });
        let destination = self.keys.only(&record.destination);
        // Only bind destination calendars with a stable, non-spoofable identity.
        let destination = destination.filter(|one| keys::has_identity(one));
        let rule = MirroringRule {
            id: record.id,
            name: record.name,
            enabled: record.enabled,
            destination: MirroredCalendar {
                id: destination.map(|one| one.id.clone()),
                name: record.destination_name,
            },
            source: MirroredCalendar {
                id: source,
                name: record.source_name,
            },
            options: record.options,
        };
        self.tx.upsert_mirroring_rule(&rule)?;
        self.changes = self.changes | MIRRORING;
        Ok(())
    }

    /// Re-applies mirroring rules referencing any calendar key matching `is_new`.
    fn apply_mirroring_rules_with(&mut self, is_new: impl Fn(&str) -> bool) -> Result<()> {
        for rule in records::list::<MirroringRuleRecord>(&self.state)? {
            if is_new(&rule.source) || is_new(&rule.destination) {
                self.apply_mirroring_rule(rule)?;
            }
        }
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
            muted: false,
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
            // Re-apply preferences, rules, and default calendar that may have arrived earlier.
            if let Some(preferences) = self.get::<CalendarPreferences>(key)? {
                self.apply_preferences(&preferences)?;
            }
            for rule in records::list::<RuleRecord>(&self.state)? {
                let mut names = rule.calendars.iter().flatten();
                if names.any(|name| name == key) {
                    self.apply_rule(rule)?;
                }
            }
            self.apply_mirroring_rules_with(|name| name == key)?;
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

    /// Falls back to automatic selection if the calendar is not on this device without
    /// modifying the synced record, so it applies once the calendar arrives.
    fn apply_default_calendar(&mut self, id: Option<&str>) -> Result<()> {
        let id = id.map(|id| CalendarId(id.to_owned()));
        // Match by stable unforgeable ID only; see `keys.rs`.
        let chosen = id.filter(|id| self.keys.calendar(id).is_some_and(keys::has_identity));
        self.tx.set_setting(DEFAULT_CALENDAR, chosen.as_ref())?;
        self.changes.settings = true;
        Ok(())
    }

    fn apply_preferences(&mut self, preferences: &CalendarPreferences) -> Result<()> {
        // Record any `icloud+color:` disambiguation; re-keyed calendars pick this up next round.
        keys::learn_from(self.tx, &preferences.calendar)?;
        let Some(mut calendar) = self.keys.only(&preferences.calendar).cloned() else {
            return Ok(());
        };
        calendar.visible = preferences.visible;
        calendar.sort_order = preferences.sort_order;
        calendar.default_alerts = preferences.default_alerts.clone();
        calendar.muted = preferences.muted;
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
        // Key encodes `(calendar, uid, occurrence)` even on tombstones.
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

    /// Upserts changed local events as well as previously deferred events whose parent
    /// calendar or recurring series has now arrived.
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
        // Upsert base series rows before override rows to satisfy foreign-key dependencies.
        events.sort_by_key(Event::is_override);
        for event in events {
            let present = self.tx.event(&event.id)?;
            let is_wanted = match &present {
                None => true,
                // Skip unchanged records so oversized local rows are not clobbered.
                Some(_) if !changed.contains(event.id.as_str()) => false,
                Some(present) => {
                    // Prevent a remote local-event ID from overwriting a non-local calendar's event.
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
                // Parent series may not have arrived yet, or the record is invalid; defer without blocking.
                Err(_) => log::debug!("deferring event upsert until dependency arrives"),
            }
        }
        Ok(())
    }
}

fn only(keys: &BTreeSet<String>) -> Option<&String> {
    keys.first().filter(|_| keys.len() == 1)
}

/// Broad invalidation for calendar add/remove/appearance changes affecting events, alerts, and defaults.
const EVERYTHING: ChangeSet = ChangeSet {
    calendars: true,
    events: true,
    alerts: true,
    settings: true,
    reminders: false,
};

/// Mirroring rules control copy visibility and alert suppression, so changes affect events
/// and alerts as well as settings.
const MIRRORING: ChangeSet = ChangeSet {
    settings: true,
    ..ChangeSet::EVENTS
};
