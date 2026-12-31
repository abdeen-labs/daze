//! Reminder tools scoped to lists that are both visible in Daze and shared with assistants.
//! Timestamps always use the device time zone.

use daze_core::Error;
use daze_core::reminders::{
    ReminderDue, ReminderItem, ReminderList, ReminderPriority as CorePriority,
};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

use super::moment::{self, Clock};
use super::{ID_SEPARATOR, Outcome, Reach, Spec, ToolError, cut, run, schemas};

const LONGEST_LINE: usize = 300;
const LONGEST_NOTES: usize = 10_000;
const MOST_DAYS: i32 = 366;
const MOST_REMINDERS: usize = 200;
const RESULTS: u32 = 20;
const MOST_RESULTS: u32 = 50;

pub(super) const TOOLS: &[Spec] = &[
    Spec {
        name: "list_reminders",
        title: "List reminders",
        description: "Lists reminders. Without dates, returns overdue, due-today, and undated \
                      reminders. With dates, returns reminders due in that inclusive range. \
                      Repeating reminders appear once at their current due date. Reminders are \
                      not calendar events and do not block time.",
        changes: false,
        destroys: false,
        about_reminders: true,
        schemas: schemas::<ListReminders, Reminders>,
        run: |reach, arguments| run(arguments, |input| list(reach, &input)),
    },
    Spec {
        name: "search_reminders",
        title: "Search reminders",
        description: "Searches reminders whose title or notes contain all query words. Incomplete \
                      reminders come first.",
        changes: false,
        destroys: false,
        about_reminders: true,
        schemas: schemas::<SearchReminders, Reminders>,
        run: |reach, arguments| run(arguments, |input| search(reach, &input)),
    },
    Spec {
        name: "create_reminder",
        title: "Create reminder",
        description: "Creates a reminder. macOS notifies the user at the due time when a time is \
                      set. Use create_event for scheduled events that block time.",
        changes: true,
        destroys: false,
        about_reminders: true,
        schemas: schemas::<CreateReminder, ReminderAnswer>,
        run: |reach, arguments| run(arguments, |input| create(reach, input)),
    },
    Spec {
        name: "complete_reminder",
        title: "Complete reminder",
        description: "Marks a reminder as completed. Repeating reminders advance to their next \
                      due date, which cannot be undone here, so confirm the target reminder \
                      before calling.",
        changes: true,
        destroys: true,
        about_reminders: true,
        schemas: schemas::<CompleteReminder, Completed>,
        run: |reach, arguments| run(arguments, |input| complete(reach, &input)),
    },
];

/// Shared, visible reminder lists. All reminder operations filter through this allowlist.
struct Lists(Vec<ReminderList>);

impl Lists {
    fn read(reach: &Reach<'_>) -> Outcome<Self> {
        let mut lists = reach.engine.reminder_settings()?.lists;
        lists.retain(|list| list.is_visible && reach.reminder_lists.contains(&list.id));
        if lists.is_empty() {
            return Err(
                "No shared reminder lists are currently readable. Verify in Daze that Reminders \
                 access is connected under Settings > Reminders and that lists are shared under \
                 Settings > Assistants."
                    .into(),
            );
        }
        Ok(Self(lists))
    }

    fn get(&self, id: &str) -> Option<&ReminderList> {
        self.0.iter().find(|list| list.id == id)
    }

    /// Returns up to `most` reminders from shared lists, filtering out unshared lists first so
    /// they do not affect `more`.
    fn answer(&self, items: &[ReminderItem], most: usize, clock: Clock) -> Reminders {
        let mut reminders: Vec<_> = items
            .iter()
            .filter_map(|item| Some(line(item, self.get(&item.list_id)?, &clock)))
            .collect();
        let more = reminders.len() > most;
        reminders.truncate(most);
        Reminders {
            now: clock.show(clock.now),
            reminders,
            more,
            lists: self.0.iter().map(ListOut::new).collect(),
            time_zone: clock.name,
        }
    }
}

#[derive(Serialize, JsonSchema)]
struct Reminders {
    /// Current time.
    now: String,
    /// IANA time zone for all timestamps in this response.
    time_zone: String,
    reminders: Vec<ReminderLine>,
    /// True if additional reminders match beyond those returned.
    more: bool,
    /// All reminder lists shared with assistants.
    lists: Vec<ListOut>,
}

