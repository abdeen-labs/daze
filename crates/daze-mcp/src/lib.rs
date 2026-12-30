//! Lets assistants that speak the Model Context Protocol read the user's calendars and, if the
//! user allows it, change them. It is off until the user turns it on.
//!
//! An MCP client starts a program and talks to it over standard input and output. That program
//! is the small `daze-mcp` helper inside Daze.app. It connects to the running app over the
//! loopback interface, proves that it holds a token ([`wire`]), and passes lines through. All
//! the work happens here, in the app, through [`Engine`](daze_core::Engine): so capabilities,
//! validation and the outbox apply as they do in the app, and macOS's calendar permission stays
//! with Daze.
//!
//! - `wire`: the exchange that lets a helper in;
//! - `book`: which clients there are, what each may do, hidden calendars and recent activity;
//! - `server`: listens, and runs one MCP session for each connection;
//! - `session`: the MCP side of a connection;
//! - `tools`: what an assistant can do;
//! - `setup`: the text that the user copies into a client's configuration.
//!
//! Any program on the Mac can reach the port, so every client has a token of its own that can be
//! revoked alone. Tokens are kept in the [`SecretStore`](daze_core::platform::SecretStore).
//!
//! **Adding tools:** put them in a module of [`tools`] with a `TOOLS` list, and add that list to
//! `tools::all`. A tool gets a [`tools::Reach`], which holds only the calendars that assistants
//! may see. It must not get calendars or events any other way.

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
    #[error("no such assistant")]
    UnknownClient,
    #[error("an assistant needs a name")]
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
