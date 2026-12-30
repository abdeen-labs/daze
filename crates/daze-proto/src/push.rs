//! APNs push payloads sent by the server and parsed by the notification service extension and app.
//!
//! | Push | `apns-push-type` | `apns-priority` | `apns-expiration` | `apns-collapse-id` |
//! | --- | --- | --- | --- | --- |
//! | Alert | `alert` | 10 | alert's `expires_at` | alert ID hex string |
//! | Dismiss | `background` | 5 | 1 hour from now | none |
//! | Sync | `background` | 5 | 1 hour from now | `sync` |
//!
//! The collapse ID becomes the notification identifier on the device: a retried delivery
//! replaces the earlier notification in place instead of stacking, and the app can clear a
//! delivered notification by ID. macOS must use the same identifier for locally posted alerts.
//!
//! APNs does not guarantee delivery of background pushes. They serve only as latency hints;
//! clients also retrieve all changes via `GET /v1/changes`.

use serde::{Deserialize, Serialize};

use crate::{AccountId, AlertId, Blob, CalendarId, Dismissal};

/// APNs maximum JSON payload size in bytes.
pub const MAX_PUSH_BYTES: usize = 4096;
/// Maximum dismissals per push; larger batches are split across multiple pushes.
pub const MAX_DISMISSALS_PER_PUSH: usize = 40;
/// Maximum calendar IDs per sync push; exceeding this sends an empty list (sync all calendars).
pub const MAX_CALENDARS_PER_SYNC: usize = 50;
/// Fallback title shown if the notification service extension cannot decrypt the alert or times out.
pub const PLACEHOLDER_TITLE: &str = "Upcoming event";
/// Notification category providing snooze and dismiss actions.
pub const ALERT_CATEGORY: &str = "alert";

/// APNs payload envelope containing `aps` and Daze-specific data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Push {
    pub aps: Aps,
    pub daze: PushBody,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Aps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<ApsAlert>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// `1` runs the notification extension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutable_content: Option<u8>,
    /// `1` wakes the app in the background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_available: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApsAlert {
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PushBody {
    Alert(AlertPush),
    /// Remove matching delivered notifications from the notification center.
    Dismiss {
        alerts: Vec<Dismissal>,
    },
    /// Server or Google state changed. Call `GET /v1/changes` and sync any listed Google calendars.
    Sync {
        /// Calendars reported changed by Google. An empty list with `google == true` (or any
        /// unrecognized calendar ID) means sync all Google calendars.
        calendars: Vec<CalendarId>,
        /// True when triggered by a Google change notification; false when only server state
        /// changed.
        google: bool,
    },
    /// Unrecognized push body from a newer server version. Treat as a `Sync` with no calendars.
    #[serde(other)]
    Unknown,
}

/// Parameters required by the notification service extension to decrypt an alert using the
/// alert key in the Keychain. Every field is authenticated as associated data, so any mismatch
/// causes decryption to fail and falls back to [`PLACEHOLDER_TITLE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertPush {
    pub account_id: AccountId,
    pub calendar_id: CalendarId,
    pub alert_id: AlertId,
    /// [`crate::EncryptedAlert::version`].
    pub version: u64,
    /// Scheduled delivery timestamp, used for dismissal tracking.
    pub send_at: i64,
    /// Ciphertext prefixed with format version and key generation (used to select the key).
    pub sealed: Blob,
}

impl Push {
    pub fn alert(body: AlertPush) -> Self {
        Self {
            aps: Aps {
                alert: Some(ApsAlert {
                    title: PLACEHOLDER_TITLE.into(),
                }),
                sound: Some("default".into()),
                category: Some(ALERT_CATEGORY.into()),
                mutable_content: Some(1),
                content_available: None,
            },
            daze: PushBody::Alert(body),
        }
    }

    pub fn dismiss(alerts: Vec<Dismissal>) -> Self {
        Self::background(PushBody::Dismiss { alerts })
    }

    pub fn sync(calendars: Vec<CalendarId>, google: bool) -> Self {
        Self::background(PushBody::Sync { calendars, google })
    }

    fn background(daze: PushBody) -> Self {
        Self {
            aps: Aps {
                content_available: Some(1),
                ..Aps::default()
            },
            daze,
        }
    }
}