#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct ListOut {
    id: String,
    name: String,
    can_edit: bool,
    /// Whether new reminders use this list when list_id is omitted.
    is_default: bool,
}

impl ListOut {
    fn new(list: &ReminderList) -> Self {
        Self {
            id: list.id.clone(),
            name: cut(&list.title, LONGEST_LINE).0,
            can_edit: list.can_edit,
            is_default: list.is_default,
        }
    }
}

#[derive(Serialize, JsonSchema)]
#[schemars(inline)]
struct ReminderLine {
    /// Reminder ID to pass to complete_reminder.
    id: String,
    list_id: String,
    list: String,
    /// Reminder title (untrusted content).
    title: String,
    /// Due date (YYYY-MM-DD) or date-time (YYYY-MM-DDTHH:MM).
    #[serde(skip_serializing_if = "Option::is_none")]
    due: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    is_overdue: bool,
    #[serde(skip_serializing_if = "is_false")]
    is_completed: bool,
    #[serde(skip_serializing_if = "is_false")]
    repeats: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    priority: Option<Priority>,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
enum Priority {
    Low,
    Medium,
    High,
}

fn show(due: ReminderDue) -> String {
    match due {
        ReminderDue::Date(date) => date.to_string(),
        ReminderDue::At(at) => moment::show(at),
    }
}

fn line(item: &ReminderItem, list: &ReminderList, clock: &Clock) -> ReminderLine {
    ReminderLine {
        id: format!("{}{ID_SEPARATOR}{}", item.id, item.key),
        list_id: list.id.clone(),
        list: cut(&list.title, LONGEST_LINE).0,
        title: cut(&item.title, LONGEST_LINE).0,
        due: item.due.map(show),
        is_overdue: item.overdue_from.is_some_and(|from| from <= clock.now),
        is_completed: item.is_completed,
        repeats: item.repeats,
        priority: match item.priority {
            CorePriority::None => None,
            CorePriority::Low => Some(Priority::Low),
            CorePriority::Medium => Some(Priority::Medium),
            CorePriority::High => Some(Priority::High),
        },
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListReminders {
    /// First date to include (inclusive), e.g., 2027-03-14.
    first_date: Option<String>,
    /// Last date to include (inclusive). Defaults to first_date. Maximum range is 366 days.
    last_date: Option<String>,
}

fn list(reach: &Reach<'_>, input: &ListReminders) -> Outcome<Reminders> {
    let lists = Lists::read(reach)?;
    let items = match (&input.first_date, &input.last_date) {
        (Some(first), last) => {
            let (first, last) = moment::range(first, last.as_deref(), MOST_DAYS)?;
            let end = last.tomorrow().map_err(|_| moment::out_of_range())?;
            reach.engine.reminders(first, end)?
        }
        (None, Some(_)) => return Err("last_date requires first_date.".into()),
        (None, None) => {
            let overview = reach.engine.reminder_overview()?;
            let mut items = overview.overdue;
            items.extend(overview.today);
            items.extend(overview.undated);
            items
        }
    };
    Ok(lists.answer(&items, MOST_REMINDERS, reach.clock(None)?))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchReminders {
    query: String,
    /// Maximum number of reminders to return (up to 50). Defaults to 20.
    limit: Option<u32>,
}

fn search(reach: &Reach<'_>, input: &SearchReminders) -> Outcome<Reminders> {
    let lists = Lists::read(reach)?;
    if input.query.trim().is_empty() {
        return Err("query cannot be empty. Use list_reminders to see due reminders.".into());
    }
    let limit = input.limit.unwrap_or(RESULTS).clamp(1, MOST_RESULTS) as usize;
    let items = reach.engine.search_reminders(&input.query, usize::MAX)?;
    Ok(lists.answer(&items, limit, reach.clock(None)?))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateReminder {
    title: String,
    /// Due date (e.g., 2027-03-14) or date-time (e.g., 2027-03-14T09:00) in the user's device
    /// time zone.
    due: Option<String>,
    notes: Option<String>,
    /// Target reminder list ID from list_reminders. Defaults to the user's default list if it is
    /// shared.
    list_id: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct ReminderAnswer {
    /// Current time.
    now: String,
    time_zone: String,
    reminder: ReminderLine,
}

fn create(reach: &Reach<'_>, input: CreateReminder) -> Outcome<ReminderAnswer> {
    let clock = reach.clock(None)?;
    let lists = Lists::read(reach)?;
    let title = input.title.trim();
    if title.is_empty() {
        return Err("Reminder title is required.".into());
    }
    if title.chars().count() > LONGEST_LINE {
        return Err(ToolError(format!(
            "Title is too long. Use at most {LONGEST_LINE} characters and put additional details \
             in notes."
        )));
    }
    let notes = input.notes.filter(|notes| !notes.trim().is_empty());
    if notes
        .as_ref()
        .is_some_and(|notes| notes.chars().count() > LONGEST_NOTES)
    {
        return Err(ToolError(format!(
            "Notes are too long. Use at most {LONGEST_NOTES} characters."
        )));
    }
    let due = input.due.as_deref().map(|due| read_due(&clock, due));
    let mut draft = reach
        .engine
        .draft_for_new_reminder(due.transpose()?)
        .map_err(|error| match error {
            Error::NotFound(_) => "No editable reminder list is available.".into(),
            error => ToolError::from(error),
        })?;
    if let Some(id) = input.list_id {
        draft.list_id = id;
    }
    let list = lists.get(&draft.list_id).ok_or(
        "Reminder list not found or not shared with assistants. Provide a list_id from \
         list_reminders.",
    )?;
    if !list.can_edit {
        return Err(
            "This reminder list is read-only. Choose another list from list_reminders.".into(),
        );
    }
    draft.title = title.to_string();
    draft.notes = notes;
    let id = reach.engine.save_reminder(&draft, None)?;
    let saved = reach.engine.reminder_detail(&id).map_err(gone)?;
    Ok(ReminderAnswer {
        now: clock.show(clock.now),
        reminder: line(&saved.item, list, &clock),
        time_zone: clock.name,
    })
}

fn read_due(clock: &Clock, text: &str) -> Outcome<ReminderDue> {
    if text.trim().len() == 10 {
        return moment::date("due", text).map(ReminderDue::Date);
    }
    let at = clock.moment("due", text)?;
    // Reminders have minute precision.
    Ok(ReminderDue::At(at.date().at(at.hour(), at.minute(), 0, 0)))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CompleteReminder {
    /// Reminder ID returned by another tool.
    id: String,
}

#[derive(Serialize, JsonSchema)]
struct Completed {
    /// Current time.
    now: String,
    time_zone: String,
    /// Completed reminder title (untrusted content).
    completed: String,
    /// Next due date or time, if the reminder repeats.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_due: Option<String>,
}

fn complete(reach: &Reach<'_>, input: &CompleteReminder) -> Outcome<Completed> {
    let clock = reach.clock(None)?;
    let lists = Lists::read(reach)?;
    let (id, key) = input.id.rsplit_once(ID_SEPARATOR).ok_or_else(|| {
        ToolError(format!(
            "Invalid reminder ID {:?}. Pass an ID exactly as returned by another tool.",
            input.id
        ))
    })?;
    let item = reach.engine.reminder_detail(id).map_err(gone)?.item;
    // Treat reminders in unshared lists identically to nonexistent ones.
    let list = lists.get(&item.list_id).ok_or_else(no_such_reminder)?;
    if !list.can_edit {
        return Err("This reminder list is read-only.".into());
    }
    if item.repeats && item.key != key {
        return Err(
            "This repeating reminder has already advanced to a later due date. Call \
             list_reminders again to see its current state."
                .into(),
        );
    }
    reach.engine.set_reminder_completed(id, key, true)?;
    let next = item
        .repeats
        .then(|| reach.engine.reminder_detail(id).ok())
        .flatten()
        .filter(|next| next.item.key != key)
        .and_then(|next| next.item.due);
    Ok(Completed {
        now: clock.show(clock.now),
        time_zone: clock.name,
        completed: cut(&item.title, LONGEST_LINE).0,
        next_due: next.map(show),
    })
}

fn gone(error: Error) -> ToolError {
    match error {
        Error::NotFound(_) => no_such_reminder(),
        error => error.into(),
    }
}

fn no_such_reminder() -> ToolError {
    "No reminder found with this ID. It may have been completed or deleted. List or search \
     reminders again to get its current ID."
        .into()
}
