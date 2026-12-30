//! Google Calendar push notification watch channels.
//!
//! Google notifies a webhook server when a calendar changes; the server forwards notifications
//! to the user's devices. Without a configured sync account/server, calendars fall back to
//! polling. `daze-app` decides which calendars to watch.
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
/// Channels cannot be extended in place, so renew before expiration (two channels overlap briefly).
const RENEW_BEFORE: SignedDuration = SignedDuration::from_hours(24);

/// Webhook server receiving Google Calendar push notifications.
pub trait NoticeServer: Send + Sync {
    /// HTTPS webhook URL Google posts notifications to.
    fn address(&self) -> String;

    /// Registers a channel with the server. Called before calling Google (since Google's
    /// initial sync notification can arrive before the HTTP response) and again once the
    /// expiration timestamp is known.
    fn register<'a>(&'a self, channel: &'a NewChannel) -> BoxFuture<'a, Result<()>>;
}

/// Channel registration details sent to the webhook server. Omits `Debug` to protect `token`.
pub struct NewChannel {
    pub id: String,
    pub calendar: Calendar,
    /// Shared secret echoed in `X-Goog-Channel-Token` to authenticate webhook deliveries.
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
            // The old channel expires soon, so ignore stop failures.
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

    /// Clears the stored channel; the remote channel expires on its own.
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
