//! Field-level outbox edits and three-way rebase against Google Calendar state.
//!
//! Each queued edit records, per [`Field`], its pre-edit value (`base`) and desired value
//! (`mine`). When reconciling against the current server state:
//!
//! | Server value   | Action                                                              |
//! |----------------|---------------------------------------------------------------------|
//! | `base`         | Unchanged remotely; send `mine`                                     |
//! | `mine`         | Already applied (same remote edit or prior retry succeeded); done   |
//! | anything else  | Conflict; prompt the user to resolve                                |
//!
//! Unmodified fields take the server value. [`Chain::rebase`] handles HTTP 412 conflicts,
//! incoming sync updates for events with pending edits, and post-crash reconciliation.
//!
//! Field grouping preserves invariants: start, end, and recurrence form one [`Field::Time`];
//! guests merge per email so concurrent invitations combine; the user's own RSVP is separate
//! from the guest list (other attendees' RSVPs are never overwritten); reminders and
//! attachments are compared as lists. A server-assigned title on an untitled attachment
//! is not treated as a difference.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::event::{self, Reader, merge, write};
use crate::error::{Error, Result};
use crate::model::{CalendarId, Event, EventStatus, EventTime, EventType, Mirror, Visibility};
use crate::store::{EditState, QueuedEdit};

/// Individually mergeable event field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Field {
    Title,
    Time,
    Location,
    Notes,
    Link,
    Guests,
    Reply,
    Alerts,
    Meeting,
    Availability,
    Visibility,
    Color,
    Attachments,
    Details,
    Status,
    /// Marker identifying a mirrored copy.
    Mirror,
}

impl Field {
    pub const ALL: [Self; 16] = [
        Self::Title,
        Self::Time,
        Self::Location,
        Self::Notes,
        Self::Link,
        Self::Guests,
        Self::Reply,
        Self::Alerts,
        Self::Meeting,
        Self::Availability,
        Self::Visibility,
        Self::Color,
        Self::Attachments,
        Self::Details,
        Self::Status,
        Self::Mirror,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub base: Value,
    pub mine: Value,
    /// Google's value, when it is neither of the others.
    pub theirs: Option<Value>,
    /// The piece of the resource to send. For [`Field::Guests`] and [`Field::Reply`], which
    /// have to be fitted into Google's own list, the names of new guests.
    pub patch: Value,
}

/// What an entry of the outbox asks for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Op {
    Insert {
        body: Value,
    },
    Patch {
        changes: BTreeMap<Field, Change>,
        /// Set when the event was deleted elsewhere in the meantime: what Google still says
        /// about it, or null.
        gone: Option<Value>,
    },
    Delete,
    /// To the entry's calendar, from this one.
    Move {
        from: CalendarId,
    },
    /// Not about an event but about the calendar itself.
    Calendar {
        name: Option<String>,
        color: Option<String>,
        visible: Option<bool>,
        reminders: Option<Value>,
    },
    RemoveCalendar,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Google's ID of the event, or of the occurrence. Empty for a calendar.
    pub google_id: String,
    /// Google's ID of the series, for an occurrence.
    pub series: Option<String>,
    pub op: Op,
    /// The version `base` was last compared with. `None` makes Daze look first.
    pub etag: Option<String>,
    /// The event as Google has it. Only the first edit of an event has this.
    pub server: Option<Value>,
    /// Google emails the guests.
    pub notify: bool,
    /// What the event is called, to tell the user which one has a problem.
    pub title: String,
    /// Marker for a mirrored copy. Copy conflicts and errors are handled by the mirroring rule
    /// without prompting the user.
    pub mirror: Option<Mirror>,
}

impl Edit {
    pub fn series_id(&self) -> &str {
        self.series.as_deref().unwrap_or(&self.google_id)
    }

    pub fn is_calendar(&self) -> bool {
        matches!(self.op, Op::Calendar { .. } | Op::RemoveCalendar)
    }
}

/// An entry of the outbox with its payload read.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub row: QueuedEdit,
    pub edit: Edit,
}

impl Entry {
    /// `None` for a payload that is damaged.
    pub fn read(row: QueuedEdit) -> Option<Self> {
        let edit = serde_json::from_value(row.payload.clone()).ok()?;
        Some(Self { row, edit })
    }

