//! Google Calendar change notification channels.

use serde::{Deserialize, Serialize};

use crate::{CalendarId, ChannelId, DeviceId, Invalid, Sensitive, UnixSeconds, check};

/// Minimum interval between sync background pushes to an iOS device. Apple recommends no more
/// than two or three background pushes per hour; this leaves headroom for dismissals.
pub const PHONE_NUDGE_INTERVAL_SECONDS: i64 = 30 * 60;

/// `PUT /v1/channels/{channel_id}`: maps a Google notification channel to an opaque calendar ID.
///
/// Because only devices hold Google OAuth credentials, a device creates the channel:
///
/// 1. Check `GET /v1/channels`. If the calendar has an active channel with more than a day
///    remaining, stop—one channel per calendar serves all devices.
/// 2. Generate a random channel ID and token, and register them with this endpoint before
///    calling Google (Google's initial `sync` notification can arrive before its watch API
///    response returns).
/// 3. Call Google's watch API pointing at `/v1/google/notifications` on this server, then
///    re-register with the expiration Google returned.
///
/// Only the device that created a channel may update it; another device using the same ID
/// receives `already_exists`. A device's channels are deleted when the device is removed.
///
/// `calendar_id` is opaque. Changes to the calendar list itself use a separate channel with its
/// own stable key.
///
/// # Receiving notifications: `POST /v1/google/notifications`
///
/// - Read only `X-Goog-Channel-ID`, `X-Goog-Channel-Token`, and `X-Goog-Resource-State`.
///   **`X-Goog-Resource-URI` contains the calendar ID** (often an email address): never read it
///   and never log headers on this endpoint.
/// - Look up the channel and compare the token in constant time. Always respond with `204` so
///   unauthenticated callers cannot probe which channels exist.
/// - Ignore `X-Goog-Resource-State: sync`, which only confirms channel creation.
/// - Otherwise enqueue [`crate::PushBody::Sync`] for the account's Macs immediately, and for
///   its iPhones if more than [`PHONE_NUDGE_INTERVAL_SECONDS`] has elapsed since their last
///   sync push (coalescing calendar IDs until that interval elapses).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutChannelRequest {
    pub calendar_id: CalendarId,
    /// Random secret proving a notification came from Google (up to 256 characters per Google).
    pub token: Sensitive,
    /// Expiration timestamp; the server drops the channel at this time or after 31 days,
    /// whichever is sooner.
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

/// `GET /v1/channels`. Omits channel tokens since no device needs another device's token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelsResponse {
    pub channels: Vec<Channel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    pub calendar_id: CalendarId,
    /// Device that created the channel and the only device able to stop it with Google.
    pub created_by: DeviceId,
    pub expires_at: UnixSeconds,
}
