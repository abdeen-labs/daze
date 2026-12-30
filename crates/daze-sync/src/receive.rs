//! What a push from the server says.
//!
//! [`open_alert`] is for the iPhone's notification extension. It needs only the item
//! [`crate::custody::ALERT_KEYS_SECRET`]: no database, no network and no [`crate::SyncClient`].
//! If it fails for any reason, the extension leaves the notification as it came, which reads
//! “Upcoming event”.
//!
//! Everything else is for the app: [`read_push`], then [`crate::SyncClient::handle_push`].

use daze_core::platform::SecretStore;
use daze_crypto::AlertKey;
use daze_proto::{AlertId, AlertPush, CalendarId, Dismissal, Push, PushBody};

use crate::convert::{account_in, alert_in, calendar_in};
use crate::custody::AlertKeys;
use crate::{AlertContent, Error, Result};

/// An alert that arrived, decrypted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedAlert {
    /// Also the notification's identifier.
    pub id: AlertId,
    /// Unix seconds.
    pub send_at: i64,
    pub content: AlertContent,
}

/// Decrypts the alert in a push, given the push's JSON and the time in Unix seconds.
///
/// Right after a device was removed, alerts that were already due still come under the former
/// key, which that device knows. They are accepted for a day, and only if they were due by then.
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
        .ok_or(Error::PairAgain)?;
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

/// A push, sorted out but not yet acted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushNotice {
    Alert(AlertPush),
    /// Another device dismissed these.
    Dismissed(Vec<Dismissal>),
    /// Something changed.
    Sync {
        calendars: Vec<CalendarId>,
        /// Google said so, and the calendars in question have to be fetched from it.
        google: bool,
    },
}

/// Reads the JSON of any push from the server.
pub fn read_push(push: &[u8]) -> Result<PushNotice> {
    Ok(match parse(push)?.daze {
        PushBody::Alert(alert) => PushNotice::Alert(alert),
        PushBody::Dismiss { alerts } => PushNotice::Dismissed(alerts),
        PushBody::Sync { calendars, google } => PushNotice::Sync { calendars, google },
        // Of a later server. Syncing finds out whatever it is about.
        PushBody::Unknown => PushNotice::Sync {
            calendars: Vec::new(),
            google: false,
        },
    })
}

fn parse(push: &[u8]) -> Result<Push> {
    serde_json::from_slice(push).map_err(|_| Error::UnexpectedAnswer)
}