    pub fn written(&self) -> Result<QueuedEdit> {
        Ok(QueuedEdit {
            payload: payload(&self.edit)?,
            ..self.row.clone()
        })
    }

    /// Certain not to have reached Google, or to have been refused there.
    pub fn is_unsent(&self) -> bool {
        match self.row.state {
            EditState::Queued => self.row.attempts == 0,
            EditState::Conflict | EditState::Failed => true,
            EditState::Sending => false,
        }
    }
}

pub fn payload(edit: &Edit) -> Result<Value> {
    serde_json::to_value(edit)
        .map_err(|e| Error::Other(format!("failed to serialize outbox edit: {e}")))
}

// ----- Values that can be compared ---------------------------------------------------------

/// A rule in a form that doesn't depend on how it was written down.
fn canonical_rule(rule: &str) -> String {
    let mut parts: Vec<String> = rule
        .split(';')
        .map(|part| part.trim().to_ascii_uppercase())
        .filter(|part| !part.is_empty() && part != "INTERVAL=1")
        .collect();
    parts.sort();
    parts.join(";")
}

fn canonical_time(reader: &Reader<'_>, resource: &Value) -> Value {
    let Some(time) = reader.time(resource) else {
        return Value::Null;
    };
    let (recurrence, mut unknown) = event::read_recurrence(resource, &time);
    unknown.sort();
    let repeat = recurrence.map(|mut recurrence| {
        for rules in [&mut recurrence.rules, &mut recurrence.exclusion_rules] {
            for rule in rules.iter_mut() {
                *rule = canonical_rule(rule);
            }
            rules.sort();
        }
        recurrence.extra_dates.sort();
        recurrence.excluded_dates.sort();
        recurrence
    });
    json!({ "time": time, "repeat": repeat, "other": unknown })
}

fn guests(resource: &Value) -> Value {
    let attendees = resource["attendees"].as_array().into_iter().flatten();
    let list: Map<String, Value> = attendees
        .filter(|one| one["self"] != true)
        .filter_map(|one| {
            let email = one["email"].as_str()?.to_ascii_lowercase();
            Some((email, json!(one["optional"] == true)))
        })
        .collect();
    Value::Object(list)
}

fn own(resource: &Value) -> Option<&Value> {
    resource["attendees"]
        .as_array()?
        .iter()
        .find(|one| one["self"] == true)
}

/// The field's value in a form where two that mean the same are equal.
pub fn canonical(field: Field, resource: &Value, reader: &Reader<'_>) -> Value {
    let plain = |name: &str| json!(event::text(&resource[name]));
    match field {
        Field::Title => plain("summary"),
        Field::Location => plain("location"),
        Field::Notes => plain("description"),
        Field::Color => plain("colorId"),
        Field::Link => json!(event::text(&resource["source"]["url"])),
        Field::Time => canonical_time(reader, resource),
        Field::Guests => guests(resource),
        Field::Reply => own(resource).map_or(Value::Null, |own| {
            json!({ "reply": event::read_rsvp(own), "comment": event::text(&own["comment"]) })
        }),
        Field::Alerts => event::canonical_reminders(resource),
        Field::Meeting => {
            let data = &resource["conferenceData"];
            let made = event::text(&data["conferenceId"])
                .or_else(|| event::text(&resource["hangoutLink"]))
                .or_else(|| event::text(&data["entryPoints"][0]["uri"]));
            match made {
                Some(id) => json!(id),
                None if data["createRequest"].is_object() => json!({ "requested": true }),
                None => Value::Null,
            }
        }
        Field::Availability => json!(resource["transparency"] == "transparent"),
        Field::Visibility => json!(match event::read_visibility(resource) {
            Visibility::Confidential => Visibility::Private,
            other => other,
        }),
        Field::Attachments => {
            let list = event::attachments_of(resource);
            json!(
                list.map(|one| json!({ "url": one["fileUrl"], "title": event::text(&one["title"]) }))
                    .collect::<Vec<_>>()
            )
        }
        Field::Details => json!(event::read_details(resource)),
        Field::Status => json!(match resource["status"].as_str() {
            Some("cancelled") => EventStatus::Cancelled,
            Some("tentative") => EventStatus::Tentative,
            _ => EventStatus::Confirmed,
        }),
        Field::Mirror => json!(event::read_mirror(resource)),
    }
}

