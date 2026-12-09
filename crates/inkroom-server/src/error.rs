//! RFC 9457 `application/problem+json` error handling and fallback responses.
//!
//! See `docs/API_SPEC.md` and `docs/SECURITY.md` (S-05).

use std::any::Any;
use std::borrow::Cow;

use axum::{
    Json,
    body::Body,
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use thiserror::Error;
use tower_http::request_id::RequestId;

use crate::telemetry::X_REQUEST_ID;

const PROBLEM_JSON_CONTENT_TYPE: &str = "application/problem+json";

/// Canonical error codes defined in `docs/API_SPEC.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// Missing or invalid authentication credentials (`401`).
    Unauthenticated,
    /// Caller lacks permission for the operation (`403`).
    Forbidden,
    /// Resource or route does not exist (`404`).
    NotFound,
    /// HTTP method is not allowed for the route (`405`).
    MethodNotAllowed,
    /// Request failed schema or domain validation (`422`).
    ValidationFailed,
    /// State conflict (`409`).
    Conflict,
    /// Plan quota reached (`402`).
    PlanLimitReached,
    /// Request body exceeded maximum size (`413`).
    PayloadTooLarge,
    /// Request exceeded server timeout (`408`).
    RequestTimeout,
    /// Caller exceeded rate limit (`429`).
    RateLimited,
    /// Server or dependency temporarily unavailable (`503`).
    Busy,
    /// Unexpected internal error (`500`).
    Internal,
}

impl ErrorCode {
    /// Machine-readable error code string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unauthenticated => "unauthenticated",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::MethodNotAllowed => "method_not_allowed",
            Self::ValidationFailed => "validation_failed",
            Self::Conflict => "conflict",
            Self::PlanLimitReached => "plan_limit_reached",
            Self::PayloadTooLarge => "payload_too_large",
            Self::RequestTimeout => "request_timeout",
            Self::RateLimited => "rate_limited",
            Self::Busy => "busy",
            Self::Internal => "internal",
        }
    }

    /// HTTP status code associated with this error code.
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Unauthenticated => StatusCode::UNAUTHORIZED,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
            Self::ValidationFailed => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Conflict => StatusCode::CONFLICT,
            Self::PlanLimitReached => StatusCode::PAYMENT_REQUIRED,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::RequestTimeout => StatusCode::REQUEST_TIMEOUT,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::Busy => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// Human-readable HTTP error title.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Unauthenticated => "Unauthenticated",
            Self::Forbidden => "Forbidden",
            Self::NotFound => "Not Found",
            Self::MethodNotAllowed => "Method Not Allowed",
            Self::ValidationFailed => "Validation Failed",
            Self::Conflict => "Conflict",
            Self::PlanLimitReached => "Plan Limit Reached",
            Self::PayloadTooLarge => "Payload Too Large",
            Self::RequestTimeout => "Request Timeout",
            Self::RateLimited => "Rate Limited",
            Self::Busy => "Service Unavailable",
            Self::Internal => "Internal Server Error",
        }
    }

    /// Problem type URI (`https://inkroom.dev/errors/<code>`).
    pub fn type_uri(self) -> String {
        format!("https://inkroom.dev/errors/{}", self.as_str())
    }
}

/// RFC 9457 `application/problem+json` response body.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProblemDetails {
    /// URI identifying the error type.
    #[serde(rename = "type")]
    pub kind: String,
    /// Short human-readable summary.
    pub title: &'static str,
    /// HTTP status code.
    pub status: u16,
    /// Inkroom machine-readable error code.
    pub code: &'static str,
    /// Safe detail message (never exposes internals).
    pub detail: String,
    /// Correlation request ID.
    pub request_id: String,
}

/// Marker extension stored on responses whose `ProblemDetails` should be finalized
/// with the active `X-Request-Id` before leaving the middleware stack.
#[derive(Debug, Clone)]
struct PendingProblem {
    code: ErrorCode,
    detail: Cow<'static, str>,
}

/// Application error mapped to RFC 9457 `application/problem+json`.
#[derive(Debug, Error)]
pub enum AppError {
    /// Client-facing error with explicit [`ErrorCode`] and safe detail text.
    #[error("{code:?}: {detail}")]
    Client {
        /// Machine-readable error code.
        code: ErrorCode,
        /// Safe detail message.
        detail: Cow<'static, str>,
    },

