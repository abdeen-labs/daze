//! Exposes the user's calendars and reminders over the Model Context Protocol (MCP).
//! Disabled by default until enabled by the user.
//!
//! An MCP client spawns the `daze-mcp` helper inside `Daze.app` and communicates over stdio.
//! The helper connects to the running app over loopback, authenticates with a per-client token
//! ([`wire`]), and forwards protocol lines. All operations execute in the app through
//! [`Engine`](daze_core::Engine) so capabilities, validation, and the outbox behave identically
//! to the UI, and macOS calendar permissions remain owned by Daze.
//!
//! - `wire`: mutual token authentication handshake
//! - `book`: client registry, access levels, hidden calendars, and activity log
//! - `server`: loopback TCP listener and per-connection MCP session lifecycle
//! - `session`: MCP `ServerHandler` implementation
//! - `tools`: MCP tool definitions and handlers
//! - `setup`: configuration snippets copied into MCP clients
//!
//! Because any local process can reach the loopback port, each client receives a dedicated
//! revocable token stored in [`SecretStore`](daze_core::platform::SecretStore).
//!
//! **Adding tools:** define them in a `TOOLS` slice under [`tools`] and register the slice in
//! `tools::all`. Tools receive a [`tools::Reach`] scoped to shared calendars and reminder lists
//! and must not access calendars or events directly.

#![forbid(unsafe_code)]

mod book;
mod server;
mod session;
mod setup;
mod tools;
pub mod wire;

pub use book::{Access, Activity, Client};
pub use server::{Assistants, Overview, Status};
pub use setup::{Setup, setup};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Engine(#[from] daze_core::Error),
    #[error(transparent)]
    Wire(#[from] wire::WireError),
    #[error("assistant not found")]
    UnknownClient,
    #[error("assistant name is required")]
    NoName,
    #[error("too many assistants")]
    TooManyClients,
    #[error("ports below 1024 are reserved")]
    ReservedPort,
}

impl From<daze_core::platform::SecretError> for Error {
    fn from(error: daze_core::platform::SecretError) -> Self {
        Error::Engine(error.into())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
