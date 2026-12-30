//! Mirroring rules, which copy events from one calendar to another. The engine runs them by
//! itself; these calls are for the settings.

use daze_core::engine::{self as core, Engine, MirroringDraft, MirroringWait};
use daze_core::model as m;
use jiff::Timestamp;

use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};

/// What copies are called.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MirrorTitleView {
    Original,
    Text { text: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroringOptionsView {
    /// From 1 to 52.
    pub weeks_ahead: u32,
    pub includes_all_day: bool,
    /// Whether events shown as free are copied.
    pub includes_free: bool,
    /// Whether invitations the user hasn't answered are copied.
    pub includes_unanswered: bool,
    pub title: MirrorTitleView,
    pub includes_location: bool,
    pub includes_notes: bool,
}

/// One end of a rule.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroredCalendarView {
    /// `None` when the calendar isn't on this device, or only seems to be: see
    /// [`MirroringWaitView::Unconfirmed`].
    pub id: Option<String>,
    pub name: String,
    pub color: Option<String>,
    pub account_name: Option<String>,
}

/// The iCloud calendar that a rule from another device seems to copy from. Whoever shares a
/// calendar picks its name and color, and the system doesn't say who owns it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroringCandidateView {
    /// For `confirm_mirroring_source`.
    pub calendar_id: String,
    pub name: String,
    pub color: String,
    /// The title of the system's account it is in.
    pub account_name: Option<String>,
    /// Its events can't be changed.
    pub is_read_only: bool,
    pub is_subscribed: bool,
    /// The name of another iCloud calendar that is called like this one, or like the one the rule
    /// names.
    pub namesake: Option<String>,
}

/// Why a rule isn't running right now. `calendar` is the name of the one it waits for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MirroringWaitView {
    /// The calendar isn't on this device.
    Missing {
        calendar: String,
    },
    /// Daze has no access to iCloud calendars.
    NoAccess {
        calendar: String,
    },
    SignIn {
        calendar: String,
    },
    /// The calendar's last refresh failed.
    Failed {
        calendar: String,
    },
    /// The calendar hasn't been refreshed for a while.
    Stale {
        calendar: String,
    },
    /// The calendar doesn't take changes anymore.
    ReadOnly {
        calendar: String,
    },
    /// Another rule copies between the same calendars.
    Duplicate,
    /// The rule came from another device, and the user has yet to say that this iCloud calendar is
    /// the one it means. See `confirm_mirroring_source`.
    Unconfirmed {
        calendar: String,
        calendar_id: String,
    },
}

/// How a rule has been doing on this device since the app started.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct MirroringStatusView {
    pub last_run_ms: Option<i64>,
    pub waiting: Option<MirroringWaitView>,
    /// How many copies the destination refused. They are tried again when the event or the rule
    /// changes.
    pub refused: u32,
    /// Why, as a sentence.
    pub problem: Option<String>,
    /// More copies follow soon.
    pub is_working: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroringRuleView {
    pub id: String,
    /// `None` is named after its calendars.
    pub name: Option<String>,
    pub enabled: bool,
    pub source: MirroredCalendarView,
    pub destination: MirroredCalendarView,
    pub options: MirroringOptionsView,
    pub status: MirroringStatusView,
    /// Set while the rule is [`MirroringWaitView::Unconfirmed`].
    pub candidate: Option<MirroringCandidateView>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MirroringRuleDraft {
    /// `None` for a new rule.
    pub id: Option<String>,
    pub name: Option<String>,
    pub enabled: bool,
    /// Ignored for an existing rule, as is `destination_id`: its calendars can't change.
    pub source_id: String,
    pub destination_id: String,
    pub options: MirroringOptionsView,
}

/// What a new rule starts with.
#[uniffi::export]
pub fn default_mirroring_options() -> MirroringOptionsView {
    m::MirroringOptions::default().into()
}

#[uniffi::export]
impl DazeEngine {
    /// Every mirroring rule, by name.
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

    /// The IDs of the calendars that can receive copies. Any calendar can be a source.
    pub fn mirroring_destinations(&self) -> Result<Vec<String>, DazeError> {
        let calendars = self.engine.calendars().map_err(bad_input)?;
        let writable = calendars.into_iter().filter(Engine::can_hold_copies);
        Ok(writable.map(|calendar| calendar.id.0).collect())
    }

    /// Creates or changes a rule and returns its ID. Its copies follow in the background. Fails
    /// with `InvalidInput` if both calendars are the same or already have a rule.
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

    /// The user says that this calendar, from [`MirroringWaitView::Unconfirmed`], is the one that
    /// a rule copies from.
    pub fn confirm_mirroring_source(
        &self,
        rule_id: String,
        calendar_id: String,
    ) -> Result<(), DazeError> {
        self.engine
            .confirm_mirroring_source(&rule_id.into(), &calendar_id.into())
            .map_err(bad_input)
    }

    /// Turning a rule off leaves its copies as they are.
    pub fn set_mirroring_rule_enabled(
        &self,
        rule_id: String,
        enabled: bool,
    ) -> Result<(), DazeError> {
        self.engine
            .set_mirroring_rule_enabled(&rule_id.into(), enabled)
            .map_err(bad_input)
    }

    /// Deletes a rule and its copies. With `keep_copies` they become ordinary events instead.
    pub fn delete_mirroring_rule(
        &self,
        rule_id: String,
        keep_copies: bool,
    ) -> Result<(), DazeError> {
        self.engine
            .delete_mirroring_rule(&rule_id.into(), keep_copies)
            .map_err(bad_input)
    }

    /// Whether copies are shown even while the calendar they come from is. Off unless set, and
    /// only for this device.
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