// ----- Working out what an edit changes ----------------------------------------------------

/// Computes the fields that differ between `before` and `after`. `resource` is the expected
/// Google event before the edit, and `files` supplies Google attachment metadata from related
/// events so metadata is preserved when an attachment is copied across events.
pub fn changes(
    reader: &Reader<'_>,
    resource: &Value,
    before: &Event,
    after: &Event,
    files: &[Value],
) -> Result<BTreeMap<Field, Change>> {
    let mut changes = BTreeMap::new();
    let all_day = after.time.is_all_day();
    let mut add = |field: Field, patch: Value| {
        let base = canonical(field, resource, reader);
        let mut changed = resource.clone();
        let mine = match field {
            Field::Guests => wanted_guests(after),
            _ => {
                apply(field, &patch, &Value::Null, &Value::Null, &mut changed);
                canonical(field, &changed, reader)
            }
        };
        if base != mine {
            changes.insert(
                field,
                Change {
                    base,
                    mine,
                    theirs: None,
                    patch,
                },
            );
        }
    };
    if before.title != after.title {
        add(Field::Title, json!({ "summary": after.title }));
    }
    if before.notes != after.notes {
        add(Field::Notes, json!({ "description": after.notes }));
    }
    if before.location != after.location {
        add(Field::Location, json!({ "location": after.location }));
    }
    if before.url != after.url {
        add(Field::Link, write::link(resource, after.url.as_deref()));
    }
    if before.time != after.time || before.recurrence != after.recurrence {
        let time = reader.time(resource).unwrap_or(before.time.clone());
        add(Field::Time, write::time(resource, &time, after));
    }
    if before.availability != after.availability {
        let free = after.availability == crate::model::Availability::Free;
        let value = if free { "transparent" } else { "opaque" };
        add(Field::Availability, json!({ "transparency": value }));
    }
    if before.visibility != after.visibility {
        add(Field::Visibility, write::visibility(after.visibility));
    }
    if before.color != after.color {
        let id = after
            .color
            .as_deref()
            .map(|color| event::color_id(color, reader.palette))
            .transpose()?;
        add(Field::Color, json!({ "colorId": id }));
    }
    if wanted_guests(before) != wanted_guests(after) {
        let names: Map<String, Value> = after
            .attendees
            .iter()
            .filter_map(|one| {
                let email = one.person.email.as_ref()?.to_ascii_lowercase();
                Some((email, json!(one.person.name.as_ref()?)))
            })
            .collect();
        add(Field::Guests, Value::Object(names));
    }
    let own = |event: &Event| {
        let mut attendees = event.attendees.iter();
        attendees
            .find(|one| one.is_self)
            .map(|one| (one.rsvp, one.comment.clone()))
    };
    if own(before) != own(after)
        && let Some((rsvp, comment)) = own(after)
    {
        let reply = json!({ "responseStatus": event::write_rsvp(rsvp), "comment": comment });
        add(Field::Reply, reply);
    }
    // The same alert is another number of minutes once an event becomes all-day.
    if before.alerts != after.alerts || before.time.is_all_day() != all_day {
        let patch = write::reminders(resource, &after.alerts, all_day);
        add(Field::Alerts, patch);
    }
    if before.conference != after.conference {
        match &after.conference {
            Some(meeting) if meeting.is_requested() => {
                add(Field::Meeting, write::new_meeting(&event::new_event_id()));
            }
            None => add(
                Field::Meeting,
                json!({ "conferenceData": null, "hangoutLink": null }),
            ),
            // One found in the text follows the text.
            Some(_) => {}
        }
    }
    if before.attachments != after.attachments {
        add(
            Field::Attachments,
            write::attachments(resource, files, &after.attachments),
        );
    }
    if before.type_details != after.type_details {
        add(Field::Details, write::details(after.type_details.as_ref()));
    }
    if before.status != after.status {
        let status = match after.status {
            EventStatus::Confirmed => "confirmed",
            EventStatus::Tentative => "tentative",
            EventStatus::Cancelled => "cancelled",
        };
        add(Field::Status, json!({ "status": status }));
    }
    if before.mirror != after.mirror {
        add(Field::Mirror, write::mirror(after.mirror.as_ref()));
    }
    Ok(changes)
}

