//! Google Calendar push notification webhook.
//!
//! `X-Goog-Resource-URI` contains the calendar ID (often an email address). [`strip_headers`]
//! runs as the outermost server layer and removes it along with all unneeded `X-Goog-*`
//! headers before any other code inspects the request.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use daze_proto::{AccountId, CalendarId, ChannelId};
use subtle::ConstantTimeEq;

use super::DONE;
use super::channels::token_hash;
use crate::App;
use crate::limits::ClientAddress;
use crate::store::{SyncNews, queue_sync};

const CHANNEL_ID: &str = "x-goog-channel-id";
const CHANNEL_TOKEN: &str = "x-goog-channel-token";
const RESOURCE_STATE: &str = "x-goog-resource-state";

pub async fn strip_headers(mut request: Request, next: Next) -> Response {
    let headers = request.headers_mut();
    let unneeded: Vec<HeaderName> = headers
        .keys()
        .filter(|name| {
            name.as_str().starts_with("x-goog-")
                && ![CHANNEL_ID, CHANNEL_TOKEN, RESOURCE_STATE].contains(&name.as_str())
        })
        .cloned()
        .collect();
    for name in unneeded {
        headers.remove(name);
    }
    next.run(request).await
}

/// Always returns `204` regardless of whether the channel exists, the token matches, the
/// caller is rate-limited, or the database fails, preventing channel enumeration. Clients also
/// poll periodically, so a dropped notification only adds latency.
pub async fn notice(State(app): State<App>, request: Request) -> StatusCode {
    let address = request
        .extensions()
        .get()
        .copied()
        .unwrap_or(ClientAddress::UNKNOWN);
    if app.limiter().google(address, app.now()).is_err() {
        tracing::warn!("too many notices from one address");
        return DONE;
    }
    match handle(&app, request.headers()).await {
        Ok(outcome) => tracing::info!(outcome, "a notice from Google"),
        Err(error) => tracing::warn!(%error, "a notice from Google was lost"),
    }
    DONE
}

async fn handle(app: &App, headers: &HeaderMap) -> Result<&'static str, sqlx::Error> {
    let text = |name| headers.get(name)?.to_str().ok();
    let (Some(channel), Some(token), Some(state)) = (
        text(CHANNEL_ID).and_then(|id| id.parse::<ChannelId>().ok()),
        text(CHANNEL_TOKEN),
        text(RESOURCE_STATE),
    ) else {
        return Ok("incomplete");
    };
    let now = app.now();
    let row: Option<([u8; 16], [u8; 16], [u8; 32])> = sqlx::query_as(
        "SELECT account_id, calendar_id, token_hash FROM channels
         WHERE channel_id = $1 AND expires_at > $2",
    )
    .bind(channel.0)
    .bind(now)
    .fetch_optional(app.pool())
    .await?;
    // Perform constant-time comparison even when no channel matched to equalize timing.
    let expected = row.map_or([0; 32], |(_, _, hash)| hash);
    let matches: bool = token_hash(token.as_bytes()).ct_eq(&expected).into();
    let Some((account, calendar, _)) = row.filter(|_| matches) else {
        return Ok("unknown channel");
    };
    // Google's way of saying that the channel works.
    if state == "sync" {
        return Ok("channel opened");
    }
    let mut connection = app.pool().acquire().await?;
    queue_sync(
        &mut connection,
        AccountId(account),
        SyncNews {
            calendars: &[CalendarId(calendar)],
            google: true,
            urgent: false,
            except: None,
        },
        now,
    )
    .await?;
    Ok("passed on")
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use axum::middleware::from_fn;
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn only_three_of_googles_headers_reach_any_other_code() {
        async fn names(headers: HeaderMap) -> String {
            let mut names: Vec<_> = headers.keys().map(HeaderName::as_str).collect();
            names.sort_unstable();
            names.join(" ")
        }
        let router = Router::new()
            .route("/", get(names))
            .layer(from_fn(strip_headers));
        let request = Request::get("/")
            .header("X-Goog-Channel-ID", "1")
            .header("X-Goog-Channel-Token", "2")
            .header("X-Goog-Resource-State", "3")
            .header("X-Goog-Resource-URI", "me@example.test")
            .header("X-Goog-Resource-URI", "again@example.test")
            .header("X-Goog-Resource-ID", "4")
            .header("X-Goog-Something-New", "5")
            .header("Accept", "6")
            .body(Body::empty())
            .unwrap();
        let response = router.oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 1000).await;
        assert_eq!(
            body.unwrap(),
            "accept x-goog-channel-id x-goog-channel-token x-goog-resource-state"
        );
    }
}
