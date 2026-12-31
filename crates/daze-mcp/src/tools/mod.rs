//! MCP tool definitions and execution context.
//! Input and output JSON schemas are derived from Rust types, and errors return actionable
//! messages for the model.

use std::any::Any;

use daze_core::engine::{EventDetail, OccurrenceItem};
use daze_core::model::{Calendar, CalendarId, EventId, OccurrenceKey};
use daze_core::{Engine, Error};
use rmcp::handler::server::common::{schema_for_input, schema_for_output};
use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use rmcp::schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::book::Access;

mod free;
mod moment;
mod read;
mod reminders;
mod write;

use moment::Clock;

/// All registered tools in the order returned by `tools/list`.
pub(crate) fn all() -> impl Iterator<Item = &'static Spec> {
    [read::TOOLS, free::TOOLS, write::TOOLS, reminders::TOOLS]
        .into_iter()
        .flatten()
}

/// Metadata and handler for a single MCP tool.
pub(crate) struct Spec {
    pub name: &'static str,
    title: &'static str,
    description: &'static str,
    /// Whether the tool modifies data. Hidden from view-only clients.
    pub changes: bool,
    /// Whether the tool overwrites or deletes data (ignored for read-only tools).
    destroys: bool,
    /// Whether the tool operates on reminders (hidden when no lists are shared).
    pub about_reminders: bool,
    schemas: fn(Tool) -> Tool,
    pub run: fn(&Reach<'_>, JsonObject) -> Outcome<Value>,
}

impl Spec {
    pub fn describe(&self) -> Tool {
        let hints = ToolAnnotations::with_title(self.title).read_only(!self.changes);
        let hints = if self.changes {
            // Mutating edits and deletes are destructive and idempotent; creations are neither.
            hints.destructive(self.destroys).idempotent(self.destroys)
        } else {
            hints
        };
        // Mutations can affect other people via shared calendars or invitations.
        let hints = hints.open_world(self.changes);
        let tool = Tool::new(self.name, self.description, JsonObject::new())
            .with_title(self.title)
            .with_annotations(hints);
        (self.schemas)(tool)
    }
}

/// Attaches derived input and output JSON schemas for `I` and `O`.
fn schemas<I: JsonSchema + Any, O: JsonSchema + Any>(mut tool: Tool) -> Tool {
    tool.input_schema = schema_for_input::<I>().expect("tools take an object");
    tool.with_raw_output_schema(schema_for_output::<O>())
}

fn run<I: DeserializeOwned, O: Serialize>(
    arguments: JsonObject,
    work: impl FnOnce(I) -> Outcome<O>,
) -> Outcome<Value> {
    let input = serde_json::from_value(Value::Object(arguments))
        .map_err(|error| ToolError(format!("Invalid arguments: {error}.")))?;
    serde_json::to_value(work(input)?).map_err(|_| internal())
}

/// User-facing tool error message returned to the model.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ToolError(pub String);

pub(crate) type Outcome<T> = Result<T, ToolError>;

impl From<&str> for ToolError {
    fn from(message: &str) -> Self {
        Self(message.to_string())
    }
}

impl From<String> for ToolError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<Error> for ToolError {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound(_) => no_such_event(),
            Error::ReadOnly(why) => Self(format!("This calendar does not allow that: {why}.")),
            Error::UnknownTimeZone(_)
            | Error::InvalidTime(_)
            | Error::InvalidRecurrence(_)
            | Error::InvalidData(_)
            | Error::InvalidDraft { .. } => {
                Self(format!("Could not save: {}.", error.into_message()))
            }
            Error::Database(_) | Error::Network(_) | Error::Other(_) => {
                log::warn!("assistant tool call failed in engine");
                internal()
            }
        }
    }
}

pub(crate) fn internal() -> ToolError {
    "Daze encountered an internal error. Try again.".into()
}

fn no_such_event() -> ToolError {
    "No event found with this ID. It may have been moved or deleted. List or search events again \
     to get its current ID."
        .into()
}

