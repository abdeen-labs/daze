//! What the core needs from the platform. The app implements these traits over Apple-only
//! (later Windows-only) APIs and passes them in; the core never touches those APIs itself.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use crate::error::Error;
use crate::model::{AccountId, CalendarId};

mod system_calendar;
mod system_reminders;

pub use system_calendar::*;
pub use system_reminders::*;

/// Where the key that alert IDs are computed under is kept.
pub const ALERT_ID_KEY: &str = "alert-id-key";

/// Where a link calendar's feed address is kept.
pub fn link_url_key(calendar_id: &CalendarId) -> String {
    format!("link-url/{calendar_id}")
}

/// Where a Google account's login is kept: its refresh token, and whose account it is.
pub fn google_login_key(account_id: &AccountId) -> String {
    format!("google-login/{account_id}")
}

/// A failure in the platform's secret storage. The messages come from the platform and must
/// not contain a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    /// It can't be read right now, such as before the first unlock after a restart.
    #[error("secret storage is unavailable: {0}")]
    Unavailable(String),
    #[error("secret storage failed: {0}")]
    Failed(String),
}

impl From<SecretError> for Error {
    fn from(error: SecretError) -> Self {
        Error::Other(error.to_string())
    }
}

/// The platform's secret storage (the Keychain). Everything that must not be in the
/// database goes here: feed addresses, account tokens and encryption keys.
///
/// "There is no such secret" and "it can't be read now" must stay apart: the core creates
/// a missing key, which would be a disaster for one that is only locked away.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError>;
    /// Replaces any earlier value.
    fn set(&self, key: &str, value: &[u8]) -> Result<(), SecretError>;
    /// Removing a key that isn't there succeeds.
    fn delete(&self, key: &str) -> Result<(), SecretError>;
}

/// Secrets that disappear with the process. For tests.
#[derive(Default)]
pub struct MemorySecretStore {
    values: Mutex<HashMap<String, Vec<u8>>>,
}

impl MemorySecretStore {
    /// The keys that hold a value, sorted.
    pub fn keys(&self) -> Vec<String> {
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        let mut keys: Vec<String> = values.keys().cloned().collect();
        keys.sort();
        keys
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(values.get(key).cloned())
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SecretError> {
        let mut values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        values.insert(key.to_string(), value.to_vec());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        let mut values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        values.remove(key);
        Ok(())
    }
}
