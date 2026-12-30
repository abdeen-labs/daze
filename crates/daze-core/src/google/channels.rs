//! Change notices: Google calls a server when a calendar changes, and the server tells the
//! user's devices. The server is the user's Daze account, so without one calendars are only
//! polled. `daze-app` decides which calendars need a channel.
//!
//! https://developers.google.com/workspace/calendar/api/guides/push

use jiff::{SignedDuration, Timestamp};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::auth::random;
use super::http::ApiError;
use super::{GoogleProvider, event};
use crate::error::{Error, Result};
use crate::model::Calendar;
use crate::provider::BoxFuture;

const CHANNEL: &str = "google_channel";
/// A channel can't be extended, so a new one is made this long before the old one ends. "There
/// is an overlap period when the two notification channels are active."
const RENEW_BEFORE: SignedDuration = SignedDuration::from_hours(24);

/// The server that receives the notices.
pub trait NoticeServer: Send + Sync {
    /// Where Google sends them. It has to be HTTPS.
    fn address(&self) -> String;

    /// Tells the server about a channel. Called before Google is asked, because its first
    /// notice can come before its answer, and again once the end is known.
    fn register<'a>(&'a self, channel: &'a NewChannel) -> BoxFuture<'a, Result<()>>;
}

/// A channel as the server needs to know it. No `Debug`, because of the token.
pub struct NewChannel {
    pub id: String,
    pub calendar: Calendar,
    /// Comes back with every notice, to prove that Google sent it. It isn't stored here.
    pub token: String,
    pub expires_at: Option<Timestamp>,
}

/// What it takes to stop a channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Channel {
    id: String,
    resource_id: String,
    expires_at: Timestamp,
}

impl GoogleProvider {
    /// Makes sure that Google tells `server` when this calendar's events change, and will for
    /// at least another day. Returns when the channel ends.
    pub async fn watch(&self, calendar: &Calendar, server: &dyn NoticeServer) -> Result<Timestamp> {
        let old: Option<Channel> = self.store.calendar_setting(&calendar.id, CHANNEL)?;
        let now = (self.clock)();
        if let Some(old) = &old
            && now.duration_until(old.expires_at) > RENEW_BEFORE
        {
            return Ok(old.expires_at);
        }
        let (account, remote_id) = calendar
            .account_id
            .as_ref()
            .zip(calendar.remote_id.as_deref())
            .ok_or_else(|| Error::InvalidData("this isn't a Google calendar".to_string()))?;
        let mut channel = NewChannel {
            // Without hyphens: the alert server takes only 32 lowercase hex digits.
            id: uuid::Uuid::new_v4().simple().to_string(),
            calendar: calendar.clone(),
            token: random(32)?,
            expires_at: None,
        };
        server.register(&channel).await?;
        let body = json!({
            "id": channel.id,
            "type": "web_hook",
            "address": server.address(),
            "token": channel.token,
        });
        let path = ["calendars", remote_id, "events", "watch"];
        let answer = self
            .call(account, Method::POST, &path, &[], None, Some(&body))
            .await?;
        // Milliseconds, as text or a number.
        let expiration = &answer["expiration"];
        let expires_at = expiration
            .as_i64()
            .or_else(|| expiration.as_str()?.parse().ok())
            .and_then(|end| Timestamp::from_millisecond(end).ok())
            .ok_or(ApiError::Unexpected)?;
        let resource_id = event::text(&answer["resourceId"]).ok_or(ApiError::Unexpected)?;
        let made = Channel {
            id: channel.id.clone(),
            resource_id,
            expires_at,
        };
        self.store
            .set_calendar_setting(&calendar.id, CHANNEL, &made)?;
        channel.expires_at = Some(expires_at);
        server.register(&channel).await?;
        if let Some(old) = old {
            // It ends by itself soon, so this isn't worth failing for.
            let _ = self.stop(calendar, &old).await;
        }
        Ok(expires_at)
    }

    /// Ends the notices for a calendar, if there are any.
    pub async fn unwatch(&self, calendar: &Calendar) -> Result<()> {
        let channel: Option<Channel> = self.store.calendar_setting(&calendar.id, CHANNEL)?;
        let Some(channel) = channel else {
            return Ok(());
        };
        self.stop(calendar, &channel).await?;
        self.forget_channel(calendar)
    }

    /// The channel then ends by itself.
    pub(crate) fn forget_channel(&self, calendar: &Calendar) -> Result<()> {
        self.store
            .set_calendar_setting(&calendar.id, CHANNEL, &None::<Channel>)
    }

    async fn stop(&self, calendar: &Calendar, channel: &Channel) -> Result<()> {
        let account = calendar
            .account_id
            .as_ref()
            .ok_or_else(|| Error::InvalidData("this isn't a Google calendar".to_string()))?;
        let body = json!({ "id": channel.id, "resourceId": channel.resource_id });
        let path = ["channels", "stop"];
        let stopped = self
            .call(account, Method::POST, &path, &[], None, Some(&body))
            .await;
        match stopped {
            Ok(_) | Err(ApiError::Missing) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
