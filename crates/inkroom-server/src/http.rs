//! HTTP router, operational/static endpoints, and security middleware layers.

use std::time::Instant;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, MatchedPath, Request},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use inkroom_core::plans::{PlanLimits, all_plans};
use serde::Serialize;
use tower::ServiceBuilder;
use tower_http::{
    catch_panic::CatchPanicLayer,
    compression::CompressionLayer,
    cors::{AllowOrigin, CorsLayer},
    limit::RequestBodyLimitLayer,
    request_id::{PropagateRequestIdLayer, RequestId, SetRequestIdLayer},
    sensitive_headers::{SetSensitiveRequestHeadersLayer, SetSensitiveResponseHeadersLayer},
    set_header::SetResponseHeaderLayer,
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

use crate::{
    config::Config,
    error::{fallback_404, fallback_405, handle_panic, normalize_problem_responses},
    telemetry::{SafeMakeRequestId, X_REQUEST_ID, redact_uri, sensitive_header_list},
};

/// Response body for `/healthz` and `/readyz`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    /// Service status string (`"ok"`).
    pub status: &'static str,
}

/// Response body for `GET /api/v1/plans`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlansResponse {
    /// Static plan definitions from `inkroom-core`.
    pub plans: Vec<PlanLimits>,
}

/// Build the main HTTP application router with all security and observability layers.
pub fn build_router(config: &Config) -> Router {
    build_router_with_extra(config, None, None)
}

/// Build the HTTP router with optional extra HTTP/WS routes (for integration tests).
#[doc(hidden)]
pub fn build_router_with_extra(
    config: &Config,
    extra_http: Option<Router>,
    extra_ws: Option<Router>,
) -> Router {
    let mut http_routes = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/api/v1/plans", get(get_plans));

    if let Some(extra_router) = extra_http {
        http_routes = http_routes.merge(extra_router);
    }

    // Compression applies only to standard HTTP routes; WebSocket routes will be
    // merged outside this compressed router so compression is never enabled on WS.
    let compressed_http = http_routes.layer(CompressionLayer::new());

    let cors = build_cors_layer(config);
    let sensitive_headers = sensitive_header_list();

    let mut router = Router::new().merge(compressed_http);
    if let Some(ws_router) = extra_ws {
        router = router.merge(ws_router);
    }

    router
        .fallback(fallback_404)
        .method_not_allowed_fallback(fallback_405)
        .layer(
            ServiceBuilder::new()
                .layer(SetSensitiveRequestHeadersLayer::new(sensitive_headers.clone()))
                .layer(SetSensitiveResponseHeadersLayer::new(sensitive_headers))
                .layer(SetRequestIdLayer::new(
                    X_REQUEST_ID.clone(),
                    SafeMakeRequestId,
                ))
                .layer(PropagateRequestIdLayer::new(X_REQUEST_ID.clone()))
                // Security headers (S-02) applied to every HTTP response including errors.
                .layer(SetResponseHeaderLayer::overriding(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static(
                        "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
                    ),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::STRICT_TRANSPORT_SECURITY,
                    HeaderValue::from_static("max-age=63072000; includeSubDomains"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::REFERRER_POLICY,
                    HeaderValue::from_static("no-referrer"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    HeaderName::from_static("permissions-policy"),
                    HeaderValue::from_static(
                        "camera=(), microphone=(), geolocation=(), payment=()",
                    ),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    HeaderName::from_static("cross-origin-opener-policy"),
                    HeaderValue::from_static("same-origin"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::X_FRAME_OPTIONS,
                    HeaderValue::from_static("DENY"),
                ))
                .layer(
                    TraceLayer::new_for_http().make_span_with(|req: &Request| {
                        let request_id = req
                            .extensions()
                            .get::<RequestId>()
                            .and_then(|id| id.header_value().to_str().ok())
                            .unwrap_or("unknown");
                        let uri = redact_uri(req.uri());
                        tracing::info_span!(
                            "http_request",
                            method = %req.method(),
                            uri = %uri,
                            request_id = %request_id,
                        )
                    }),
                )
                .layer(middleware::from_fn(http_metrics_middleware))
                .layer(cors)
                .layer(middleware::from_fn(normalize_problem_responses))
                .layer(TimeoutLayer::with_status_code(
                    StatusCode::REQUEST_TIMEOUT,
                    config.request_timeout,
                ))
                .layer(RequestBodyLimitLayer::new(config.max_body_bytes))
                .layer(DefaultBodyLimit::max(config.max_body_bytes))
                .layer(CatchPanicLayer::custom(handle_panic)),
        )
}

fn build_cors_layer(config: &Config) -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(config.allowed_origins.clone()))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            X_REQUEST_ID.clone(),
        ])
        .expose_headers([X_REQUEST_ID.clone(), header::RETRY_AFTER])
        .allow_credentials(true)
        .max_age(std::time::Duration::from_secs(3600))
}

async fn http_metrics_middleware(req: Request, next: Next) -> Response {
    let start = Instant::now();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |p| p.as_str().to_owned());
    let response = next.run(req).await;
    let status = response.status().as_u16().to_string();
    let elapsed = start.elapsed().as_secs_f64();
    metrics::histogram!("http_request_seconds", "route" => route, "status" => status)
        .record(elapsed);
    response
}

async fn healthz() -> Json<StatusResponse> {
    Json(StatusResponse { status: "ok" })
}

async fn readyz() -> Json<StatusResponse> {
    // DB and blob store checks are wired in Phase 02+.
    Json(StatusResponse { status: "ok" })
}

async fn get_plans() -> Json<PlansResponse> {
    Json(PlansResponse { plans: all_plans() })
}