/// Scoped access to the calendars and reminder lists shared with assistants.
pub(crate) struct Reach<'a> {
    engine: &'a Engine,
    access: Access,
    calendars: Vec<Calendar>,
    /// Shared reminder list IDs.
    reminder_lists: Vec<String>,
}

impl<'a> Reach<'a> {
    /// Creates a reach restricted to the shared `calendars` and `reminder_lists`.
    pub fn new(
        engine: &'a Engine,
        calendars: Vec<Calendar>,
        reminder_lists: Vec<String>,
        access: Access,
    ) -> Self {
        Self {
            engine,
            access,
            calendars,
            reminder_lists,
        }
    }

    fn clock(&self, zone: Option<&str>) -> Outcome<Clock> {
        Clock::new(self.engine.now(), zone, &self.engine.device_zone())
    }

    /// Resolves a shared calendar by ID. Hidden calendars return the same error as nonexistent
    /// ones.
    fn calendar(&self, id: &str) -> Outcome<&Calendar> {
        let calendar = self.calendars.iter().find(|one| one.id.as_str() == id);
        calendar.ok_or_else(|| {
            format!("No calendar found with ID {id:?}. Call list_calendars to see available IDs.")
                .into()
        })
    }

    /// Resolves the requested calendar IDs, or defaults to calendars currently visible in Daze.
    fn chosen(&self, ids: Option<&[String]>) -> Outcome<Vec<CalendarId>> {
        match ids {
            Some([]) => Err(
                "calendar_ids cannot be empty. Omit it to use the calendars visible in Daze."
                    .into(),
            ),
            Some(ids) => ids
                .iter()
                .map(|id| Ok(self.calendar(id)?.id.clone()))
                .collect(),
            None => Ok(self
                .calendars
                .iter()
                .filter(|calendar| calendar.visible)
                .map(|calendar| calendar.id.clone())
                .collect()),
        }
    }

    fn names(&self, ids: &[CalendarId]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| self.calendars.iter().find(|calendar| calendar.id == *id))
            .map(|calendar| calendar.name.clone())
            .collect()
    }

    /// Returns true if the occurrence belongs to a shared calendar. The engine already filters
    /// mirrored duplicates whose originals are included.
    fn includes(&self, item: &OccurrenceItem) -> bool {
        self.calendars.iter().any(|one| one.id == item.calendar_id)
    }

    /// Resolves an occurrence by its tool ID. Occurrences in hidden calendars return not found.
    fn find(&self, id: &str) -> Outcome<(&Calendar, EventDetail)> {
        let (event, key) = id
            .rsplit_once(ID_SEPARATOR)
            .and_then(|(event, key)| Some((EventId::from(event), key.parse().ok()?)))
            .ok_or_else(|| {
                ToolError(format!(
                    "Invalid event ID {id:?}. Pass an ID exactly as returned by another tool."
                ))
            })?;
        self.detail(&event, &key)
    }

    fn detail(&self, event: &EventId, key: &OccurrenceKey) -> Outcome<(&Calendar, EventDetail)> {
        let detail = self.engine.event_detail(event, key)?;
        let calendar = self
            .calendars
            .iter()
            .find(|calendar| calendar.id == detail.event.calendar_id)
            .ok_or_else(no_such_event)?;
        Ok((calendar, detail))
    }
}

const ID_SEPARATOR: char = '@';

/// Encodes an event ID and occurrence key as a single occurrence identifier.
fn occurrence_id(event: &EventId, key: &OccurrenceKey) -> String {
    format!("{event}{ID_SEPARATOR}{key}")
}

/// Truncates text to `most` characters, appending an ellipsis and returning whether truncation
/// occurred.
fn cut(text: &str, most: usize) -> (String, bool) {
    match text.char_indices().nth(most) {
        Some((end, _)) => (format!("{}…", &text[..end]), true),
        None => (text.to_string(), false),
    }
}
