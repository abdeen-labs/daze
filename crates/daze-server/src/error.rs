//! How a handler fails.

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use daze_proto::{ErrorBody, ErrorCode, ErrorResponse, Invalid};

pub type Result<T, E = ApiError> = std::result::Result<T, E>;

/// Boxed because it travels through every `Result` and is rarely there.
#[derive(Debug)]
pub struct ApiError(Box<ErrorResponse>);

impl ApiError {
    pub fn new(code: ErrorCode, message: &'static str) -> Self {
        Self(Box::new(ErrorResponse::new(code, message)))
    }

    fn with(mut self, change: impl FnOnce(&mut ErrorBody)) -> Self {
        change(&mut self.0.error);
        self
    }

    pub fn invalid(message: &'static str) -> Self {
        Self::new(ErrorCode::InvalidRequest, message)
    }

    pub fn not_found() -> Self {
        Self::new(ErrorCode::NotFound, "there is nothing here")
    }

    /// One answer for a missing header, an unknown device and a wrong signature, so that a
    /// stranger can't find out which devices exist.
    pub fn bad_signature() -> Self {
        Self::new(ErrorCode::BadSignature, "the request is not validly signed")
    }

    pub fn device_removed() -> Self {
        Self::new(
            ErrorCode::DeviceRemoved,
            "this device was removed from its account",
        )
    }

    pub fn clock_skew(server_time: i64) -> Self {
        Self::new(ErrorCode::ClockSkew, "the timestamp is too far off")
            .with(|error| error.server_time = Some(server_time))
    }

    pub fn stale_generation(current: u32) -> Self {
        Self::new(
            ErrorCode::StaleGeneration,
            "the account key has another generation",
        )
        .with(|error| error.generation = Some(current))
    }

    pub fn stale_version(current: u64) -> Self {
        Self::new(ErrorCode::StaleVersion, "the roster has changed")
            .with(|error| error.current = Some(current))
    }

    pub fn stale_revision(current: u64) -> Self {
        Self::new(ErrorCode::StaleRevision, "the alert set has changed")
            .with(|error| error.current = Some(current))
    }

    pub fn rotation_in_progress() -> Self {
        Self::new(
            ErrorCode::RotationInProgress,
            "the account key is being replaced",
        )
        .with(|error| error.retry_after = Some(5))
    }

    pub fn rate_limited(retry_after: u32) -> Self {
        Self::new(ErrorCode::RateLimited, "too many requests")
            .with(|error| error.retry_after = Some(retry_after))
    }

    pub fn unavailable() -> Self {
        Self::new(ErrorCode::Unavailable, "try again in a moment")
            .with(|error| error.retry_after = Some(2))
    }
}

impl From<Invalid> for ApiError {
    fn from(invalid: Invalid) -> Self {
        // The names and problems are the server's own words, never the request's.
        Self(Box::new(ErrorResponse::new(
            ErrorCode::InvalidRequest,
            invalid.to_string(),
        )))
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        // Display and never Debug: Postgres puts the values of the row at fault in the detail,
        // which only Debug prints.
        let transient = match &error {
            sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed => true,
            // Serialization failure, deadlock, lock timeout, statement timeout, shutting down.
            // And a unique constraint: two requests met, and the second to try sees the first.
            sqlx::Error::Database(error) => error.code().is_some_and(|code| {
                matches!(
                    &*code,
                    "40001" | "40P01" | "55P03" | "57014" | "57P01" | "23505"
                )
            }),
            _ => false,
        };
        if transient {
            tracing::warn!(%error, "the database could not serve a request");
            Self::unavailable()
        } else {
            tracing::error!(%error, "a query failed");
            Self::new(ErrorCode::Internal, "something went wrong")
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.error.code.status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let retry_after = self.0.error.retry_after;
        let mut response = (status, Json(self.0)).into_response();
        if let Some(seconds) = retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}
