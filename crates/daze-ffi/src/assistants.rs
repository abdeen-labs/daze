//! MCP assistant access (macOS only). See `daze-mcp`.
//!
//! These types and methods are exported on all platforms so the Swift bindings remain uniform.
//! On iOS, status is `Unavailable` and mutating operations fail with `ReadOnly`.

use crate::engine::DazeEngine;
use crate::error::DazeError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AssistantAccess {
    View,
    /// Can read, create, update, and delete events.
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AssistantStatus {
    /// Not supported on this platform.
    Unavailable,
    Off,
    /// Listening for assistant connections on `AssistantsView::port`.
    On,
    /// Port is already in use. Call `start_assistants` to retry.
    PortTaken,
    /// Failed to start the server. Call `start_assistants` to retry.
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

/// Single MCP tool invocation. Never contains event content or metadata.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssistantActivityView {
    pub at_ms: i64,
    /// Assistant name at the time of the call.
    pub assistant: String,
    /// MCP tool name (for example, `list_events`).
    pub tool: String,
    /// True if the call modified calendar data; false if it was read-only or failed.
    pub changed: bool,
    pub failed: bool,
}

/// Snapshot of assistant configuration and status for the settings UI.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssistantsView {
    /// User-configured enabled state; see `status` for actual server state.
    pub is_enabled: bool,
    pub status: AssistantStatus,
    pub port: u16,
    /// Configured assistants in creation order.
    pub assistants: Vec<AssistantView>,
    pub hidden_calendar_ids: Vec<String>,
    /// iCloud calendars hidden pending confirmation via `set_calendar_hidden_from_assistants`
    /// (with either value). Populated when a previously hidden iCloud calendar disappears and
    /// these calendars may be the same calendar under a new ID.
    pub undecided_calendar_ids: Vec<String>,
    /// Reminder lists accessible to assistants (if also visible in Daze). All other lists,
    /// including newly created ones, are hidden by default.
    pub shared_reminder_list_ids: Vec<String>,
    /// Most recent 50 tool calls, newest first.
    pub activity: Vec<AssistantActivityView>,
}

/// Newly registered assistant with connection snippets containing its one-time bearer token.
/// Display once and never persist or log.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewAssistantView {
    pub id: String,
    /// Complete MCP JSON configuration file (for example, for Claude Desktop).
    pub config_file: String,
    /// Standalone Daze server entry for merging into an existing MCP configuration file.
    pub config_entry: String,
    /// Shell command to register Daze with Claude Code.
    pub claude_code_command: String,
}

#[uniffi::export]
impl DazeEngine {
    pub fn assistants(&self) -> Result<AssistantsView, DazeError> {
        self.assistants.view()
    }

    /// Starts the assistant server if enabled. Call at launch or to retry after `PortTaken` or
    /// `Failed`. Reflects the resulting state in `AssistantsView::status`.
    pub fn start_assistants(&self) -> Result<(), DazeError> {
        self.assistants.start()
    }

    /// Disabling disconnects all active assistants; they can reconnect once re-enabled.
    pub fn set_assistants_enabled(&self, enabled: bool) -> Result<(), DazeError> {
        self.assistants.set_enabled(enabled)
    }

    /// Updates the listener port. Previously configured assistants must update their config to
    /// reconnect. Ports below 1024 fail with `InvalidInput`.
    pub fn set_assistants_port(&self, port: u16) -> Result<(), DazeError> {
        self.assistants.set_port(port)
    }

    /// `helper_path` is the absolute path to the bundled `daze-mcp` binary.
    pub fn add_assistant(
        &self,
        name: String,
        access: AssistantAccess,
        helper_path: String,
    ) -> Result<NewAssistantView, DazeError> {
        self.assistants.add(&name, access, &helper_path)
    }

    /// Takes effect on the assistant's next tool call.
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

    /// Controls whether a calendar is hidden from all assistants.
    pub fn set_calendar_hidden_from_assistants(
        &self,
        calendar_id: String,
        hidden: bool,
    ) -> Result<(), DazeError> {
        self.assistants.set_hidden(calendar_id, hidden)
    }

    /// Controls whether a reminder list is shared with assistants. Takes effect on the next call.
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

    /// `None` if assistant settings failed to load. Calendar functionality remains available, and
    /// falling back to empty defaults would expose calendars the user had hidden.
    pub(crate) struct AssistantServer(Option<mcp::Assistants>);

    impl AssistantServer {
        pub fn open(engine: Arc<Engine>, secrets: Arc<dyn SecretStore>) -> Self {
            let opened = mcp::Assistants::open(engine, secrets);
            if let Err(error) = &opened {
                log::error!("assistants disabled: {error}");
            }
            Self(opened.ok())
        }

        fn get(&self) -> Result<&mcp::Assistants, DazeError> {
            self.0.as_ref().ok_or_else(|| DazeError::Internal {
                message: "failed to read assistant settings".to_string(),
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
            message: "assistants are only supported on macOS".to_string(),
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