    /// Rate limit exceeded (`429 rate_limited`) with `Retry-After` seconds.
    #[error("RateLimited({retry_after_secs}s): {detail}")]
    RateLimited {
        /// Seconds until caller should retry.
        retry_after_secs: u64,
        /// Safe detail message.
        detail: Cow<'static, str>,
    },

    /// Server busy (`503 busy`) with `Retry-After` seconds.
    #[error("Busy({retry_after_secs}s): {detail}")]
    Busy {
        /// Seconds until caller should retry.
        retry_after_secs: u64,
        /// Safe detail message.
        detail: Cow<'static, str>,
    },

    /// Unexpected internal error; logged server-side and redacted from clients (S-05).
    #[error("internal server error")]
    Internal(#[from] anyhow::Error),
}

impl AppError {
    /// Construct a client-facing error with an explicit code and safe detail message.
    pub fn new(code: ErrorCode, detail: impl Into<Cow<'static, str>>) -> Self {
        Self::Client {
            code,
            detail: detail.into(),
        }
    }

    /// Construct a `404 not_found` error.
    pub fn not_found(detail: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorCode::NotFound, detail)
    }

    /// Construct a `405 method_not_allowed` error.
    pub fn method_not_allowed(detail: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorCode::MethodNotAllowed, detail)
    }

    /// Construct a `429 rate_limited` error with a `Retry-After` header value in seconds.
    pub fn rate_limited(retry_after_secs: u64, detail: impl Into<Cow<'static, str>>) -> Self {
        Self::RateLimited {
            retry_after_secs: retry_after_secs.max(1),
            detail: detail.into(),
        }
    }

    /// Construct a `503 busy` error with a `Retry-After` header value in seconds.
    pub fn busy(retry_after_secs: u64, detail: impl Into<Cow<'static, str>>) -> Self {
        Self::Busy {
            retry_after_secs: retry_after_secs.max(1),
            detail: detail.into(),
        }
    }

    fn into_pending(self) -> (PendingProblem, Option<u64>) {
        match self {
            Self::Client { code, detail } => (PendingProblem { code, detail }, None),
            Self::RateLimited {
                retry_after_secs,
                detail,
            } => (
                PendingProblem {
                    code: ErrorCode::RateLimited,
                    detail,
                },
                Some(retry_after_secs),
            ),
            Self::Busy {
                retry_after_secs,
                detail,
            } => (
                PendingProblem {
                    code: ErrorCode::Busy,
                    detail,
                },
                Some(retry_after_secs),
            ),
            Self::Internal(err) => {
                tracing::error!(error = %err, "internal server error");
                (
                    PendingProblem {
                        code: ErrorCode::Internal,
                        detail: Cow::Borrowed("An internal error occurred."),
                    },
                    None,
                )
            }
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (pending, retry_after_secs) = self.into_pending();
        let mut res = build_problem_response(pending.code, pending.detail, "unknown");
        if let Some(secs) = retry_after_secs
            && let Ok(val) = HeaderValue::from_str(&secs.to_string())
        {
            res.headers_mut().insert(header::RETRY_AFTER, val);
        }
        res
    }
}

fn build_problem_response(
    code: ErrorCode,
    detail: Cow<'static, str>,
    request_id: &str,
) -> Response {
    let status = code.status();
    let payload = ProblemDetails {
        kind: code.type_uri(),
        title: code.title(),
        status: status.as_u16(),
        code: code.as_str(),
        detail: detail.to_string(),
        request_id: request_id.to_owned(),
    };
    let mut res = (status, Json(payload)).into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(PROBLEM_JSON_CONTENT_TYPE),
    );
    res.extensions_mut().insert(PendingProblem { code, detail });
    res
}

/// Fallback handler for unmatched routes (`404 not_found`).
pub async fn fallback_404() -> AppError {
    AppError::not_found("The requested endpoint does not exist.")
}

/// Fallback handler for unsupported HTTP methods (`405 method_not_allowed`).
pub async fn fallback_405() -> AppError {
    AppError::method_not_allowed("HTTP method not allowed for this endpoint.")
}

/// Panic handler for `tower_http::catch_panic::CatchPanicLayer`.
///
/// Logs the panic details safely server-side and returns a generic RFC 9457 `500`
/// `problem+json` response without leaking panic messages or stack traces (S-05).
#[expect(clippy::needless_pass_by_value)]
pub fn handle_panic(err: Box<dyn Any + Send + 'static>) -> Response {
    let reason = if let Some(s) = err.downcast_ref::<&str>() {
        *s
    } else if let Some(s) = err.downcast_ref::<String>() {
        s.as_str()
    } else {
        "unknown panic payload"
    };
    tracing::error!(panic = reason, "handler panicked");
    build_problem_response(
        ErrorCode::Internal,
        Cow::Borrowed("An internal error occurred."),
        "unknown",
    )
}

