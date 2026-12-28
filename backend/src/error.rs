use axum::{
    Json,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::library::LibError;

/// API errors carry a stable machine-readable `code`; the frontend translates it.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{1}")]
    Code(StatusCode, &'static str),
    /// rate limited; seconds until the next attempt is allowed
    #[error("too many attempts")]
    TooManyRequests(u64),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

pub type AppResult<T> = Result<T, AppError>;

pub fn bad(code: &'static str) -> AppError {
    AppError::Code(StatusCode::BAD_REQUEST, code)
}
pub fn unauthorized(code: &'static str) -> AppError {
    AppError::Code(StatusCode::UNAUTHORIZED, code)
}
pub fn conflict(code: &'static str) -> AppError {
    AppError::Code(StatusCode::CONFLICT, code)
}
pub fn not_found() -> AppError {
    AppError::Code(StatusCode::NOT_FOUND, "not_found")
}
pub fn forbidden() -> AppError {
    AppError::Code(StatusCode::FORBIDDEN, "forbidden")
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        match &e {
            sqlx::Error::RowNotFound => not_found(),
            sqlx::Error::Database(db) if db.is_unique_violation() => conflict("already_exists"),
            _ => AppError::Internal(e.into()),
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::StorageFull => AppError::Code(StatusCode::PAYLOAD_TOO_LARGE, "storage_full"),
            _ => LibError::from(e).into(),
        }
    }
}

impl From<LibError> for AppError {
    fn from(e: LibError) -> Self {
        match e {
            LibError::NotFound => not_found(),
            LibError::Exists => conflict("already_exists"),
            LibError::BadName => bad("bad_name"),
            LibError::Private => bad("private_folder"),
            LibError::Locked => conflict("locked"),
            LibError::ViewOnly => conflict("view_only"),
            LibError::NotMounted => AppError::Code(StatusCode::SERVICE_UNAVAILABLE, "not_mounted"),
            LibError::Io(e) if e.kind() == std::io::ErrorKind::StorageFull => {
                AppError::Code(StatusCode::PAYLOAD_TOO_LARGE, "storage_full")
            }
            LibError::Io(e) => AppError::Internal(e.into()),
            LibError::Db(e) => e.into(),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match self {
            AppError::Code(status, code) => (status, Json(json!({ "error": code }))).into_response(),
            AppError::TooManyRequests(secs) => (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, secs.to_string())],
                Json(json!({ "error": "too_many_attempts" })),
            )
                .into_response(),
            AppError::Internal(e) => {
                tracing::error!(error = ?e, "internal error");
                (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "internal" }))).into_response()
            }
        }
    }
}
