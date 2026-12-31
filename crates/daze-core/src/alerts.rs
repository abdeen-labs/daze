//! Deciding which alerts an occurrence gets and when each one fires.
//!
//! [`resolve_specs`] applies the precedence ladder described in [`crate::model::alert`],
//! [`fire_time`] turns one [`AlertSpec`] into an instant, and [`plan`] puts the two together
//! with a stable [`alert_id`].

use std::cmp::Reverse;

use hmac::{Hmac, KeyInit, Mac};
use jiff::civil::Time;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Span, Timestamp};
use sha2::Sha256;

use crate::error::{Error, Result};
use crate::model::{
    AlertDefaults, AlertRule, AlertSpec, Calendar, Comparison, Condition, Event, EventAlerts,
    Occurrence, OccurrenceKey, PlannedAlert, RuleAction, to_civil, to_instant,
};

const MINUTES_PER_DAY: i64 = 24 * 60;

/// Everything besides the event itself that decides its alerts.
#[derive(Clone, Copy)]
pub struct AlertContext<'a> {
    /// The calendar the event is in.
    pub calendar: &'a Calendar,
    /// Every rule, in any order. Disabled and out-of-scope ones are skipped here.
    pub rules: &'a [AlertRule],
    pub app_defaults: &'a AlertDefaults,
    pub device_zone: &'a TimeZone,
    /// The key alert IDs are computed under, shared by all of the user's devices.
    pub id_key: &'a [u8],
}

/// Which alerts this occurrence gets, without duplicates. `event` is the row that supplies
/// the occurrence's content (the override when there is one). None in a muted calendar.
///
/// Rules of equal priority are ordered by ID, lowest first, so that every device picks the
/// same winner however its rules happen to be stored.
pub fn resolve_specs(event: &Event, occurrence: &Occurrence, ctx: &AlertContext) -> Vec<AlertSpec> {
    if ctx.calendar.muted {
        return Vec::new();
    }
    let mut specs = match &event.alerts {
        EventAlerts::Custom(specs) => specs.clone(),
        EventAlerts::Inherit => inherited_specs(event, occurrence, ctx),
    };
    let mut seen = std::collections::HashSet::new();
    specs.retain(|spec| seen.insert(*spec));
    specs
}

fn inherited_specs(event: &Event, occurrence: &Occurrence, ctx: &AlertContext) -> Vec<AlertSpec> {
    let mut matching: Vec<&AlertRule> = ctx
        .rules
        .iter()
        .filter(|rule| rule_matches(rule, event, occurrence, ctx.device_zone))
        .collect();
    matching.sort_by_key(|rule| (Reverse(rule.priority), &rule.id));

    let base = match matching
        .iter()
        .find(|rule| rule.action == RuleAction::Replace)
    {
        Some(rule) => &rule.alerts,
        None => {
            let defaults = ctx
                .calendar
                .default_alerts
                .as_ref()
                .unwrap_or(ctx.app_defaults);
            if occurrence.all_day.is_some() {
                &defaults.all_day
            } else {
                &defaults.timed
            }
        }
    };

    let added = matching
        .iter()
        .filter(|rule| rule.action == RuleAction::Add)
        .flat_map(|rule| &rule.alerts);
    base.iter().chain(added).copied().collect()
}

/// Whether one rule applies to this occurrence: it is enabled, the event's calendar is in
/// scope and all of its conditions hold. A scope of `Some` empty list covers no calendar.
pub fn rule_matches(
    rule: &AlertRule,
    event: &Event,
    occurrence: &Occurrence,
    device_zone: &TimeZone,
) -> bool {
    rule.enabled
        && rule
            .calendars
            .as_ref()
            .is_none_or(|calendars| calendars.contains(&event.calendar_id))
        && rule
            .conditions
            .iter()
            .all(|condition| condition_holds(condition, event, occurrence, device_zone))
}

/// A condition that hasn't been filled in (an empty list or blank text) never holds. A
/// half-finished rule then does nothing, rather than changing the alerts of every event.
fn condition_holds(
    condition: &Condition,
    event: &Event,
    occurrence: &Occurrence,
    device_zone: &TimeZone,
) -> bool {
    match condition {
        Condition::AllDay(wanted) => occurrence.all_day.is_some() == *wanted,
        Condition::HasGuests(wanted) => event.has_guests() == *wanted,
        Condition::HasLocation(wanted) => {
            let has_location = event
                .location
                .as_ref()
                .is_some_and(|location| !location.trim().is_empty());
            has_location == *wanted
        }
        Condition::HasVideoLink(wanted) => event.conference.is_some() == *wanted,
        Condition::Rsvp(replies) => event
            .self_rsvp()
            .is_some_and(|reply| replies.contains(&reply)),
        Condition::EventType(types) => types.contains(&event.event_type),
        Condition::TitleContains(text) => {
            !text.trim().is_empty() && fold_case(&event.title).contains(&fold_case(text))
        }
        Condition::Duration {
            comparison,
            minutes,
        } => {
            let length = length_of(occurrence);
            let limit = SignedDuration::from_mins(i64::from(*minutes));
            match comparison {
                Comparison::AtLeast => length >= limit,
                Comparison::AtMost => length <= limit,
            }
        }
        Condition::TimeOfDay {
            from_minute,
            to_minute,
        } => {
            if occurrence.all_day.is_some() {
                return false;
            }
            let start = to_civil(occurrence.start, device_zone);
            let minute = start.hour() as u16 * 60 + start.minute() as u16;
            // Half-open like every other span in the engine, so 06:00 to 12:00 and 12:00 to
            // 18:00 never both match. Equal ends are an empty span.
            if from_minute <= to_minute {
                (*from_minute..*to_minute).contains(&minute)
            } else {
                minute >= *from_minute || minute < *to_minute
            }
        }
    }
}

