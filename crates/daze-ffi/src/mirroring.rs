//! Calendar mirroring rule management. The engine executes rules automatically; this module
//! exposes settings and CRUD operations over FFI.

use daze_core::engine::{self as core, Engine, MirroringDraft, MirroringWait};
use daze_core::model as m;
use jiff::Timestamp;

use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};

/// Title strategy for mirrored event copies.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MirrorTitleView {
    Original,
    Text { text: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroringOptionsView {
    /// Mirroring horizon in weeks (1–52).
    pub weeks_ahead: u32,
    pub includes_all_day: bool,
    /// Include events marked as free.
    pub includes_free: bool,
    /// Include unanswered event invitations.
    pub includes_unanswered: bool,
    pub title: MirrorTitleView,
    pub includes_location: bool,
    pub includes_notes: bool,
}

/// Source or destination calendar endpoint of a mirroring rule.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroredCalendarView {
    /// `None` if the calendar is unavailable on this device or pending confirmation (see
    /// [`MirroringWaitView::Unconfirmed`]).
    pub id: Option<String>,
    pub name: String,
    pub color: Option<String>,
    pub account_name: Option<String>,
}

/// Candidate iCloud source calendar matched for a rule synced from another device. Shared
/// calendar names and colors are attacker-controlled and EventKit does not expose ownership,
/// so the user must confirm the match before mirroring runs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroringCandidateView {
    /// Calendar ID to pass to `confirm_mirroring_source`.
    pub calendar_id: String,
    pub name: String,
    pub color: String,
    /// Display name of the containing system account.
    pub account_name: Option<String>,
    /// True if the calendar is read-only.
    pub is_read_only: bool,
    pub is_subscribed: bool,
    /// Name of another iCloud calendar with a conflicting name matching this candidate or the
    /// rule's recorded source name.
    pub namesake: Option<String>,
}

/// Reason a mirroring rule is paused. `calendar` names the blocking calendar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MirroringWaitView {
    /// Calendar is not present on this device.
    Missing {
        calendar: String,
    },
    /// Calendar access permission has not been granted.
    NoAccess {
        calendar: String,
    },
    SignIn {
        calendar: String,
    },
    /// Last sync refresh for this calendar failed.
    Failed {
        calendar: String,
    },
    /// Calendar data is stale and needs a refresh.
    Stale {
        calendar: String,
    },
    /// Destination calendar is no longer writable.
    ReadOnly {
        calendar: String,
    },
    /// Conflicts with another rule using the same source and destination calendars.
    Duplicate,
    /// Synced rule whose matched iCloud source calendar awaits user confirmation via
    /// `confirm_mirroring_source`.
    Unconfirmed {
        calendar: String,
        calendar_id: String,
    },
}

