//! Google's change notices, which reach the devices through the alert server.

use std::sync::Arc;

use daze_core::google::channels::{NewChannel, NoticeServer};
use daze_core::provider::BoxFuture;
use daze_sync::Error;

use crate::driver::Core;
use crate::error::Result;

/// How often to look whether every calendar still has a channel.
const CHECK_SECONDS: i64 = 12 * 60 * 60;

/// The alert server, as the Google source needs it.
struct Notices(Arc<Core>);

impl NoticeServer for Notices {
    fn address(&self) -> String {
        self.0.client.notice_address()
    }

    fn register<'a>(&'a self, channel: &'a NewChannel) -> BoxFuture<'a, daze_core::Result<()>> {
        Box::pin(async move {
            // A Google calendar's ID is its stable key.
            let key = channel.calendar.id.as_str();
            let end = channel.expires_at.map(|end| end.as_second());
            self.0
                .client
                .register_channel(&channel.id, key, &channel.token, end)
                .await
                .map_err(|error| daze_core::Error::Network(error.to_string()))
        })
    }
}

impl Core {
    /// Makes sure that the server hears from Google about every Google calendar on this device.
    /// One that can't be watched is still polled, so that is no failure.
    pub async fn check_channels(self: &Arc<Self>) -> Result<()> {
        let now = self.engine.now().as_second();
        let calendars = self.keys()?.google();
        {
            let checked = self.channels_checked.lock();
            let is_covered = |key: &String| checked.calendars.contains(key);
            if now < checked.at + CHECK_SECONDS && calendars.iter().all(is_covered) {
                return Ok(());
            }
        }
        if !calendars.is_empty() {
            let server = Arc::new(Notices(self.clone()));
            for key in self.client.needs_channel(&calendars).await? {
                let id = key.as_str().into();
                let watched = self.engine.watch_google_calendar(&id, server.clone()).await;
                if watched.is_err() {
                    log::warn!("a Google calendar can't be watched, and is only polled");
                }
            }
        }
        let mut checked = self.channels_checked.lock();
        checked.at = now;
        checked.calendars = calendars;
        Ok(())
    }

    /// For a calendar that is gone from this device: another device that still has it makes its
    /// own channel when it finds none.
    pub async fn drop_channels(&self, key: &str) -> Result<()> {
        match self.client.remove_channels(key).await {
            Err(error) if !error.is_temporary() => {
                log::warn!("a channel couldn't be removed: {error}");
                Ok(())
            }
            result => Ok(result?),
        }
    }
}

#[derive(Default)]
pub(crate) struct Checked {
    /// Unix seconds.
    pub at: i64,
    pub calendars: Vec<String>,
}

impl Checked {
    /// The next round looks again.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// Whether an error ends everything this device could do with the server for now.
pub(crate) fn ends_round(error: &Error) -> bool {
    matches!(
        error,
        Error::Offline
            | Error::Frozen { .. }
            | Error::SecretsUnavailable
            | Error::SecretsFailed
            | Error::NotSetUp
            | Error::NotRecognized
            | Error::DeviceRemoved
            | Error::RemovedFromRoster
            | Error::PairAgain
            | Error::RosterNotTrusted
    )
}
