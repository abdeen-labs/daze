//! Parsing and decrypting incoming server push notifications.
//!
//! [`open_alert`] serves the iOS Notification Service Extension using only
//! [`crate::custody::ALERT_KEYS_SECRET`] (no database, network, or [`crate::SyncClient`]).
//! On any error, the extension leaves the notification's fallback text ("Upcoming event").
//!
//! In the main app, parse payloads with [`read_push`] and dispatch to
//! [`crate::SyncClient::handle_push`].

use daze_core::platform::SecretStore;
use daze_crypto::AlertKey;
use daze_proto::{AlertId, AlertPush, CalendarId, Dismissal, Push, PushBody};

use crate::convert::{account_in, alert_in, calendar_in};
use crate::custody::AlertKeys;
use crate::{AlertContent, Error, Result};

/// Decrypted pushed alert notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedAlert {
    /// Alert and notification identifier.
    pub id: AlertId,
    /// Unix seconds.
    pub send_at: i64,
    pub content: AlertContent,
}

/// Decrypts an alert push payload given its raw JSON bytes and current time in Unix seconds.
///
/// For 24 hours after a key rotation, accepts alerts encrypted under the previous key only
/// if they were already due before rotation.
pub fn open_alert(secrets: &dyn SecretStore, push: &[u8], now: i64) -> Result<ReceivedAlert> {
    match parse(push)?.daze {
        PushBody::Alert(alert) => {
            let keys = AlertKeys::load(secrets)?.ok_or(Error::NotSetUp)?;
            open(&keys, &alert, now)
        }
        _ => Err(Error::UnexpectedAnswer),
    }
}

pub(crate) fn open(keys: &AlertKeys, alert: &AlertPush, now: i64) -> Result<ReceivedAlert> {
    let generation = AlertKey::generation_of(&alert.sealed.0)?;
    let key = keys
        .find(generation, alert.send_at, now)
        .filter(|key| key.account_id() == account_in(alert.account_id))
        .ok_or(Error::Crypto(daze_crypto::Error::CannotOpen))?;
    let payload = key.open(
        calendar_in(alert.calendar_id),
        alert_in(alert.alert_id),
        alert.version,
        &alert.sealed.0,
    )?;
    Ok(ReceivedAlert {
        id: alert.alert_id,
        send_at: alert.send_at,
        content: AlertContent::from_payload(payload).ok_or(Error::UnexpectedAnswer)?,
    })
}

/// Parsed push notification payload prior to handling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushNotice {
    Alert(AlertPush),
    /// Alerts dismissed on another device.
    Dismissed(Vec<Dismissal>),
    /// Trigger a sync round (and refresh Google calendars when `google` is true).
    Sync {
        calendars: Vec<CalendarId>,
        /// True when triggered by a Google Calendar webhook.
        google: bool,
    },
}

/// Parses raw JSON from any server push notification.
pub fn read_push(push: &[u8]) -> Result<PushNotice> {
    Ok(match parse(push)?.daze {
        PushBody::Alert(alert) => PushNotice::Alert(alert),
        PushBody::Dismiss { alerts } => PushNotice::Dismissed(alerts),
        PushBody::Sync { calendars, google } => PushNotice::Sync { calendars, google },
        // Treat unknown future push types as a generic sync trigger.
        PushBody::Unknown => PushNotice::Sync {
            calendars: Vec::new(),
            google: false,
        },
    })
}

fn parse(push: &[u8]) -> Result<Push> {
    serde_json::from_slice(push).map_err(|_| Error::UnexpectedAnswer)
}
