//! Mirroring rules and the mark that their copies carry. See [`crate::mirroring`].

use serde::{Deserialize, Serialize};

use super::ids::{CalendarId, MirroringRuleId};

/// Marks an event as a copy that a mirroring rule made.
///
/// Both parts are hashes, so the mark says nothing about the rule or the source to anyone who
/// can read the destination. [`crate::mirroring::mark`] makes them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Mirror {
    pub rule: String,
    pub source: String,
}

/// Copies events one way from a calendar to another and keeps the copies up to date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirroringRule {
    pub id: MirroringRuleId,
    /// `None` is named after its calendars.
    pub name: Option<String>,
    pub enabled: bool,
    pub source: MirroredCalendar,
    pub destination: MirroredCalendar,
    pub options: MirroringOptions,
}

/// One end of a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirroredCalendar {
    /// `None` when no calendar on this device is the one that was chosen on another.
    pub id: Option<CalendarId>,
    /// What it was last called, to name a calendar that isn't here.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirroringOptions {
    pub weeks_ahead: u32,
    pub all_day: bool,
    pub free: bool,
    /// Invitations the user hasn't answered.
    pub unanswered: bool,
    pub title: MirrorTitle,
    pub location: bool,
    pub notes: bool,
}

impl MirroringOptions {
    pub const MOST_WEEKS: u32 = 52;
}

impl Default for MirroringOptions {
    fn default() -> Self {
        Self {
            weeks_ahead: 8,
            all_day: true,
            free: false,
            unanswered: true,
            title: MirrorTitle::default(),
            location: false,
            notes: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MirrorTitle {
    Original,
    Text(String),
}

impl Default for MirrorTitle {
    fn default() -> Self {
        Self::Text("Busy".to_string())
    }
}
