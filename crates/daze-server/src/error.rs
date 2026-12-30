//! HTTP API error responses.

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use daze_proto::{ErrorBody, ErrorCode, ErrorResponse, Invalid};

pub type Result<T, E = ApiError> = std::result::Result<T, E>;

/// Boxed to keep `Result<T, ApiError>` small on the happy path.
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
        Self::new(ErrorCode::NotFound, "not found")
    }

    /// Unified error for missing headers, unknown devices, and invalid signatures so
    /// unauthenticated callers cannot probe which devices exist.
    pub fn bad_signature() -> Self {
        Self::new(ErrorCode::BadSignature, "invalid request signature")
    }

    pub fn device_removed() -> Self {
        Self::new(
            ErrorCode::DeviceRemoved,
            "this device was removed from its account",
        )
    }

    pub fn clock_skew(server_time: i64) -> Self {
        Self::new(ErrorCode::ClockSkew, "request timestamp out of range")
            .with(|error| error.server_time = Some(server_time))
    }

    pub fn stale_generation(current: u32) -> Self {
        Self::new(ErrorCode::StaleGeneration, "stale key generation")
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
            "account key rotation in progress",
        )
        .with(|error| error.retry_after = Some(5))
    }

    pub fn rate_limited(retry_after: u32) -> Self {
        Self::new(ErrorCode::RateLimited, "too many requests")
            .with(|error| error.retry_after = Some(retry_after))
    }

    pub fn unavailable() -> Self {
        Self::new(ErrorCode::Unavailable, "try again later")
            .with(|error| error.retry_after = Some(2))
    }
}

impl From<Invalid> for ApiError {
    fn from(invalid: Invalid) -> Self {
        // Static validation field names and messages never echo request values.
        Self(Box::new(ErrorResponse::new(
            ErrorCode::InvalidRequest,
            invalid.to_string(),
        )))
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        // Log Display rather than Debug: Postgres includes row values in error detail, which
        // Debug prints.
        let transient = match &error {
            sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed => true,
            // Serialization failure, deadlock, lock timeout, statement timeout, shutdown, or
            // unique constraint race between concurrent requests.
            sqlx::Error::Database(error) => error.code().is_some_and(|code| {
                matches!(
                    &*code,
                    "40001" | "40P01" | "55P03" | "57014" | "57P01" | "23505"
                )
            }),
            _ => false,
        };
        if transient {
            tracing::warn!(%error, "transient database error");
            Self::unavailable()
        } else {
            tracing::error!(%error, "database query failed");
            Self::new(ErrorCode::Internal, "internal server error")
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
