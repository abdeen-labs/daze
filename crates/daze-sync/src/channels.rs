//! Google's change notices, which the server receives for all of an account's devices.
//!
//! Google calls the server, which knows a calendar only by an opaque ID and tells the devices
//! to look. These calls keep the server's list of which channel is for which calendar; asking
//! Google for a channel is up to the Google source, through `daze_core`'s `NoticeServer`.
//!
//! 1. Ask [`SyncClient::needs_channel`]. One channel per calendar is enough for all devices.
//! 2. [`SyncClient::register_channel`] without an end, before asking Google, because its first
//!    notice can come before its answer.
//! 3. [`SyncClient::register_channel`] again, with the end Google chose.
//!
//! Ask again now and then, and after [`crate::SyncReport::key_changed`]. The channels of a
//! device go when it is removed, and after a removal calendars have new opaque IDs, so that the
//! earlier channels are for none. The server forgets every channel after 31 days at most.

use daze_proto::{Channel, ChannelId, ChannelsResponse, ErrorCode, PutChannelRequest, Sensitive};

use crate::client::Session;
use crate::{Error, Result, SyncClient};

/// A channel is replaced this long before its end.
const RENEW_BEFORE_SECONDS: i64 = 24 * 60 * 60;
/// How long a channel counts that Google hasn't confirmed. If it never does, the calendar soon
/// needs one again.
const UNCONFIRMED_SECONDS: i64 = 60 * 60;

impl SyncClient {
    /// Where Google has to send its notices.
    pub fn notice_address(&self) -> String {
        format!("https://{}/v1/google/notifications", self.transport.host())
    }

    /// Which of these calendars, given by their stable keys, have no channel that lasts at
    /// least another day.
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

    /// Tells the server which calendar a channel is for. `id` must be 32 lowercase hexadecimal
    /// digits, and Google must be given the same text: the server looks for exactly that.
    /// `expires_at` is `None` until Google has said it.
    ///
    /// [`Error::Refused`] with [`ErrorCode::AlreadyExists`] means that another device made this
    /// channel.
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

    /// Makes the server ignore a calendar's channels, whoever made them. Do this when the user
    /// disconnects the calendar; Google is told separately.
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