/// Middleware that ensures all error responses (including `413` from body limit,
/// `408` from timeout, panics, and `AppError`) are formatted as RFC 9457
/// `application/problem+json` with the active `requestId`.
pub async fn normalize_problem_responses(req: Request, next: Next) -> Response {
    let request_id = req
        .extensions()
        .get::<RequestId>()
        .and_then(|id| id.header_value().to_str().ok())
        .map(ToOwned::to_owned);

    let mut res = next.run(req).await;
    let resolved_id = request_id
        .or_else(|| {
            res.headers()
                .get(&X_REQUEST_ID)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| "unknown".to_owned());

    if let Some(pending) = res.extensions_mut().remove::<PendingProblem>() {
        let mut rebuilt = build_problem_response(pending.code, pending.detail, &resolved_id);
        preserve_response_headers(&res, &mut rebuilt);
        return rebuilt;
    }

    let mapped = match res.status() {
        StatusCode::PAYLOAD_TOO_LARGE => Some((
            ErrorCode::PayloadTooLarge,
            Cow::Borrowed("Request body exceeds the maximum allowed size."),
        )),
        StatusCode::REQUEST_TIMEOUT => Some((
            ErrorCode::RequestTimeout,
            Cow::Borrowed("Request timed out."),
        )),
        StatusCode::METHOD_NOT_ALLOWED => Some((
            ErrorCode::MethodNotAllowed,
            Cow::Borrowed("HTTP method not allowed for this endpoint."),
        )),
        StatusCode::NOT_FOUND
            if res
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                != Some(PROBLEM_JSON_CONTENT_TYPE) =>
        {
            Some((
                ErrorCode::NotFound,
                Cow::Borrowed("The requested endpoint does not exist."),
            ))
        }
        _ => None,
    };

    if let Some((code, detail)) = mapped {
        let mut rebuilt = build_problem_response(code, detail, &resolved_id);
        preserve_response_headers(&res, &mut rebuilt);
        return rebuilt;
    }

    res
}

fn preserve_response_headers(src: &Response<Body>, dst: &mut Response<Body>) {
    for (name, value) in src.headers() {
        if name != header::CONTENT_TYPE
            && name != header::CONTENT_LENGTH
            && name != header::CONTENT_ENCODING
            && name != header::TRANSFER_ENCODING
        {
            dst.headers_mut().insert(name.clone(), value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    #[tokio::test]
    async fn internal_error_never_leaks_source_detail_to_client() {
        let err = AppError::Internal(anyhow::anyhow!(
            "sqlx error: password authentication failed for secret_db_pw"
        ));
        let res = err.into_response();
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap(),
            PROBLEM_JSON_CONTENT_TYPE
        );

        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["type"], "https://inkroom.dev/errors/internal");
        assert_eq!(body["code"], "internal");
        assert_eq!(body["status"], 500);
        let text = serde_json::to_string(&body).unwrap();
        assert!(!text.contains("sqlx"));
        assert!(!text.contains("secret_db_pw"));
    }

    #[tokio::test]
    async fn panic_handler_returns_problem_json_without_panic_payload() {
        let payload: Box<dyn Any + Send> = Box::new("internal panic secret_value".to_owned());
        let res = handle_panic(payload);
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.contains("\"code\":\"internal\""));
        assert!(!text.contains("secret_value"));
    }

    #[tokio::test]
    async fn normalize_problem_responses_strips_stale_content_encoding_from_compressed_errors() {
        use axum::{Router, middleware, routing::get};
        use tower::ServiceExt;
        use tower_http::compression::CompressionLayer;

        async fn fail_handler() -> AppError {
            AppError::new(
                ErrorCode::PlanLimitReached,
                "You've reached the 3-board limit on the Free plan.",
            )
        }

        let app = Router::new()
            .route("/fail", get(fail_handler))
            .layer(CompressionLayer::new())
            .layer(middleware::from_fn(normalize_problem_responses));

        let req = axum::http::Request::builder()
            .uri("/fail")
            .header(header::ACCEPT_ENCODING, "gzip")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::PAYMENT_REQUIRED);
        assert!(
            res.headers().get(header::CONTENT_ENCODING).is_none(),
            "rebuilt uncompressed problem+json must not retain stale Content-Encoding"
        );
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["code"], "plan_limit_reached");
    }
}