fn wanted_guests(event: &Event) -> Value {
    let attendees = event.attendees.iter().filter(|one| !one.is_self);
    let list: Map<String, Value> = attendees
        .filter_map(|one| {
            let email = one.person.email.as_ref()?.to_ascii_lowercase();
            Some((email, json!(one.is_optional)))
        })
        .collect();
    Value::Object(list)
}

/// Builds the full request body for inserting a new event. When `like` is provided, inherits
/// unedited fields from the continued event; `files` provides attachment metadata as in [`changes`].
pub fn new_resource(
    reader: &Reader<'_>,
    google_id: &str,
    event: &Event,
    like: Option<&Value>,
    files: &[Value],
) -> Result<Value> {
    /// What belongs to the other event itself, or is Google's to fill in.
    const OWN: [&str; 14] = [
        "id",
        "etag",
        "iCalUID",
        "htmlLink",
        "created",
        "updated",
        "creator",
        "organizer",
        "sequence",
        "recurringEventId",
        "originalStartTime",
        "kind",
        "hangoutLink",
        "status",
    ];
    let mut body = like.cloned().unwrap_or_else(|| json!({}));
    if let Value::Object(body) = &mut body {
        body.retain(|name, _| !OWN.contains(&name.as_str()));
    }
    merge(&mut body, &json!({ "id": google_id }));
    if like.is_none() && event.event_type != EventType::Default {
        merge(&mut body, &write::event_type(event.event_type));
    }
    let blank = match like {
        // Compared with what the other one has, so its details aren't rewritten.
        Some(_) => match reader.event(&body, None) {
            Some(like) => Event {
                time: EventTime::AllDay {
                    start: jiff::civil::Date::MIN,
                    end: jiff::civil::Date::MIN,
                },
                ..like
            },
            None => blank(event),
        },
        None => blank(event),
    };
    for (field, change) in changes(reader, &body.clone(), &blank, event, files)? {
        apply(field, &change.patch, &change.base, &change.mine, &mut body);
    }
    // Set even if the change found nothing to say, because an insert needs them.
    let time = write::time(&json!({}), &blank.time, event);
    merge(
        &mut body,
        &json!({ "start": time["start"], "end": time["end"] }),
    );
    Ok(body)
}

fn blank(event: &Event) -> Event {
    let time = EventTime::AllDay {
        start: jiff::civil::Date::MIN,
        end: jiff::civil::Date::MIN,
    };
    let mut blank = Event::new(event.calendar_id.clone(), "", time);
    blank.event_type = event.event_type;
    blank
}

/// Changes a resource the way Google will.
fn apply(field: Field, patch: &Value, base: &Value, mine: &Value, resource: &mut Value) {
    match field {
        Field::Guests => {
            if !resource["attendees"].is_array() {
                merge(resource, &json!({ "attendees": [] }));
            }
            let Some(list) = resource["attendees"].as_array_mut() else {
                return;
            };
            let nobody = Map::new();
            let (old, new) = (
                base.as_object().unwrap_or(&nobody),
                mine.as_object().unwrap_or(&nobody),
            );
            let is = |one: &Value, email: &str| {
                one["email"]
                    .as_str()
                    .is_some_and(|other| other.eq_ignore_ascii_case(email))
            };
            for email in old.keys().filter(|email| !new.contains_key(*email)) {
                list.retain(|one| one["self"] == true || !is(one, email));
            }
            for (email, optional) in new
                .iter()
                .filter(|(email, one)| old.get(*email) != Some(one))
            {
                match list.iter_mut().find(|one| is(one, email)) {
                    Some(one) => merge(one, &json!({ "optional": optional })),
                    None => {
                        let mut one = json!({ "email": email, "optional": optional });
                        merge(&mut one, &json!({ "displayName": patch[email] }));
                        list.push(one);
                    }
                }
            }
        }
        Field::Reply => {
            let list = resource["attendees"].as_array_mut();
            let own = list.and_then(|list| list.iter_mut().find(|one| one["self"] == true));
            if let Some(own) = own {
                merge(own, patch);
            }
        }
        Field::Attachments => {
            let list = fitted_attachments(patch, resource);
            merge(resource, &list);
        }
        _ => merge(resource, patch),
    }
}