/// Runtime execution status of a mirroring rule on this device since launch.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct MirroringStatusView {
    pub last_run_ms: Option<i64>,
    pub waiting: Option<MirroringWaitView>,
    /// Number of copies rejected by the destination calendar. Retried when the source event or
    /// rule changes.
    pub refused: u32,
    /// Human-readable description of the last failure.
    pub problem: Option<String>,
    /// True while background mirroring work is in progress.
    pub is_working: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroringRuleView {
    pub id: String,
    /// Optional custom name; `None` falls back to a name derived from the calendars.
    pub name: Option<String>,
    pub enabled: bool,
    pub source: MirroredCalendarView,
    pub destination: MirroredCalendarView,
    pub options: MirroringOptionsView,
    pub status: MirroringStatusView,
    /// Populated when `status.waiting` is [`MirroringWaitView::Unconfirmed`].
    pub candidate: Option<MirroringCandidateView>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroringRuleDraft {
    /// `None` when creating a new rule.
    pub id: Option<String>,
    pub name: Option<String>,
    pub enabled: bool,
    /// Ignored when updating an existing rule (along with `destination_id`); endpoints are immutable.
    pub source_id: String,
    pub destination_id: String,
    pub options: MirroringOptionsView,
}

/// Returns the default mirroring options for a new rule.
#[uniffi::export]
pub fn default_mirroring_options() -> MirroringOptionsView {
    m::MirroringOptions::default().into()
}

#[uniffi::export]
impl DazeEngine {
    /// Returns all mirroring rules ordered by name.
    pub fn mirroring_rules(&self) -> Result<Vec<MirroringRuleView>, DazeError> {
        let calendars = self.engine.calendars().map_err(bad_input)?;
        let end = |end: m::MirroredCalendar| {
            let there = calendars
                .iter()
                .find(|one| Some(&one.id) == end.id.as_ref());
            MirroredCalendarView {
                id: there.map(|calendar| calendar.id.0.clone()),
                color: there.map(|calendar| calendar.color.clone()),
                account_name: there.and_then(|calendar| self.engine.account_name(calendar)),
                name: end.name,
            }
        };
        let rules = self.engine.mirroring_rules().map_err(bad_input)?;
        let views = rules.into_iter().map(|item| MirroringRuleView {
            id: item.rule.id.0,
            name: item.rule.name,
            enabled: item.rule.enabled,
            source: end(item.rule.source),
            destination: end(item.rule.destination),
            options: item.rule.options.into(),
            status: item.status.into(),
            candidate: item.candidate.map(Into::into),
        });
        Ok(views.collect())
    }

    /// Returns IDs of writable calendars eligible as mirroring destinations. Any calendar except
    /// the birthdays calendar may be a source.
    pub fn mirroring_destinations(&self) -> Result<Vec<String>, DazeError> {
        let calendars = self.engine.calendars().map_err(bad_input)?;
        let writable = calendars.into_iter().filter(Engine::can_hold_copies);
        Ok(writable.map(|calendar| calendar.id.0).collect())
    }

    /// Creates or updates a mirroring rule and returns its ID. Mirroring runs asynchronously in
    /// the background. Fails with `InvalidInput` if source and destination are identical or a
    /// rule for that pair already exists.
    pub fn save_mirroring_rule(&self, draft: MirroringRuleDraft) -> Result<String, DazeError> {
        let saved = self.engine.save_mirroring_rule(&MirroringDraft {
            id: draft.id.map(m::MirroringRuleId),
            name: draft.name,
            enabled: draft.enabled,
            source: draft.source_id.into(),
            destination: draft.destination_id.into(),
            options: draft.options.into(),
        });
        Ok(saved.map_err(bad_input)?.0)
    }

    /// Confirms the candidate iCloud source calendar from [`MirroringWaitView::Unconfirmed`] for
    /// a synced mirroring rule.
    pub fn confirm_mirroring_source(
        &self,
        rule_id: String,
        calendar_id: String,
    ) -> Result<(), DazeError> {
        self.engine
            .confirm_mirroring_source(&rule_id.into(), &calendar_id.into())
            .map_err(bad_input)
    }

    /// Enables or disables a rule. Disabling preserves existing mirrored copies.
    pub fn set_mirroring_rule_enabled(
        &self,
        rule_id: String,
        enabled: bool,
    ) -> Result<(), DazeError> {
        self.engine
            .set_mirroring_rule_enabled(&rule_id.into(), enabled)
            .map_err(bad_input)
    }

    /// Deletes a mirroring rule and its copies. When `keep_copies` is true, copies are retained
    /// as standalone events.
    pub fn delete_mirroring_rule(
        &self,
        rule_id: String,
        keep_copies: bool,
    ) -> Result<(), DazeError> {
        self.engine
            .delete_mirroring_rule(&rule_id.into(), keep_copies)
            .map_err(bad_input)
    }

    /// Returns whether mirrored copies are shown even when their source calendar is visible.
    /// Defaults to false and is stored per device.
    pub fn shows_mirrored_copies(&self) -> Result<bool, DazeError> {
        self.engine.shows_mirrored_copies().map_err(bad_input)
    }

    pub fn set_shows_mirrored_copies(&self, shows: bool) -> Result<(), DazeError> {
        self.engine
            .set_shows_mirrored_copies(shows)
            .map_err(bad_input)
    }
}

impl From<m::MirroringOptions> for MirroringOptionsView {
    fn from(options: m::MirroringOptions) -> Self {
        Self {
            weeks_ahead: options.weeks_ahead,
            includes_all_day: options.all_day,
            includes_free: options.free,
            includes_unanswered: options.unanswered,
            title: match options.title {
                m::MirrorTitle::Original => MirrorTitleView::Original,
                m::MirrorTitle::Text(text) => MirrorTitleView::Text { text },
            },
            includes_location: options.location,
            includes_notes: options.notes,
        }
    }
}

impl From<MirroringOptionsView> for m::MirroringOptions {
    fn from(options: MirroringOptionsView) -> Self {
        Self {
            weeks_ahead: options.weeks_ahead,
            all_day: options.includes_all_day,
            free: options.includes_free,
            unanswered: options.includes_unanswered,
            title: match options.title {
                MirrorTitleView::Original => m::MirrorTitle::Original,
                MirrorTitleView::Text { text } => m::MirrorTitle::Text(text),
            },
            location: options.includes_location,
            notes: options.includes_notes,
        }
    }
}

impl From<core::MirroringCandidate> for MirroringCandidateView {
    fn from(candidate: core::MirroringCandidate) -> Self {
        Self {
            calendar_id: candidate.calendar.id.0,
            name: candidate.calendar.name,
            color: candidate.calendar.color,
            account_name: candidate.account,
            is_read_only: !candidate.calendar.capabilities.edit_events,
            is_subscribed: candidate.is_subscribed,
            namesake: candidate.namesake,
        }
    }
}

impl From<MirroringWait> for MirroringWaitView {
    fn from(wait: MirroringWait) -> Self {
        match wait {
            MirroringWait::Missing { calendar } => Self::Missing { calendar },
            MirroringWait::NoAccess { calendar } => Self::NoAccess { calendar },
            MirroringWait::SignIn { calendar } => Self::SignIn { calendar },
            MirroringWait::Failed { calendar } => Self::Failed { calendar },
            MirroringWait::Stale { calendar } => Self::Stale { calendar },
            MirroringWait::ReadOnly { calendar } => Self::ReadOnly { calendar },
            MirroringWait::Duplicate => Self::Duplicate,
            MirroringWait::Unconfirmed { calendar, id } => Self::Unconfirmed {
                calendar,
                calendar_id: id.0,
            },
        }
    }
}

impl From<core::MirroringStatus> for MirroringStatusView {
    fn from(status: core::MirroringStatus) -> Self {
        Self {
            last_run_ms: status.last_run.map(Timestamp::as_millisecond),
            waiting: status.waiting.map(Into::into),
            refused: status.refused,
            problem: status.problem,
            is_working: status.is_working,
        }
    }
}
