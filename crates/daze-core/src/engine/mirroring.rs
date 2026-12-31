//! Mirroring rule execution and settings. [`crate::mirroring`] defines copy semantics and
//! plans writes; this module reads source and destination calendars and applies the plan.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use tokio::sync::Notify;
use tokio::task::block_in_place;

use super::{ChangeSet, Core, Engine, kind, lock};
use crate::error::{Error, Result};
use crate::mirroring::copies::{Copy, Reach, Source, copies_of};
use crate::mirroring::plan::{
    Action, Existing, Plan, Settings, ending, plan, series_without_source,
};
use crate::mirroring::{is_certain_source, is_copy_of, mark, rule_tag};
use crate::model::{
    Calendar, CalendarId, Changes, Event, EventId, MirrorTitle, MirroredCalendar, MirroringOptions,
    MirroringRule, MirroringRuleId, SourceKind, Window,
};
use crate::provider::Located;
use crate::store::{EndedRule, SHOW_MIRRORED_COPIES};

/// How far back copies are kept up to date. Events that ended earlier are treated as history.
const BACK: SignedDuration = SignedDuration::from_hours(14 * 24);
/// Buffer past each end of the mirroring window where existing copies are retained. Exceeds the
/// maximum offset between any two time zones.
const SLACK: SignedDuration = SignedDuration::from_hours(48);
/// Minimum lookahead when reading an iCloud series to find modified occurrences.
const LIVE_AHEAD: SignedDuration = SignedDuration::from_hours(365 * 24);

/// Grace period before reverting another device's change. Longer than the interval between two
/// refreshes. iCloud sync latency is higher and has no completion signal.
const PATIENCE: SignedDuration = SignedDuration::from_mins(10);
const PATIENCE_WITH_ICLOUD: SignedDuration = SignedDuration::from_mins(60);

/// Maximum copies written per rule per run so a new rule for a large calendar stays within
/// Google's per-minute rate limits.
const MOST_WRITES: usize = 50;
/// Delay before resuming a rule that has more copies to write.
const NEXT_BATCH: SignedDuration = SignedDuration::from_secs(20);

/// Maximum age of a calendar's last sync before its data is considered stale.
const FRESH_GOOGLE: SignedDuration = SignedDuration::from_mins(60);
const FRESH_LINK: SignedDuration = SignedDuration::from_mins(3 * 60);

/// Debounce interval for coalescing closely spaced changes (such as a single refresh).
const SETTLE: Duration = Duration::from_millis(1_500);

const MOST_NAME: usize = 100;
const MOST_TITLE: usize = 200;

/// Why a rule is currently paused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirroringWait {
    /// The calendar does not exist on this device.
    Missing {
        calendar: String,
    },
    /// Daze does not have permission to read system calendars.
    NoAccess {
        calendar: String,
    },
    SignIn {
        calendar: String,
    },
    /// The last refresh failed.
    Failed {
        calendar: String,
    },
    /// Not refreshed yet, or the last refresh is too old.
    Stale {
        calendar: String,
    },
    /// The destination calendar is read-only.
    ReadOnly {
        calendar: String,
    },
    /// An older rule already mirrors between the same calendars.
    Duplicate,
    /// The rule synced from another device and the user has not yet confirmed that this iCloud
    /// calendar is the intended source ([`Engine::confirm_mirroring_source`]). Shared calendar
    /// owners control the name and contents, so neither can identify the calendar reliably.
    Unconfirmed {
        calendar: String,
        id: CalendarId,
    },
}

/// Runtime status of a mirroring rule on this device since startup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MirroringStatus {
    pub last_run: Option<Timestamp>,
    pub waiting: Option<MirroringWait>,
    /// Number of copies rejected by the destination, and the reason for the first rejection.
    pub refused: u32,
    pub problem: Option<String>,
    /// More copy batches are scheduled to run shortly.
    pub is_working: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirroringRuleItem {
    pub rule: MirroringRule,
    pub status: MirroringStatus,
    /// Calendar to ask the user to confirm if the rule is waiting for confirmation.
    pub candidate: Option<MirroringCandidate>,
}

/// Calendar matched to a synced rule from another device, with metadata for user confirmation.
/// Shared calendar owners choose its name and color; the remaining fields come from EventKit,
/// which does not expose whether a calendar is shared or who owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirroringCandidate {
    pub calendar: Calendar,
    /// Account title.
    pub account: Option<String>,
    pub is_subscribed: bool,
    /// Name of another iCloud calendar matching this calendar's name or the rule's stored source name.
    pub namesake: Option<String>,
}

