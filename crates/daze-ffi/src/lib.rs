//! UniFFI facade exposed to Swift, providing view-ready data and commands
//! without leaking SQL rows or provider JSON.

mod assistants;
mod calls;
mod convert;
mod engine;
mod error;
mod google;
mod guests;
mod logging;
mod mirroring;
mod moving;
mod reminders;
mod sync;
mod system_calendar;
mod types;

pub use assistants::*;
pub use calls::*;
pub use engine::{DazeEngine, EngineListener, SecretStore};
pub use error::{DazeError, DraftField, SecretError, SyncError};
pub use google::*;
pub use mirroring::*;
pub use reminders::*;
pub use sync::*;
pub use system_calendar::*;
pub use types::*;

uniffi::setup_scaffolding!();

/// Returns the core engine version string.
#[uniffi::export]
pub fn core_version() -> String {
    daze_core::version().to_string()
}