/// Builds an attachment patch enriched with current server metadata for each attachment.
fn fitted_attachments(patch: &Value, server: &Value) -> Value {
    let wanted: Vec<Value> = event::attachments_of(patch).cloned().collect();
    let known = event::attachments_of(server);
    json!({ "attachments": event::fitted_attachments(&wanted, known) })
}

/// The resource with the edit made to it. `None` when it deletes the event.
fn applied(op: &Op, resource: &Value) -> Option<Value> {
    match op {
        Op::Insert { body } => {
            let mut resource = resource.clone();
            merge(&mut resource, body);
            Some(resource)
        }
        Op::Patch { changes, .. } => {
            let mut resource = resource.clone();
            for (field, change) in changes {
                apply(
                    *field,
                    &change.patch,
                    &change.base,
                    &change.mine,
                    &mut resource,
                );
            }
            Some(resource)
        }
        Op::Delete => None,
        _ => Some(resource.clone()),
    }
}

/// The body of the PATCH, fitted into the event as Google has it now.
pub fn body(changes: &BTreeMap<Field, Change>, server: &Value) -> Value {
    let mut body = json!({});
    for (field, change) in changes {
        match field {
            Field::Guests | Field::Reply => {}
            Field::Attachments => merge(&mut body, &fitted_attachments(&change.patch, server)),
            _ => {
                if let (Value::Object(body), Value::Object(patch)) = (&mut body, &change.patch) {
                    // Nulls have to stay in: they are what removes a field.
                    body.extend(patch.clone());
                }
            }
        }
    }
    let people = [Field::Guests, Field::Reply];
    if people.iter().any(|field| changes.contains_key(field)) {
        let mut resource = server.clone();
        for field in people {
            if let Some(change) = changes.get(&field) {
                apply(
                    field,
                    &change.patch,
                    &change.base,
                    &change.mine,
                    &mut resource,
                );
            }
        }
        if changes.contains_key(&Field::Guests) {
            body["attendees"] = resource["attendees"].clone();
        } else if let Some(own) = own(&resource) {
            // "When updating an event, this can be used to only update the participant's
            // response", so a guest list that changed meanwhile isn't set back.
            body["attendeesOmitted"] = json!(true);
            body["attendees"] = json!([own]);
        }
    }
    body
}

// ----- Edits of one event, in order --------------------------------------------------------

/// Compares one field with what Google has. Returns whether anything is left to send.
fn settle(field: Field, change: &mut Change, theirs: Value) -> bool {
    change.theirs = None;
    if field == Field::Meeting && change.mine.is_object() && !theirs.is_null() {
        // Any meeting will do for someone who only asked for one.
        return false;
    }
    if field == Field::Guests {
        return settle_guests(change, theirs);
    }
    let (is_mine, is_base) = match field {
        Field::Attachments => (
            are_same_files(&change.mine, &theirs),
            are_same_files(&change.base, &theirs),
        ),
        _ => (theirs == change.mine, theirs == change.base),
    };
    if is_mine {
        return false;
    }
    if !is_base {
        change.theirs = Some(theirs);
    }
    true
}

/// Returns whether `theirs` matches the expected attachments, ignoring server-assigned titles
/// for untitled entries.
fn are_same_files(expected: &Value, theirs: &Value) -> bool {
    let (Some(expected), Some(theirs)) = (expected.as_array(), theirs.as_array()) else {
        return expected == theirs;
    };
    expected.len() == theirs.len()
        && expected.iter().zip(theirs).all(|(one, other)| {
            one["url"] == other["url"] && (one["title"].is_null() || one["title"] == other["title"])
        })
}

fn settle_guests(change: &mut Change, theirs: Value) -> bool {
    let nobody = Map::new();
    let (base, mine, now) = (
        change.base.as_object().unwrap_or(&nobody),
        change.mine.as_object().unwrap_or(&nobody),
        theirs.as_object().unwrap_or(&nobody),
    );
    let mut wanted = now.clone();
    let mut compared = now.clone();
    let mut conflict = false;
    for email in base.keys().chain(mine.keys()) {
        let (was, want, is) = (base.get(email), mine.get(email), now.get(email));
        if was == want || want == is {
            continue;
        }
        if is != was {
            conflict = true;
            match was {
                Some(was) => compared.insert(email.clone(), was.clone()),
                None => compared.remove(email),
            };
        }
        match want {
            Some(want) => wanted.insert(email.clone(), want.clone()),
            None => wanted.remove(email),
        };
    }
    // From here on, only the guests the user changed differ between the two.
    let unchanged = wanted == *now;
    change.mine = Value::Object(wanted);
    change.base = Value::Object(compared);
    change.theirs = conflict.then_some(theirs);
    !unchanged
}