/// Mirroring rule payload submitted by the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirroringDraft {
    /// `None` for a new rule.
    pub id: Option<MirroringRuleId>,
    pub name: Option<String>,
    pub enabled: bool,
    /// Source and destination calendars cannot be changed on an existing rule, so both are ignored on update.
    pub source: CalendarId,
    pub destination: CalendarId,
    pub options: MirroringOptions,
}

#[derive(Default)]
pub(super) struct Mirroring {
    wake: Arc<Notify>,
    /// Held for the duration of a mirroring run.
    running: std::sync::Mutex<()>,
    status: std::sync::Mutex<HashMap<MirroringRuleId, MirroringStatus>>,
}

impl Mirroring {
    /// Requests a mirroring run soon. No-op until [`Engine::start_mirroring`] is called.
    pub fn wake(&self) {
        self.wake.notify_one();
    }
}

/// Identifies mirrored copies based on the rules configured on this device.
pub(super) struct Copies {
    /// Indexed by the rule tag portion of the copy marker.
    rules: HashMap<String, KnownRule>,
}

struct KnownRule {
    id: MirroringRuleId,
    source: String,
    destination: CalendarId,
    /// Copies are hidden because their source calendar is also visible.
    is_hidden: bool,
}

impl Copies {
    /// Returns the rule that created `event`, checking the parent series for occurrences.
    fn rule_of(&self, event: &Event, series: Option<&Event>) -> Option<&KnownRule> {
        let row = series.unwrap_or(event);
        let rule = self.rules.get(&row.mirror.as_ref()?.rule)?;
        (row.calendar_id == rule.destination && is_copy_of(&rule.id, row)).then_some(rule)
    }

    pub fn is_copy(&self, event: &Event, series: Option<&Event>) -> bool {
        self.rule_of(event, series).is_some()
    }

    pub fn is_hidden(&self, event: &Event, series: Option<&Event>) -> bool {
        self.rule_of(event, series)
            .is_some_and(|rule| rule.is_hidden)
    }

    /// Returns the source calendar name for a mirrored copy, or `None` for any other event.
    pub fn source_of(&self, event: &Event, series: Option<&Event>) -> Option<&str> {
        self.rule_of(event, series).map(|rule| rule.source.as_str())
    }
}

impl Engine {
    /// Starts running mirroring rules in the background whenever relevant data changes.
    pub fn start_mirroring(&self) -> Result<()> {
        let core = Arc::downgrade(&self.core);
        let wake = self.core.mirroring.wake.clone();
        self.runtime()?.spawn(keep_mirroring(core, wake));
        self.core.mirroring.wake();
        Ok(())
    }

    /// Runs all mirroring rules immediately and flushes any queued writes.
    pub async fn run_mirroring(&self) -> Result<()> {
        let core = self.core.clone();
        self.run(async move { core.mirror().await.map(|_| ()) })
            .await
    }

    /// Lists all rules sorted by name. An unconfirmed source calendar has `id: None` and keeps the
    /// name recorded by the device that created the rule.
    pub fn mirroring_rules(&self) -> Result<Vec<MirroringRuleItem>> {
        let calendars = self.core.calendars()?;
        let status = lock(&self.core.mirroring.status).clone();
        let mut items = Vec::new();
        for mut rule in self.core.store.mirroring_rules()? {
            let source = self.core.source_of(&rule, &calendars)?;
            let destination = calendars
                .iter()
                .find(|one| Some(&one.id) == rule.destination.id.as_ref());
            let status = status.get(&rule.id).cloned().unwrap_or_default();
            let candidate = match &status.waiting {
                // The calendar's name may have changed since the rule last ran.
                Some(MirroringWait::Unconfirmed { id, .. }) if source.is_none() => {
                    self.candidate(id, &rule.source.name, &calendars)
                }
                _ => None,
            };
            if source.is_none() {
                rule.source.id = None;
            }
            for (end, there) in [
                (&mut rule.source, source),
                (&mut rule.destination, destination),
            ] {
                if let Some(calendar) = there {
                    end.name.clone_from(&calendar.name);
                }
            }
            items.push(MirroringRuleItem {
                status,
                candidate,
                rule,
            });
        }
        let key = |item: &MirroringRuleItem| {
            let rule = &item.rule;
            let name = rule
                .name
                .clone()
                .unwrap_or_else(|| rule.source.name.clone());
            (
                name.to_lowercase(),
                rule.destination.name.to_lowercase(),
                rule.id.clone(),
            )
        };
        items.sort_by_key(key);
        Ok(items)
    }

