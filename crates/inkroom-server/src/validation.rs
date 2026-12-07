//! Strict request extractors and input/store-error validation mappers (`S-13`).

use std::str::FromStr;

use axum::{
    Json,
    extract::{FromRequest, Request, rejection::JsonRejection},
};
use inkroom_store::StoreError;
use serde::de::DeserializeOwned;

use crate::error::{AppError, ErrorCode};

/// JSON body extractor that converts malformed JSON, wrong field types, and unknown fields
/// (`#[serde(deny_unknown_fields)]`) into RFC 9457 `422 validation_failed` responses.
#[derive(Debug, Clone, Copy)]
pub struct ValidatedJson<T>(pub T);

impl<S, T> FromRequest<S> for ValidatedJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(map_json_rejection(&rejection)),
        }
    }
}

fn map_json_rejection(rejection: &JsonRejection) -> AppError {
    let detail = match rejection {
        JsonRejection::JsonDataError(_) => {
            "Request JSON failed schema validation or contained unexpected fields."
        }
        JsonRejection::JsonSyntaxError(_) => "Request body contains malformed JSON.",
        JsonRejection::MissingJsonContentType(_) => "Content-Type header must be application/json.",
        JsonRejection::BytesRejection(_) => "Failed to read request body.",
        _ => "Invalid JSON request body.",
    };
    AppError::new(ErrorCode::ValidationFailed, detail)
}

/// Parse a strongly-typed UUID identifier from a path segment, returning `422 validation_failed`
/// if malformed (`S-13`).
pub fn parse_id<T: FromStr>(raw: &str, field: &'static str) -> Result<T, AppError> {
    raw.parse::<T>().map_err(|_| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("Invalid {field} UUID identifier."),
        )
    })
}

/// Map a [`StoreError`] returned from repository validation or constraint enforcement
/// into an appropriate RFC 9457 [`AppError`].
pub fn map_store_error(err: StoreError) -> AppError {
    match err {
        StoreError::Title(title_err) => {
            AppError::new(ErrorCode::ValidationFailed, title_err.to_string())
        }
        StoreError::InvalidInput { field, reason } => AppError::new(
            ErrorCode::ValidationFailed,
            format!("Invalid {field}: {reason}."),
        ),
        StoreError::PlanLimitReached => AppError::new(
            ErrorCode::PlanLimitReached,
            "Plan quota limit reached for this resource.",
        ),
        StoreError::NotFound => AppError::not_found("Requested resource was not found."),
        StoreError::Conflict(msg) => AppError::new(ErrorCode::Conflict, msg),
        other => AppError::Internal(other.into()),
    }
}
