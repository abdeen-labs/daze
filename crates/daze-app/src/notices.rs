//! Google Calendar push watch channels relayed through the sync server.

use std::sync::Arc;

use daze_core::google::channels::{NewChannel, NoticeServer};
use daze_core::provider::BoxFuture;
use daze_sync::Error;

use crate::driver::Core;
use crate::error::Result;

/// Interval between channel health checks.
const CHECK_SECONDS: i64 = 12 * 60 * 60;

/// Adapts [`Core`] to `daze_core`'s `NoticeServer` trait.
struct Notices(Arc<Core>);

impl NoticeServer for Notices {
    fn address(&self) -> String {
        self.0.client.notice_address()
    }

    fn register<'a>(&'a self, channel: &'a NewChannel) -> BoxFuture<'a, daze_core::Result<()>> {
        Box::pin(async move {
            // Google calendar IDs are stable keys.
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
    /// Ensures each local Google calendar has an active watch channel on the sync server.
    /// Individual watch failures are non-fatal because calendars remain polled.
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
                    log::warn!(
                        "failed to register Google calendar watch channel; falling back to polling"
                    );
                }
            }
        }
        let mut checked = self.channels_checked.lock();
        checked.at = now;
        checked.calendars = calendars;
        Ok(())
    }

    /// Removes watch channels for a calendar removed from this device; any other device
    /// still holding the calendar will re-register on its next check.
    pub async fn drop_channels(&self, key: &str) -> Result<()> {
        match self.client.remove_channels(key).await {
            Err(error) if !error.is_temporary() => {
                log::warn!("failed to remove watch channel: {error}");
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
    /// Forces a fresh channel check on the next sync round.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// Returns true if `error` should abort the rest of the current sync round.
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
