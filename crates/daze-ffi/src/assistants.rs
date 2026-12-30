//! Access for assistants that speak the Model Context Protocol (Mac only). See `daze-mcp`.
//!
//! The types and methods exist on every platform, because the Swift bindings are the same
//! everywhere. On iPhone the status is `Unavailable` and every command fails with `ReadOnly`.

use crate::engine::DazeEngine;
use crate::error::DazeError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AssistantAccess {
    View,
    /// Can also create, change, and delete events.
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AssistantStatus {
    /// Not supported on this platform.
    Unavailable,
    Off,
    /// Waiting for assistants on `AssistantsView::port`.
    On,
    /// Another program uses the port. `start_assistants` tries again.
    PortTaken,
    /// Couldn't start for another reason. `start_assistants` tries again.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssistantView {
    pub id: String,
    pub name: String,
    pub access: AssistantAccess,
    pub added_at_ms: i64,
    pub last_used_ms: Option<i64>,
    pub is_connected: bool,
}

/// One tool call. Never contains anything about the events involved.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssistantActivityView {
    pub at_ms: i64,
    /// The assistant's name at the time.
    pub assistant: String,
    /// The tool's name in the protocol, such as `list_events`.
    pub tool: String,
    /// True if it changed calendars, and false if it only read them or failed.
    pub changed: bool,
    pub failed: bool,
}

/// Everything the settings page shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssistantsView {
    /// The user's choice. `status` says how it went.
    pub is_enabled: bool,
    pub status: AssistantStatus,
    pub port: u16,
    /// In the order they were added.
    pub assistants: Vec<AssistantView>,
    pub hidden_calendar_ids: Vec<String>,
    /// iCloud calendars that are hidden until `set_calendar_hidden_from_assistants` is called for
    /// them, with either value. An iCloud calendar that the user hid is gone, and each of these
    /// may be it under a new ID.
    pub undecided_calendar_ids: Vec<String>,
    /// The reminder lists that assistants may see, as long as Daze shows them too. Every other
    /// list is hidden from them, new ones included.
    pub shared_reminder_list_ids: Vec<String>,
    /// The last 50 calls, latest first.
    pub activity: Vec<AssistantActivityView>,
}

/// A new assistant with the texts that connect it. Each contains its token, which can't be read
/// again. Show them once, and never store or log them.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewAssistantView {
    pub id: String,
    /// A whole JSON configuration file, as Claude Desktop and many others use.
    pub config_file: String,
    /// Only Daze's entry, for a file that already lists other servers.
    pub config_entry: String,
    /// The shell command that adds Daze to Claude Code.
    pub claude_code_command: String,
}

#[uniffi::export]
impl DazeEngine {
    pub fn assistants(&self) -> Result<AssistantsView, DazeError> {
        self.assistants.view()
    }

    /// Starts listening if the user turned assistants on. Call at launch, and to try again after
    /// `PortTaken` or `Failed`. The result is in `AssistantsView::status`.
    pub fn start_assistants(&self) -> Result<(), DazeError> {
        self.assistants.start()
    }

    /// Turning it off disconnects every assistant. They can connect again when it is on.
    pub fn set_assistants_enabled(&self, enabled: bool) -> Result<(), DazeError> {
        self.assistants.set_enabled(enabled)
    }

    /// Assistants added before keep the old port in their own configuration, and need the new
    /// one there to connect again. Ports below 1024 fail with `InvalidInput`.
    pub fn set_assistants_port(&self, port: u16) -> Result<(), DazeError> {
        self.assistants.set_port(port)
    }

    /// `helper_path` is the full path of the `daze-mcp` program inside this app.
    pub fn add_assistant(
        &self,
        name: String,
        access: AssistantAccess,
        helper_path: String,
    ) -> Result<NewAssistantView, DazeError> {
        self.assistants.add(&name, access, &helper_path)
    }

    /// Applies from the assistant's next call.
    pub fn set_assistant_access(
        &self,
        assistant_id: String,
        access: AssistantAccess,
    ) -> Result<(), DazeError> {
        self.assistants.set_access(&assistant_id, access)
    }