    fn candidate(
        &self,
        id: &CalendarId,
        rule_name: &str,
        calendars: &[Calendar],
    ) -> Option<MirroringCandidate> {
        let calendar = calendars.iter().find(|one| one.id == *id)?.clone();
        // Normalize names to detect case- and whitespace-insensitive collisions.
        let plain = |name: &str| name.trim().to_lowercase();
        let names = [plain(&calendar.name), plain(rule_name)];
        let namesake = calendars.iter().find(|one| {
            one.source == SourceKind::ICloud && one.id != *id && names.contains(&plain(&one.name))
        });
        let system = self.core.icloud.system_calendar(id);
        Some(MirroringCandidate {
            namesake: namesake.map(|one| one.name.clone()),
            is_subscribed: system.as_ref().is_some_and(|system| system.is_subscribed),
            account: system
                .map(|system| system.account)
                .filter(|account| !account.is_empty()),
            calendar,
        })
    }

    /// Returns whether the calendar can act as a mirroring destination. See [`crate::mirroring`]
    /// for why iCloud is excluded.
    pub fn can_hold_copies(calendar: &Calendar) -> bool {
        calendar.capabilities.edit_events
            && matches!(calendar.source, SourceKind::Local | SourceKind::Google)
    }

    pub fn save_mirroring_rule(&self, draft: &MirroringDraft) -> Result<MirroringRuleId> {
        let core = &self.core;
        let invalid = |message: &str| Err(Error::InvalidData(message.to_string()));
        let mut options = draft.options.clone();
        if !(1..=MirroringOptions::MOST_WEEKS).contains(&options.weeks_ahead) {
            return invalid("mirroring window must be between 1 and 52 weeks");
        }
        if let MirrorTitle::Text(text) = &options.title {
            let text = text.trim();
            if text.chars().count() > MOST_TITLE {
                return invalid("copied event title is too long");
            }
            options.title = if text.is_empty() {
                MirrorTitle::default()
            } else {
                MirrorTitle::Text(text.to_string())
            };
        }
        let name = draft.name.as_deref().map(str::trim);
        let name = name.filter(|name| !name.is_empty()).map(str::to_string);
        if name
            .as_ref()
            .is_some_and(|name| name.chars().count() > MOST_NAME)
        {
            return invalid("mirroring rule name is too long");
        }

        let _editing = lock(&core.editing);
        let rules = core.store.mirroring_rules()?;
        let rule = match &draft.id {
            Some(id) => {
                let old = rules.iter().find(|rule| rule.id == *id).cloned();
                let old = old.ok_or_else(|| Error::NotFound("mirroring rule".to_string()))?;
                MirroringRule {
                    name,
                    enabled: draft.enabled,
                    options,
                    ..old
                }
            }
            None => {
                let source = core.calendar(&draft.source)?;
                let destination = core.calendar(&draft.destination)?;
                if source.id == destination.id {
                    return invalid("source and destination calendars must differ");
                }
                if source.source == SourceKind::Birthdays {
                    return invalid("birthdays calendar cannot be mirrored");
                }
                if !Self::can_hold_copies(&destination) {
                    return Err(Error::ReadOnly(format!(
                        "calendar {} can't receive mirrored events",
                        destination.id
                    )));
                }
                for rule in &rules {
                    let is_same = rule.destination.id.as_ref() == Some(&destination.id)
                        && core
                            .source_of(rule, std::slice::from_ref(&source))?
                            .is_some();
                    if is_same {
                        return invalid("another rule already mirrors these calendars");
                    }
                }
                let end = |calendar: Calendar| MirroredCalendar {
                    id: Some(calendar.id),
                    name: calendar.name,
                };
                MirroringRule {
                    id: MirroringRuleId::generate(),
                    name,
                    enabled: draft.enabled,
                    source: end(source),
                    destination: end(destination),
                    options,
                }
            }
        };
        core.store.upsert_mirroring_rule(&rule)?;
        if let Some(source) = rule.source.id.as_ref().filter(|_| draft.id.is_none()) {
            let tag = rule_tag(&rule.id);
            core.store.confirm_mirroring_source(&tag, source)?;
        }
        core.rules_changed();
        Ok(rule.id)
    }

    /// Confirms that `calendar` is the intended source for rule `id` (see
    /// [`MirroringWait::Unconfirmed`]). Fails if the rule now references a different calendar.
    pub fn confirm_mirroring_source(
        &self,
        id: &MirroringRuleId,
        calendar: &CalendarId,
    ) -> Result<()> {
        let core = &self.core;
        let _editing = lock(&core.editing);
        let rules = core.store.mirroring_rules()?;
        let rule = rules.into_iter().find(|rule| rule.id == *id);
        let rule = rule.ok_or_else(|| Error::NotFound("mirroring rule".to_string()))?;
        if rule.source.id.as_ref() != Some(calendar) {
            return Err(Error::NotFound("mirroring rule calendar".to_string()));
        }
        let source = core.calendar(calendar)?;
        core.store
            .confirm_mirroring_source(&rule_tag(id), &source.id)?;
        core.rules_changed();
        Ok(())
    }

