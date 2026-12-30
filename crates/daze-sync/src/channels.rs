//! Google Calendar push watch channels registered on the sync server.
//!
//! Google delivers webhooks to the sync server, which maps opaque calendar IDs and wakes
//! account devices. Actual Google API channel creation is handled by `daze_core`'s
//! `NoticeServer`:
//!
//! 1. Call [`SyncClient::needs_channel`] (one channel per calendar serves all devices).
//! 2. Call [`SyncClient::register_channel`] with `expires_at: None` before calling Google,
//!    because Google's initial sync webhook can arrive before its HTTP response.
//! 3. Call [`SyncClient::register_channel`] again with Google's returned expiration.
//!
//! Re-check periodically and after [`crate::SyncReport::key_changed`], since device removal
//! drops channels and rotates opaque calendar IDs. The server expires channels after at most
//! 31 days.

use daze_proto::{Channel, ChannelId, ChannelsResponse, ErrorCode, PutChannelRequest, Sensitive};

use crate::client::Session;
use crate::{Error, Result, SyncClient};

/// Lead time before channel expiry to renew.
const RENEW_BEFORE_SECONDS: i64 = 24 * 60 * 60;
/// Provisional TTL for a channel before Google confirms its expiration.
const UNCONFIRMED_SECONDS: i64 = 60 * 60;

impl SyncClient {
    /// Webhook callback URL registered with Google Calendar.
    pub fn notice_address(&self) -> String {
        format!("https://{}/v1/google/notifications", self.transport.host())
    }

    /// Returns stable keys of calendars lacking a channel valid for at least another day.
    pub async fn needs_channel(&self, calendars: &[String]) -> Result<Vec<String>> {
        let turn = self.turn.lock().await;
        let session = self.refresh(&turn).await?;
        let until = self.runtime.now() + RENEW_BEFORE_SECONDS;
        let channels = self.channels(&session).await?;
        let ids = session.ids();
        let is_covered = |key: &str| {
            let id = ids.calendar(key);
            channels
                .iter()
                .any(|channel| channel.calendar_id == id && channel.expires_at > until)
        };
        Ok(calendars
            .iter()
            .filter(|key| !is_covered(key))
            .cloned()
            .collect())
    }

    async fn channels(&self, session: &Session) -> Result<Vec<Channel>> {
        let answer: ChannelsResponse = self
            .transport
            .get(&session.identity.device, "/v1/channels")
            .await?;
        Ok(answer.channels)
    }

    /// Registers or updates a watch channel mapping on the server. `id` must be 32 lowercase
    /// hex digits matching the ID sent to Google. Pass `expires_at: None` before Google
    /// confirms the channel. Fails with `Error::Refused(ErrorCode::AlreadyExists)` if another
    /// device already created this channel ID.
    pub async fn register_channel(
        &self,
        id: &str,
        calendar: &str,
        token: &str,
        expires_at: Option<i64>,
    ) -> Result<()> {
        let id: ChannelId = id
            .parse()
            .map_err(|_| Error::Refused(ErrorCode::InvalidRequest))?;
        let turn = self.turn.lock().await;
        let session = self.refresh(&turn).await?;
        let request = PutChannelRequest {
            calendar_id: session.ids().calendar(calendar),
            token: Sensitive(token.to_owned()),
            expires_at: expires_at.unwrap_or(self.runtime.now() + UNCONFIRMED_SECONDS),
        };
        let path = format!("/v1/channels/{id}");
        Ok(self
            .transport
            .tell(&session.identity.device, "PUT", &path, &request)
            .await?)
    }

    /// Removes all server-side watch channels for `calendar` (Google channel stop is separate).
    pub async fn remove_channels(&self, calendar: &str) -> Result<()> {
        let turn = self.turn.lock().await;
        let session = self.refresh(&turn).await?;
        let id = session.ids().calendar(calendar);
        for channel in self.channels(&session).await? {
            if channel.calendar_id == id {
                let path = format!("/v1/channels/{}", channel.id);
                self.transport
                    .delete_if_there(&session.identity.device, &path)
                    .await?;
            }
        }
        Ok(())
    }
}
