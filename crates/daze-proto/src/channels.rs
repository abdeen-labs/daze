//! Google's change notices.

use serde::{Deserialize, Serialize};

use crate::{CalendarId, ChannelId, DeviceId, Invalid, Sensitive, UnixSeconds, check};

/// The least time between two nudges to an iPhone. Apple advises against more than two or
/// three background pushes an hour; this leaves some for dismissals.
pub const PHONE_NUDGE_INTERVAL_SECONDS: i64 = 30 * 60;

/// `PUT /v1/channels/{channel_id}`: which calendar a Google notification channel is about.
///
/// Only devices hold the Google login, so a device creates the channel:
///
/// 1. Check `GET /v1/channels`. If the calendar has a channel with more than a day left, stop:
///    one per calendar is enough for all devices.
/// 2. Pick a random channel ID and token, and send this request. It comes before asking
///    Google, whose first notice can arrive before Google's answer does.
/// 3. Ask Google to watch the calendar, with address `/v1/google/notifications` on this
///    server, then send this request again with the expiry Google chose.
///
/// Only the device that made a channel can send this request for it again; for another device
/// the ID is taken (`already_exists`). The channels of a device go when it is removed.
///
/// `calendar_id` is opaque. A change to the list of calendars itself has one too, made from a
/// stable key of its own.
///
/// # Receiving a notice: `POST /v1/google/notifications`
///
/// - Read only `X-Goog-Channel-ID`, `X-Goog-Channel-Token` and `X-Goog-Resource-State`.
///   **`X-Goog-Resource-URI` contains the calendar ID**, often an email address: never read
///   it, and never log this request's headers.
/// - Find the channel and compare the token in constant time. Answer `204` in every case, so
///   that a stranger learns nothing about which channels exist.
/// - Ignore the state `sync`, which only says that the channel works.
/// - Otherwise send [`crate::PushBody::Sync`] to the account's Macs at once, and to its
///   iPhones if they were last sent one over [`PHONE_NUDGE_INTERVAL_SECONDS`] ago. If not,
///   collect the calendars and send them together when that time comes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutChannelRequest {
    pub calendar_id: CalendarId,
    /// Proves that a notice comes from Google. Random; Google allows up to 256 characters.
    pub token: Sensitive,
    /// The server forgets the channel then, or after 31 days if that is sooner.
    pub expires_at: UnixSeconds,
}

impl PutChannelRequest {
    pub fn validate(&self) -> Result<(), Invalid> {
        check(
            (32..=256).contains(&self.token.0.len())
                && self.token.0.bytes().all(|byte| byte.is_ascii_graphic()),
            "token",
            "must be 32 to 256 visible ASCII characters",
        )
    }
}

/// `GET /v1/channels`. Leaves the tokens out: no device needs another's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelsResponse {
    pub channels: Vec<Channel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    pub calendar_id: CalendarId,
    /// The device that made it, the only one that can stop it at Google.
    pub created_by: DeviceId,
    pub expires_at: UnixSeconds,
}
