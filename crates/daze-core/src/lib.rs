//! Daze's calendar engine. Everything that isn't drawing or an Apple-only API lives here.

pub mod alerts;
pub mod calls;
pub mod engine;
pub mod error;
pub mod google;
pub mod ics;
pub mod link;
pub mod mirroring;
pub mod model;
pub mod moving;
pub mod platform;
pub mod provider;
pub mod recur;
pub mod reminders;
pub mod store;

pub use engine::Engine;
pub use error::{DraftField, Error, Result};

/// The engine's version, shown in the app's About window.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
