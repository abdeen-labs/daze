//! What the server sends through Apple, and the notification extension and app parse.
//!
//! | Push | `apns-push-type` | `apns-priority` | `apns-expiration` | `apns-collapse-id` |
//! | --- | --- | --- | --- | --- |
//! | Alert | `alert` | 10 | the alert's `expires_at` | the alert ID's text |
//! | Dismiss | `background` | 5 | an hour from now | none |
//! | Sync | `background` | 5 | an hour from now | `sync` |
//!
//! The collapse ID becomes the notification's identifier on the device. A repeated send
//! therefore replaces the first instead of showing twice, and the app can find a delivered
//! notification to clear it. A Mac must use the same identifier for the alerts it posts itself.
//!
//! Apple doesn't promise to deliver background pushes. They only save time: a device also
//! learns everything they say from `GET /v1/changes`.

use serde::{Deserialize, Serialize};

use crate::{AccountId, AlertId, Blob, CalendarId, Dismissal};

/// Apple's limit on the whole JSON payload.
pub const MAX_PUSH_BYTES: usize = 4096;
/// More than this go out in several pushes.
pub const MAX_DISMISSALS_PER_PUSH: usize = 40;
/// With more than this, leave the list empty, which means all of them.
pub const MAX_CALENDARS_PER_SYNC: usize = 50;
/// What an alert says if the extension can't decrypt it or runs out of time.
pub const PLACEHOLDER_TITLE: &str = "Upcoming event";
/// The notification category whose actions are snoozing and dismissing.
pub const ALERT_CATEGORY: &str = "alert";

/// The payload: Apple's part and Daze's.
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
    /// Clear these from the screen if they are showing.
    Dismiss {
        alerts: Vec<Dismissal>,
    },
    /// Something changed. Call `GET /v1/changes`, and sync the listed calendars with Google.
    Sync {
        /// Calendars Google says have changed. Empty with `google` set means any of them; so
        /// does an ID the device doesn't know.
        calendars: Vec<CalendarId>,
        /// Whether Google reported a change. If not, only the server has news.
        google: bool,
    },
    /// One this build doesn't know. Treat it as a `Sync` without calendars.
    #[serde(other)]
    Unknown,
}

/// Everything the extension needs to decrypt an alert, together with the alert key in the
/// Keychain. All of it is bound to the ciphertext, so a wrong value shows the placeholder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertPush {
    pub account_id: AccountId,
    pub calendar_id: CalendarId,
    pub alert_id: AlertId,
    /// [`crate::EncryptedAlert::version`].
    pub version: u64,
    /// For dismissing it.
    pub send_at: i64,
    /// Starts with a format version and the key generation, which picks the key.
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
