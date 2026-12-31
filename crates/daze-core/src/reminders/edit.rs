//! Converts reminder draft edits into minimal per-field changes.
//!
//! The due-time alarm is implicitly tied to the due date (the Reminders app has no separate
//! control for it), so it moves with the due time and is removed when the time is cleared.
//! Other alarms are user-managed and left untouched, and a timed reminder without a due-time
//! alarm is preserved as silent.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::due::{Device, Due};
use super::{ReminderDraft, ReminderDue, due_of, refused};
use crate::engine::{Repeat, web_url};
use crate::error::{DraftField, Result};
use crate::model::RepeatRule;
use crate::platform::{
    SystemReminder, SystemReminderChange as Change, SystemReminderList, SystemRule,
};
use crate::recur::{repeat_rule_to_rrule, rrule_to_system};

pub(super) fn changes(
    draft: &ReminderDraft,
    current: Option<&(SystemReminder, SystemReminderList, &ReminderDraft)>,
    lists: &[SystemReminderList],
    device: &Device,
) -> Result<Vec<Change>> {
    let original = current.map(|(_, _, original)| *original);
    let mut changes = vec![];

    if original.is_none_or(|original| original.list_id != draft.list_id) {
        let list = lists.iter().find(|list| list.id == draft.list_id);
        let list = list.ok_or_else(|| refused(DraftField::Calendar, "list not found"))?;
        if !list.allows_changes {
            return Err(refused(DraftField::Calendar, "this list is read-only"));
        }
        if current.is_some_and(|(_, from, _)| from.account_id != list.account_id) {
            let message = "cannot move a reminder to a list in another account";
            return Err(refused(DraftField::Calendar, message));
        }
        changes.push(Change::List(list.id.clone()));
    }
    if original.is_none_or(|original| original.title != draft.title) {
        let title = draft.title.trim();
        if title.is_empty() {
            return Err(refused(DraftField::General, "reminder title is required"));
        }
        changes.push(Change::Title(title.to_string()));
    }
    let (notes, url) = (text(&draft.notes), text(&draft.url));
    if original.map_or(notes.is_some(), |original| original.notes != draft.notes) {
        changes.push(Change::Notes(notes));
    }
    if original.map_or(url.is_some(), |original| original.url != draft.url) {
        if url.as_deref().is_some_and(|url| web_url(url).is_none()) {
            let message = "the link must start with http:// or https://";
            return Err(refused(DraftField::Url, message));
        }
        changes.push(Change::Url(url));
    }
    if original.map_or(draft.priority.write() != 0, |original| {
        original.priority != draft.priority
    }) {
        changes.push(Change::Priority(draft.priority.write()));
    }

    // Remove the recurrence rule before clearing the due date, and set it after adding one,
    // because EventKit rejects repeating reminders without a due date.
    let is_repeat_new = original.map_or(draft.repeat != Repeat::None, |original| {
        !original.repeat.is_same(&draft.repeat)
    });
    if draft.due.is_none() && draft.repeat != Repeat::None {
        let message = "only a reminder with a due date can repeat";
        return Err(refused(DraftField::Repeat, message));
    }
    let before = current.and_then(|(reminder, _, _)| due_of(reminder));
    let mut due = before.clone();
    let moves = original.map_or(draft.due.is_some(), |original| original.due != draft.due);
    if is_repeat_new && draft.repeat == Repeat::None {
        changes.push(Change::Rule(None));
    }
    if moves {
        let alarms = current.map_or(&[][..], |(reminder, _, _)| &reminder.alarms);
        changes.extend(due_changes(before.as_ref(), draft.due, alarms, device)?);
        due = chosen(draft.due, before.as_ref(), device)?;
    }
    if is_repeat_new && draft.repeat != Repeat::None {
        let due = due.ok_or_else(|| refused(DraftField::Repeat, "no due date"))?;
        changes.push(Change::Rule(Some(rule(&draft.repeat, &due, &device.zone)?)));
    } else if let (Some(before), Some(due)) = (&before, &due)
        && let (Repeat::Rule(repeat), Some((reminder, ..))) = (&draft.repeat, current)
        && let [old] = &reminder.rules[..]
        && before.date() != due.date()
        // Leave the rule unchanged if it cannot adapt (e.g., it ends before the new due date).
        && let Ok(new) = rule(&Repeat::Rule(following(repeat, before.date())), due, &device.zone)
    {
        let new = SystemRule {
            first_day_of_week: old.first_day_of_week,
            ..new
        };
        if new != *old {
            changes.push(Change::Rule(Some(new)));
        }
    }
    Ok(changes)
}

/// Adapts a repeat rule to a new due date. A single weekday matching the old date is cleared so a
/// weekly reminder follows the new weekday.
fn following(rule: &RepeatRule, date: Date) -> RepeatRule {
    let mut rule = rule.clone();
    if let [weekday] = rule.weekdays[..]
        && weekday as i8 == date.weekday().to_monday_zero_offset()
    {
        rule.weekdays.clear();
    }
    rule
}

fn text(text: &Option<String>) -> Option<String> {
    let text = text.as_deref()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn chosen(due: Option<ReminderDue>, before: Option<&Due>, device: &Device) -> Result<Option<Due>> {
    due.map(|due| Due::chosen(due, before, device))
        .transpose()
        .map_err(|error| error.about(DraftField::Time))
}

fn rule(repeat: &Repeat, due: &Due, device_zone: &TimeZone) -> Result<SystemRule> {
    let start = due.as_event_time()?;
    let rule = match repeat {
        Repeat::Rule(rule) => repeat_rule_to_rrule(rule, &start, device_zone),
        Repeat::None | Repeat::Custom { .. } => {
            let message = "custom repeat rules cannot be edited; keep or replace the rule";
            return Err(refused(DraftField::Repeat, message));
        }
    };
    rule.and_then(|rule| rrule_to_system(&rule, &start, device_zone))
        .map_err(|error| error.about(DraftField::Repeat))
}

/// Updates the due date and moves the matching due-time alarm along with it.
pub(super) fn due_changes(
    before: Option<&Due>,
    due: Option<ReminderDue>,
    alarms: &[Timestamp],
    device: &Device,
) -> Result<Vec<Change>> {
    if before.map(|due| due.here(&device.zone)) == due {
        return Ok(vec![]);
    }
    let due = chosen(due, before, device)?;
    let mut changes = vec![Change::Due(due.as_ref().map(Due::write))];
    let old = before.and_then(|due| due.instant(&device.zone));
    let new = due.as_ref().and_then(|due| due.instant(&device.zone));
    let old_alarm = old.and_then(|old| alarm_at(old, alarms));
    changes.extend(old_alarm.map(Change::RemoveAlarm));
    // Keep a timed reminder silent if its due-time alarm was previously removed.
    let wants_alarm = old.is_none() || old_alarm.is_some();
    if let Some(new) = new.filter(|_| wants_alarm)
        && alarm_at(new, alarms).is_none_or(|there| Some(there) == old_alarm)
    {
        changes.push(Change::AddAlarm(new));
    }
    Ok(changes)
}

/// Finds the alarm matching `due` within a 60-second tolerance, since other apps may include seconds.
fn alarm_at(due: Timestamp, alarms: &[Timestamp]) -> Option<Timestamp> {
    let distance = |alarm: &Timestamp| (alarm.as_second() - due.as_second()).abs();
    let near = alarms.iter().filter(|alarm| distance(alarm) < 60);
    near.min_by_key(|alarm| distance(alarm)).copied()
}