    /// Disconnects the assistant and revokes its token.
    pub fn remove_assistant(&self, assistant_id: String) -> Result<(), DazeError> {
        self.assistants.remove(&assistant_id)
    }

    /// Hides a calendar from every assistant, or shows it to them again.
    pub fn set_calendar_hidden_from_assistants(
        &self,
        calendar_id: String,
        hidden: bool,
    ) -> Result<(), DazeError> {
        self.assistants.set_hidden(calendar_id, hidden)
    }

    /// Shows a reminder list to assistants, or hides it again. Applies from their next call.
    pub fn set_reminder_list_shared_with_assistants(
        &self,
        list_id: String,
        shared: bool,
    ) -> Result<(), DazeError> {
        self.assistants.set_reminder_list_shared(&list_id, shared)
    }

    pub fn clear_assistant_activity(&self) -> Result<(), DazeError> {
        self.assistants.clear_activity()
    }
}

pub(crate) use server::AssistantServer;

#[cfg(not(target_os = "ios"))]
mod server {
    use std::sync::Arc;

    use daze_core::Engine;
    use daze_core::model::CalendarId;
    use daze_core::platform::SecretStore;
    use daze_mcp as mcp;

    use super::*;
    use crate::convert::same_cases;
    use crate::error::bad_input;

    same_cases! {
        mcp::Access => AssistantAccess { View, Edit }
    }

    impl From<mcp::Status> for AssistantStatus {
        fn from(status: mcp::Status) -> Self {
            match status {
                mcp::Status::Off => Self::Off,
                mcp::Status::Listening => Self::On,
                mcp::Status::PortTaken => Self::PortTaken,
                mcp::Status::Failed => Self::Failed,
            }
        }
    }

    impl From<mcp::Error> for DazeError {
        fn from(error: mcp::Error) -> Self {
            match error {
                mcp::Error::Engine(error) => bad_input(error),
                mcp::Error::UnknownClient => DazeError::NotFound {
                    message: error.to_string(),
                },
                mcp::Error::NoName | mcp::Error::TooManyClients | mcp::Error::ReservedPort => {
                    DazeError::input(error.to_string())
                }
                mcp::Error::Wire(_) => DazeError::Internal {
                    message: error.to_string(),
                },
            }
        }
    }

    /// `None` if the settings couldn't be read. The calendars work without assistants, and
    /// starting with empty settings would show them calendars that the user has hidden.
    pub(crate) struct AssistantServer(Option<mcp::Assistants>);

    impl AssistantServer {
        pub fn open(engine: Arc<Engine>, secrets: Arc<dyn SecretStore>) -> Self {
            let opened = mcp::Assistants::open(engine, secrets);
            if let Err(error) = &opened {
                log::error!("assistants are off: {error}");
            }
            Self(opened.ok())
        }

        fn get(&self) -> Result<&mcp::Assistants, DazeError> {
            self.0.as_ref().ok_or_else(|| DazeError::Internal {
                message: "the settings for assistants couldn't be read".to_string(),
            })
        }

        pub fn view(&self) -> Result<AssistantsView, DazeError> {
            let overview = self.get()?.overview()?;
            let connected = overview.connected;
            let ids = |ids: Vec<CalendarId>| ids.into_iter().map(|id| id.0).collect();
            Ok(AssistantsView {
                is_enabled: overview.enabled,
                status: overview.status.into(),
                port: overview.port,
                assistants: overview
                    .clients
                    .into_iter()
                    .map(|client| AssistantView {
                        is_connected: connected.contains(&client.id),
                        id: client.id,
                        name: client.name,
                        access: client.access.into(),
                        added_at_ms: client.added_at.as_millisecond(),
                        last_used_ms: client.last_used_at.map(|at| at.as_millisecond()),
                    })
                    .collect(),
                hidden_calendar_ids: ids(overview.hidden_calendars),
                undecided_calendar_ids: ids(overview.undecided_calendars),
                shared_reminder_list_ids: overview.shared_reminder_lists,
                activity: overview
                    .activity
                    .into_iter()
                    .map(|one| AssistantActivityView {
                        at_ms: one.at.as_millisecond(),
                        assistant: one.client,
                        tool: one.tool,
                        changed: one.changed,
                        failed: one.failed,
                    })
                    .collect(),
            })
        }

