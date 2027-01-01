//! Mirroring rule definitions and copy markers. See [`crate::mirroring`].

use serde::{Deserialize, Serialize};

use super::ids::{CalendarId, MirroringRuleId};

/// Marker identifying an event as a mirrored copy.
///
/// Both fields are hashes so observers of the destination calendar cannot learn the rule ID or
/// source event details. Constructed by [`crate::mirroring::mark`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Mirror {
    pub rule: String,
    pub source: String,
}

/// One-way rule that copies events from a source calendar to a destination calendar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirroringRule {
    pub id: MirroringRuleId,
    /// Optional custom name; falls back to calendar names when `None`.
    pub name: Option<String>,
    pub enabled: bool,
    pub source: MirroredCalendar,
    pub destination: MirroredCalendar,
    pub options: MirroringOptions,
    /// Whether the rule is shared with the account's other devices. A rule that is not stays on
    /// this device, and the others do not know it.
    #[serde(default = "synced_by_default")]
    pub synced: bool,
}

const fn synced_by_default() -> bool {
    true
}

/// Source or destination calendar reference for a mirroring rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirroredCalendar {
    /// `None` if no local calendar matches the calendar selected on another device.
    pub id: Option<CalendarId>,
    /// Last known display name, used when the calendar is absent on this device.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirroringOptions {
    pub weeks_ahead: u32,
    pub all_day: bool,
    pub free: bool,
    /// Include invitations the user has not responded to.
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
