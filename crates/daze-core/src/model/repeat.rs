//! The repeat choices the event editor offers, as a structured view of an `RRULE`.
//!
//! [`super::event::Recurrence`] keeps rules as text so anything a provider sends round-trips.
//! This is the subset a person can pick in the editor. A rule outside the subset is shown as
//! "Custom" and left untouched.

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