        pub fn start(&self) -> Result<(), DazeError> {
            Ok(self.get()?.start()?)
        }

        pub fn set_enabled(&self, enabled: bool) -> Result<(), DazeError> {
            Ok(self.get()?.set_enabled(enabled)?)
        }

        pub fn set_port(&self, port: u16) -> Result<(), DazeError> {
            Ok(self.get()?.set_port(port)?)
        }

        pub fn add(
            &self,
            name: &str,
            access: AssistantAccess,
            helper: &str,
        ) -> Result<NewAssistantView, DazeError> {
            let assistants = self.get()?;
            let (client, token) = assistants.add_client(name, access.into())?;
            let setup = mcp::setup(helper, &token, assistants.port());
            Ok(NewAssistantView {
                id: client.id,
                config_file: setup.config_file,
                config_entry: setup.config_entry,
                claude_code_command: setup.claude_code_command,
            })
        }

        pub fn set_access(&self, id: &str, access: AssistantAccess) -> Result<(), DazeError> {
            Ok(self.get()?.set_access(id, access.into())?)
        }

        pub fn remove(&self, id: &str) -> Result<(), DazeError> {
            Ok(self.get()?.remove_client(id)?)
        }

        pub fn set_hidden(&self, calendar_id: String, hidden: bool) -> Result<(), DazeError> {
            Ok(self
                .get()?
                .set_calendar_hidden(&calendar_id.into(), hidden)?)
        }

        pub fn set_reminder_list_shared(&self, id: &str, shared: bool) -> Result<(), DazeError> {
            Ok(self.get()?.set_reminder_list_shared(id, shared)?)
        }

        pub fn clear_activity(&self) -> Result<(), DazeError> {
            Ok(self.get()?.clear_activity()?)
        }
    }
}

#[cfg(target_os = "ios")]
mod server {
    use std::sync::Arc;

    use daze_core::Engine;
    use daze_core::platform::SecretStore;

    use super::*;

    pub(crate) struct AssistantServer;

    fn unavailable<T>() -> Result<T, DazeError> {
        Err(DazeError::ReadOnly {
            message: "assistants can only be connected on a Mac".to_string(),
        })
    }

    impl AssistantServer {
        pub fn open(_: Arc<Engine>, _: Arc<dyn SecretStore>) -> Self {
            Self
        }

        pub fn view(&self) -> Result<AssistantsView, DazeError> {
            Ok(AssistantsView {
                is_enabled: false,
                status: AssistantStatus::Unavailable,
                port: 0,
                assistants: Vec::new(),
                hidden_calendar_ids: Vec::new(),
                undecided_calendar_ids: Vec::new(),
                shared_reminder_list_ids: Vec::new(),
                activity: Vec::new(),
            })
        }

        pub fn start(&self) -> Result<(), DazeError> {
            Ok(())
        }

        pub fn set_enabled(&self, _: bool) -> Result<(), DazeError> {
            unavailable()
        }

        pub fn set_port(&self, _: u16) -> Result<(), DazeError> {
            unavailable()
        }

        pub fn add(
            &self,
            _: &str,
            _: AssistantAccess,
            _: &str,
        ) -> Result<NewAssistantView, DazeError> {
            unavailable()
        }

        pub fn set_access(&self, _: &str, _: AssistantAccess) -> Result<(), DazeError> {
            unavailable()
        }

        pub fn remove(&self, _: &str) -> Result<(), DazeError> {
            unavailable()
        }

        pub fn set_hidden(&self, _: String, _: bool) -> Result<(), DazeError> {
            unavailable()
        }

        pub fn set_reminder_list_shared(&self, _: &str, _: bool) -> Result<(), DazeError> {
            unavailable()
        }

        pub fn clear_activity(&self) -> Result<(), DazeError> {
            unavailable()
        }
    }
}
