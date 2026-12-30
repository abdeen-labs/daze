//! Checks on what the user entered. The messages say what to do about it.

use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::error::{Error, Result};
use crate::model::{AlertDefaults, AlertRule, AlertSpec, Condition, EventTime, Zone};
use crate::provider::WriteContext;

const DAY_MINUTES: u32 = 24 * 60;

/// How far ahead of its event an alert may be. Looking for pending alerts means expanding
/// events this far past the time asked about, so the limit keeps that quick, and it is only
/// right because no stored alert is further ahead. It is also Google's own limit.
pub(super) const MAX_ALERT_DAYS: u32 = 28;

/// `#RRGGBB`.
pub(crate) fn check_color(color: &str) -> Result<()> {
    if is_color(color) {
        return Ok(());
    }
    Err(Error::InvalidData(
        "a color must be written as #RRGGBB".to_string(),
    ))
}

pub(super) fn is_color(color: &str) -> bool {
    color
        .strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn check_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::InvalidData("a calendar needs a name".to_string()));
    }
    Ok(name.to_string())
}

pub(super) fn check_alerts(specs: &[AlertSpec]) -> Result<()> {
    for spec in specs {
        let in_range = match spec {
            AlertSpec::Before { minutes } => *minutes <= MAX_ALERT_DAYS * DAY_MINUTES,
            AlertSpec::OnDay {
                days_before,
                minute_of_day,
            } => {
                if u32::from(*minute_of_day) >= DAY_MINUTES {
                    return Err(Error::InvalidData(
                        "an alert's time of day must be between 00:00 and 23:59".to_string(),
                    ));
                }
                *days_before <= MAX_ALERT_DAYS
            }
        };
        if !in_range {
            return Err(Error::InvalidData(format!(
                "an alert can be at most {MAX_ALERT_DAYS} days before its event"
            )));
        }
    }
    Ok(())
}

pub(super) fn check_defaults(defaults: &AlertDefaults) -> Result<()> {
    check_alerts(&defaults.timed)?;
    check_alerts(&defaults.all_day)
}

pub(super) fn check_rule(rule: &AlertRule) -> Result<()> {
    check_alerts(&rule.alerts)?;
    for condition in &rule.conditions {
        if let Condition::TimeOfDay {
            from_minute,
            to_minute,
        } = condition
        {
            // The end is exclusive, so midnight at the end of the day is a fair choice.
            if u32::from(*from_minute) >= DAY_MINUTES || u32::from(*to_minute) > DAY_MINUTES {
                return Err(Error::InvalidData(
                    "a rule's time of day must be between 00:00 and 24:00".to_string(),
                ));
            }
        }
    }
    Ok(())
}

/// An event's time as it should be stored: zones exist and have their proper names, dates are
/// ones the engine can compute with, and the end isn't before the start.
pub(super) fn check_time(time: &EventTime, context: &WriteContext<'_>) -> Result<EventTime> {
    let (first, last) = match time {
        EventTime::AllDay { start, end } => (*start, *end),
        EventTime::Timed { start, end, .. } => (start.date(), end.date()),
    };
    check_date(first)?;
    check_date(last)?;
    let EventTime::Timed {
        start,
        start_zone,
        end,
        end_zone,
    } = time
    else {
        time.validate(context.device_zone)?;
        return Ok(time.clone());
    };
    let mut time = EventTime::Timed {
        start: *start,
        start_zone: known_zone(start_zone)?,
        end: *end,
        end_zone: known_zone(end_zone)?,
    };
    // On the night the clocks go forward, 02:30 to 03:00 starts at what the clock calls
    // 03:30, after its own end. Storing the time it will be shown at keeps its length.
    if start_zone == end_zone && end >= start {
        let zone = start_zone.resolve(context.device_zone)?;
        let shown = crate::model::to_civil(time.start_instant(context.device_zone)?, &zone);
        if time.end_instant(context.device_zone)? < time.start_instant(context.device_zone)?
            && let EventTime::Timed {
                start: new_start,
                end: new_end,
                ..
            } = &mut time
        {
            *new_end = shown
                .checked_add(start.duration_until(*end))
                .map_err(|e| Error::InvalidTime(e.to_string()))?;
            *new_start = shown;
        }
    }
    time.validate(context.device_zone)?;
    Ok(time)
}

fn check_date(date: Date) -> Result<()> {
    // The same limits as for feeds. They leave room to add days and apply a zone.
    if (1..=9000).contains(&date.year()) {
        return Ok(());
    }
    Err(Error::InvalidTime(format!(
        "the year {} is out of range",
        date.year()
    )))
}

fn known_zone(zone: &Zone) -> Result<Zone> {
    Ok(match zone {
        Zone::Floating => Zone::Floating,
        Zone::Named(name) => Zone::Named(find_zone(name)?.1),
    })
}

/// A zone and its name as the time zone database spells it.
pub(super) fn find_zone(name: &str) -> Result<(TimeZone, String)> {
    let zone = Zone::named(name).resolve(&TimeZone::UTC)?;
    let name = zone.iana_name().unwrap_or(name).to_string();
    Ok((zone, name))
}
