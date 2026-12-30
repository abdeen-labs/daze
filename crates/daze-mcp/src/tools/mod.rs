//! What an assistant can do. Each tool takes and returns JSON whose schema comes from its types.
//! Errors are sentences for the model, which say what to do instead.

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

/// Every tool, in the order that clients list them.
pub(crate) fn all() -> impl Iterator<Item = &'static Spec> {
    [read::TOOLS, free::TOOLS, write::TOOLS, reminders::TOOLS]
        .into_iter()
        .flatten()
}

/// One tool.
pub(crate) struct Spec {
    pub name: &'static str,
    title: &'static str,
    description: &'static str,
    /// Whether it changes calendars. Clients that may only view don't get it.
    pub changes: bool,
    /// Whether it can overwrite or remove something. Means nothing for one that only reads.
    destroys: bool,
    /// Whether it works on reminders, which the user shares list by list.
    pub about_reminders: bool,
    schemas: fn(Tool) -> Tool,
    pub run: fn(&Reach<'_>, JsonObject) -> Outcome<Value>,
}

impl Spec {
    pub fn describe(&self) -> Tool {
        let hints = ToolAnnotations::with_title(self.title).read_only(!self.changes);
        let hints = if self.changes {
            // Making the same change twice leaves what making it once does, except for a new event.
            hints.destructive(self.destroys).idempotent(self.destroys)
        } else {
            hints
        };
        // A change can reach other people, through a shared calendar or an invitation.
        let hints = hints.open_world(self.changes);
        let tool = Tool::new(self.name, self.description, JsonObject::new())
            .with_title(self.title)
            .with_annotations(hints);
        (self.schemas)(tool)
    }
}

/// The schemas of a tool that takes an `I` and returns an `O`.
fn schemas<I: JsonSchema + Any, O: JsonSchema + Any>(mut tool: Tool) -> Tool {
    tool.input_schema = schema_for_input::<I>().expect("tools take an object");
    tool.with_raw_output_schema(schema_for_output::<O>())
}

fn run<I: DeserializeOwned, O: Serialize>(
    arguments: JsonObject,
    work: impl FnOnce(I) -> Outcome<O>,
) -> Outcome<Value> {
    let input = serde_json::from_value(Value::Object(arguments))
        .map_err(|error| ToolError(format!("The arguments aren't right: {error}.")))?;
    serde_json::to_value(work(input)?).map_err(|_| internal())
}

/// A sentence for the model.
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
            Error::ReadOnly(why) => Self(format!("This calendar doesn't allow that: {why}.")),
            Error::UnknownTimeZone(_)
            | Error::InvalidTime(_)
            | Error::InvalidRecurrence(_)
            | Error::InvalidData(_)
            | Error::InvalidDraft { .. } => {
                Self(format!("That can't be saved: {}.", error.into_message()))
            }
            Error::Database(_) | Error::Network(_) | Error::Other(_) => {
                log::warn!("an assistant's call failed inside the engine");
                internal()
            }
        }
    }
}

pub(crate) fn internal() -> ToolError {
    "Daze couldn't do this because of a problem of its own. Trying again may help.".into()
}

fn no_such_event() -> ToolError {
    "There is no event with this ID. It may have been moved or deleted. List or search again to \
     get its current ID."
        .into()
}

/// What one call may reach: the calendars and reminder lists that assistants may see, and
/// nothing else.
pub(crate) struct Reach<'a> {
    engine: &'a Engine,
    access: Access,
    calendars: Vec<Calendar>,
    /// The IDs of the lists that the user shares.
    reminder_lists: Vec<String>,
}

impl<'a> Reach<'a> {
    /// `calendars` are the ones that assistants may see.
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

    /// A hidden calendar looks like one that doesn't exist.
    fn calendar(&self, id: &str) -> Outcome<&Calendar> {
        let calendar = self.calendars.iter().find(|one| one.id.as_str() == id);
        calendar.ok_or_else(|| {
            format!("There is no calendar with the ID {id:?}. list_calendars gives the IDs.").into()
        })
    }

    /// The named calendars, or else the ones shown in Daze.
    fn chosen(&self, ids: Option<&[String]>) -> Outcome<Vec<CalendarId>> {
        match ids {
            Some([]) => Err(
                "calendar_ids is empty. Leave it out to use the calendars that \
                             are shown in Daze."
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

    /// Whether an occurrence is in a calendar that assistants may see. The engine has already
    /// left out mirrored copies whose original is in one of the calendars that were read.
    fn includes(&self, item: &OccurrenceItem) -> bool {
        self.calendars.iter().any(|one| one.id == item.calendar_id)
    }

    /// An occurrence by the ID that a tool gave out. One in a hidden calendar isn't found.
    fn find(&self, id: &str) -> Outcome<(&Calendar, EventDetail)> {
        let (event, key) = id
            .rsplit_once(ID_SEPARATOR)
            .and_then(|(event, key)| Some((EventId::from(event), key.parse().ok()?)))
            .ok_or_else(|| {
                ToolError(format!(
                    "{id:?} isn't an event ID. Use an ID exactly as another tool returned it."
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

/// Names one occurrence: the event's ID and the occurrence's key, neither of which would do alone.
fn occurrence_id(event: &EventId, key: &OccurrenceKey) -> String {
    format!("{event}{ID_SEPARATOR}{key}")
}

/// Text from an event, cut to a length that leaves room for the rest. Says whether it was cut.
fn cut(text: &str, most: usize) -> (String, bool) {
    match text.char_indices().nth(most) {
        Some((end, _)) => (format!("{}…", &text[..end]), true),
        None => (text.to_string(), false),
    }
}