    /// Enables or disables a rule. Disabling a rule leaves existing copies untouched.
    pub fn set_mirroring_rule_enabled(&self, id: &MirroringRuleId, enabled: bool) -> Result<()> {
        let _editing = lock(&self.core.editing);
        let rules = self.core.store.mirroring_rules()?;
        let rule = rules.into_iter().find(|rule| rule.id == *id);
        let mut rule = rule.ok_or_else(|| Error::NotFound("mirroring rule".to_string()))?;
        if rule.enabled != enabled {
            rule.enabled = enabled;
            self.core.store.upsert_mirroring_rule(&rule)?;
            self.core.rules_changed();
        }
        Ok(())
    }

    /// Deletes a rule and removes its copies, or converts them to regular events when `keep_copies`
    /// is true. Only this device performs the cleanup; Google writes that cannot be sent
    /// immediately are queued.
    pub fn delete_mirroring_rule(&self, id: &MirroringRuleId, keep_copies: bool) -> Result<()> {
        self.core.delete_mirroring_rule(id, keep_copies)?;
        self.send_soon();
        Ok(())
    }

    /// Returns whether mirrored copies are shown even when their source calendar is visible.
    pub fn shows_mirrored_copies(&self) -> Result<bool> {
        let shows = self.core.store.setting(SHOW_MIRRORED_COPIES)?;
        Ok(shows.unwrap_or(false))
    }

    pub fn set_shows_mirrored_copies(&self, shows: bool) -> Result<()> {
        if self.shows_mirrored_copies()? != shows {
            self.core.store.set_setting(SHOW_MIRRORED_COPIES, &shows)?;
            self.core.announce(ChangeSet {
                settings: true,
                ..ChangeSet::EVENTS
            });
        }
        Ok(())
    }
}

/// Background loop that waits for changes and runs mirroring rules while the engine is alive.
async fn keep_mirroring(core: Weak<Core>, wake: Arc<Notify>) {
    let mut wait: Option<Duration> = None;
    loop {
        match wait {
            Some(wait) => {
                let _ = tokio::time::timeout(wait, wake.notified()).await;
            }
            None => wake.notified().await,
        }
        tokio::time::sleep(SETTLE).await;
        let Some(core) = core.upgrade() else {
            return;
        };
        wait = match core.mirror().await {
            Ok(again_at) => again_at.map(|at| {
                let wait = (core.clock)().duration_until(at);
                wait.unsigned_abs().max(SETTLE)
            }),
            Err(error) => {
                log::warn!("mirroring failed: {}", kind(&error));
                None
            }
        };
    }
}

/// Resolved source and destination calendars for a rule run.
struct Ends {
    source: Calendar,
    destination: Calendar,
}

impl Core {
    /// See [`Engine::delete_mirroring_rule`]. The caller sends the edits.
    pub(super) fn delete_mirroring_rule(
        &self,
        id: &MirroringRuleId,
        keep_copies: bool,
    ) -> Result<()> {
        let _running = lock(&self.mirroring.running);
        {
            let _editing = lock(&self.editing);
            let rules = self.store.mirroring_rules()?;
            let rule = rules.into_iter().find(|rule| rule.id == *id);
            let rule = rule.ok_or_else(|| Error::NotFound("mirroring rule".to_string()))?;
            let destination = rule.destination.id.and_then(|id| self.calendar(&id).ok());
            if let Some(calendar) = destination {
                if Engine::can_hold_copies(&calendar) {
                    let existing = self.existing_copies(&calendar, id)?;
                    self.write_copies(&calendar, id, ending(existing, keep_copies))?;
                }
                let ended = EndedRule {
                    rule: id.clone(),
                    destination: calendar.id,
                    keeps: keep_copies,
                };
                self.store.end_mirroring_rule(&ended, (self.clock)())?;
            }
            self.store.delete_mirroring_rule(id)?;
        }
        lock(&self.mirroring.status).remove(id);
        self.announce(ChangeSet {
            settings: true,
            ..ChangeSet::EVENTS
        });
        Ok(())
    }

    fn rules_changed(&self) {
        // Which copies are hidden depends on the active rules.
        self.announce(ChangeSet {
            settings: true,
            ..ChangeSet::EVENTS
        });
    }

