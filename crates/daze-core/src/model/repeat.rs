//! Structured representation of the repeat options supported by the event editor.
//!
//! [`super::event::Recurrence`] stores raw `RRULE` text so provider rules round-trip intact.
//! This module models the subset editable in the UI; unsupported rules display as "Custom"
//! and are preserved unchanged.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepeatRule {
    pub frequency: Frequency,
    /// Every `interval` days, weeks, months or years. At least 1.
    pub interval: u32,
    /// For [`Frequency::Weekly`]: the days it happens on. Empty means the start's weekday.
    pub weekdays: Vec<Weekday>,
    /// For [`Frequency::Monthly`]: by date or by weekday position.
    pub monthly: MonthlyMode,
    pub end: RepeatEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MonthlyMode {
    /// The same date each month, such as the 15th.
    DayOfMonth,
    /// The same weekday position each month, such as the third Tuesday or the last Friday.
    /// Which one is taken from the start date.
    WeekdayOfMonth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RepeatEnd {
    Never,
    /// After this many occurrences in total.
    Count(u32),
    /// The last day an occurrence may start on, in the event's own zone.
    Until(Date),
}