/// An all-day occurrence counts 24 hours per date. Its elapsed time would be 23 or 25 hours
/// on a daylight saving change, and "at least a day" shouldn't miss a day for that.
fn length_of(occurrence: &Occurrence) -> SignedDuration {
    match &occurrence.all_day {
        Some(span) => {
            let days = span.start.duration_until(span.end).as_hours() / 24;
            SignedDuration::from_mins(days * MINUTES_PER_DAY)
        }
        None => occurrence.start.duration_until(occurrence.end),
    }
}

/// Text in a form where two strings that differ only in case are equal. Going through
/// uppercase, one character at a time, also makes "ß" equal "SS" and both forms of the Greek
/// small sigma equal, which `str::to_lowercase` alone doesn't.
fn fold_case(text: &str) -> String {
    text.chars()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect()
}

/// When one alert fires. Fails if the event's zone is unknown, `minute_of_day` is not within
/// a day, or the result is outside the range of dates the engine can represent.
pub fn fire_time(
    spec: AlertSpec,
    event: &Event,
    occurrence: &Occurrence,
    device_zone: &TimeZone,
) -> Result<Timestamp> {
    match spec {
        AlertSpec::Before { minutes } => occurrence
            .start
            .checked_sub(SignedDuration::from_mins(i64::from(minutes)))
            .map_err(out_of_range),
        AlertSpec::OnDay {
            days_before,
            minute_of_day,
        } => {
            let (start_date, zone) = match &occurrence.all_day {
                Some(span) => (span.start, device_zone.clone()),
                None => {
                    let zone = event.time.start_zone().resolve(device_zone)?;
                    (to_civil(occurrence.start, &zone).date(), zone)
                }
            };
            let date = Span::new()
                .try_days(days_before)
                .and_then(|days| start_date.checked_sub(days))
                .map_err(out_of_range)?;
            to_instant(date.to_datetime(wall_clock(minute_of_day)?), &zone)
        }
    }
}

fn wall_clock(minute_of_day: u16) -> Result<Time> {
    if i64::from(minute_of_day) >= MINUTES_PER_DAY {
        return Err(Error::InvalidTime(format!(
            "{minute_of_day} is not a minute of the day"
        )));
    }
    Time::new((minute_of_day / 60) as i8, (minute_of_day % 60) as i8, 0, 0).map_err(out_of_range)
}

fn out_of_range(error: jiff::Error) -> Error {
    Error::InvalidTime(error.to_string())
}

/// Every alert this occurrence should send, sorted by fire time (then by spec, so the order
/// is stable). An alert that would fire at or after the occurrence's end is left out; one
/// that fires while it is under way is kept. An alert due at or before the start always
/// stays, so an event with no length still gets its "at start" alert.
pub fn plan(
    event: &Event,
    occurrence: &Occurrence,
    ctx: &AlertContext,
) -> Result<Vec<PlannedAlert>> {
    let mut planned = Vec::new();
    for spec in resolve_specs(event, occurrence, ctx) {
        let fire_at = fire_time(spec, event, occurrence, ctx.device_zone)?;
        if fire_at > occurrence.start && fire_at >= occurrence.end {
            continue;
        }
        planned.push(PlannedAlert {
            id: alert_id(ctx.id_key, &event.uid, &occurrence.key, spec),
            event_id: occurrence.event_id.clone(),
            key: occurrence.key.clone(),
            spec,
            fire_at,
            occurrence_start: occurrence.start,
            occurrence_end: occurrence.end,
        });
    }
    planned.sort_by_key(|alert| (alert.fire_at, alert.spec));
    Ok(planned)
}

/// The ID every device gives the same alert: 32 lowercase hex characters, the first 16 bytes
/// of an HMAC-SHA256 under `id_key`.
///
/// The message is four fields, each preceded by its length in bytes as a big-endian `u64`:
///
/// 1. the label `daze alert id v1`, because the same key also makes calendar IDs;
/// 2. `uid`, as UTF-8;
/// 3. the occurrence key's text form;
/// 4. the spec: byte `1` and `minutes` (`u32`) for `Before`, or byte `2`, `days_before`
///    (`u32`) and `minute_of_day` (`u16`) for `OnDay`, all big-endian.
///
/// Devices on different versions of Daze compare these IDs, so changing any of this sends
/// alerts twice.
pub fn alert_id(id_key: &[u8], uid: &str, key: &OccurrenceKey, spec: AlertSpec) -> String {
    let mut spec_bytes = Vec::with_capacity(7);
    match spec {
        AlertSpec::Before { minutes } => {
            spec_bytes.push(1);
            spec_bytes.extend(minutes.to_be_bytes());
        }
        AlertSpec::OnDay {
            days_before,
            minute_of_day,
        } => {
            spec_bytes.push(2);
            spec_bytes.extend(days_before.to_be_bytes());
            spec_bytes.extend(minute_of_day.to_be_bytes());
        }
    }

    let mut mac = Hmac::<Sha256>::new_from_slice(id_key).expect("HMAC accepts a key of any length");
    let key_text = key.to_string();
    for field in [
        b"daze alert id v1".as_slice(),
        uid.as_bytes(),
        key_text.as_bytes(),
        &spec_bytes,
    ] {
        mac.update(&(field.len() as u64).to_be_bytes());
        mac.update(field);
    }
    mac.finalize().into_bytes()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