    /// Returns the rule's source calendar if present in `calendars`. Unconfirmed iCloud calendars
    /// are treated as absent.
    fn source_of<'a>(
        &self,
        rule: &MirroringRule,
        calendars: &'a [Calendar],
    ) -> Result<Option<&'a Calendar>> {
        let source = calendars
            .iter()
            .find(|one| Some(&one.id) == rule.source.id.as_ref());
        let Some(source) = source else {
            return Ok(None);
        };
        let confirmed = match source.source {
            SourceKind::ICloud => self.store.confirmed_mirroring_source(&rule_tag(&rule.id))?,
            _ => None,
        };
        Ok(is_certain_source(source, confirmed.as_ref()).then_some(source))
    }

    /// Builds a lookup table for copies given the visible `calendars`. A copy is hidden when its
    /// source calendar is included in `calendars`.
    pub(super) fn copies(&self, calendars: &[Calendar]) -> Result<Copies> {
        let shows = self.store.setting(SHOW_MIRRORED_COPIES)?.unwrap_or(false);
        let mut copies = Copies {
            rules: HashMap::new(),
        };
        for rule in self.store.mirroring_rules()? {
            let source = self.source_of(&rule, calendars)?;
            // A rule whose destination is missing on this device has no local copies.
            let Some(destination) = rule.destination.id else {
                continue;
            };
            let known = KnownRule {
                source: source.map_or(rule.source.name, |calendar| calendar.name.clone()),
                is_hidden: !shows && source.is_some(),
                destination,
                id: rule.id,
            };
            copies.rules.insert(rule_tag(&known.id), known);
        }
        Ok(copies)
    }

    pub(super) fn check_not_copy(&self, located: &Located) -> Result<()> {
        if self
            .copies(&self.calendars()?)?
            .is_copy(&located.event, located.series.as_ref())
        {
            return Err(Error::ReadOnly(format!(
                "event {} is a mirrored copy; change the original instead",
                located.event.id
            )));
        }
        Ok(())
    }

    /// Runs all rules once and flushes queued edits. Returns the next scheduled run time, if any.
    pub(super) async fn mirror(&self) -> Result<Option<Timestamp>> {
        let (wrote, again_at) = block_in_place(|| self.run_rules())?;
        if wrote {
            self.send_edits().await;
        }
        Ok(again_at)
    }

    /// Runs all active and ended rules. Returns whether any writes occurred and the next
    /// scheduled run time.
    fn run_rules(&self) -> Result<(bool, Option<Timestamp>)> {
        let _running = lock(&self.mirroring.running);
        let now = (self.clock)();
        let rules = self.store.mirroring_rules()?;
        let ended = self.store.ended_mirroring_rules(now)?;
        if rules.is_empty() && ended.is_empty() {
            return Ok((false, None));
        }
        let mut wrote = false;
        let mut again_at: Option<Timestamp> = None;
        let mut statuses = HashMap::new();
        let calendars = self.calendars()?;
        // Calendar pairs already claimed by enabled rules in this pass.
        let mut pairs = HashSet::new();
        for rule in &rules {
            let before = lock(&self.mirroring.status).get(&rule.id).cloned();
            let mut status = MirroringStatus {
                last_run: before.and_then(|before| before.last_run),
                ..MirroringStatus::default()
            };
            if !rule.enabled {
                statuses.insert(rule.id.clone(), status);
                continue;
            }
            // Two devices may create duplicate rules independently; every device deterministically runs the first.
            let is_second = self
                .source_of(rule, &calendars)?
                .is_some_and(|source| !pairs.insert((&source.id, &rule.destination.id)));
            let ends = if is_second {
                Err(MirroringWait::Duplicate)
            } else {
                self.ends(rule, now)?
            };
            let done = match ends {
                Ok(ends) => self.run_rule(rule, &ends, now).map(Ok),
                Err(wait) => Ok(Err(wait)),
            };
            match done {
                Ok(Ok(run)) => {
                    wrote |= run.wrote;
                    status.last_run = Some(now);
                    status.refused = u32::try_from(run.problems.len()).unwrap_or(u32::MAX);
                    status.problem = run.problems.into_iter().next();
                    status.is_working = run.is_working;
                    let next = run.again_at.into_iter().chain(again_at);
                    again_at = next.min();
                }
                Ok(Err(wait)) => status.waiting = Some(wait),
                // One rule's failure should not block other rules.
                Err(error) => {
                    log::warn!("mirroring rule failed: {}", kind(&error));
                    status.problem = Some("Couldn't read or save mirrored events.".to_string());
                }
            }
            statuses.insert(rule.id.clone(), status);
        }
        for rule in ended {
            wrote |= self.clear_strays(&rule, now)?;
        }

        let quiet = |all: &HashMap<MirroringRuleId, MirroringStatus>| {
            let mut all = all.clone();
            all.values_mut().for_each(|status| status.last_run = None);
            all
        };
        let news = {
            let mut known = lock(&self.mirroring.status);
            let news = quiet(&known) != quiet(&statuses);
            *known = statuses;
            news
        };
        if wrote || news {
            self.announce(ChangeSet {
                calendars: false,
                events: wrote,
                alerts: false,
                settings: true,
                reminders: false,
            });
        }
        Ok((wrote, again_at))
    }

    /// Resolves both calendars if both are present and freshly synced; otherwise skips changes.
    fn ends(
        &self,
        rule: &MirroringRule,
        now: Timestamp,
    ) -> Result<std::result::Result<Ends, MirroringWait>> {
        let source = match self.end(&rule.source, now)? {
            Ok(calendar) => calendar,
            Err(wait) => return Ok(Err(wait)),
        };
        if self
            .source_of(rule, std::slice::from_ref(&source))?
            .is_none()
        {
            return Ok(Err(MirroringWait::Unconfirmed {
                calendar: source.name,
                id: source.id,
            }));
        }
        let destination = match self.end(&rule.destination, now)? {
            Ok(calendar) => calendar,
            Err(wait) => return Ok(Err(wait)),
        };
        if !Engine::can_hold_copies(&destination) {
            let calendar = destination.name;
            return Ok(Err(MirroringWait::ReadOnly { calendar }));
        }
        Ok(Ok(Ends {
            source,
            destination,
        }))
    }

    fn end(
        &self,
        end: &MirroredCalendar,
        now: Timestamp,
    ) -> Result<std::result::Result<Calendar, MirroringWait>> {
        let stored = match &end.id {
            Some(id) => self.store.calendar(id)?,
            None => None,
        };
        let Some(stored) = stored.filter(|calendar| !super::is_removed(calendar)) else {
            let calendar = end.name.clone();
            return Ok(Err(MirroringWait::Missing { calendar }));
        };
        let name = stored.name.clone();
        if !self.is_available(&stored) {
            let calendar = name;
            return Ok(Err(if self.icloud.has_access() {
                MirroringWait::Missing { calendar }
            } else {
                MirroringWait::NoAccess { calendar }
            }));
        }
        let (synced_at, error, limit) = match (&stored.google, &stored.link) {
            (Some(google), _) => {
                let account = match &stored.account_id {
                    Some(id) => self.store.account(id)?,
                    None => None,
                };
                if account.is_none_or(|account| account.needs_sign_in) {
                    return Ok(Err(MirroringWait::SignIn { calendar: name }));
                }
                (google.synced_at, &google.last_error, FRESH_GOOGLE)
            }
            (None, Some(link)) => (link.last_fetched_at, &link.last_error, FRESH_LINK),
            (None, None) => return Ok(Ok(self.with_capabilities(stored))),
        };
        if error.is_some() {
            return Ok(Err(MirroringWait::Failed { calendar: name }));
        }
        let is_fresh = |at: Timestamp| at <= now && at.duration_until(now) <= limit;
        if !synced_at.is_some_and(is_fresh) {
            return Ok(Err(MirroringWait::Stale { calendar: name }));
        }
        Ok(Ok(self.with_capabilities(stored)))
    }

    fn run_rule(&self, rule: &MirroringRule, ends: &Ends, now: Timestamp) -> Result<Run> {
        let Ends {
            source,
            destination,
        } = ends;
        let device = self.device();
        let zone = &device.zone;
        let tag = rule_tag(&rule.id);
        let reach = reach(rule, now);
        let is_live = source.source == SourceKind::ICloud;
        // Fetch live iCloud events before acquiring the editing lock because this calls another process.
        let live = is_live
            .then(|| self.read_live(source, reach.kept))
            .transpose()?;

        let _editing = lock(&self.editing);
        let (sources, unread) = match live {
            Some(live) => live,
            None => (self.read_stored(&source.id, reach.kept)?, HashSet::new()),
        };
        let mut unread: HashSet<String> = unread
            .iter()
            .map(|uid| mark(&rule.id, uid, None).source)
            .collect();
        let mut copies: Vec<Copy> = Vec::new();
        for one in &sources {
            match copies_of(rule, &destination.id, one, reach, zone) {
                Ok(made) => copies.extend(made),
                Err(error) => {
                    self.report_unusable(&one.event, &error);
                    unread.insert(mark(&rule.id, &one.event.uid, None).source);
                    let keys = one
                        .overrides
                        .iter()
                        .filter_map(|row| row.override_of.as_ref());
                    unread.extend(
                        keys.map(|of| mark(&rule.id, &one.event.uid, Some(&of.key)).source),
                    );
                }
            }
        }
        let existing = self.existing_copies(destination, &rule.id)?;

        let settings = Settings {
            now,
            history_before: reach.due.start,
            zone,
            anchor: (destination.source == SourceKind::Google).then_some(device.name.as_str()),
            patience: if is_live {
                PATIENCE_WITH_ICLOUD
            } else {
                PATIENCE
            },
            is_doubtful: is_live && sources.is_empty(),
        };
        if !series_without_source(&copies, &existing, &settings).is_empty() {
            copies.extend(self.ended_series(rule, ends, reach, &copies)?);
        }
        let memories = self.store.mirror_memories(&tag)?;
        let mut plan = plan(copies, &unread, existing, &memories, &settings);
        let is_waiting =
            !plan.steps.is_empty() && self.google.unsent_copies(&destination.id)? >= MOST_WRITES;
        let has_more = if is_waiting {
            // Drain already-queued writes first; Google may be rate-limiting.
            plan.steps.clear();
            true
        } else {
            plan.limit(MOST_WRITES)
        };
        self.apply(plan, destination, &rule.id, has_more, now)
    }

    fn apply(
        &self,
        plan: Plan,
        destination: &Calendar,
        rule: &MirroringRuleId,
        has_more: bool,
        now: Timestamp,
    ) -> Result<Run> {
        let actions: Vec<Action> = plan.steps.iter().map(|step| step.action.clone()).collect();
        let wrote = !actions.is_empty();
        if wrote {
            // Write copies before updating memories so an interruption simply re-compares on the next run.
            self.write_copies(destination, rule, actions)?;
        }
        self.store
            .set_mirror_memories(&rule_tag(rule), plan.memories())?;
        let next = has_more.then(|| now.checked_add(NEXT_BATCH).unwrap_or(now));
        Ok(Run {
            wrote,
            is_working: has_more,
            again_at: plan.again_at.into_iter().chain(next).min(),
            problems: plan.problems,
        })
    }

    fn read_live(
        &self,
        source: &Calendar,
        window: Window,
    ) -> Result<(Vec<Source>, HashSet<String>)> {
        let ahead = window.start.checked_add(LIVE_AHEAD).unwrap_or(window.end);
        let window = Window::new(window.start, window.end.max(ahead));
        let zone = self.device().zone;
        let whole = self.icloud.whole_events(&source.id, window, &zone)?;
        Ok((whole.events, whole.unread))
    }

    fn read_stored(&self, source: &CalendarId, window: Window) -> Result<Vec<Source>> {
        let ids = [source.clone()];
        let found = self.store.events_in_range(window, Some(&ids))?;
        let singles = found.singles.into_iter().chain(found.orphan_overrides);
        let whole = |event, overrides| Source {
            event,
            overrides,
            known: None,
        };
        let mut sources: Vec<Source> = singles
            .map(|mut event| {
                // Ignore stray recurrence rules on override rows.
                if event.is_override() {
                    event.recurrence = None;
                }
                whole(event, Vec::new())
            })
            .collect();
        let series = found.series.into_iter();
        sources.extend(series.map(|series| whole(series.event, series.overrides)));
        Ok(sources)
    }

    /// Returns copies for series that ended before the mirroring window so an ended series is
    /// truncated rather than deleted along with its past occurrences.
    fn ended_series(
        &self,
        rule: &MirroringRule,
        ends: &Ends,
        reach: Reach,
        known: &[Copy],
    ) -> Result<Vec<Copy>> {
        let zone = self.device().zone;
        let source = &ends.source;
        let sources = if source.source == SourceKind::ICloud {
            let back = SignedDuration::from_hours(365 * 24);
            let start = reach.kept.start.checked_sub(back).unwrap_or(Timestamp::MIN);
            let window = Window::new(start, reach.kept.start);
            self.icloud.whole_events(&source.id, window, &zone)?.events
        } else {
            let window = Window::new(Timestamp::MIN, reach.kept.start);
            self.read_stored(&source.id, window)?
        };
        let known: HashSet<&String> = known.iter().map(|copy| &copy.mark.source).collect();
        let ever = Window::new(Timestamp::MIN, reach.kept.end);
        let reach = Reach {
            due: reach.due,
            kept: ever,
        };
        let mut copies = Vec::new();
        for one in sources.iter().filter(|one| one.event.is_series()) {
            if let Ok(made) = copies_of(rule, &ends.destination.id, one, reach, &zone) {
                let is_wanted =
                    |copy: &Copy| copy.event.is_series() && !known.contains(&copy.mark.source);
                copies.extend(made.into_iter().filter(is_wanted).map(|copy| Copy {
                    is_due: false,
                    ..copy
                }));
            }
        }
        Ok(copies)
    }

    /// Returns verified copies created by `rule` in `destination`. Events with unverified markers
    /// are excluded and never modified.
    fn existing_copies(
        &self,
        destination: &Calendar,
        rule: &MirroringRuleId,
    ) -> Result<Vec<Existing>> {
        let unsent = self.google.unsent_events(&destination.id)?;
        let mut existing: Vec<Existing> = Vec::new();
        let mut overrides: HashMap<EventId, Vec<Event>> = HashMap::new();
        for row in self
            .store
            .mirrored_events(&destination.id, &rule_tag(rule))?
        {
            match &row.override_of {
                Some(of) => overrides.entry(of.series_id.clone()).or_default().push(row),
                None if !is_copy_of(rule, &row) => {}
                None => existing.push(Existing {
                    is_unsent: unsent.contains(&row.uid),
                    overrides: Vec::new(),
                    event: row,
                }),
            }
        }
        for one in &mut existing {
            one.overrides = overrides.remove(&one.event.id).unwrap_or_default();
        }
        Ok(existing)
    }

    /// Applies planned copy actions. Caller must hold the editing lock.
    fn write_copies(
        &self,
        destination: &Calendar,
        rule: &MirroringRuleId,
        actions: Vec<Action>,
    ) -> Result<()> {
        if actions.is_empty() {
            return Ok(());
        }
        if destination.source == SourceKind::Google {
            let zone = self.device().zone;
            let now = (self.clock)();
            return self
                .google
                .write_copies(destination, rule, actions, now, &zone);
        }
        let mut changes = Changes::default();
        for action in actions {
            match action {
                Action::Create(mut event) => {
                    let mark = event.mirror.as_ref();
                    let mark = mark.ok_or_else(|| {
                        Error::Other("mirrored copy requires a marker".to_string())
                    })?;
                    // Deterministic UID across devices so concurrent syncs converge on one row.
                    event.uid = crate::mirroring::uid(rule, mark, 0);
                    event.id = EventId::for_provider(&destination.id, &event.uid);
                    changes.upsert.push(event);
                }
                Action::Update { before, after } => {
                    if after.mirror.is_some() {
                        let strays = before.overrides.into_iter().map(|row| row.id);
                        changes.delete.extend(strays);
                    }
                    changes.upsert.push(after);
                }
                Action::Delete(before) => changes.delete.push(before.event.id),
            }
        }
        self.store.apply_changes(&changes, &destination.id)
    }

    /// Cleans up copies created by another device after a rule was deleted locally.
    fn clear_strays(&self, ended: &EndedRule, now: Timestamp) -> Result<bool> {
        let end = MirroredCalendar {
            id: Some(ended.destination.clone()),
            name: String::new(),
        };
        let Ok(calendar) = self.end(&end, now)? else {
            return Ok(false);
        };
        if !Engine::can_hold_copies(&calendar) {
            return Ok(false);
        }
        let _editing = lock(&self.editing);
        let mut existing = self.existing_copies(&calendar, &ended.rule)?;
        existing.retain(|one| !one.is_unsent && (!ended.keeps || one.event.mirror.is_some()));
        existing.truncate(MOST_WRITES);
        let wrote = !existing.is_empty();
        self.write_copies(&calendar, &ended.rule, ending(existing, ended.keeps))?;
        Ok(wrote)
    }
}

/// Outcome of running a single mirroring rule.
struct Run {
    wrote: bool,
    is_working: bool,
    again_at: Option<Timestamp>,
    problems: Vec<String>,
}

fn reach(rule: &MirroringRule, now: Timestamp) -> Reach {
    let weeks = rule.options.weeks_ahead.min(MirroringOptions::MOST_WEEKS);
    let ahead = SignedDuration::from_hours(i64::from(weeks) * 7 * 24);
    let start = now.checked_sub(BACK).unwrap_or(now);
    let end = now.checked_add(ahead).unwrap_or(now);
    let kept = Window::new(
        start.checked_sub(SLACK).unwrap_or(start),
        end.checked_add(SLACK).unwrap_or(end),
    );
    Reach {
        due: Window::new(start, end),
        kept,
    }
}
