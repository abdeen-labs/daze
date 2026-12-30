//! The HTTP API of `daze_proto`, one module per part of it.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{ConnectInfo, FromRequestParts, MatchedPath, Path, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};

use crate::App;
use crate::error::{ApiError, Result};
use crate::limits::ClientAddress;

mod accounts;
mod alert_sets;
mod channels;
mod google;
pub(crate) mod pairing;
mod records;
mod rotations;

/// Enough for the largest upload over a slow phone connection.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

const DONE: StatusCode = StatusCode::NO_CONTENT;

/// The whole HTTP side. Serve it with `into_make_service_with_connect_info::<SocketAddr>()`, or
/// all clients whose address no proxy names share one rate limit.
pub fn router(app: App) -> Router {
    let api = Router::new()
        .route("/v1/accounts", post(accounts::create))
        .route(
            "/v1/account",
            get(accounts::account).delete(accounts::delete_account),
        )
        .route("/v1/devices", get(accounts::devices))
        .route("/v1/devices/{device_id}", delete(accounts::remove_device))
        .route(
            "/v1/devices/me/push-token",
            put(accounts::register_push).delete(accounts::unregister_push),
        )
        .route("/v1/devices/me/key", get(accounts::rotated_key))
        .route("/v1/recovery", put(accounts::replace_recovery))
        .route("/v1/recovery/login", post(accounts::recovery_login))
        .route("/v1/pairing", post(pairing::open))
        .route(
            "/v1/pairing/{session_id}",
            get(pairing::status).delete(pairing::cancel),
        )
        .route("/v1/pairing/{session_id}/claim", post(pairing::claim))
        .route("/v1/pairing/{session_id}/approve", post(pairing::approve))
        .route("/v1/records", post(records::put))
        .route("/v1/records/{record_id}", get(records::get))
        .route("/v1/changes", get(records::changes))
        .route("/v1/alert-sets", get(alert_sets::list))
        .route(
            "/v1/alert-sets/{calendar_id}",
            get(alert_sets::get).post(alert_sets::publish),
        )
        .route("/v1/dismissals", post(alert_sets::dismiss))
        .route("/v1/channels", get(channels::list))
        .route(
            "/v1/channels/{channel_id}",
            put(channels::put).delete(channels::delete),
        )
        .route("/v1/rotations", post(rotations::start))
        .route("/v1/rotations/{rotation_id}", delete(rotations::abandon))
        .route(
            "/v1/rotations/{rotation_id}/records",
            post(rotations::stage_records),
        )
        .route(
            "/v1/rotations/{rotation_id}/alerts",
            post(rotations::stage_alerts),
        )
        .route(
            "/v1/rotations/{rotation_id}/commit",
            post(rotations::commit),
        )
        .fallback(nothing_here)
        .method_not_allowed_fallback(nothing_here)
        .layer(from_fn_with_state(app.clone(), limit_address));
    Router::new()
        .route("/health", get(health))
        .route("/v1/google/notifications", post(google::notice))
        .method_not_allowed_fallback(nothing_here)
        .merge(api)
        .layer(from_fn(time_out))
        .layer(from_fn_with_state(app.clone(), note_address))
        .layer(from_fn(log))
        // Outermost, so that nothing else ever has Google's calendar ID.
        .layer(from_fn(google::strip_headers))
        .with_state(app)
}

async fn nothing_here() -> ApiError {
    ApiError::not_found()
}

/// Whether this instance can do its work, which takes the database.
async fn health(State(app): State<App>) -> StatusCode {
    let check = sqlx::query("SELECT 1").execute(app.pool());
    match tokio::time::timeout(Duration::from_secs(3), check).await {
        Ok(Ok(_)) => StatusCode::OK,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn log(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    // The pattern, because IDs are in the path itself.
    let route = request.extensions().get::<MatchedPath>().cloned();
    let response = next.run(request).await;
    let route = route.as_ref().map_or("none", MatchedPath::as_str);
    let status = response.status().as_u16();
    let millis = started.elapsed().as_millis() as u64;
    if route == "/health" && response.status().is_success() {
        tracing::debug!(%method, route, status, millis, "request");
    } else {
        tracing::info!(%method, route, status, millis, "request");
    }
    response
}

async fn time_out(request: Request, next: Next) -> Response {
    match tokio::time::timeout(REQUEST_TIMEOUT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => ApiError::unavailable().into_response(),
    }
}

/// Finds out where a request comes from, for the rate limits only.
async fn note_address(State(app): State<App>, mut request: Request, next: Next) -> Response {
    let header = app.config().client_address_header.as_ref();
    let address = header
        .and_then(|name| address_from_proxy(request.headers(), name))
        .or_else(|| {
            let ConnectInfo(peer) = request.extensions().get::<ConnectInfo<SocketAddr>>()?;
            Some(peer.ip())
        })
        .map_or(ClientAddress::UNKNOWN, ClientAddress::from);
    request.extensions_mut().insert(address);
    next.run(request).await
}

/// What the proxy itself wrote: the last value of the last such header. A client can send the
/// header too. A proxy that replaces it leaves one value, and one that adds to it, on the same
/// line or a new one, puts its own at the end. Everything before that is the client's word.
///
/// If the end isn't an address, the proxy isn't doing what it should, and the values before it
/// are no better.
fn address_from_proxy(headers: &HeaderMap, name: &HeaderName) -> Option<IpAddr> {
    let last = headers.get_all(name).iter().next_back()?.to_str().ok()?;
    last.rsplit(',').next()?.trim().parse().ok()
}

async fn limit_address(State(app): State<App>, request: Request, next: Next) -> Result<Response> {
    let address = request
        .extensions()
        .get()
        .copied()
        .unwrap_or(ClientAddress::UNKNOWN);
    app.limiter().address(address, app.now())?;
    Ok(next.run(request).await)
}

/// An ID in a path.
pub(crate) struct PathId<T>(pub T);

impl<T: std::str::FromStr, S: Send + Sync> FromRequestParts<S> for PathId<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self> {
        Path::<String>::from_request_parts(parts, state)
            .await
            .ok()
            .and_then(|Path(text)| text.parse().ok())
            .map(Self)
            .ok_or_else(|| ApiError::invalid("the ID in the path is not valid"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(values: &[&'static str]) -> Option<IpAddr> {
        let name = HeaderName::from_static("x-real-ip");
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(&name, value.parse().unwrap());
        }
        address_from_proxy(&headers, &name)
    }

    #[test]
    fn only_the_address_that_the_proxy_added_counts() {
        let proxys = "192.0.2.7".parse().ok();
        assert_eq!(address(&["192.0.2.7"]), proxys);
        assert_eq!(address(&["198.51.100.1", "192.0.2.7"]), proxys);
        assert_eq!(address(&["198.51.100.1, 192.0.2.7"]), proxys);
        assert_eq!(
            address(&["198.51.100.1, 203.0.113.9", "10.0.0.1,192.0.2.7 "]),
            proxys
        );
    }

    #[test]
    fn a_malformed_end_is_not_made_up_for_by_what_the_client_sent() {
        for end in ["", "unknown", "192.0.2.7:443", "198.51.100.1,"] {
            assert_eq!(address(&["198.51.100.1", end]), None);
        }
        assert_eq!(address(&[]), None);
    }
}