/// The unsent edits of one event, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chain {
    pub entries: Vec<Entry>,
}

impl Chain {
    pub fn server(&self) -> Value {
        self.entries
            .first()
            .and_then(|entry| entry.edit.server.clone())
            .unwrap_or(Value::Null)
    }

    /// The event as it will be once everything is sent. `None` when it will be gone.
    pub fn outcome(&self) -> Option<Value> {
        let mut resource = self.server();
        for entry in &self.entries {
            resource = applied(&entry.edit.op, &resource)?;
        }
        resource["id"].is_string().then_some(resource)
    }

    /// Takes in the event as Google has it now. Entries that turn out to be done are returned
    /// and leave the chain. Those that clash wait for the user, with what they clash with.
    pub fn rebase(&mut self, server: &Value, reader: &Reader<'_>) -> Vec<Entry> {
        let mut done = Vec::new();
        let before = self.server();
        let mut expected = server.clone();
        let gone = event::is_cancelled(server);
        for mut entry in std::mem::take(&mut self.entries) {
            let edit = &mut entry.edit;
            edit.server = None;
            edit.etag = event::text(&server["etag"]);
            let is_first = self.entries.is_empty();
            let mut finished = false;
            match &mut edit.op {
                // It is there, so the insert arrived.
                Op::Insert { .. } => finished = true,
                Op::Patch {
                    changes,
                    gone: gone_now,
                } => {
                    let cancels = changes
                        .get(&Field::Status)
                        .is_some_and(|change| change.mine == json!(EventStatus::Cancelled));
                    if gone && is_first {
                        // Only a reply, or a deletion of its own, is pointless now.
                        let matters = changes.keys().any(|field| *field != Field::Reply);
                        finished = cancels || !matters || edit.mirror.is_some();
                        *gone_now = Some(server.clone());
                    } else if is_first {
                        *gone_now = None;
                        changes.retain(|field, change| {
                            settle(*field, change, canonical(*field, &expected, reader))
                        });
                        finished = changes.is_empty();
                        if edit.mirror.is_some() {
                            for change in changes.values_mut() {
                                if let Some(theirs) = change.theirs.take() {
                                    change.base = theirs;
                                }
                            }
                        }
                    }
                    let clash = gone_now.is_some()
                        || changes.values().any(|change| change.theirs.is_some());
                    entry.row.state = match (entry.row.state, clash) {
                        (_, true) => EditState::Conflict,
                        (EditState::Conflict, false) => EditState::Queued,
                        (state, false) => state,
                    };
                }
                Op::Delete => finished = gone,
                _ => {}
            }
            if finished {
                done.push(entry);
                continue;
            }
            if is_first {
                // What a deleted event was is needed to restore it.
                let is_kept = gone && entry.row.state == EditState::Conflict && !before.is_null();
                entry.edit.server = Some(if is_kept {
                    expected.clone_from(&before);
                    before.clone()
                } else {
                    server.clone()
                });
            }
            if let Some(next) = applied(&entry.edit.op, &expected) {
                expected = next;
            }
            self.entries.push(entry);
        }
        done
    }
}

/// Adds the changes of a later edit to one that hasn't been sent.
pub fn absorb(op: &mut Op, later: BTreeMap<Field, Change>) {
    match op {
        Op::Insert { body } => {
            for (field, change) in later {
                apply(field, &change.patch, &change.base, &change.mine, body);
            }
        }
        Op::Patch { changes, .. } => {
            for (field, change) in later {
                match changes.get_mut(&field) {
                    Some(earlier) => {
                        earlier.mine = change.mine;
                        match (&mut earlier.patch, change.patch) {
                            (Value::Object(earlier), Value::Object(later)) => {
                                earlier.extend(later);
                            }
                            (earlier, later) => *earlier = later,
                        }
                        if earlier.theirs.is_none() && earlier.mine == earlier.base {
                            changes.remove(&field);
                        }
                    }
                    None => {
                        changes.insert(field, change);
                    }
                }
            }
        }
        _ => {}
    }
}
